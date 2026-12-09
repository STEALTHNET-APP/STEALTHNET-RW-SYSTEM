use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::AdminId;
use sn_store::Db;

const CHANNEL_COLUMNS: &str = "c.id, c.kind, c.name, c.email, c.endpoint_id, c.kinds, c.quiet_from, c.quiet_to, \
     c.active, c.failures, c.last_ok_at, c.last_error, c.last_error_at, c.created_at, \
     (SELECT count(*) FROM alert_channel_queue q WHERE q.channel_id = c.id AND q.status = 'pending') AS pending, \
     (SELECT count(*) FROM alert_channel_queue q WHERE q.channel_id = c.id AND q.status = 'pending' AND q.held) AS held";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ChannelRow {
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub email: Option<String>,
    pub endpoint_id: Option<i64>,
    pub kinds: Vec<String>,
    pub quiet_from: Option<i16>,
    pub quiet_to: Option<i16>,
    pub active: bool,
    pub failures: i32,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub pending: i64,
    pub held: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fields<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub email: Option<&'a str>,
    pub endpoint_id: Option<i64>,
    pub kinds: &'a [String],
    pub quiet_from: Option<i16>,
    pub quiet_to: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Route {
    pub id: i64,
    pub kinds: Vec<String>,
    pub quiet_from: Option<i16>,
    pub quiet_to: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewItem<'a> {
    pub channel_id: i64,
    pub kind: &'a str,
    pub html: &'a str,
    pub path: &'a str,
    pub held: bool,
    pub next_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Queued {
    pub id: i64,
    pub kind: String,
    pub html: String,
    pub path: String,
    pub attempts: i32,
    pub created_at: DateTime<Utc>,
}

pub async fn list(db: &mut impl Db) -> ServiceResult<Vec<ChannelRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {CHANNEL_COLUMNS} FROM alert_channels c ORDER BY c.id"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn get(db: &mut impl Db, id: i64) -> ServiceResult<Option<ChannelRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {CHANNEL_COLUMNS} FROM alert_channels c WHERE c.id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn count(db: &mut impl Db) -> ServiceResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM alert_channels")
        .fetch_one(db.conn())
        .await?)
}

pub async fn insert(db: &mut impl Db, fields: &Fields<'_>, by: AdminId) -> ServiceResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO alert_channels (kind, name, email, endpoint_id, kinds, quiet_from, quiet_to, created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8) RETURNING id",
    )
    .bind(fields.kind)
    .bind(fields.name)
    .bind(fields.email)
    .bind(fields.endpoint_id)
    .bind(fields.kinds)
    .bind(fields.quiet_from)
    .bind(fields.quiet_to)
    .bind(by.0)
    .fetch_one(db.conn())
    .await?)
}

pub async fn update(
    db: &mut impl Db,
    id: i64,
    fields: &Fields<'_>,
    by: AdminId,
) -> ServiceResult<bool> {
    let done = sqlx::query(
        "UPDATE alert_channels SET name = $2, email = $3, endpoint_id = $4, kinds = $5, quiet_from = $6, \
         quiet_to = $7, updated_by = $8, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(fields.name)
    .bind(fields.email)
    .bind(fields.endpoint_id)
    .bind(fields.kinds)
    .bind(fields.quiet_from)
    .bind(fields.quiet_to)
    .bind(by.0)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn set_active(
    db: &mut impl Db,
    id: i64,
    active: bool,
    by: AdminId,
) -> ServiceResult<bool> {
    let done = sqlx::query(
        "UPDATE alert_channels SET active = $2, failures = 0, updated_by = $3, updated_at = now() \
         WHERE id = $1 AND active <> $2",
    )
    .bind(id)
    .bind(active)
    .bind(by.0)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn delete(db: &mut impl Db, id: i64) -> ServiceResult<bool> {
    let done = sqlx::query("DELETE FROM alert_channels WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn skip_pending(db: &mut impl Db, channel: i64, reason: &str) -> ServiceResult<u64> {
    let done = sqlx::query(
        "UPDATE alert_channel_queue SET status = 'skipped', error = $2 \
         WHERE channel_id = $1 AND status = 'pending'",
    )
    .bind(channel)
    .bind(reason)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected())
}

pub async fn routes(db: &mut impl Db) -> ServiceResult<Vec<Route>> {
    Ok(sqlx::query_as(
        "SELECT id, kinds, quiet_from, quiet_to FROM alert_channels WHERE active ORDER BY id",
    )
    .fetch_all(db.conn())
    .await?)
}

pub async fn any_active(db: &mut impl Db) -> ServiceResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM alert_channels WHERE active)")
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn enqueue(db: &mut impl Db, items: &[NewItem<'_>]) -> ServiceResult<()> {
    if items.is_empty() {
        return Ok(());
    }
    let channels: Vec<i64> = items.iter().map(|i| i.channel_id).collect();
    let kinds: Vec<&str> = items.iter().map(|i| i.kind).collect();
    let htmls: Vec<&str> = items.iter().map(|i| i.html).collect();
    let paths: Vec<&str> = items.iter().map(|i| i.path).collect();
    let held: Vec<bool> = items.iter().map(|i| i.held).collect();
    let next: Vec<DateTime<Utc>> = items.iter().map(|i| i.next_at).collect();
    let created: Vec<DateTime<Utc>> = items.iter().map(|i| i.created_at).collect();
    sqlx::query(
        "INSERT INTO alert_channel_queue (channel_id, kind, html, path, held, next_at, created_at) \
         SELECT * FROM UNNEST($1::bigint[], $2::text[], $3::text[], $4::text[], $5::boolean[], \
         $6::timestamptz[], $7::timestamptz[])",
    )
    .bind(&channels)
    .bind(&kinds)
    .bind(&htmls)
    .bind(&paths)
    .bind(&held)
    .bind(&next)
    .bind(&created)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn expire(db: &mut impl Db, before: DateTime<Utc>) -> ServiceResult<u64> {
    let done = sqlx::query(
        "UPDATE alert_channel_queue SET status = 'skipped', \
         error = 'не доставлено за сутки: канал был выключен или недоступен' \
         WHERE status = 'pending' AND next_at < $1",
    )
    .bind(before)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected())
}

pub async fn due_channels(db: &mut impl Db, now: DateTime<Utc>) -> ServiceResult<Vec<ChannelRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {CHANNEL_COLUMNS} FROM alert_channels c WHERE c.active AND EXISTS \
         (SELECT 1 FROM alert_channel_queue q WHERE q.channel_id = c.id AND q.status = 'pending' AND q.next_at <= $1) \
         ORDER BY c.id"
    ))
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

pub async fn claim(
    db: &mut impl Db,
    channel: i64,
    now: DateTime<Utc>,
    lease_until: DateTime<Utc>,
    limit: i64,
) -> ServiceResult<Vec<Queued>> {
    let mut rows: Vec<Queued> = sqlx::query_as(
        "UPDATE alert_channel_queue q SET next_at = $3 \
         WHERE q.id IN (SELECT id FROM alert_channel_queue \
         WHERE channel_id = $1 AND status = 'pending' AND next_at <= $2 \
         ORDER BY id LIMIT $4 FOR UPDATE SKIP LOCKED) \
         RETURNING q.id, q.kind, q.html, q.path, q.attempts, q.created_at",
    )
    .bind(channel)
    .bind(now)
    .bind(lease_until)
    .bind(limit)
    .fetch_all(db.conn())
    .await?;
    rows.sort_by_key(|q| q.id);
    Ok(rows)
}

pub async fn sent(db: &mut impl Db, ids: &[i64], at: DateTime<Utc>) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channel_queue SET status = 'sent', sent_at = $2, attempts = attempts + 1, error = NULL \
         WHERE id = ANY($1)",
    )
    .bind(ids)
    .bind(at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn retry(
    db: &mut impl Db,
    id: i64,
    attempts: i32,
    next_at: DateTime<Utc>,
    error: &str,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channel_queue SET attempts = $2, next_at = $3, error = $4 WHERE id = $1",
    )
    .bind(id)
    .bind(attempts)
    .bind(next_at)
    .bind(error)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn failed(db: &mut impl Db, id: i64, attempts: i32, error: &str) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channel_queue SET status = 'failed', attempts = $2, error = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(attempts)
    .bind(error)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn note_ok(db: &mut impl Db, channel: i64, at: DateTime<Utc>) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET failures = 0, last_ok_at = $2, last_error = NULL, last_error_at = NULL \
         WHERE id = $1",
    )
    .bind(channel)
    .bind(at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn note_failure(
    db: &mut impl Db,
    channel: i64,
    at: DateTime<Utc>,
    error: &str,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET failures = failures + 1, last_error = $3, last_error_at = $2 WHERE id = $1",
    )
    .bind(channel)
    .bind(at)
    .bind(error)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn cleanup(db: &mut impl Db, before: DateTime<Utc>) -> ServiceResult<u64> {
    let done = sqlx::query(
        "DELETE FROM alert_channel_queue WHERE status <> 'pending' AND created_at < $1",
    )
    .bind(before)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected())
}

pub async fn endpoint_name(db: &mut impl Db, id: i64) -> ServiceResult<Option<(String, bool)>> {
    Ok(
        sqlx::query_as("SELECT name, active FROM webhook_endpoints WHERE id = $1")
            .bind(id)
            .fetch_optional(db.conn())
            .await?,
    )
}

pub async fn endpoints(db: &mut impl Db) -> ServiceResult<Vec<(i64, String, String, bool)>> {
    Ok(
        sqlx::query_as("SELECT id, name, url, active FROM webhook_endpoints ORDER BY id")
            .fetch_all(db.conn())
            .await?,
    )
}

pub async fn claim_stamp(
    db: &mut impl Db,
    key: &str,
    field: &str,
    stamp: &str,
) -> ServiceResult<bool> {
    let done = sqlx::query(
        "INSERT INTO settings (key, value, updated_at) \
         VALUES ($1, jsonb_build_object($2::text, $3::text), now()) \
         ON CONFLICT (key) DO UPDATE SET value = settings.value || EXCLUDED.value, updated_at = now() \
         WHERE settings.value ->> $2 IS DISTINCT FROM $3",
    )
    .bind(key)
    .bind(field)
    .bind(stamp)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn drop_setting(
    db: &mut impl Db,
    key: &str,
    value: &serde_json::Value,
) -> ServiceResult<bool> {
    let done = sqlx::query("DELETE FROM settings WHERE key = $1 AND value = $2")
        .bind(key)
        .bind(value)
        .execute(db.conn())
        .await?;
    Ok(done.rows_affected() > 0)
}
