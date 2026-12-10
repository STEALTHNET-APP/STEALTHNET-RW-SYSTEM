use super::client_filter::{SqlArg, SqlArgs};
use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Days, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

pub const PATH_GRACE_DAYS: i64 = 3;
pub const PATH_SILENT_MINUTES: i64 = 60;
pub const PATH_TEXT_MAX: usize = 520;
pub const PURCHASE_CHANNELS: [&str; 3] = ["bot", "cabinet", "miniapp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathStop {
    Came,
    Tried,
    Connected,
    Free,
    Nosub,
    Early,
    Lapsed,
    EarlyTwice,
    LapsedTwice,
    Loyal,
    Opened,
    Picked,
    Checkout,
    Invoice,
}

impl PathStop {
    pub const ALL: [PathStop; 14] = [
        PathStop::Came,
        PathStop::Tried,
        PathStop::Connected,
        PathStop::Free,
        PathStop::Nosub,
        PathStop::Early,
        PathStop::Lapsed,
        PathStop::EarlyTwice,
        PathStop::LapsedTwice,
        PathStop::Loyal,
        PathStop::Opened,
        PathStop::Picked,
        PathStop::Checkout,
        PathStop::Invoice,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            PathStop::Came => "came",
            PathStop::Tried => "tried",
            PathStop::Connected => "connected",
            PathStop::Free => "free",
            PathStop::Nosub => "nosub",
            PathStop::Early => "early",
            PathStop::Lapsed => "lapsed",
            PathStop::EarlyTwice => "early_twice",
            PathStop::LapsedTwice => "lapsed_twice",
            PathStop::Loyal => "loyal",
            PathStop::Opened => "opened",
            PathStop::Picked => "picked",
            PathStop::Checkout => "checkout",
            PathStop::Invoice => "invoice",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        PathStop::ALL.into_iter().find(|s| s.as_str() == value)
    }

    pub const fn title(self) -> &'static str {
        match self {
            PathStop::Came => "пришли и ничего не сделали",
            PathStop::Tried => "взяли пробный период, но не подключились",
            PathStop::Connected => "подключались, но не оплатили",
            PathStop::Free => "пока пользуются бесплатно",
            PathStop::Nosub => "заплатили, но подписку не купили",
            PathStop::Early => "оплатили, срок ещё идёт",
            PathStop::Lapsed => "оплатили один раз и не продлили",
            PathStop::EarlyTwice => "продлили, срок ещё идёт",
            PathStop::LapsedTwice => "продлили один раз и ушли",
            PathStop::Loyal => "заплатили три раза и больше",
            PathStop::Opened => "открыли тарифы, но не выбрали",
            PathStop::Picked => "выбрали тариф, но не дошли до оплаты",
            PathStop::Checkout => "дошли до оплаты, но не создали счёт",
            PathStop::Invoice => "создали счёт, но не оплатили",
        }
    }

    pub const fn purchase_step(self) -> Option<i64> {
        match self {
            PathStop::Opened => Some(1),
            PathStop::Picked => Some(2),
            PathStop::Checkout => Some(3),
            PathStop::Invoice => Some(4),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathScope {
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(default)]
    pub offset: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tariff: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientPath {
    pub stop: PathStop,
    #[serde(flatten)]
    pub scope: PathScope,
}

pub trait PathArgs {
    fn int(&mut self, value: i64) -> String;
    fn text(&mut self, value: &str) -> String;
    fn time(&mut self, value: DateTime<Utc>) -> String;
}

impl PathArgs for SqlArgs {
    fn int(&mut self, value: i64) -> String {
        self.push(SqlArg::Int(value))
    }

    fn text(&mut self, value: &str) -> String {
        self.push(SqlArg::Text(value.to_string()))
    }

    fn time(&mut self, value: DateTime<Utc>) -> String {
        self.push(SqlArg::Time(value))
    }
}

fn midnight(day: NaiveDate, offset: i32) -> Option<DateTime<Utc>> {
    let zone = FixedOffset::east_opt(offset.checked_mul(60)?)?;
    zone.from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
        .single()
        .map(|at| at.with_timezone(&Utc))
}

impl PathScope {
    pub fn check(&self) -> Result<(), String> {
        if self.from > self.to {
            return Err("Путь клиента: начало периода позже конца".into());
        }
        if midnight(self.from, self.offset).is_none()
            || self
                .to
                .checked_add_days(Days::new(1))
                .and_then(|day| midnight(day, self.offset))
                .is_none()
        {
            return Err("Путь клиента: период указан неверно".into());
        }
        let long = [&self.source, &self.channel]
            .into_iter()
            .flatten()
            .any(|text| text.len() > PATH_TEXT_MAX);
        if long {
            return Err("Путь клиента: источник указан неверно".into());
        }
        Ok(())
    }

    fn bounds(&self) -> StoreResult<(DateTime<Utc>, DateTime<Utc>)> {
        let start = midnight(self.from, self.offset);
        let end = self
            .to
            .checked_add_days(Days::new(1))
            .and_then(|day| midnight(day, self.offset));
        start
            .zip(end)
            .ok_or_else(|| StoreError::Invalid("дата вне допустимого диапазона".into()))
    }

    fn source_cond(&self, args: &mut impl PathArgs) -> String {
        let Some(source) = self
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return "true".into();
        };
        match source {
            "ref" | "gift" | "none" => format!("ac.source_type = '{source}'"),
            _ => {
                if let Some(rest) = source.strip_prefix("utm:") {
                    let (key, campaign) = match rest.split_once('/') {
                        Some((key, campaign)) => (key, Some(campaign).filter(|c| !c.is_empty())),
                        None => (rest, None),
                    };
                    let mut cond = format!(
                        "ac.source_type = 'utm' AND ac.source_key = {}",
                        args.text(key)
                    );
                    if let Some(campaign) = campaign {
                        cond.push_str(&format!(" AND ac.utm_campaign = {}", args.text(campaign)));
                    }
                    cond
                } else if let Some(id) = source.strip_prefix("promo:") {
                    format!(
                        "ac.source_type = 'promo' AND ac.source_key = {}",
                        args.text(id)
                    )
                } else {
                    "true".into()
                }
            }
        }
    }

    fn tariff_cond(&self, args: &mut impl PathArgs, column: &str) -> String {
        let mut parts = Vec::new();
        if let Some(id) = self.tariff {
            parts.push(format!("{column} = {}", args.int(id)));
        }
        if let Some(id) = self.category {
            parts.push(format!(
                "{column} IN (SELECT pt.id FROM tariffs pt WHERE pt.category_id = {})",
                args.int(id)
            ));
        }
        if parts.is_empty() {
            "true".into()
        } else {
            parts.join(" AND ")
        }
    }

    pub fn journey(&self, args: &mut impl PathArgs, now: DateTime<Utc>) -> StoreResult<String> {
        let (start, end) = self.bounds()?;
        let s = args.time(start);
        let e = args.time(end);
        let n = args.time(now);
        let g = args.time(now - Duration::days(PATH_GRACE_DAYS));
        let source = self.source_cond(args);
        let tariff = self.tariff_cond(args, "t1.tariff_id");
        let channel = match self.channel.as_deref() {
            Some("cabinet") => "ac.reg_channel = 'web'".into(),
            Some("bot" | "miniapp" | "admin") => format!(
                "ac.reg_channel = {}",
                args.text(self.channel.as_deref().unwrap_or_default())
            ),
            _ => "true".into(),
        };
        Ok(format!(
            "SELECT ac.client_id, ac.created_at, ac.trial_at, ac.connected_at, ac.first_paid_at, \
               t1.paid_at AS p1, t1.ends_at AS e1, t2.paid_at AS p2, t2.ends_at AS e2, t3.paid_at AS p3, \
               CASE WHEN t3.client_id IS NOT NULL THEN 'loyal' \
                 WHEN t2.client_id IS NOT NULL THEN CASE WHEN t2.ends_at < {g} THEN 'lapsed_twice' ELSE 'early_twice' END \
                 WHEN t1.client_id IS NOT NULL THEN CASE WHEN t1.ends_at < {g} THEN 'lapsed' ELSE 'early' END \
                 WHEN ac.first_paid_at IS NOT NULL THEN 'nosub' \
                 WHEN ac.connected_at IS NOT NULL THEN CASE WHEN EXISTS (SELECT 1 FROM subscriptions ps \
                   WHERE ps.client_id = ac.client_id AND ps.ended_at IS NULL \
                     AND COALESCE(ps.status, 'active') IN ('active', 'limited') \
                     AND (ps.expire_at IS NULL OR ps.expire_at > {n})) THEN 'free' ELSE 'connected' END \
                 WHEN ac.trial_at IS NOT NULL THEN 'tried' ELSE 'came' END AS stop \
             FROM analytics_clients ac \
             LEFT JOIN analytics_terms t1 ON t1.client_id = ac.client_id AND t1.number = 1 \
             LEFT JOIN analytics_terms t2 ON t2.client_id = ac.client_id AND t2.number = 2 \
             LEFT JOIN analytics_terms t3 ON t3.client_id = ac.client_id AND t3.number = 3 \
             WHERE ac.created_at >= {s} AND ac.created_at < {e} AND NOT ac.deleted \
               AND {source} AND {channel} AND {tariff}"
        ))
    }

    pub fn purchases(&self, args: &mut impl PathArgs) -> StoreResult<String> {
        let (start, end) = self.bounds()?;
        let start = self.since.map_or(start, |since| since.max(start));
        let s = args.time(start);
        let e = args.time(end);
        let source = if self.source.as_deref().is_none_or(|s| s.trim().is_empty()) {
            "true".to_string()
        } else {
            format!(
                "EXISTS (SELECT 1 FROM analytics_clients ac WHERE ac.client_id = ev.client_id AND {})",
                self.source_cond(args)
            )
        };
        let tariff = self.tariff_cond(args, "ev.tariff_id");
        let channel = match self.channel.as_deref().filter(|c| !c.is_empty()) {
            Some(channel) => format!("ev.channel = {}", args.text(channel)),
            None => "true".into(),
        };
        let bought = if self.again {
            "t.paid_at < ev.at - interval '1 minute'"
        } else {
            "(t.paid_at IS NULL OR t.paid_at >= ev.at - interval '1 minute')"
        };
        Ok(format!(
            "SELECT ev.client_id, ev.channel, max(ev.step) AS step, min(ev.at) AS first_at, max(ev.at) AS last_at \
             FROM (SELECT ps.client_id, ps.channel, ps.step::int AS step, ps.at, ps.tariff_id FROM purchase_steps ps \
                 WHERE ps.at >= {s} AND ps.at < {e} \
               UNION ALL SELECT a.client_id, a.channel, \
                 CASE WHEN a.status IN ('paid', 'partially_refunded', 'refunded') THEN 5 ELSE 4 END, a.created_at, a.tariff_id \
                 FROM analytics_attempts a WHERE a.kind IN ('new', 'renewal', 'change') AND a.created_at >= {s} AND a.created_at < {e} \
               UNION ALL SELECT b.client_id, b.channel, 5, b.paid_at, b.tariff_id FROM analytics_payments b \
                 WHERE b.provider = 'balance' AND b.kind IN ('new', 'renewal', 'change') \
                   AND b.paid_at >= {s} AND b.paid_at < {e}) ev \
             LEFT JOIN analytics_terms t ON t.client_id = ev.client_id AND t.number = 1 \
             WHERE ev.channel IN ('bot', 'cabinet', 'miniapp') AND {bought} \
               AND EXISTS (SELECT 1 FROM analytics_clients lc WHERE lc.client_id = ev.client_id AND NOT lc.deleted) \
               AND {source} AND {tariff} AND {channel} \
             GROUP BY 1, 2"
        ))
    }

    pub fn stopped(args: &mut impl PathArgs, rows: &str, now: DateTime<Utc>) -> String {
        let quiet = args.time(now - Duration::minutes(PATH_SILENT_MINUTES));
        format!(
            "SELECT u.client_id, max(u.step) AS step, max(u.last_at) AS at FROM {rows} u GROUP BY u.client_id \
             HAVING max(u.step) < 5 AND max(u.last_at) < {quiet} \
               AND NOT EXISTS (SELECT 1 FROM analytics_spans sp WHERE sp.client_id = u.client_id \
                 AND sp.paid_at >= min(u.first_at))"
        )
    }

    pub fn stopped_purchases(
        &self,
        args: &mut impl PathArgs,
        now: DateTime<Utc>,
    ) -> StoreResult<String> {
        let rows = self.purchases(args)?;
        Ok(PathScope::stopped(args, &format!("({rows})"), now))
    }
}

impl ClientPath {
    pub fn clients(&self, args: &mut impl PathArgs, now: DateTime<Utc>) -> StoreResult<String> {
        Ok(match self.stop.purchase_step() {
            Some(step) => format!(
                "SELECT w.client_id FROM ({}) w WHERE w.step = {step}",
                self.scope.stopped_purchases(args, now)?
            ),
            None => format!(
                "SELECT w.client_id FROM ({}) w WHERE w.stop = '{}'",
                self.scope.journey(args, now)?,
                self.stop.as_str()
            ),
        })
    }

    pub fn condition(&self, args: &mut impl PathArgs, now: DateTime<Utc>) -> StoreResult<String> {
        let day = args.time(now - Duration::days(1));
        Ok(format!(
            "(EXISTS (SELECT 1 FROM analytics_state pa WHERE pa.id AND pa.refreshed_at > {day}) \
             AND c.id IN ({}))",
            self.clients(args, now)?
        ))
    }

    pub fn describe(&self) -> String {
        let mut out = vec![format!("путь клиента: {}", self.stop.title())];
        let day = |day: NaiveDate| day.format("%d.%m.%Y").to_string();
        let range = format!("{}–{}", day(self.scope.from), day(self.scope.to));
        out.push(if self.stop.purchase_step().is_some() {
            let kind = if self.scope.again {
                "продление"
            } else {
                "первая покупка"
            };
            format!("{kind}, {range}")
        } else {
            format!("пришли {range}")
        });
        if let Some(source) = &self.scope.source {
            let text = match source.as_str() {
                "ref" => "рефералы".into(),
                "gift" => "подарки".into(),
                "none" => "без источника".into(),
                other => other
                    .strip_prefix("utm:")
                    .map(|s| format!("метка {s}"))
                    .unwrap_or_else(|| "промо-ссылка".into()),
            };
            out.push(text);
        }
        if let Some(channel) = &self.scope.channel {
            out.push(
                match channel.as_str() {
                    "bot" => "бот",
                    "miniapp" => "мини-приложение",
                    "cabinet" => "кабинет",
                    _ => "другой канал",
                }
                .into(),
            );
        }
        if self.scope.tariff.is_some() || self.scope.category.is_some() {
            out.push("выбранный тариф".into());
        }
        out.join(", ")
    }
}
