use crate::Actor;
use crate::auth::{new_token, token_hash};
use crate::bot_webhook::https_base;
use crate::error::{ServiceError, ServiceResult};
use crate::limits::rules;
use crate::services::Services;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::subscription::{AdminStatus, Subscription};
use sn_store::{Db, StoreError};

pub const EXPIRED: &str = "device_link.expired";
pub const EMAIL_EXPIRED: &str = "device_link.email_expired";
pub const PATH: &str = "/open-app";
pub const HOURS: i64 = 24;
pub const EMAIL_DAYS: i64 = 30;
const KEEP_DAYS: i64 = 30;
const PREFIX: char = 'd';
const HEX_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkSource {
    Cabinet,
    Miniapp,
    Bot,
    Email,
    Checkout,
}

impl LinkSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            LinkSource::Cabinet => "cabinet",
            LinkSource::Miniapp => "miniapp",
            LinkSource::Bot => "bot",
            LinkSource::Email => "email",
            LinkSource::Checkout => "checkout",
        }
    }

    pub fn lifetime(self) -> Duration {
        match self {
            LinkSource::Email => Duration::days(EMAIL_DAYS),
            _ => Duration::hours(HOURS),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct DeviceLink {
    pub path: String,
    #[serde(skip)]
    pub url: Option<String>,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for DeviceLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceLink")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ActiveLinks {
    pub until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageState {
    Ready,
    Preparing,
    Ended,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct DevicePage {
    pub state: PageState,
    pub locale: Locale,
    pub tariff: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub subscription_url: Option<String>,
    pub happ_link: Option<String>,
    pub link_expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for DevicePage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DevicePage")
            .field("state", &self.state)
            .field("link_expires_at", &self.link_expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    client_id: i64,
    subscription_id: i64,
    source: String,
    key_hash: Option<Vec<u8>>,
    expires_at: DateTime<Utc>,
}

fn expired() -> ServiceError {
    ServiceError::rejected(EXPIRED, "Ссылка больше не работает. Попросите новую")
}

fn email_expired() -> ServiceError {
    ServiceError::rejected(
        EMAIL_EXPIRED,
        "Ссылка из письма устарела. Получите ключ ещё раз",
    )
}

fn known(token: &str) -> bool {
    token.strip_prefix(PREFIX).is_some_and(|rest| {
        rest.len() == HEX_LEN
            && rest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn key_hash(subscription: &Subscription) -> Option<Vec<u8>> {
    subscription
        .remna
        .as_ref()
        .and_then(|link| link.short_uuid.as_deref())
        .map(token_hash)
}

pub struct DeviceLinks<'a> {
    services: &'a Services,
}

impl<'a> DeviceLinks<'a> {
    pub fn new(services: &'a Services) -> Self {
        DeviceLinks { services }
    }

    async fn own(&self, id: SubscriptionId, client_id: ClientId) -> ServiceResult<Subscription> {
        let mut conn = self.services.store().conn().await?;
        let subscription = conn.subscriptions().get(id).await?;
        if subscription.client_id != client_id {
            return Err(ServiceError::NotFound("подписка"));
        }
        Ok(subscription)
    }

    pub async fn issue_own(
        &self,
        id: SubscriptionId,
        client_id: ClientId,
        source: LinkSource,
    ) -> ServiceResult<DeviceLink> {
        self.services
            .limits()
            .hit(rules::DEVICE_LINK_CLIENT, &client_id.0.to_string())
            .await?;
        self.own(id, client_id).await?;
        self.issue(id, source).await
    }

    pub async fn issue(&self, id: SubscriptionId, source: LinkSource) -> ServiceResult<DeviceLink> {
        let token = format!("{PREFIX}{}", new_token().0);
        let now = self.services.now();
        let expires_at = now + source.lifetime();
        let mut conn = self.services.store().conn().await?;
        let subscription = conn.subscriptions().get(id).await?;
        let client = conn.clients().get(subscription.client_id).await?;
        if subscription.ended_at.is_some() || client.is_blocked() {
            return Err(ServiceError::NotFound("подписка"));
        }
        sqlx::query("DELETE FROM device_links WHERE expires_at <= $1")
            .bind(now - Duration::days(KEEP_DAYS))
            .execute(conn.conn())
            .await?;
        sqlx::query(
            "INSERT INTO device_links (token_hash, client_id, subscription_id, source, key_hash, created_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(token_hash(&token))
        .bind(subscription.client_id.0)
        .bind(id.0)
        .bind(source.as_str())
        .bind(key_hash(&subscription))
        .bind(now)
        .bind(expires_at)
        .execute(conn.conn())
        .await?;
        let path = format!("{PATH}#{token}");
        let url = https_base(self.services.settings().public_url.as_deref())
            .map(|base| format!("{base}{path}"));
        Ok(DeviceLink {
            path,
            url,
            expires_at,
        })
    }

    pub async fn active_own(
        &self,
        id: SubscriptionId,
        client_id: ClientId,
    ) -> ServiceResult<ActiveLinks> {
        let subscription = self.own(id, client_id).await?;
        let mut conn = self.services.store().conn().await?;
        let until = sqlx::query_scalar(
            "SELECT max(expires_at) FROM device_links WHERE subscription_id = $1 AND client_id = $2 \
             AND expires_at > $3 AND (key_hash IS NULL OR key_hash = $4)",
        )
        .bind(id.0)
        .bind(client_id.0)
        .bind(self.services.now())
        .bind(key_hash(&subscription))
        .fetch_one(conn.conn())
        .await?;
        Ok(ActiveLinks { until })
    }

    pub async fn revoke_own(&self, id: SubscriptionId, client_id: ClientId) -> ServiceResult<u64> {
        self.own(id, client_id).await?;
        self.revoke(id).await
    }

    pub async fn revoke(&self, id: SubscriptionId) -> ServiceResult<u64> {
        let mut conn = self.services.store().conn().await?;
        let removed = sqlx::query("DELETE FROM device_links WHERE subscription_id = $1")
            .bind(id.0)
            .execute(conn.conn())
            .await?;
        Ok(removed.rows_affected())
    }

    pub async fn open(&self, token: &str) -> ServiceResult<DevicePage> {
        let token = token.trim();
        if !known(token) {
            return Err(expired());
        }
        let hash = token_hash(token);
        let (row, client) = {
            let mut conn = self.services.store().conn().await?;
            let row: LinkRow = sqlx::query_as(
                "SELECT client_id, subscription_id, source, key_hash, expires_at \
                 FROM device_links WHERE token_hash = $1",
            )
            .bind(&hash)
            .fetch_optional(conn.conn())
            .await?
            .ok_or_else(expired)?;
            if row.expires_at <= self.services.now() {
                return Err(if row.source == LinkSource::Email.as_str() {
                    email_expired()
                } else {
                    expired()
                });
            }
            let client = conn.clients().get(ClientId(row.client_id)).await?;
            (row, client)
        };
        if client.is_blocked() {
            return Err(expired());
        }
        let view = match self
            .services
            .subscriptions()
            .view(
                SubscriptionId(row.subscription_id),
                Actor::Client(client.id),
                true,
            )
            .await
        {
            Ok(view) => view,
            Err(ServiceError::NotFound(_) | ServiceError::Store(StoreError::NotFound(_))) => {
                return Err(expired());
            }
            Err(err) => return Err(err),
        };
        if view.subscription.ended_at.is_some() {
            return Err(expired());
        }
        let current = key_hash(&view.subscription);
        match (&row.key_hash, &current) {
            (Some(kept), Some(now)) if kept != now => return Err(expired()),
            (Some(_), None) => return Err(expired()),
            (None, Some(now)) => {
                let mut conn = self.services.store().conn().await?;
                sqlx::query(
                    "UPDATE device_links SET key_hash = $2 WHERE token_hash = $1 AND key_hash IS NULL",
                )
                .bind(&hash)
                .bind(now)
                .execute(conn.conn())
                .await?;
            }
            _ => {}
        }
        let key = view
            .subscription
            .remna
            .as_ref()
            .and_then(|link| link.short_uuid.as_deref());
        let url = view
            .subscription_url
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"));
        if let (Some(url), Some(key)) = (&url, key)
            && !url.contains(key)
        {
            return Err(expired());
        }
        let state = match view.status {
            AdminStatus::Expired | AdminStatus::Blocked | AdminStatus::NoSubscription
                if view.subscription.remna.is_some() =>
            {
                PageState::Ended
            }
            _ if url.is_some() => PageState::Ready,
            _ => PageState::Preparing,
        };
        let url = url.filter(|_| state == PageState::Ready);
        Ok(DevicePage {
            state,
            locale: client.locale,
            tariff: view.trial_name.or(view.tariff.map(|tariff| tariff.name)),
            expires_at: view.subscription.mirror.expire_at,
            happ_link: url
                .as_deref()
                .and_then(|url| self.services.connect_apps().happ_link(url)),
            subscription_url: url,
            link_expires_at: row.expires_at,
        })
    }
}
