use super::measure::Sum;
use super::operators::{Network, Slice};
use crate::ip_networks::NetworkKind;
use chrono::{DateTime, Duration, Utc};
use sn_store::{Db, StoreResult};
use std::collections::HashMap;
use uuid::Uuid;

pub const KEEP_DAYS: i64 = 14;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watched {
    pub own: Vec<u16>,
    pub node: Vec<u16>,
    pub seen_at: Option<DateTime<Utc>>,
    pub failed: bool,
}

impl Watched {
    pub fn ports(&self) -> &[u16] {
        if self.own.is_empty() {
            &self.node
        } else {
            &self.own
        }
    }
}

type WatchedRow = (i64, Vec<i32>, Vec<i32>, Option<DateTime<Utc>>, bool);

fn ports(raw: Vec<i32>) -> Vec<u16> {
    raw.into_iter()
        .filter_map(|port| u16::try_from(port).ok().filter(|port| *port > 0))
        .collect()
}

fn numbers(ports: &[u16]) -> Vec<i32> {
    ports.iter().map(|port| i32::from(*port)).collect()
}

fn watched(row: WatchedRow) -> (i64, Watched) {
    let (id, own, node, seen_at, failed) = row;
    (
        id,
        Watched {
            own: ports(own),
            node: ports(node),
            seen_at,
            failed,
        },
    )
}

pub async fn all(db: &mut impl Db) -> StoreResult<HashMap<i64, Watched>> {
    let rows: Vec<WatchedRow> =
        sqlx::query_as("SELECT server_id, own_ports, node_ports, seen_at, failed FROM agent_ports")
            .fetch_all(db.conn())
            .await?;
    Ok(rows.into_iter().map(watched).collect())
}

pub async fn one(db: &mut impl Db, server: i64) -> StoreResult<Watched> {
    let row: Option<WatchedRow> = sqlx::query_as(
        "SELECT server_id, own_ports, node_ports, seen_at, failed FROM agent_ports WHERE server_id = $1",
    )
    .bind(server)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(|row| watched(row).1).unwrap_or_default())
}

pub async fn set_own(db: &mut impl Db, server: i64, ports: &[u16]) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO agent_ports (server_id, own_ports) VALUES ($1, $2) \
         ON CONFLICT (server_id) DO UPDATE SET own_ports = EXCLUDED.own_ports",
    )
    .bind(server)
    .bind(numbers(ports))
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn set_nodes(db: &mut impl Db, found: &HashMap<Uuid, Vec<u16>>) -> StoreResult<()> {
    let servers: Vec<(i64, Option<Uuid>)> =
        sqlx::query_as("SELECT id, node FROM agent_servers ORDER BY id")
            .fetch_all(db.conn())
            .await?;
    let before = all(db).await?;
    for (id, node) in servers {
        let next = node
            .and_then(|node| found.get(&node))
            .cloned()
            .unwrap_or_default();
        if before.get(&id).is_some_and(|watched| watched.node == next) {
            continue;
        }
        sqlx::query(
            "INSERT INTO agent_ports (server_id, node_ports) \
             SELECT id, $2 FROM agent_servers WHERE id = $1 \
             ON CONFLICT (server_id) DO UPDATE SET node_ports = EXCLUDED.node_ports",
        )
        .bind(id)
        .bind(numbers(&next))
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn saw(
    db: &mut impl Db,
    server: i64,
    failed: bool,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO agent_ports (server_id, seen_at, failed) VALUES ($1, $2, $3) \
         ON CONFLICT (server_id) DO UPDATE SET seen_at = EXCLUDED.seen_at, failed = EXCLUDED.failed",
    )
    .bind(server)
    .bind(now)
    .bind(failed)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn keep(
    db: &mut impl Db,
    server: i64,
    now: DateTime<Utc>,
    sums: &[(i64, Sum)],
) -> StoreResult<()> {
    if sums.is_empty() {
        return Ok(());
    }
    let column =
        |value: fn(&Sum) -> i64| sums.iter().map(|(_, sum)| value(sum)).collect::<Vec<_>>();
    sqlx::query(
        "INSERT INTO agent_quality (server_id, at, asn, people, active, sent, lost, speeds, speed, \
                delays, delay, passed, stuck) \
         SELECT $1, date_trunc('hour', $2::timestamptz, 'UTC'), * \
         FROM UNNEST($3::bigint[], $4::bigint[], $5::bigint[], $6::bigint[], $7::bigint[], $8::bigint[], \
                $9::bigint[], $10::bigint[], $11::bigint[], $12::bigint[], $13::bigint[]) \
         ON CONFLICT (server_id, at, asn) DO UPDATE SET \
                people = GREATEST(agent_quality.people, EXCLUDED.people), \
                active = agent_quality.active + EXCLUDED.active, \
                sent = agent_quality.sent + EXCLUDED.sent, \
                lost = agent_quality.lost + EXCLUDED.lost, \
                speeds = agent_quality.speeds + EXCLUDED.speeds, \
                speed = agent_quality.speed + EXCLUDED.speed, \
                delays = agent_quality.delays + EXCLUDED.delays, \
                delay = agent_quality.delay + EXCLUDED.delay, \
                passed = agent_quality.passed + EXCLUDED.passed, \
                stuck = agent_quality.stuck + EXCLUDED.stuck",
    )
    .bind(server)
    .bind(now)
    .bind(sums.iter().map(|(asn, _)| *asn).collect::<Vec<_>>())
    .bind(column(|sum| sum.people))
    .bind(column(|sum| sum.active))
    .bind(column(|sum| sum.sent))
    .bind(column(|sum| sum.lost))
    .bind(column(|sum| sum.speeds))
    .bind(column(|sum| sum.speed))
    .bind(column(|sum| sum.delays))
    .bind(column(|sum| sum.delay))
    .bind(column(|sum| sum.passed))
    .bind(column(|sum| sum.stuck))
    .execute(db.conn())
    .await?;
    Ok(())
}

const fn kind_text(kind: NetworkKind) -> &'static str {
    match kind {
        NetworkKind::Unknown => "unknown",
        NetworkKind::Home => "home",
        NetworkKind::Mobile => "mobile",
        NetworkKind::Hosting => "hosting",
        NetworkKind::Cdn => "cdn",
        NetworkKind::Private => "private",
    }
}

fn kind_of(text: &str) -> NetworkKind {
    match text {
        "home" => NetworkKind::Home,
        "mobile" => NetworkKind::Mobile,
        "hosting" => NetworkKind::Hosting,
        "cdn" => NetworkKind::Cdn,
        "private" => NetworkKind::Private,
        _ => NetworkKind::Unknown,
    }
}

pub async fn name(db: &mut impl Db, networks: &[Network]) -> StoreResult<()> {
    if networks.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO agent_networks (asn, name, kind) \
         SELECT * FROM UNNEST($1::bigint[], $2::text[], $3::text[]) \
         ON CONFLICT (asn) DO UPDATE SET name = EXCLUDED.name, kind = EXCLUDED.kind \
         WHERE (agent_networks.name, agent_networks.kind) IS DISTINCT FROM (EXCLUDED.name, EXCLUDED.kind)",
    )
    .bind(networks.iter().map(|n| n.asn).collect::<Vec<_>>())
    .bind(networks.iter().map(|n| n.name.clone()).collect::<Vec<_>>())
    .bind(networks.iter().map(|n| kind_text(n.kind)).collect::<Vec<_>>())
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn networks(db: &mut impl Db) -> StoreResult<HashMap<i64, Network>> {
    let rows: Vec<(i64, Option<String>, String)> =
        sqlx::query_as("SELECT asn, name, kind FROM agent_networks")
            .fetch_all(db.conn())
            .await?;
    Ok(rows
        .into_iter()
        .map(|(asn, name, kind)| {
            (
                asn,
                Network {
                    asn,
                    name,
                    kind: kind_of(&kind),
                },
            )
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub from: DateTime<Utc>,
    pub usual_from: DateTime<Utc>,
    pub hours: Option<Vec<i32>>,
}

const SUMS: &str = "sum(active)::bigint AS active, sum(sent)::bigint AS sent, sum(lost)::bigint AS lost, \
     sum(speeds)::bigint AS speeds, sum(speed)::bigint AS speed, sum(delays)::bigint AS delays, \
     sum(delay)::bigint AS delay, sum(passed)::bigint AS passed, sum(stuck)::bigint AS stuck";

pub async fn slices(db: &mut impl Db, window: &Window) -> StoreResult<Vec<Slice>> {
    Ok(sqlx::query_as(&format!(
        "SELECT server_id, asn, at >= $1 AS fresh, \
                count(DISTINCT date_trunc('day', at, 'UTC')) AS days, max(people) AS people, {SUMS} \
         FROM agent_quality \
         WHERE at >= $2 AND (at >= $1 OR $3::int[] IS NULL \
               OR extract(hour FROM at AT TIME ZONE 'UTC')::int = ANY($3)) \
         GROUP BY 1, 2, 3"
    ))
    .bind(window.from)
    .bind(window.usual_from)
    .bind(window.hours.clone())
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Hour {
    pub at: DateTime<Utc>,
    #[sqlx(flatten)]
    pub sum: Sum,
}

pub async fn hours(
    db: &mut impl Db,
    server: i64,
    networks: &[i64],
    from: DateTime<Utc>,
) -> StoreResult<Vec<Hour>> {
    Ok(sqlx::query_as(&format!(
        "SELECT at, sum(people)::bigint AS people, {SUMS} FROM agent_quality \
         WHERE server_id = $1 AND at >= $2 AND asn = ANY($3) GROUP BY at ORDER BY at"
    ))
    .bind(server)
    .bind(from)
    .bind(networks)
    .fetch_all(db.conn())
    .await?)
}

pub async fn forget(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query("DELETE FROM agent_quality WHERE at < $1")
        .bind(now - Duration::days(KEEP_DAYS))
        .execute(db.conn())
        .await?;
    sqlx::query(
        "DELETE FROM agent_networks n \
         WHERE NOT EXISTS (SELECT 1 FROM agent_quality q WHERE q.asn = n.asn)",
    )
    .execute(db.conn())
    .await?;
    Ok(())
}
