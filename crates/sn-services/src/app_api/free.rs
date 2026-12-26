use super::status::{limit_of, main_subscription};
use super::turns::Turns;
use super::{AppApi, AppError, AppResult, DeviceId, Refusal, stamp};
use crate::clients::remna_down;
use crate::error::{ServiceError, ServiceResult};
use crate::fulfillment::{USERNAME_TAKEN, name_base};
use crate::remna_sync::same_user;
use crate::subscriptions::{disable_remna_user, drop_everywhere};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::app_free::{FREE_TAG, FreeHistory, FreePeriod, premium_ended_at};
use sn_domain::client::Client;
use sn_domain::ids::{ClientId, RemnaUserId, SquadId};
use sn_domain::order::OrderStatus;
use sn_domain::subscription::{
    RemnaLink, described_free, remna_free_description, remna_free_name, remna_free_spare_name,
};
use sn_domain::traffic::TrafficStrategy;
use sn_modules::catalog::app_api::FreeTerms;
use sn_remnawave::error::{DEVICE_EXISTS, DEVICE_LIMIT_REACHED};
use sn_remnawave::{
    CreateDeviceRequest, CreateUserRequest, RemnaError, RemnaUser, RemnawaveApi, UpdateUserRequest,
    UserStatus,
};
use sn_store::{AppDeviceInfo, AppFree, AppFreeGrant, AppFreeStatus, Db, LockSpace, StoreError};
use std::time::Instant;
use tokio::sync::{OwnedMutexGuard, Semaphore, SemaphorePermit};

const EXPIRY_MARGIN: Duration = Duration::days(3);
const SEEN_EVERY: Duration = Duration::hours(1);
const MEASURED_EVERY: Duration = Duration::minutes(10);
const MEASURE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
const SWITCH_TIME: Duration = Duration::minutes(10);
const UNSEEN: Duration = Duration::days(1);
const DORMANT: Duration = Duration::days(90);
const RETRY_AFTER: Duration = Duration::minutes(5);
const CARRIED_DEVICES: usize = 20;
const GUEST_DEVICES: u32 = 1;
const PARALLEL: usize = 5;
const TURN: std::time::Duration = std::time::Duration::from_secs(10);

pub const FREE_BATCH: i64 = 200;
pub const FREE_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppFreeTraffic {
    pub traffic_limit_bytes: u64,
    pub traffic_used_bytes: u64,
    pub traffic_left_bytes: u64,
    #[serde(serialize_with = "stamp::serialize")]
    pub period_started_at: DateTime<Utc>,
    #[serde(serialize_with = "stamp::serialize")]
    pub refresh_at: DateTime<Utc>,
    pub period_hours: i64,
}

type FreeTurn<'g> = (OwnedMutexGuard<()>, SemaphorePermit<'g>);

#[derive(Debug)]
pub(crate) struct FreeGate {
    clients: Turns<ClientId>,
    running: Semaphore,
}

impl Default for FreeGate {
    fn default() -> Self {
        FreeGate {
            clients: Turns::default(),
            running: Semaphore::new(PARALLEL),
        }
    }
}

impl FreeGate {
    async fn turn(&self, client_id: ClientId) -> Option<FreeTurn<'_>> {
        let client = self.clients.slot(client_id).lock_owned().await;
        let running = self.running.acquire().await.ok()?;
        Some((client, running))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct FreeRun {
    pub settled: u64,
    pub stopped: u64,
    pub failed: u64,
}

pub(super) struct FreeView {
    pub(super) user_id: RemnaUserId,
    pub(super) url: String,
    pub(super) status: &'static str,
    pub(super) device_limit: Option<u32>,
    pub(super) traffic: AppFreeTraffic,
}

struct FreeState {
    row: AppFree,
    client: Client,
    period: FreePeriod,
    devices: Option<u32>,
    previous: Option<RemnaUserId>,
}

impl FreeState {
    fn refreshed(&self) -> bool {
        self.row
            .period
            .is_none_or(|period| period.started_at != self.period.started_at)
    }

    fn spent(&self) -> u64 {
        if self.refreshed() {
            0
        } else {
            self.row.spent_bytes
        }
    }

    fn settled(&self, terms: &FreeTerms) -> bool {
        self.row.status == AppFreeStatus::Active
            && self.row.period == Some(self.period)
            && self.row.squad == Some(terms.squad)
            && self.row.traffic_limit_bytes == Some(terms.traffic_bytes())
            && self.row.device_limit == self.devices
    }
}

fn bytes(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn traffic_limit(terms: &FreeTerms, spent: u64) -> i64 {
    match terms.traffic_bytes() {
        0 => 0,
        limit => i64::try_from(limit.saturating_sub(spent).max(1)).unwrap_or(i64::MAX),
    }
}

fn link_of(user: &RemnaUser) -> RemnaLink {
    RemnaLink {
        user_id: user.id,
        username: user.username.clone(),
        short_uuid: Some(user.short_uuid.clone()),
    }
}

fn joined(user: &RemnaUser, squad: SquadId) -> bool {
    user.active_internal_squads
        .iter()
        .any(|s| s.uuid == squad.0)
}

fn working(user: &RemnaUser, squad: SquadId, now: DateTime<Utc>) -> bool {
    user.status == UserStatus::Disabled || (user.expire_at > now && joined(user, squad))
}

async fn find_user(
    remna: &dyn RemnawaveApi,
    link: &RemnaLink,
) -> Result<Option<RemnaUser>, RemnaError> {
    match remna.get_user(link.user_id).await {
        Ok(user) => Ok(Some(user).filter(|user| same_user(link, user))),
        Err(err) if err.is_not_found() => Ok(None),
        Err(err) => Err(err),
    }
}

async fn squad_exists(remna: &dyn RemnawaveApi, squad: SquadId) -> Result<bool, RemnaError> {
    let known = remna.internal_squads().await?;
    let found = known.internal_squads.iter().any(|s| s.uuid == squad.0);
    if !found {
        tracing::error!(%squad, "бесплатный доступ приложения не выдан: его сквада нет в Remnawave, выберите другой в модуле «API приложения»");
    }
    Ok(found)
}

async fn carry_devices(
    remna: &dyn RemnawaveApi,
    from: RemnaUserId,
    to: RemnaUserId,
    limit: Option<u32>,
) {
    let mut held = match remna.user_devices(from).await {
        Ok(listed) => listed.devices,
        Err(err) => {
            tracing::debug!(error = %err, "устройства прежней подписки не перенесены в бесплатный доступ");
            return;
        }
    };
    held.sort_by_key(|device| std::cmp::Reverse(device.updated_at));
    let room = limit
        .and_then(limit_of)
        .map_or(CARRIED_DEVICES, |limit| limit as usize)
        .min(CARRIED_DEVICES);
    for device in held.into_iter().take(room) {
        let request = CreateDeviceRequest {
            hwid: device.hwid,
            user_id: to,
            platform: device.platform,
            os_version: device.os_version,
            device_model: device.device_model,
            user_agent: device.user_agent,
        };
        match remna.create_user_device(&request).await {
            Ok(_) => {}
            Err(err) if err.code() == Some(DEVICE_EXISTS) => {}
            Err(err) if err.code() == Some(DEVICE_LIMIT_REACHED) => return,
            Err(err) => {
                tracing::warn!(error = %err, "устройство не перенесено в бесплатный доступ");
                return;
            }
        }
    }
}

impl AppApi<'_> {
    pub(super) async fn free_access(&self, client_id: ClientId) -> AppResult<Option<FreeView>> {
        let Some(terms) = self.settings().free else {
            return Ok(None);
        };
        let Some(state) = self.free_state(client_id, &terms, true).await? else {
            return Ok(None);
        };
        match self.free_ready(&state, &terms).await? {
            Some(view) => Ok(Some(view)),
            None => self.settle_free(client_id, &terms).await,
        }
    }

    async fn free_state(
        &self,
        client_id: ClientId,
        terms: &FreeTerms,
        visit: bool,
    ) -> AppResult<Option<FreeState>> {
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        let client = match conn.clients().get(client_id).await {
            Ok(client) if !client.is_blocked() => client,
            Ok(_) | Err(StoreError::NotFound(_)) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let row = match conn.app_free().get(client_id).await? {
            Some(row) if !visit || now - row.seen_at < SEEN_EVERY => row,
            None if !visit => return Ok(None),
            _ => conn.app_free().enter(client_id, now).await?,
        };
        if conn.app_free().premium(client_id, now).await? {
            if visit && row.status == AppFreeStatus::Active {
                conn.app_free()
                    .stop_after(client_id, now + SWITCH_TIME)
                    .await?;
            }
            return Ok(None);
        }
        let gift = conn
            .app_devices()
            .by_client(client_id)
            .await?
            .and_then(|record| record.trial_order_id);
        if let Some(order) = gift
            && conn.orders().get(order).await?.status == OrderStatus::Paid
        {
            return Ok(None);
        }
        let guest = conn.app_devices().is_guest(client_id).await?;
        let subscriptions = conn.subscriptions().by_client(client_id).await?;
        let period = FreeHistory {
            entered_at: row.entered_at,
            period: row.period,
            premium_ended_at: premium_ended_at(&subscriptions, now),
        }
        .period_at(terms.days, now);
        let closed = subscriptions
            .iter()
            .filter(|s| s.ended_at.is_some() && s.remna.is_some())
            .max_by_key(|s| (s.ended_at, s.id))
            .cloned();
        let previous = main_subscription(subscriptions, now).or(closed);
        let devices = match (&previous, guest) {
            (Some(subscription), false) => subscription.mirror.hwid_limit,
            _ => Some(GUEST_DEVICES),
        };
        Ok(Some(FreeState {
            row,
            client,
            period,
            devices,
            previous: previous.and_then(|s| s.remna).map(|link| link.user_id),
        }))
    }

    async fn free_ready(
        &self,
        state: &FreeState,
        terms: &FreeTerms,
    ) -> AppResult<Option<FreeView>> {
        let Some(link) = state.row.remna.as_ref().filter(|_| state.settled(terms)) else {
            return Ok(None);
        };
        let now = self.services.now();
        let remna = self.services.remna()?;
        let Some(user) = find_user(remna.as_ref(), link)
            .await?
            .filter(|user| working(user, terms.squad, now))
        else {
            return Ok(None);
        };
        let moved = link.short_uuid.as_deref() != Some(user.short_uuid.as_str());
        let measured = state
            .row
            .synced_at
            .is_some_and(|at| now - at < MEASURED_EVERY);
        if moved || !measured {
            let mut conn = self.services.store().conn().await?;
            conn.app_free()
                .measured(
                    state.client.id,
                    bytes(user.user_traffic.used_traffic_bytes),
                    &user.short_uuid,
                    now,
                )
                .await?;
        }
        Ok(Some(self.free_view(&user, state, terms)))
    }

    fn free_view(&self, user: &RemnaUser, state: &FreeState, terms: &FreeTerms) -> FreeView {
        let period = state.period;
        let spent = state.spent();
        let used = bytes(user.user_traffic.used_traffic_bytes).saturating_add(spent);
        let limit = match spent {
            0 => bytes(user.traffic_limit_bytes),
            _ => terms.traffic_bytes(),
        };
        FreeView {
            user_id: user.id,
            url: self
                .services
                .settings()
                .shared_remna
                .client_link(&user.subscription_url, &user.short_uuid),
            status: match user.status {
                UserStatus::Disabled => "disabled",
                UserStatus::Expired => "expired",
                UserStatus::Limited => "limited",
                _ if limit > 0 && used >= limit => "limited",
                _ => "active",
            },
            device_limit: user
                .hwid_device_limit
                .and_then(|limit| u32::try_from(limit).ok())
                .and_then(limit_of),
            traffic: AppFreeTraffic {
                traffic_limit_bytes: limit,
                traffic_used_bytes: used,
                traffic_left_bytes: limit.saturating_sub(used),
                period_started_at: period.started_at,
                refresh_at: period.refresh_at,
                period_hours: (period.refresh_at - period.started_at).num_hours(),
            },
        }
    }

    pub async fn measure_free(&self, client_id: ClientId) {
        match tokio::time::timeout(MEASURE_WAIT, self.measure(client_id)).await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::warn!(client = %client_id, error = %err, "расход бесплатного доступа не обновлён, в карточке прежнее значение");
            }
            Err(_) => {
                tracing::warn!(client = %client_id, "Remnawave не ответила вовремя, в карточке прежний расход бесплатного доступа");
            }
        }
    }

    async fn measure(&self, client_id: ClientId) -> AppResult<()> {
        let row = {
            let mut conn = self.services.store().conn().await?;
            conn.app_free().get(client_id).await?
        };
        let Some(link) = row
            .filter(|row| row.status == AppFreeStatus::Active)
            .and_then(|row| row.remna)
        else {
            return Ok(());
        };
        let Some(user) = find_user(self.services.remna()?.as_ref(), &link).await? else {
            return Ok(());
        };
        let mut conn = self.services.store().conn().await?;
        conn.app_free()
            .measured(
                client_id,
                bytes(user.user_traffic.used_traffic_bytes),
                &user.short_uuid,
                self.services.now(),
            )
            .await?;
        Ok(())
    }

    async fn free_turn(&self, client_id: ClientId) -> AppResult<FreeTurn<'_>> {
        match tokio::time::timeout(TURN, self.services.free_gate().turn(client_id)).await {
            Ok(Some(turn)) => Ok(turn),
            Ok(None) | Err(_) => {
                tracing::warn!(client = %client_id, "бесплатный доступ приложения ждёт очереди дольше 10 секунд");
                Err(Refusal::vpn_unavailable().into())
            }
        }
    }

    async fn settle_free(
        &self,
        client_id: ClientId,
        terms: &FreeTerms,
    ) -> AppResult<Option<FreeView>> {
        let _turn = self.free_turn(client_id).await?;
        let mut guard = self.services.store().begin().await?;
        guard.lock(LockSpace::AppFree, client_id.0).await?;
        let settled = self.settle_locked(client_id, terms).await;
        guard.rollback().await?;
        settled
    }

    async fn settle_locked(
        &self,
        client_id: ClientId,
        terms: &FreeTerms,
    ) -> AppResult<Option<FreeView>> {
        let Some(state) = self.free_state(client_id, terms, false).await? else {
            return Ok(None);
        };
        if let Some(view) = self.free_ready(&state, terms).await? {
            return Ok(Some(view));
        }
        let remna = self.services.remna()?;
        let remna = remna.as_ref();
        let known = match &state.row.remna {
            Some(link) => find_user(remna, link).await?,
            None => None,
        };
        let ready = known.as_ref().is_some_and(|user| joined(user, terms.squad));
        if !ready && !squad_exists(remna, terms.squad).await? {
            return Ok(None);
        }
        let resumed = state.row.status != AppFreeStatus::Active;
        let issued = known.is_none();
        let user = match known {
            Some(user) => {
                self.renew(remna, &state, terms, &user, state.refreshed(), resumed)
                    .await?
            }
            None => self.issue(remna, &state, terms).await?,
        };
        {
            let mut conn = self.services.store().conn().await?;
            conn.app_free()
                .grant(
                    client_id,
                    &AppFreeGrant {
                        remna: link_of(&user),
                        squad: terms.squad,
                        device_limit: state.devices,
                        traffic_limit_bytes: terms.traffic_bytes(),
                        traffic_used_bytes: bytes(user.user_traffic.used_traffic_bytes),
                        spent_bytes: state.spent(),
                        period: state.period,
                        online_at: user.user_traffic.online_at,
                        at: self.services.now(),
                    },
                )
                .await?;
        }
        if let Some(previous) = state.previous.filter(|_| issued || resumed) {
            carry_devices(remna, previous, user.id, state.devices).await;
        }
        Ok(Some(self.free_view(&user, &state, terms)))
    }

    async fn renew(
        &self,
        remna: &dyn RemnawaveApi,
        state: &FreeState,
        terms: &FreeTerms,
        user: &RemnaUser,
        refreshed: bool,
        resumed: bool,
    ) -> AppResult<RemnaUser> {
        let shared = &self.services.settings().shared_remna;
        let mut request = UpdateUserRequest::new(user.id);
        request.expire_at = Some(state.period.refresh_at + EXPIRY_MARGIN);
        request.traffic_limit_bytes = Some(traffic_limit(terms, state.spent()));
        request.traffic_limit_strategy = Some(TrafficStrategy::NoReset);
        request.description = Some(Some(remna_free_description(state.client.public_id)));
        request.tag = Some(Some(FREE_TAG.to_string()));
        request.hwid_device_limit = Some(state.devices.map(i64::from));
        request.active_internal_squads = Some(vec![terms.squad.0]);
        request.external_squad_uuid = Some(shared.squad_for(None).map(|squad| squad.0));
        if resumed && user.status == UserStatus::Disabled {
            request.status = Some(UserStatus::Active);
        }
        let user = remna.update_user(&request).await?;
        if refreshed {
            return Ok(remna.reset_user_traffic(user.id).await?);
        }
        Ok(user)
    }

    async fn issue(
        &self,
        remna: &dyn RemnawaveApi,
        state: &FreeState,
        terms: &FreeTerms,
    ) -> AppResult<RemnaUser> {
        let settings = self.services.settings();
        let base = {
            let mut conn = self.services.store().conn().await?;
            name_base(&mut conn, state.client.id, &settings.username_template).await?
        };
        let owner = state.client.public_id;
        for username in [remna_free_name(&base), remna_free_spare_name(&base, owner)] {
            let created = remna
                .create_user(&CreateUserRequest {
                    username: username.clone(),
                    expire_at: state.period.refresh_at + EXPIRY_MARGIN,
                    traffic_limit_bytes: traffic_limit(terms, state.spent()),
                    traffic_limit_strategy: TrafficStrategy::NoReset,
                    description: Some(remna_free_description(owner)),
                    tag: Some(FREE_TAG.to_string()),
                    hwid_device_limit: state.devices.map(i64::from),
                    active_internal_squads: vec![terms.squad.0],
                    external_squad_uuid: settings.shared_remna.squad_for(None).map(|s| s.0),
                    ..CreateUserRequest::default()
                })
                .await;
            match created {
                Ok(user) => return Ok(user),
                Err(err) if err.code() == Some(USERNAME_TAKEN) => {}
                Err(err) => return Err(err.into()),
            }
            let holder = remna.get_user_by_username(&username).await?;
            if holder.description.as_deref().and_then(described_free) == Some(owner) {
                return self.renew(remna, state, terms, &holder, true, true).await;
            }
        }
        tracing::warn!(client = %state.client.id, "бесплатный доступ приложения не выдан: имена в Remnawave заняты");
        Err(Refusal::vpn_unavailable().into())
    }

    pub(super) async fn bind_free(
        &self,
        client_id: ClientId,
        device: &DeviceId,
        info: &AppDeviceInfo,
    ) -> AppResult<()> {
        let row = {
            let mut conn = self.services.store().conn().await?;
            conn.app_free().get(client_id).await?
        };
        let Some(link) = row
            .filter(|row| row.status == AppFreeStatus::Active && row.bound_at.is_none())
            .and_then(|row| row.remna)
        else {
            return Ok(());
        };
        match self.hold(link.user_id, device, info).await {
            Ok(held) if held.kept() => {
                let mut conn = self.services.store().conn().await?;
                conn.app_free()
                    .bound(client_id, self.services.now())
                    .await?;
            }
            Ok(_) => {
                tracing::warn!(client = %client_id, "устройство гостя приложения не закреплено за бесплатным доступом: место занято другим устройством");
            }
            Err(err) => {
                tracing::warn!(client = %client_id, error = %err, "устройство гостя приложения не закреплено за бесплатным доступом");
            }
        }
        Ok(())
    }

    async fn stop_free(&self, client_id: ClientId, terms: Option<&FreeTerms>) -> AppResult<()> {
        let _turn = self.free_turn(client_id).await?;
        let mut guard = self.services.store().begin().await?;
        guard.lock(LockSpace::AppFree, client_id.0).await?;
        let stopped = self.stop_locked(client_id, terms).await;
        guard.rollback().await?;
        stopped
    }

    async fn stop_locked(&self, client_id: ClientId, terms: Option<&FreeTerms>) -> AppResult<()> {
        if let Some(terms) = terms
            && self.free_state(client_id, terms, false).await?.is_some()
        {
            return self.settle_locked(client_id, terms).await.map(|_| ());
        }
        let row = {
            let mut conn = self.services.store().conn().await?;
            conn.app_free().get(client_id).await?
        };
        let Some(link) = row.and_then(|row| row.remna) else {
            return Ok(());
        };
        let remna = self.services.remna()?;
        if let Some(user) = find_user(remna.as_ref(), &link).await? {
            disable_remna_user(remna.as_ref(), user.id).await?;
            if let Err(err) = drop_everywhere(remna.as_ref(), vec![user.id]).await {
                tracing::debug!(user = %user.id, error = %err, "подключения бесплатного доступа не сброшены");
            }
        }
        let mut conn = self.services.store().conn().await?;
        conn.app_free().paused(client_id).await?;
        Ok(())
    }

    pub async fn tend_free(
        &self,
        batch: i64,
        budget: std::time::Duration,
    ) -> ServiceResult<FreeRun> {
        let started = Instant::now();
        let now = self.services.now();
        let terms = self.settings().free.filter(|_| self.open());
        let mut run = FreeRun::default();
        let stops = {
            let mut conn = self.services.store().conn().await?;
            conn.app_free()
                .to_stop(now, terms.is_none(), now - UNSEEN, batch)
                .await?
        };
        for client_id in stops {
            if started.elapsed() >= budget {
                return Ok(run);
            }
            match self.stop_free(client_id, terms.as_ref()).await {
                Ok(()) => run.stopped += 1,
                Err(err) => {
                    run.failed += 1;
                    if self.free_failed(client_id, err).await? {
                        return Ok(run);
                    }
                }
            }
        }
        let Some(terms) = terms else {
            return Ok(run);
        };
        let due = {
            let mut conn = self.services.store().conn().await?;
            conn.app_free()
                .to_settle(
                    now,
                    terms.squad,
                    terms.traffic_bytes(),
                    now - DORMANT,
                    batch,
                )
                .await?
        };
        if due.is_empty() || !squad_exists(self.services.remna()?.as_ref(), terms.squad).await? {
            return Ok(run);
        }
        for client_id in due {
            if started.elapsed() >= budget {
                return Ok(run);
            }
            match self.settle_free(client_id, &terms).await {
                Ok(_) => run.settled += 1,
                Err(err) => {
                    run.failed += 1;
                    if self.free_failed(client_id, err).await? {
                        return Ok(run);
                    }
                }
            }
        }
        Ok(run)
    }

    async fn free_failed(&self, client_id: ClientId, err: AppError) -> ServiceResult<bool> {
        tracing::warn!(client = %client_id, error = %err, "бесплатный доступ приложения не обновлён, повтор через несколько минут");
        {
            let mut conn = self.services.store().conn().await?;
            conn.app_free()
                .postpone(client_id, self.services.now() + RETRY_AFTER)
                .await?;
        }
        Ok(match err {
            AppError::Service(err @ ServiceError::Store(_)) => return Err(err),
            AppError::Service(err) => remna_down(&err),
            AppError::Refused(_) => false,
        })
    }
}
