use crate::error::ServiceResult;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sn_domain::ids::AdminId;
use sn_store::Db;
use sqlx::types::Json;

const ENDPOINT_COLUMNS: &str = "w.id, w.name, w.url, w.events, w.active, w.disabled_reason, w.disabled_at, \
     w.failure_streak, w.failing_since, w.last_success_at, w.last_attempt_at, w.last_status, w.last_error, \
     w.created_at, \
     (SELECT count(*) FROM webhook_deliveries d WHERE d.endpoint_id = w.id AND d.status = 'pending') AS pending, \
     (SELECT count(*) FROM webhook_deliveries d WHERE d.endpoint_id = w.id AND d.status = 'failed') AS failed";

const DELIVERY_COLUMNS: &str = "id, event_id, kind, occurred_at, status, attempts, next_attempt_at, \
     last_attempt_at, http_status, duration_ms, error";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Endpoint {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub events: Vec<String>,
    pub active: bool,
    pub disabled_reason: Option<String>,
    pub disabled_at: Option<DateTime<Utc>>,
    pub failure_streak: i32,
    pub failing_since: Option<DateTime<Utc>>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub last_status: Option<i32>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub pending: i64,
    pub failed: i64,
    #[sqlx(skip)]
    pub key_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct DeliveryRow {
    pub id: i64,
    pub event_id: i64,
    pub kind: String,
    pub occurred_at: DateTime<Utc>,
    pub status: String,
    pub attempts: i32,
    pub next_attempt_at: Option<DateTime<Utc>>,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub http_status: Option<i32>,
    pub duration_ms: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct AttemptRow {
    pub attempt: i32,
    pub at: DateTime<Utc>,
    pub http_status: Option<i32>,
    pub duration_ms: i32,
    pub error: Option<String>,
    pub response: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Claimed {
    pub id: i64,
    pub event_id: i64,
    pub kind: String,
    pub payload: Value,
    pub occurred_at: DateTime<Utc>,
    pub attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: &'static str,
    pub attempts: u32,
    pub next_attempt_at: Option<DateTime<Utc>>,
    pub http_status: Option<u16>,
    pub duration_ms: u32,
    pub error: Option<String>,
    pub response: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    pub succeeded: bool,
    pub tail: i32,
    pub status: Option<u16>,
    pub error: Option<String>,
}

pub async fn list(db: &mut impl Db) -> ServiceResult<Vec<Endpoint>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {ENDPOINT_COLUMNS} FROM webhook_endpoints w ORDER BY w.id"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn get(db: &mut impl Db, id: i64) -> ServiceResult<Option<Endpoint>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {ENDPOINT_COLUMNS} FROM webhook_endpoints w WHERE w.id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn count(db: &mut impl Db) -> ServiceResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM webhook_endpoints")
        .fetch_one(db.conn())
        .await?)
}

pub async fn insert(
    db: &mut impl Db,
    name: &str,
    url: &str,
    events: &[String],
    by: AdminId,
) -> ServiceResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO webhook_endpoints (name, url, events, created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $4) RETURNING id",
    )
    .bind(name)
    .bind(url)
    .bind(events)
    .bind(by.0)
    .fetch_one(db.conn())
    .await?)
}

pub async fn update(
    db: &mut impl Db,
    id: i64,
    name: &str,
    url: &str,
    events: &[String],
    by: AdminId,
) -> ServiceResult<bool> {
    let done = sqlx::query(
        "UPDATE webhook_endpoints SET name = $2, url = $3, events = $4, updated_by = $5, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(name)
    .bind(url)
    .bind(events)
    .bind(by.0)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn enable(db: &mut impl Db, id: i64, by: AdminId) -> ServiceResult<bool> {
    let done = sqlx::query(
        "UPDATE webhook_endpoints SET active = true, disabled_reason = NULL, disabled_at = NULL, \
         failure_streak = 0, failing_since = NULL, updated_by = $2, updated_at = now() \
         WHERE id = $1 AND NOT active",
    )
    .bind(id)
    .bind(by.0)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn disable(
    db: &mut impl Db,
    id: i64,
    at: DateTime<Utc>,
    by: AdminId,
) -> ServiceResult<bool> {
    let done = sqlx::query(
        "UPDATE webhook_endpoints SET active = false, disabled_reason = 'manual', disabled_at = $2, \
         updated_by = $3, updated_at = now() WHERE id = $1 AND active",
    )
    .bind(id)
    .bind(at)
    .bind(by.0)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn auto_disable(
    db: &mut impl Db,
    id: i64,
    at: DateTime<Utc>,
    streak: i32,
    since: DateTime<Utc>,
) -> ServiceResult<Option<Endpoint>> {
    let changed: Option<i64> = sqlx::query_scalar(
        "UPDATE webhook_endpoints SET active = false, disabled_reason = 'failures', disabled_at = $2, \
         updated_at = now() \
         WHERE id = $1 AND active AND failure_streak >= $3 AND failing_since <= $4 RETURNING id",
    )
    .bind(id)
    .bind(at)
    .bind(streak)
    .bind(since)
    .fetch_optional(db.conn())
    .await?;
    match changed {
        Some(id) => get(db, id).await,
        None => Ok(None),
    }
}

pub async fn delete(db: &mut impl Db, id: i64) -> ServiceResult<bool> {
    let done = sqlx::query("DELETE FROM webhook_endpoints WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn skip_pending(db: &mut impl Db, endpoint: i64, reason: &str) -> ServiceResult<u64> {
    let done = sqlx::query(
        "UPDATE webhook_deliveries SET status = 'skipped', next_attempt_at = NULL, error = $2 \
         WHERE endpoint_id = $1 AND status = 'pending'",
    )
    .bind(endpoint)
    .bind(reason)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected())
}

pub async fn due_endpoints(db: &mut impl Db, now: DateTime<Utc>) -> ServiceResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT d.endpoint_id FROM webhook_deliveries d \
         JOIN webhook_endpoints w ON w.id = d.endpoint_id AND w.active \
         WHERE d.status = 'pending' AND (d.next_attempt_at IS NULL OR d.next_attempt_at <= $1)",
    )
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}

type ClaimedRow = (i64, i64, String, Json<Value>, DateTime<Utc>, i32);

pub async fn claim(
    db: &mut impl Db,
    endpoint: i64,
    now: DateTime<Utc>,
    lease_until: DateTime<Utc>,
    limit: i64,
) -> ServiceResult<Vec<Claimed>> {
    let rows: Vec<ClaimedRow> = sqlx::query_as(
        "UPDATE webhook_deliveries d SET next_attempt_at = $3 \
         WHERE d.id IN (SELECT id FROM webhook_deliveries \
         WHERE endpoint_id = $1 AND status = 'pending' AND (next_attempt_at IS NULL OR next_attempt_at <= $2) \
         ORDER BY next_attempt_at NULLS FIRST, id LIMIT $4 FOR UPDATE SKIP LOCKED) \
         RETURNING d.id, d.event_id, d.kind, d.payload, d.occurred_at, d.attempts",
    )
    .bind(endpoint)
    .bind(now)
    .bind(lease_until)
    .bind(limit)
    .fetch_all(db.conn())
    .await?;
    let mut out: Vec<Claimed> = rows
        .into_iter()
        .map(
            |(id, event_id, kind, payload, occurred_at, attempts)| Claimed {
                id,
                event_id,
                kind,
                payload: payload.0,
                occurred_at,
                attempts: u32::try_from(attempts.max(0)).unwrap_or_default(),
            },
        )
        .collect();
    out.sort_by_key(|c| c.id);
    Ok(out)
}

pub async fn record(
    db: &mut impl Db,
    endpoint: i64,
    delivery: i64,
    at: DateTime<Utc>,
    outcome: &Outcome,
) -> ServiceResult<bool> {
    let updated = sqlx::query(
        "UPDATE webhook_deliveries SET status = $3, attempts = $4, next_attempt_at = $5, last_attempt_at = $6, \
         http_status = $7, duration_ms = $8, error = $9 WHERE id = $1 AND endpoint_id = $2",
    )
    .bind(delivery)
    .bind(endpoint)
    .bind(outcome.status)
    .bind(i32::try_from(outcome.attempts).unwrap_or(i32::MAX))
    .bind(outcome.next_attempt_at)
    .bind(at)
    .bind(outcome.http_status.map(i32::from))
    .bind(i32::try_from(outcome.duration_ms).unwrap_or(i32::MAX))
    .bind(outcome.error.as_deref())
    .execute(db.conn())
    .await?;
    if updated.rows_affected() == 0 {
        return Ok(false);
    }
    if outcome.status == "skipped" {
        return Ok(true);
    }
    sqlx::query(
        "INSERT INTO webhook_attempts (delivery_id, endpoint_id, attempt, at, http_status, duration_ms, error, response) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(delivery)
    .bind(endpoint)
    .bind(i32::try_from(outcome.attempts.max(1)).unwrap_or(i32::MAX))
    .bind(at)
    .bind(outcome.http_status.map(i32::from))
    .bind(i32::try_from(outcome.duration_ms).unwrap_or(i32::MAX))
    .bind(outcome.error.as_deref())
    .bind(outcome.response.as_deref())
    .execute(db.conn())
    .await?;
    Ok(true)
}

pub async fn note_health(
    db: &mut impl Db,
    endpoint: i64,
    at: DateTime<Utc>,
    health: &Health,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE webhook_endpoints SET \
         failure_streak = CASE WHEN $3 THEN $4 ELSE failure_streak + $4 END, \
         failing_since = CASE WHEN $3 THEN CASE WHEN $4 > 0 THEN $2 END ELSE coalesce(failing_since, $2) END, \
         last_success_at = CASE WHEN $3 THEN $2 ELSE last_success_at END, \
         last_attempt_at = $2, last_status = $5, last_error = $6 \
         WHERE id = $1",
    )
    .bind(endpoint)
    .bind(at)
    .bind(health.succeeded)
    .bind(health.tail)
    .bind(health.status.map(i32::from))
    .bind(health.error.as_deref())
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn journal(
    db: &mut impl Db,
    endpoint: i64,
    only_failed: bool,
    before: Option<i64>,
    limit: i64,
) -> ServiceResult<Vec<DeliveryRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {DELIVERY_COLUMNS} FROM webhook_deliveries WHERE endpoint_id = $1 \
         AND ($2 = false OR status IN ('failed', 'skipped') OR (status = 'pending' AND attempts > 0)) \
         AND ($3::bigint IS NULL OR id < $3) ORDER BY id DESC LIMIT $4"
    ))
    .bind(endpoint)
    .bind(only_failed)
    .bind(before)
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn delivery(
    db: &mut impl Db,
    endpoint: i64,
    id: i64,
) -> ServiceResult<Option<(DeliveryRow, Value)>> {
    let row: Option<DeliveryRow> = sqlx::query_as(&format!(
        "SELECT {DELIVERY_COLUMNS} FROM webhook_deliveries WHERE endpoint_id = $1 AND id = $2"
    ))
    .bind(endpoint)
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let payload: Json<Value> =
        sqlx::query_scalar("SELECT payload FROM webhook_deliveries WHERE id = $1")
            .bind(id)
            .fetch_one(db.conn())
            .await?;
    Ok(Some((row, payload.0)))
}

pub async fn attempts(db: &mut impl Db, delivery: i64) -> ServiceResult<Vec<AttemptRow>> {
    Ok(sqlx::query_as(
        "SELECT attempt, at, http_status, duration_ms, error, response FROM webhook_attempts \
         WHERE delivery_id = $1 ORDER BY id DESC LIMIT 20",
    )
    .bind(delivery)
    .fetch_all(db.conn())
    .await?)
}

pub async fn retry(db: &mut impl Db, endpoint: i64, delivery: i64) -> ServiceResult<bool> {
    let done = sqlx::query(
        "UPDATE webhook_deliveries SET status = 'pending', attempts = 0, next_attempt_at = NULL \
         WHERE id = $1 AND endpoint_id = $2 AND status <> 'pending'",
    )
    .bind(delivery)
    .bind(endpoint)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn cleanup(db: &mut impl Db, before: DateTime<Utc>) -> ServiceResult<u64> {
    let attempts = sqlx::query("DELETE FROM webhook_attempts WHERE at < $1")
        .bind(before)
        .execute(db.conn())
        .await?;
    let deliveries =
        sqlx::query("DELETE FROM webhook_deliveries WHERE status <> 'pending' AND created_at < $1")
            .bind(before)
            .execute(db.conn())
            .await?;
    Ok(attempts.rows_affected() + deliveries.rows_affected())
}
