use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Utc};
use sn_domain::ids::{AdminId, ClientId};
use sqlx::PgConnection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    pub token_hash: Vec<u8>,
    pub expires_at: DateTime<Utc>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminLoginMethod {
    Password,
    Totp,
}

impl AdminLoginMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            AdminLoginMethod::Password => "password",
            AdminLoginMethod::Totp => "totp",
        }
    }

    pub fn parse(raw: &str) -> Option<AdminLoginMethod> {
        match raw {
            "password" => Some(AdminLoginMethod::Password),
            "totp" => Some(AdminLoginMethod::Totp),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionChannel {
    Cabinet,
    Miniapp,
}

impl SessionChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            SessionChannel::Cabinet => "cabinet",
            SessionChannel::Miniapp => "miniapp",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        match value {
            "cabinet" => Ok(SessionChannel::Cabinet),
            "miniapp" => Ok(SessionChannel::Miniapp),
            other => Err(StoreError::Decode(format!("канал сессии: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionScope {
    Full,
    SubscriptionView,
    PasswordChange,
    LinkLogin,
    AppKey,
}

impl SessionScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            SessionScope::Full => "full",
            SessionScope::SubscriptionView => "subscription_view",
            SessionScope::PasswordChange => "password_change",
            SessionScope::LinkLogin => "link_login",
            SessionScope::AppKey => "app_key",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        match value {
            "full" => Ok(SessionScope::Full),
            "subscription_view" => Ok(SessionScope::SubscriptionView),
            "password_change" => Ok(SessionScope::PasswordChange),
            "link_login" => Ok(SessionScope::LinkLogin),
            "app_key" => Ok(SessionScope::AppKey),
            other => Err(StoreError::Decode(format!("права сессии: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminSessionRecord {
    pub id: i64,
    pub admin_id: AdminId,
    pub expires_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientSessionRecord {
    pub id: i64,
    pub client_id: ClientId,
    pub channel: SessionChannel,
    pub scope: SessionScope,
    pub expires_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPortion {
    pub last: Option<i64>,
    pub removed: i64,
}

#[derive(sqlx::FromRow)]
struct ClientSessionRow {
    id: i64,
    client_id: i64,
    channel: String,
    scope: String,
    expires_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
}

pub struct SessionsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> SessionsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        SessionsRepo { conn }
    }

    pub async fn create_admin(
        &mut self,
        admin_id: AdminId,
        session: &NewSession,
        method: Option<AdminLoginMethod>,
    ) -> StoreResult<i64> {
        Ok(sqlx::query_scalar(
            "INSERT INTO admin_sessions (admin_id, token_hash, expires_at, ip, user_agent, method) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
        )
        .bind(admin_id.0)
        .bind(&session.token_hash)
        .bind(session.expires_at)
        .bind(&session.ip)
        .bind(&session.user_agent)
        .bind(method.map(AdminLoginMethod::as_str))
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn latest_admin_method(
        &mut self,
        admin_id: AdminId,
    ) -> StoreResult<Option<AdminLoginMethod>> {
        let method: Option<Option<String>> = sqlx::query_scalar(
            "SELECT method FROM admin_sessions WHERE admin_id = $1 ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(admin_id.0)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(method
            .flatten()
            .as_deref()
            .and_then(AdminLoginMethod::parse))
    }

    pub async fn admin_by_token(
        &mut self,
        token_hash: &[u8],
        now: DateTime<Utc>,
    ) -> StoreResult<Option<AdminSessionRecord>> {
        let row: Option<(i64, i64, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
            "SELECT s.id, s.admin_id, s.expires_at, s.last_seen_at FROM admin_sessions s \
             JOIN admins a ON a.id = s.admin_id \
             WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > $2 AND a.disabled_at IS NULL",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(
            |(id, admin_id, expires_at, last_seen_at)| AdminSessionRecord {
                id,
                admin_id: AdminId(admin_id),
                expires_at,
                last_seen_at,
            },
        ))
    }

    pub async fn admin_by_id(
        &mut self,
        session_id: i64,
        admin_id: AdminId,
        now: DateTime<Utc>,
    ) -> StoreResult<Option<AdminSessionRecord>> {
        let row: Option<(i64, i64, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
            "SELECT s.id, s.admin_id, s.expires_at, s.last_seen_at FROM admin_sessions s \
             JOIN admins a ON a.id = s.admin_id \
             WHERE s.id = $1 AND s.admin_id = $2 AND s.revoked_at IS NULL AND s.expires_at > $3 \
             AND a.disabled_at IS NULL AND NOT a.must_change_password",
        )
        .bind(session_id)
        .bind(admin_id.0)
        .bind(now)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(
            |(id, admin_id, expires_at, last_seen_at)| AdminSessionRecord {
                id,
                admin_id: AdminId(admin_id),
                expires_at,
                last_seen_at,
            },
        ))
    }

    pub async fn touch_admin(&mut self, session_id: i64) -> StoreResult<()> {
        sqlx::query("UPDATE admin_sessions SET last_seen_at = now() WHERE id = $1")
            .bind(session_id)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn revoke_admin(&mut self, token_hash: &[u8]) -> StoreResult<bool> {
        let done = sqlx::query(
            "UPDATE admin_sessions SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL",
        )
        .bind(token_hash)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn revoke_admin_others(&mut self, admin_id: AdminId, keep: i64) -> StoreResult<u64> {
        let done = sqlx::query(
            "UPDATE admin_sessions SET revoked_at = now() WHERE admin_id = $1 AND revoked_at IS NULL AND id <> $2",
        )
        .bind(admin_id.0)
        .bind(keep)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn revoke_all_admin(&mut self, admin_id: AdminId) -> StoreResult<u64> {
        let done = sqlx::query(
            "UPDATE admin_sessions SET revoked_at = now() WHERE admin_id = $1 AND revoked_at IS NULL",
        )
        .bind(admin_id.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn create_client(
        &mut self,
        client_id: ClientId,
        channel: SessionChannel,
        scope: SessionScope,
        session: &NewSession,
    ) -> StoreResult<i64> {
        self.create_client_via(client_id, channel, scope, session, None, None)
            .await
    }

    pub async fn create_client_via(
        &mut self,
        client_id: ClientId,
        channel: SessionChannel,
        scope: SessionScope,
        session: &NewSession,
        bot_id: Option<i64>,
        telegram_id: Option<i64>,
    ) -> StoreResult<i64> {
        Ok(sqlx::query_scalar(
            "INSERT INTO client_sessions (client_id, token_hash, channel, scope, expires_at, ip, user_agent, bot_id, telegram_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        )
        .bind(client_id.0)
        .bind(&session.token_hash)
        .bind(channel.as_str())
        .bind(scope.as_str())
        .bind(session.expires_at)
        .bind(&session.ip)
        .bind(&session.user_agent)
        .bind(bot_id)
        .bind(telegram_id)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn client_by_token(
        &mut self,
        token_hash: &[u8],
        now: DateTime<Utc>,
    ) -> StoreResult<Option<ClientSessionRecord>> {
        let row: Option<ClientSessionRow> = sqlx::query_as(
            "SELECT s.id, s.client_id, s.channel, s.scope, s.expires_at, s.last_seen_at FROM client_sessions s \
             JOIN clients c ON c.id = s.client_id \
             WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > $2 AND c.deleted_at IS NULL",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&mut *self.conn)
        .await?;
        row.map(|row| {
            Ok(ClientSessionRecord {
                id: row.id,
                client_id: ClientId(row.client_id),
                channel: SessionChannel::parse(&row.channel)?,
                scope: SessionScope::parse(&row.scope)?,
                expires_at: row.expires_at,
                last_seen_at: row.last_seen_at,
            })
        })
        .transpose()
    }

    pub async fn revoke_client(&mut self, token_hash: &[u8]) -> StoreResult<bool> {
        let done = sqlx::query(
            "UPDATE client_sessions SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL",
        )
        .bind(token_hash)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn revoke_client_channel(
        &mut self,
        client_id: ClientId,
        channel: SessionChannel,
    ) -> StoreResult<u64> {
        let done = sqlx::query(
            "UPDATE client_sessions SET revoked_at = now() WHERE client_id = $1 AND channel = $2 AND revoked_at IS NULL",
        )
        .bind(client_id.0)
        .bind(channel.as_str())
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn revoke_client_others(
        &mut self,
        client_id: ClientId,
        keep: i64,
    ) -> StoreResult<u64> {
        let done = sqlx::query(
            "UPDATE client_sessions SET revoked_at = now() WHERE client_id = $1 AND revoked_at IS NULL AND id <> $2",
        )
        .bind(client_id.0)
        .bind(keep)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn shorten_client(
        &mut self,
        session_id: i64,
        expires_at: DateTime<Utc>,
    ) -> StoreResult<()> {
        sqlx::query("UPDATE client_sessions SET expires_at = LEAST(expires_at, $2) WHERE id = $1")
            .bind(session_id)
            .bind(expires_at)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn retire_client(
        &mut self,
        client_id: ClientId,
        created_before: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> StoreResult<u64> {
        let done = sqlx::query(
            "UPDATE client_sessions SET expires_at = $3 WHERE client_id = $1 AND created_at < $2 \
             AND expires_at > $3 AND revoked_at IS NULL AND scope <> 'app_key'",
        )
        .bind(client_id.0)
        .bind(created_before)
        .bind(expires_at)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn revoke_all_client(&mut self, client_id: ClientId) -> StoreResult<u64> {
        let done = sqlx::query(
            "UPDATE client_sessions SET revoked_at = now() WHERE client_id = $1 AND revoked_at IS NULL",
        )
        .bind(client_id.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn sweep_client(
        &mut self,
        after: i64,
        portion: i64,
        keep_days: i64,
    ) -> StoreResult<SessionPortion> {
        sqlx::query("SET LOCAL enable_bitmapscan = off")
            .execute(&mut *self.conn)
            .await?;
        let (last, removed): (Option<i64>, i64) = sqlx::query_as(
            "WITH portion AS MATERIALIZED ( \
                 SELECT id FROM client_sessions WHERE id > $1 ORDER BY id LIMIT $2), \
             stale AS MATERIALIZED ( \
                 SELECT s.id FROM client_sessions s \
                 WHERE s.id = ANY (ARRAY(SELECT id FROM portion)) \
                   AND s.created_at < now() - make_interval(days => $3::int) \
                   AND s.last_seen_at < now() - make_interval(days => $3::int) \
                   AND (s.expires_at <= now() OR s.revoked_at IS NOT NULL) \
                   AND ((EXISTS (SELECT 1 FROM client_sessions earlier \
                             WHERE earlier.client_id = s.client_id \
                               AND (earlier.created_at, earlier.id) < (s.created_at, s.id) \
                               AND (earlier.ip IS NOT NULL OR s.ip IS NULL)) \
                         AND EXISTS (SELECT 1 FROM client_sessions later \
                             WHERE later.client_id = s.client_id AND later.channel = s.channel \
                               AND later.created_at > s.last_seen_at \
                               AND (later.last_seen_at, later.id) > (s.last_seen_at, s.id))) \
                        OR (SELECT c.deleted_at FROM clients c WHERE c.id = s.client_id) IS NOT NULL) \
                 FOR UPDATE OF s SKIP LOCKED), \
             gone AS ( \
                 DELETE FROM client_sessions s USING stale WHERE s.id = stale.id RETURNING 1) \
             SELECT (SELECT max(id) FROM portion), (SELECT count(*) FROM gone)",
        )
        .bind(after)
        .bind(portion)
        .bind(keep_days)
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(SessionPortion { last, removed })
    }
}
