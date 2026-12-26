use super::{non_negative_u32, non_negative_u64, to_i32, to_i64};
use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Utc};
use sn_domain::app_free::FreePeriod;
use sn_domain::ids::{ClientId, OrderId, RemnaUserId, SquadId, SubscriptionId};
use sn_domain::subscription::RemnaLink;
use sqlx::PgConnection;
use uuid::Uuid;

const COLUMNS: &str = "client_id, entered_at, seen_at, status, remna_user_id, remna_username, short_uuid, \
     squad, device_limit, traffic_limit_bytes, traffic_used_bytes, spent_bytes, period_started_at, \
     refresh_at, bound_at, synced_at";

const READY: &str = "(f.retry_at IS NULL OR f.retry_at <= $1)";

const BLOCKED: &str = "EXISTS (SELECT 1 FROM clients c WHERE c.id = f.client_id \
     AND (c.blocked_at IS NOT NULL OR c.deleted_at IS NOT NULL))";

const PREMIUM: &str = "EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = f.client_id \
     AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL AND s.remna_missing_at IS NULL \
     AND s.expire_at > $1)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFreeStatus {
    Idle,
    Active,
    Stopping,
    Paused,
}

impl AppFreeStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            AppFreeStatus::Idle => "idle",
            AppFreeStatus::Active => "active",
            AppFreeStatus::Stopping => "stopping",
            AppFreeStatus::Paused => "paused",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        match value {
            "idle" => Ok(AppFreeStatus::Idle),
            "active" => Ok(AppFreeStatus::Active),
            "stopping" => Ok(AppFreeStatus::Stopping),
            "paused" => Ok(AppFreeStatus::Paused),
            other => Err(StoreError::Decode(format!("бесплатный доступ: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppFree {
    pub client_id: ClientId,
    pub entered_at: DateTime<Utc>,
    pub seen_at: DateTime<Utc>,
    pub status: AppFreeStatus,
    pub remna: Option<RemnaLink>,
    pub squad: Option<SquadId>,
    pub device_limit: Option<u32>,
    pub traffic_limit_bytes: Option<u64>,
    pub traffic_used_bytes: u64,
    pub spent_bytes: u64,
    pub period: Option<FreePeriod>,
    pub bound_at: Option<DateTime<Utc>>,
    pub synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppFreeGrant {
    pub remna: RemnaLink,
    pub squad: SquadId,
    pub device_limit: Option<u32>,
    pub traffic_limit_bytes: u64,
    pub traffic_used_bytes: u64,
    pub spent_bytes: u64,
    pub period: FreePeriod,
    pub online_at: Option<DateTime<Utc>>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppKeySession {
    pub subscription_id: SubscriptionId,
    pub short_uuid: String,
    pub order_id: Option<OrderId>,
}

#[derive(sqlx::FromRow)]
struct AppFreeRow {
    client_id: i64,
    entered_at: DateTime<Utc>,
    seen_at: DateTime<Utc>,
    status: String,
    remna_user_id: Option<i64>,
    remna_username: Option<String>,
    short_uuid: Option<String>,
    squad: Option<Uuid>,
    device_limit: Option<i32>,
    traffic_limit_bytes: Option<i64>,
    traffic_used_bytes: i64,
    spent_bytes: i64,
    period_started_at: Option<DateTime<Utc>>,
    refresh_at: Option<DateTime<Utc>>,
    bound_at: Option<DateTime<Utc>>,
    synced_at: Option<DateTime<Utc>>,
}

impl TryFrom<AppFreeRow> for AppFree {
    type Error = StoreError;

    fn try_from(row: AppFreeRow) -> StoreResult<Self> {
        Ok(AppFree {
            client_id: ClientId(row.client_id),
            entered_at: row.entered_at,
            seen_at: row.seen_at,
            status: AppFreeStatus::parse(&row.status)?,
            remna: row.remna_user_id.map(|id| RemnaLink {
                user_id: RemnaUserId(id),
                username: row.remna_username.unwrap_or_default(),
                short_uuid: row.short_uuid,
            }),
            squad: row.squad.map(SquadId),
            device_limit: row
                .device_limit
                .map(|limit| non_negative_u32(limit, "device_limit"))
                .transpose()?,
            traffic_limit_bytes: row
                .traffic_limit_bytes
                .map(|bytes| non_negative_u64(bytes, "traffic_limit_bytes"))
                .transpose()?,
            traffic_used_bytes: non_negative_u64(row.traffic_used_bytes, "traffic_used_bytes")?,
            spent_bytes: non_negative_u64(row.spent_bytes, "spent_bytes")?,
            period: row
                .period_started_at
                .zip(row.refresh_at)
                .map(|(started_at, refresh_at)| FreePeriod {
                    started_at,
                    refresh_at,
                }),
            bound_at: row.bound_at,
            synced_at: row.synced_at,
        })
    }
}

pub struct AppFreeRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> AppFreeRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        AppFreeRepo { conn }
    }

    pub async fn get(&mut self, client_id: ClientId) -> StoreResult<Option<AppFree>> {
        let row: Option<AppFreeRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM app_free_access WHERE client_id = $1"
        ))
        .bind(client_id.0)
        .fetch_optional(&mut *self.conn)
        .await?;
        row.map(TryInto::try_into).transpose()
    }

    pub async fn enter(&mut self, client_id: ClientId, at: DateTime<Utc>) -> StoreResult<AppFree> {
        let row: AppFreeRow = sqlx::query_as(&format!(
            "INSERT INTO app_free_access AS f (client_id, entered_at, seen_at, period_started_at, refresh_at, \
                 spent_bytes) \
             SELECT c.id, $2, $2, m.free_started_at, m.free_refresh_at, COALESCE(m.free_used_bytes, 0) \
             FROM (SELECT $1::bigint AS id) c LEFT JOIN app_devices d ON d.client_id = c.id \
             LEFT JOIN app_device_marks m ON m.device_hash = d.device_hash AND m.free_refresh_at > $2 \
             ON CONFLICT (client_id) DO UPDATE SET seen_at = GREATEST(f.seen_at, excluded.seen_at) \
             RETURNING {COLUMNS}"
        ))
        .bind(client_id.0)
        .bind(at)
        .fetch_one(&mut *self.conn)
        .await?;
        row.try_into()
    }

    pub async fn grant(
        &mut self,
        client_id: ClientId,
        grant: &AppFreeGrant,
    ) -> StoreResult<AppFree> {
        let row: AppFreeRow = sqlx::query_as(&format!(
            "UPDATE app_free_access SET status = 'active', \
                 bound_at = CASE WHEN remna_user_id IS NOT DISTINCT FROM $2 THEN bound_at END, \
                 remna_user_id = $2, remna_username = $3, short_uuid = $4, squad = $5, device_limit = $6, \
                 traffic_limit_bytes = $7, traffic_used_bytes = $8, period_started_at = $9, \
                 refresh_at = $10, synced_at = $11, spent_bytes = $13, retry_at = NULL, \
                 seen_at = GREATEST(seen_at, CASE WHEN $12::timestamptz <= $11 THEN $12 END) \
             WHERE client_id = $1 RETURNING {COLUMNS}"
        ))
        .bind(client_id.0)
        .bind(grant.remna.user_id.0)
        .bind(&grant.remna.username)
        .bind(&grant.remna.short_uuid)
        .bind(grant.squad.0)
        .bind(
            grant
                .device_limit
                .map(|limit| to_i32(limit, "device_limit"))
                .transpose()?,
        )
        .bind(to_i64(grant.traffic_limit_bytes, "traffic_limit_bytes")?)
        .bind(to_i64(grant.traffic_used_bytes, "traffic_used_bytes")?)
        .bind(grant.period.started_at)
        .bind(grant.period.refresh_at)
        .bind(grant.at)
        .bind(grant.online_at)
        .bind(to_i64(grant.spent_bytes, "spent_bytes")?)
        .fetch_optional(&mut *self.conn)
        .await?
        .ok_or(StoreError::NotFound("бесплатный доступ"))?;
        row.try_into()
    }

    pub async fn measured(
        &mut self,
        client_id: ClientId,
        used_bytes: u64,
        short_uuid: &str,
        at: DateTime<Utc>,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE app_free_access SET traffic_used_bytes = $2, short_uuid = $3, synced_at = $4 \
             WHERE client_id = $1",
        )
        .bind(client_id.0)
        .bind(to_i64(used_bytes, "traffic_used_bytes")?)
        .bind(short_uuid)
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn bound(&mut self, client_id: ClientId, at: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query("UPDATE app_free_access SET bound_at = $2 WHERE client_id = $1")
            .bind(client_id.0)
            .bind(at)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn premium(&mut self, client_id: ClientId, now: DateTime<Utc>) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(&format!(
            "SELECT {PREMIUM} FROM (SELECT $2::bigint AS client_id) f"
        ))
        .bind(now)
        .bind(client_id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn stop_after(
        &mut self,
        client_id: ClientId,
        at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        Ok(sqlx::query(
            "UPDATE app_free_access SET status = 'stopping', retry_at = $2 \
             WHERE client_id = $1 AND status = 'active'",
        )
        .bind(client_id.0)
        .bind(at)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0)
    }

    pub async fn paused(&mut self, client_id: ClientId) -> StoreResult<()> {
        sqlx::query(
            "UPDATE app_free_access SET status = 'paused', retry_at = NULL \
             WHERE client_id = $1 AND status IN ('active', 'stopping')",
        )
        .bind(client_id.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn postpone(&mut self, client_id: ClientId, until: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query("UPDATE app_free_access SET retry_at = $2 WHERE client_id = $1")
            .bind(client_id.0)
            .bind(until)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn to_stop(
        &mut self,
        now: DateTime<Utc>,
        all: bool,
        seen_before: DateTime<Utc>,
        limit: i64,
    ) -> StoreResult<Vec<ClientId>> {
        let rows: Vec<i64> = sqlx::query_scalar(&format!(
            "SELECT f.client_id FROM app_free_access f WHERE {READY} AND (f.status = 'stopping' \
                 OR (f.status = 'active' AND ($2 OR {BLOCKED} OR (f.seen_at < $3 AND {PREMIUM})))) \
             ORDER BY f.client_id LIMIT $4"
        ))
        .bind(now)
        .bind(all)
        .bind(seen_before)
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(ClientId).collect())
    }

    pub async fn to_settle(
        &mut self,
        now: DateTime<Utc>,
        squad: SquadId,
        limit_bytes: u64,
        seen_after: DateTime<Utc>,
        limit: i64,
    ) -> StoreResult<Vec<ClientId>> {
        let rows: Vec<i64> = sqlx::query_scalar(&format!(
            "SELECT f.client_id FROM app_free_access f WHERE f.status = 'active' AND {READY} \
             AND f.seen_at >= $4 AND (f.refresh_at <= $1 OR f.squad <> $2 OR f.traffic_limit_bytes <> $3) \
             AND NOT {BLOCKED} AND NOT {PREMIUM} ORDER BY f.refresh_at, f.client_id LIMIT $5"
        ))
        .bind(now)
        .bind(squad.0)
        .bind(to_i64(limit_bytes, "traffic_limit_bytes")?)
        .bind(seen_after)
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(ClientId).collect())
    }

    pub async fn leftovers(
        &mut self,
        client: Option<ClientId>,
        limit: i64,
    ) -> StoreResult<Vec<(ClientId, RemnaLink)>> {
        let rows: Vec<(i64, i64, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT f.client_id, f.remna_user_id, f.remna_username, f.short_uuid \
             FROM app_free_access f JOIN clients c ON c.id = f.client_id \
             WHERE c.deleted_at IS NOT NULL AND f.remna_user_id IS NOT NULL \
             AND ($1::bigint IS NULL OR f.client_id = $1) ORDER BY f.client_id LIMIT $2",
        )
        .bind(client.map(|id| id.0))
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(client, user, username, short_uuid)| {
                (
                    ClientId(client),
                    RemnaLink {
                        user_id: RemnaUserId(user),
                        username: username.unwrap_or_default(),
                        short_uuid,
                    },
                )
            })
            .collect())
    }

    pub async fn forget(&mut self, client_id: ClientId) -> StoreResult<bool> {
        Ok(
            sqlx::query("DELETE FROM app_free_access WHERE client_id = $1")
                .bind(client_id.0)
                .execute(&mut *self.conn)
                .await?
                .rows_affected()
                > 0,
        )
    }

    pub async fn remember_key(&mut self, session_id: i64, key: &AppKeySession) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO app_key_sessions (session_id, subscription_id, short_uuid, order_id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(session_id)
        .bind(key.subscription_id.0)
        .bind(&key.short_uuid)
        .bind(key.order_id.map(|id| id.0))
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn key_order(&mut self, session_id: i64, order_id: OrderId) -> StoreResult<()> {
        sqlx::query("UPDATE app_key_sessions SET order_id = $2 WHERE session_id = $1")
            .bind(session_id)
            .bind(order_id.0)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn key_session(&mut self, session_id: i64) -> StoreResult<Option<AppKeySession>> {
        sqlx::query(
            "UPDATE app_key_sessions k SET subscription_id = p.id, short_uuid = p.short_uuid, order_id = NULL \
             FROM orders o, subscriptions p, subscriptions s \
             WHERE k.session_id = $1 AND o.id = k.order_id AND o.status = 'fulfilled' \
             AND p.id = o.subscription_id AND p.id <> k.subscription_id AND p.short_uuid IS NOT NULL \
             AND s.id = k.subscription_id AND s.client_id = p.client_id AND s.short_uuid = k.short_uuid",
        )
        .bind(session_id)
        .execute(&mut *self.conn)
        .await?;
        let row: Option<(i64, String, Option<i64>)> = sqlx::query_as(
            "SELECT k.subscription_id, k.short_uuid, k.order_id FROM app_key_sessions k \
             JOIN subscriptions s ON s.id = k.subscription_id AND s.short_uuid = k.short_uuid \
             WHERE k.session_id = $1",
        )
        .bind(session_id)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(
            row.map(|(subscription_id, short_uuid, order_id)| AppKeySession {
                subscription_id: SubscriptionId(subscription_id),
                short_uuid,
                order_id: order_id.map(OrderId),
            }),
        )
    }
}
