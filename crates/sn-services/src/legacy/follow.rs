use super::model::*;
use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sn_domain::format;
use sn_domain::subscription::SubscriptionKind;
use sn_store::Db;
use std::collections::{BTreeMap, HashMap, HashSet};

const PUT: &str = "put";
const COPY: &str = "copy";
const MADE: &str = "made";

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
}

pub async fn standing(db: &mut impl Db, ids: &[i64]) -> ServiceResult<HashMap<i64, Standing>> {
    let rows: Vec<StandingRow> = sqlx::query_as(
        "SELECT s.id, s.client_id, s.remna_username, t.name AS tariff_name, s.tariff_id, s.kind, \
         s.autorenew_enabled, p.days, s.extra_devices, s.device_limit, s.device_price_minor, \
         EXISTS (SELECT 1 FROM orders o WHERE o.subscription_id = s.id AND o.paid_at IS NOT NULL \
             AND o.kind <> 'admin_grant' AND o.intent ->> 'type' <> 'imported') AS paid \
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
                state,
            };
            (row.id, standing)
        })
        .collect())
}

pub fn mark(data: &Value) -> Option<State> {
    serde_json::from_value(data.get(PUT)?.clone()).ok()
}

pub struct Marks {
    by_old: HashMap<String, (i64, State)>,
    by_id: HashMap<i64, State>,
}

impl Marks {
    pub fn of(map: &HashMap<String, (i64, Value)>) -> Self {
        let mut rows: Vec<(&String, i64, State)> = map
            .iter()
            .filter_map(|(old, (id, data))| Some((old, *id, mark(data)?)))
            .collect();
        rows.sort_by_key(|(old, _, _)| (!old.starts_with("client:"), *old));
        Marks {
            by_id: rows.iter().map(|(_, id, put)| (*id, put.clone())).collect(),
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

    pub fn known(map: &HashMap<String, (i64, Value)>) -> Self {
        let newest = |key: &str| {
            map.values()
                .filter_map(|(_, data)| data.get(key)?.as_str()?.parse().ok())
                .max()
        };
        Age {
            latest: newest(COPY),
            made: newest(MADE),
        }
    }

    pub fn older_than(&self, known: &Age) -> bool {
        let before = |a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>| matches!((a, b), (Some(a), Some(b)) if a < b);
        before(self.latest, known.latest) || before(self.made, known.made)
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

pub struct Case<'a> {
    pub username: &'a str,
    pub here: &'a Standing,
    pub put: Option<&'a State>,
    pub want: &'a State,
    pub want_name: &'a str,
    pub want_deleted: bool,
    pub doubt: Option<&'a str>,
    pub family: &'a HashSet<i64>,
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
    pub fn step(&self, until: DateTime<Utc>, days: impl Fn(Option<i64>) -> Option<u32>) -> Step {
        let here = &self.here.state;
        if self.here.paid {
            return Step {
                next: here.clone(),
                mark: self.put.cloned(),
                lines: Vec::new(),
            };
        }
        match self.put {
            Some(put) => self.update(put, until, days),
            None => self.compare(days),
        }
    }

    fn update(
        &self,
        put: &State,
        until: DateTime<Utc>,
        days: impl Fn(Option<i64>) -> Option<u32>,
    ) -> Step {
        let here = &self.here.state;
        let want = self.want;
        let mut next = here.clone();
        let mut mark = put.clone();
        let mut lines = Vec::new();
        let mut missed: Vec<String> = Vec::new();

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
        if moved {
            next.days = days(next.tariff);
            mark.days = next.days;
            if self.want_deleted {
                lines.push(Line {
                    code: "tariff_deleted",
                    text: deleted_text(self.username, self.want_name, until),
                });
            }
        }

        let on_ours = here.on == put.on;
        let term = days(next.tariff);
        let on = want.on && term.is_some();
        let same = put.on && put.asked == want.asked;
        if !on {
            if on_ours {
                next.on = false;
            }
        } else if !(same && here.on && !moved) {
            if on_ours && ours && here.days == put.days {
                next.on = true;
                next.days = term;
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
            } else if !same {
                missed.push(match want.asked {
                    Some(days) => format!("автопродление на {}", format::days(days)),
                    None => "автопродление".into(),
                });
            }
        }
        if on_ours {
            mark.on = next.on;
            mark.asked = want.asked;
        }
        if here.days == put.days || moved {
            mark.days = next.days;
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
            lines.push(Line {
                code: "subscription_changed",
                text: format!(
                    "Подписка {}: в старой панели после прошлого переноса изменилось: {}. Здесь её уже меняли, поэтому это не перенесено: сверьте в карточке клиента",
                    self.username,
                    missed.join(", ")
                ),
            });
        }
        Step {
            next,
            mark: Some(mark),
            lines,
        }
    }

    fn compare(&self, days: impl Fn(Option<i64>) -> Option<u32>) -> Step {
        let here = &self.here.state;
        let want = self.want;
        let term = days(want.tariff).filter(|_| want.on);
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

pub fn gone<'a>(
    legacy: &Legacy,
    map: &'a HashMap<String, (i64, Value)>,
    here: &HashMap<i64, Standing>,
    clients: &HashSet<i64>,
    occupied: &HashSet<i64>,
) -> Vec<Gone<'a>> {
    let present: HashSet<&str> = legacy
        .subscriptions
        .iter()
        .map(|s| s.old_id.as_str())
        .collect();
    let mut found: BTreeMap<i64, Gone<'a>> = BTreeMap::new();
    let mut rows: Vec<_> = map
        .iter()
        .filter(|(old, (id, data))| {
            !present.contains(old.as_str())
                && !occupied.contains(id)
                && mark(data).is_some_and(|put| put.on)
        })
        .map(|(old, (id, _))| (old.as_str(), *id))
        .collect();
    rows.sort_by_key(|(old, _)| (old.starts_with("client:"), *old));
    for (old, id) in rows {
        let Some(at) = here
            .get(&id)
            .filter(|at| at.state.on && !at.paid && clients.contains(&at.client))
        else {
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
