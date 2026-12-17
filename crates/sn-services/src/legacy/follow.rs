use super::model::*;
use crate::error::ServiceResult;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sn_domain::format;
use sn_domain::money::{Currency, Money};
use sn_domain::subscription::SubscriptionKind;
use sn_store::Db;
use std::collections::{BTreeMap, HashMap, HashSet};

const PUT: &str = "put";
const COPY: &str = "copy";
const MADE: &str = "made";
const CLIENT: &str = "client";
const MET: &str = "met";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshPlan {
    pub count: u64,
    pub starts: u64,
    pub stops: u64,
    pub unsold: u64,
    pub kept: Vec<Skip>,
    pub taken: Vec<Skip>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub tariff: Option<i64>,
    pub kind: String,
    pub on: bool,
    pub days: Option<u32>,
    pub asked: Option<u32>,
    pub extra: i32,
    pub limit: Option<i32>,
    pub price: Option<i64>,
}

impl State {
    fn devices(&self) -> (i32, Option<i32>, Option<i64>) {
        (self.extra, self.limit, self.price)
    }

    fn plan(&self) -> (Option<i64>, &str) {
        (self.tariff, &self.kind)
    }

    fn set_devices(&mut self, from: &State) {
        self.extra = from.extra;
        self.limit = from.limit;
        self.price = from.price;
    }
}

#[derive(Debug, Clone)]
pub struct Standing {
    pub client: i64,
    pub username: Option<String>,
    pub tariff_name: Option<String>,
    pub paid: bool,
    pub currency: Option<Currency>,
    pub state: State,
}

#[derive(sqlx::FromRow)]
struct StandingRow {
    id: i64,
    client_id: i64,
    remna_username: Option<String>,
    tariff_name: Option<String>,
    paid: bool,
    tariff_id: Option<i64>,
    kind: String,
    autorenew_enabled: bool,
    days: Option<i32>,
    extra_devices: i32,
    device_limit: Option<i32>,
    device_price_minor: Option<i64>,
    device_price_currency: Option<String>,
}

pub async fn standing(db: &mut impl Db, ids: &[i64]) -> ServiceResult<HashMap<i64, Standing>> {
    let rows: Vec<StandingRow> = sqlx::query_as(
        "SELECT s.id, s.client_id, s.remna_username, t.name AS tariff_name, s.tariff_id, s.kind, \
         s.autorenew_enabled, p.days, s.extra_devices, s.device_limit, s.device_price_minor, s.device_price_currency, \
         EXISTS (SELECT 1 FROM orders o WHERE o.subscription_id = s.id AND o.paid_at IS NOT NULL \
             AND o.kind NOT IN ('admin_grant', 'module_grant') AND o.intent ->> 'type' <> 'imported') AS paid \
         FROM subscriptions s LEFT JOIN tariffs t ON t.id = s.tariff_id \
         LEFT JOIN tariff_periods p ON p.id = s.autorenew_period_id WHERE s.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let state = State {
                tariff: row.tariff_id,
                kind: row.kind,
                on: row.autorenew_enabled,
                days: row.days.and_then(|d| u32::try_from(d).ok()),
                asked: None,
                extra: row.extra_devices,
                limit: row.device_limit,
                price: row.device_price_minor,
            };
            let standing = Standing {
                client: row.client_id,
                username: row.remna_username,
                tariff_name: row.tariff_name,
                paid: row.paid,
                currency: row.device_price_currency.and_then(|c| c.parse().ok()),
                state,
            };
            (row.id, standing)
        })
        .collect())
}

pub async fn hold(db: &mut impl Db, ids: &[i64]) -> ServiceResult<HashMap<i64, Standing>> {
    sqlx::query("SELECT id FROM subscriptions WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(ids)
        .execute(db.conn())
        .await?;
    standing(db, ids).await
}

pub async fn who_of(db: &mut impl Db, client: i64) -> ServiceResult<String> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE( \
             (SELECT CASE WHEN COALESCE(meta ->> 'username', '') <> '' THEN '@' || (meta ->> 'username') \
                 ELSE 'Telegram ' || value END \
              FROM client_identities WHERE client_id = $1 AND kind = 'telegram' ORDER BY id LIMIT 1), \
             (SELECT value FROM client_identities WHERE client_id = $1 AND kind = 'email' ORDER BY id LIMIT 1), \
             '№ ' || $1::text)",
    )
    .bind(client)
    .fetch_one(db.conn())
    .await?)
}

pub fn set_client(marks: &mut Map<String, Value>, client: &str) {
    marks.insert(CLIENT.into(), client.into());
}

pub fn mark(data: &Value) -> Option<State> {
    serde_json::from_value(data.get(PUT)?.clone()).ok()
}

pub fn set_met(marks: &mut Map<String, Value>, run: i64) {
    marks.insert(MET.into(), run.into());
}

pub struct Marks {
    by_old: HashMap<String, (i64, State)>,
    by_id: HashMap<i64, State>,
    carried: HashSet<(String, i64)>,
    carried_ids: HashSet<i64>,
}

impl Marks {
    pub fn of(legacy: &Legacy, map: &HashMap<String, (i64, Value)>, run: Option<i64>) -> Self {
        let before = || {
            map.iter().filter(|(_, (_, data))| {
                run.is_none() || data.get(MET).and_then(Value::as_i64) != run
            })
        };
        let mut rows: Vec<(&String, i64, State)> = map
            .iter()
            .filter_map(|(old, (id, data))| Some((old, *id, mark(data)?)))
            .collect();
        rows.sort_by_key(|(old, _, _)| (!old.starts_with("client:"), *old));
        Marks {
            carried: before().map(|(old, (id, _))| (old.clone(), *id)).collect(),
            carried_ids: before()
                .filter(|_| !legacy.carried.partial)
                .map(|(_, (id, _))| *id)
                .collect(),
            by_id: rows
                .iter()
                .filter(|_| !legacy.carried.partial)
                .map(|(_, id, put)| (*id, put.clone()))
                .collect(),
            by_old: rows
                .into_iter()
                .map(|(old, id, put)| (old.clone(), (id, put)))
                .collect(),
        }
    }

    pub fn find(&self, old_id: &str, id: i64) -> Option<&State> {
        match self.by_old.get(old_id) {
            Some((at, put)) if *at == id => Some(put),
            _ => self.by_id.get(&id),
        }
    }

    pub fn carried(&self, old_id: &str, id: i64) -> bool {
        self.carried_ids.contains(&id) || self.carried.contains(&(old_id.to_string(), id))
    }
}

pub fn set_mark(marks: &mut Map<String, Value>, state: &State) {
    if let Ok(value) = serde_json::to_value(state) {
        marks.insert(PUT.into(), value);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Age {
    pub latest: Option<DateTime<Utc>>,
    pub made: Option<DateTime<Utc>>,
}

impl Age {
    pub fn of(legacy: &Legacy) -> Self {
        Age {
            latest: legacy.carried.latest,
            made: legacy.dumped_at,
        }
    }

    pub fn known(
        legacy: &Legacy,
        clients: &HashMap<String, (i64, Value)>,
        subs: &HashMap<String, (i64, Value)>,
    ) -> Self {
        let mut known = Age::default();
        let people = legacy.clients.iter().filter_map(|c| clients.get(&c.old_id));
        let held = legacy
            .subscriptions
            .iter()
            .filter_map(|s| subs.get(&s.old_id));
        for (_, data) in people.chain(held) {
            let at = |key: &str| data.get(key)?.as_str()?.parse().ok();
            known.latest = known.latest.max(at(COPY));
            known.made = known.made.max(at(MADE));
        }
        known
    }

    pub fn older_than(&self, known: &Age) -> bool {
        let before = |a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>, slack: Duration| matches!((a, b), (Some(a), Some(b)) if a + slack < b);
        before(self.latest, known.latest, Duration::zero())
            || before(self.made, known.made, Duration::days(1))
    }

    pub fn record(&self, marks: &mut Map<String, Value>) {
        for (key, at) in [(COPY, self.latest), (MADE, self.made)] {
            if let Some(at) = at {
                marks.insert(key.into(), at.to_rfc3339().into());
            }
        }
    }
}

pub fn wanted(legacy: &Legacy, sub: &LSubscription, tariff: Option<i64>) -> State {
    let trial = sub.kind == SubscriptionKind::Trial;
    let gifted = legacy
        .carried
        .device_limits
        .get(&sub.old_id)
        .filter(|_| !trial)
        .and_then(|(limit, _)| i32::try_from(*limit).ok());
    let own = legacy
        .carried
        .device_prices
        .get(&sub.old_id)
        .copied()
        .filter(|_| !trial && tariff.is_some() && gifted.is_none());
    State {
        tariff,
        kind: sub.kind.as_str().to_string(),
        on: sub.autorenew && tariff.is_some(),
        days: None,
        asked: sub.autorenew_days,
        extra: match gifted {
            Some(_) => 0,
            None => extra_devices(sub),
        },
        limit: gifted,
        price: own,
    }
}

pub fn extra_devices(sub: &LSubscription) -> i32 {
    i32::try_from(sub.extra_devices.min(1000)).unwrap_or(0)
}

#[derive(Clone, Copy)]
pub struct Handed<'a> {
    pub there: &'a str,
    pub here: &'a str,
}

pub struct Case<'a> {
    pub username: &'a str,
    pub here: &'a Standing,
    pub put: Option<&'a State>,
    pub want: &'a State,
    pub want_name: &'a str,
    pub want_deleted: bool,
    pub doubt: Option<&'a str>,
    pub family: &'a HashSet<i64>,
    pub handed: Option<Handed<'a>>,
    pub currency: Currency,
}

pub struct Line {
    pub code: &'static str,
    pub text: String,
}

pub struct Step {
    pub next: State,
    pub mark: Option<State>,
    pub lines: Vec<Line>,
}

pub struct Refresh {
    pub step: Step,
    pub change: Option<Change>,
}

pub struct Change {
    pub text: String,
    pub notes: Vec<Line>,
}

pub const REFRESHED: &str = "subscription_refreshed";

impl Change {
    fn tail(&self) -> String {
        let notes: String = self
            .notes
            .iter()
            .map(|line| format!(". {}", line.text))
            .collect();
        format!("{}{notes}", self.text)
    }

    pub fn ahead(&self, username: &str) -> String {
        format!(
            "Подписка {username} изменится, если отметить «Обновить и подписки, перенесённые раньше»: {}",
            self.tail()
        )
    }

    pub fn done(&self, username: &str) -> String {
        format!("Подписка {username} обновлена по копии: {}", self.tail())
    }
}

pub fn blocked_note(until: DateTime<Utc>) -> Line {
    Line {
        code: "autorenew_blocked",
        text: format!(
            "Этот тариф клиенту запрещён, поэтому автопродление не сработает и подписка закончится {}. Если клиент должен остаться, уберите запрет в его карточке",
            until.format("%d.%m.%Y")
        ),
    }
}

fn kind_word(kind: &str) -> &'static str {
    match SubscriptionKind::parse(kind) {
        Ok(SubscriptionKind::Paid) => "платная",
        Ok(SubscriptionKind::Trial) => "пробная",
        Ok(SubscriptionKind::Gift) => "подарочная",
        Ok(SubscriptionKind::Promo) => "по промокоду",
        Ok(SubscriptionKind::Manual) => "выдана вручную",
        Ok(SubscriptionKind::Custom) | Err(_) => "особая",
    }
}

fn renewal_word(state: &State) -> String {
    match state.days.filter(|_| state.on) {
        Some(days) => format!("на {}", format::days(days)),
        None if state.on => "включено".into(),
        None => "выключено".into(),
    }
}

pub fn period_text(username: &str, tariff: &str, want: u32, got: u32) -> String {
    format!(
        "Подписка {username}: в старой панели автопродление шло на {}, а у тарифа «{tariff}» здесь такого срока нет. Автопродление будет на {}: сверьте в карточке клиента",
        format::days(want),
        format::days(got)
    )
}

pub fn deleted_text(username: &str, tariff: &str, until: DateTime<Utc>) -> String {
    format!(
        "Подписка {username} на тарифе «{tariff}», который вы здесь удалили. Заново его не создаём: подписка перенесётся и доработает до {}, но продлить её на этом тарифе нельзя, автопродление будет выключено. Переведите клиента на другой тариф",
        until.format("%d.%m.%Y")
    )
}

impl Case<'_> {
    pub fn step(
        &self,
        until: DateTime<Utc>,
        days: impl Fn(Option<i64>, Option<u32>) -> Option<u32>,
    ) -> Step {
        let here = &self.here.state;
        if self.here.paid {
            return Step {
                next: here.clone(),
                mark: self.put.cloned(),
                lines: Vec::new(),
            };
        }
        if let Some(handed) = self.handed {
            return self.hand_over(handed);
        }
        match self.put {
            Some(put) => self.update(put, false, until, days),
            None => self.compare(days),
        }
    }

    pub fn refresh(
        &self,
        until: DateTime<Utc>,
        days: impl Fn(Option<i64>, Option<u32>) -> Option<u32>,
    ) -> Option<Refresh> {
        if self.here.paid || self.handed.is_some() || self.put.is_some() {
            return None;
        }
        let here = &self.here.state;
        let mut step = self.update(here, true, until, days);
        if step.next == *here {
            return Some(Refresh { step, change: None });
        }
        let notes = std::mem::take(&mut step.lines)
            .into_iter()
            .map(|line| Line {
                code: line.code,
                text: match (line.code, self.want.asked) {
                    ("tariff_deleted", _) => format!(
                        "Этот тариф вы здесь удалили: подписка доработает до {}, но продлить её на нём нельзя. Переведите клиента на другой тариф",
                        until.format("%d.%m.%Y")
                    ),
                    ("autorenew_period", Some(asked)) => format!(
                        "В старой панели автопродление шло на {}, такого срока у тарифа здесь нет",
                        format::days(asked)
                    ),
                    _ => line.text,
                },
            })
            .collect();
        let change = Change {
            text: self.difference(&step.next),
            notes,
        };
        Some(Refresh {
            step,
            change: Some(change),
        })
    }

    fn difference(&self, next: &State) -> String {
        let here = &self.here.state;
        let mut parts = Vec::new();
        if next.tariff != here.tariff {
            parts.push(format!(
                "тариф {} → «{}»",
                match &self.here.tariff_name {
                    Some(name) => format!("«{name}»"),
                    None => "не указан".into(),
                },
                self.want_name
            ));
        }
        if next.kind != here.kind {
            parts.push(format!(
                "вид: {} → {}",
                kind_word(&here.kind),
                kind_word(&next.kind)
            ));
        }
        if next.devices() != here.devices() {
            let priced = here.price.is_some() || next.price.is_some();
            let shown = |state: &State, currency: Currency| match (state.limit, state.price) {
                (Some(limit), _) => format!("всего {limit}"),
                (None, _) if !priced => format!("доп. {}", state.extra),
                (None, None) => format!("доп. {} по цене тарифа", state.extra),
                (None, Some(0)) => format!("доп. {} бесплатно", state.extra),
                (None, Some(price)) => format!(
                    "доп. {} по {}",
                    state.extra,
                    format::money_exact(Money::new(price, currency))
                ),
            };
            parts.push(format!(
                "устройства: {} → {}",
                shown(here, self.here.currency.unwrap_or(self.currency)),
                shown(next, self.currency)
            ));
        }
        let (was, now) = (renewal_word(here), renewal_word(next));
        if was != now {
            parts.push(format!("автопродление: {was} → {now}"));
        }
        parts.join("; ")
    }

    fn hand_over(&self, who: Handed<'_>) -> Step {
        let mut next = self.here.state.clone();
        let mut mark = self.put.cloned();
        let stops = next.on && mark.as_ref().is_some_and(|put| put.on);
        if stops {
            next.on = false;
            if let Some(mark) = &mut mark {
                mark.on = false;
            }
        }
        let tail = if stops {
            "автопродление выключится, чтобы не списывать деньги с прежнего"
        } else if next.on {
            "автопродление у неё включено, перенос его не меняет"
        } else {
            "автопродление выключено"
        };
        Step {
            lines: vec![Line {
                code: "subscription_owner",
                text: format!(
                    "Подписка {}: в старой панели она теперь у клиента {}, а здесь осталась у клиента {}. Тариф и устройства не меняем, {tail}. Сверьте обоих клиентов",
                    self.username, who.there, who.here
                ),
            }],
            next,
            mark,
        }
    }

    fn update(
        &self,
        put: &State,
        anew: bool,
        until: DateTime<Utc>,
        days: impl Fn(Option<i64>, Option<u32>) -> Option<u32>,
    ) -> Step {
        let here = &self.here.state;
        let want = self.want;
        let mut next = here.clone();
        let mut mark = put.clone();
        let mut lines = Vec::new();
        let mut missed: Vec<String> = Vec::new();
        let mut said: Vec<String> = Vec::new();

        let ours = here.plan() == put.plan();
        let moves = want.tariff.is_some() && want.tariff != here.tariff;
        let waits =
            moves && self.doubt.is_some() && put.tariff.is_some_and(|t| self.family.contains(&t));
        if ours && want.tariff.is_some() {
            if !waits {
                next.tariff = want.tariff;
            }
            next.kind = want.kind.clone();
            mark.tariff = next.tariff;
            mark.kind = next.kind.clone();
        } else if moves && !waits && want.tariff != put.tariff {
            missed.push(format!("тариф «{}»", self.want_name));
        }
        if let Some(doubt) = self.doubt.filter(|_| moves && ours) {
            let tail = if waits {
                ". Здесь тариф не меняли"
            } else {
                ""
            };
            lines.push(Line {
                code: "variant_unclear",
                text: format!("Тариф «{}»: {doubt}{tail}", self.want_name),
            });
        }
        let moved = next.tariff != here.tariff;
        let picked = here.days != put.days;
        if moved {
            next.days = days(next.tariff, here.days.filter(|_| picked));
            if !picked {
                mark.days = next.days;
            }
            if self.want_deleted {
                lines.push(Line {
                    code: "tariff_deleted",
                    text: deleted_text(self.username, self.want_name, until),
                });
            }
        }

        let on_ours = here.on == put.on;
        let term = if moved {
            next.days
        } else {
            days(next.tariff, None)
        };
        let same = !anew && put.on && put.asked == want.asked;
        if !want.on {
            if on_ours {
                next.on = false;
            }
            if here.on && !next.on && (picked || !ours) {
                said.push(format!(
                    "в старой панели автопродление выключили, поэтому оно выключено и здесь, хотя {} здесь меняли",
                    if ours { "его срок" } else { "тариф" }
                ));
            }
        } else if moved && term.is_none() {
            next.on = false;
        } else if moved && picked && here.on {
            said.push(format!(
                "тариф в старой панели сменили на «{}», он сменится и здесь. Срок автопродления здесь выбирали отдельно, поэтому {} {}",
                self.want_name,
                if next.days == here.days {
                    "он останется прежним:"
                } else {
                    "из сроков нового тарифа взят подходящий к нему:"
                },
                format::days(next.days.unwrap_or_default())
            ));
        } else if here.on && (!moved || !on_ours) && (same || next.days == term) {
        } else if on_ours && ours && !picked && term.is_some() {
            next.on = true;
            next.days = term;
            mark.days = term;
            if let (Some(asked), Some(got)) = (want.asked, term)
                && asked != got
            {
                let tariff = if moved {
                    self.want_name
                } else {
                    self.here.tariff_name.as_deref().unwrap_or(self.want_name)
                };
                lines.push(Line {
                    code: "autorenew_period",
                    text: period_text(self.username, tariff, asked, got),
                });
            }
        } else if !(same || ours && on_ours && term.is_none()) {
            missed.push(match want.asked {
                Some(days) => format!("автопродление на {}", format::days(days)),
                None => "автопродление".into(),
            });
        }
        if on_ours {
            mark.on = next.on;
            mark.asked = want.asked;
        }

        if want.devices() != here.devices() {
            if ours && here.devices() == put.devices() {
                next.set_devices(want);
                mark.set_devices(want);
            } else if want.devices() != put.devices() {
                missed.push("доп. устройства или их цена".into());
            }
        }
        if !missed.is_empty() {
            said.push(format!(
                "в старой панели после прошлого переноса изменилось: {}. Здесь это уже меняли, поэтому не перенесено",
                missed.join(", ")
            ));
        }
        if !said.is_empty() {
            lines.push(Line {
                code: "subscription_changed",
                text: format!(
                    "Подписка {}: {}. Сверьте в карточке клиента",
                    self.username,
                    said.join(". Кроме того, ")
                ),
            });
        }
        Step {
            next,
            mark: Some(mark),
            lines,
        }
    }

    fn compare(&self, days: impl Fn(Option<i64>, Option<u32>) -> Option<u32>) -> Step {
        let here = &self.here.state;
        let want = self.want;
        let term = days(want.tariff, None).filter(|_| want.on);
        let mut parts = Vec::new();
        if want.tariff.is_some() && want.tariff != here.tariff {
            parts.push(format!(
                "тариф «{}», здесь {}",
                self.want_name,
                match &self.here.tariff_name {
                    Some(name) => format!("«{name}»"),
                    None => "тарифа нет".into(),
                }
            ));
        }
        let shown = |days: Option<u32>| match days {
            Some(days) => format!("автопродление на {}", format::days(days)),
            None => "автопродление выключено".to_string(),
        };
        let now = here.days.filter(|_| here.on);
        if term != now {
            parts.push(format!("{}, здесь {}", shown(term), shown(now)));
        }
        let twin = parts.is_empty()
            && want.tariff.is_some()
            && here.plan() == want.plan()
            && here.devices() == want.devices();
        let lines = if parts.is_empty() {
            Vec::new()
        } else {
            vec![Line {
                code: "subscription_differs",
                text: format!(
                    "Подписка {} уже была здесь, поэтому её не меняли. В старой панели {}. Сверьте в карточке клиента",
                    self.username,
                    parts.join("; ")
                ),
            }]
        };
        let mut mark = here.clone();
        mark.asked = want.asked;
        Step {
            next: here.clone(),
            mark: twin.then_some(mark),
            lines,
        }
    }
}

pub struct Gone<'a> {
    pub old_ids: Vec<&'a str>,
    pub id: i64,
    pub client: i64,
    pub text: String,
}

pub fn lost<'a>(
    legacy: &Legacy,
    map: &'a HashMap<String, (i64, Value)>,
    occupied: &HashSet<i64>,
) -> Vec<(&'a str, i64)> {
    let present: HashSet<&str> = legacy
        .subscriptions
        .iter()
        .map(|s| s.old_id.as_str())
        .collect();
    let clients: HashSet<&str> = legacy.clients.iter().map(|c| c.old_id.as_str()).collect();
    let mut rows: Vec<_> = map
        .iter()
        .filter(|(old, (id, data))| {
            !present.contains(old.as_str())
                && !occupied.contains(id)
                && mark(data).is_some_and(|put| put.on)
                && data
                    .get(CLIENT)
                    .and_then(Value::as_str)
                    .is_some_and(|client| clients.contains(client))
        })
        .map(|(old, (id, _))| (old.as_str(), *id))
        .collect();
    rows.sort_by_key(|(old, _)| (old.starts_with("client:"), *old));
    rows
}

pub fn gone<'a>(lost: &[(&'a str, i64)], here: &HashMap<i64, Standing>) -> Vec<Gone<'a>> {
    let mut found: BTreeMap<i64, Gone<'a>> = BTreeMap::new();
    for (old, id) in lost.iter().copied() {
        let Some(at) = here.get(&id).filter(|at| at.state.on && !at.paid) else {
            continue;
        };
        found
            .entry(id)
            .or_insert_with(|| Gone {
                old_ids: Vec::new(),
                id,
                client: at.client,
                text: format!(
                    "Подписки {} у клиента в новой копии нет: в старой панели её удалили, скрыли или подарили. Автопродление здесь выключится, сама подписка останется как есть",
                    at.username.as_deref().unwrap_or("без имени")
                ),
            })
            .old_ids
            .push(old);
    }
    found.into_values().collect()
}
