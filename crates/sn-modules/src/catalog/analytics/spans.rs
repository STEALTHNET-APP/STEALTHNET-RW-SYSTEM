use chrono::{DateTime, Duration, Utc};
use sn_domain::money::Currency;
use sn_store::{Db, Store, StoreResult};
use std::collections::{BTreeMap, HashMap};

pub const GRACE_DAYS: i64 = 3;
pub const MONTH_DAYS: i64 = 30;
pub const VERSION: i32 = 6;
const LOCK: i64 = 7_240_001;
const OVERLAP_MINUTES: i64 = 10;
const CHUNK: usize = 2_000;
const ANALYZE_AFTER: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    New,
    Renewal,
    Change,
}

impl Kind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::New => "new",
            Kind::Renewal => "renewal",
            Kind::Change => "change",
        }
    }

    fn parse(value: &str) -> Option<Kind> {
        match value {
            "new" => Some(Kind::New),
            "renewal" => Some(Kind::Renewal),
            "change" => Some(Kind::Change),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purchase {
    pub order_id: i64,
    pub subscription_id: Option<i64>,
    pub kind: Kind,
    pub paid_at: DateTime<Utc>,
    pub days: i64,
    pub value_minor: i64,
    pub tariff_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub order_id: i64,
    pub paid_at: DateTime<Utc>,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub monthly_minor: i64,
    pub continues: bool,
    pub kind: Kind,
    pub tariff_id: Option<i64>,
    pub days: i64,
    pub gap_seconds: Option<i64>,
    pub chain: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub number: i32,
    pub order_id: i64,
    pub tariff_id: Option<i64>,
    pub paid_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Island {
    pub seq: i32,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
}

pub fn monthly(value_minor: i64, days: i64) -> i64 {
    if days <= 0 || value_minor <= 0 {
        return 0;
    }
    let scaled = i128::from(value_minor) * i128::from(MONTH_DAYS);
    let days = i128::from(days);
    i64::try_from((scaled * 2 + days) / (days * 2)).unwrap_or(i64::MAX)
}

pub fn build(mut purchases: Vec<Purchase>) -> (Vec<Span>, Vec<Island>) {
    purchases.retain(|p| p.days > 0);
    purchases.sort_by_key(|p| (p.subscription_id.unwrap_or(0), p.paid_at, p.order_id));
    let mut spans: Vec<Span> = Vec::with_capacity(purchases.len());
    let mut chain: Option<i64> = None;
    let mut last: Option<usize> = None;
    for p in purchases {
        let key = p.subscription_id.unwrap_or(0);
        if chain != Some(key) {
            chain = Some(key);
            last = None;
        }
        let starts_at = match (p.kind, last) {
            (Kind::Renewal, Some(i)) => spans[i].ends_at.max(p.paid_at),
            _ => p.paid_at,
        };
        if p.kind != Kind::Renewal
            && let Some(i) = last
            && spans[i].ends_at > p.paid_at
        {
            spans[i].ends_at = spans[i].starts_at.max(p.paid_at);
        }
        spans.push(Span {
            order_id: p.order_id,
            paid_at: p.paid_at,
            starts_at,
            ends_at: starts_at + Duration::days(p.days),
            monthly_minor: monthly(p.value_minor, p.days),
            continues: false,
            kind: p.kind,
            tariff_id: p.tariff_id,
            days: p.days,
            gap_seconds: None,
            chain: key,
        });
        last = Some(spans.len() - 1);
    }
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by_key(|&i| (spans[i].starts_at, spans[i].order_id));
    let grace = Duration::days(GRACE_DAYS);
    let mut islands: Vec<Island> = Vec::new();
    for i in order {
        let (starts_at, ends_at) = (spans[i].starts_at, spans[i].ends_at);
        if ends_at <= starts_at {
            continue;
        }
        if let Some(island) = islands.last() {
            spans[i].gap_seconds = Some((spans[i].paid_at - island.ends_at).num_seconds());
        }
        match islands.last_mut() {
            Some(island) if starts_at <= island.ends_at + grace => {
                island.ends_at = island.ends_at.max(ends_at);
                spans[i].continues = true;
            }
            _ => {
                let seq = i32::try_from(islands.len() + 1).unwrap_or(i32::MAX);
                islands.push(Island {
                    seq,
                    starts_at,
                    ends_at,
                });
            }
        }
    }
    (spans, islands)
}

pub fn terms(spans: &[Span]) -> Vec<Term> {
    let mut order: Vec<&Span> = spans.iter().collect();
    order.sort_by_key(|s| (s.paid_at, s.order_id));
    let mut chains: HashMap<i64, (i32, DateTime<Utc>)> = HashMap::new();
    let mut reached = 0;
    let mut covered: Option<DateTime<Utc>> = None;
    let mut out: BTreeMap<i32, Term> = BTreeMap::new();
    for s in order {
        let number = match chains.get(&s.chain) {
            Some((number, ends)) if s.kind == Kind::Renewal || s.paid_at >= *ends => number + 1,
            Some((number, _)) => *number,
            None if covered.is_some_and(|ends| s.paid_at >= ends) => reached + 1,
            None => 1,
        };
        let until = s.starts_at + Duration::days(s.days);
        chains.insert(s.chain, (number, until));
        reached = reached.max(number);
        covered = Some(covered.map_or(until, |ends| ends.max(until)));
        out.entry(number)
            .and_modify(|t| t.ends_at = t.ends_at.max(s.ends_at))
            .or_insert(Term {
                number,
                order_id: s.order_id,
                tariff_id: s.tariff_id,
                paid_at: s.paid_at,
                ends_at: s.ends_at,
            });
    }
    out.into_values().collect()
}

type OrderRow = (
    i64,
    i64,
    Option<i64>,
    String,
    DateTime<Utc>,
    i64,
    i64,
    Option<i64>,
);

async fn former_owners(db: &mut impl Db, clients: &[i64]) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT s.client_id FROM orders o JOIN analytics_spans s ON s.order_id = o.id \
         WHERE o.client_id = ANY($1) AND s.client_id <> o.client_id",
    )
    .bind(clients)
    .fetch_all(db.conn())
    .await?)
}

async fn forget(db: &mut impl Db, clients: &[i64]) -> StoreResult<()> {
    sqlx::query("DELETE FROM analytics_spans WHERE client_id = ANY($1)")
        .bind(clients)
        .execute(db.conn())
        .await?;
    sqlx::query("DELETE FROM analytics_islands WHERE client_id = ANY($1)")
        .bind(clients)
        .execute(db.conn())
        .await?;
    sqlx::query("DELETE FROM analytics_terms WHERE client_id = ANY($1)")
        .bind(clients)
        .execute(db.conn())
        .await?;
    Ok(())
}

async fn rebuild(db: &mut impl Db, clients: &[i64], currency: Currency) -> StoreResult<()> {
    let rows: Vec<OrderRow> = sqlx::query_as(
        "SELECT o.id, o.client_id, o.subscription_id, o.kind, o.paid_at, \
           CASE WHEN jsonb_typeof(o.quote -> 'days') = 'number' \
             THEN LEAST(GREATEST((o.quote ->> 'days')::numeric, 0), 36600)::bigint ELSE 0 END, \
           o.total_minor, \
           CASE WHEN jsonb_typeof(o.snapshot -> 'tariff_id') = 'number' THEN (o.snapshot ->> 'tariff_id')::bigint END \
         FROM orders o \
         WHERE o.client_id = ANY($1) AND o.kind IN ('new', 'renewal', 'change') \
           AND o.status IN ('paid', 'fulfilled', 'review') AND o.paid_at IS NOT NULL \
           AND o.currency = $2 AND (o.total_minor > 0 OR COALESCE(o.stars_total, 0) > 0) \
         ORDER BY o.client_id",
    )
    .bind(clients)
    .bind(currency.code())
    .fetch_all(db.conn())
    .await?;
    let mut span_cols = SpanColumns::default();
    let mut term_cols = TermColumns::default();
    let mut island_cols = IslandColumns::default();
    let mut start = 0;
    while start < rows.len() {
        let client_id = rows[start].1;
        let mut end = start;
        while end < rows.len() && rows[end].1 == client_id {
            end += 1;
        }
        let purchases = rows[start..end]
            .iter()
            .filter_map(|(id, _, sub, kind, paid_at, days, total, tariff)| {
                Kind::parse(kind).map(|kind| Purchase {
                    order_id: *id,
                    subscription_id: *sub,
                    kind,
                    paid_at: *paid_at,
                    days: *days,
                    value_minor: *total,
                    tariff_id: *tariff,
                })
            })
            .collect();
        let (spans, islands) = build(purchases);
        span_cols.push(client_id, &spans);
        term_cols.push(client_id, &terms(&spans));
        island_cols.push(client_id, &islands);
        start = end;
    }
    if !span_cols.order.is_empty() {
        sqlx::query(
            "INSERT INTO analytics_spans (order_id, client_id, paid_at, starts_at, ends_at, monthly_minor, continues, \
               kind, tariff_id, period_days, gap_seconds) \
             SELECT * FROM unnest($1::bigint[], $2::bigint[], $3::timestamptz[], $4::timestamptz[], $5::timestamptz[], \
               $6::bigint[], $7::bool[], $8::text[], $9::bigint[], $10::int[], $11::bigint[])",
        )
        .bind(&span_cols.order)
        .bind(&span_cols.client)
        .bind(&span_cols.paid)
        .bind(&span_cols.starts)
        .bind(&span_cols.ends)
        .bind(&span_cols.monthly)
        .bind(&span_cols.continues)
        .bind(&span_cols.kind)
        .bind(&span_cols.tariff)
        .bind(&span_cols.days)
        .bind(&span_cols.gap)
        .execute(db.conn())
        .await?;
    }
    if !term_cols.client.is_empty() {
        sqlx::query(
            "INSERT INTO analytics_terms (client_id, number, order_id, tariff_id, paid_at, ends_at) \
             SELECT * FROM unnest($1::bigint[], $2::int[], $3::bigint[], $4::bigint[], $5::timestamptz[], \
               $6::timestamptz[])",
        )
        .bind(&term_cols.client)
        .bind(&term_cols.number)
        .bind(&term_cols.order)
        .bind(&term_cols.tariff)
        .bind(&term_cols.paid)
        .bind(&term_cols.ends)
        .execute(db.conn())
        .await?;
    }
    if !island_cols.client.is_empty() {
        sqlx::query(
            "INSERT INTO analytics_islands (client_id, seq, starts_at, ends_at) \
             SELECT * FROM unnest($1::bigint[], $2::int[], $3::timestamptz[], $4::timestamptz[])",
        )
        .bind(&island_cols.client)
        .bind(&island_cols.seq)
        .bind(&island_cols.starts)
        .bind(&island_cols.ends)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

#[derive(Default)]
struct SpanColumns {
    order: Vec<i64>,
    client: Vec<i64>,
    paid: Vec<DateTime<Utc>>,
    starts: Vec<DateTime<Utc>>,
    ends: Vec<DateTime<Utc>>,
    monthly: Vec<i64>,
    continues: Vec<bool>,
    kind: Vec<&'static str>,
    tariff: Vec<Option<i64>>,
    days: Vec<i32>,
    gap: Vec<Option<i64>>,
}

impl SpanColumns {
    fn push(&mut self, client_id: i64, spans: &[Span]) {
        for s in spans {
            self.order.push(s.order_id);
            self.client.push(client_id);
            self.paid.push(s.paid_at);
            self.starts.push(s.starts_at);
            self.ends.push(s.ends_at);
            self.monthly.push(s.monthly_minor);
            self.continues.push(s.continues);
            self.kind.push(s.kind.as_str());
            self.tariff.push(s.tariff_id);
            self.days.push(i32::try_from(s.days).unwrap_or(i32::MAX));
            self.gap.push(s.gap_seconds);
        }
    }
}

#[derive(Default)]
struct TermColumns {
    client: Vec<i64>,
    number: Vec<i32>,
    order: Vec<i64>,
    tariff: Vec<Option<i64>>,
    paid: Vec<DateTime<Utc>>,
    ends: Vec<DateTime<Utc>>,
}

impl TermColumns {
    fn push(&mut self, client_id: i64, terms: &[Term]) {
        for t in terms {
            self.client.push(client_id);
            self.number.push(t.number);
            self.order.push(t.order_id);
            self.tariff.push(t.tariff_id);
            self.paid.push(t.paid_at);
            self.ends.push(t.ends_at);
        }
    }
}

#[derive(Default)]
struct IslandColumns {
    client: Vec<i64>,
    seq: Vec<i32>,
    starts: Vec<DateTime<Utc>>,
    ends: Vec<DateTime<Utc>>,
}

impl IslandColumns {
    fn push(&mut self, client_id: i64, islands: &[Island]) {
        for i in islands {
            self.client.push(client_id);
            self.seq.push(i.seq);
            self.starts.push(i.starts_at);
            self.ends.push(i.ends_at);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refreshed {
    pub full: bool,
    pub skipped: bool,
    pub clients: usize,
}

type State = (String, i32, DateTime<Utc>, DateTime<Utc>);

async fn state(db: &mut impl Db) -> StoreResult<Option<State>> {
    Ok(sqlx::query_as(
        "SELECT currency, version, watermark, rebuilt_at FROM analytics_state WHERE id",
    )
    .fetch_optional(db.conn())
    .await?)
}

pub async fn refresh_if_stale(store: &Store, currency: Currency) -> StoreResult<()> {
    let fresh: bool = {
        let mut conn = store.conn().await?;
        sqlx::query_scalar(
            "SELECT COALESCE((SELECT refreshed_at > now() - interval '30 seconds' FROM analytics_state WHERE id), false)",
        )
        .fetch_one(conn.conn())
        .await?
    };
    if !fresh {
        refresh(store, currency, None).await?;
    }
    Ok(())
}

pub async fn refresh(
    store: &Store,
    currency: Currency,
    rebuild_after: Option<Duration>,
) -> StoreResult<Refreshed> {
    let mut tx = store.begin().await?;
    if !tx.try_lock_key(LOCK).await? {
        if rebuild_after.is_none() && state(&mut tx).await?.is_some() {
            tx.rollback().await?;
            return Ok(Refreshed {
                full: false,
                skipped: true,
                clients: 0,
            });
        }
        tx.lock_key(LOCK).await?;
    }
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(tx.conn())
        .await?;
    let since = match state(&mut tx).await? {
        Some((code, version, watermark, rebuilt_at))
            if code == currency.code()
                && version == VERSION
                && rebuild_after.is_none_or(|after| now - rebuilt_at < after) =>
        {
            Some((watermark - Duration::minutes(OVERLAP_MINUTES), rebuilt_at))
        }
        _ => None,
    };
    let clients: Vec<i64> = match since {
        Some((since, _)) => {
            let mut clients: Vec<i64> = sqlx::query_scalar(
                "SELECT DISTINCT client_id FROM orders \
                 WHERE updated_at > $1 AND kind IN ('new', 'renewal', 'change')",
            )
            .bind(since)
            .fetch_all(tx.conn())
            .await?;
            let mut former = Vec::new();
            for chunk in clients.chunks(CHUNK) {
                former.extend(former_owners(&mut tx, chunk).await?);
            }
            clients.extend(former);
            clients.sort_unstable();
            clients.dedup();
            for chunk in clients.chunks(CHUNK) {
                forget(&mut tx, chunk).await?;
            }
            clients
        }
        None => {
            sqlx::query("DELETE FROM analytics_spans")
                .execute(tx.conn())
                .await?;
            sqlx::query("DELETE FROM analytics_islands")
                .execute(tx.conn())
                .await?;
            sqlx::query("DELETE FROM analytics_terms")
                .execute(tx.conn())
                .await?;
            sqlx::query_scalar(
                "SELECT DISTINCT client_id FROM orders \
                 WHERE kind IN ('new', 'renewal', 'change') AND paid_at IS NOT NULL",
            )
            .fetch_all(tx.conn())
            .await?
        }
    };
    for chunk in clients.chunks(CHUNK) {
        rebuild(&mut tx, chunk, currency).await?;
    }
    if since.is_none() || clients.len() >= ANALYZE_AFTER {
        sqlx::query("ANALYZE analytics_spans, analytics_islands, analytics_terms")
            .execute(tx.conn())
            .await?;
    }
    match since {
        Some((since, _)) => {
            super::facts::refresh_since(&mut tx, since, currency, &clients).await?;
        }
        None => super::facts::rebuild_all(&mut tx, currency).await?,
    }
    let rebuilt_at = since.map_or(now, |(_, at)| at);
    sqlx::query(
        "INSERT INTO analytics_state (id, currency, version, watermark, refreshed_at, rebuilt_at) \
         VALUES (true, $1, $2, $3, $3, $4) \
         ON CONFLICT (id) DO UPDATE SET currency = EXCLUDED.currency, version = EXCLUDED.version, \
           watermark = EXCLUDED.watermark, refreshed_at = EXCLUDED.refreshed_at, rebuilt_at = EXCLUDED.rebuilt_at",
    )
    .bind(currency.code())
    .bind(VERSION)
    .bind(now)
    .bind(rebuilt_at)
    .execute(tx.conn())
    .await?;
    tx.commit().await?;
    Ok(Refreshed {
        full: since.is_none(),
        skipped: false,
        clients: clients.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap() + Duration::days(i64::from(day) - 1)
    }

    fn buy(order_id: i64, sub: i64, kind: Kind, day: u32, days: i64, value: i64) -> Purchase {
        Purchase {
            order_id,
            subscription_id: Some(sub),
            kind,
            paid_at: at(day),
            days,
            value_minor: value,
            tariff_id: Some(3),
        }
    }

    #[test]
    fn месячная_стоимость_делит_оплату_на_месяцы() {
        assert_eq!(monthly(30_000, 30), 30_000);
        assert_eq!(monthly(80_000, 90), 26_667);
        assert_eq!(monthly(299_000, 365), 24_575);
        assert_eq!(monthly(0, 30), 0);
        assert_eq!(monthly(100, 0), 0);
    }

    #[test]
    fn раннее_продление_начинается_с_конца_прошлого_периода() {
        let (spans, islands) = build(vec![
            buy(1, 7, Kind::New, 1, 30, 30_000),
            buy(2, 7, Kind::Renewal, 25, 30, 30_000),
        ]);
        assert_eq!(spans[0].starts_at, at(1));
        assert_eq!(spans[0].ends_at, at(31));
        assert_eq!(spans[1].starts_at, at(31));
        assert_eq!(spans[1].ends_at, at(61));
        assert!(!spans[0].continues);
        assert!(spans[1].continues);
        assert_eq!(islands.len(), 1);
        assert_eq!((islands[0].starts_at, islands[0].ends_at), (at(1), at(61)));
    }

    #[test]
    fn смена_тарифа_обрезает_прошлый_период() {
        let (spans, islands) = build(vec![
            buy(1, 7, Kind::New, 1, 30, 30_000),
            buy(2, 7, Kind::Change, 11, 90, 80_000),
        ]);
        assert_eq!(spans[0].ends_at, at(11));
        assert_eq!(spans[1].starts_at, at(11));
        assert_eq!(spans[1].ends_at, at(101));
        assert_eq!(islands.len(), 1);
    }

    #[test]
    fn перерыв_дольше_трёх_дней_это_уход_и_возврат() {
        let (spans, islands) = build(vec![
            buy(1, 7, Kind::New, 1, 30, 30_000),
            buy(2, 7, Kind::Renewal, 33, 30, 30_000),
            buy(3, 7, Kind::Renewal, 70, 30, 30_000),
        ]);
        assert_eq!(spans[1].starts_at, at(33));
        assert!(spans[1].continues);
        assert_eq!(spans[2].starts_at, at(70));
        assert!(!spans[2].continues);
        assert_eq!(islands.len(), 2);
        assert_eq!(islands[0].ends_at, at(63));
        assert_eq!(islands[1].seq, 2);
        assert_eq!(islands[1].starts_at, at(70));
    }

    #[test]
    fn две_подписки_клиента_сливаются_в_один_отрезок() {
        let (spans, islands) = build(vec![
            buy(1, 7, Kind::New, 1, 30, 30_000),
            buy(2, 8, Kind::New, 10, 30, 20_000),
        ]);
        assert_eq!(spans.len(), 2);
        assert_eq!(islands.len(), 1);
        assert_eq!(islands[0].ends_at, at(40));
        assert!(spans.iter().any(|s| s.order_id == 2 && s.continues));
    }

    fn numbers(purchases: Vec<Purchase>) -> Vec<(i32, i64)> {
        terms(&build(purchases).0)
            .iter()
            .map(|t| (t.number, t.order_id))
            .collect()
    }

    #[test]
    fn продления_считаются_по_порядку() {
        let found = terms(
            &build(vec![
                buy(1, 7, Kind::New, 1, 30, 30_000),
                buy(2, 7, Kind::Renewal, 25, 30, 30_000),
                buy(3, 7, Kind::Renewal, 80, 30, 30_000),
            ])
            .0,
        );
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].order_id, found[0].ends_at), (1, at(31)));
        assert_eq!((found[1].paid_at, found[1].ends_at), (at(25), at(61)));
        assert_eq!((found[2].paid_at, found[2].ends_at), (at(80), at(110)));
    }

    #[test]
    fn смена_тарифа_посреди_срока_не_вторая_оплата() {
        let found = terms(
            &build(vec![
                buy(1, 7, Kind::New, 1, 30, 30_000),
                buy(2, 7, Kind::Change, 11, 90, 80_000),
            ])
            .0,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ends_at, at(101));
        assert_eq!(
            numbers(vec![
                buy(1, 7, Kind::New, 1, 30, 30_000),
                buy(2, 7, Kind::Change, 40, 90, 80_000),
            ]),
            vec![(1, 1), (2, 2)]
        );
    }

    #[test]
    fn вторая_подписка_рядом_не_продление_а_после_перерыва_вторая_оплата() {
        assert_eq!(
            numbers(vec![
                buy(1, 7, Kind::New, 1, 30, 30_000),
                buy(2, 8, Kind::New, 10, 30, 30_000),
                buy(3, 8, Kind::Renewal, 38, 30, 30_000),
                buy(4, 7, Kind::Renewal, 30, 30, 30_000),
            ]),
            vec![(1, 1), (2, 4)]
        );
        assert_eq!(
            numbers(vec![
                buy(1, 7, Kind::New, 1, 30, 30_000),
                buy(2, 8, Kind::New, 60, 30, 30_000),
            ]),
            vec![(1, 1), (2, 2)]
        );
    }
}
