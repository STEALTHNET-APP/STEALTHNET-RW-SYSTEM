use crate::error::ModuleError;
use crate::ip_networks::{IpBookState, IpNetwork};
use crate::sender::{BotSender, MailSender};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::{
    AdminId, ClientId, OrderId, PaymentId, PeriodId, RemnaUserId, SquadId, SubscriptionId, TariffId,
};
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::{LedgerKind, Wallet};
use sn_domain::module::ModuleId;
use sn_domain::money::{Amount, Currency, Money};
use sn_domain::payment::{ProviderFees, RefundMethod};
use sn_domain::plan::PlanKind;
use sn_domain::settings::CoreSettings;
use sn_domain::subscription::{SubscriptionKind, SubscriptionStatus};
use sn_domain::traffic::TrafficPolicy;
use sn_store::{Store, Tx};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BalanceChange {
    pub client_id: ClientId,
    pub wallet: Wallet,
    pub amount: Money,
    pub kind: LedgerKind,
    pub comment: Option<String>,
    pub idempotency_key: String,
    pub order_id: Option<OrderId>,
    pub payment_id: Option<PaymentId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub template: String,
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GrantSpec {
    Tariff {
        tariff_id: TariffId,
        period_id: PeriodId,
        days: u32,
    },
    Custom {
        name: String,
        days: u32,
        devices: u32,
        traffic: TrafficPolicy,
        squads: Vec<SquadId>,
    },
}

impl GrantSpec {
    pub const fn days(&self) -> u32 {
        match self {
            GrantSpec::Tariff { days, .. } | GrantSpec::Custom { days, .. } => *days,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantTarget {
    #[default]
    Auto,
    New,
    Subscription(SubscriptionId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionGrant {
    pub client_id: ClientId,
    pub module: ModuleId,
    pub reference: String,
    pub label: String,
    pub spec: GrantSpec,
    pub target: GrantTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GrantCurrent {
    pub subscription_id: SubscriptionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<usize>,
    pub tariff: Option<String>,
    pub kind: SubscriptionKind,
    pub expire_at: Option<DateTime<Utc>>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GrantRefusal {
    pub code: &'static str,
    pub message: String,
}

impl GrantRefusal {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        GrantRefusal {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefundBy {
    Client(ClientId),
    Admin(AdminId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentRefund {
    pub payment_id: PaymentId,
    pub method: RefundMethod,
    pub outside: bool,
    pub reason: Option<String>,
    pub key: Option<Uuid>,
    pub by: RefundBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentRefunded {
    pub amount: Amount,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefundRefusal {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HeldLimit {
    pub until: DateTime<Utc>,
    pub limit_later: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DevicesLeft {
    pub extra_now: u32,
    pub limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldLimit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRefusal {
    Changed,
    Nothing,
    Free,
    Busy,
    Connected { connected: u32, limit: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GrantPreview {
    pub plan: PlanKind,
    pub multi: bool,
    pub current: Option<GrantCurrent>,
    pub choices: Vec<GrantCurrent>,
    pub new_allowed: bool,
    pub refusal: Option<GrantRefusal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GrantedOrder {
    pub order_id: OrderId,
    pub order_public_id: Uuid,
    pub plan: PlanKind,
    pub subscription_id: Option<SubscriptionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficReading {
    pub subscription_id: SubscriptionId,
    pub lifetime_bytes: u64,
    pub status: SubscriptionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrafficRestriction {
    Disable,
    Squad { squad: Uuid, previous: Vec<Uuid> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restricted {
    Applied { previous_squads: Vec<Uuid> },
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lifted {
    Restored,
    Changed(String),
    Blocked,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeDay {
    pub day: chrono::NaiveDate,
    pub users: HashMap<RemnaUserId, HashMap<Uuid, u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SquadCut {
    Done,
    Later(String),
    Skipped(String),
    Refused(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SquadBack {
    Returned,
    Closed,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendCause {
    Torrents,
    Device,
    Sharing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suspended {
    Applied,
    AlreadyOff,
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorrentSighting {
    pub id: i64,
    pub remna_user: RemnaUserId,
    pub node: Uuid,
    pub node_name: String,
    pub address: String,
    pub blocked: bool,
    pub until: Option<DateTime<Utc>>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginTrouble {
    NoPlugin,
    BlockerOff,
    Unknown,
    Offline,
    OldNode,
    OldXray,
    OldKernel,
    NoSniffing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginNodeState {
    pub uuid: Uuid,
    pub name: String,
    pub plugin: Option<String>,
    pub trouble: Option<PluginTrouble>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodesReply {
    Sent,
    NoNodes,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockNode {
    pub uuid: Uuid,
    pub name: String,
    pub connected: bool,
    pub trouble: Option<PluginTrouble>,
    pub version: Option<String>,
    #[serde(skip)]
    pub epoch: String,
    #[serde(skip)]
    pub started_at: Option<DateTime<Utc>>,
}

impl BlockNode {
    pub const fn ready(&self) -> bool {
        self.connected && self.trouble.is_none()
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AddressOrder {
    pub address: String,
    pub seconds: u64,
}

impl std::fmt::Debug for AddressOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddressOrder")
            .field("seconds", &self.seconds)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnPlace {
    Node,
    Host,
    Panel,
    Subscription,
    Remnawave,
}

#[derive(Clone, PartialEq, Eq)]
pub struct OwnAddress {
    pub ip: IpAddr,
    pub place: OwnPlace,
    pub name: String,
}

impl std::fmt::Debug for OwnAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnAddress")
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceHolder {
    pub remna_user: RemnaUserId,
    pub title: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientDevice {
    pub subscription_id: SubscriptionId,
    pub hwid: String,
    pub title: String,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct AlertSwitch {
    pub on: bool,
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MethodTitle {
    pub code: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaymentTitle {
    pub provider: String,
    pub title: String,
    pub button: String,
    pub methods: Vec<MethodTitle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeOnline {
    pub uuid: Uuid,
    pub name: String,
    pub online: i64,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReachTarget {
    pub port: u16,
    pub sni: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReachNode {
    pub uuid: Uuid,
    pub name: String,
    pub address: String,
    pub serving: bool,
    pub targets: Vec<ReachTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeDaily {
    pub uuid: Uuid,
    pub name: String,
    pub days: Vec<(chrono::NaiveDate, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeTraffic {
    pub name: String,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostingPayment {
    pub provider: String,
    pub amount_minor: i64,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BillingNode {
    pub uuid: Uuid,
    pub node_uuid: Option<Uuid>,
    pub name: String,
    pub provider_uuid: Uuid,
    pub provider: String,
    pub next_billing_at: DateTime<Utc>,
    pub monthly_minor: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub scope: &'static str,
    pub limit: u32,
    pub window_seconds: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainOrigin {
    Panel,
    Alias,
    Subscription,
    Remnawave,
    Host,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainSighting {
    pub origin: DomainOrigin,
    pub detail: Option<String>,
    pub name: String,
    pub address: Option<String>,
    pub port: u16,
    pub tls: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DomainSightings {
    pub found: Vec<DomainSighting>,
    pub problems: Vec<String>,
}

#[derive(Clone)]
pub struct LiveIp {
    pub user: i64,
    pub ip: IpAddr,
    pub node: Uuid,
    pub last_seen: DateTime<Utc>,
}

#[derive(Clone, Default)]
pub struct LiveIps {
    pub nodes: usize,
    pub silent: Vec<Uuid>,
    pub found: Vec<LiveIp>,
    pub problem: Option<String>,
}

#[derive(Clone)]
pub struct RemnaDevice {
    pub user: i64,
    pub hwid: String,
    pub platform: Option<String>,
    pub model: Option<String>,
    pub ip: Option<IpAddr>,
    pub last_seen: DateTime<Utc>,
}

#[derive(Clone, Default)]
pub struct RemnaDevices {
    pub found: Vec<RemnaDevice>,
    pub next: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRoot {
    pub path: std::path::PathBuf,
    pub need_mount: bool,
}

#[async_trait]
pub trait CoreApi: Send + Sync {
    async fn change_balance(&self, change: BalanceChange) -> Result<Money, ModuleError>;

    async fn add_days(
        &self,
        subscription_id: SubscriptionId,
        days: u32,
        reason: &str,
    ) -> Result<(), ModuleError>;

    async fn notify(
        &self,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError>;

    async fn enqueue(&self, job: JobPayload) -> Result<(), ModuleError>;

    async fn apply_device_addon(
        &self,
        _order_id: OrderId,
        _subscription_id: SubscriptionId,
        _count: u32,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет добавлять устройства",
        ))
    }

    async fn remove_extra_device(
        &self,
        _client_id: ClientId,
        _subscription_id: SubscriptionId,
        _extra_now: u32,
    ) -> Result<Result<DevicesLeft, DeviceRefusal>, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет убирать устройства",
        ))
    }

    async fn apply_traffic_addon(
        &self,
        _order_id: OrderId,
        _subscription_id: SubscriptionId,
        _bytes: u64,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет добавлять трафик",
        ))
    }

    async fn apply_quota_addon(
        &self,
        _order_id: OrderId,
        _subscription_id: SubscriptionId,
        _bytes: u64,
        _quotas: &[i64],
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет добавлять трафик к квоте",
        ))
    }

    async fn grant_preview(&self, _grant: &SubscriptionGrant) -> Result<GrantPreview, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет выдавать подписки модулям",
        ))
    }

    async fn grant_subscription(
        &self,
        _tx: &mut Tx,
        _grant: &SubscriptionGrant,
    ) -> Result<Result<GrantedOrder, GrantRefusal>, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет выдавать подписки модулям",
        ))
    }

    fn balance_spendable(&self) -> bool {
        true
    }

    async fn refund_payment(
        &self,
        _tx: &mut Tx,
        _refund: &PaymentRefund,
    ) -> Result<Result<PaymentRefunded, RefundRefusal>, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет возвращать деньги по запросу модуля",
        ))
    }

    async fn notify_in(
        &self,
        _tx: &mut Tx,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError> {
        self.notify(client_id, notification).await
    }

    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    async fn within_rate_limit(&self, _limit: RateLimit, _key: &str) -> Result<bool, ModuleError> {
        Ok(true)
    }

    async fn traffic_readings(&self) -> Result<Vec<TrafficReading>, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет читать трафик из Remnawave",
        ))
    }

    async fn restrict_traffic(
        &self,
        _subscription_id: SubscriptionId,
        _restriction: &TrafficRestriction,
    ) -> Result<Restricted, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет ограничивать подписку",
        ))
    }

    async fn lift_traffic(
        &self,
        _subscription_id: SubscriptionId,
        _restriction: &TrafficRestriction,
    ) -> Result<Lifted, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет снимать ограничение подписки",
        ))
    }

    async fn node_traffic(
        &self,
        _nodes: &[Uuid],
        _since: chrono::NaiveDate,
    ) -> Result<Vec<NodeDay>, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет читать расход по нодам",
        ))
    }

    async fn node_traffic_kept(&self) -> Result<bool, ModuleError> {
        Ok(true)
    }

    async fn squad_nodes(&self, _squad: Uuid) -> Result<Vec<Uuid>, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет читать ноды сквада",
        ))
    }

    async fn cut_squad(&self, _event: i64, _nodes: &[Uuid]) -> Result<SquadCut, ModuleError> {
        Err(ModuleError::NotImplemented("ядро не умеет снимать сквад"))
    }

    async fn return_squad(
        &self,
        _event: i64,
        _reason: &str,
        _admin: Option<AdminId>,
    ) -> Result<SquadBack, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет возвращать сквад",
        ))
    }

    async fn suspend_subscription(
        &self,
        _subscription_id: SubscriptionId,
        _cause: SuspendCause,
    ) -> Result<Suspended, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет выключать подписки по просьбе модуля",
        ))
    }

    async fn resume_subscription(
        &self,
        _subscription_id: SubscriptionId,
        _cause: SuspendCause,
    ) -> Result<Lifted, ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет включать подписки по просьбе модуля",
        ))
    }

    async fn torrent_sightings(
        &self,
        _start: u32,
        _size: u32,
    ) -> Result<Option<Vec<TorrentSighting>>, ModuleError> {
        Ok(None)
    }

    async fn plugin_nodes(&self) -> Result<Option<Vec<PluginNodeState>>, ModuleError> {
        Ok(None)
    }

    async fn unblock_addresses(&self, _addresses: Vec<String>) -> Result<NodesReply, ModuleError> {
        Ok(NodesReply::Unsupported)
    }

    async fn plugins_supported(&self) -> Result<bool, ModuleError> {
        Ok(false)
    }

    async fn block_nodes(&self) -> Result<Vec<BlockNode>, ModuleError> {
        Ok(Vec::new())
    }

    async fn block_addresses(
        &self,
        _nodes: Vec<Uuid>,
        _orders: Vec<AddressOrder>,
    ) -> Result<NodesReply, ModuleError> {
        Ok(NodesReply::Unsupported)
    }

    async fn unblock_addresses_on(
        &self,
        _nodes: Vec<Uuid>,
        _addresses: Vec<String>,
    ) -> Result<NodesReply, ModuleError> {
        Ok(NodesReply::Unsupported)
    }

    async fn own_places(&self) -> Result<Vec<OwnAddress>, ModuleError> {
        Ok(Vec::new())
    }

    async fn device_holders(&self, _hwid: &str) -> Result<Vec<DeviceHolder>, ModuleError> {
        Ok(Vec::new())
    }

    async fn device_list(&self, _client_id: ClientId) -> Result<Vec<ClientDevice>, ModuleError> {
        Ok(Vec::new())
    }

    async fn unlink_device(
        &self,
        _subscription_id: SubscriptionId,
        _hwid: &str,
    ) -> Result<bool, ModuleError> {
        Err(ModuleError::NotImplemented("unlink_device"))
    }

    async fn alert_switch(&self, _kind: AlertKind) -> Result<AlertSwitch, ModuleError> {
        Ok(AlertSwitch::default())
    }

    async fn set_alert(
        &self,
        _kind: AlertKind,
        _on: bool,
        _admin: AdminId,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет переключать уведомления",
        ))
    }

    async fn client_devices(&self, _client_id: ClientId) -> Result<Vec<String>, ModuleError> {
        Ok(Vec::new())
    }

    fn published_screens(&self) -> Vec<(sn_domain::bot_screens::ScreenRef, String)> {
        Vec::new()
    }

    fn bot_module_label(&self, _module: &str, original: &str) -> String {
        original.to_owned()
    }

    fn bot_sender(&self) -> Option<Arc<dyn BotSender>> {
        None
    }

    fn mail_sender(&self) -> Option<Arc<dyn MailSender>> {
        None
    }

    fn primary_bot_id(&self) -> Option<i64> {
        None
    }

    fn payment_titles(&self) -> Vec<PaymentTitle> {
        Vec::new()
    }

    fn payment_fees(&self) -> HashMap<String, ProviderFees> {
        HashMap::new()
    }

    fn paused(&self) -> bool {
        false
    }

    async fn nodes_online(&self) -> Result<Vec<NodeOnline>, ModuleError> {
        Ok(Vec::new())
    }

    async fn nodes_traffic(
        &self,
        _from: chrono::NaiveDate,
        _to: chrono::NaiveDate,
    ) -> Result<Vec<NodeTraffic>, ModuleError> {
        Ok(Vec::new())
    }

    async fn hosting_payments(&self) -> Result<Vec<HostingPayment>, ModuleError> {
        Ok(Vec::new())
    }

    async fn nodes_daily(
        &self,
        _from: chrono::NaiveDate,
        _to: chrono::NaiveDate,
    ) -> Result<Vec<NodeDaily>, ModuleError> {
        Ok(Vec::new())
    }

    async fn reach_nodes(&self) -> Result<Vec<ReachNode>, ModuleError> {
        Ok(Vec::new())
    }

    fn module_enabled(&self, _module: ModuleId) -> bool {
        false
    }

    fn module_config(&self, _module: ModuleId) -> crate::module::ModuleConfig {
        crate::module::ModuleConfig::default()
    }

    fn core_settings(&self) -> Arc<CoreSettings> {
        Arc::new(CoreSettings::default())
    }

    fn captcha_endpoints(&self) -> crate::catalog::antibot::captcha::Endpoints {
        crate::catalog::antibot::captcha::Endpoints::default()
    }

    fn captcha_http(&self) -> sn_egress::Http {
        crate::catalog::antibot::captcha::client()
    }

    async fn domain_sightings(&self) -> Result<DomainSightings, ModuleError> {
        Ok(DomainSightings::default())
    }

    fn domain_probe(&self) -> crate::catalog::domains::Probe {
        crate::catalog::domains::Probe::live()
    }

    async fn billing_nodes(&self) -> Result<Vec<BillingNode>, ModuleError> {
        Ok(Vec::new())
    }

    async fn pay_billing_node(
        &self,
        _billing: Uuid,
        _amount_minor: i64,
        _next_billing_at: DateTime<Utc>,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет отмечать оплату ноды",
        ))
    }

    async fn move_billing_node(
        &self,
        _billing: Uuid,
        _next_billing_at: DateTime<Utc>,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет переносить дату оплаты ноды",
        ))
    }

    async fn set_node_price(
        &self,
        _node: Uuid,
        _monthly_minor: Option<i64>,
        _admin: AdminId,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет менять цену ноды",
        ))
    }

    async fn module_secret(
        &self,
        _module: ModuleId,
        _field: &str,
    ) -> Result<Option<String>, ModuleError> {
        Ok(None)
    }

    async fn set_module_secret(
        &self,
        _module: ModuleId,
        _field: &str,
        _value: Option<&str>,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет хранить ключи модулей",
        ))
    }

    async fn connect_stats_bot(
        &self,
        _token: Option<&str>,
        _admin: AdminId,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет подключать бота статистики",
        ))
    }

    fn finance_endpoints(&self) -> crate::catalog::server_finance::Endpoints {
        crate::catalog::server_finance::Endpoints::default()
    }

    fn finance_http(&self) -> sn_egress::Http {
        crate::catalog::server_finance::client()
    }

    async fn ip_networks(&self, ips: &[IpAddr]) -> Result<Vec<IpNetwork>, ModuleError> {
        Ok(ips.iter().map(|ip| IpNetwork::without_book(*ip)).collect())
    }

    async fn ip_book(&self) -> Result<IpBookState, ModuleError> {
        Ok(IpBookState::default())
    }

    async fn refresh_ip_book(&self) -> Result<IpBookState, ModuleError> {
        Ok(IpBookState::default())
    }

    fn agent_dir(&self) -> Option<std::path::PathBuf> {
        None
    }

    fn media_dir(&self) -> Option<MediaRoot> {
        None
    }

    async fn live_ips(&self) -> Result<LiveIps, ModuleError> {
        Ok(LiveIps::default())
    }

    async fn own_addresses(&self) -> Result<Vec<IpAddr>, ModuleError> {
        Ok(Vec::new())
    }

    async fn remna_devices(&self, _from: u32) -> Result<RemnaDevices, ModuleError> {
        Ok(RemnaDevices::default())
    }

    async fn message_client(
        &self,
        _client_id: ClientId,
        _text: &str,
        _admin: AdminId,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("ядро не умеет писать клиенту"))
    }

    async fn drop_connections(
        &self,
        _subscription_id: SubscriptionId,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented(
            "ядро не умеет сбрасывать подключения",
        ))
    }
}

#[derive(Clone)]
pub struct ModuleContext {
    pub store: Store,
    pub core: Arc<dyn CoreApi>,
    pub currency: Currency,
}
