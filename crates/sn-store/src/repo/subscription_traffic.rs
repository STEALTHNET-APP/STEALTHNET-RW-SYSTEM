use super::client_filter::{SqlArg, SqlArgs};
use super::client_name::{NAME_COLUMNS, NameRow};
use super::client_search::{needle, needle_condition};
use crate::error::StoreResult;
use chrono::{DateTime, NaiveDate, Utc};
use sn_domain::ids::{ClientId, RemnaUserId, SubscriptionId};
use sn_domain::settings::keys;
use sqlx::PgConnection;
use std::collections::HashMap;

pub const TRAFFIC_DAYS: i64 = 30;
const IDLE_REFRESH: &str = "interval '30 minutes'";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrafficRead {
    pub subscription_id: SubscriptionId,
    pub remna_user_id: RemnaUserId,
    pub lifetime_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrafficPeriod {
    Today,
    Week,
    #[default]
    Month,
    All,
}

impl TrafficPeriod {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "today" => TrafficPeriod::Today,
            "7" => TrafficPeriod::Week,
            "30" => TrafficPeriod::Month,
            "all" => TrafficPeriod::All,
            _ => return None,
        })
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            TrafficPeriod::Today => "today",
            TrafficPeriod::Week => "7",
            TrafficPeriod::Month => "30",
            TrafficPeriod::All => "all",
        }
    }

    const fn days(self) -> Option<i64> {
        match self {
            TrafficPeriod::Today => Some(1),
            TrafficPeriod::Week => Some(7),
            TrafficPeriod::Month => Some(TRAFFIC_DAYS),
            TrafficPeriod::All => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrafficSort {
    #[default]
    Period,
    Limit,
    Total,
}

impl TrafficSort {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "period" => TrafficSort::Period,
            "limit" => TrafficSort::Limit,
            "total" => TrafficSort::Total,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct TrafficQuery {
    pub period: TrafficPeriod,
    pub sort: TrafficSort,
    pub ascending: bool,
    pub search: Option<String>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TrafficState {
    pub since: Option<DateTime<Utc>>,
    pub fresh_at: Option<DateTime<Utc>>,
    pub live: i64,
    pub waiting: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrafficClient {
    pub client_id: ClientId,
    pub name: Option<String>,
    pub telegram_id: Option<String>,
    pub telegram_username: Option<String>,
    pub email: Option<String>,
    pub tariff_name: Option<String>,
    pub subscriptions: i64,
    pub period_bytes: i64,
    pub total_bytes: i64,
    pub total_partial: bool,
    pub used_bytes: Option<i64>,
    pub limit_bytes: Option<i64>,
    pub read_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrafficPage {
    pub items: Vec<TrafficClient>,
    pub clients: i64,
    pub bytes: i64,
    pub top_bytes: i64,
}

#[derive(sqlx::FromRow)]
struct UsageRow {
    client_id: i64,
    period_bytes: i64,
    total_bytes: i64,
    partial: bool,
    read_at: Option<DateTime<Utc>>,
    tariff_id: Option<i64>,
    subscriptions: i64,
    used_bytes: Option<i64>,
    limit_bytes: Option<i64>,
    clients: i64,
    bytes: i64,
    top_bytes: i64,
}

#[derive(sqlx::FromRow)]
struct PersonRow {
    id: i64,
    #[sqlx(flatten)]
    person: NameRow,
}

fn local_day(at: &str) -> String {
    format!("(({at}) AT TIME ZONE 'UTC' + (SELECT o.shift FROM zone o))::date")
}

fn zone() -> String {
    format!(
        "zone AS MATERIALIZED (SELECT make_interval(mins => LEAST(1439, GREATEST(-1439, COALESCE((SELECT \
           CASE WHEN jsonb_typeof(value) = 'number' THEN (value #>> '{{}}')::numeric::int END \
           FROM settings WHERE key = '{}'), 0)))) AS shift)",
        keys::REMNA_UTC_OFFSET
    )
}

pub struct SubscriptionTrafficRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> SubscriptionTrafficRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        SubscriptionTrafficRepo { conn }
    }

    pub async fn record(&mut self, reads: &[TrafficRead], at: DateTime<Utc>) -> StoreResult<u64> {
        if reads.is_empty() {
            return Ok(0);
        }
        let ids: Vec<i64> = reads.iter().map(|r| r.subscription_id.0).collect();
        let users: Vec<i64> = reads.iter().map(|r| r.remna_user_id.0).collect();
        let bytes: Vec<i64> = reads
            .iter()
            .map(|r| i64::try_from(r.lifetime_bytes).unwrap_or(i64::MAX / 4))
            .collect();
        let sql = format!(
            "WITH {zone}, held AS MATERIALIZED ( \
               SELECT id FROM subscriptions WHERE id = ANY($1) ORDER BY id FOR KEY SHARE SKIP LOCKED), \
             fresh AS ( \
               SELECT DISTINCT ON (x.id) x.id, x.remna_user_id, x.lifetime, {today} AS day \
               FROM unnest($1::bigint[], $2::bigint[], $3::bigint[]) x (id, remna_user_id, lifetime) \
               JOIN held USING (id) ORDER BY x.id), \
             step AS ( \
               SELECT f.id, f.remna_user_id, f.day, t.subscription_id IS NOT NULL AS known, \
                 COALESCE(f.remna_user_id <> t.remna_user_id OR f.lifetime < t.lifetime / 2, false) AS other, \
                 GREATEST(f.lifetime, CASE WHEN f.remna_user_id = t.remna_user_id AND f.lifetime >= t.lifetime / 2 \
                   THEN t.lifetime END) AS lifetime, \
                 f.remna_user_id = t.remna_user_id AS same, t.lifetime AS was, t.earlier, t.counted, t.read_at, t.day AS old_day, t.marks \
               FROM fresh f LEFT JOIN subscription_traffic t ON t.subscription_id = f.id \
               WHERE t.subscription_id IS NULL \
                 OR (t.read_at < $4 AND (t.lifetime <> f.lifetime OR t.remna_user_id <> f.remna_user_id \
                   OR t.read_at < $4 - {IDLE_REFRESH}))), \
             next AS ( \
               SELECT s.*, CASE WHEN s.known AND NOT s.other THEN s.lifetime - s.was \
                   WHEN s.known AND s.same THEN s.lifetime ELSE 0 END AS delta, \
                 GREATEST(s.day, s.old_day) AS new_day FROM step s) \
             INSERT INTO subscription_traffic AS t \
               (subscription_id, remna_user_id, lifetime, earlier, counted, since, read_at, day, marks) \
             SELECT n.id, n.remna_user_id, n.lifetime, \
               COALESCE(n.earlier, 0) + CASE WHEN n.other THEN n.was ELSE 0 END, \
               COALESCE(n.counted, 0) + n.delta, $4, $4, n.new_day, \
               CASE WHEN n.known AND n.new_day > n.old_day THEN (ARRAY( \
                 SELECT n.counted + floor(n.delta::numeric * LEAST(1, GREATEST(0, \
                   extract(epoch FROM ((n.new_day - k)::timestamp - (SELECT o.shift FROM zone o)) AT TIME ZONE 'UTC' - n.read_at) \
                   / extract(epoch FROM $4 - n.read_at))))::bigint \
                 FROM generate_series(0, LEAST(n.new_day - n.old_day, {TRAFFIC_DAYS}) - 1) k ORDER BY k) \
                 || n.marks)[1:{TRAFFIC_DAYS}] ELSE COALESCE(n.marks, '{{0}}') END \
             FROM next n ORDER BY n.id \
             ON CONFLICT (subscription_id) DO UPDATE SET remna_user_id = EXCLUDED.remna_user_id, \
               lifetime = EXCLUDED.lifetime, earlier = EXCLUDED.earlier, counted = EXCLUDED.counted, \
               read_at = EXCLUDED.read_at, day = EXCLUDED.day, marks = EXCLUDED.marks \
             WHERE t.read_at < EXCLUDED.read_at AND t.counted <= EXCLUDED.counted",
            zone = zone(),
            today = local_day("$4::timestamptz"),
        );
        let done = sqlx::query(&sql)
            .bind(&ids)
            .bind(&users)
            .bind(&bytes)
            .bind(at)
            .execute(&mut *self.conn)
            .await?;
        Ok(done.rows_affected())
    }

    pub async fn state(&mut self) -> StoreResult<TrafficState> {
        Ok(sqlx::query_as(
            "SELECT (SELECT min(since) FROM subscription_traffic) AS since, \
               percentile_disc(0.1) WITHIN GROUP (ORDER BY t.read_at) AS fresh_at, \
               count(*) AS live, count(*) FILTER (WHERE t.subscription_id IS NULL) AS waiting \
             FROM subscriptions s JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL \
             LEFT JOIN subscription_traffic t ON t.subscription_id = s.id \
             WHERE s.ended_at IS NULL AND s.remna_user_id IS NOT NULL AND s.remna_missing_at IS NULL",
        )
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn local_day(&mut self, at: DateTime<Utc>) -> StoreResult<NaiveDate> {
        Ok(sqlx::query_scalar(&format!(
            "WITH {} SELECT {}",
            zone(),
            local_day("$1::timestamptz")
        ))
        .bind(at)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn page(
        &mut self,
        query: &TrafficQuery,
        now: DateTime<Utc>,
    ) -> StoreResult<TrafficPage> {
        let mut args = SqlArgs::with_clock(now)?;
        let mut conditions = vec![
            "$2::timestamptz IS NOT NULL".to_string(),
            "c.deleted_at IS NULL".to_string(),
        ];
        if let Some(found) = query.search.as_deref().and_then(needle) {
            conditions.push(needle_condition(&found, &mut args));
        }
        let total = "COALESCE(t.earlier + t.lifetime, s.traffic_used_bytes, 0)";
        let period = match query.period.days() {
            Some(days) => format!(
                "CASE WHEN t.subscription_id IS NULL OR z.today - t.day >= {days} THEN 0 \
                 ELSE t.counted - COALESCE(t.marks[{days} - GREATEST(z.today - t.day, 0)], 0) END"
            ),
            None => total.to_string(),
        };
        let dir = if query.ascending { "ASC" } else { "DESC" };
        let order = match query.sort {
            TrafficSort::Period => format!("g.period_bytes {dir}"),
            TrafficSort::Total => format!("g.total_bytes {dir}"),
            TrafficSort::Limit => {
                format!(
                    "g.tight[1]::float8 / NULLIF(g.tight[2], 0) {dir} NULLS LAST, g.period_bytes DESC"
                )
            }
        };
        let limit = args.push(SqlArg::Int(query.limit));
        let skip = args.push(SqlArg::Int(query.offset));
        let sql = format!(
            "WITH {zone}, clock AS MATERIALIZED (SELECT {today} AS today), \
             u AS ( \
               SELECT s.client_id, s.id, s.tariff_id, {period} AS period_bytes, {total} AS total_bytes, \
                 t.subscription_id IS NULL AND s.traffic_used_bytes > 0 AS partial, t.read_at, \
                 s.ended_at IS NULL AND (s.expire_at IS NULL OR s.expire_at > $1) AS live, \
                 COALESCE(s.traffic_used_bytes, 0) AS used, s.traffic_limit_bytes AS lim \
               FROM subscriptions s JOIN clients c ON c.id = s.client_id CROSS JOIN clock z \
               LEFT JOIN subscription_traffic t ON t.subscription_id = s.id WHERE {conditions}), \
             g AS ( \
               SELECT u.client_id, sum(u.period_bytes)::bigint AS period_bytes, sum(u.total_bytes)::bigint AS total_bytes, \
                 bool_or(u.partial) AS partial, min(u.read_at) FILTER (WHERE u.live) AS read_at, \
                 count(*) FILTER (WHERE u.live) AS subscriptions, \
                 max(ARRAY[u.live::int, u.period_bytes, u.id, COALESCE(u.tariff_id, 0)]) AS lead, \
                 (array_agg(ARRAY[u.used, u.lim] ORDER BY u.used::float8 / u.lim DESC) \
                   FILTER (WHERE u.live AND u.lim > 0))[1:1] AS tights \
               FROM u GROUP BY u.client_id HAVING sum(u.period_bytes) > 0) \
             SELECT g.client_id, g.period_bytes, g.total_bytes, g.partial, g.read_at, \
               NULLIF(g.lead[4], 0) AS tariff_id, g.subscriptions, g.tight[1] AS used_bytes, g.tight[2] AS limit_bytes, \
               count(*) OVER () AS clients, (sum(g.period_bytes) OVER ())::bigint AS bytes, \
               max(g.period_bytes) OVER () AS top_bytes \
             FROM (SELECT g.*, ARRAY[g.tights[1][1], g.tights[1][2]] AS tight FROM g) g \
             ORDER BY {order}, g.client_id DESC LIMIT {limit} OFFSET {skip}",
            zone = zone(),
            today = local_day("$1::timestamptz"),
            conditions = conditions.join(" AND "),
        );
        let rows: Vec<UsageRow> = args
            .bind_as(sqlx::query_as::<_, UsageRow>(&sql).persistent(false))
            .fetch_all(&mut *self.conn)
            .await?;
        let Some(first) = rows.first() else {
            return Ok(TrafficPage::default());
        };
        let (clients, bytes, top_bytes) = (first.clients, first.bytes, first.top_bytes);
        let ids: Vec<i64> = rows.iter().map(|r| r.client_id).collect();
        let mut people: HashMap<i64, NameRow> = sqlx::query_as::<_, PersonRow>(&format!(
            "SELECT c.id, {NAME_COLUMNS} FROM clients c {} WHERE c.id = ANY($1)",
            crate::client_name_joins!("c.id")
        ))
        .bind(&ids)
        .fetch_all(&mut *self.conn)
        .await?
        .into_iter()
        .map(|row| (row.id, row.person))
        .collect();
        let wanted: Vec<i64> = rows.iter().filter_map(|r| r.tariff_id).collect();
        let tariffs: HashMap<i64, String> =
            sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM tariffs WHERE id = ANY($1)")
                .bind(&wanted)
                .fetch_all(&mut *self.conn)
                .await?
                .into_iter()
                .collect();
        let items = rows
            .into_iter()
            .filter_map(|row| {
                let person = people.remove(&row.client_id)?;
                Some(TrafficClient {
                    client_id: ClientId(row.client_id),
                    name: person.name(),
                    telegram_id: person.telegram_id,
                    telegram_username: person.telegram_username,
                    email: person.email,
                    tariff_name: row.tariff_id.and_then(|id| tariffs.get(&id).cloned()),
                    subscriptions: row.subscriptions,
                    period_bytes: row.period_bytes,
                    total_bytes: row.total_bytes,
                    total_partial: row.partial,
                    used_bytes: row.used_bytes,
                    limit_bytes: row.limit_bytes,
                    read_at: row.read_at,
                })
            })
            .collect();
        Ok(TrafficPage {
            items,
            clients,
            bytes,
            top_bytes,
        })
    }
}
