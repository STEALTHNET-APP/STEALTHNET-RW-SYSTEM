use super::account::{SignIn, device_of, filled};
use super::{AppApi, AppResult, Refusal};
use crate::auth::{ClientLogin, RequestMeta};
use crate::limits::{address_key, rules};
use sn_domain::access::ClientPrincipal;
use sn_domain::ids::{ClientId, OrderId, SubscriptionId};
use sn_domain::sub_key::SubKey;
use sn_store::{AppDeviceInfo, AppKeySession, Db};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyAccess {
    pub session_id: Option<i64>,
    pub subscription_id: SubscriptionId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSession {
    pub principal: ClientPrincipal,
    pub key: Option<KeyAccess>,
}

impl AppSession {
    pub fn viewer(&self) -> Viewer {
        Viewer {
            client_id: self.principal.client_id,
            key: self.key,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    pub client_id: ClientId,
    pub key: Option<KeyAccess>,
}

impl From<ClientId> for Viewer {
    fn from(client_id: ClientId) -> Self {
        Viewer {
            client_id,
            key: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct KeyRequest {
    pub key: String,
    pub device_id: Option<String>,
    pub info: AppDeviceInfo,
}

impl AppApi<'_> {
    pub async fn key_login(&self, request: &KeyRequest, meta: &RequestMeta) -> AppResult<SignIn> {
        if !self.settings().key_login {
            return Err(Refusal::key_login_disabled().into());
        }
        let device = device_of(filled(&request.device_id))?;
        self.pace(rules::APP_LOGIN_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let (client_id, key) = self.key_holder(&request.key).await?;
        let (login, access) = self
            .services
            .auth()
            .key_session_for(client_id, &key, meta)
            .await?;
        let viewer = Viewer {
            client_id,
            key: Some(access),
        };
        let registration = match &device {
            Some(device) => Some(self.register(viewer, device, &request.info).await?),
            None => None,
        };
        let status = self.status(viewer, device.as_ref()).await?;
        Ok(SignIn {
            status,
            login,
            device: registration,
        })
    }

    pub(super) async fn key_holder(&self, key: &str) -> AppResult<(ClientId, AppKeySession)> {
        let shorts = match SubKey::parse(key) {
            SubKey::Short(shorts) => shorts,
            SubKey::Server => return Err(Refusal::key_unsupported().into()),
            SubKey::Unknown => return Err(Refusal::key_not_found().into()),
        };
        let mut conn = self.services.store().conn().await?;
        let found = conn
            .subscriptions()
            .by_link(&shorts)
            .await?
            .ok_or_else(Refusal::key_not_found)?;
        let client = conn.clients().get(found.client_id).await?;
        if client.is_blocked() {
            return Err(Refusal::blocked().into());
        }
        let short_uuid = found
            .remna
            .and_then(|link| link.short_uuid)
            .ok_or_else(Refusal::key_not_found)?;
        if found.ended_at.is_some() {
            let held = conn.subscriptions().by_client(client.id).await?;
            if held.iter().any(|s| s.ended_at.is_none()) {
                return Err(Refusal::key_outdated().into());
            }
        }
        Ok((
            client.id,
            AppKeySession {
                subscription_id: found.id,
                short_uuid,
                order_id: None,
            },
        ))
    }

    pub(super) async fn refresh_key(
        &self,
        client_id: ClientId,
        key: KeyAccess,
        meta: &RequestMeta,
    ) -> AppResult<ClientLogin> {
        let session = key.session_id.ok_or_else(Refusal::token_expired)?;
        let held = {
            let mut conn = self.services.store().conn().await?;
            conn.app_free()
                .key_session(session)
                .await?
                .ok_or_else(Refusal::token_expired)?
        };
        let (login, _) = self
            .services
            .auth()
            .key_session_for(client_id, &held, meta)
            .await?;
        Ok(login)
    }

    pub(super) async fn remember_order(&self, viewer: Viewer, order_id: OrderId) -> AppResult<()> {
        if let Some(session) = viewer.key.and_then(|key| key.session_id) {
            let mut conn = self.services.store().conn().await?;
            conn.app_free().key_order(session, order_id).await?;
        }
        Ok(())
    }
}
