use super::free::FreeView;
use super::{AppApi, AppFreeTraffic, AppResult, DeviceId, Refusal, Viewer, stamp};
use crate::Actor;
use crate::subscriptions::SubscriptionView;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::client::{Identity, IdentityKind};
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::settings::TrialVariant;
use sn_domain::subscription::{Subscription, SubscriptionKind, SubscriptionStatus};
use sn_store::{AppDevice, Db};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UserType {
    Guest,
    Account,
    Key,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppTariff {
    pub id: String,
    pub name: String,
    pub device_limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppSubscription {
    pub status: &'static str,
    #[serde(serialize_with = "stamp::option::serialize")]
    pub expires_at: Option<DateTime<Utc>>,
    pub trial_duration_hours: i64,
    #[serde(serialize_with = "stamp::option::serialize")]
    pub trial_started_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "stamp::option::serialize")]
    pub trial_ends_at: Option<DateTime<Utc>>,
    pub trial_available: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trial_variants: Vec<AppTrialVariant>,
    pub trial_denied_reason: Option<String>,
    pub device_limit: Option<u32>,
    pub tariff: Option<AppTariff>,
    pub traffic_used_bytes: u64,
    pub traffic_limit_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free: Option<AppFreeTraffic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppTrialVariant {
    pub id: u32,
    pub name: String,
    pub days: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VpnProfile {
    pub status: &'static str,
    pub config: Option<String>,
    pub subscription_url: Option<String>,
    pub device_limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppStatus {
    pub user_type: UserType,
    pub user_id: Uuid,
    pub email: Option<String>,
    pub pending_email: Option<String>,
    pub device_bound: Option<bool>,
    pub subscription: AppSubscription,
    pub vpn_profile: VpnProfile,
    #[serde(serialize_with = "stamp::serialize")]
    pub server_time: DateTime<Utc>,
}

pub(super) fn email_of(identities: &[Identity]) -> Option<&str> {
    identities
        .iter()
        .find(|identity| identity.kind == IdentityKind::Email)
        .map(|identity| identity.value.as_str())
}

pub(super) fn live(subscription: &Subscription, now: DateTime<Utc>) -> bool {
    subscription.mirror.expire_at.is_some_and(|at| at > now)
        && !matches!(
            subscription.mirror.status,
            Some(SubscriptionStatus::Expired | SubscriptionStatus::Disabled)
        )
}

pub(super) fn main_subscription(
    subscriptions: Vec<Subscription>,
    now: DateTime<Utc>,
) -> Option<Subscription> {
    subscriptions
        .into_iter()
        .filter(|s| s.ended_at.is_none() && s.remna.is_some())
        .max_by_key(|s| {
            (
                live(s, now),
                s.kind != SubscriptionKind::Trial,
                s.mirror.expire_at,
                s.id,
            )
        })
}

pub(super) fn limit_of(value: u32) -> Option<u32> {
    (value > 0).then_some(value)
}

pub(super) struct Holder {
    pub(super) user_id: RemnaUserId,
    pub(super) limit: Option<u32>,
    pub(super) subscription: Option<SubscriptionId>,
}

pub(super) struct Access {
    pub(super) main: Option<SubscriptionView>,
    pub(super) free: Option<FreeView>,
}

impl Access {
    pub(super) fn holder(&self) -> Option<Holder> {
        if let Some(free) = &self.free {
            return Some(Holder {
                user_id: free.user_id,
                limit: free.device_limit,
                subscription: None,
            });
        }
        let view = self
            .main
            .as_ref()
            .filter(|view| view.subscription_url.is_some())?;
        Some(Holder {
            user_id: view.subscription.remna.as_ref()?.user_id,
            limit: view.subscription.mirror.hwid_limit.and_then(limit_of),
            subscription: Some(view.subscription.id),
        })
    }
}

fn free_profile(free: &FreeView) -> VpnProfile {
    VpnProfile {
        status: free.status,
        config: Some(free.url.clone()),
        subscription_url: Some(free.url.clone()),
        device_limit: free.device_limit,
    }
}

fn profile_of(view: Option<&SubscriptionView>, now: DateTime<Utc>) -> VpnProfile {
    let found = view.and_then(|view| view.subscription_url.clone().map(|url| (view, url)));
    let Some((view, url)) = found else {
        return VpnProfile {
            status: "none",
            config: None,
            subscription_url: None,
            device_limit: None,
        };
    };
    let mirror = &view.subscription.mirror;
    VpnProfile {
        status: match mirror.status {
            Some(SubscriptionStatus::Disabled) => "disabled",
            _ if !live(&view.subscription, now) => "expired",
            Some(SubscriptionStatus::Limited) => "limited",
            _ => "active",
        },
        config: Some(url.clone()),
        subscription_url: Some(url),
        device_limit: mirror.hwid_limit.and_then(limit_of),
    }
}

impl AppApi<'_> {
    pub async fn main_of(&self, viewer: impl Into<Viewer>) -> AppResult<Option<Subscription>> {
        let viewer = viewer.into();
        let mut conn = self.services.store().conn().await?;
        let mut subscriptions = conn.subscriptions().by_client(viewer.client_id).await?;
        if let Some(key) = viewer.key {
            subscriptions.retain(|s| s.id == key.subscription_id);
        }
        Ok(main_subscription(subscriptions, self.services.now()))
    }

    pub(super) async fn access(&self, viewer: Viewer) -> AppResult<Access> {
        let main = match self.main_of(viewer).await? {
            Some(subscription) => Some(
                self.services
                    .subscriptions()
                    .view(subscription.id, Actor::Client(viewer.client_id), true)
                    .await?,
            ),
            None => None,
        };
        Ok(Access {
            free: self.free_access(viewer.client_id).await?,
            main,
        })
    }

    pub async fn status(
        &self,
        viewer: impl Into<Viewer>,
        device: Option<&DeviceId>,
    ) -> AppResult<AppStatus> {
        let viewer = viewer.into();
        let client_id = viewer.client_id;
        let now = self.services.now();
        let (client, identities, record, pending_email) = {
            let mut conn = self.services.store().conn().await?;
            let client = conn.clients().get(client_id).await?;
            if client.is_blocked() {
                return Err(Refusal::blocked().into());
            }
            let identities = conn.clients().identities(client_id).await?;
            let record = conn.app_devices().by_client(client_id).await?;
            let pending = conn.app_devices().pending_email(client_id, now).await?;
            (client, identities, record, pending)
        };
        let access = self.access(viewer).await?;
        let full = viewer.key.is_none();
        let guest = full && record.is_some() && identities.is_empty();
        let trials = match guest || !full {
            true => Vec::new(),
            false => self.services.checkout().trial_variants(client_id).await?,
        };
        let device_bound = match (guest, device) {
            (true, _) => Some(true),
            (false, Some(device)) => self.has_device(&access, device).await,
            (false, None) => None,
        };
        let vpn_profile = match &access.free {
            Some(free) => free_profile(free),
            None => profile_of(access.main.as_ref(), now),
        };
        Ok(AppStatus {
            user_type: match (full, guest) {
                (false, _) => UserType::Key,
                (true, true) => UserType::Guest,
                (true, false) => UserType::Account,
            },
            user_id: client.public_id,
            email: email_of(&identities).filter(|_| full).map(str::to_string),
            pending_email: pending_email.filter(|_| full),
            device_bound,
            subscription: self.subscription_of(
                &access,
                record.as_ref().filter(|_| full),
                trials,
                &vpn_profile,
                now,
            ),
            vpn_profile,
            server_time: now,
        })
    }

    fn subscription_of(
        &self,
        access: &Access,
        record: Option<&AppDevice>,
        trials: Vec<TrialVariant>,
        profile: &VpnProfile,
        now: DateTime<Utc>,
    ) -> AppSubscription {
        let free = access.free.as_ref().map(|free| free.traffic.clone());
        let found = access
            .main
            .as_ref()
            .filter(|view| free.is_none() && view.subscription_url.is_some());
        let subscription = found.map(|view| &view.subscription);
        let status = match subscription {
            _ if free.is_some() => "free",
            Some(s) if !live(s, now) => "expired",
            Some(s) if s.kind == SubscriptionKind::Trial => "trial",
            Some(_) => "active",
            None => "expired",
        };
        let trial = record.and_then(|r| r.trial_started_at.zip(r.trial_ends_at));
        let hours = match trial {
            Some((started, ends)) => (ends - started).num_hours(),
            None => i64::from(self.settings().trial_days) * 24,
        };
        let traffic = match (&free, subscription) {
            (Some(free), _) => (free.traffic_used_bytes, free.traffic_limit_bytes),
            (None, Some(s)) => (
                s.mirror.traffic_used_bytes.unwrap_or(0),
                s.mirror.traffic_limit_bytes.unwrap_or(0),
            ),
            (None, None) => (0, 0),
        };
        AppSubscription {
            status,
            expires_at: subscription.and_then(|s| s.mirror.expire_at),
            trial_duration_hours: hours,
            trial_started_at: trial.map(|(started, _)| started),
            trial_ends_at: trial.map(|(_, ends)| ends),
            trial_available: !trials.is_empty(),
            trial_variants: match self.services.settings().trial.each_variant {
                true => trials
                    .into_iter()
                    .map(|v| AppTrialVariant {
                        id: v.id,
                        name: v.name,
                        days: v.days,
                    })
                    .collect(),
                false => Vec::new(),
            },
            trial_denied_reason: record.and_then(|r| r.trial_denied_reason.clone()),
            device_limit: profile.device_limit,
            tariff: found.and_then(|view| view.tariff.as_ref()).map(|tariff| {
                let extra = subscription.map_or(0, |s| s.extra_devices);
                AppTariff {
                    id: tariff.id.to_string(),
                    name: tariff.name.clone(),
                    device_limit: limit_of(tariff.devices.included)
                        .map(|included| included.saturating_add(extra)),
                }
            }),
            traffic_used_bytes: traffic.0,
            traffic_limit_bytes: traffic.1,
            free,
        }
    }

    async fn has_device(&self, access: &Access, device: &DeviceId) -> Option<bool> {
        let linked = || {
            let view = access.main.as_ref()?;
            view.subscription.remna.as_ref().map(|link| link.user_id)
        };
        let Some(user_id) = access
            .free
            .as_ref()
            .map(|free| free.user_id)
            .or_else(linked)
        else {
            return Some(false);
        };
        let remna = self.services.remna().ok()?;
        match remna.user_devices(user_id).await {
            Ok(listed) => Some(listed.devices.iter().any(|d| d.hwid == device.as_str())),
            Err(err) => {
                tracing::debug!(error = %err, "список устройств для приложения не получен");
                None
            }
        }
    }
}
