use super::auto::{Delay, Trigger, Unit};
use super::{BroadcastError, store};
use crate::catalog::analytics::lists::{NAME, NAME_JOIN};
use crate::catalog::{db_now, installation_currency};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::money::Currency;
use sn_store::{Db, Store, StoreResult};
use std::collections::HashMap;
use std::time::Instant;

pub const SALES_TASK: &str = "sales";
pub const SALES_EVERY_SECS: u64 = 600;
pub const WINDOW_DAYS: i64 = 7;
pub const RECENT_DAYS: i64 = 30;
const SETTLE_DAYS: i64 = 8;
const PORTION: i64 = 50;
const BUDGET_SECS: u64 = 120;
const PAGE: i64 = 50;

const PAID: &str = "p.status IN ('paid', 'partially_refunded', 'refunded') AND p.provider <> 'balance' \
     AND p.amount_minor > 0 AND o.kind <> 'trial'";

const PAYMENTS: &str = "payments p JOIN orders o ON o.id = p.order_id";

const TOUCHES: &str = "SELECT r.broadcast_id, r.client_id, min(r.done_at) AS at FROM broadcast_recipients r \
     WHERE r.broadcast_id = ANY($1) AND r.state = 'sent' AND r.done_at IS NOT NULL GROUP BY 1, 2";

pub const KEPT: &str =
    "p.status IN ('paid', 'partially_refunded', 'refunded') AND p.amount_minor > p.refunded_minor";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Sales {
    pub reached: i64,
    pub buyers: i64,
    pub before: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revenue: Option<i64>,
    pub counting: bool,
}

impl Sales {
    pub fn without_money(mut self) -> Self {
        self.revenue = None;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OnceSales {
    pub id: i64,
    #[serde(flatten)]
    pub sales: Sales,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RuleSales {
    pub id: i64,
    pub total: Sales,
    pub recent: Sales,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Buyer {
    pub client_id: i64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stars: Option<i64>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Buyers {
    pub currency: Currency,
    pub total: i64,
    pub page: i64,
    pub more: bool,
    pub items: Vec<Buyer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Once(i64),
    Rule(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

async fn waiting(db: &mut impl Db, since: DateTime<Utc>) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT b.id FROM broadcasts b LEFT JOIN broadcast_sales s ON s.broadcast_id = b.id \
         WHERE b.contest_message_id IS NULL \
           AND NOT EXISTS (SELECT 1 FROM question_batches l WHERE l.broadcast_id = b.id) \
           AND b.status IN ('sending', 'done', 'canceled') \
           AND (s.broadcast_id IS NULL OR (NOT s.settled AND s.counted_at < $1)) \
         ORDER BY b.id DESC LIMIT $2",
    )
    .bind(since)
    .bind(PORTION)
    .fetch_all(db.conn())
    .await?)
}

async fn count(db: &mut impl Db, ids: &[i64], now: DateTime<Utc>) -> StoreResult<()> {
    let (lo, hi): (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT min(done_at), max(done_at) FROM broadcast_recipients \
         WHERE broadcast_id = ANY($1) AND state = 'sent'",
    )
    .bind(ids)
    .fetch_one(db.conn())
    .await?;
    let window = Duration::days(WINDOW_DAYS);
    let lo = lo.unwrap_or(now);
    let hi = hi.unwrap_or(now);
    sqlx::query(&format!(
        "WITH t AS MATERIALIZED ({TOUCHES}), \
           paid AS MATERIALIZED (SELECT p.client_id, p.paid_at FROM {PAYMENTS} \
             WHERE {PAID} AND p.paid_at >= $2 AND p.paid_at < $3), \
           bought AS (SELECT t.broadcast_id, count(DISTINCT t.client_id) AS clients FROM t \
             JOIN paid ON paid.client_id = t.client_id \
               AND paid.paid_at >= t.at - make_interval(days => {WINDOW_DAYS}) AND paid.paid_at < t.at \
             GROUP BY 1), \
           got AS (SELECT t.broadcast_id, count(*) AS reached, min(t.at) AS first_at, max(t.at) AS last_at \
             FROM t GROUP BY 1) \
         INSERT INTO broadcast_sales (broadcast_id, reached, before_buyers, first_at, last_at, settled, counted_at) \
         SELECT b.id, COALESCE(got.reached, 0), COALESCE(bought.clients, 0), got.first_at, got.last_at, \
           b.status IN ('done', 'canceled') \
             AND COALESCE(got.last_at, b.finished_at, b.started_at, b.created_at) < $4 - make_interval(days => {SETTLE_DAYS}), $4 \
         FROM broadcasts b LEFT JOIN got ON got.broadcast_id = b.id LEFT JOIN bought ON bought.broadcast_id = b.id \
         WHERE b.id = ANY($1) \
         ON CONFLICT (broadcast_id) DO UPDATE SET reached = EXCLUDED.reached, before_buyers = EXCLUDED.before_buyers, \
           first_at = EXCLUDED.first_at, last_at = EXCLUDED.last_at, settled = EXCLUDED.settled, counted_at = EXCLUDED.counted_at"
    ))
    .bind(ids)
    .bind(lo - window)
    .bind(hi)
    .bind(now)
    .execute(db.conn())
    .await?;
    sqlx::query(&format!(
        "WITH t AS MATERIALIZED ({TOUCHES}), \
           paid AS MATERIALIZED (SELECT p.id, p.client_id, p.paid_at FROM {PAYMENTS} \
             WHERE {PAID} AND p.paid_at >= $2 AND p.paid_at < $3) \
         INSERT INTO broadcast_purchases (payment_id, broadcast_id, client_id, touched_at) \
         SELECT DISTINCT ON (paid.id) paid.id, t.broadcast_id, t.client_id, t.at FROM t \
         JOIN paid ON paid.client_id = t.client_id AND paid.paid_at >= t.at \
           AND paid.paid_at < t.at + make_interval(days => {WINDOW_DAYS}) \
         ORDER BY paid.id, t.at DESC, t.broadcast_id DESC \
         ON CONFLICT (payment_id) DO UPDATE SET broadcast_id = EXCLUDED.broadcast_id, \
           client_id = EXCLUDED.client_id, touched_at = EXCLUDED.touched_at \
         WHERE (EXCLUDED.touched_at, EXCLUDED.broadcast_id) > (broadcast_purchases.touched_at, broadcast_purchases.broadcast_id)"
    ))
    .bind(ids)
    .bind(lo)
    .bind(hi + window)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn refresh(store: &Store) -> Result<usize, ModuleError> {
    let since = {
        let mut conn = store.conn().await?;
        db_now(&mut conn).await?
    };
    let begun = Instant::now();
    let mut done = 0;
    loop {
        let ids = {
            let mut conn = store.conn().await?;
            waiting(&mut conn, since).await?
        };
        if ids.is_empty() {
            return Ok(done);
        }
        let mut tx = store.begin().await?;
        let now = db_now(&mut tx).await?.max(since);
        count(&mut tx, &ids, now).await?;
        tx.commit().await?;
        done += ids.len();
        if begun.elapsed().as_secs() >= BUDGET_SECS {
            return Ok(done);
        }
    }
}

type SalesRow = (i64, i64, i64, i64, i64, bool);

pub async fn once(
    db: &mut impl Db,
    ids: &[i64],
    currency: Currency,
) -> StoreResult<Vec<OnceSales>> {
    let rows: Vec<SalesRow> = sqlx::query_as(&format!(
        "SELECT s.broadcast_id, s.reached, s.before_buyers, count(DISTINCT q.client_id) FILTER (WHERE {KEPT}), \
           COALESCE(sum(p.amount_minor - p.refunded_minor) FILTER (WHERE {KEPT} AND p.currency = $2), 0)::bigint, \
           b.status = 'sending' OR COALESCE(s.last_at, b.finished_at, b.created_at) > now() - make_interval(days => {WINDOW_DAYS}) \
         FROM broadcast_sales s JOIN broadcasts b ON b.id = s.broadcast_id \
         LEFT JOIN broadcast_purchases q ON q.broadcast_id = s.broadcast_id \
         LEFT JOIN payments p ON p.id = q.payment_id \
         WHERE s.broadcast_id = ANY($1) AND b.rule_id IS NULL AND b.contest_message_id IS NULL \
         GROUP BY s.broadcast_id, b.id"
    ))
    .bind(ids)
    .bind(currency.code())
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, reached, before, buyers, revenue, counting)| OnceSales {
                id,
                sales: Sales {
                    reached,
                    buyers,
                    before,
                    revenue: Some(revenue),
                    counting,
                },
            },
        )
        .collect())
}

type RuleRow = (i64, i64, i64, i64, i64);

async fn by_rule(
    db: &mut impl Db,
    span: Option<Span>,
    currency: Currency,
) -> StoreResult<HashMap<i64, Sales>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!(
        "WITH s AS (SELECT b.rule_id, s.broadcast_id, s.reached, s.before_buyers FROM broadcast_sales s \
             JOIN broadcasts b ON b.id = s.broadcast_id \
             WHERE b.rule_id IS NOT NULL AND ($2::timestamptz IS NULL OR (s.first_at >= $2 AND s.first_at < $3))), \
           m AS (SELECT s.rule_id, count(DISTINCT q.client_id) FILTER (WHERE {KEPT}) AS buyers, \
               COALESCE(sum(p.amount_minor - p.refunded_minor) FILTER (WHERE {KEPT} AND p.currency = $1), 0)::bigint AS revenue \
             FROM s JOIN broadcast_purchases q ON q.broadcast_id = s.broadcast_id \
             JOIN payments p ON p.id = q.payment_id GROUP BY 1) \
         SELECT s.rule_id, sum(s.reached)::bigint, sum(s.before_buyers)::bigint, \
           COALESCE(max(m.buyers), 0), COALESCE(max(m.revenue), 0) \
         FROM s LEFT JOIN m ON m.rule_id = s.rule_id GROUP BY s.rule_id"
    ))
    .bind(currency.code())
    .bind(span.map(|s| s.from))
    .bind(span.map(|s| s.to))
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, reached, before, buyers, revenue)| {
            (
                id,
                Sales {
                    reached,
                    buyers,
                    before,
                    revenue: Some(revenue),
                    counting: false,
                },
            )
        })
        .collect())
}

pub async fn rules(db: &mut impl Db, currency: Currency) -> StoreResult<Vec<RuleSales>> {
    let now = db_now(db).await?;
    let recent_span = Span {
        from: now - Duration::days(RECENT_DAYS),
        to: now,
    };
    let total = by_rule(db, None, currency).await?;
    let mut recent = by_rule(db, Some(recent_span), currency).await?;
    let mut out: Vec<RuleSales> = total
        .into_iter()
        .map(|(id, total)| RuleSales {
            id,
            total,
            recent: recent.remove(&id).unwrap_or(Sales {
                revenue: Some(0),
                ..Sales::default()
            }),
        })
        .collect();
    out.sort_by_key(|r| r.id);
    Ok(out)
}

type BuyerRow = (i64, String, i64, i64, DateTime<Utc>, i64);

pub async fn buyers(
    db: &mut impl Db,
    source: Source,
    days: Option<i64>,
    page: i64,
) -> StoreResult<Buyers> {
    let currency = installation_currency(db).await?;
    let page = page.max(0);
    let (id, whose) = match source {
        Source::Once(id) => (id, "b.id = $1 AND b.rule_id IS NULL"),
        Source::Rule(id) => (id, "b.rule_id = $1"),
    };
    let rows: Vec<BuyerRow> = sqlx::query_as(&format!(
        "WITH x AS (SELECT q.client_id, max(p.paid_at) AS at, \
             COALESCE(sum(p.amount_minor - p.refunded_minor) FILTER (WHERE p.currency = $2), 0)::bigint AS amount, \
             COALESCE(sum(p.amount_minor - p.refunded_minor) FILTER (WHERE p.currency = 'XTR'), 0)::bigint AS stars \
           FROM broadcast_purchases q JOIN broadcasts b ON b.id = q.broadcast_id \
           JOIN broadcast_sales s ON s.broadcast_id = b.id JOIN payments p ON p.id = q.payment_id \
           WHERE {whose} AND {KEPT} \
             AND ($5::int IS NULL OR s.first_at >= now() - make_interval(days => $5)) \
           GROUP BY q.client_id) \
         SELECT x.client_id, {NAME}, x.amount, x.stars, x.at, count(*) OVER ()::bigint \
         FROM x {NAME_JOIN} ORDER BY x.at DESC, x.client_id DESC LIMIT $3 OFFSET $4"
    ))
    .bind(id)
    .bind(currency.code())
    .bind(PAGE)
    .bind(page * PAGE)
    .bind(days.and_then(|d| i32::try_from(d).ok()))
    .fetch_all(db.conn())
    .await?;
    let total = rows.first().map_or(0, |r| r.5);
    Ok(Buyers {
        currency,
        total,
        page,
        more: (page + 1) * PAGE < total,
        items: rows
            .into_iter()
            .map(|(client_id, name, amount, stars, at, _)| Buyer {
                client_id,
                name,
                amount: Some(amount),
                stars: (stars > 0).then_some(stars),
                at,
            })
            .collect(),
    })
}

pub async fn of_once(
    ctx: &ModuleContext,
    ids: &[i64],
) -> Result<(Currency, Vec<OnceSales>), BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    Ok((currency, once(&mut conn, ids, currency).await?))
}

pub async fn of_rules(ctx: &ModuleContext) -> Result<(Currency, Vec<RuleSales>), BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    Ok((currency, rules(&mut conn, currency).await?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodRow {
    pub source: Source,
    pub label: String,
    pub sub: Option<String>,
    pub reached: i64,
    pub buyers: i64,
    pub revenue: i64,
}

type OnceRow = (i64, String, DateTime<Utc>, i64, i64, i64);
type RuleName = (i64, String, i32, String, Option<i16>);

pub async fn any(db: &mut impl Db) -> StoreResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM broadcast_sales WHERE reached > 0)")
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn bought(db: &mut impl Db, span: Span) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT COALESCE(sum(x.n), 0)::bigint FROM (SELECT count(DISTINCT q.client_id) AS n \
           FROM broadcast_sales s JOIN broadcasts b ON b.id = s.broadcast_id \
           JOIN broadcast_purchases q ON q.broadcast_id = s.broadcast_id JOIN payments p ON p.id = q.payment_id \
           WHERE s.first_at >= $1 AND s.first_at < $2 AND {KEPT} \
           GROUP BY b.rule_id, CASE WHEN b.rule_id IS NULL THEN b.id END) x"
    ))
    .bind(span.from)
    .bind(span.to)
    .fetch_one(db.conn())
    .await?)
}

pub async fn period(
    db: &mut impl Db,
    span: Span,
    currency: Currency,
    date: impl Fn(DateTime<Utc>) -> String,
) -> StoreResult<Vec<PeriodRow>> {
    let sent: Vec<OnceRow> = sqlx::query_as(&format!(
        "SELECT b.id, b.text, s.first_at, s.reached, count(DISTINCT q.client_id) FILTER (WHERE {KEPT}), \
           COALESCE(sum(p.amount_minor - p.refunded_minor) FILTER (WHERE {KEPT} AND p.currency = $3), 0)::bigint \
         FROM broadcast_sales s JOIN broadcasts b ON b.id = s.broadcast_id \
         LEFT JOIN broadcast_purchases q ON q.broadcast_id = s.broadcast_id \
         LEFT JOIN payments p ON p.id = q.payment_id \
         WHERE b.rule_id IS NULL AND s.first_at >= $1 AND s.first_at < $2 \
         GROUP BY b.id, s.broadcast_id ORDER BY s.first_at DESC, b.id DESC"
    ))
    .bind(span.from)
    .bind(span.to)
    .bind(currency.code())
    .fetch_all(db.conn())
    .await?;
    let mut found = by_rule(db, Some(span), currency).await?;
    let names: Vec<RuleName> = sqlx::query_as(
        "SELECT id, trigger, amount, unit, percent FROM auto_broadcasts WHERE id = ANY($1) ORDER BY id",
    )
    .bind(found.keys().copied().collect::<Vec<i64>>())
    .fetch_all(db.conn())
    .await?;
    let mut out: Vec<PeriodRow> = sent
        .into_iter()
        .map(|(id, text, at, reached, buyers, revenue)| {
            let line = store::preview(&text);
            PeriodRow {
                source: Source::Once(id),
                label: if line.is_empty() {
                    format!("Рассылка №{id}")
                } else {
                    line
                },
                sub: Some(date(at)),
                reached,
                buyers,
                revenue,
            }
        })
        .collect();
    for (id, trigger, amount, unit, percent) in names {
        let Some(sales) = found.remove(&id) else {
            continue;
        };
        let trigger = Trigger::parse(&trigger);
        let delay = Delay {
            amount: u16::try_from(amount).unwrap_or(0),
            unit: Unit::parse(&unit).unwrap_or_default(),
        };
        out.push(PeriodRow {
            source: Source::Rule(id),
            label: trigger.map_or_else(|| format!("Правило №{id}"), |t| t.title().to_string()),
            sub: Some(trigger.map_or_else(
                || "Авторассылка".to_string(),
                |t| {
                    format!(
                        "Авторассылка, {}",
                        t.timing(delay, percent.and_then(|p| u8::try_from(p).ok()))
                    )
                },
            )),
            reached: sales.reached,
            buyers: sales.buyers,
            revenue: sales.revenue.unwrap_or(0),
        });
    }
    Ok(out)
}
