use super::check::{legacy_map, links};
use super::follow;
use super::matcher::{Matched, RemnaIndex};
use super::model::*;
use super::runs::IssueRow;
use super::settle::shorter;
use crate::Services;
use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use sn_domain::bot_content::sanitize_markup;
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId, SquadId, SubscriptionId, TariffId};
use sn_domain::money::{Currency, Money};
use sn_domain::settings::{TrialSettings, TrialVariant, keys};
use sn_domain::tariff_texts::{TariffText, TariffTexts};
use sn_domain::traffic::TrafficPolicy;
use sn_modules::catalog::limits::{Audience, Period, Restriction, RuleInput, TrafficScope};
use sn_remnawave::RemnaUser;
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
        let free = fresh || (current.renewal.sold().is_default() && same);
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

pub struct Known {
    pub id: i64,
    pub data: Value,
    pub deleted: bool,
    pub moved: bool,
    pub unsure: bool,
    pub before: Option<Option<u64>>,
}

#[derive(sqlx::FromRow)]
struct Carrier {
    old_id: String,
    new_id: i64,
    data: Value,
    deleted: bool,
    name: String,
    limit_bytes: Option<i64>,
}

impl Carrier {
    fn volume(&self) -> Option<u64> {
        self.data
            .get("volume")
            .map_or(self.limit_bytes, Value::as_i64)
            .and_then(|v| u64::try_from(v).ok())
    }

    fn label(&self) -> &str {
        label(
            self.data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&self.name),
        )
    }
}

fn label(name: &str) -> &str {
    name.rsplit_once(" · ").map_or(name, |(_, label)| label)
}

pub fn variant_marks(marks: &mut Map<String, Value>, tariff: &LTariff) {
    marks.insert("volume".into(), tariff.traffic_limit_bytes.into());
    marks.insert("name".into(), tariff.name.clone().into());
}

pub async fn known_tariffs(
    db: &mut impl Db,
    legacy: &Legacy,
) -> ServiceResult<HashMap<String, Known>> {
    let rows: Vec<Carrier> = sqlx::query_as(
        "SELECT l.old_id, l.new_id, l.data, t.deleted_at IS NOT NULL AS deleted, t.name, \
         t.traffic_limit_bytes AS limit_bytes \
         FROM legacy_ids l JOIN tariffs t ON t.id = l.new_id WHERE l.entity = $1 ORDER BY l.updated_at, l.old_id",
    )
    .bind(legacy.source.entity("tariff"))
    .fetch_all(db.conn())
    .await?;
    let mut out: HashMap<String, Known> = HashMap::new();
    let mut taken: HashSet<i64> = HashSet::new();
    let present: HashSet<&str> = legacy.tariffs.iter().map(|t| t.old_id.as_str()).collect();
    for row in &rows {
        if present.contains(row.old_id.as_str()) {
            taken.insert(row.new_id);
            out.insert(
                row.old_id.clone(),
                Known {
                    id: row.new_id,
                    data: row.data.clone(),
                    deleted: row.deleted,
                    moved: false,
                    unsure: false,
                    before: None,
                },
            );
        }
    }
    let lost: Vec<(&LTariff, &str)> = legacy
        .tariffs
        .iter()
        .filter(|t| !out.contains_key(&t.old_id))
        .filter_map(|t| Some((t, legacy.carried.base_of(&t.old_id)?)))
        .collect();
    type Fits = fn(&Carrier, &LTariff) -> bool;
    let rules: &[Fits] = &[
        |row, t| row.volume() == t.traffic_limit_bytes && row.label() == label(&t.name),
        |row, t| row.volume() == t.traffic_limit_bytes,
        |row, t| row.label() == label(&t.name),
    ];
    for (step, fits) in rules.iter().enumerate() {
        for (tariff, base) in &lost {
            if out.contains_key(&tariff.old_id) {
                continue;
            }
            let mut latest: Vec<&Carrier> = Vec::new();
            for row in rows.iter().rev() {
                let ours = row
                    .old_id
                    .strip_prefix(*base)
                    .is_some_and(|tail| tail.starts_with(':'));
                if ours
                    && !taken.contains(&row.new_id)
                    && !latest.iter().any(|seen| seen.new_id == row.new_id)
                {
                    latest.push(row);
                }
            }
            latest.retain(|row| fits(row, tariff));
            latest.sort_by_key(|row| row.new_id);
            let Some(row) = latest.first() else { continue };
            taken.insert(row.new_id);
            out.insert(
                tariff.old_id.clone(),
                Known {
                    id: row.new_id,
                    data: row.data.clone(),
                    deleted: row.deleted,
                    moved: true,
                    unsure: step == 1 && latest.len() > 1,
                    before: Some(row.volume()),
                },
            );
        }
    }
    for (tariff, base) in lost {
        if out.contains_key(&tariff.old_id) {
            continue;
        }
        if let Some(gone) = out.get(base).filter(|k| k.deleted) {
            let gone = Known {
                id: gone.id,
                data: Value::Null,
                deleted: true,
                moved: false,
                unsure: false,
                before: None,
            };
            out.insert(tariff.old_id.clone(), gone);
        }
    }
    Ok(out)
}

pub async fn tariff_ids(db: &mut impl Db, source: Source) -> ServiceResult<HashMap<String, i64>> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT old_id, new_id FROM legacy_ids WHERE entity = $1")
            .bind(source.entity("tariff"))
            .fetch_all(db.conn())
            .await?;
    Ok(rows.into_iter().collect())
}

fn blocked_before(marks: &Map<String, Value>) -> Vec<String> {
    marks
        .get("blocks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn base(old_id: &str) -> &str {
    old_id.split_once(':').map_or(old_id, |(base, _)| base)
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
        carried: &HashMap<String, i64>,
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
                        payments: None,
                        tariff_ids: Vec::new(),
                        ends_at: None,
                        reason: Some("Личная скидка из старой панели".into()),
                    };
                    tx.client_discounts()
                        .create(&NewClientDiscount {
                            client_id: id,
                            draft: &draft,
                            source: DiscountSource::Import,
                            invited_by: None,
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
        let mut known = blocked_before(marks);
        let mut closed: HashSet<i64> = known
            .iter()
            .filter_map(|old| carried.get(old).copied())
            .collect();
        let blocks = self
            .blocks
            .get(client.old_id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let lifted = |old: &String| {
            legacy.tariffs.iter().any(|t| t.old_id == base(old))
                && !blocks.iter().any(|b| base(&b.tariff_old_id) == base(old))
        };
        if known.iter().any(lifted) {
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
            if !closed.insert(*tariff) {
                continue;
            }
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
    let map = legacy_map(services, &legacy.source.entity("trial")).await?;
    if !map.is_empty() {
        return Ok(TrialMode::Variants(
            map.into_iter().map(|(old, (id, _))| (old, id)).collect(),
        ));
    }
    if legacy.carried.trials.is_empty() {
        return Ok(TrialMode::Plain);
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

    fn unclear(&self, map: &HashMap<String, i64>, client: &str) -> bool {
        self.unknown.contains(client)
            || self
                .uses
                .get(client)
                .into_iter()
                .flatten()
                .any(|used| !used.listed && !map.contains_key(&used.trial_old_id))
    }

    pub async fn apply(
        &self,
        tx: &mut Tx,
        map: &HashMap<String, i64>,
        client: &LClient,
        id: i64,
    ) -> ServiceResult<()> {
        if self.unclear(map, &client.old_id) {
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

pub async fn device_limit(
    tx: &mut Tx,
    legacy: &Legacy,
    sub: &LSubscription,
    id: i64,
    tariff: Option<i64>,
    ours: bool,
) -> ServiceResult<bool> {
    let Some((limit, extra)) = legacy.carried.device_limits.get(&sub.old_id) else {
        return Ok(false);
    };
    let (Ok(limit), Ok(extra)) = (i32::try_from(*limit), i32::try_from(*extra)) else {
        return Ok(false);
    };
    let done = sqlx::query(
        "UPDATE subscriptions SET device_limit = $2, extra_devices = 0, device_price_minor = NULL, \
         device_price_currency = NULL WHERE id = $1 AND device_limit IS NULL AND extra_devices = $3 \
         AND tariff_id IS NOT DISTINCT FROM $4 AND kind <> 'trial' \
         AND CASE WHEN $5 THEN device_price_minor = 0 ELSE device_price_minor IS NULL END",
    )
    .bind(id)
    .bind(limit)
    .bind(extra)
    .bind(tariff)
    .bind(ours)
    .execute(tx.conn())
    .await?;
    Ok(done.rows_affected() > 0)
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
        per_device: rule.per_device,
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

pub struct Check<'a> {
    pub services: &'a Services,
    pub legacy: &'a Legacy,
    pub index: Option<&'a RemnaIndex>,
    pub matched: &'a [Matched],
    pub clients: &'a HashMap<String, (i64, Value)>,
    pub targets: &'a HashMap<&'a str, i64>,
    pub subs: &'a HashMap<String, (i64, Value)>,
    pub run: Option<i64>,
}

const GONE: [&str; 3] = [
    "подписка из прошлого переноса не найдена в этой копии",
    "подписки из прошлого переноса не найдены в этой копии",
    "подписок из прошлого переноса не найдено в этой копии",
];
const SUBS: [&str; 3] = ["подписка", "подписки", "подписок"];
const TOLD: [(&str, [&str; 3], &str); 7] = [
    (
        "subscription_changed",
        SUBS,
        " с изменениями и в старой панели, и здесь. Оставляем то, что здесь. Список в отчёте.",
    ),
    (
        "subscription_differs",
        SUBS,
        " с разным тарифом или автопродлением здесь и в копии. То, что здесь, не меняем. Список в отчёте.",
    ),
    (
        "subscription_owner",
        SUBS,
        " теперь у другого клиента старой панели. Здесь владелец прежний, автопродление выключится. Список в отчёте.",
    ),
    (
        "subscription_gone",
        GONE,
        ". Автопродление выключится. Список в отчёте.",
    ),
    (
        "tariff_deleted",
        [
            "подписка на тарифе, который",
            "подписки на тарифах, которые",
            "подписок на тарифах, которые",
        ],
        " вы здесь удалили. Заново такие тарифы не создаём, до конца срока всё работает как прежде. Список в отчёте.",
    ),
    (
        "autorenew_blocked",
        [
            "подписка с автопродлением",
            "подписки с автопродлением",
            "подписок с автопродлением",
        ],
        " на тарифе, который клиенту запрещён. Старая панель продлевала и такие подписки, здесь автопродления не будет. Список с датами в отчёте.",
    ),
    (
        "variant_unclear",
        [
            "подписка, у которой",
            "подписки, у которых",
            "подписок, у которых",
        ],
        " вариант объёма не определяется точно. Перенос это не остановит, но тариф нужно сверить: список в отчёте.",
    ),
];

#[derive(Default)]
struct Shelf {
    ids: HashMap<String, i64>,
    offered: HashMap<i64, Vec<u32>>,
    deleted: HashSet<i64>,
    unsold: HashSet<i64>,
}

#[derive(Default)]
struct Again {
    after: HashMap<String, follow::State>,
    changed: HashSet<String>,
    starts: u64,
    stops: u64,
    unsold: u64,
    moved: HashMap<&'static str, i64>,
    differs: HashSet<String>,
}

#[derive(Default)]
struct Ahead {
    here: HashSet<String>,
    after: HashMap<String, follow::State>,
    issues: Vec<IssueRow>,
    again: Again,
}

struct Coming<'a> {
    sub: &'a LSubscription,
    user: &'a RemnaUser,
    who: Option<String>,
}

impl Check<'_> {
    pub async fn issues(
        &self,
        multi: Option<&super::multi::MultiPlan>,
        skipped: &mut Vec<Skip>,
    ) -> ServiceResult<(Vec<IssueRow>, Option<follow::RefreshPlan>)> {
        let mut issues = self.trials(multi).await?;
        let mut conn = self.services.store().conn().await?;
        let known = known_tariffs(&mut conn, self.legacy).await?;
        for tariff in &self.legacy.tariffs {
            let found = known.get(&tariff.old_id);
            let late = found.is_none()
                && self
                    .legacy
                    .carried
                    .base_of(&tariff.old_id)
                    .is_some_and(|base| known.contains_key(base));
            if late {
                issues.push(variant_late("check", tariff));
            }
            if found.is_some_and(|k| k.unsure && !k.deleted) {
                issues.push(issue(
                    "check",
                    "variant_matched",
                    "tariff",
                    Some(&tariff.old_id),
                    Some(tariff.name.clone()),
                    format!(
                        "Вариант «{}» в старой панели пересохранили, а с таким объёмом здесь несколько вариантов. Перенос взял первый из них: сверьте названия и цены в «Тарифах»",
                        tariff.name
                    ),
                ));
            }
        }
        let coming = self.coming();
        let shelf = self.shelf(&mut conn, &known).await?;
        let ahead = self.follow(&coming, &shelf, skipped).await?;
        issues.extend(changed_variants(&mut conn, self.legacy, &known).await?);
        let coming_new: Vec<&Coming<'_>> = coming
            .iter()
            .filter(|c| !ahead.here.contains(c.sub.old_id.as_str()))
            .collect();
        issues.extend(self.deleted(&coming_new, &known));
        issues.extend(self.terms(&coming_new, &shelf));
        issues.extend(ahead.issues);
        let deleted = issues.iter().filter(|i| i.code == "tariff_deleted").count();
        tell(skipped, "tariff_deleted", deleted);
        let blocked = self
            .blocked(&mut conn, &coming, &known, &ahead.after)
            .await?;
        tell(skipped, "autorenew_blocked", blocked.len());
        issues.extend(blocked);
        let again = ahead.again;
        let plan = match again.changed.is_empty() {
            true => None,
            false => {
                let blocked = self
                    .blocked(&mut conn, &coming, &known, &again.after)
                    .await?;
                Some(self.plan(&coming, again, &blocked, skipped, &mut issues))
            }
        };
        drop(conn);
        let known = legacy_map(self.services, &self.legacy.source.entity("auto_rule")).await?;
        for rule in &self.legacy.auto_rules {
            if !known.contains_key(&rule.old_id) {
                issues.extend(super::extras::rule_issue("check", rule));
            }
        }
        Ok((issues, plan))
    }

    fn plan(
        &self,
        coming: &[Coming<'_>],
        again: Again,
        blocked: &[IssueRow],
        skipped: &[Skip],
        issues: &mut [IssueRow],
    ) -> follow::RefreshPlan {
        let blocked: HashSet<&str> = blocked.iter().filter_map(|i| i.old_id.as_deref()).collect();
        let until: HashMap<&str, DateTime<Utc>> = coming
            .iter()
            .map(|c| (c.sub.old_id.as_str(), c.user.expire_at))
            .collect();
        for row in issues.iter_mut().filter(|i| i.code == follow::REFRESHED) {
            let Some(old) = row.old_id.as_deref() else {
                continue;
            };
            if let Some(until) = until.get(old).filter(|_| blocked.contains(old)) {
                row.details = format!("{}. {}", row.details, follow::blocked_note(*until).text);
            }
        }
        let mut kept = skipped.to_vec();
        shift(
            &mut kept,
            "subscription_differs",
            -(again.differs.len() as i64),
        );
        let mut taken = skipped.to_vec();
        for (code, by) in again.moved {
            shift(&mut taken, code, by);
        }
        let was = taken
            .iter()
            .find(|s| s.code == "autorenew_blocked")
            .map_or(0, |s| s.count);
        shift(
            &mut taken,
            "autorenew_blocked",
            blocked.len() as i64 - was as i64,
        );
        follow::RefreshPlan {
            count: again.changed.len() as u64,
            starts: again.starts,
            stops: again.stops,
            unsold: again.unsold,
            kept,
            taken,
        }
    }

    async fn trials(
        &self,
        multi: Option<&super::multi::MultiPlan>,
    ) -> ServiceResult<Vec<IssueRow>> {
        let mut issues = Vec::new();
        let legacy = self.legacy;
        let mode = trial_mode(self.services, legacy).await?;
        let none = HashMap::new();
        let map = match &mode {
            TrialMode::Variants(map) => map,
            TrialMode::Plain | TrialMode::Later => &none,
        };
        let claims = TrialClaims::of(legacy);
        let unknown = legacy
            .clients
            .iter()
            .filter(|c| claims.unclear(map, &c.old_id))
            .count();
        if mode != TrialMode::Plain && unknown > 0 {
            issues.push(issue(
                "check",
                "trial_unknown",
                "trial",
                None,
                None,
                format!(
                    "Клиентов, у которых отмечен взятый пробный, но не записано какой: {unknown}. Для них взятыми считаются все варианты: второй раз пробный они не получат"
                ),
            ));
        }
        if legacy.carried.trials.is_empty() {
            return Ok(issues);
        }
        if mode == TrialMode::Plain {
            issues.push(trial_kept("check", legacy));
        }
        let allowed = self.services.settings().multi_subscriptions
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
        Ok(issues)
    }

    fn coming(&self) -> Vec<Coming<'_>> {
        let Some(index) = self.index else {
            return Vec::new();
        };
        let who: HashMap<&str, String> = self
            .legacy
            .clients
            .iter()
            .map(|c| (c.old_id.as_str(), c.who()))
            .collect();
        self.legacy
            .subscriptions
            .iter()
            .zip(self.matched)
            .filter_map(|(sub, matched)| match matched {
                Matched::Found(i, _) => Some(Coming {
                    sub,
                    user: &index.users[*i],
                    who: who.get(sub.client_old_id.as_str()).cloned(),
                }),
                _ => None,
            })
            .collect()
    }

    fn tariff_name(&self, old_id: &str) -> &str {
        self.legacy
            .tariffs
            .iter()
            .find(|t| t.old_id == old_id)
            .map_or("", |t| t.name.as_str())
    }

    async fn shelf(
        &self,
        conn: &mut impl Db,
        known: &HashMap<String, Known>,
    ) -> ServiceResult<Shelf> {
        let mut shelf = Shelf::default();
        let ids: Vec<i64> = known.values().map(|k| k.id).collect();
        let rows: Vec<(i64, i32)> = sqlx::query_as(
            "SELECT tariff_id, days FROM tariff_periods WHERE active AND tariff_id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(conn.conn())
        .await?;
        for (tariff, days) in rows {
            shelf.offered.entry(tariff).or_default().push(days as u32);
        }
        for (at, tariff) in self.legacy.tariffs.iter().enumerate() {
            let id = match known.get(&tariff.old_id) {
                Some(found) => {
                    if found.deleted {
                        shelf.deleted.insert(found.id);
                        shelf.offered.remove(&found.id);
                    }
                    found.id
                }
                None => {
                    let id = -1 - at as i64;
                    let days = tariff
                        .periods
                        .iter()
                        .filter(|p| p.price_minor.is_some())
                        .map(|p| p.days)
                        .collect();
                    shelf.offered.insert(id, days);
                    let late = self
                        .legacy
                        .carried
                        .base_of(&tariff.old_id)
                        .is_some_and(|base| known.contains_key(base));
                    if late && sold(tariff) {
                        shelf.unsold.insert(id);
                    }
                    id
                }
            };
            shelf.ids.insert(tariff.old_id.clone(), id);
        }
        let late = late_variants(conn, self.legacy, &shelf.ids).await?;
        let off: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM tariffs WHERE id = ANY($1) AND NOT on_sale AND deleted_at IS NULL",
        )
        .bind(&late)
        .fetch_all(conn.conn())
        .await?;
        shelf.unsold.extend(off);
        Ok(shelf)
    }

    async fn follow(
        &self,
        coming: &[Coming<'_>],
        shelf: &Shelf,
        skipped: &mut Vec<Skip>,
    ) -> ServiceResult<Ahead> {
        let mut ahead = Ahead::default();
        if self.legacy.source != Source::Stealthnet || self.index.is_none() {
            return Ok(ahead);
        }
        let users: Vec<i64> = coming.iter().map(|c| c.user.id.0).collect();
        let linked = links(self.services, &users).await?;
        let ids: Vec<i64> = self
            .subs
            .values()
            .map(|(id, _)| *id)
            .chain(linked.values().map(|(id, _)| *id))
            .collect();
        let mut conn = self.services.store().conn().await?;
        let here = follow::standing(&mut conn, &ids).await?;
        let put = follow::Marks::of(self.legacy, self.subs, self.run);
        let age = follow::Age::of(self.legacy);
        let known = follow::Age::known(self.legacy, self.clients, self.subs);
        let older = age.older_than(&known);
        let who_there: HashMap<&str, String> = self
            .legacy
            .clients
            .iter()
            .map(|c| (c.old_id.as_str(), c.who()))
            .collect();
        let who_here: HashMap<i64, &str> = who_there
            .iter()
            .filter_map(|(old, who)| Some((*self.targets.get(old)?, who.as_str())))
            .collect();
        let mut occupied: HashSet<i64> = HashSet::new();
        let mut lines: Vec<(&str, Option<String>, follow::Line)> = Vec::new();
        let mut changes: Vec<(&str, Option<String>, String)> = Vec::new();
        for Coming { sub, user, who } in coming {
            let mapped = self.subs.get(&sub.old_id).map(|(id, _)| *id);
            let owner = self.targets.get(sub.client_old_id.as_str());
            let id = match linked.get(&user.id.0) {
                Some((id, client)) if mapped == Some(*id) || owner == Some(client) => *id,
                Some(_) => continue,
                None => match mapped {
                    Some(id) => id,
                    None => continue,
                },
            };
            let Some(standing) = here.get(&id) else {
                continue;
            };
            occupied.insert(id);
            ahead.here.insert(sub.old_id.clone());
            if older {
                let state = standing.state.clone();
                ahead.after.insert(sub.old_id.clone(), state);
                continue;
            }
            let old = sub.tariff_old_id.as_deref().unwrap_or_default();
            let tariff = shelf.ids.get(old).copied();
            let family: HashSet<i64> = self
                .legacy
                .carried
                .relatives(old)
                .iter()
                .filter_map(|old| shelf.ids.get(old))
                .copied()
                .collect();
            let handed = owner != Some(&standing.client);
            let holder = match handed {
                true => follow::who_of(&mut conn, standing.client).await?,
                false => String::new(),
            };
            let want = follow::wanted(self.legacy, sub, tariff);
            let case = follow::Case {
                username: &user.username,
                here: standing,
                put: put.find(&sub.old_id, id),
                want: &want,
                want_name: self.tariff_name(old),
                want_deleted: tariff.is_some_and(|t| shelf.deleted.contains(&t)),
                doubt: self
                    .legacy
                    .carried
                    .doubts
                    .get(&sub.old_id)
                    .map(String::as_str),
                family: &family,
                handed: handed.then(|| follow::Handed {
                    there: who_there
                        .get(sub.client_old_id.as_str())
                        .map(String::as_str)
                        .unwrap_or_default(),
                    here: &holder,
                }),
                currency: self.legacy.currency,
            };
            let days = |t: Option<i64>, chosen: Option<u32>| {
                shorter(chosen.or(sub.autorenew_days)?, shelf.offered.get(&t?)?)
            };
            let step = case.step(user.expire_at, days);
            let again = &mut ahead.again;
            let refresh = (!self.legacy.carried.partial && put.carried(&sub.old_id, id))
                .then(|| case.refresh(user.expire_at, days))
                .flatten();
            let next = match &refresh {
                Some(refresh) => {
                    let here = &standing.state;
                    let next = &refresh.step.next;
                    for line in &step.lines {
                        *again.moved.entry(line.code).or_default() -= 1;
                    }
                    let notes = refresh.change.iter().flat_map(|c| &c.notes);
                    for line in refresh.step.lines.iter().chain(notes) {
                        *again.moved.entry(line.code).or_default() += 1;
                    }
                    if let Some(change) = &refresh.change {
                        again.changed.insert(sub.old_id.clone());
                        again.starts += u64::from(next.on && !here.on);
                        again.stops += u64::from(here.on && !next.on);
                        again.unsold +=
                            u64::from(next.tariff.is_some_and(|t| shelf.unsold.contains(&t)));
                        if step.lines.iter().any(|l| l.code == "subscription_differs") {
                            again.differs.insert(sub.old_id.clone());
                        }
                        let text = change.ahead(&user.username);
                        changes.push((sub.old_id.as_str(), who.clone(), text));
                    }
                    next
                }
                None => &step.next,
            };
            again.after.insert(sub.old_id.clone(), next.clone());
            ahead.after.insert(sub.old_id.clone(), step.next);
            lines.extend(
                step.lines
                    .into_iter()
                    .map(|line| (sub.old_id.as_str(), who.clone(), line)),
            );
        }
        if older {
            tally(
                skipped,
                "copy_older",
                ahead.here.len(),
                SUBS,
                " и балансы перенесённых клиентов останутся как есть: эта копия старше той, что вы уже переносили. Загрузите свежую копию.",
            );
            return Ok(ahead);
        }
        let gone = follow::gone(&follow::lost(self.legacy, self.subs, &occupied), &here);
        if self.legacy.carried.partial {
            tally(
                skipped,
                "copy_partial",
                gone.len(),
                GONE,
                ", потому что в ней нет таблицы подписок. Автопродление у них не трогаем. Проверьте, ту ли копию вы загрузили.",
            );
        }
        for gone in gone.into_iter().filter(|_| !self.legacy.carried.partial) {
            lines.push((
                gone.old_ids[0],
                who_here.get(&gone.client).map(ToString::to_string),
                follow::Line {
                    code: "subscription_gone",
                    text: gone.text,
                },
            ));
        }
        for code in [
            "subscription_changed",
            "subscription_differs",
            "subscription_owner",
            "subscription_gone",
        ] {
            let count = lines.iter().filter(|(_, _, l)| l.code == code).count();
            tell(skipped, code, count);
        }
        ahead.issues = lines
            .into_iter()
            .filter(|(old, _, line)| {
                line.code != "subscription_differs" || !ahead.again.differs.contains(*old)
            })
            .map(|(old, who, line)| {
                issue(
                    "check",
                    line.code,
                    "subscription",
                    Some(old),
                    who,
                    line.text,
                )
            })
            .chain(changes.into_iter().map(|(old, who, text)| {
                issue(
                    "check",
                    follow::REFRESHED,
                    "subscription",
                    Some(old),
                    who,
                    text,
                )
            }))
            .collect();
        Ok(ahead)
    }

    fn deleted(&self, coming: &[&Coming<'_>], known: &HashMap<String, Known>) -> Vec<IssueRow> {
        let mut issues = Vec::new();
        for Coming { sub, user, who } in coming {
            let Some(tariff) = sub
                .tariff_old_id
                .as_deref()
                .filter(|t| known.get(*t).is_some_and(|k| k.deleted))
            else {
                continue;
            };
            issues.push(issue(
                "check",
                "tariff_deleted",
                "subscription",
                Some(&sub.old_id),
                who.clone(),
                follow::deleted_text(&user.username, self.tariff_name(tariff), user.expire_at),
            ));
        }
        issues
    }

    fn terms(&self, coming: &[&Coming<'_>], shelf: &Shelf) -> Vec<IssueRow> {
        let mut issues = Vec::new();
        if self.legacy.source != Source::Stealthnet {
            return issues;
        }
        for Coming { sub, user, who } in coming {
            let (true, Some(tariff), Some(want)) = (
                sub.autorenew,
                sub.tariff_old_id.as_deref(),
                sub.autorenew_days,
            ) else {
                continue;
            };
            let offered = shelf.ids.get(tariff).and_then(|id| shelf.offered.get(id));
            let Some(got) = offered
                .and_then(|days| shorter(want, days))
                .filter(|got| *got != want)
            else {
                continue;
            };
            issues.push(issue(
                "check",
                "autorenew_period",
                "subscription",
                Some(&sub.old_id),
                who.clone(),
                follow::period_text(&user.username, self.tariff_name(tariff), want, got),
            ));
        }
        issues
    }

    async fn blocked(
        &self,
        conn: &mut impl Db,
        coming: &[Coming<'_>],
        known: &HashMap<String, Known>,
        after: &HashMap<String, follow::State>,
    ) -> ServiceResult<Vec<IssueRow>> {
        let mut issues = Vec::new();
        let blocks: HashSet<(&str, &str)> = self
            .legacy
            .carried
            .blocks
            .iter()
            .map(|b| (b.client_old_id.as_str(), b.tariff_old_id.as_str()))
            .collect();
        if blocks.is_empty() {
            return Ok(issues);
        }
        let carried = tariff_ids(conn, self.legacy.source).await?;
        let standing: HashSet<(i64, i64)> =
            sqlx::query_as("SELECT client_id, tariff_id FROM client_tariff_blocks")
                .fetch_all(conn.conn())
                .await?
                .into_iter()
                .collect();
        let now = self.services.now();
        for Coming { sub, user, who } in coming {
            let Some(tariff) = sub.tariff_old_id.as_deref() else {
                continue;
            };
            let here = known.get(tariff);
            if here.is_some_and(|k| k.deleted)
                || user.expire_at <= now
                || !blocks.contains(&(sub.client_old_id.as_str(), tariff))
            {
                continue;
            }
            let renews = match after.get(&sub.old_id) {
                Some(state) => {
                    state.on
                        && match here {
                            Some(known) => state.tariff == Some(known.id),
                            None => state.tariff.is_some_and(|t| t < 0),
                        }
                }
                None => sub.autorenew,
            };
            let stands = match (here, self.clients.get(&sub.client_old_id)) {
                (Some(here), Some((client, data))) => {
                    let before = blocked_before(&object(data))
                        .iter()
                        .any(|old| carried.get(old) == Some(&here.id));
                    !before || standing.contains(&(*client, here.id))
                }
                _ => true,
            };
            if !renews || !stands {
                continue;
            }
            issues.push(issue(
                "check",
                "autorenew_blocked",
                "subscription",
                Some(&sub.old_id),
                who.clone(),
                format!(
                    "Клиенту запрещён тариф «{}», а у подписки {} включено автопродление. Старая панель её продлевала, здесь запрет действует и на автопродление: подписка закончится {}. Если клиент должен остаться, уберите запрет в его карточке",
                    self.tariff_name(tariff),
                    user.username,
                    user.expire_at.format("%d.%m.%Y")
                ),
            ));
        }
        Ok(issues)
    }
}

async fn changed_variants(
    conn: &mut impl Db,
    legacy: &Legacy,
    known: &HashMap<String, Known>,
) -> ServiceResult<Vec<IssueRow>> {
    let ids: Vec<i64> = known
        .values()
        .filter(|k| k.moved && !k.deleted)
        .map(|k| k.id)
        .collect();
    let mut issues = Vec::new();
    if ids.is_empty() {
        return Ok(issues);
    }
    let rows: Vec<(i64, i32, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT tariff_id, days, price_rub_minor, price_usd_minor FROM tariff_periods \
         WHERE active AND traffic_limit_bytes IS NULL AND tariff_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(conn.conn())
    .await?;
    let prices: HashMap<(i64, u32), Option<i64>> = rows
        .into_iter()
        .map(|(id, days, rub, usd)| {
            let price = match legacy.currency {
                Currency::Rub => rub,
                Currency::Usd => usd,
            };
            ((id, days as u32), price)
        })
        .collect();
    let volume = |bytes: Option<u64>| bytes.map_or("безлимит".to_string(), format::traffic);
    let money = |minor: i64| format::money_exact(Money::new(minor, legacy.currency));
    for tariff in &legacy.tariffs {
        let Some(found) = known.get(&tariff.old_id).filter(|k| k.moved && !k.deleted) else {
            continue;
        };
        let mut parts = Vec::new();
        if let Some(before) = found.before
            && before != tariff.traffic_limit_bytes
        {
            parts.push(format!(
                "объём был {}, стал {}",
                volume(before),
                volume(tariff.traffic_limit_bytes)
            ));
        }
        for period in &tariff.periods {
            let here = prices.get(&(found.id, period.days)).copied().flatten();
            if let (Some(here), Some(old)) = (here, period.price_minor)
                && here != old
            {
                parts.push(format!(
                    "{} здесь {}, в старой панели {}",
                    format::days(period.days),
                    money(here),
                    money(old)
                ));
            }
        }
        if !parts.is_empty() {
            issues.push(issue(
                "check",
                "variant_changed",
                "tariff",
                Some(&tariff.old_id),
                Some(tariff.name.clone()),
                format!(
                    "Вариант «{}» в старой панели изменился: {}. Здесь тариф остался прежним: поправьте его в «Тарифах», если нужно",
                    tariff.name,
                    parts.join("; ")
                ),
            ));
        }
    }
    Ok(issues)
}

fn tally(skipped: &mut Vec<Skip>, code: &str, count: usize, words: [&'static str; 3], rest: &str) {
    if count > 0 {
        skipped.push(Skip::new(code, count as u64, words, rest));
    }
}

fn told(code: &str, count: u64) -> Option<Skip> {
    let (_, words, rest) = TOLD.iter().find(|(known, _, _)| *known == code)?;
    Some(Skip::new(code, count, *words, *rest))
}

fn tell(skipped: &mut Vec<Skip>, code: &str, count: usize) {
    if count > 0 {
        skipped.extend(told(code, count as u64));
    }
}

fn shift(skipped: &mut Vec<Skip>, code: &str, by: i64) {
    let at = skipped.iter().position(|s| s.code == code);
    let count = at
        .map_or(0, |at| skipped[at].count)
        .saturating_add_signed(by);
    match (at, count) {
        (Some(at), 0) => {
            skipped.remove(at);
        }
        (Some(at), count) => skipped[at].set(count),
        (None, 0) => {}
        (None, count) => skipped.extend(told(code, count)),
    }
}

pub fn sold(tariff: &LTariff) -> bool {
    tariff.on_sale && tariff.periods.iter().any(|p| p.price_minor.is_some())
}

pub async fn late_variants(
    db: &mut impl Db,
    legacy: &Legacy,
    tariffs: &HashMap<String, i64>,
) -> ServiceResult<Vec<i64>> {
    let ids: Vec<i64> = legacy
        .tariffs
        .iter()
        .filter(|t| sold(t) && legacy.carried.base_of(&t.old_id).is_some())
        .filter_map(|t| tariffs.get(&t.old_id).copied())
        .collect();
    if ids.is_empty() {
        return Ok(ids);
    }
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT l.new_id FROM legacy_ids l WHERE l.entity = $1 AND l.new_id = ANY($2) \
         AND (l.data ? 'late' OR EXISTS (SELECT 1 FROM import_issues i \
             WHERE i.code = 'variant_late' AND i.old_id = l.old_id)) ORDER BY l.new_id",
    )
    .bind(legacy.source.entity("tariff"))
    .bind(&ids)
    .fetch_all(db.conn())
    .await?)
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
