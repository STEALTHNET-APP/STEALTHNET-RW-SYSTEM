use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::{ClientId, OrderId, SubscriptionId};
use sqlx::PgConnection;

const COLUMNS: &str = "client_id, trial_order_id, trial_started_at, trial_ends_at, trial_denied_reason, \
     bound_at, pending_email, pending_password_hash, created_at, last_seen_at";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppDeviceInfo {
    pub platform: Option<String>,
    pub device_model: Option<String>,
    pub os_version: Option<String>,
    pub app_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppTrial {
    pub order_id: OrderId,
    pub started_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub variant: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAppDevice<'a> {
    pub device_hash: &'a [u8],
    pub client_id: ClientId,
    pub fingerprint_hash: Option<&'a [u8]>,
    pub network_hash: Option<&'a [u8]>,
    pub info: &'a AppDeviceInfo,
    pub trial: Option<AppTrial>,
    pub trial_denied_reason: Option<&'a str>,
    pub at: DateTime<Utc>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AppDevice {
    pub client_id: ClientId,
    pub trial_order_id: Option<OrderId>,
    pub trial_started_at: Option<DateTime<Utc>>,
    pub trial_ends_at: Option<DateTime<Utc>>,
    pub trial_denied_reason: Option<String>,
    pub bound_at: Option<DateTime<Utc>>,
    pub pending_email: Option<String>,
    pub pending_password_hash: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

impl std::fmt::Debug for AppDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppDevice")
            .field("client_id", &self.client_id)
            .field("trial_order_id", &self.trial_order_id)
            .field("trial_started_at", &self.trial_started_at)
            .field("trial_ends_at", &self.trial_ends_at)
            .field("trial_denied_reason", &self.trial_denied_reason)
            .field("bound_at", &self.bound_at)
            .field("created_at", &self.created_at)
            .field("last_seen_at", &self.last_seen_at)
            .finish_non_exhaustive()
    }
}

#[derive(sqlx::FromRow)]
struct AppDeviceRow {
    client_id: i64,
    trial_order_id: Option<i64>,
    trial_started_at: Option<DateTime<Utc>>,
    trial_ends_at: Option<DateTime<Utc>>,
    trial_denied_reason: Option<String>,
    bound_at: Option<DateTime<Utc>>,
    pending_email: Option<String>,
    pending_password_hash: Option<String>,
    created_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
}

impl From<AppDeviceRow> for AppDevice {
    fn from(row: AppDeviceRow) -> Self {
        AppDevice {
            client_id: ClientId(row.client_id),
            trial_order_id: row.trial_order_id.map(OrderId),
            trial_started_at: row.trial_started_at,
            trial_ends_at: row.trial_ends_at,
            trial_denied_reason: row.trial_denied_reason,
            bound_at: row.bound_at,
            pending_email: row.pending_email,
            pending_password_hash: row.pending_password_hash,
            created_at: row.created_at,
            last_seen_at: row.last_seen_at,
        }
    }
}

pub struct AppDevicesRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> AppDevicesRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        AppDevicesRepo { conn }
    }

    pub async fn by_device(&mut self, device_hash: &[u8]) -> StoreResult<Option<AppDevice>> {
        let row: Option<AppDeviceRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM app_devices WHERE device_hash = $1 \
             AND EXISTS (SELECT 1 FROM clients c WHERE c.id = client_id AND c.deleted_at IS NULL)"
        ))
        .bind(device_hash)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn by_client(&mut self, client_id: ClientId) -> StoreResult<Option<AppDevice>> {
        let row: Option<AppDeviceRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM app_devices WHERE client_id = $1"
        ))
        .bind(client_id.0)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn is_guest(&mut self, client_id: ClientId) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM app_devices d WHERE d.client_id = $1 \
             AND NOT EXISTS (SELECT 1 FROM client_identities i WHERE i.client_id = d.client_id))",
        )
        .bind(client_id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn fingerprint_had_trial(&mut self, fingerprint_hash: &[u8]) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM app_devices \
             WHERE fingerprint_hash = $1 AND trial_started_at IS NOT NULL)",
        )
        .bind(fingerprint_hash)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn trials_since(
        &mut self,
        network_hash: &[u8],
        since: DateTime<Utc>,
    ) -> StoreResult<i64> {
        Ok(sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM app_devices WHERE network_hash = $1 AND trial_started_at > $2) \
                 + (SELECT count(*) FROM app_device_marks WHERE network_hash = $1 AND trial_at > $2)",
        )
        .bind(network_hash)
        .bind(since)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn create(&mut self, device: &NewAppDevice<'_>) -> StoreResult<AppDevice> {
        sqlx::query(
            "DELETE FROM app_devices d USING clients c WHERE d.device_hash = $1 \
             AND c.id = d.client_id AND c.deleted_at IS NOT NULL",
        )
        .bind(device.device_hash)
        .execute(&mut *self.conn)
        .await?;
        let row: AppDeviceRow = sqlx::query_as(&format!(
            "INSERT INTO app_devices (device_hash, client_id, fingerprint_hash, network_hash, platform, \
             device_model, os_version, app_version, trial_order_id, trial_started_at, trial_ends_at, \
             trial_denied_reason, created_at, last_seen_at, trial_variant) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $13, $14) RETURNING {COLUMNS}"
        ))
        .bind(device.device_hash)
        .bind(device.client_id.0)
        .bind(device.fingerprint_hash)
        .bind(device.network_hash)
        .bind(&device.info.platform)
        .bind(&device.info.device_model)
        .bind(&device.info.os_version)
        .bind(&device.info.app_version)
        .bind(device.trial.map(|t| t.order_id.0))
        .bind(device.trial.map(|t| t.started_at))
        .bind(device.trial.map(|t| t.ends_at))
        .bind(device.trial_denied_reason)
        .bind(device.at)
        .bind(
            device
                .trial
                .and_then(|t| t.variant)
                .and_then(|id| i32::try_from(id).ok()),
        )
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(row.into())
    }

    pub async fn seen(
        &mut self,
        device_hash: &[u8],
        info: &AppDeviceInfo,
        at: DateTime<Utc>,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE app_devices SET last_seen_at = $2, platform = COALESCE($3, platform), \
             device_model = COALESCE($4, device_model), os_version = COALESCE($5, os_version), \
             app_version = COALESCE($6, app_version) WHERE device_hash = $1",
        )
        .bind(device_hash)
        .bind(at)
        .bind(&info.platform)
        .bind(&info.device_model)
        .bind(&info.os_version)
        .bind(&info.app_version)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn bound(&mut self, device_hash: &[u8], at: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query("UPDATE app_devices SET bound_at = $2 WHERE device_hash = $1")
            .bind(device_hash)
            .bind(at)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn await_email(
        &mut self,
        client_id: ClientId,
        email: &str,
        password_hash: Option<&str>,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE app_devices SET pending_email = $2, pending_password_hash = $3 WHERE client_id = $1",
        )
        .bind(client_id.0)
        .bind(email)
        .bind(password_hash)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn pending_email(
        &mut self,
        client_id: ClientId,
        now: DateTime<Utc>,
    ) -> StoreResult<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT d.pending_email FROM app_devices d WHERE d.client_id = $1 AND EXISTS ( \
                 SELECT 1 FROM client_login_requests r WHERE r.client_id = d.client_id \
                 AND r.method = 'email_change' AND r.email = d.pending_email \
                 AND r.status = 'pending' AND r.expires_at > $2)",
        )
        .bind(client_id.0)
        .bind(now)
        .fetch_optional(&mut *self.conn)
        .await?
        .flatten())
    }

    pub async fn forget_email(&mut self, client_id: ClientId) -> StoreResult<()> {
        sqlx::query(
            "UPDATE app_devices SET pending_email = NULL, pending_password_hash = NULL \
             WHERE client_id = $1",
        )
        .bind(client_id.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn trial_subscription(
        &mut self,
        client_id: ClientId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM app_devices d JOIN orders o ON o.id = d.trial_order_id \
             WHERE d.client_id = $1 AND o.subscription_id = $2 AND NOT EXISTS (SELECT 1 FROM orders l \
                 WHERE l.subscription_id = $2 AND l.kind = 'trial' AND l.id > o.id))",
        )
        .bind(client_id.0)
        .bind(subscription_id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }
}
