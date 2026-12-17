use super::status::Holder;
use super::{AppApi, AppResult, Refusal, Viewer, digest, stamp};
use crate::Actor;
use crate::error::ServiceError;
use crate::limits::rules;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::{ClientId, RemnaUserId};
use sn_domain::lang;
use sn_remnawave::error::{DEVICE_EXISTS, DEVICE_LIMIT_REACHED};
use sn_remnawave::{CreateDeviceRequest, HwidDevice, HwidDevices, RemnaError};
use sn_store::{AppDeviceInfo, Db};

const ID_LENGTH: std::ops::RangeInclusive<usize> = 10..=64;

#[derive(Clone, PartialEq, Eq)]
pub struct DeviceId(String);

impl std::fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeviceId(…)")
    }
}

impl DeviceId {
    pub fn parse(raw: &str) -> Option<DeviceId> {
        let id = raw.trim();
        let fits = ID_LENGTH.contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'=' || b == b'-');
        fits.then(|| DeviceId(id.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn hash(&self) -> Vec<u8> {
        digest("app_device", &self.0)
    }
}

pub(super) enum Hold {
    Added(u32),
    Known,
    Full,
}

impl Hold {
    pub(super) const fn kept(&self) -> bool {
        matches!(self, Hold::Added(_) | Hold::Known)
    }

    pub(super) const fn total(&self) -> Option<u32> {
        match self {
            Hold::Added(total) => Some(*total),
            Hold::Known | Hold::Full => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppDeviceView {
    pub hwid: String,
    pub platform: Option<String>,
    pub os_version: Option<String>,
    pub device_model: Option<String>,
    #[serde(serialize_with = "stamp::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "stamp::serialize")]
    pub updated_at: DateTime<Utc>,
    pub is_current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceList {
    pub manageable: bool,
    pub limit: Option<u32>,
    pub used: u32,
    pub devices: Vec<AppDeviceView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Registered {
    Registered,
    AlreadyRegistered,
    LimitReached,
    NoSubscription,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub status: Registered,
    pub list: Option<DeviceList>,
}

impl Registration {
    const fn of(status: Registered) -> Self {
        Registration { status, list: None }
    }
}

fn count(listed: &HwidDevices) -> u32 {
    u32::try_from(listed.total.max(listed.devices.len() as i64)).unwrap_or(u32::MAX)
}

fn shown(device: &HwidDevice, current: Option<&DeviceId>) -> AppDeviceView {
    AppDeviceView {
        hwid: device.hwid.clone(),
        platform: device.platform.clone(),
        os_version: device.os_version.clone(),
        device_model: device.device_model.clone(),
        created_at: device.created_at,
        updated_at: device.updated_at,
        is_current: current.is_some_and(|id| id.as_str() == device.hwid),
    }
}

pub fn limit_refusal(list: &DeviceList) -> Refusal {
    let limit = list.limit.unwrap_or(list.used);
    let message = match lang::current() {
        sn_domain::client::Locale::Ru => format!(
            "Достигнут лимит устройств тарифа ({limit}). Удалите одно из устройств или выберите тариф на большее число устройств."
        ),
        sn_domain::client::Locale::En => format!(
            "Your plan’s device limit ({limit}) is reached. Remove a device or choose a plan for more devices."
        ),
    };
    Refusal::new(409, "device_limit_reached", message)
        .with("limit", list.limit)
        .with("used", list.used)
        .with("devices", &list.devices)
}

fn no_subscription() -> Refusal {
    Refusal::of(
        409,
        "no_subscription",
        "Сначала оформите подписку.",
        "Get a subscription first.",
    )
}

fn not_added() -> Refusal {
    Refusal::of(
        502,
        "device_not_added",
        "Не получилось добавить устройство. Повторите попытку через минуту.",
        "The device could not be added. Try again in a minute.",
    )
}

fn not_removed() -> Refusal {
    Refusal::of(
        502,
        "device_not_removed",
        "Не получилось отвязать устройство. Повторите попытку через минуту.",
        "The device could not be removed. Try again in a minute.",
    )
}

fn devices_off() -> Refusal {
    Refusal::of(
        403,
        "devices_locked",
        "Отвязать устройство может только поддержка. Напишите нам.",
        "Only support can remove a device. Contact us.",
    )
}

impl AppApi<'_> {
    pub(super) async fn hold(
        &self,
        user_id: RemnaUserId,
        device: &DeviceId,
        info: &AppDeviceInfo,
    ) -> Result<Hold, RemnaError> {
        let remna = self
            .services
            .remna()
            .map_err(|_| RemnaError::Unsupported("devices.create"))?;
        let request = CreateDeviceRequest {
            hwid: device.as_str().to_string(),
            user_id,
            platform: info.platform.clone(),
            os_version: info.os_version.clone(),
            device_model: info.device_model.clone(),
            user_agent: None,
        };
        match remna.create_user_device(&request).await {
            Ok(listed) => Ok(Hold::Added(count(&listed))),
            Err(err) if err.code() == Some(DEVICE_EXISTS) => Ok(Hold::Known),
            Err(err) if err.code() == Some(DEVICE_LIMIT_REACHED) => Ok(Hold::Full),
            Err(err) => Err(err),
        }
    }

    pub async fn is_guest(&self, client_id: ClientId) -> AppResult<bool> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn.app_devices().is_guest(client_id).await?)
    }

    pub async fn devices(
        &self,
        client_id: ClientId,
        current: Option<&DeviceId>,
    ) -> AppResult<DeviceList> {
        let manageable =
            !self.is_guest(client_id).await? && self.services.settings().client_access.self_devices;
        let listed = match self.access(client_id.into()).await?.holder() {
            Some(holder) => self.held(&holder, manageable, current).await?,
            None => None,
        };
        Ok(listed.unwrap_or(DeviceList {
            manageable,
            limit: Some(0),
            used: 0,
            devices: Vec::new(),
        }))
    }

    async fn held(
        &self,
        holder: &Holder,
        manageable: bool,
        current: Option<&DeviceId>,
    ) -> AppResult<Option<DeviceList>> {
        let listed = match self.services.remna()?.user_devices(holder.user_id).await {
            Ok(listed) => listed,
            Err(err) if err.is_not_found() => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let used = count(&listed);
        self.counted(holder, used).await?;
        Ok(Some(DeviceList {
            manageable,
            limit: holder.limit,
            used,
            devices: listed.devices.iter().map(|d| shown(d, current)).collect(),
        }))
    }

    async fn counted(&self, holder: &Holder, total: u32) -> AppResult<()> {
        if let Some(subscription) = holder.subscription {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions()
                .set_devices_count(subscription, total)
                .await?;
        }
        Ok(())
    }

    pub(super) async fn register(
        &self,
        viewer: Viewer,
        device: &DeviceId,
        info: &AppDeviceInfo,
    ) -> AppResult<Registration> {
        let Some(holder) = self.access(viewer).await?.holder() else {
            return Ok(Registration::of(Registered::NoSubscription));
        };
        let manageable = self.services.settings().client_access.self_devices;
        let Some(list) = self.held(&holder, manageable, Some(device)).await? else {
            return Ok(Registration::of(Registered::NoSubscription));
        };
        if list.devices.iter().any(|d| d.is_current) {
            return Ok(Registration::of(Registered::AlreadyRegistered));
        }
        let full = |list| Registration {
            status: Registered::LimitReached,
            list: Some(list),
        };
        if list.limit.is_some_and(|limit| list.used >= limit) {
            return Ok(full(list));
        }
        let hold = match self.hold(holder.user_id, device, info).await {
            Ok(hold) => hold,
            Err(err) => {
                tracing::warn!(client = %viewer.client_id, error = %err, "устройство приложения не добавлено");
                return Ok(Registration::of(Registered::Failed));
            }
        };
        if let Some(total) = hold.total() {
            self.counted(&holder, total).await?;
        }
        Ok(match hold {
            Hold::Added(_) => Registration::of(Registered::Registered),
            Hold::Known => Registration::of(Registered::AlreadyRegistered),
            Hold::Full => full(list),
        })
    }

    pub async fn add_device(
        &self,
        client_id: ClientId,
        device_id: &str,
        info: &AppDeviceInfo,
    ) -> AppResult<Registration> {
        let device = DeviceId::parse(device_id).ok_or_else(Refusal::invalid_device_id)?;
        if self.is_guest(client_id).await? {
            return Err(Refusal::devices_need_account().into());
        }
        self.pace(rules::APP_DEVICES_CLIENT, &client_id.to_string())
            .await?;
        let done = self.register(client_id.into(), &device, info).await?;
        match (done.status, &done.list) {
            (Registered::LimitReached, Some(list)) => Err(limit_refusal(list).into()),
            (Registered::NoSubscription, _) => Err(no_subscription().into()),
            (Registered::Failed | Registered::LimitReached, _) => Err(not_added().into()),
            _ => Ok(done),
        }
    }

    pub async fn remove_device(&self, client_id: ClientId, hwid: &str) -> AppResult<()> {
        if self.is_guest(client_id).await? {
            return Err(Refusal::devices_need_account().into());
        }
        if !self.services.settings().client_access.self_devices {
            return Err(devices_off().into());
        }
        self.pace(rules::APP_DEVICES_CLIENT, &client_id.to_string())
            .await?;
        if self.settings().free.is_some()
            && let Some(free) = self.access(client_id.into()).await?.free
        {
            return self.unlink_free(client_id, free.user_id, hwid).await;
        }
        let Some(main) = self.main_of(client_id).await? else {
            return Err(Refusal::not_found().into());
        };
        match self
            .services
            .subscriptions()
            .disconnect_device(main.id, hwid, Actor::Client(client_id))
            .await
        {
            Ok(()) => Ok(()),
            Err(ServiceError::NotFound(_)) => Err(Refusal::not_found().into()),
            Err(ServiceError::Remna(err)) => {
                tracing::warn!(client = %client_id, error = %err, "устройство приложения не отвязано");
                Err(not_removed().into())
            }
            Err(err) => Err(err.into()),
        }
    }
    async fn unlink_free(
        &self,
        client_id: ClientId,
        user_id: RemnaUserId,
        hwid: &str,
    ) -> AppResult<()> {
        let remna = self.services.remna()?;
        let known = remna
            .user_devices(user_id)
            .await?
            .devices
            .iter()
            .any(|device| device.hwid == hwid);
        if !known {
            return Err(Refusal::not_found().into());
        }
        match remna.delete_user_device(user_id, hwid).await {
            Ok(_) => Ok(()),
            Err(err) if err.is_not_found() => Ok(()),
            Err(err) => {
                tracing::warn!(client = %client_id, error = %err, "устройство бесплатного доступа не отвязано");
                Err(not_removed().into())
            }
        }
    }
}
