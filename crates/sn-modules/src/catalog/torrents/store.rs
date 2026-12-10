use crate::context::TorrentSighting;
use chrono::{DateTime, Utc};
use sn_domain::ids::ClientId;
use sn_store::{ClientPerson, Db, StoreResult};
use std::collections::HashMap;
use std::net::IpAddr;
use uuid::Uuid;

const PRUNE_BATCH: i64 = 5_000;
const PRUNE_ROUNDS: usize = 200;
const CASES_MAX: i64 = 500;
pub const MEASURES_KEEP_DAYS: i64 = 180;

pub const RESTRICT: &str = "restrict";
pub const WARN: &str = "warn";

const ELIGIBLE: &str = "JOIN subscriptions s ON s.id = r.subscription_id AND s.ended_at IS NULL \
     AND (s.status IS NULL OR s.status = 'active') \
     JOIN clients c ON c.id = r.client_id AND c.deleted_at IS NULL AND c.status = 'active'";

pub fn canonical(address: &str) -> Option<String> {
    address
        .trim()
        .parse::<IpAddr>()
        .ok()
        .map(|ip| ip.to_canonical().to_string())
}

pub async fn insert(
    db: &mut impl Db,
    sightings: &[TorrentSighting],
    since: DateTime<Utc>,
) -> StoreResult<u64> {
    let mut users: Vec<i64> = Vec::with_capacity(sightings.len());
    let mut nodes: Vec<Uuid> = Vec::with_capacity(sightings.len());
    let mut names: Vec<String> = Vec::with_capacity(sightings.len());
    let mut addresses: Vec<String> = Vec::with_capacity(sightings.len());
    let mut blocked: Vec<bool> = Vec::with_capacity(sightings.len());
    let mut until: Vec<Option<DateTime<Utc>>> = Vec::with_capacity(sightings.len());
    let mut at: Vec<DateTime<Utc>> = Vec::with_capacity(sightings.len());
    for sighting in sightings.iter().filter(|s| s.at >= since) {
        let Some(address) = canonical(&sighting.address) else {
            continue;
        };
        users.push(sighting.remna_user.0);
        nodes.push(sighting.node);
        names.push(sighting.node_name.chars().take(100).collect());
        addresses.push(address);
        blocked.push(sighting.blocked);
        until.push(sighting.until);
        at.push(sighting.at);
    }
    if users.is_empty() {
        return Ok(0);
    }
    let done = sqlx::query(
        "INSERT INTO torrent_reports (client_id, subscription_id, remna_user_id, node_uuid, node_name, \
             address, blocked, blocked_until, happened_at) \
         SELECT s.client_id, s.id, t.remna_user, t.node, t.name, t.address, t.blocked, t.until, t.at \
         FROM unnest($1::bigint[], $2::uuid[], $3::text[], $4::text[], $5::boolean[], \
                     $6::timestamptz[], $7::timestamptz[]) \
              AS t(remna_user, node, name, address, blocked, until, at) \
         JOIN subscriptions s ON s.remna_user_id = t.remna_user \
         JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL \
         ON CONFLICT (remna_user_id, node_uuid, happened_at, address) DO NOTHING",
    )
    .bind(&users)
    .bind(&nodes)
    .bind(&names)
    .bind(&addresses)
    .bind(&blocked)
    .bind(&until)
    .bind(&at)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected())
}

pub async fn refresh_statistics(db: &mut impl Db) -> StoreResult<()> {
    sqlx::query("ANALYZE torrent_reports")
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn prune(db: &mut impl Db, before: DateTime<Utc>) -> StoreResult<u64> {
    let mut removed = 0;
    for _ in 0..PRUNE_ROUNDS {
        let done = sqlx::query(
            "DELETE FROM torrent_reports WHERE id IN \
                 (SELECT id FROM torrent_reports WHERE happened_at < $1 ORDER BY happened_at LIMIT $2)",
        )
        .bind(before)
        .bind(PRUNE_BATCH)
        .execute(db.conn())
        .await?
        .rows_affected();
        removed += done;
        if done < u64::try_from(PRUNE_BATCH).unwrap_or(u64::MAX) {
            break;
        }
    }
    Ok(removed)
}

pub async fn prune_measures(db: &mut impl Db, before: DateTime<Utc>) -> StoreResult<u64> {
    Ok(sqlx::query(
        "DELETE FROM torrent_measures WHERE created_at < $1 AND (kind = 'warn' OR lifted_at IS NOT NULL)",
    )
    .bind(before)
    .execute(db.conn())
    .await?
    .rows_affected())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ClientTotal {
    pub client_id: i64,
    pub reports: i64,
    pub last_at: Option<DateTime<Utc>>,
    pub total: i64,
}

pub async fn totals(
    db: &mut impl Db,
    from: DateTime<Utc>,
    limit: i64,
    offset: i64,
) -> StoreResult<Vec<ClientTotal>> {
    Ok(sqlx::query_as(
        "WITH seen AS (SELECT client_id, count(*) AS reports, max(happened_at) AS last_at \
                       FROM torrent_reports WHERE happened_at > $1 GROUP BY client_id), \
              paused AS (SELECT DISTINCT client_id FROM torrent_measures \
                         WHERE kind = 'restrict' AND done_at IS NOT NULL AND lifted_at IS NULL) \
         SELECT client_id, coalesce(seen.reports, 0) AS reports, seen.last_at, count(*) OVER () AS total \
         FROM seen FULL JOIN paused USING (client_id) \
         ORDER BY coalesce(seen.reports, 0) DESC, seen.last_at DESC NULLS LAST, client_id LIMIT $2 OFFSET $3",
    )
    .bind(from)
    .bind(limit)
    .bind(offset)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ClientNode {
    pub client_id: i64,
    pub node_uuid: Uuid,
    pub node_name: String,
}

pub async fn client_nodes(
    db: &mut impl Db,
    clients: &[i64],
    from: DateTime<Utc>,
) -> StoreResult<Vec<ClientNode>> {
    Ok(sqlx::query_as(
        "SELECT client_id, node_uuid, (array_agg(node_name ORDER BY happened_at DESC))[1] AS node_name \
         FROM torrent_reports WHERE client_id = ANY($1) AND happened_at > $2 \
         GROUP BY client_id, node_uuid ORDER BY client_id, count(*) DESC, node_uuid",
    )
    .bind(clients)
    .bind(from)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ClientAddress {
    pub client_id: i64,
    pub address: String,
    pub last_at: DateTime<Utc>,
    pub ever_blocked: bool,
    pub blocked_now: bool,
    pub forever: bool,
    pub until: Option<DateTime<Utc>>,
    pub lifted: bool,
}

pub async fn client_addresses(
    db: &mut impl Db,
    clients: &[i64],
    from: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StoreResult<Vec<ClientAddress>> {
    Ok(sqlx::query_as(
        "SELECT client_id, address, max(happened_at) AS last_at, bool_or(blocked) AS ever_blocked, \
             bool_or(blocked AND lifted_at IS NULL AND (blocked_until IS NULL OR blocked_until > $3)) AS blocked_now, \
             bool_or(blocked AND lifted_at IS NULL AND blocked_until IS NULL) AS forever, \
             max(blocked_until) FILTER (WHERE blocked AND lifted_at IS NULL) AS until, \
             bool_or(lifted_at IS NOT NULL) AS lifted \
         FROM torrent_reports WHERE client_id = ANY($1) AND happened_at > $2 \
         GROUP BY client_id, address ORDER BY client_id, max(happened_at) DESC, address",
    )
    .bind(clients)
    .bind(from)
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

pub async fn blocked_addresses(
    db: &mut impl Db,
    client: ClientId,
    now: DateTime<Utc>,
) -> StoreResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT address FROM torrent_reports \
         WHERE client_id = $1 AND blocked AND lifted_at IS NULL \
           AND (blocked_until IS NULL OR blocked_until > $2) ORDER BY address",
    )
    .bind(client.0)
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

pub async fn mark_unblocked(
    db: &mut impl Db,
    addresses: &[String],
    now: DateTime<Utc>,
) -> StoreResult<u64> {
    Ok(sqlx::query(
        "UPDATE torrent_reports SET lifted_at = $2 \
         WHERE address = ANY($1) AND blocked AND lifted_at IS NULL",
    )
    .bind(addresses)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn people(
    db: &mut impl Db,
    clients: &[i64],
) -> StoreResult<HashMap<ClientId, ClientPerson>> {
    let ids: Vec<ClientId> = clients.iter().map(|id| ClientId(*id)).collect();
    db.clients().people(&ids).await
}

pub async fn over(
    db: &mut impl Db,
    reports: u32,
    from: DateTime<Utc>,
    skip: &[i64],
) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT count(DISTINCT r.client_id) FROM \
             (SELECT client_id, subscription_id FROM torrent_reports \
              WHERE happened_at > $1 AND NOT (client_id = ANY($3)) \
              GROUP BY client_id, subscription_id HAVING count(*) >= $2) r {ELIGIBLE}"
    ))
    .bind(from)
    .bind(i64::from(reports))
    .bind(skip)
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Case {
    pub client_id: i64,
    pub subscription_id: i64,
    pub reports: i64,
}

pub async fn cases(
    db: &mut impl Db,
    kind: &str,
    reports: u32,
    from: DateTime<Utc>,
    quiet_after: Option<DateTime<Utc>>,
    skip: &[i64],
) -> StoreResult<Vec<Case>> {
    Ok(sqlx::query_as(&format!(
        "WITH last AS (SELECT subscription_id, max(coalesce(lifted_at, created_at)) AS at, \
                              bool_or(kind = 'restrict' AND lifted_at IS NULL) AS open \
                       FROM torrent_measures WHERE kind = $1 GROUP BY subscription_id) \
         SELECT r.client_id, r.subscription_id, r.reports FROM \
             (SELECT t.client_id, t.subscription_id, count(*) AS reports \
              FROM torrent_reports t LEFT JOIN last l ON l.subscription_id = t.subscription_id \
              WHERE t.happened_at > $2 AND NOT (t.client_id = ANY($5)) \
                AND NOT coalesce(l.open, false) \
                AND (l.at IS NULL OR t.happened_at > l.at) \
                AND (l.at IS NULL OR $4::timestamptz IS NULL OR l.at <= $4) \
              GROUP BY t.client_id, t.subscription_id HAVING count(*) >= $3) r {ELIGIBLE} \
         ORDER BY r.reports DESC, r.subscription_id LIMIT $6"
    ))
    .bind(kind)
    .bind(from)
    .bind(i64::from(reports))
    .bind(quiet_after)
    .bind(skip)
    .bind(CASES_MAX)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Measure {
    pub id: i64,
    pub kind: String,
    pub client_id: i64,
    pub subscription_id: i64,
    pub reports: i32,
    pub hours: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub tries: i32,
    pub done_at: Option<DateTime<Utc>>,
    pub told: bool,
    pub note: Option<String>,
    pub lift_due_at: Option<DateTime<Utc>>,
    pub lifted_at: Option<DateTime<Utc>>,
    pub lift_reason: Option<String>,
}

const MEASURE_COLUMNS: &str = "id, kind, client_id, subscription_id, reports, hours, created_at, tries, \
     done_at, told, note, lift_due_at, lifted_at, lift_reason";

pub async fn add_measure(
    db: &mut impl Db,
    kind: &str,
    case: &Case,
    hours: Option<u32>,
    now: DateTime<Utc>,
) -> StoreResult<Option<Measure>> {
    Ok(sqlx::query_as(&format!(
        "INSERT INTO torrent_measures (kind, client_id, subscription_id, reports, hours, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING RETURNING {MEASURE_COLUMNS}"
    ))
    .bind(kind)
    .bind(case.client_id)
    .bind(case.subscription_id)
    .bind(i32::try_from(case.reports).unwrap_or(i32::MAX))
    .bind(hours.map(|h| i32::try_from(h).unwrap_or(i32::MAX)))
    .bind(now)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn measure(db: &mut impl Db, id: i64) -> StoreResult<Option<Measure>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM torrent_measures WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn unfinished(db: &mut impl Db) -> StoreResult<Vec<Measure>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM torrent_measures \
         WHERE kind = 'restrict' AND done_at IS NULL AND lifted_at IS NULL ORDER BY id LIMIT $1"
    ))
    .bind(CASES_MAX)
    .fetch_all(db.conn())
    .await?)
}

pub async fn due(
    db: &mut impl Db,
    now: DateTime<Utc>,
    everything: bool,
) -> StoreResult<Vec<Measure>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM torrent_measures \
         WHERE kind = 'restrict' AND lifted_at IS NULL \
           AND ($2 OR (done_at IS NOT NULL AND lift_due_at <= $1)) ORDER BY id LIMIT $3"
    ))
    .bind(now)
    .bind(everything)
    .bind(CASES_MAX)
    .fetch_all(db.conn())
    .await?)
}

pub async fn open_restrictions(
    db: &mut impl Db,
    clients: &[i64],
) -> StoreResult<HashMap<i64, Measure>> {
    let rows: Vec<Measure> = sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM torrent_measures \
         WHERE client_id = ANY($1) AND kind = 'restrict' AND done_at IS NOT NULL AND lifted_at IS NULL \
         ORDER BY id"
    ))
    .bind(clients)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(|row| (row.client_id, row)).collect())
}

pub async fn restricted_now(db: &mut impl Db) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM torrent_measures \
         WHERE kind = 'restrict' AND done_at IS NOT NULL AND lifted_at IS NULL",
    )
    .fetch_one(db.conn())
    .await?)
}

pub async fn mark_told(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE torrent_measures SET told = true, done_at = coalesce(done_at, $2) WHERE id = $1",
    )
    .bind(id)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn mark_tried(db: &mut impl Db, id: i64, note: &str) -> StoreResult<()> {
    let note: String = note.chars().take(300).collect();
    sqlx::query("UPDATE torrent_measures SET tries = tries + 1, note = $2 WHERE id = $1")
        .bind(id)
        .bind(note)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn mark_done(
    db: &mut impl Db,
    id: i64,
    now: DateTime<Utc>,
    lift_due_at: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE torrent_measures SET done_at = $2, lift_due_at = $3 \
         WHERE id = $1 AND lifted_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .bind(lift_due_at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn close(
    db: &mut impl Db,
    id: i64,
    now: DateTime<Utc>,
    reason: &str,
    note: Option<&str>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE torrent_measures SET lifted_at = $2, lift_reason = $3, note = coalesce($4, note) \
         WHERE id = $1 AND lifted_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .bind(reason)
    .bind(note)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn lift_soon(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<u64> {
    Ok(sqlx::query(
        "UPDATE torrent_measures SET lift_due_at = $1, done_at = coalesce(done_at, $1) \
         WHERE kind = 'restrict' AND lifted_at IS NULL AND (lift_due_at IS NULL OR lift_due_at > $1)",
    )
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn newest(db: &mut impl Db) -> StoreResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM torrent_reports")
            .fetch_one(db.conn())
            .await?,
    )
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Newcomer {
    pub client_id: i64,
    pub node_name: String,
    pub week: i64,
}

pub async fn newcomers(
    db: &mut impl Db,
    after: i64,
    upto: i64,
    now: DateTime<Utc>,
) -> StoreResult<Vec<Newcomer>> {
    Ok(sqlx::query_as(
        "SELECT n.client_id, n.node_name, \
             (SELECT count(*) FROM torrent_reports w WHERE w.client_id = n.client_id \
                AND w.happened_at > $3 - interval '7 days') AS week \
         FROM (SELECT r.client_id, min(r.id) AS first, min(r.happened_at) AS started, \
                      (array_agg(r.node_name ORDER BY r.happened_at DESC))[1] AS node_name \
               FROM torrent_reports r WHERE r.id > $1 AND r.id <= $2 AND r.happened_at > $3 - interval '24 hours' \
               GROUP BY r.client_id) n \
         WHERE NOT EXISTS (SELECT 1 FROM torrent_reports p WHERE p.client_id = n.client_id AND p.id <= $1 \
                             AND p.happened_at > n.started - interval '24 hours') \
         ORDER BY n.first",
    )
    .bind(after)
    .bind(upto)
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}
