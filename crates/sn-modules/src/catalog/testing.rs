use crate::context::{
    BalanceChange, CoreApi, GrantPreview, GrantRefusal, GrantedOrder, HostingPayment,
    ModuleContext, Notification, SubscriptionGrant,
};
use crate::error::ModuleError;
use async_trait::async_trait;
use sn_domain::client::{Locale, RegistrationSource};
use sn_domain::ids::{ClientId, OrderId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::NewLedgerEntry;
use sn_domain::money::{Amount, Currency, Money};
use sn_domain::order::{NewOrder, Order, OrderKind, OrderStatus, PurchaseIntent};
use sn_domain::payment::{NewPayment, Payment, PaymentStatus, ProviderFees, ProviderId};
use sn_domain::plan::PlanKind;
use sn_domain::pricing::Quote;
use sn_store::testing::TestDb;
use sn_store::{Db, NewClient, Store, StoreError, StoreOptions, Tx};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

#[derive(Default)]
pub struct Calls {
    pub days: Vec<(SubscriptionId, u32, String)>,
    pub addons: Vec<(OrderId, SubscriptionId, String, u64)>,
    pub notifications: Vec<(ClientId, Notification)>,
    pub jobs: Vec<JobPayload>,
    pub grants: Vec<(SubscriptionGrant, OrderId)>,
}

pub struct TestCore {
    pub store: Store,
    pub calls: Mutex<Calls>,
    pub fail_days: AtomicBool,
    pub slow_days_ms: AtomicU64,
    pub refuse_grant: Mutex<Option<GrantRefusal>>,
    pub devices: Mutex<Vec<(ClientId, String)>>,
    pub devices_down: AtomicBool,
    pub slow_devices_ms: AtomicU64,
    pub device_lookups: AtomicU64,
    pub multi: AtomicBool,
    pub modules_on: AtomicBool,
    pub limited: AtomicBool,
    pub grant_lands: Mutex<Option<SubscriptionId>>,
    pub fees: Mutex<HashMap<String, ProviderFees>>,
    pub hosting: Mutex<Vec<HostingPayment>>,
}

impl TestCore {
    pub fn new(store: &Store) -> Arc<Self> {
        Arc::new(TestCore {
            store: store.clone(),
            calls: Mutex::new(Calls::default()),
            fail_days: AtomicBool::new(false),
            slow_days_ms: AtomicU64::new(0),
            refuse_grant: Mutex::new(None),
            devices: Mutex::new(Vec::new()),
            devices_down: AtomicBool::new(false),
            slow_devices_ms: AtomicU64::new(0),
            device_lookups: AtomicU64::new(0),
            multi: AtomicBool::new(false),
            modules_on: AtomicBool::new(false),
            limited: AtomicBool::new(false),
            grant_lands: Mutex::new(None),
            fees: Mutex::new(HashMap::new()),
            hosting: Mutex::new(Vec::new()),
        })
    }

    pub fn grants(&self) -> Vec<(SubscriptionGrant, OrderId)> {
        self.calls
            .lock()
            .map(|c| c.grants.clone())
            .unwrap_or_default()
    }

    pub fn refuse(&self, refusal: Option<GrantRefusal>) {
        if let Ok(mut slot) = self.refuse_grant.lock() {
            *slot = refusal;
        }
    }

    pub fn days(&self) -> Vec<(SubscriptionId, u32, String)> {
        self.calls
            .lock()
            .map(|c| c.days.clone())
            .unwrap_or_default()
    }

    pub fn addons(&self) -> Vec<(OrderId, SubscriptionId, String, u64)> {
        self.calls
            .lock()
            .map(|c| c.addons.clone())
            .unwrap_or_default()
    }

    pub fn notifications(&self) -> Vec<(ClientId, Notification)> {
        self.calls
            .lock()
            .map(|c| c.notifications.clone())
            .unwrap_or_default()
    }
}

#[async_trait]
impl CoreApi for TestCore {
    fn payment_fees(&self) -> HashMap<String, ProviderFees> {
        self.fees.lock().map(|f| f.clone()).unwrap_or_default()
    }

    async fn hosting_payments(&self) -> Result<Vec<HostingPayment>, ModuleError> {
        Ok(self.hosting.lock().map(|h| h.clone()).unwrap_or_default())
    }

    fn module_enabled(&self, _module: sn_domain::module::ModuleId) -> bool {
        self.modules_on.load(Ordering::SeqCst)
    }

    async fn within_rate_limit(
        &self,
        _limit: crate::context::RateLimit,
        _key: &str,
    ) -> Result<bool, ModuleError> {
        Ok(!self.limited.load(Ordering::SeqCst))
    }

    async fn client_devices(&self, client_id: ClientId) -> Result<Vec<String>, ModuleError> {
        self.store.ping().await?;
        self.device_lookups.fetch_add(1, Ordering::SeqCst);
        let slow = self.slow_devices_ms.load(Ordering::SeqCst);
        if slow > 0 {
            tokio::time::sleep(Duration::from_millis(slow)).await;
        }
        if self.devices_down.load(Ordering::Relaxed) {
            return Err(ModuleError::Core("Remnawave не ответила".into()));
        }
        Ok(self
            .devices
            .lock()
            .map(|all| {
                all.iter()
                    .filter(|(owner, _)| *owner == client_id)
                    .map(|(_, hwid)| hwid.clone())
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn change_balance(&self, change: BalanceChange) -> Result<Money, ModuleError> {
        let mut tx = self.store.begin().await?;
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
        tx.commit().await?;
        Ok(appended.balance_after)
    }

    async fn add_days(
        &self,
        subscription_id: SubscriptionId,
        days: u32,
        reason: &str,
    ) -> Result<(), ModuleError> {
        if self.fail_days.load(Ordering::SeqCst) {
            return Err(ModuleError::Core("Remnawave недоступна".into()));
        }
        if let Ok(mut calls) = self.calls.lock() {
            calls.days.push((subscription_id, days, reason.to_string()));
        }
        let slow = self.slow_days_ms.load(Ordering::SeqCst);
        if slow > 0 {
            tokio::time::sleep(Duration::from_millis(slow)).await;
        }
        Ok(())
    }

    async fn notify(
        &self,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.notifications.push((client_id, notification));
        }
        Ok(())
    }

    async fn enqueue(&self, job: JobPayload) -> Result<(), ModuleError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.jobs.push(job);
        }
        Ok(())
    }

    async fn grant_preview(&self, _grant: &SubscriptionGrant) -> Result<GrantPreview, ModuleError> {
        let refusal = self.refuse_grant.lock().ok().and_then(|r| r.clone());
        Ok(GrantPreview {
            plan: PlanKind::New,
            multi: false,
            current: None,
            choices: Vec::new(),
            new_allowed: true,
            refusal,
        })
    }

    async fn grant_subscription(
        &self,
        tx: &mut Tx,
        grant: &SubscriptionGrant,
    ) -> Result<Result<GrantedOrder, GrantRefusal>, ModuleError> {
        if let Some(refusal) = self.refuse_grant.lock().ok().and_then(|r| r.clone()) {
            return Ok(Err(refusal));
        }
        let order = tx
            .orders()
            .create(&NewOrder {
                client_id: grant.client_id,
                subscription_id: None,
                kind: OrderKind::ModuleGrant,
                intent: PurchaseIntent::ModuleGrant {
                    module: grant.module,
                    reference: grant.reference.clone(),
                    tariff_id: None,
                    period_id: None,
                    days: grant.spec.days(),
                },
                quote: Quote {
                    currency: Currency::Usd,
                    lines: Vec::new(),
                    subtotal: Money::zero(Currency::Usd),
                    discount: Money::zero(Currency::Usd),
                    total: Money::zero(Currency::Usd),
                    stars: None,
                    days: grant.spec.days(),
                    extra_devices: 0,
                },
                snapshot: None,
            })
            .await?;
        tx.orders().transition(order.id, OrderStatus::Paid).await?;
        if let Ok(mut calls) = self.calls.lock() {
            calls.grants.push((grant.clone(), order.id));
        }
        Ok(Ok(GrantedOrder {
            order_id: order.id,
            order_public_id: order.public_id,
            plan: PlanKind::New,
            subscription_id: self.grant_lands.lock().ok().and_then(|s| *s),
        }))
    }

    fn core_settings(&self) -> Arc<sn_domain::settings::CoreSettings> {
        Arc::new(sn_domain::settings::CoreSettings {
            multi_subscriptions: self.multi.load(Ordering::SeqCst),
            ..Default::default()
        })
    }

    async fn notify_in(
        &self,
        _tx: &mut Tx,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError> {
        self.notify(client_id, notification).await
    }

    async fn apply_device_addon(
        &self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
        count: u32,
    ) -> Result<(), ModuleError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.addons.push((
                order_id,
                subscription_id,
                "devices".into(),
                u64::from(count),
            ));
        }
        Ok(())
    }

    async fn apply_traffic_addon(
        &self,
        order_id: OrderId,
        subscription_id: SubscriptionId,
        bytes: u64,
    ) -> Result<(), ModuleError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls
                .addons
                .push((order_id, subscription_id, "traffic".into(), bytes));
        }
        Ok(())
    }
}

pub fn context(store: &Store, core: &Arc<TestCore>, currency: Currency) -> ModuleContext {
    ModuleContext {
        store: store.clone(),
        core: core.clone(),
        currency,
    }
}

pub async fn pooled(db: &TestDb, connections: u32, acquire_timeout: Duration) -> Store {
    let url = sn_store::testing::test_database_url().unwrap();
    let schema: String = {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query_scalar("SELECT current_schema()")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    Store::connect(
        &url,
        StoreOptions {
            max_connections: connections,
            acquire_timeout,
            search_path: Some(schema),
            ..StoreOptions::default()
        },
    )
    .await
    .unwrap()
}

pub fn offline() -> Store {
    Store::connect_lazy(
        "postgres://127.0.0.1:1/sn_test",
        StoreOptions {
            acquire_timeout: Duration::from_secs(1),
            ..StoreOptions::default()
        },
    )
    .unwrap()
}

pub async fn client(store: &Store) -> ClientId {
    let mut conn = store.conn().await.unwrap();
    conn.clients()
        .create(&NewClient {
            locale: Locale::Ru,
            registration_source: RegistrationSource::Bot,
            note: None,
        })
        .await
        .unwrap()
        .id
}

pub async fn order(
    store: &Store,
    client_id: ClientId,
    kind: OrderKind,
    intent: PurchaseIntent,
    quote: Quote,
) -> Order {
    let mut conn = store.conn().await.unwrap();
    conn.orders()
        .create(&NewOrder {
            client_id,
            subscription_id: None,
            kind,
            intent,
            quote,
            snapshot: None,
        })
        .await
        .unwrap()
}

pub async fn paid_payment(
    store: &Store,
    order_id: OrderId,
    client_id: ClientId,
    provider: &str,
    amount: Amount,
) -> Payment {
    let mut conn = store.conn().await.unwrap();
    let payment = conn
        .payments()
        .create(&NewPayment {
            order_id,
            client_id,
            provider: ProviderId::from(provider),
            till: Default::default(),
            method: None,
            amount,
            expires_at: None,
        })
        .await
        .unwrap();
    conn.payments()
        .transition(
            payment.id,
            PaymentStatus::Paid,
            Some(&format!("tx-{}", payment.id)),
            None,
        )
        .await
        .unwrap()
        .payment()
        .clone()
}

pub fn usd(minor: i64) -> Money {
    Money::new(minor, Currency::Usd)
}

pub async fn antibot(store: &Store, config: serde_json::Value) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO module_states (module, enabled, config) VALUES ('antibot', true, $1) \
         ON CONFLICT (module) DO UPDATE SET enabled = true, config = EXCLUDED.config",
    )
    .bind(config)
    .execute(conn.conn())
    .await
    .unwrap();
}

pub async fn suspect(store: &Store, client_id: ClientId) {
    let mut conn = store.conn().await.unwrap();
    crate::catalog::antibot::store::save_mark(
        &mut conn,
        client_id,
        &[crate::catalog::antibot::signals::Signal::DisposableEmail],
        &serde_json::json!({ "domain": "mailinator.com" }),
    )
    .await
    .unwrap();
}

pub async fn age_challenge(store: &Store, client_id: ClientId) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "UPDATE antibot_checks SET created_at = now() - interval '5 seconds', bits = LEAST(bits, 4) WHERE client_id = $1",
    )
    .bind(client_id.0)
    .execute(conn.conn())
    .await
    .unwrap();
}

pub async fn antibot_actions(store: &Store, client_id: ClientId) -> Vec<String> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT action FROM antibot_events WHERE client_id = $1 ORDER BY id")
        .bind(client_id.0)
        .fetch_all(conn.conn())
        .await
        .unwrap()
}
