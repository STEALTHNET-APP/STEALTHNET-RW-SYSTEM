use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Utc};
use sn_domain::ids::RemnaUserId;
use sqlx::PgConnection;
use uuid::Uuid;

pub const CLIENT_SCOPES: [&str; 3] = ["user", "user_hwid_devices", "torrent_blocker"];

#[derive(Debug, Clone, PartialEq)]
pub struct NewRemnaEvent {
    pub body_sha256: Vec<u8>,
    pub scope: String,
    pub event: String,
    pub occurred_at: DateTime<Utc>,
    pub subject_kind: Option<String>,
    pub subject_id: Option<String>,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct RemnaEventRecord {
    pub id: i64,
    pub scope: String,
    pub event: String,
    pub occurred_at: DateTime<Utc>,
    pub subject_kind: Option<String>,
    pub subject_id: Option<String>,
    pub payload: serde_json::Value,
    pub received_at: DateTime<Utc>,
    pub processed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemnaEventsPortion {
    pub after: i64,
    pub changed: u64,
    pub more: bool,
}

const COLUMNS: &str =
    "id, scope, event, occurred_at, subject_kind, subject_id, payload, received_at, processed_at";

pub struct RemnaEventsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> RemnaEventsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        RemnaEventsRepo { conn }
    }

    pub async fn insert(&mut self, event: &NewRemnaEvent) -> StoreResult<Option<i64>> {
        Ok(sqlx::query_scalar(
            "INSERT INTO remna_events (body_sha256, scope, event, occurred_at, subject_kind, subject_id, payload) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (body_sha256) DO NOTHING RETURNING id",
        )
        .bind(&event.body_sha256)
        .bind(&event.scope)
        .bind(&event.event)
        .bind(event.occurred_at)
        .bind(&event.subject_kind)
        .bind(&event.subject_id)
        .bind(&event.payload)
        .fetch_optional(&mut *self.conn)
        .await?)
    }

    pub async fn get(&mut self, id: i64) -> StoreResult<RemnaEventRecord> {
        sqlx::query_as(&format!("SELECT {COLUMNS} FROM remna_events WHERE id = $1"))
            .bind(id)
            .fetch_optional(&mut *self.conn)
            .await?
            .ok_or(StoreError::NotFound("событие Remnawave"))
    }

    pub async fn find(&mut self, id: i64) -> StoreResult<Option<RemnaEventRecord>> {
        Ok(
            sqlx::query_as(&format!("SELECT {COLUMNS} FROM remna_events WHERE id = $1"))
                .bind(id)
                .fetch_optional(&mut *self.conn)
                .await?,
        )
    }

    pub async fn remove(&mut self, id: i64) -> StoreResult<()> {
        sqlx::query("DELETE FROM remna_events WHERE id = $1")
            .bind(id)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn of_deleted_client(
        &mut self,
        user_id: RemnaUserId,
        public_id: Option<Uuid>,
    ) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT COALESCE( \
                 (SELECT c.deleted_at IS NOT NULL FROM subscriptions s JOIN clients c ON c.id = s.client_id \
                  WHERE s.remna_user_id = $1 ORDER BY 1 LIMIT 1), \
                 EXISTS (SELECT 1 FROM clients WHERE public_id = $2 AND deleted_at IS NOT NULL))",
        )
        .bind(user_id.0)
        .bind(public_id)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn scrub_addresses(
        &mut self,
        after: i64,
        limit: i64,
    ) -> StoreResult<RemnaEventsPortion> {
        let (last, seen): (Option<i64>, i64) = sqlx::query_as(
            "SELECT max(id), count(*) FROM \
             (SELECT id FROM remna_events WHERE id > $1 ORDER BY id LIMIT $2) p",
        )
        .bind(after)
        .bind(limit)
        .fetch_one(&mut *self.conn)
        .await?;
        let Some(last) = last else {
            return Ok(RemnaEventsPortion {
                after,
                changed: 0,
                more: false,
            });
        };
        let changed = sqlx::query(
            "UPDATE remna_events \
             SET payload = payload #- '{data,hwidUserDevice,requestIp}' #- '{data,report,actionReport,ip}' \
             WHERE id > $1 AND id <= $2 AND scope = ANY($3) \
             AND (payload #> '{data,hwidUserDevice}' ? 'requestIp' \
                  OR payload #> '{data,report,actionReport}' ? 'ip')",
        )
        .bind(after)
        .bind(last)
        .bind(&CLIENT_SCOPES[..])
        .execute(&mut *self.conn)
        .await?
        .rows_affected();
        Ok(RemnaEventsPortion {
            after: last,
            changed,
            more: seen >= limit,
        })
    }

    pub async fn expire(
        &mut self,
        after: i64,
        keep_days: i32,
        limit: i64,
    ) -> StoreResult<RemnaEventsPortion> {
        let (last, seen, fresh): (Option<i64>, i64, Option<i64>) = sqlx::query_as(
            "SELECT max(id), count(*), min(id) FILTER (WHERE received_at >= now() - make_interval(days => $3)) \
             FROM (SELECT id, received_at FROM remna_events WHERE id > $1 ORDER BY id LIMIT $2) p",
        )
        .bind(after)
        .bind(limit)
        .bind(keep_days)
        .fetch_one(&mut *self.conn)
        .await?;
        let Some(last) = fresh.map(|id| id - 1).or(last).filter(|last| *last > after) else {
            return Ok(RemnaEventsPortion {
                after,
                changed: 0,
                more: false,
            });
        };
        let changed = sqlx::query(
            "DELETE FROM remna_events WHERE id > $1 AND id <= $2 AND scope = ANY($3) \
             AND received_at < now() - make_interval(days => $4)",
        )
        .bind(after)
        .bind(last)
        .bind(&CLIENT_SCOPES[..])
        .bind(keep_days)
        .execute(&mut *self.conn)
        .await?
        .rows_affected();
        Ok(RemnaEventsPortion {
            after: last,
            changed,
            more: fresh.is_none() && seen >= limit,
        })
    }

    pub async fn mark_processed(&mut self, id: i64) -> StoreResult<()> {
        sqlx::query("UPDATE remna_events SET processed_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn feed(
        &mut self,
        before_id: Option<i64>,
        limit: i64,
    ) -> StoreResult<Vec<RemnaEventRecord>> {
        Ok(sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM remna_events WHERE ($1::bigint IS NULL OR id < $1) ORDER BY id DESC LIMIT $2"
        ))
        .bind(before_id)
        .bind(limit)
        .fetch_all(&mut *self.conn)
        .await?)
    }

    pub async fn for_subject(
        &mut self,
        subject_kind: &str,
        subject_id: &str,
        events: &[&str],
        limit: i64,
    ) -> StoreResult<Vec<RemnaEventRecord>> {
        Ok(sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM remna_events WHERE subject_kind = $1 AND subject_id = $2 AND event = ANY($3) \
             ORDER BY occurred_at DESC LIMIT $4"
        ))
        .bind(subject_kind)
        .bind(subject_id)
        .bind(events)
        .bind(limit)
        .fetch_all(&mut *self.conn)
        .await?)
    }

    pub async fn last_received_at(&mut self) -> StoreResult<Option<DateTime<Utc>>> {
        Ok(
            sqlx::query_scalar("SELECT max(received_at) FROM remna_events")
                .fetch_one(&mut *self.conn)
                .await?,
        )
    }
}
