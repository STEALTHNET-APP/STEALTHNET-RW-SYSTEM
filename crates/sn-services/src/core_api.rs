use crate::error::ServiceError;
use crate::limits::{RATE_LIMITED, RateRule};
use crate::services::Services;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sn_domain::alerts::AlertKind;
use sn_domain::events::DomainEvent;
use sn_domain::ids::{AdminId, ClientId, OrderId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::NewLedgerEntry;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_domain::payment::ProviderFees;
use sn_domain::settings::CoreSettings;
use sn_modules::context::RateLimit;
use sn_modules::{
    AddressOrder, AlertSwitch, BalanceChange, BlockNode, BotSender, ClientDevice, CoreApi,
    DeviceHolder, DeviceRefusal, DevicesLeft, GrantPreview, GrantRefusal, GrantedOrder,
    HostingPayment, IpBookState, IpNetwork, Lifted, LiveIps, MailSender, MethodTitle, ModuleConfig,
    ModuleError, NodeDaily, NodeDay, NodeOnline, NodeTraffic, NodesReply, Notification, OwnAddress,
    PaymentRefund, PaymentRefunded, PaymentTitle, PluginNodeState, ReachNode, RefundRefusal,
    RemnaDevices, Restricted, SquadBack, SquadCut, SubscriptionGrant, SuspendCause, Suspended,
    TorrentSighting, TrafficReading, TrafficRestriction,
};
use sn_payments::ProviderConfig;
use sn_remnawave::RemnaError;
use sn_store::{Db, StoreError, Tx};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

#[cfg(test)]
mod tests;

#[async_trait]
impl CoreApi for Services {
    async fn nodes_online(&self) -> Result<Vec<NodeOnline>, ModuleError> {
        let remna = self.remna().map_err(traffic_error)?;
        let nodes = remna
            .nodes()
            .await
            .map_err(|e| ModuleError::Core(e.to_string()))?;
        Ok(nodes
            .into_iter()
            .map(|n| NodeOnline {
                uuid: n.uuid,
                name: n.name,
                online: n.users_online,
                connected: n.is_connected && !n.is_disabled,
            })
            .collect())
    }

    async fn nodes_traffic(
        &self,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<NodeTraffic>, ModuleError> {
        let remna = self.remna().map_err(traffic_error)?;
        let usage = remna
            .nodes_usage(&sn_remnawave::models::NodesUsageQuery {
                start: from,
                end: to,
                top_nodes_limit: None,
            })
            .await
            .map_err(|e| ModuleError::Core(e.to_string()))?;
        let mut out: Vec<NodeTraffic> = usage
            .series
            .into_iter()
            .map(|s| NodeTraffic {
                name: s.name,
                bytes: s.total.max(0.0).round() as i64,
            })
            .collect();
        out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        Ok(out)
    }

    async fn nodes_daily(
        &self,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Vec<NodeDaily>, ModuleError> {
        let remna = self.remna().map_err(traffic_error)?;
        let usage = remna
            .nodes_usage(&sn_remnawave::models::NodesUsageQuery {
                start: from,
                end: to,
                top_nodes_limit: None,
            })
            .await
            .map_err(|e| ModuleError::Core(e.to_string()))?;
        Ok(crate::node_reach::nodes_daily(usage))
    }

    async fn reach_nodes(&self) -> Result<Vec<ReachNode>, ModuleError> {
        let remna = self.remna().map_err(traffic_error)?;
        let details = remna
            .nodes_detailed()
            .await
            .map_err(|e| ModuleError::Core(e.to_string()))?;
        let hosts = remna
            .hosts()
            .await
            .map_err(|e| ModuleError::Core(e.to_string()))?;
        Ok(crate::node_reach::reach_nodes(&details, &hosts))
    }

    async fn hosting_payments(&self) -> Result<Vec<HostingPayment>, ModuleError> {
        const SIZE: u32 = 500;
        let remna = self.remna().map_err(traffic_error)?;
        let mut out = Vec::new();
        for page in 0..20_u32 {
            let found = remna
                .infra_billing_history(&sn_remnawave::models::BillingHistoryQuery {
                    start: Some(page * SIZE),
                    size: Some(SIZE),
                })
                .await
                .map_err(|e| ModuleError::Core(e.to_string()))?;
            let count = found.records.len();
            out.extend(found.records.into_iter().map(|r| HostingPayment {
                provider: r.provider.map(|p| p.name).unwrap_or_default(),
                amount_minor: r.amount.minor(),
                at: r.billed_at,
            }));
            if count < SIZE as usize {
                break;
            }
        }
        Ok(out)
    }
    async fn change_balance(&self, change: BalanceChange) -> Result<Money, ModuleError> {
        let currency = self.settings().currency;
        if change.amount.currency != currency {
            return Err(ModuleError::Core(format!(
                "баланс ведётся в {currency}, а не в {}",
                change.amount.currency
            )));
        }
        let mut tx = self.store().begin().await?;
        let appended = tx
            .ledger()
            .append(&NewLedgerEntry {
                client_id: change.client_id,
                wallet: change.wallet,
                amount: change.amount,
                kind: change.kind,
                order_id: change.order_id,
                payment_id: change.payment_id,
                admin_id: None,
                comment: change.comment.clone(),
                idempotency_key: Some(change.idempotency_key.clone()),
            })
            .await
            .map_err(|err| match err {
                StoreError::InsufficientFunds => {
                    ModuleError::Core("на балансе не хватает средств".into())
                }
                other => ModuleError::Store(other),
            })?;
        if !appended.duplicate {
            tx.events()
                .push(&DomainEvent::BalanceChanged {
                    client_id: change.client_id,
                    wallet: change.wallet,
                    kind: change.kind,
                    delta: change.amount,
                })
                .await?;
        }
        tx.commit().await?;
        Ok(appended.balance_after)
    }

    async fn add_days(
        &self,
        subscription_id: SubscriptionId,
        days: u32,
        reason: &str,
    ) -> Result<(), ModuleError> {
        let note = serde_json::json!({ "reason": reason });
        self.subscriptions()
            .add_days_noted(subscription_id, days, crate::Actor::System, Some(&note))
            .await
            .map(|_| ())
            .map_err(|e| ModuleError::Core(format!("{reason}: {e}")))
    }

    async fn notify(
        &self,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError> {
        self.enqueue(JobPayload::Notify {
            client_id,
            template: notification.template,
            params: notification.params,
        })
        .await
    }

    async fn enqueue(&self, job: JobPayload) -> Result<(), ModuleError> {
        let mut conn = self.store().conn().await?;
        conn.jobs().enqueue(&job, None).await?;
        Ok(())
    }

    async fn apply_device_addon(
        &self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
        count: u32,
    ) -> Result<(), ModuleError> {
        self.subscriptions()
            .apply_device_addon(order_id, subscription_id, count)
            .await
            .map_err(addon_error)
    }

    async fn remove_extra_device(
        &self,
        client_id: ClientId,
        subscription_id: SubscriptionId,
        extra_now: u32,
    ) -> Result<Result<DevicesLeft, DeviceRefusal>, ModuleError> {
        self.subscriptions()
            .remove_extra_device(client_id, subscription_id, extra_now)
            .await
            .map_err(addon_error)
    }

    async fn apply_traffic_addon(
        &self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
        bytes: u64,
    ) -> Result<(), ModuleError> {
        self.subscriptions()
            .apply_traffic_addon(order_id, subscription_id, bytes)
            .await
            .map_err(addon_error)
    }

    async fn apply_quota_addon(
        &self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
        bytes: u64,
        quotas: &[i64],
    ) -> Result<(), ModuleError> {
        self.subscriptions()
            .apply_quota_addon(order_id, subscription_id, bytes, quotas)
            .await
            .map_err(addon_error)
    }

    async fn grant_preview(&self, grant: &SubscriptionGrant) -> Result<GrantPreview, ModuleError> {
        self.grants().preview(grant).await.map_err(grant_error)
    }

    async fn grant_subscription(
        &self,
        tx: &mut Tx,
        grant: &SubscriptionGrant,
    ) -> Result<Result<GrantedOrder, GrantRefusal>, ModuleError> {
        self.grants().grant(tx, grant).await.map_err(grant_error)
    }

    fn balance_spendable(&self) -> bool {
        self.payments().balance_enabled()
    }

    async fn refund_payment(
        &self,
        tx: &mut Tx,
        refund: &PaymentRefund,
    ) -> Result<Result<PaymentRefunded, RefundRefusal>, ModuleError> {
        match self.inbox().refund_in(tx, refund).await {
            Ok(done) => Ok(Ok(done)),
            Err(ServiceError::Rejected { code, message }) => {
                Ok(Err(RefundRefusal { code, message }))
            }
            Err(err) => Err(grant_error(err)),
        }
    }

    async fn notify_in(
        &self,
        tx: &mut Tx,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError> {
        tx.jobs()
            .enqueue(
                &JobPayload::Notify {
                    client_id,
                    template: notification.template,
                    params: notification.params,
                },
                None,
            )
            .await?;
        Ok(())
    }

    fn now(&self) -> DateTime<Utc> {
        Services::now(self)
    }

    async fn within_rate_limit(&self, limit: RateLimit, key: &str) -> Result<bool, ModuleError> {
        let rule = RateRule {
            scope: limit.scope,
            limit: limit.limit,
            window_seconds: limit.window_seconds,
        };
        match self.limits().hit(rule, key).await {
            Ok(_) => Ok(true),
            Err(err) if err.code() == RATE_LIMITED => Ok(false),
            Err(ServiceError::Store(err)) => Err(ModuleError::Store(err)),
            Err(err) => Err(ModuleError::Core(err.to_string())),
        }
    }

    async fn traffic_readings(&self) -> Result<Vec<TrafficReading>, ModuleError> {
        self.subscriptions()
            .traffic_readings()
            .await
            .map_err(traffic_error)
    }

    async fn restrict_traffic(
        &self,
        subscription_id: SubscriptionId,
        restriction: &TrafficRestriction,
    ) -> Result<Restricted, ModuleError> {
        self.subscriptions()
            .restrict_traffic(subscription_id, restriction)
            .await
            .map_err(traffic_error)
    }

    async fn lift_traffic(
        &self,
        subscription_id: SubscriptionId,
        restriction: &TrafficRestriction,
    ) -> Result<Lifted, ModuleError> {
        self.subscriptions()
            .lift_traffic(subscription_id, restriction)
            .await
            .map_err(traffic_error)
    }

    async fn node_traffic(
        &self,
        nodes: &[Uuid],
        since: chrono::NaiveDate,
    ) -> Result<Vec<NodeDay>, ModuleError> {
        self.subscriptions()
            .node_traffic(nodes, since)
            .await
            .map_err(traffic_error)
    }

    async fn node_traffic_kept(&self) -> Result<bool, ModuleError> {
        self.subscriptions()
            .node_traffic_kept()
            .await
            .map_err(traffic_error)
    }

    async fn squad_nodes(&self, squad: Uuid) -> Result<Vec<Uuid>, ModuleError> {
        self.subscriptions()
            .squad_nodes(squad)
            .await
            .map_err(traffic_error)
    }

    async fn cut_squad(&self, event: i64, nodes: &[Uuid]) -> Result<SquadCut, ModuleError> {
        self.subscriptions()
            .cut_squad(event, nodes)
            .await
            .map_err(traffic_error)
    }

    async fn return_squad(
        &self,
        event: i64,
        reason: &str,
        admin: Option<AdminId>,
    ) -> Result<SquadBack, ModuleError> {
        self.subscriptions()
            .return_squad(event, reason, admin)
            .await
            .map_err(traffic_error)
    }

    async fn suspend_subscription(
        &self,
        subscription_id: SubscriptionId,
        cause: SuspendCause,
    ) -> Result<Suspended, ModuleError> {
        self.subscriptions()
            .suspend(subscription_id, cause)
            .await
            .map_err(traffic_error)
    }

    async fn resume_subscription(
        &self,
        subscription_id: SubscriptionId,
        cause: SuspendCause,
    ) -> Result<Lifted, ModuleError> {
        self.subscriptions()
            .resume(subscription_id, cause)
            .await
            .map_err(traffic_error)
    }

    async fn torrent_sightings(
        &self,
        start: u32,
        size: u32,
    ) -> Result<Option<Vec<TorrentSighting>>, ModuleError> {
        crate::node_plugins::torrent_sightings(self, start, size)
            .await
            .map_err(traffic_error)
    }

    async fn plugin_nodes(&self) -> Result<Option<Vec<PluginNodeState>>, ModuleError> {
        crate::node_plugins::plugin_nodes(self)
            .await
            .map_err(traffic_error)
    }

    async fn unblock_addresses(&self, addresses: Vec<String>) -> Result<NodesReply, ModuleError> {
        crate::node_plugins::unblock_addresses(self, addresses)
            .await
            .map_err(traffic_error)
    }

    async fn plugins_supported(&self) -> Result<bool, ModuleError> {
        crate::node_blocks::supported(self)
            .await
            .map_err(node_error)
    }

    async fn block_nodes(&self) -> Result<Vec<BlockNode>, ModuleError> {
        crate::node_blocks::block_nodes(self)
            .await
            .map_err(node_error)
    }

    async fn block_addresses(
        &self,
        nodes: Vec<Uuid>,
        orders: Vec<AddressOrder>,
    ) -> Result<NodesReply, ModuleError> {
        crate::node_blocks::block_addresses(self, nodes, orders)
            .await
            .map_err(node_error)
    }

    async fn unblock_addresses_on(
        &self,
        nodes: Vec<Uuid>,
        addresses: Vec<String>,
    ) -> Result<NodesReply, ModuleError> {
        crate::node_blocks::unblock_addresses_on(self, nodes, addresses)
            .await
            .map_err(node_error)
    }

    async fn own_places(&self) -> Result<Vec<OwnAddress>, ModuleError> {
        crate::node_blocks::own_places(self)
            .await
            .map_err(node_error)
    }

    async fn device_holders(&self, hwid: &str) -> Result<Vec<DeviceHolder>, ModuleError> {
        crate::node_blocks::device_holders(self, hwid)
            .await
            .map_err(node_error)
    }

    async fn device_list(&self, client_id: ClientId) -> Result<Vec<ClientDevice>, ModuleError> {
        crate::node_blocks::device_list(self, client_id)
            .await
            .map_err(node_error)
    }

    async fn unlink_device(
        &self,
        subscription_id: SubscriptionId,
        hwid: &str,
    ) -> Result<bool, ModuleError> {
        crate::node_blocks::unlink_device(self, subscription_id, hwid)
            .await
            .map_err(node_error)
    }

    async fn alert_switch(&self, kind: AlertKind) -> Result<AlertSwitch, ModuleError> {
        self.alerts().switch(kind).await.map_err(grant_error)
    }

    async fn set_alert(
        &self,
        kind: AlertKind,
        on: bool,
        admin: sn_domain::ids::AdminId,
    ) -> Result<(), ModuleError> {
        self.alerts()
            .set_switch(kind, on, admin)
            .await
            .map_err(grant_error)
    }

    async fn client_devices(&self, client_id: ClientId) -> Result<Vec<String>, ModuleError> {
        match self.subscriptions().client_hwids(client_id).await {
            Ok(devices) => Ok(devices),
            Err(ServiceError::RemnaNotConfigured(_)) => Ok(Vec::new()),
            Err(err) => Err(traffic_error(err)),
        }
    }

    fn published_screens(&self) -> Vec<(sn_domain::bot_screens::ScreenRef, String)> {
        self.bot_screens().choices()
    }

    fn bot_module_label(&self, module: &str, original: &str) -> String {
        self.bot_content()
            .content
            .module_label(module, original)
            .to_owned()
    }

    fn bot_sender(&self) -> Option<Arc<dyn BotSender>> {
        Services::bot_sender(self)
    }

    fn mail_sender(&self) -> Option<Arc<dyn MailSender>> {
        Some(Arc::new(crate::mail::MailBridge::new(self.clone())))
    }

    fn primary_bot_id(&self) -> Option<i64> {
        Services::primary_bot_id(self)
    }

    fn payment_titles(&self) -> Vec<PaymentTitle> {
        let registry = self.payments();
        let snapshot = registry.snapshot();
        registry
            .providers()
            .iter()
            .map(|provider| {
                let state = snapshot.states.get(provider.id());
                let choices = state
                    .map(|state| state.methods.as_slice())
                    .unwrap_or_default();
                let empty = ProviderConfig::default();
                let button = state
                    .and_then(|state| state.label.title.clone())
                    .unwrap_or_else(|| {
                        provider
                            .client_label(
                                snapshot.currency,
                                state.map_or(&empty, |state| &state.config),
                            )
                            .title
                            .to_string()
                    });
                let mut methods: Vec<MethodTitle> = Vec::new();
                for currency in Currency::ALL {
                    for method in provider.methods(currency) {
                        if methods.iter().any(|m| m.code == method.code) {
                            continue;
                        }
                        let title = choices
                            .iter()
                            .find(|choice| choice.code == method.code)
                            .and_then(|choice| choice.title.clone())
                            .unwrap_or_else(|| method.title.to_string());
                        methods.push(MethodTitle {
                            code: method.code.to_string(),
                            title,
                        });
                    }
                }
                PaymentTitle {
                    provider: provider.id().to_string(),
                    title: provider.title().to_string(),
                    button,
                    methods,
                }
            })
            .collect()
    }

    fn payment_fees(&self) -> HashMap<String, ProviderFees> {
        self.payments()
            .snapshot()
            .states
            .iter()
            .filter(|(_, state)| !state.fees.is_empty())
            .map(|(id, state)| (id.clone(), state.fees.clone()))
            .collect()
    }

    fn paused(&self) -> bool {
        self.pause_gate().is_paused()
    }

    fn module_enabled(&self, module: ModuleId) -> bool {
        self.modules().is_enabled(module)
    }

    fn module_config(&self, module: ModuleId) -> ModuleConfig {
        self.modules().config(module)
    }

    fn captcha_endpoints(&self) -> sn_modules::catalog::antibot::captcha::Endpoints {
        Services::captcha_endpoints(self).as_ref().clone()
    }

    fn captcha_http(&self) -> sn_egress::Http {
        Services::captcha_http(self)
    }

    fn core_settings(&self) -> Arc<CoreSettings> {
        self.settings()
    }

    async fn domain_sightings(&self) -> Result<sn_modules::DomainSightings, ModuleError> {
        Ok(crate::domain_sources::collect(self).await)
    }

    async fn billing_nodes(&self) -> Result<Vec<sn_modules::BillingNode>, ModuleError> {
        crate::infra::InfraOps::new(self)
            .billing_nodes()
            .await
            .map_err(grant_error)
    }

    async fn pay_billing_node(
        &self,
        billing: uuid::Uuid,
        amount_minor: i64,
        next_billing_at: DateTime<Utc>,
        admin: Option<sn_domain::ids::AdminId>,
    ) -> Result<(), ModuleError> {
        crate::infra::InfraOps::new(self)
            .pay_node(billing, amount_minor, next_billing_at, admin)
            .await
            .map_err(grant_error)
    }

    async fn move_billing_node(
        &self,
        billing: uuid::Uuid,
        next_billing_at: DateTime<Utc>,
        _admin: Option<sn_domain::ids::AdminId>,
    ) -> Result<(), ModuleError> {
        crate::infra::InfraOps::new(self)
            .move_node(billing, next_billing_at)
            .await
            .map_err(grant_error)
    }

    async fn set_node_price(
        &self,
        node: uuid::Uuid,
        monthly_minor: Option<i64>,
        admin: sn_domain::ids::AdminId,
    ) -> Result<(), ModuleError> {
        crate::infra::InfraOps::new(self)
            .set_price(node, monthly_minor, admin)
            .await
            .map_err(grant_error)
    }

    async fn module_secret(
        &self,
        module: ModuleId,
        field: &str,
    ) -> Result<Option<String>, ModuleError> {
        let mut conn = self.store().conn().await?;
        crate::settings::read_secret(
            &mut conn,
            self.secrets(),
            &sn_domain::settings::secret_keys::module(module.as_str(), field),
        )
        .await
        .map_err(grant_error)
    }

    async fn set_module_secret(
        &self,
        module: ModuleId,
        field: &str,
        value: Option<&str>,
        admin: Option<sn_domain::ids::AdminId>,
    ) -> Result<(), ModuleError> {
        let mut conn = self.store().conn().await?;
        crate::settings::write_secret(
            &mut conn,
            self.secrets(),
            &sn_domain::settings::secret_keys::module(module.as_str(), field),
            value,
            admin,
        )
        .await
        .map_err(grant_error)
    }

    async fn connect_stats_bot(
        &self,
        token: Option<&str>,
        admin: AdminId,
    ) -> Result<(), ModuleError> {
        self.stats_bot()
            .connect(token, admin)
            .await
            .map_err(grant_error)
    }

    fn finance_endpoints(&self) -> sn_modules::catalog::server_finance::Endpoints {
        Services::finance_endpoints(self).as_ref().clone()
    }

    fn finance_http(&self) -> sn_egress::Http {
        Services::finance_http(self)
    }

    async fn ip_networks(&self, ips: &[std::net::IpAddr]) -> Result<Vec<IpNetwork>, ModuleError> {
        self.ip_book().networks(ips).await.map_err(traffic_error)
    }

    async fn ip_book(&self) -> Result<IpBookState, ModuleError> {
        Services::ip_book(self).state().await.map_err(traffic_error)
    }

    async fn refresh_ip_book(&self) -> Result<IpBookState, ModuleError> {
        Services::ip_book(self)
            .refresh()
            .await
            .map_err(traffic_error)
    }

    fn agent_dir(&self) -> Option<std::path::PathBuf> {
        Services::agent_dir(self)
    }

    fn media_dir(&self) -> Option<sn_modules::context::MediaRoot> {
        Services::media_dir(self).map(|path| sn_modules::context::MediaRoot {
            path,
            need_mount: crate::server_load::in_container(),
        })
    }

    async fn live_ips(&self) -> Result<LiveIps, ModuleError> {
        Services::live_ips(self).read().await.map_err(remna_error)
    }

    async fn own_addresses(&self) -> Result<Vec<std::net::IpAddr>, ModuleError> {
        Services::live_ips(self)
            .own_addresses()
            .await
            .map_err(remna_error)
    }

    async fn remna_devices(&self, from: u32) -> Result<RemnaDevices, ModuleError> {
        Services::live_ips(self)
            .devices(from)
            .await
            .map_err(remna_error)
    }

    async fn message_client(
        &self,
        client_id: ClientId,
        text: &str,
        admin: AdminId,
    ) -> Result<(), ModuleError> {
        self.clients()
            .send_message(client_id, text, crate::Actor::Admin(admin))
            .await
            .map_err(addon_error)
    }

    async fn drop_connections(
        &self,
        subscription_id: SubscriptionId,
        admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        let actor = admin.map_or(crate::Actor::System, crate::Actor::Admin);
        self.subscriptions()
            .drop_connections(subscription_id, actor)
            .await
            .map_err(addon_error)
    }
}

fn remna_error(err: ServiceError) -> ModuleError {
    match err {
        ServiceError::Remna(sn_remnawave::RemnaError::Decode(_)) => {
            ModuleError::Core("не удалось разобрать ответ Remnawave".into())
        }
        other => traffic_error(other),
    }
}

fn grant_error(err: ServiceError) -> ModuleError {
    match err {
        ServiceError::Module(err) => err,
        ServiceError::Store(err) => ModuleError::Store(err),
        ServiceError::NotFound(what) => ModuleError::NotFound(what),
        ServiceError::Rejected { message, .. } => ModuleError::Invalid(message),
        other => ModuleError::Core(other.to_string()),
    }
}

fn traffic_error(err: ServiceError) -> ModuleError {
    match err {
        ServiceError::NotFound(what) => ModuleError::NotFound(what),
        ServiceError::Store(err) => ModuleError::Store(err),
        other => ModuleError::Core(other.to_string()),
    }
}

fn node_error(err: ServiceError) -> ModuleError {
    match err {
        ServiceError::Remna(
            RemnaError::Timeout | RemnaError::Unavailable(_) | RemnaError::Dropped,
        ) => ModuleError::Core("Remnawave сейчас не отвечает".into()),
        other => traffic_error(other),
    }
}

fn addon_error(err: ServiceError) -> ModuleError {
    match err {
        ServiceError::Rejected {
            code: "addon.wait",
            message,
        } => ModuleError::Core(message),
        ServiceError::Rejected { message, .. } => ModuleError::Invalid(message),
        ServiceError::NotFound(what) => ModuleError::NotFound(what),
        ServiceError::Domain(err) => ModuleError::Invalid(err.to_string()),
        other => ModuleError::Core(other.to_string()),
    }
}
