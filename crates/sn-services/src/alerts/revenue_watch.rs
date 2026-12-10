use super::{Alert, AlertsOps, escape};
use crate::error::ServiceResult;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::alerts::{AlertKind, AlertsConfig};
use sn_domain::format;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_modules::catalog::analytics::labels;
use sn_modules::context::CoreApi;
use sn_store::{Db, LockSpace};
use std::collections::BTreeMap;

pub const REVENUE_BELOW_KEY: &str = "alerts.revenue_below";
pub(super) const MONEY_PATH: &str = "/admin/money";
const ANALYTICS_PATH: &str = "/admin/modules/analytics";
const STATE_KEY: &str = "alerts.revenue";
const LOCK_REVENUE: i64 = 2;
const HOURS: std::ops::Range<u32> = 10..23;
const CHECK_MINUTES: i64 = 15;
const WEEKS_MIN: i64 = 3;
const WEEKS_MAX: i64 = 6;
const NEAR_DAYS: i64 = 7;
const PAYS_MIN: i64 = 10;
const PAYS_MANY: i64 = 40;
const PAYS_SPREAD: f64 = 2.5;
const REPEAT_DAYS: i64 = 2;
const REPEAT_SHARE: f64 = 0.75;
const REPEAT_HOURS: i64 = 12;
const CAUSE_SHARE: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevenueBelow {
    Third,
    #[default]
    Half,
    TwoThirds,
}

impl RevenueBelow {
    const fn share(self) -> f64 {
        match self {
            RevenueBelow::Third => 1.0 / 3.0,
            RevenueBelow::Half => 0.5,
            RevenueBelow::TwoThirds => 2.0 / 3.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Cut {
    Provider,
    Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sold {
    pub day: NaiveDate,
    pub provider: String,
    pub kind: String,
    pub minor: i64,
    pub pays: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cause {
    pub cut: Cut,
    pub key: String,
    pub minor: i64,
    pub usual_minor: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Low {
    pub minor: i64,
    pub usual_minor: i64,
    pub cause: Option<Cause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Sent {
    pub day: NaiveDate,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Watch {
    #[serde(default)]
    checked_at: Option<DateTime<Utc>>,
    #[serde(default)]
    sent: Vec<Sent>,
}

fn median(mut values: Vec<i64>) -> i64 {
    values.sort_unstable();
    let n = values.len();
    match n {
        0 => 0,
        _ if n % 2 == 1 => values[n / 2],
        _ => (values[n / 2 - 1] + values[n / 2]) / 2,
    }
}

pub(super) fn usual_days(today: NaiveDate, first: NaiveDate) -> Vec<NaiveDate> {
    let weeks = ((today - first).num_days() / 7).min(WEEKS_MAX);
    if weeks < WEEKS_MIN {
        return Vec::new();
    }
    (1..=weeks)
        .map(|week| today - Duration::days(7 * week))
        .collect()
}

pub(super) fn low(
    sold: &[Sold],
    today: NaiveDate,
    first: NaiveDate,
    below: RevenueBelow,
    sent: &[Sent],
) -> Option<Low> {
    let days = usual_days(today, first);
    if days.is_empty() {
        return None;
    }
    let total = |day: NaiveDate| -> (i64, i64) {
        sold.iter()
            .filter(|one| one.day == day)
            .fold((0, 0), |acc, one| (acc.0 + one.minor, acc.1 + one.pays))
    };
    let (minor, pays) = total(today);
    let usual_minor = median(days.iter().map(|day| total(*day).0).collect());
    let usual_pays = median(days.iter().map(|day| total(*day).1).collect());
    if usual_pays < PAYS_MIN || minor as f64 >= usual_minor as f64 * below.share() {
        return None;
    }
    let spread = PAYS_SPREAD * (usual_pays as f64).sqrt();
    if usual_pays < PAYS_MANY && pays as f64 + spread > usual_pays as f64 {
        return None;
    }
    if days.iter().any(|day| total(*day).0 <= minor) {
        return None;
    }
    let mut near: Vec<i64> = (1..=NEAR_DAYS)
        .map(|back| total(today - Duration::days(back)).0)
        .collect();
    near.sort_unstable();
    if minor >= near[1] {
        return None;
    }
    let repeated = sent
        .iter()
        .filter(|one| one.day < today && (today - one.day).num_days() <= REPEAT_DAYS)
        .any(|one| minor as f64 >= total(one.day).0 as f64 * REPEAT_SHARE);
    if repeated {
        return None;
    }
    Some(Low {
        minor,
        usual_minor,
        cause: cause(sold, today, &days, usual_minor - minor),
    })
}

fn cause(sold: &[Sold], today: NaiveDate, days: &[NaiveDate], gap: i64) -> Option<Cause> {
    let mut best: Option<Cause> = None;
    for cut in [Cut::Provider, Cut::Kind] {
        let mut keys: BTreeMap<&str, BTreeMap<NaiveDate, i64>> = BTreeMap::new();
        for one in sold {
            let key = match cut {
                Cut::Provider => one.provider.as_str(),
                Cut::Kind => one.kind.as_str(),
            };
            *keys.entry(key).or_default().entry(one.day).or_default() += one.minor;
        }
        if keys.len() < 2 {
            continue;
        }
        for (key, by_day) in keys {
            let at = |day: &NaiveDate| by_day.get(day).copied().unwrap_or(0);
            let (minor, usual_minor) = (at(&today), median(days.iter().map(at).collect()));
            let lost = usual_minor - minor;
            let more = best.as_ref().is_none_or(|b| lost > b.usual_minor - b.minor);
            let others: i64 = sold
                .iter()
                .filter(|one| one.day == today)
                .map(|one| one.minor)
                .sum::<i64>()
                - minor;
            if lost as f64 >= gap as f64 * CAUSE_SHARE && others > 0 && more {
                best = Some(Cause {
                    cut,
                    key: key.to_string(),
                    minor,
                    usual_minor,
                });
            }
        }
    }
    best
}

fn rounded(minor: i64) -> i64 {
    let step = match minor / 100 {
        n if n >= 100_000 => 100_000,
        n if n >= 10_000 => 10_000,
        n if n >= 1_000 => 10_000,
        n if n >= 100 => 1_000,
        _ => 100,
    };
    (minor + step / 2) / step * step
}

pub(super) fn low_text(
    found: &Low,
    currency: Currency,
    at: DateTime<FixedOffset>,
    name: impl Fn(&Cause) -> String,
) -> String {
    let money = |minor: i64| format::money_compact(Money::new(minor, currency));
    let came = match found.minor {
        n if n <= 0 => format!("К {} оплат не было", at.format("%H:%M")),
        n => format!("К {} пришло {}", at.format("%H:%M"), money(n)),
    };
    let mut lines = vec![
        "<b>Выручка ниже обычной</b>".to_string(),
        format!(
            "{came}, обычно к этому часу — около {}",
            money(rounded(found.usual_minor))
        ),
    ];
    if let Some(cause) = &found.cause {
        lines.push(format!(
            "Сильнее всего просело: {} — {} вместо {}",
            escape(&name(cause)),
            money(cause.minor.max(0)),
            money(rounded(cause.usual_minor))
        ));
    }
    lines.join("\n")
}

type SoldRow = (NaiveDate, String, String, String, i64, i64);

impl AlertsOps<'_> {
    pub async fn revenue_below(&self) -> ServiceResult<RevenueBelow> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .settings()
            .get(REVENUE_BELOW_KEY)
            .await?
            .and_then(|raw| serde_json::from_value(raw).ok())
            .unwrap_or_default())
    }

    pub async fn set_revenue_below(
        &self,
        below: RevenueBelow,
        admin: AdminId,
    ) -> ServiceResult<()> {
        if self.revenue_below().await? == below {
            return Ok(());
        }
        let mut conn = self.services.store().conn().await?;
        conn.settings()
            .set_as(REVENUE_BELOW_KEY, &below, Some(admin))
            .await?;
        Ok(())
    }

    pub(super) async fn revenue_low(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        if !config.route(AlertKind::RevenueLow).on {
            return Ok(Vec::new());
        }
        let now = self.services.now();
        let offset = self.services.settings().remna_offset();
        let local = now.with_timezone(&offset);
        if !HOURS.contains(&local.hour()) {
            return Ok(Vec::new());
        }
        let today = local.date_naive();
        let below = self.revenue_below().await?;
        let mut tx = self.services.store().begin().await?;
        if !tx.try_lock(LockSpace::Alerts, LOCK_REVENUE).await? {
            return Ok(Vec::new());
        }
        let mut watch: Watch = tx
            .bot_state()
            .get(STATE_KEY)
            .await?
            .and_then(|raw| serde_json::from_value(raw).ok())
            .unwrap_or_default();
        let done = watch
            .sent
            .iter()
            .any(|one| one.day >= today || now - one.at < Duration::hours(REPEAT_HOURS));
        let early = watch
            .checked_at
            .is_some_and(|at| at <= now && now - at < Duration::minutes(CHECK_MINUTES));
        if done || early {
            return Ok(Vec::new());
        }
        let currency = self.services.settings().currency;
        let found = self
            .sold(&mut tx, currency, local)
            .await?
            .and_then(|(sold, first)| low(&sold, today, first, below, &watch.sent));
        watch.checked_at = Some(now);
        if found.is_some() {
            watch.sent.push(Sent {
                day: today,
                at: now,
            });
            watch
                .sent
                .retain(|one| (today - one.day).num_days() <= NEAR_DAYS);
        }
        tx.bot_state()
            .set(STATE_KEY, &serde_json::json!(watch))
            .await?;
        tx.commit().await?;
        let Some(found) = found else {
            return Ok(Vec::new());
        };
        let titles = self.services.payment_titles();
        let html = low_text(&found, currency, local, |cause| match cause.cut {
            Cut::Provider => format!(
                "оплаты через {}",
                titles
                    .iter()
                    .find(|t| t.provider == cause.key)
                    .map_or(cause.key.as_str(), |t| t.title.as_str())
            ),
            Cut::Kind => cause.key.to_lowercase(),
        });
        let analytics = self.services.modules().is_enabled(ModuleId::Analytics);
        Ok(vec![Alert {
            kind: AlertKind::RevenueLow,
            html,
            path: match analytics {
                true => ANALYTICS_PATH,
                false => MONEY_PATH,
            }
            .to_string(),
        }])
    }

    async fn sold(
        &self,
        db: &mut impl Db,
        currency: Currency,
        local: DateTime<FixedOffset>,
    ) -> ServiceResult<Option<(Vec<Sold>, NaiveDate)>> {
        let offset = *local.offset();
        let today = local.date_naive();
        let first: Option<DateTime<Utc>> =
            sqlx::query_scalar("SELECT min(paid_at) FROM payments WHERE paid_at IS NOT NULL")
                .fetch_one(db.conn())
                .await?;
        let Some(first) = first.map(|at| at.with_timezone(&offset).date_naive()) else {
            return Ok(None);
        };
        if usual_days(today, first).is_empty() {
            return Ok(None);
        }
        let start = (today - Duration::days(7 * WEEKS_MAX))
            .and_hms_opt(0, 0, 0)
            .and_then(|naive| offset.from_local_datetime(&naive).single())
            .map_or_else(|| local.with_timezone(&Utc), |at| at.with_timezone(&Utc));
        let seconds = i64::from(local.num_seconds_from_midnight());
        let rows: Vec<SoldRow> = sqlx::query_as(
            "SELECT x.day, x.provider, x.kind, x.item, sum(x.net)::bigint, \
               (count(*) FILTER (WHERE x.net > 0))::bigint \
             FROM (SELECT (p.paid_at AT TIME ZONE 'UTC' + make_interval(secs => $1)) AS at, \
                     (p.paid_at AT TIME ZONE 'UTC' + make_interval(secs => $1))::date AS day, \
                     p.provider, COALESCE(o.kind, '') AS kind, \
                     CASE WHEN o.kind = 'module' THEN COALESCE(o.intent ->> 'module', '') || ':' || \
                       COALESCE(o.intent ->> 'kind', '') ELSE '' END AS item, \
                     p.amount_minor - p.refunded_minor AS net \
                   FROM payments p LEFT JOIN orders o ON o.id = p.order_id \
                   WHERE p.paid_at >= $2 AND p.paid_at <= $3 AND p.currency = $4 \
                     AND p.status IN ('paid', 'partially_refunded', 'refunded') \
                     AND p.provider <> 'balance') x \
             WHERE x.at - x.day::timestamp <= make_interval(secs => $5) \
               AND (($6::date - x.day) % 7 = 0 OR $6::date - x.day <= $7) \
             GROUP BY 1, 2, 3, 4",
        )
        .bind(f64::from(offset.local_minus_utc()))
        .bind(start)
        .bind(local.with_timezone(&Utc))
        .bind(currency.code())
        .bind(seconds as f64)
        .bind(today)
        .bind(NEAR_DAYS as i32)
        .fetch_all(db.conn())
        .await?;
        let sold = rows
            .into_iter()
            .map(|(day, provider, kind, item, minor, pays)| Sold {
                day,
                provider,
                kind: labels::kind(&kind, &item).1.to_string(),
                minor,
                pays,
            })
            .collect();
        Ok(Some((sold, first)))
    }
}
