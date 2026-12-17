use super::check::legacy_map;
use super::model::*;
use super::runs::IssueRow;
use crate::Services;
use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use sn_domain::bot_content::sanitize_markup;
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::ids::{AdminId, ClientId, SquadId, SubscriptionId, TariffId};
use sn_domain::money::Money;
use sn_domain::settings::{TrialSettings, TrialVariant, keys};
use sn_domain::tariff_texts::{TariffText, TariffTexts};
use sn_domain::traffic::TrafficPolicy;
use sn_modules::catalog::limits::{Audience, Period, Restriction, RuleInput, TrafficScope};
use sn_store::{Db, DiscountSource, NewClientDiscount, Tx};
use std::collections::{HashMap, HashSet};

const NOTE_MAX: usize = 200;

pub fn issue(
    stage: &'static str,
    code: &str,
    entity: &str,
    old_id: Option<&str>,
    who: Option<String>,
    details: impl Into<String>,
) -> IssueRow {
    IssueRow {
        stage,
        code: code.to_string(),
        entity: entity.to_string(),
        old_id: old_id.map(str::to_string),
        who,
        details: details.into(),
    }
}

pub fn object(data: &Value) -> Map<String, Value> {
    data.as_object().cloned().unwrap_or_default()
}

pub async fn tariff(
    tx: &mut Tx,
    legacy: &Legacy,
    tariff: &LTariff,
    id: TariffId,
    fresh: bool,
    marks: &mut Map<String, Value>,
    admin: Option<AdminId>,
) -> ServiceResult<Vec<IssueRow>> {
    let mut issues = Vec::new();
    if let Some(rules) = legacy.carried.renewal.get(&tariff.old_id)
        && !marks.contains_key("renewal")
    {
        marks.insert("renewal".into(), Value::Bool(true));
        let current = tx.tariffs().get(id).await?;
        let shortest = current
            .periods
            .iter()
            .filter(|p| p.active)
            .map(|p| p.days)
            .min();
        let same = current.traffic.limit_bytes == tariff.traffic_limit_bytes
            && current.traffic.reset == tariff.traffic_reset;
        let free = fresh || (current.renewal.is_default() && same);
        if free && rules.validate(shortest).is_ok() {
            tx.tariffs().set_renewal(id, rules).await?;
        } else {
            issues.push(issue(
                "apply",
                "renewal_kept",
                "tariff",
                Some(&tariff.old_id),
                Some(tariff.name.clone()),
                format!(
                    "Тариф «{}» вы уже меняли здесь: правила продления из старой панели не поставлены. Проверьте остаток трафика и паузу в тарифе",
                    tariff.name
                ),
            ));
        }
    }
    if let Some(raw) = legacy.carried.locations.get(&tariff.old_id)
        && !marks.contains_key("locations")
    {
        marks.insert("locations".into(), Value::Bool(true));
        let mut texts = tx.settings().tariff_texts_of(id).await?;
        if texts.locations.is_empty() {
            let wanted = TariffTexts {
                locations: TariffText {
                    ru: sanitize_markup(raw),
                    en: String::new(),
                },
                ..TariffTexts::default()
            };
            match wanted.clean() {
                Ok(clean) => {
                    texts.locations = clean.locations;
                    tx.settings().set_tariff_texts(id, &texts, admin).await?;
                }
                Err((_, err)) => issues.push(issue(
                    "apply",
                    "tariff_locations",
                    "tariff",
                    Some(&tariff.old_id),
                    Some(tariff.name.clone()),
                    format!(
                        "Тариф «{}»: текст «Локации» не перенесён: {err}. Вставьте его в тарифе сами",
                        tariff.name
                    ),
                )),
            }
        }
    }
    Ok(issues)
}

fn discount_mark(discount: &LDiscount) -> String {
    format!(
        "{}:{}",
        discount.percent,
        if discount.once { "once" } else { "always" }
    )
}

#[derive(Default)]
pub struct People<'a> {
    discounts: HashMap<&'a str, &'a LDiscount>,
    blocks: HashMap<&'a str, Vec<&'a LBlock>>,
}

impl<'a> People<'a> {
    pub fn of(legacy: &'a Legacy) -> Self {
        let mut people = People::default();
        for discount in &legacy.carried.discounts {
            people.discounts.insert(&discount.client_old_id, discount);
        }
        for block in &legacy.carried.blocks {
            people
                .blocks
                .entry(&block.client_old_id)
                .or_default()
                .push(block);
        }
        people
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn apply(
        &self,
        tx: &mut Tx,
        legacy: &Legacy,
        tariffs: &HashMap<String, i64>,
        client: &LClient,
        id: ClientId,
        marks: &mut Map<String, Value>,
        admin: Option<AdminId>,
        now: DateTime<Utc>,
    ) -> ServiceResult<Vec<IssueRow>> {
        let mut issues = Vec::new();
        if !legacy.carried.people {
            return Ok(issues);
        }
        let mut tell = |code: &str, text: String| {
            issues.push(issue(
                "apply",
                code,
                "client",
                Some(&client.old_id),
                Some(client.who()),
                text,
            ));
        };
        let before = marks
            .get("discount")
            .and_then(Value::as_str)
            .map(str::to_string);
        let own = marks.contains_key("discount_kept");
        match (self.discounts.get(client.old_id.as_str()), before) {
            (_, Some(_)) if own => {}
            (Some(discount), None) => {
                let key = format!("import:{}:{}", legacy.source.as_str(), client.old_id);
                let carried = tx.client_discounts().by_request(&key).await?.is_some();
                if !carried && !tx.client_discounts().usable(id, now).await?.is_empty() {
                    marks.insert("discount_kept".into(), Value::Bool(true));
                    tell(
                        "discount_kept",
                        format!(
                            "У клиента здесь уже есть личная скидка, поэтому скидка {} % из старой панели не добавлена. Если нужна она, поправьте скидку в карточке клиента",
                            discount.percent
                        ),
                    );
                } else if !carried {
                    let draft = ClientDiscountDraft {
                        percent: discount.percent,
                        once: discount.once,
                        tariff_ids: Vec::new(),
                        ends_at: None,
                        reason: Some("Личная скидка из старой панели".into()),
                    };
                    tx.client_discounts()
                        .create(&NewClientDiscount {
                            client_id: id,
                            draft: &draft,
                            source: DiscountSource::Import,
                            request_id: Some(&key),
                            created_by: admin,
                        })
                        .await?;
                }
                marks.insert("discount".into(), discount_mark(discount).into());
            }
            (Some(discount), Some(before)) if before != discount_mark(discount) => {
                tell(
                    "discount_changed",
                    format!(
                        "В старой панели личная скидка стала {} %{}, а перенесена была прежняя. Здесь ничего не меняли: поправьте скидку в карточке клиента",
                        discount.percent,
                        if discount.once { " на одну покупку" } else { "" }
                    ),
                );
            }
            (None, Some(_)) => tell(
                "discount_changed",
                "Личной скидки в старой панели больше нет: её сняли или потратили. Здесь она осталась, отзовите её в карточке клиента, если она не нужна".into(),
            ),
            _ => {}
        }
        let mut known: Vec<String> = marks
            .get("blocks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let blocks = self
            .blocks
            .get(client.old_id.as_str())
            .map_or(&[][..], Vec::as_slice);
        if known
            .iter()
            .any(|old| !blocks.iter().any(|b| b.tariff_old_id == *old))
        {
            tell(
                "block_changed",
                "В старой панели с клиента сняли запрет на тариф. Здесь запрет остался: уберите его в карточке клиента, если он не нужен".into(),
            );
        }
        for block in blocks {
            if known.contains(&block.tariff_old_id) {
                continue;
            }
            let Some(tariff) = tariffs.get(&block.tariff_old_id) else {
                continue;
            };
            sqlx::query(
                "INSERT INTO client_tariff_blocks (client_id, tariff_id, reason, created_by) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (client_id, tariff_id) DO NOTHING",
            )
            .bind(id.0)
            .bind(tariff)
            .bind(block.reason.as_deref())
            .bind(admin.map(|a| a.0))
            .execute(tx.conn())
            .await?;
            known.push(block.tariff_old_id.clone());
        }
        if !known.is_empty() {
            marks.insert("blocks".into(), known.into());
        }
        Ok(issues)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialMode {
    Plain,
    Later,
    Variants(HashMap<String, i64>),
}

pub async fn trial_mode(services: &Services, legacy: &Legacy) -> ServiceResult<TrialMode> {
    if legacy.carried.trials.is_empty() {
        return Ok(TrialMode::Plain);
    }
    let map = legacy_map(services, &legacy.source.entity("trial")).await?;
    if !map.is_empty() {
        return Ok(TrialMode::Variants(
            map.into_iter().map(|(old, (id, _))| (old, id)).collect(),
        ));
    }
    let applied = legacy_map(services, &legacy.source.entity("settings")).await?;
    let mut conn = services.store().conn().await?;
    let set: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM settings WHERE key = $1)")
        .bind(keys::TRIAL)
        .fetch_one(conn.conn())
        .await?;
    Ok(if set || !applied.is_empty() {
        TrialMode::Plain
    } else {
        TrialMode::Later
    })
}

pub fn trial_settings(legacy: &Legacy) -> TrialSettings {
    let variants = legacy
        .carried
        .trials
        .iter()
        .zip(1u32..)
        .map(|(trial, id)| {
            let mut squads: Vec<SquadId> = Vec::new();
            for squad in &trial.squads {
                if !squads.contains(&SquadId(*squad)) {
                    squads.push(SquadId(*squad));
                }
            }
            TrialVariant {
                id,
                name: trial.name.clone(),
                enabled: trial.enabled,
                days: trial.days,
                squads,
                traffic: TrafficPolicy {
                    limit_bytes: trial.limit_bytes,
                    reset: trial.reset,
                },
                devices: trial.devices,
            }
        })
        .collect();
    TrialSettings {
        enabled: true,
        each_variant: true,
        with_subscription: true,
        variants,
        ..TrialSettings::default()
    }
}

pub struct TrialClaims<'a> {
    uses: HashMap<&'a str, Vec<&'a LTrialUse>>,
    unknown: &'a HashSet<String>,
}

impl<'a> TrialClaims<'a> {
    pub fn of(legacy: &'a Legacy) -> Self {
        let mut uses: HashMap<&str, Vec<&LTrialUse>> = HashMap::new();
        for used in &legacy.carried.trial_uses {
            uses.entry(&used.client_old_id).or_default().push(used);
        }
        TrialClaims {
            uses,
            unknown: &legacy.carried.trial_unknown,
        }
    }

    pub async fn apply(
        &self,
        tx: &mut Tx,
        map: &HashMap<String, i64>,
        client: &LClient,
        id: i64,
    ) -> ServiceResult<()> {
        if self.unknown.contains(&client.old_id) {
            return claim_all(tx, id, client).await;
        }
        for used in self.uses.get(client.old_id.as_str()).into_iter().flatten() {
            let Some(variant) = map
                .get(&used.trial_old_id)
                .and_then(|v| i32::try_from(*v).ok())
            else {
                continue;
            };
            for (kind, value) in identities(client) {
                sqlx::query(
                    "INSERT INTO trial_variant_claims (kind, value, variant, client_id, claimed_at) \
                     VALUES ($1, $2, $3, $4, COALESCE($5, now())) ON CONFLICT (kind, value, variant) DO NOTHING",
                )
                .bind(kind)
                .bind(value)
                .bind(variant)
                .bind(id)
                .bind(used.used_at)
                .execute(tx.conn())
                .await?;
            }
        }
        Ok(())
    }
}

fn identities(client: &LClient) -> Vec<(&'static str, String)> {
    let telegram = client.telegram_id.map(|tg| ("telegram", tg.to_string()));
    let email = client.email.clone().map(|email| ("email", email));
    telegram.into_iter().chain(email).collect()
}

pub async fn claim_all(tx: &mut Tx, id: i64, client: &LClient) -> ServiceResult<()> {
    for (kind, value) in identities(client) {
        sqlx::query(
            "INSERT INTO trial_claims (kind, value, client_id) VALUES ($1, $2, $3) ON CONFLICT (kind, value) DO NOTHING",
        )
        .bind(kind)
        .bind(value)
        .bind(id)
        .execute(tx.conn())
        .await?;
    }
    Ok(())
}

pub async fn device_price(
    tx: &mut Tx,
    legacy: &Legacy,
    sub: &LSubscription,
    id: i64,
    tariff: Option<i64>,
) -> ServiceResult<bool> {
    let (Some(price), Some(tariff)) = (legacy.carried.device_prices.get(&sub.old_id), tariff)
    else {
        return Ok(false);
    };
    let free: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM subscriptions WHERE id = $1 AND device_price_minor IS NULL AND kind <> 'trial')",
    )
    .bind(id)
    .fetch_one(tx.conn())
    .await?;
    Ok(free
        && tx
            .subscriptions()
            .set_device_price(
                SubscriptionId(id),
                Some(TariffId(tariff)),
                Some(Money::new(*price, legacy.currency)),
            )
            .await?)
}

pub fn limit_input(rule: &LLimitRule, tariffs: &HashMap<String, i64>) -> Option<RuleInput> {
    let tariff_ids: Vec<TariffId> = rule
        .tariffs
        .iter()
        .filter_map(|old| tariffs.get(old))
        .map(|id| TariffId(*id))
        .collect();
    if tariff_ids.is_empty() && !rule.tariffs.is_empty() {
        return None;
    }
    Some(RuleInput {
        enabled: false,
        audience: Audience::All,
        traffic: TrafficScope::Any,
        tariff_ids,
        client_ids: Vec::new(),
        devices_min: None,
        period: if rule.weekly {
            Period::Week
        } else {
            Period::Day
        },
        limit_gb: rule.limit_gb,
        per_device: false,
        warn: true,
        alert: false,
        restriction: if rule.block {
            Restriction::Disable
        } else {
            Restriction::None
        },
        squad: None,
        hold_hours: rule.hold_hours,
        message: rule.message.clone(),
        message_en: None,
        note: Some(
            format!("Из старой панели: {}", rule.name)
                .chars()
                .take(NOTE_MAX)
                .collect(),
        ),
    })
}

pub fn trial_kept(stage: &'static str, legacy: &Legacy) -> IssueRow {
    let names = legacy
        .carried
        .trials
        .iter()
        .map(|t| format!("«{}»", t.name))
        .collect::<Vec<_>>()
        .join(", ");
    issue(
        stage,
        "trial_kept",
        "trial",
        None,
        None,
        format!(
            "Пробный период здесь уже настроен, поэтому варианты из старой панели не переносятся: {names}. Взятый раньше пробный считается взятым целиком. Если варианты нужны, заведите их в «Тарифы → Пробный период»"
        ),
    )
}

pub async fn preview(
    services: &Services,
    legacy: &Legacy,
    multi: Option<&super::multi::MultiPlan>,
) -> ServiceResult<Vec<IssueRow>> {
    let mut issues = Vec::new();
    if !legacy.carried.trials.is_empty() {
        if trial_mode(services, legacy).await? == TrialMode::Plain {
            issues.push(trial_kept("check", legacy));
        }
        let allowed = services.settings().multi_subscriptions
            || matches!(multi, Some(super::multi::MultiPlan::Enable { .. }));
        if !allowed {
            issues.push(issue(
                "check",
                "trial_multi",
                "trial",
                None,
                None,
                "В старой панели пробный выдавался рядом с действующей подпиской. Здесь так будет, только если клиенту можно иметь несколько подписок, а сейчас это выключено. Включить можно в «Тарифах»",
            ));
        }
    }
    if !legacy.carried.choices.is_empty() {
        let known = legacy_map(services, &legacy.source.entity("tariff")).await?;
        for tariff in &legacy.tariffs {
            let late = legacy
                .carried
                .base_of(&tariff.old_id)
                .is_some_and(|base| known.contains_key(base))
                && !known.contains_key(&tariff.old_id);
            if late {
                issues.push(variant_late("check", tariff));
            }
        }
    }
    let known = legacy_map(services, &legacy.source.entity("auto_rule")).await?;
    for rule in &legacy.auto_rules {
        if !known.contains_key(&rule.old_id) {
            issues.extend(super::extras::rule_issue("check", rule));
        }
    }
    Ok(issues)
}

pub fn variant_late(stage: &'static str, tariff: &LTariff) -> IssueRow {
    issue(
        stage,
        "variant_late",
        "tariff",
        Some(&tariff.old_id),
        Some(tariff.name.clone()),
        format!(
            "Вариант «{}» добавляется к тарифу, который перенесли раньше, поэтому в продажу не ставится. Проверьте его и включите в «Тарифах»",
            tariff.name
        ),
    )
}
