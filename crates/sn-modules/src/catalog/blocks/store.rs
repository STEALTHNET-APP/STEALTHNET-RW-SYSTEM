use chrono::{DateTime, Utc};
use sn_domain::ids::AdminId;
use sn_store::{ClientPerson, Db, StoreResult};
use std::collections::HashMap;
use uuid::Uuid;

pub const BY_ADMIN: &str = "admin";
pub const BY_TIME: &str = "time";
const HITS_MAX: i64 = 500;

const BLOCK_COLUMNS: &str = "b.id, b.address, b.reason, a.email AS admin, b.nodes, b.created_at, \
     b.until, b.lifted_at";

#[derive(Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Block {
    pub id: i64,
    pub address: String,
    pub reason: String,
    pub admin: Option<String>,
    pub nodes: Option<Vec<Uuid>>,
    pub created_at: DateTime<Utc>,
    pub until: Option<DateTime<Utc>>,
    pub lifted_at: Option<DateTime<Utc>>,
}

impl std::fmt::Debug for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Block")
            .field("id", &self.id)
            .field("until", &self.until)
            .field("lifted_at", &self.lifted_at)
            .finish_non_exhaustive()
    }
}

impl Block {
    pub fn covers(&self, node: Uuid) -> bool {
        self.nodes
            .as_ref()
            .is_none_or(|nodes| nodes.contains(&node))
    }

    pub fn seconds_left(&self, now: DateTime<Utc>) -> Option<u64> {
        match self.until {
            None => Some(0),
            Some(until) => u64::try_from((until - now).num_seconds())
                .ok()
                .filter(|left| *left > 0),
        }
    }
}

pub struct NewBlock<'a> {
    pub address: &'a str,
    pub reason: &'a str,
    pub admin: AdminId,
    pub nodes: Option<&'a [Uuid]>,
    pub until: Option<DateTime<Utc>>,
}

pub async fn add_block(
    db: &mut impl Db,
    new: &NewBlock<'_>,
    now: DateTime<Utc>,
) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "INSERT INTO ip_blocks (address, reason, admin_id, nodes, created_at, until) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (address) WHERE lifted_at IS NULL DO NOTHING RETURNING id",
    )
    .bind(new.address)
    .bind(new.reason)
    .bind(new.admin.0)
    .bind(new.nodes)
    .bind(now)
    .bind(new.until)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn expire(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<u64> {
    Ok(sqlx::query(
        "UPDATE ip_blocks SET lifted_at = until, lift_reason = $2 \
         WHERE lifted_at IS NULL AND until <= $1",
    )
    .bind(now)
    .bind(BY_TIME)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn live(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<Vec<Block>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {BLOCK_COLUMNS} FROM ip_blocks b LEFT JOIN admins a ON a.id = b.admin_id \
         WHERE b.lifted_at IS NULL AND (b.until IS NULL OR b.until > $1) \
         ORDER BY b.created_at DESC, b.id DESC"
    ))
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

pub async fn count_live(db: &mut impl Db) -> StoreResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM ip_blocks WHERE lifted_at IS NULL")
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn lifted_by_hand(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<Vec<Block>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {BLOCK_COLUMNS} FROM ip_blocks b LEFT JOIN admins a ON a.id = b.admin_id \
         WHERE b.lifted_at IS NOT NULL AND b.lift_reason = $1 AND (b.until IS NULL OR b.until > $2) \
         ORDER BY b.id"
    ))
    .bind(BY_ADMIN)
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

pub async fn block(db: &mut impl Db, id: i64) -> StoreResult<Option<Block>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {BLOCK_COLUMNS} FROM ip_blocks b LEFT JOIN admins a ON a.id = b.admin_id WHERE b.id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn lift(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE ip_blocks SET lifted_at = $2, lift_reason = $3 \
         WHERE id = $1 AND lifted_at IS NULL AND (until IS NULL OR until > $2)",
    )
    .bind(id)
    .bind(now)
    .bind(BY_ADMIN)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn blocked_among(
    db: &mut impl Db,
    addresses: &[String],
    now: DateTime<Utc>,
) -> StoreResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT address FROM ip_blocks WHERE address = ANY($1) AND lifted_at IS NULL \
           AND (until IS NULL OR until > $2)",
    )
    .bind(addresses)
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

pub async fn prune_blocks(db: &mut impl Db, before: DateTime<Utc>) -> StoreResult<u64> {
    Ok(sqlx::query("DELETE FROM ip_blocks WHERE lifted_at < $1")
        .bind(before)
        .execute(db.conn())
        .await?
        .rows_affected())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Mark {
    pub node_uuid: Uuid,
    pub epoch: String,
    pub synced_at: DateTime<Utc>,
}

pub async fn marks(db: &mut impl Db) -> StoreResult<HashMap<Uuid, Mark>> {
    let rows: Vec<Mark> = sqlx::query_as("SELECT node_uuid, epoch, synced_at FROM ip_block_nodes")
        .fetch_all(db.conn())
        .await?;
    Ok(rows.into_iter().map(|row| (row.node_uuid, row)).collect())
}

pub async fn set_marks(
    db: &mut impl Db,
    nodes: &[(Uuid, String)],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    if nodes.is_empty() {
        return Ok(());
    }
    let uuids: Vec<Uuid> = nodes.iter().map(|(uuid, _)| *uuid).collect();
    let epochs: Vec<&str> = nodes.iter().map(|(_, epoch)| epoch.as_str()).collect();
    sqlx::query(
        "INSERT INTO ip_block_nodes (node_uuid, epoch, synced_at) \
         SELECT t.node, t.epoch, $3 FROM unnest($1::uuid[], $2::text[]) AS t(node, epoch) \
         ON CONFLICT (node_uuid) DO UPDATE SET epoch = EXCLUDED.epoch, synced_at = EXCLUDED.synced_at",
    )
    .bind(&uuids)
    .bind(&epochs)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn drop_marks(db: &mut impl Db, nodes: &[Uuid]) -> StoreResult<()> {
    if nodes.is_empty() {
        return Ok(());
    }
    sqlx::query("DELETE FROM ip_block_nodes WHERE node_uuid = ANY($1)")
        .bind(nodes)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn admin_network(
    db: &mut impl Db,
    network: &str,
    since: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM admin_login_addresses k JOIN admins a ON a.id = k.admin_id \
         WHERE a.disabled_at IS NULL AND k.address = $1 AND k.last_login_at > $2)",
    )
    .bind(network)
    .bind(since)
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sources {
    pub history: bool,
    pub torrents: bool,
}

impl Sources {
    pub const fn any(self) -> bool {
        self.history || self.torrents
    }

    fn rows(self) -> String {
        let mut parts = Vec::new();
        if self.history {
            parts.push(
                "SELECT host(i.ip) AS address, s.client_id, i.last_seen_at AS seen_at \
                 FROM client_ips i JOIN subscriptions s ON s.id = i.subscription_id \
                 WHERE i.ip = ANY($1::text[]::inet[]) AND i.last_seen_at >= $2",
            );
        }
        if self.torrents {
            parts.push(
                "SELECT address, client_id, happened_at AS seen_at FROM torrent_reports \
                 WHERE address = ANY($1::text[]) AND happened_at >= $2",
            );
        }
        parts.join(" UNION ALL ")
    }
}

pub async fn affected(
    db: &mut impl Db,
    addresses: &[String],
    since: DateTime<Utc>,
    sources: Sources,
) -> StoreResult<HashMap<String, i64>> {
    if !sources.any() || addresses.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT address, count(DISTINCT client_id) FROM ({}) t GROUP BY address",
        sources.rows()
    ))
    .bind(addresses)
    .bind(since)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Seen {
    pub client_id: i64,
    pub seen_at: DateTime<Utc>,
    pub total: i64,
}

pub async fn seen_on(
    db: &mut impl Db,
    address: &str,
    since: DateTime<Utc>,
    sources: Sources,
    limit: i64,
) -> StoreResult<Vec<Seen>> {
    if !sources.any() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(&format!(
        "SELECT client_id, max(seen_at) AS seen_at, count(*) OVER () AS total \
         FROM ({}) t GROUP BY client_id ORDER BY max(seen_at) DESC, client_id LIMIT $3",
        sources.rows()
    ))
    .bind(vec![address.to_string()])
    .bind(since)
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn people(
    db: &mut impl Db,
    ids: &[i64],
) -> StoreResult<HashMap<sn_domain::ids::ClientId, ClientPerson>> {
    crate::catalog::torrents::store::people(db, ids).await
}

const BAN_COLUMNS: &str = "b.id, b.hwid, b.title, b.action, b.reason, a.email AS admin, \
     b.created_at, b.checked_at";

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Ban {
    pub id: i64,
    pub hwid: String,
    pub title: String,
    pub action: String,
    pub reason: String,
    pub admin: Option<String>,
    pub created_at: DateTime<Utc>,
    pub checked_at: Option<DateTime<Utc>>,
}

pub struct NewBan<'a> {
    pub hwid: &'a str,
    pub title: &'a str,
    pub action: &'a str,
    pub reason: &'a str,
    pub admin: AdminId,
}

pub async fn add_ban(
    db: &mut impl Db,
    new: &NewBan<'_>,
    now: DateTime<Utc>,
) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "INSERT INTO device_bans (hwid, title, action, reason, admin_id, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (hwid) WHERE removed_at IS NULL DO NOTHING RETURNING id",
    )
    .bind(new.hwid)
    .bind(new.title)
    .bind(new.action)
    .bind(new.reason)
    .bind(new.admin.0)
    .bind(now)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn bans(db: &mut impl Db) -> StoreResult<Vec<Ban>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {BAN_COLUMNS} FROM device_bans b LEFT JOIN admins a ON a.id = b.admin_id \
         WHERE b.removed_at IS NULL ORDER BY b.created_at DESC, b.id DESC"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn count_bans(db: &mut impl Db) -> StoreResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM device_bans WHERE removed_at IS NULL")
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn ban(db: &mut impl Db, id: i64) -> StoreResult<Option<Ban>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {BAN_COLUMNS} FROM device_bans b LEFT JOIN admins a ON a.id = b.admin_id \
         WHERE b.id = $1 AND b.removed_at IS NULL"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn ban_of(db: &mut impl Db, hwid: &str) -> StoreResult<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM device_bans WHERE hwid = $1 AND removed_at IS NULL")
            .bind(hwid)
            .fetch_optional(db.conn())
            .await?,
    )
}

pub async fn bans_to_check(
    db: &mut impl Db,
    before: DateTime<Utc>,
    limit: i64,
) -> StoreResult<Vec<Ban>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {BAN_COLUMNS} FROM device_bans b LEFT JOIN admins a ON a.id = b.admin_id \
         WHERE b.removed_at IS NULL AND (b.checked_at IS NULL OR b.checked_at < $1) \
         ORDER BY b.checked_at NULLS FIRST, b.id LIMIT $2"
    ))
    .bind(before)
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn mark_checked(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query("UPDATE device_bans SET checked_at = $2 WHERE id = $1")
        .bind(id)
        .bind(now)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn set_title(db: &mut impl Db, id: i64, title: &str) -> StoreResult<()> {
    sqlx::query("UPDATE device_bans SET title = $2 WHERE id = $1 AND title = ''")
        .bind(id)
        .bind(title)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn set_action(db: &mut impl Db, id: i64, action: &str) -> StoreResult<()> {
    sqlx::query("UPDATE device_bans SET action = $2 WHERE id = $1")
        .bind(id)
        .bind(action)
        .execute(db.conn())
        .await?;
    sqlx::query(
        "UPDATE device_hits SET state = 'new', tries = 0, note = NULL \
         WHERE ban_id = $1 AND present AND state IN ('done', 'failed', 'lifted') AND $2 <> 'notify'",
    )
    .bind(id)
    .bind(action)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn remove_ban(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<bool> {
    Ok(
        sqlx::query("UPDATE device_bans SET removed_at = $2 WHERE id = $1 AND removed_at IS NULL")
            .bind(id)
            .bind(now)
            .execute(db.conn())
            .await?
            .rows_affected()
            > 0,
    )
}

pub async fn forget_removed(db: &mut impl Db) -> StoreResult<u64> {
    Ok(sqlx::query(
        "DELETE FROM device_bans b WHERE b.removed_at IS NOT NULL AND NOT EXISTS \
             (SELECT 1 FROM device_hits h WHERE h.ban_id = b.id AND h.state = 'off')",
    )
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn record_hits(
    db: &mut impl Db,
    ban: i64,
    found: &[(i64, DateTime<Utc>)],
    now: DateTime<Utc>,
    quiet: bool,
) -> StoreResult<u64> {
    if found.is_empty() {
        return Ok(0);
    }
    let users: Vec<i64> = found.iter().map(|(user, _)| *user).collect();
    let at: Vec<DateTime<Utc>> = found.iter().map(|(_, at)| *at).collect();
    let done = sqlx::query(
        "INSERT INTO device_hits (ban_id, client_id, subscription_id, device_at, first_at, last_at, alerted_at) \
         SELECT DISTINCT ON (s.id) $1, s.client_id, s.id, t.at, $4, $4, CASE WHEN $5 THEN $4 END \
         FROM unnest($2::bigint[], $3::timestamptz[]) AS t(remna_user, at) \
         JOIN subscriptions s ON s.remna_user_id = t.remna_user AND s.ended_at IS NULL \
         JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL \
         ORDER BY s.id, t.at DESC \
         ON CONFLICT (ban_id, subscription_id) DO UPDATE SET \
             times = device_hits.times + 1, device_at = EXCLUDED.device_at, \
             last_at = EXCLUDED.last_at, present = true, tries = 0, note = NULL, \
             state = CASE WHEN device_hits.state = 'off' THEN 'off' ELSE 'new' END \
         WHERE device_hits.device_at < EXCLUDED.device_at",
    )
    .bind(ban)
    .bind(&users)
    .bind(&at)
    .bind(now)
    .bind(quiet)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected())
}

pub async fn mark_present(db: &mut impl Db, ban: i64, users: &[i64]) -> StoreResult<()> {
    sqlx::query(
        "UPDATE device_hits h SET present = coalesce(s.remna_user_id = ANY($2), false) \
         FROM subscriptions s \
         WHERE h.ban_id = $1 AND s.id = h.subscription_id \
           AND h.present <> coalesce(s.remna_user_id = ANY($2), false)",
    )
    .bind(ban)
    .bind(users)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Holder {
    pub client_id: i64,
    pub subscription_id: i64,
    pub remna_user_id: i64,
}

pub async fn holders(db: &mut impl Db, users: &[i64]) -> StoreResult<Vec<Holder>> {
    if users.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "SELECT s.client_id, s.id AS subscription_id, s.remna_user_id FROM subscriptions s \
         JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL \
         WHERE s.remna_user_id = ANY($1) AND s.ended_at IS NULL ORDER BY s.client_id, s.id",
    )
    .bind(users)
    .fetch_all(db.conn())
    .await?)
}

pub async fn free_holders(db: &mut impl Db, users: &[i64]) -> StoreResult<Vec<i64>> {
    if users.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(
        "SELECT f.client_id FROM app_free_access f \
         JOIN clients c ON c.id = f.client_id AND c.deleted_at IS NULL \
         WHERE f.remna_user_id = ANY($1) ORDER BY f.client_id",
    )
    .bind(users)
    .fetch_all(db.conn())
    .await?)
}

pub async fn mark_gone(db: &mut impl Db, hwid: &str, remna_user: i64) -> StoreResult<()> {
    sqlx::query(
        "UPDATE device_hits h SET present = false FROM device_bans b, subscriptions s \
         WHERE b.id = h.ban_id AND b.removed_at IS NULL AND b.hwid = $1 \
           AND s.id = h.subscription_id AND s.remna_user_id = $2 AND h.present",
    )
    .bind(hwid)
    .bind(remna_user)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Hit {
    pub id: i64,
    pub ban_id: i64,
    pub client_id: i64,
    pub subscription_id: i64,
    pub last_at: DateTime<Utc>,
    pub times: i32,
    pub present: bool,
    pub state: String,
    pub note: Option<String>,
}

pub async fn hits(db: &mut impl Db) -> StoreResult<Vec<Hit>> {
    Ok(sqlx::query_as(
        "SELECT h.id, h.ban_id, h.client_id, h.subscription_id, h.last_at, h.times, h.present, \
                h.state, h.note \
         FROM device_hits h JOIN device_bans b ON b.id = h.ban_id AND b.removed_at IS NULL \
         ORDER BY h.ban_id, h.present DESC, h.last_at DESC, h.id",
    )
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Pending {
    pub id: i64,
    pub hwid: String,
    pub action: String,
    pub subscription_id: i64,
    pub present: bool,
    pub removed: bool,
    pub tries: i32,
}

const PENDING: &str = "SELECT h.id, b.hwid, b.action, h.subscription_id, h.present, \
     b.removed_at IS NOT NULL AS removed, h.tries \
     FROM device_hits h JOIN device_bans b ON b.id = h.ban_id";

pub async fn pending(db: &mut impl Db, limit: i64) -> StoreResult<Vec<Pending>> {
    Ok(sqlx::query_as(&format!(
        "{PENDING} WHERE h.state = 'new' AND b.removed_at IS NULL ORDER BY h.tries, h.id LIMIT $1"
    ))
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn to_give_back(db: &mut impl Db, everything: bool) -> StoreResult<Vec<Pending>> {
    Ok(sqlx::query_as(&format!(
        "{PENDING} WHERE h.state = 'off' AND ($1 OR b.removed_at IS NOT NULL OR b.action <> 'disable') \
         ORDER BY h.tries, h.id LIMIT $2"
    ))
    .bind(everything)
    .bind(HITS_MAX)
    .fetch_all(db.conn())
    .await?)
}

pub async fn retry_failed(db: &mut impl Db, ban: i64) -> StoreResult<()> {
    sqlx::query(
        "UPDATE device_hits SET state = 'new', tries = 0 \
         WHERE ban_id = $1 AND state = 'failed' AND present",
    )
    .bind(ban)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn set_state(
    db: &mut impl Db,
    id: i64,
    state: &str,
    note: Option<&str>,
    present: Option<bool>,
) -> StoreResult<()> {
    let note: Option<String> = note.map(|note| note.chars().take(300).collect());
    sqlx::query(
        "UPDATE device_hits SET state = $2, note = $3, present = coalesce($4, present), tries = 0 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(state)
    .bind(note)
    .bind(present)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn mark_tried(db: &mut impl Db, id: i64, note: &str) -> StoreResult<()> {
    let note: String = note.chars().take(300).collect();
    sqlx::query("UPDATE device_hits SET tries = tries + 1, note = $2 WHERE id = $1")
        .bind(id)
        .bind(note)
        .execute(db.conn())
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Notice {
    pub client_id: i64,
    pub title: String,
    pub action: String,
    pub state: String,
    pub present: bool,
    pub note: Option<String>,
}

pub async fn take_notices(
    db: &mut impl Db,
    now: DateTime<Utc>,
    again_before: DateTime<Utc>,
) -> StoreResult<Vec<Notice>> {
    Ok(sqlx::query_as(
        "UPDATE device_hits h SET alerted_at = $1 FROM device_bans b \
         WHERE b.id = h.ban_id AND b.removed_at IS NULL AND h.state <> 'new' \
           AND (h.alerted_at IS NULL OR (h.last_at > h.alerted_at AND h.alerted_at < $2)) \
         RETURNING h.client_id, b.title, b.action, h.state, h.present, h.note",
    )
    .bind(now)
    .bind(again_before)
    .fetch_all(db.conn())
    .await?)
}

pub async fn disabled_by_bans(db: &mut impl Db) -> StoreResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM device_hits WHERE state = 'off'")
            .fetch_one(db.conn())
            .await?,
    )
}
