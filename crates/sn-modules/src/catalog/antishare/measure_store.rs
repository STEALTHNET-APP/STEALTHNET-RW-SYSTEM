use super::measures::{Past, Step};
use chrono::{DateTime, Duration, Utc};
use sn_store::{Db, StoreResult, effective_status};
use std::collections::HashMap;

pub const TARGETS_MAX: i64 = 5_000;
const KEEP_DAYS: i64 = 180;
const NOTE_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub subscription_id: i64,
    pub client_id: i64,
    pub score: i32,
    pub paying: bool,
    pub past: Past,
}

#[derive(sqlx::FromRow)]
struct TargetRow {
    subscription_id: i64,
    client_id: i64,
    score: i32,
    paying: bool,
    warned_at: Option<DateTime<Utc>>,
    dropped_at: Option<DateTime<Utc>>,
    suspended_at: Option<DateTime<Utc>>,
    failed_at: Option<DateTime<Utc>>,
}

pub async fn targets(
    db: &mut impl Db,
    score: i32,
    seen_after: DateTime<Utc>,
) -> StoreResult<Vec<Target>> {
    let rows: Vec<TargetRow> = sqlx::query_as(&format!(
        "SELECT c.subscription_id, s.client_id, c.score, s.kind <> 'trial' AS paying, c.warned_at, \
             c.dropped_at, m.suspended_at, m.failed_at \
         FROM antishare_cases c \
         JOIN subscriptions s ON s.id = c.subscription_id AND s.ended_at IS NULL \
         JOIN clients k ON k.id = s.client_id AND k.deleted_at IS NULL AND k.status = 'active' \
         CROSS JOIN LATERAL (SELECT \
             max(COALESCE(x.closed_at, x.due_at, x.done_at)) \
                 FILTER (WHERE x.step = 'suspend' AND x.done_at IS NOT NULL) AS suspended_at, \
             max(x.closed_at) FILTER (WHERE x.done_at IS NULL \
                 AND x.close_reason IN ('skipped', 'failed', 'late')) AS failed_at, \
             COALESCE(bool_or(x.closed_at IS NULL), false) AS open \
             FROM antishare_measures x WHERE x.subscription_id = c.subscription_id) m \
         WHERE c.decision IS NULL AND c.score >= $1 AND {status} = 'active' AND NOT m.open \
           AND NOT EXISTS (SELECT 1 FROM antishare_skips p WHERE p.client_id = s.client_id) \
           AND EXISTS (SELECT 1 FROM antishare_episodes e WHERE e.subscription_id = c.subscription_id \
                 AND e.ended_at >= $2 AND (e.kind = 'networks' \
                     OR (e.kind = 'countries' AND e.details ->> 'over' = 'true'))) \
         ORDER BY c.score DESC, c.subscription_id LIMIT $3",
        status = effective_status("s", "now()")
    ))
    .bind(score)
    .bind(seen_after)
    .bind(TARGETS_MAX)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Target {
            subscription_id: row.subscription_id,
            client_id: row.client_id,
            score: row.score,
            paying: row.paying,
            past: Past {
                warned: row.warned_at,
                dropped: row.dropped_at,
                suspended: row.suspended_at,
                failed: row.failed_at,
            },
        })
        .collect())
}

fn measure_sql(tail: &str) -> String {
    format!(
        "SELECT m.id, m.step, s.client_id, m.subscription_id, m.score, m.hours, m.created_at, m.tries, \
             m.done_at, m.told, m.due_at, m.closed_at, m.close_reason \
         FROM antishare_measures m JOIN subscriptions s ON s.id = m.subscription_id {tail}"
    )
}

#[derive(sqlx::FromRow)]
struct MeasureRow {
    id: i64,
    step: String,
    client_id: i64,
    subscription_id: i64,
    score: i32,
    hours: Option<i32>,
    created_at: DateTime<Utc>,
    tries: i32,
    done_at: Option<DateTime<Utc>>,
    told: bool,
    due_at: Option<DateTime<Utc>>,
    closed_at: Option<DateTime<Utc>>,
    close_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measure {
    pub id: i64,
    pub step: Step,
    pub client_id: i64,
    pub subscription_id: i64,
    pub score: i32,
    pub hours: i64,
    pub created_at: DateTime<Utc>,
    pub tries: i32,
    pub done_at: Option<DateTime<Utc>>,
    pub told: bool,
    pub due_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub close_reason: Option<String>,
}

impl MeasureRow {
    fn read(self) -> Option<Measure> {
        Some(Measure {
            id: self.id,
            step: Step::parse(&self.step)?,
            client_id: self.client_id,
            subscription_id: self.subscription_id,
            score: self.score,
            hours: i64::from(self.hours.unwrap_or(1).max(1)),
            created_at: self.created_at,
            tries: self.tries,
            done_at: self.done_at,
            told: self.told,
            due_at: self.due_at,
            closed_at: self.closed_at,
            close_reason: self.close_reason,
        })
    }
}

fn read(rows: Vec<MeasureRow>) -> Vec<Measure> {
    rows.into_iter().filter_map(MeasureRow::read).collect()
}

impl Measure {
    pub fn holding(&self) -> bool {
        self.step == Step::Suspend && self.done_at.is_some() && self.closed_at.is_none()
    }

    pub fn touched(&self) -> bool {
        self.step == Step::Suspend && (self.done_at.is_some() || self.tries > 0)
    }
}

pub async fn add(
    db: &mut impl Db,
    target: &Target,
    step: Step,
    opening: bool,
    hours: u32,
    now: DateTime<Utc>,
) -> StoreResult<Option<Measure>> {
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO antishare_measures (step, subscription_id, score, opening, hours, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (subscription_id) WHERE closed_at IS NULL DO NOTHING RETURNING id",
    )
    .bind(step.as_str())
    .bind(target.subscription_id)
    .bind(target.score)
    .bind(opening)
    .bind((step == Step::Suspend).then(|| i32::try_from(hours).unwrap_or(i32::MAX)))
    .bind(now)
    .fetch_optional(db.conn())
    .await?;
    match id {
        Some(id) => measure(db, id).await,
        None => Ok(None),
    }
}

pub async fn measure(db: &mut impl Db, id: i64) -> StoreResult<Option<Measure>> {
    let row: Option<MeasureRow> = sqlx::query_as(&measure_sql("WHERE m.id = $1"))
        .bind(id)
        .fetch_optional(db.conn())
        .await?;
    Ok(row.and_then(MeasureRow::read))
}

pub async fn pending(db: &mut impl Db) -> StoreResult<Vec<Measure>> {
    Ok(read(
        sqlx::query_as(&measure_sql(
            "WHERE m.closed_at IS NULL AND m.done_at IS NULL ORDER BY m.id LIMIT $1",
        ))
        .bind(TARGETS_MAX)
        .fetch_all(db.conn())
        .await?,
    ))
}

pub async fn due(
    db: &mut impl Db,
    now: DateTime<Utc>,
    everything: bool,
) -> StoreResult<Vec<Measure>> {
    Ok(read(
        sqlx::query_as(&measure_sql(
            "WHERE m.closed_at IS NULL \
               AND ($2 OR (m.step = 'suspend' AND m.done_at IS NOT NULL AND m.due_at <= $1)) \
             ORDER BY m.id LIMIT $3",
        ))
        .bind(now)
        .bind(everything)
        .bind(TARGETS_MAX)
        .fetch_all(db.conn())
        .await?,
    ))
}

pub async fn open_of(db: &mut impl Db, subscriptions: &[i64]) -> StoreResult<Vec<Measure>> {
    Ok(read(
        sqlx::query_as(&measure_sql(
            "WHERE m.subscription_id = ANY($1) AND m.closed_at IS NULL ORDER BY m.id",
        ))
        .bind(subscriptions)
        .fetch_all(db.conn())
        .await?,
    ))
}

pub async fn latest(db: &mut impl Db, subscriptions: &[i64]) -> StoreResult<HashMap<i64, Measure>> {
    let rows: Vec<MeasureRow> = sqlx::query_as(&measure_sql(
        "WHERE m.id IN (SELECT DISTINCT ON (x.subscription_id) x.id FROM antishare_measures x \
             WHERE x.subscription_id = ANY($1) AND x.done_at IS NOT NULL \
             ORDER BY x.subscription_id, x.done_at DESC, x.id DESC)",
    ))
    .bind(subscriptions)
    .fetch_all(db.conn())
    .await?;
    Ok(read(rows)
        .into_iter()
        .map(|m| (m.subscription_id, m))
        .collect())
}

pub async fn holding_client(db: &mut impl Db, client: i64) -> StoreResult<Vec<Measure>> {
    Ok(read(
        sqlx::query_as(&measure_sql(
            "WHERE s.client_id = $1 AND m.step = 'suspend' AND m.done_at IS NOT NULL \
                 AND m.closed_at IS NULL ORDER BY m.id",
        ))
        .bind(client)
        .fetch_all(db.conn())
        .await?,
    ))
}

pub async fn holding_count(db: &mut impl Db) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM antishare_measures \
         WHERE step = 'suspend' AND done_at IS NOT NULL AND closed_at IS NULL",
    )
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct Opened {
    pub hour: i64,
    pub approved: i64,
}

impl Opened {
    pub fn add(&mut self) {
        self.hour += 1;
        self.approved += 1;
    }
}

pub async fn opened(
    db: &mut impl Db,
    hour: DateTime<Utc>,
    approved: DateTime<Utc>,
) -> StoreResult<Opened> {
    Ok(sqlx::query_as(
        "SELECT count(*) FILTER (WHERE created_at > $1) AS hour, \
                count(*) FILTER (WHERE created_at > $2) AS approved \
         FROM antishare_measures WHERE created_at > LEAST($1, $2) AND opening \
           AND (done_at IS NOT NULL OR closed_at IS NULL)",
    )
    .bind(hour)
    .bind(approved)
    .fetch_one(db.conn())
    .await?)
}

pub async fn mark_told(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query("UPDATE antishare_measures SET told = true WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn mark_tried(db: &mut impl Db, id: i64) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE antishare_measures SET tries = tries + 1 \
         WHERE id = $1 AND closed_at IS NULL AND done_at IS NULL",
    )
    .bind(id)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn set_note(db: &mut impl Db, id: i64, note: &str) -> StoreResult<()> {
    let note: String = note.chars().take(NOTE_MAX).collect();
    sqlx::query("UPDATE antishare_measures SET note = $2 WHERE id = $1")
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
    due_at: Option<DateTime<Utc>>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE antishare_measures SET done_at = $2, due_at = $3, \
             closed_at = CASE WHEN $3::timestamptz IS NULL THEN $2 END, \
             close_reason = CASE WHEN $3::timestamptz IS NULL THEN 'done' END \
         WHERE id = $1 AND closed_at IS NULL AND done_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .bind(due_at)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn close(
    db: &mut impl Db,
    id: i64,
    now: DateTime<Utc>,
    reason: &str,
    note: Option<&str>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE antishare_measures SET closed_at = $2, close_reason = $3, note = COALESCE($4, note) \
         WHERE id = $1 AND closed_at IS NULL",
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

pub async fn lift_soon(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_measures SET done_at = COALESCE(done_at, $2), due_at = $2 \
         WHERE id = $1 AND step = 'suspend' AND closed_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn take_back(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_measures SET closed_at = NULL, close_reason = NULL, \
             done_at = COALESCE(done_at, $2), due_at = $2 \
         WHERE id = $1 AND step = 'suspend' AND closed_at IS NOT NULL",
    )
    .bind(id)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn let_go(db: &mut impl Db, step: Step, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_measures SET closed_at = $2, close_reason = 'off' \
         WHERE step = $1 AND closed_at IS NULL AND done_at IS NULL AND (step <> 'suspend' OR tries = 0)",
    )
    .bind(step.as_str())
    .bind(now)
    .execute(db.conn())
    .await?;
    sqlx::query(
        "UPDATE antishare_measures SET done_at = COALESCE(done_at, $2), due_at = $2 \
         WHERE step = $1 AND step = 'suspend' AND closed_at IS NULL AND (due_at IS NULL OR due_at > $2)",
    )
    .bind(step.as_str())
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn prune(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query("DELETE FROM antishare_measures WHERE created_at < $1 AND closed_at IS NOT NULL")
        .bind(now - Duration::days(KEEP_DAYS))
        .execute(db.conn())
        .await?;
    Ok(())
}
