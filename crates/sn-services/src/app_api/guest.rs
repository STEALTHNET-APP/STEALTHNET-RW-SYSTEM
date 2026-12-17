use super::status::UserType;
use super::status::email_of;
use super::{AppApi, AppResult, AppStatus, DeviceId, Refusal, digest, lock_key};
use crate::auth::{ClientLogin, RequestMeta};
use crate::checkout::trial_snapshot;
use crate::error::ServiceError;
use crate::fulfillment::FulfillmentOutcome;
use crate::limits::{address_key, rules};
use chrono::Duration;
use sn_domain::client::{Locale, RegistrationSource};
use sn_domain::events::DomainEvent;
use sn_domain::ids::{ClientId, OrderId};
use sn_domain::jobs::JobPayload;
use sn_domain::lang;
use sn_domain::money::Money;
use sn_domain::order::{NewOrder, OrderKind, OrderStatus, PurchaseIntent};
use sn_domain::plan::whole_seconds;
use sn_domain::pricing::Quote;
use sn_domain::settings::TrialVariant;
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_modules::catalog::antibot::signups::Origin;
use sn_store::{
    AppDevice, AppDeviceInfo, AppTrial, Db, LockSpace, NewAppDevice, NewClient, SessionChannel, Tx,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

const FINGERPRINT: std::ops::RangeInclusive<usize> = 8..=256;
const INLINE_HEAD_START: Duration = Duration::seconds(30);
const PARALLEL_LOGINS: Duration = Duration::minutes(10);
const TRIAL_TURN: std::time::Duration = std::time::Duration::from_secs(10);

pub const DENIED_OFF: &str = "disabled";
pub const DENIED_DEVICE: &str = "device";
pub const DENIED_ADDRESS: &str = "ip_limit";

#[derive(Debug, Clone, Default)]
pub struct GuestRequest {
    pub device_id: String,
    pub fingerprint: Option<String>,
    pub info: AppDeviceInfo,
    pub locale: Option<Locale>,
}

#[derive(Debug, Clone)]
pub struct Entered {
    pub status: AppStatus,
    pub login: ClientLogin,
    pub created: bool,
}

#[derive(Debug, Default)]
pub(crate) struct TrialGate {
    running: Mutex<HashMap<OrderId, Arc<tokio::sync::Mutex<()>>>>,
}

impl TrialGate {
    fn slot(&self, order_id: OrderId) -> Arc<tokio::sync::Mutex<()>> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        running.retain(|_, slot| Arc::strong_count(slot) > 1);
        Arc::clone(running.entry(order_id).or_default())
    }
}

struct Newcomer<'r> {
    hash: &'r [u8],
    fingerprint: Option<Vec<u8>>,
    network: Option<Vec<u8>>,
    info: &'r AppDeviceInfo,
    locale: Locale,
}

fn network_hash(ip: Option<&str>) -> Option<Vec<u8>> {
    match Origin::parse(ip) {
        Origin::Known { address, .. } => Some(digest("app_network", &address)),
        Origin::Hidden { .. } | Origin::Unknown => None,
    }
}

fn fingerprint_hash(raw: Option<&str>) -> AppResult<Option<Vec<u8>>> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    if !FINGERPRINT.contains(&raw.chars().count()) {
        return Err(Refusal::invalid_request(&["fingerprint"]).into());
    }
    Ok(Some(digest("app_fingerprint", raw)))
}

pub fn note(info: &AppDeviceInfo) -> String {
    let device = info.device_model.as_deref().unwrap_or_default();
    let system = [info.platform.as_deref(), info.os_version.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let parts: Vec<&str> = [device, system.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        "Гость приложения".to_string()
    } else {
        format!("Гость приложения: {}", parts.join(", "))
    }
}

impl AppApi<'_> {
    pub(super) fn trial_terms(&self) -> Option<TrialVariant> {
        let own = self.settings();
        let days = own.trial_days;
        let settings = self.services.settings();
        let variant = settings.trial.offered().first().copied()?.clone();
        let traffic = match own.trial_traffic_gb {
            Some(0) => TrafficPolicy::UNLIMITED,
            Some(gb) => TrafficPolicy {
                limit_bytes: Some(u64::from(gb) * GIB),
                reset: TrafficReset::NoReset,
            },
            None => variant.traffic,
        };
        (days > 0).then_some(TrialVariant {
            days,
            devices: 1,
            traffic,
            ..variant
        })
    }

    pub async fn guest_login(
        &self,
        request: &GuestRequest,
        meta: &RequestMeta,
    ) -> AppResult<Entered> {
        if !self.settings().guest {
            return Err(Refusal::guest_disabled().into());
        }
        let device = DeviceId::parse(&request.device_id).ok_or_else(Refusal::invalid_device_id)?;
        let fingerprint = fingerprint_hash(request.fingerprint.as_deref())?;
        self.pace(rules::APP_GUEST_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let hash = device.hash();
        let known = {
            let mut conn = self.services.store().conn().await?;
            conn.app_devices().by_device(&hash).await?
        };
        let (record, created) = match known {
            Some(record) => (record, false),
            None => {
                let languages = self.services.settings().languages;
                let newcomer = Newcomer {
                    hash: &hash,
                    fingerprint,
                    network: network_hash(meta.ip.as_deref()),
                    info: &request.info,
                    locale: languages.pick(request.locale.or_else(lang::hint)),
                };
                self.admit(&newcomer).await?
            }
        };
        self.refuse_account(record.client_id).await?;
        self.finish_trial(&record).await?;
        self.bind_guest(&record, &device, &request.info).await?;
        let status = self.status(record.client_id, Some(&device)).await?;
        if status.subscription.free.is_some() {
            self.bind_free(record.client_id, &device, &request.info)
                .await?;
        }
        {
            let mut conn = self.services.store().conn().await?;
            conn.app_devices()
                .seen(&hash, &request.info, self.services.now())
                .await?;
        }
        let login = self
            .services
            .auth()
            .client_session_for(record.client_id, SessionChannel::Cabinet, meta, created)
            .await?;
        if !created && status.user_type == UserType::Guest {
            let now = self.services.now();
            let mut conn = self.services.store().conn().await?;
            conn.sessions()
                .retire_client(
                    record.client_id,
                    now - PARALLEL_LOGINS,
                    now + super::OLD_TOKEN_LIVES,
                )
                .await?;
        }
        Ok(Entered {
            status,
            login,
            created,
        })
    }

    async fn refuse_account(&self, client_id: ClientId) -> AppResult<()> {
        let mut conn = self.services.store().conn().await?;
        if conn.clients().get(client_id).await?.is_blocked() {
            return Err(Refusal::blocked().into());
        }
        let identities = conn.clients().identities(client_id).await?;
        match email_of(&identities) {
            Some(email) => Err(Refusal::account_known(email).into()),
            None => Ok(()),
        }
    }

    async fn check_squads(&self, trial: &TrialVariant) -> AppResult<()> {
        let remna = self.services.remna().map_err(|err| {
            tracing::warn!(error = %err, "гость приложения не создан: Remnawave не подключена");
            Refusal::vpn_unavailable()
        })?;
        let squads = remna.internal_squads().await.map_err(|err| {
            tracing::warn!(error = %err, "гость приложения не создан: Remnawave не ответила");
            Refusal::vpn_unavailable()
        })?;
        let lost = trial
            .squads
            .iter()
            .find(|squad| !squads.internal_squads.iter().any(|s| s.uuid == squad.0));
        if let Some(squad) = lost {
            tracing::error!(%squad, "гость приложения не создан: сквада пробного периода нет в Remnawave, проверьте «Тарифы → Пробный период»");
            return Err(Refusal::vpn_unavailable().into());
        }
        Ok(())
    }

    async fn admit(&self, newcomer: &Newcomer<'_>) -> AppResult<(AppDevice, bool)> {
        self.pace(rules::APP_GUEST_NEW, "panel").await?;
        let trial = self.trial_terms();
        if let Some(trial) = &trial {
            self.check_squads(trial).await?;
        }
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::AppDevice, lock_key(newcomer.hash))
            .await?;
        if let Some(record) = tx.app_devices().by_device(newcomer.hash).await? {
            tx.rollback().await?;
            return Ok((record, false));
        }
        let denied = match &trial {
            None => Some(DENIED_OFF),
            Some(_) => self.trial_denied(&mut tx, newcomer).await?,
        };
        let client = tx
            .clients()
            .create(&NewClient {
                locale: newcomer.locale,
                registration_source: RegistrationSource::Web,
                note: Some(note(newcomer.info)),
            })
            .await?;
        let started = match trial.filter(|_| denied.is_none()) {
            Some(trial) => Some(self.start_trial(&mut tx, client.id, &trial).await?),
            None => None,
        };
        let record = tx
            .app_devices()
            .create(&NewAppDevice {
                device_hash: newcomer.hash,
                client_id: client.id,
                fingerprint_hash: newcomer.fingerprint.as_deref(),
                network_hash: newcomer.network.as_deref(),
                info: newcomer.info,
                trial: started,
                trial_denied_reason: denied,
                at: now,
            })
            .await?;
        tx.events()
            .push(&DomainEvent::ClientRegistered {
                client_id: client.id,
                source: RegistrationSource::Web,
                start_param: None,
            })
            .await?;
        tx.commit().await?;
        Ok((record, true))
    }

    async fn trial_denied(
        &self,
        tx: &mut Tx,
        newcomer: &Newcomer<'_>,
    ) -> AppResult<Option<&'static str>> {
        for hash in [&newcomer.fingerprint, &newcomer.network]
            .into_iter()
            .flatten()
        {
            tx.lock(LockSpace::AppDevice, lock_key(hash)).await?;
        }
        if let Some(fingerprint) = &newcomer.fingerprint
            && tx.app_devices().fingerprint_had_trial(fingerprint).await?
        {
            return Ok(Some(DENIED_DEVICE));
        }
        if let Some(network) = &newcomer.network {
            let since = self.services.now() - Duration::days(1);
            let given = tx.app_devices().trials_since(network, since).await?;
            if given >= i64::from(self.settings().trials_per_ip) {
                return Ok(Some(DENIED_ADDRESS));
            }
        }
        Ok(None)
    }

    async fn start_trial(
        &self,
        tx: &mut Tx,
        client_id: ClientId,
        trial: &TrialVariant,
    ) -> AppResult<AppTrial> {
        let now = self.services.now();
        let currency = self.services.settings().currency;
        let zero = Money::zero(currency);
        let order = tx
            .orders()
            .create(&NewOrder {
                client_id,
                subscription_id: None,
                kind: OrderKind::Trial,
                intent: PurchaseIntent::Trial,
                quote: Quote {
                    currency,
                    lines: Vec::new(),
                    subtotal: zero,
                    discount: zero,
                    total: zero,
                    stars: None,
                    days: trial.days,
                    extra_devices: 0,
                },
                snapshot: Some(trial_snapshot(trial)),
            })
            .await?;
        let (paid, _) = tx.orders().transition(order.id, OrderStatus::Paid).await?;
        tx.jobs()
            .enqueue(
                &JobPayload::FulfillOrder { order_id: order.id },
                Some(now + INLINE_HEAD_START),
            )
            .await?;
        let started_at = paid.paid_at.unwrap_or(now);
        Ok(AppTrial {
            order_id: order.id,
            started_at,
            ends_at: whole_seconds(started_at + Duration::days(i64::from(trial.days))),
            variant: self
                .services
                .settings()
                .trial
                .each_variant
                .then_some(trial.id),
        })
    }

    async fn finish_trial(&self, record: &AppDevice) -> AppResult<()> {
        let Some(order_id) = record.trial_order_id else {
            return Ok(());
        };
        if !self.trial_waits(order_id).await? {
            return Ok(());
        }
        let slot = self.services.trial_gate().slot(order_id);
        let Ok(_turn) = tokio::time::timeout(TRIAL_TURN, slot.lock()).await else {
            tracing::warn!(order = %order_id, "пробный период гостя приложения ещё выдаётся");
            return Err(Refusal::vpn_unavailable().into());
        };
        if !self.trial_waits(order_id).await? {
            return Ok(());
        }
        match Box::pin(self.services.fulfillment().run(order_id)).await {
            Ok(FulfillmentOutcome::Done { .. } | FulfillmentOutcome::Refunded { .. }) => Ok(()),
            Ok(FulfillmentOutcome::Review { reason }) => {
                tracing::warn!(order = %order_id, %reason, "пробный период гостя приложения ждёт решения администратора");
                Ok(())
            }
            Ok(FulfillmentOutcome::Retry { reason, .. }) => {
                tracing::warn!(order = %order_id, %reason, "пробный период гостя приложения отложен");
                Err(Refusal::vpn_unavailable().into())
            }
            Err(err @ ServiceError::Store(_)) => Err(err.into()),
            Err(err) => {
                tracing::warn!(order = %order_id, error = %err, "пробный период гостя приложения не выдан");
                Err(Refusal::vpn_unavailable().into())
            }
        }
    }

    async fn trial_waits(&self, order_id: OrderId) -> AppResult<bool> {
        let mut conn = self.services.store().conn().await?;
        let status = conn.orders().get(order_id).await?.status;
        Ok(matches!(status, OrderStatus::Paid | OrderStatus::Review))
    }

    async fn bind_guest(
        &self,
        record: &AppDevice,
        device: &DeviceId,
        info: &AppDeviceInfo,
    ) -> AppResult<()> {
        let Some(subscription) = self.main_of(record.client_id).await? else {
            return Ok(());
        };
        let Some(link) = &subscription.remna else {
            return Ok(());
        };
        if record
            .bound_at
            .is_some_and(|at| at >= subscription.created_at)
        {
            return Ok(());
        }
        let bound = match self.hold(link.user_id, device, info).await {
            Ok(bound) => bound,
            Err(err) => {
                tracing::warn!(client = %record.client_id, error = %err, "устройство гостя приложения не закреплено");
                return Ok(());
            }
        };
        if !bound.kept() {
            tracing::warn!(client = %record.client_id, "устройство гостя приложения не закреплено: место занято другим устройством");
            return Ok(());
        }
        let at = self.services.now().max(subscription.created_at);
        let mut conn = self.services.store().conn().await?;
        conn.app_devices().bound(&device.hash(), at).await?;
        if let Some(total) = bound.total() {
            conn.subscriptions()
                .set_devices_count(subscription.id, total)
                .await?;
        }
        Ok(())
    }
}
