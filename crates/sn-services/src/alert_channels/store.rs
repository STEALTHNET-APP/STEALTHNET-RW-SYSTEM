use super::telegram::Group;
use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::AdminId;
use sn_store::Db;
use std::collections::BTreeMap;

const READY: &str = "c.active AND (c.kind <> 'telegram' OR c.chat_id IS NOT NULL)";
const CHANNEL_COLUMNS: &str = "c.id, c.kind, c.name, c.email, c.endpoint_id, c.bot_username, c.chat_id, c.chat_title, \
     c.forum, c.by_topic, c.topics_problem, c.link_hash, c.link_until, c.kinds, c.quiet_from, c.quiet_to, \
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
    pub bot_username: Option<String>,
    pub chat_id: Option<i64>,
    pub chat_title: Option<String>,
    pub forum: bool,
    pub by_topic: bool,
    pub topics_problem: Option<String>,
    #[serde(skip_serializing)]
    pub link_hash: Option<String>,
    pub link_until: Option<DateTime<Utc>>,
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
    pub bot_username: Option<&'a str>,
    pub by_topic: bool,
    pub kinds: &'a [String],
    pub quiet_from: Option<i16>,
    pub quiet_to: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub chat_id: Option<i64>,
    pub forum: bool,
    pub by_topic: bool,
    pub topics: BTreeMap<String, i64>,
    pub topics_retry_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Route {
    pub id: i64,
    pub kind: String,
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
        "INSERT INTO alert_channels (kind, name, email, endpoint_id, kinds, quiet_from, quiet_to, created_by, updated_by, \
         bot_username, by_topic) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8, $9, $10) RETURNING id",
    )
    .bind(fields.kind)
    .bind(fields.name)
    .bind(fields.email)
    .bind(fields.endpoint_id)
    .bind(fields.kinds)
    .bind(fields.quiet_from)
    .bind(fields.quiet_to)
    .bind(by.0)
    .bind(fields.bot_username)
    .bind(fields.by_topic)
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
         quiet_to = $7, updated_by = $8, updated_at = now(), bot_username = coalesce($9, bot_username), \
         by_topic = $10 WHERE id = $1",
    )
    .bind(id)
    .bind(fields.name)
    .bind(fields.email)
    .bind(fields.endpoint_id)
    .bind(fields.kinds)
    .bind(fields.quiet_from)
    .bind(fields.quiet_to)
    .bind(by.0)
    .bind(fields.bot_username)
    .bind(fields.by_topic)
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
    Ok(sqlx::query_as(&format!(
        "SELECT c.id, c.kind, c.kinds, c.quiet_from, c.quiet_to FROM alert_channels c WHERE {READY} ORDER BY c.id"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn any_active(db: &mut impl Db) -> ServiceResult<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT EXISTS (SELECT 1 FROM alert_channels c WHERE {READY})"
    ))
    .fetch_one(db.conn())
    .await?)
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
        "SELECT {CHANNEL_COLUMNS} FROM alert_channels c WHERE {READY} AND EXISTS \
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

pub async fn sent_since(
    db: &mut impl Db,
    channel: i64,
    since: DateTime<Utc>,
) -> ServiceResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM alert_channel_queue \
         WHERE channel_id = $1 AND status = 'sent' AND sent_at > $2",
    )
    .bind(channel)
    .bind(since)
    .fetch_one(db.conn())
    .await?)
}

pub async fn postpone(db: &mut impl Db, ids: &[i64], until: DateTime<Utc>) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channel_queue SET next_at = $2 WHERE id = ANY($1) AND status = 'pending'",
    )
    .bind(ids)
    .bind(until)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn hold(db: &mut impl Db, channel: i64, until: DateTime<Utc>) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channel_queue SET next_at = $2 \
         WHERE channel_id = $1 AND status = 'pending' AND next_at < $2",
    )
    .bind(channel)
    .bind(until)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn set_link(
    db: &mut impl Db,
    id: i64,
    hash: &str,
    until: DateTime<Utc>,
) -> ServiceResult<()> {
    sqlx::query("UPDATE alert_channels SET link_hash = $2, link_until = $3 WHERE id = $1")
        .bind(id)
        .bind(hash)
        .bind(until)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn set_group(
    db: &mut impl Db,
    id: i64,
    group: &Group,
    problem: Option<&str>,
    by: AdminId,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET \
         topics = CASE WHEN chat_id IS NOT DISTINCT FROM $2 THEN topics ELSE '{}'::jsonb END, \
         chat_id = $2, chat_title = $3, forum = $4, topics_problem = $5, topics_retry_at = NULL, \
         link_hash = NULL, link_until = NULL, failures = 0, last_error = NULL, last_error_at = NULL, \
         updated_by = $6, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(group.id)
    .bind(&group.title)
    .bind(group.forum)
    .bind(problem)
    .bind(by.0)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn refresh_group(
    db: &mut impl Db,
    id: i64,
    group: &Group,
    problem: Option<&str>,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET \
         topics = CASE WHEN chat_id IS NOT DISTINCT FROM $2 THEN topics ELSE '{}'::jsonb END, \
         chat_id = $2, chat_title = $3, forum = $4, topics_problem = $5, topics_retry_at = NULL \
         WHERE id = $1 AND chat_id IS NOT NULL",
    )
    .bind(id)
    .bind(group.id)
    .bind(&group.title)
    .bind(group.forum)
    .bind(problem)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn drop_group(db: &mut impl Db, id: i64) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET chat_id = NULL, chat_title = NULL, forum = false, topics = '{}'::jsonb, \
         topics_problem = NULL, topics_retry_at = NULL, link_hash = NULL, link_until = NULL WHERE id = $1",
    )
    .bind(id)
    .execute(db.conn())
    .await?;
    skip_pending(db, id, "группа отключена").await?;
    Ok(())
}

pub async fn move_group(db: &mut impl Db, id: i64, from: i64, to: i64) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET chat_id = $3, topics = '{}'::jsonb, topics_retry_at = NULL \
         WHERE id = $1 AND chat_id = $2",
    )
    .bind(id)
    .bind(from)
    .bind(to)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn place(db: &mut impl Db, id: i64) -> ServiceResult<Option<Place>> {
    type Raw = (
        Option<i64>,
        bool,
        bool,
        sqlx::types::Json<BTreeMap<String, i64>>,
        Option<DateTime<Utc>>,
    );
    let row: Option<Raw> = sqlx::query_as(
        "SELECT chat_id, forum, by_topic, topics, topics_retry_at FROM alert_channels WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(
        |(chat_id, forum, by_topic, topics, topics_retry_at)| Place {
            chat_id,
            forum,
            by_topic,
            topics: topics.0,
            topics_retry_at,
        },
    ))
}

pub async fn keep_topic(db: &mut impl Db, id: i64, name: &str, thread: i64) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET topics = topics || jsonb_build_object($2::text, $3::bigint), \
         topics_problem = NULL, topics_retry_at = NULL WHERE id = $1",
    )
    .bind(id)
    .bind(name)
    .bind(thread)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn forget_topic(db: &mut impl Db, id: i64, name: &str) -> ServiceResult<()> {
    sqlx::query("UPDATE alert_channels SET topics = topics - $2 WHERE id = $1")
        .bind(id)
        .bind(name)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn not_forum(db: &mut impl Db, id: i64) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET forum = false, topics = '{}'::jsonb, topics_problem = NULL, \
         topics_retry_at = NULL WHERE id = $1",
    )
    .bind(id)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn topics_wait(db: &mut impl Db, id: i64, until: DateTime<Utc>) -> ServiceResult<()> {
    sqlx::query("UPDATE alert_channels SET topics_retry_at = $2 WHERE id = $1")
        .bind(id)
        .bind(until)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn topics_refused(
    db: &mut impl Db,
    id: i64,
    problem: &str,
    until: DateTime<Utc>,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE alert_channels SET topics_problem = $2, topics_retry_at = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(problem)
    .bind(until)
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
