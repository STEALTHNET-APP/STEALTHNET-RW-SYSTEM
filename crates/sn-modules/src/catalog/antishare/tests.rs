#[path = "measures_tests.rs"]
mod measures_tests;

use super::*;
use crate::catalog::testing::client;
use crate::context::{
    BalanceChange, CoreApi, Lifted, LiveIp, LiveIps, ModuleContext, Notification, RemnaDevice,
    RemnaDevices, SuspendCause, Suspended,
};
use crate::ip_networks::{IpBookState, IpNetwork, NetworkKind};
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::{Currency, Money};
use sn_store::testing::{TestDb, test_store};
use sn_store::{Db, Store, Tx};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Default)]
struct Asked {
    live: usize,
    own: usize,
    devices: usize,
    book: usize,
    messages: Vec<(i64, String)>,
    dropped: Vec<i64>,
    notices: Vec<(i64, String, Value)>,
    suspended: Vec<i64>,
    resumed: Vec<i64>,
}

struct Core {
    now: Mutex<DateTime<Utc>>,
    enabled: AtomicBool,
    config: Mutex<Value>,
    live: Mutex<Result<LiveIps, String>>,
    own: Mutex<Vec<IpAddr>>,
    devices: Mutex<Result<Vec<RemnaDevice>, String>>,
    book: AtomicBool,
    mute: AtomicBool,
    paused: AtomicBool,
    off: Mutex<HashSet<i64>>,
    meanwhile: Mutex<Option<(Store, String)>>,
    asked: Mutex<Asked>,
}

fn kept(name: &str, country: Option<&str>, kind: NetworkKind) -> IpNetwork {
    IpNetwork {
        asn: None,
        name: Some(name.to_string()),
        country: country.map(str::to_string),
        kind,
    }
}

fn network_of(ip: IpAddr) -> IpNetwork {
    match ip {
        IpAddr::V6(_) => kept("Ростелеком", Some("RU"), NetworkKind::Home),
        IpAddr::V4(v4) => match v4.octets() {
            [192, 0, 2, _] => kept("Ростелеком", Some("RU"), NetworkKind::Home),
            [198, 51, 100, 0..128] => kept("Дом.ру", Some("RU"), NetworkKind::Home),
            [198, 51, 100, _] => kept("МТС", Some("RU"), NetworkKind::Mobile),
            [203, 0, 113, 0..64] => kept("Казахтелеком", Some("KZ"), NetworkKind::Home),
            [203, 0, 113, 64..128] => kept("Hetzner", Some("DE"), NetworkKind::Hosting),
            [203, 0, 113, 128..192] => kept("Cloudflare", None, NetworkKind::Cdn),
            [203, 0, 113, _] => kept("Билайн", Some("RU"), NetworkKind::Home),
            _ => IpNetwork::default(),
        },
    }
}

#[async_trait]
impl CoreApi for Core {
    async fn change_balance(&self, _change: BalanceChange) -> Result<Money, ModuleError> {
        Err(ModuleError::Core("модулю деньги не положены".into()))
    }

    async fn add_days(
        &self,
        _subscription_id: SubscriptionId,
        _days: u32,
        _reason: &str,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::Core("модулю дни не положены".into()))
    }

    async fn notify(
        &self,
        _client_id: ClientId,
        _notification: Notification,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::Core("модулю письма не положены".into()))
    }

    async fn enqueue(&self, _job: JobPayload) -> Result<(), ModuleError> {
        Err(ModuleError::Core("модулю задачи не положены".into()))
    }

    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }

    fn module_enabled(&self, module: ModuleId) -> bool {
        module == ModuleId::Antishare && self.enabled.load(Ordering::SeqCst)
    }

    fn module_config(&self, _module: ModuleId) -> ModuleConfig {
        ModuleConfig::from_value(&self.config.lock().unwrap())
    }

    async fn ip_networks(&self, ips: &[IpAddr]) -> Result<Vec<IpNetwork>, ModuleError> {
        let ready = self.book.load(Ordering::SeqCst);
        Ok(ips
            .iter()
            .map(|ip| {
                if ready {
                    network_of(*ip)
                } else {
                    IpNetwork::without_book(*ip)
                }
            })
            .collect())
    }

    async fn ip_book(&self) -> Result<IpBookState, ModuleError> {
        Ok(IpBookState {
            ready: self.book.load(Ordering::SeqCst),
            ..IpBookState::default()
        })
    }

    async fn refresh_ip_book(&self) -> Result<IpBookState, ModuleError> {
        self.asked.lock().unwrap().book += 1;
        self.ip_book().await
    }

    async fn live_ips(&self) -> Result<LiveIps, ModuleError> {
        self.asked.lock().unwrap().live += 1;
        self.live.lock().unwrap().clone().map_err(ModuleError::Core)
    }

    async fn own_addresses(&self) -> Result<Vec<IpAddr>, ModuleError> {
        self.asked.lock().unwrap().own += 1;
        Ok(self.own.lock().unwrap().clone())
    }

    async fn remna_devices(&self, from: u32) -> Result<RemnaDevices, ModuleError> {
        self.asked.lock().unwrap().devices += 1;
        let all = self
            .devices
            .lock()
            .unwrap()
            .clone()
            .map_err(ModuleError::Core)?;
        let found: Vec<RemnaDevice> = all.iter().skip(from as usize).take(2).cloned().collect();
        let next = from + found.len() as u32;
        Ok(RemnaDevices {
            found,
            next: (next < all.len() as u32).then_some(next),
        })
    }

    async fn message_client(
        &self,
        client_id: ClientId,
        text: &str,
        _admin: AdminId,
    ) -> Result<(), ModuleError> {
        if self.mute.load(Ordering::SeqCst) {
            return Err(ModuleError::Invalid("клиент не запускал бота".into()));
        }
        let mut asked = self.asked.lock().unwrap();
        asked.messages.push((client_id.0, text.to_string()));
        Ok(())
    }

    async fn drop_connections(
        &self,
        subscription_id: SubscriptionId,
        _admin: Option<AdminId>,
    ) -> Result<(), ModuleError> {
        if self.mute.load(Ordering::SeqCst) {
            return Err(ModuleError::Core("Remnawave недоступна".into()));
        }
        self.asked.lock().unwrap().dropped.push(subscription_id.0);
        Ok(())
    }

    async fn notify_in(
        &self,
        _tx: &mut Tx,
        client_id: ClientId,
        notification: Notification,
    ) -> Result<(), ModuleError> {
        self.asked.lock().unwrap().notices.push((
            client_id.0,
            notification.template,
            notification.params,
        ));
        Ok(())
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    async fn suspend_subscription(
        &self,
        subscription_id: SubscriptionId,
        cause: SuspendCause,
    ) -> Result<Suspended, ModuleError> {
        assert_eq!(cause, SuspendCause::Sharing);
        self.asked.lock().unwrap().suspended.push(subscription_id.0);
        let meanwhile = self.meanwhile.lock().unwrap().take();
        if let Some((store, sql)) = meanwhile {
            let mut conn = store.conn().await?;
            sqlx::query(&sql)
                .execute(conn.conn())
                .await
                .map_err(sn_store::StoreError::from)?;
        }
        if self.mute.load(Ordering::SeqCst) {
            return Err(ModuleError::Core("Remnawave недоступна".into()));
        }
        Ok(if self.off.lock().unwrap().insert(subscription_id.0) {
            Suspended::Applied
        } else {
            Suspended::AlreadyOff
        })
    }

    async fn resume_subscription(
        &self,
        subscription_id: SubscriptionId,
        cause: SuspendCause,
    ) -> Result<Lifted, ModuleError> {
        assert_eq!(cause, SuspendCause::Sharing);
        if self.mute.load(Ordering::SeqCst) {
            return Err(ModuleError::Core("Remnawave недоступна".into()));
        }
        if !self.off.lock().unwrap().remove(&subscription_id.0) {
            return Ok(Lifted::Changed("подписку уже включили".into()));
        }
        self.asked.lock().unwrap().resumed.push(subscription_id.0);
        Ok(Lifted::Restored)
    }
}

#[derive(Clone, Copy)]
struct Person {
    client: ClientId,
    id: i64,
    user: i64,
}

struct Panel {
    db: TestDb,
    core: Arc<Core>,
    ctx: ModuleContext,
    module: AntishareModule,
    router: Router,
    admin: AdminId,
    users: AtomicI64,
}

fn ip(raw: &str) -> IpAddr {
    raw.parse().unwrap()
}

fn node(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

async fn panel() -> Option<Panel> {
    let db = test_store().await?;
    let (now, admin) = {
        let mut conn = db.store.conn().await.unwrap();
        let now = crate::catalog::db_now(&mut conn).await.unwrap();
        let admin = conn
            .admins()
            .create(&sn_store::NewAdmin {
                email: "owner@example.com".into(),
                password_hash: "x".into(),
                role: AdminRole::Owner,
                must_change_password: false,
            })
            .await
            .unwrap()
            .id;
        conn.modules()
            .set_enabled(ModuleId::Antishare.as_str(), true, None)
            .await
            .unwrap();
        (now, admin)
    };
    let core = Arc::new(Core {
        now: Mutex::new(now),
        enabled: AtomicBool::new(true),
        config: Mutex::new(json!({})),
        live: Mutex::new(Ok(LiveIps::default())),
        own: Mutex::new(Vec::new()),
        devices: Mutex::new(Ok(Vec::new())),
        book: AtomicBool::new(true),
        mute: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        off: Mutex::new(HashSet::new()),
        meanwhile: Mutex::new(None),
        asked: Mutex::new(Asked::default()),
    });
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Usd,
    };
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry.apply_rows(&[row(true)]);
    Some(Panel {
        router: registry.admin_router(ctx.clone()),
        db,
        core,
        ctx,
        module: AntishareModule::default(),
        admin,
        users: AtomicI64::new(100),
    })
}

fn row(enabled: bool) -> sn_store::ModuleStateRow {
    sn_store::ModuleStateRow {
        module: "antishare".into(),
        enabled,
        config: json!({}),
        updated_at: Utc::now(),
    }
}

fn principal(admin: AdminId, role: AdminRole) -> AdminPrincipal {
    AdminPrincipal {
        admin_id: admin,
        role,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
    }
}

async fn count(store: &Store, sql: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

impl Panel {
    fn now(&self) -> DateTime<Utc> {
        *self.core.now.lock().unwrap()
    }

    fn later(&self, minutes: i64) {
        *self.core.now.lock().unwrap() += chrono::Duration::minutes(minutes);
    }

    fn config(&self, config: Value) {
        *self.core.config.lock().unwrap() = config;
    }

    async fn own(&self, client: ClientId, kind: &str, limit: Option<i32>) -> Person {
        let user = self.users.fetch_add(1, Ordering::SeqCst);
        let mut conn = self.db.store.conn().await.unwrap();
        let id = sqlx::query_scalar(
            "INSERT INTO subscriptions (client_id, kind, status, expire_at, remna_user_id, hwid_limit) \
             VALUES ($1, $2, 'active', now() + interval '90 days', $3, $4) RETURNING id",
        )
        .bind(client.0)
        .bind(kind)
        .bind(user)
        .bind(limit)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        Person { client, id, user }
    }

    async fn paid(&self, limit: i32) -> Person {
        let owner = client(&self.db.store).await;
        self.own(owner, "paid", Some(limit)).await
    }

    fn online(&self, seen: &[(Person, &[&str])]) {
        let at = self.now();
        let found = seen
            .iter()
            .flat_map(|(person, ips)| {
                ips.iter().map(move |raw| LiveIp {
                    user: person.user,
                    ip: ip(raw),
                    node: node(1),
                    last_seen: at,
                })
            })
            .collect();
        *self.core.live.lock().unwrap() = Ok(LiveIps {
            nodes: 2,
            silent: Vec::new(),
            found,
            problem: None,
        });
    }

    async fn task(&self, task: &str) {
        self.module.run_task(&self.ctx, task).await.unwrap();
    }

    async fn rounds(&self, times: usize, seen: &[(Person, &[&str])]) {
        for _ in 0..times {
            self.later(5);
            self.online(seen);
            self.task(ROUND_TASK).await;
        }
    }

    async fn ask_as(
        &self,
        who: AdminPrincipal,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/antishare{uri}"))
            .extension(who);
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let request = request
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ask(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.ask_as(principal(self.admin, AdminRole::Owner), method, uri, body)
            .await
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, body) = self.ask("GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    }

    async fn post(&self, uri: &str, body: Value) -> StatusCode {
        self.ask("POST", uri, Some(body)).await.0
    }

    async fn listed(&self) -> Vec<(i64, i64)> {
        self.get("/cases").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|case| {
                (
                    case["subscription_id"].as_i64().unwrap(),
                    case["score"].as_i64().unwrap(),
                )
            })
            .collect()
    }

    async fn count(&self, sql: &str) -> i64 {
        count(&self.db.store, sql).await
    }

    async fn done(self) {
        self.db.cleanup().await;
    }
}

const TWO_HOMES: &[&str] = &["192.0.2.10", "198.51.100.10"];
const THREE_HOMES: &[&str] = &["192.0.2.10", "198.51.100.10", "203.0.113.200"];

#[test]
fn модуль_выключен_по_умолчанию() {
    let registry = ModuleRegistry::new(crate::catalog::all()).unwrap();
    assert!(!ModuleId::Antishare.info().enabled_by_default);
    assert!(!registry.is_enabled(ModuleId::Antishare));
    assert!(
        registry
            .enabled()
            .iter()
            .all(|m| m.id() != ModuleId::Antishare)
    );
    assert!(!registry.recipients().contains(&ModuleId::Antishare));
    assert!(
        registry
            .menu()
            .iter()
            .all(|item| item.module != ModuleId::Antishare)
    );
    let module = registry.get(ModuleId::Antishare);
    assert_eq!(
        module.tasks().iter().map(|t| t.name).collect::<Vec<_>>(),
        [ROUND_TASK, DEVICES_TASK, NETWORKS_TASK]
    );
    assert_eq!(
        module
            .cleanup_tasks()
            .iter()
            .map(|t| t.name)
            .collect::<Vec<_>>(),
        [PRUNE_TASK, LIFT_TASK]
    );
}

#[test]
fn настройки_проверяются() {
    let module = AntishareModule::default();
    let check = |value: Value| module.validate_config(&ModuleConfig::from_value(&value));
    assert!(check(json!({})).is_ok());
    assert!(
        check(json!({
            "threshold": 70, "interval": "10", "keep_days": "30",
            "own_networks": "192.0.2.0/24\n2001:db8::/32, 198.51.100.7"
        }))
        .is_ok()
    );
    for wrong in [
        json!({ "threshold": 10 }),
        json!({ "threshold": 90 }),
        json!({ "interval": 1 }),
        json!({ "interval": "часто" }),
        json!({ "keep_days": 31 }),
        json!({ "keep_days": 0 }),
        json!({ "own_networks": "192.0.2.0/4" }),
        json!({ "own_networks": "мой сервер" }),
        json!({ "own_networks": "192.0.2.1 ".repeat(OWN_MAX + 1) }),
    ] {
        assert!(check(wrong.clone()).is_err(), "{wrong}");
    }
    let read = |value: Value| Settings::from_config(&ModuleConfig::from_value(&value));
    let usual = read(json!({}));
    assert_eq!(usual.threshold, 50);
    assert_eq!(usual.interval, chrono::Duration::minutes(5));
    assert_eq!(usual.keep, chrono::Duration::days(14));
    let broken = read(json!({ "threshold": 5, "interval": 0, "keep_days": 400 }));
    assert_eq!(broken, usual);
}

#[test]
fn подсети_оператора_читаются() {
    let inside = |net: &str, raw: &str| Subnet::parse(net).unwrap().contains(ip(raw));
    assert!(inside("192.0.2.0/24", "192.0.2.255"));
    assert!(!inside("192.0.2.0/24", "192.0.3.1"));
    assert!(inside("192.0.2.7", "192.0.2.7"));
    assert!(!inside("192.0.2.7", "192.0.2.8"));
    assert!(inside("2001:db8::/32", "2001:db8:ffff::1"));
    assert!(!inside("2001:db8::/32", "192.0.2.1"));
    assert!(inside("::ffff:192.0.2.7", "192.0.2.7"));
    for wrong in ["", "192.0.2", "192.0.2.0/33", "192.0.2.0/x", "0.0.0.0/0"] {
        assert!(Subnet::parse(wrong).is_none(), "{wrong}");
    }
}

#[test]
fn лимит_устройств_берётся_из_подписки() {
    use super::store::device_limit;
    assert_eq!(device_limit(Some(3), None), Some(3));
    assert_eq!(device_limit(Some(3), Some(5)), Some(5));
    assert_eq!(device_limit(Some(5), Some(3)), Some(5));
    assert_eq!(device_limit(Some(0), Some(5)), None);
    assert_eq!(device_limit(Some(-1), None), None);
    assert_eq!(device_limit(None, Some(4)), None);
    assert_eq!(device_limit(None, None), None);
}

#[tokio::test]
async fn выключенный_модуль_никого_не_спрашивает_и_ничего_не_пишет() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.core.enabled.store(false, Ordering::SeqCst);
    panel.online(&[(person, THREE_HOMES)]);
    {
        let mut conn = panel.db.store.conn().await.unwrap();
        sqlx::query("DELETE FROM module_states")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    for task in [
        ROUND_TASK,
        DEVICES_TASK,
        NETWORKS_TASK,
        PRUNE_TASK,
        LIFT_TASK,
    ] {
        panel.task(task).await;
    }
    {
        let asked = panel.core.asked.lock().unwrap();
        assert_eq!(
            (asked.live, asked.own, asked.devices, asked.book),
            (0, 0, 0, 0)
        );
        assert!(asked.suspended.is_empty() && asked.resumed.is_empty());
    }
    for table in [
        "client_ips",
        "antishare_state",
        "antishare_watch",
        "antishare_seen",
        "antishare_episodes",
        "antishare_cases",
        "antishare_devices",
        "antishare_measures",
        "settings",
        "audit_log",
        "jobs",
    ] {
        let sql = format!("SELECT count(*) FROM {table}");
        assert_eq!(panel.count(&sql).await, 0, "{table}");
    }
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    registry.apply_rows(&[row(false)]);
    let router = registry.admin_router(panel.ctx.clone());
    for uri in [
        "/summary",
        "/cases",
        "/preview",
        "/skips",
        "/measures",
        "/geography",
        "/clients/1",
        "/cases/1",
    ] {
        let request = Request::builder()
            .uri(format!("/antishare{uri}"))
            .extension(principal(panel.admin, AdminRole::Owner))
            .body(Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    panel.done().await;
}

#[tokio::test]
async fn опрос_идёт_раз_в_заданный_срок_и_только_у_одного() {
    let Some(panel) = panel().await else { return };
    let asked = || panel.core.asked.lock().unwrap().live;
    panel.task(ROUND_TASK).await;
    assert_eq!(asked(), 1);
    for _ in 0..4 {
        panel.later(1);
        panel.task(ROUND_TASK).await;
    }
    assert_eq!(asked(), 1);
    panel.later(1);
    let other = AntishareModule::default();
    let (first, second) = tokio::join!(
        panel.module.run_task(&panel.ctx, ROUND_TASK),
        other.run_task(&panel.ctx, ROUND_TASK)
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(asked(), 2);
    panel.config(json!({ "interval": 30 }));
    panel.later(29);
    panel.task(ROUND_TASK).await;
    assert_eq!(asked(), 2);
    panel.later(1);
    panel.task(ROUND_TASK).await;
    assert_eq!(asked(), 3);
    panel.done().await;
}

#[tokio::test]
async fn нарушение_попадает_в_список_после_трёх_опросов_подряд() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    let calm = panel.paid(3).await;
    let seen = [(person, THREE_HOMES), (calm, THREE_HOMES)];
    panel.rounds(2, &seen).await;
    assert!(panel.listed().await.is_empty());
    panel.rounds(1, &seen).await;
    assert_eq!(panel.listed().await, [(person.id, 65)]);
    let case = &panel.get("/cases").await["items"][0];
    assert_eq!(case["client_id"], person.client.0);
    assert_eq!(case["limit"], 1);
    assert_eq!(case["kind"], "paid");
    assert_eq!(case["status"], "active");
    assert_eq!(case["decision"], Value::Null);
    assert!(case["current_since"].is_string());
    assert_eq!(
        case["reasons"][0]["text"],
        "3 сети одновременно, а устройство в тарифе одно"
    );
    let state = panel.get("/summary").await;
    assert_eq!(state["open"], 1);
    assert_eq!(state["online"], 2);
    assert_eq!((&state["nodes"], &state["silent"]), (&json!(2), &json!(0)));
    assert_eq!(state["problem"], Value::Null);
    let shown = panel.get(&format!("/clients/{}", person.client)).await;
    assert_eq!(shown["cases"][0]["score"], 65);
    let quiet = panel.get(&format!("/clients/{}", calm.client)).await;
    assert_eq!(
        quiet,
        json!({ "skipped": false, "cases": [], "suspended": [] })
    );
    panel.rounds(1, &[(person, &["192.0.2.10"])]).await;
    panel.later(15);
    panel.online(&[]);
    panel.task(ROUND_TASK).await;
    let case = &panel.get("/cases").await["items"][0];
    assert_eq!(case["current_since"], Value::Null);
    assert_eq!(case["score"], 65);
    panel.done().await;
}

#[tokio::test]
async fn обычная_жизнь_клиента_в_список_не_попадает() {
    let Some(panel) = panel().await else { return };
    let walker = panel.paid(1).await;
    let modern = panel.paid(1).await;
    let mobile = panel.paid(1).await;
    let family = panel.paid(3).await;
    let bridge = panel.paid(1).await;
    let edge = panel.paid(1).await;
    let private = panel.paid(1).await;
    let mut crowd = Vec::new();
    for _ in 0..5 {
        crowd.push(panel.paid(1).await);
    }
    *panel.core.own.lock().unwrap() = vec![ip("203.0.113.201")];
    panel.config(json!({ "own_networks": "198.51.100.64/27" }));
    let mut seen: Vec<(Person, &[&str])> = vec![
        (walker, &["192.0.2.10", "198.51.100.130"]),
        (modern, &["192.0.2.20", "2001:db8:1::20"]),
        (
            mobile,
            &["198.51.100.140", "198.51.100.150", "198.51.100.160"],
        ),
        (family, THREE_HOMES),
        (bridge, &["192.0.2.30", "198.51.100.70", "203.0.113.201"]),
        (edge, &["192.0.2.40", "203.0.113.130", "203.0.113.70"]),
        (private, &["192.0.2.50", "10.0.0.5", "100.64.0.9"]),
    ];
    for person in &crowd {
        seen.push((*person, &["192.0.2.60", "203.0.113.210"]));
    }
    panel.rounds(8, &seen).await;
    assert!(panel.listed().await.is_empty());
    assert_eq!(panel.count("SELECT count(*) FROM antishare_cases").await, 0);
    let own = "SELECT count(*) FROM client_ips WHERE ip <<= '198.51.100.64/27' \
               OR ip = '203.0.113.201' OR ip <<= '10.0.0.0/8' OR ip <<= '100.64.0.0/10'";
    assert_eq!(panel.count(own).await, 0);
    panel.done().await;
}

#[tokio::test]
async fn разовое_совпадение_и_перебои_в_список_не_попадают() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    for _ in 0..6 {
        panel.rounds(2, &[(person, THREE_HOMES)]).await;
        panel.rounds(1, &[(person, &["192.0.2.10"])]).await;
    }
    assert!(panel.listed().await.is_empty());
    panel.rounds(2, &[(person, THREE_HOMES)]).await;
    panel.later(30);
    panel.rounds(2, &[(person, THREE_HOMES)]).await;
    assert!(panel.listed().await.is_empty());
    panel.done().await;
}

#[tokio::test]
async fn молчащая_нода_не_обрывает_серию_а_чужая_молчащая_не_мешает() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    let silent = |on: u128, seen: &[(Person, &[&str])]| {
        panel.later(5);
        panel.online(seen);
        if let Ok(live) = panel.core.live.lock().unwrap().as_mut() {
            live.silent = vec![node(on)];
        }
    };
    panel.rounds(2, &[(person, THREE_HOMES)]).await;
    silent(1, &[]);
    panel.task(ROUND_TASK).await;
    panel.rounds(1, &[(person, THREE_HOMES)]).await;
    assert_eq!(panel.listed().await, [(person.id, 65)]);

    let other = panel.paid(1).await;
    for seen in [THREE_HOMES, &["192.0.2.10"], THREE_HOMES, &["192.0.2.10"]] {
        silent(2, &[(other, seen)]);
        panel.task(ROUND_TASK).await;
    }
    silent(2, &[(other, THREE_HOMES)]);
    panel.task(ROUND_TASK).await;
    assert_eq!(panel.listed().await, [(person.id, 65)]);
    panel.done().await;
}

#[tokio::test]
async fn считаем_по_подписке_а_не_по_клиенту() {
    let Some(panel) = panel().await else { return };
    let owner = client(&panel.db.store).await;
    let first = panel.own(owner, "paid", Some(1)).await;
    let second = panel.own(owner, "trial", Some(1)).await;
    let third = panel.own(owner, "paid", Some(1)).await;
    panel
        .rounds(
            5,
            &[
                (first, &["192.0.2.10"]),
                (second, &["198.51.100.10"]),
                (third, &["203.0.113.200"]),
            ],
        )
        .await;
    assert!(panel.listed().await.is_empty());
    panel.done().await;
}

#[tokio::test]
async fn чужие_завершённые_и_безлимитные_подписки_не_проверяются() {
    let Some(panel) = panel().await else { return };
    let unlimited = panel.paid(0).await;
    let expired = panel.paid(1).await;
    let ended = panel.paid(1).await;
    let gone = panel.paid(1).await;
    {
        let mut conn = panel.db.store.conn().await.unwrap();
        for sql in [
            format!(
                "UPDATE subscriptions SET status = 'expired' WHERE id = {}",
                expired.id
            ),
            format!(
                "UPDATE subscriptions SET ended_at = now() WHERE id = {}",
                ended.id
            ),
            format!(
                "UPDATE clients SET deleted_at = now() WHERE id = {}",
                gone.client
            ),
        ] {
            sqlx::query(&sql).execute(conn.conn()).await.unwrap();
        }
    }
    let stranger = Person {
        user: 999_999,
        ..unlimited
    };
    panel
        .rounds(
            5,
            &[
                (unlimited, THREE_HOMES),
                (expired, &["192.0.2.11", "198.51.100.11", "203.0.113.202"]),
                (ended, &["192.0.2.12", "198.51.100.12", "203.0.113.203"]),
                (gone, &["192.0.2.13", "198.51.100.13", "203.0.113.204"]),
                (stranger, &["192.0.2.14", "198.51.100.14", "203.0.113.205"]),
            ],
        )
        .await;
    assert!(panel.listed().await.is_empty());
    assert_eq!(
        panel
            .count(
                "SELECT count(*) FROM client_ips i JOIN subscriptions s ON s.id = i.subscription_id \
                 JOIN clients c ON c.id = s.client_id WHERE s.ended_at IS NOT NULL OR c.deleted_at IS NOT NULL"
            )
            .await,
        0
    );
    panel.done().await;
}

#[tokio::test]
async fn две_страны_одновременно_сверх_лимита_нарушение() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    let within = panel.paid(2).await;
    let abroad: &[&str] = &["192.0.2.10", "203.0.113.10"];
    panel
        .rounds(
            3,
            &[(person, abroad), (within, &["192.0.2.20", "203.0.113.20"])],
        )
        .await;
    let listed = panel.listed().await;
    assert_eq!(listed, [(person.id, 84)]);
    let case = panel.get("/cases").await["items"][0].clone();
    let countries = case["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|reason| reason["kind"] == "countries")
        .unwrap();
    assert_eq!(countries["details"]["countries"], json!(["KZ", "RU"]));
    panel.done().await;
}

#[tokio::test]
async fn без_справочника_сетей_модуль_работает_осторожнее() {
    let Some(panel) = panel().await else { return };
    panel.core.book.store(false, Ordering::SeqCst);
    let person = panel.paid(1).await;
    panel.rounds(4, &[(person, TWO_HOMES)]).await;
    assert!(panel.listed().await.is_empty());
    panel
        .rounds(
            4,
            &[(
                person,
                &["192.0.2.10", "198.51.100.10", "203.0.113.10", "2001:db8::1"],
            )],
        )
        .await;
    assert_eq!(
        panel
            .count("SELECT max(score)::bigint FROM antishare_cases")
            .await,
        45
    );
    let state = panel.get("/summary").await;
    assert_eq!(state["networks"]["ready"], false);
    let details = panel.get(&format!("/cases/{}", person.id)).await;
    assert_eq!(details["networks_ready"], false);
    panel.done().await;
}

fn device(person: Person, hwid: &str) -> RemnaDevice {
    RemnaDevice {
        user: person.user,
        hwid: hwid.to_string(),
        platform: Some("Android".into()),
        model: Some("Xiaomi 14".into()),
    }
}

#[tokio::test]
async fn одно_устройство_у_нескольких_клиентов() {
    let Some(panel) = panel().await else { return };
    let owner = client(&panel.db.store).await;
    let own = panel.own(owner, "paid", Some(1)).await;
    let same = panel.own(owner, "trial", Some(1)).await;
    let mut people = Vec::new();
    for _ in 0..3 {
        people.push(panel.paid(1).await);
    }
    let lonely = panel.paid(1).await;
    *panel.core.devices.lock().unwrap() = Ok(vec![
        device(own, "aaaa-1111-own-device"),
        device(same, "aaaa-1111-own-device"),
        device(people[0], "bbbb-2222-shared-device"),
        device(people[1], "bbbb-2222-shared-device"),
        device(people[2], "  bbbb-2222-shared-device "),
        device(lonely, "cccc-3333-only-mine"),
        device(lonely, "short"),
        device(own, "short"),
        device(lonely, "0000000000000000"),
        device(own, "0000000000000000"),
    ]);
    panel.task(DEVICES_TASK).await;
    assert_eq!(panel.core.asked.lock().unwrap().devices, 5);
    let mut listed = panel.listed().await;
    listed.sort_unstable();
    let mut expected: Vec<(i64, i64)> = people.iter().map(|p| (p.id, 70)).collect();
    expected.sort_unstable();
    assert_eq!(listed, expected);
    let details = panel.get(&format!("/cases/{}", people[0].id)).await;
    assert_eq!(
        details["reasons"][0]["text"],
        "Устройство Xiaomi 14 есть ещё у 2 клиентов"
    );
    let owners = details["devices"][0]["owners"].as_array().unwrap();
    assert_eq!(details["devices"][0]["name"], "Xiaomi 14");
    assert_eq!(owners.len(), 2);
    assert!(
        panel
            .count("SELECT count(*) FROM antishare_devices WHERE device LIKE '%bbbb%'")
            .await
            == 0
    );
    panel.later(60);
    panel.task(DEVICES_TASK).await;
    assert_eq!(panel.core.asked.lock().unwrap().devices, 5);
    *panel.core.devices.lock().unwrap() = Err("Эта Remnawave не отдаёт список устройств".into());
    panel.later(6 * 60);
    panel.task(DEVICES_TASK).await;
    let state = panel.get("/summary").await;
    assert_eq!(
        state["devices_problem"],
        "Эта Remnawave не отдаёт список устройств"
    );
    assert_eq!(panel.listed().await.len(), 3);
    panel.done().await;
}

#[tokio::test]
async fn улики_показывают_сети_адреса_и_время() {
    let Some(panel) = panel().await else { return };
    {
        let mut conn = panel.db.store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO remna_node_states (node_uuid, name, state, since, seen_at) \
             VALUES ($1, 'Амстердам', 'online', now(), now())",
        )
        .bind(node(1))
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let person = panel.paid(2).await;
    panel.rounds(2, &[(person, &["192.0.2.10"])]).await;
    let many: &[&str] = &[
        "192.0.2.10",
        "198.51.100.10",
        "203.0.113.10",
        "203.0.113.200",
        "198.51.100.140",
        "203.0.113.130",
    ];
    panel.rounds(4, &[(person, many)]).await;
    let details = panel.get(&format!("/cases/{}?hours=24", person.id)).await;
    assert_eq!(details["subscription_id"], person.id);
    assert_eq!(details["keep_days"], 14);
    let evidence = &details["evidence"];
    let lanes = evidence["lanes"].as_array().unwrap();
    let names: Vec<(&str, bool)> = lanes
        .iter()
        .map(|lane| {
            (
                lane["name"].as_str().unwrap(),
                lane["counted"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(names.len(), 6);
    let mut counted: Vec<&str> = names.iter().filter(|(_, c)| *c).map(|(n, _)| *n).collect();
    counted.sort_unstable();
    assert_eq!(counted, ["Билайн", "Дом.ру", "Казахтелеком", "Ростелеком"]);
    assert!(names.iter().rev().take(2).all(|(_, counted)| !counted));
    let hot = evidence["hot"].as_array().unwrap();
    assert!(!hot.is_empty());
    assert!(hot.iter().any(|h| h["kind"] == "networks"));
    let addresses = evidence["addresses"].as_array().unwrap();
    assert_eq!(addresses.len(), 6);
    let first = &addresses[0];
    assert_eq!(first["counted"], true);
    assert_eq!(first["now"], true);
    assert_eq!(first["nodes"], json!(["Амстердам"]));
    let last: Vec<&str> = addresses
        .iter()
        .filter(|a| a["counted"] == false)
        .map(|a| a["mark"].as_str().unwrap())
        .collect();
    assert_eq!(last.len(), 2);
    assert!(last.contains(&"mobile") && last.contains(&"cdn"));
    panel.rounds(3, &[]).await;
    let details = panel.get(&format!("/cases/{}", person.id)).await;
    let addresses = details["evidence"]["addresses"].as_array().unwrap();
    assert!(addresses.iter().all(|a| a["now"] == false));
    let (status, _) = panel.ask("GET", "/cases/999999", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    panel.done().await;
}

#[tokio::test]
async fn решения_оператора_меняют_список() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    let case = format!("/cases/{}", person.id);
    assert_eq!(
        panel
            .post(
                &format!("{case}/warn"),
                json!({ "text": "Проверьте доступ" })
            )
            .await,
        StatusCode::OK
    );
    assert_eq!(
        panel.core.asked.lock().unwrap().messages,
        [(person.client.0, "Проверьте доступ".to_string())]
    );
    assert!(panel.listed().await.is_empty());
    let done = panel.get("/cases?state=done").await;
    assert_eq!(done["items"][0]["decision"], "warned");
    assert!(done["items"][0]["warned_at"].is_string());

    panel.rounds(24, &[(person, THREE_HOMES)]).await;
    assert!(panel.listed().await.is_empty());
    panel.later(24 * 60);
    panel.rounds(4, &[(person, THREE_HOMES)]).await;
    assert_eq!(panel.listed().await.len(), 1);

    assert_eq!(
        panel.post(&format!("{case}/drop"), json!({})).await,
        StatusCode::OK
    );
    assert_eq!(panel.core.asked.lock().unwrap().dropped, [person.id]);
    let shown = panel.get("/cases").await;
    assert!(shown["items"][0]["dropped_at"].is_string());

    let (status, body) = panel
        .ask(
            "POST",
            &format!("{case}/dismiss"),
            Some(json!({ "days": 365 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "antishare.days");
    assert_eq!(
        panel
            .post(&format!("{case}/dismiss"), json!({ "days": 7 }))
            .await,
        StatusCode::OK
    );
    panel.rounds(12, &[(person, THREE_HOMES)]).await;
    assert!(panel.listed().await.is_empty());
    assert_eq!(
        panel.post(&format!("{case}/reopen"), json!({})).await,
        StatusCode::OK
    );
    assert_eq!(panel.listed().await.len(), 1);

    panel
        .post(&format!("{case}/dismiss"), json!({ "days": 7 }))
        .await;
    panel.later(7 * 24 * 60 + 60);
    panel.rounds(2, &[(person, THREE_HOMES)]).await;
    assert!(panel.listed().await.is_empty());
    panel.rounds(2, &[(person, THREE_HOMES)]).await;
    assert_eq!(panel.listed().await, [(person.id, 65)]);

    let actions =
        "SELECT count(*) FROM audit_log WHERE entity_kind = 'client' AND action LIKE 'antishare.%'";
    assert_eq!(panel.count(actions).await, 4);
    panel.done().await;
}

#[tokio::test]
async fn неудачное_письмо_и_сброс_ничего_не_меняют() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    panel.core.mute.store(true, Ordering::SeqCst);
    let case = format!("/cases/{}", person.id);
    let (status, body) = panel
        .ask(
            "POST",
            &format!("{case}/warn"),
            Some(json!({ "text": "Привет" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["message"], "клиент не запускал бота");
    let (status, body) = panel.ask("POST", &format!("{case}/drop"), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["message"], "Remnawave недоступна");
    assert_eq!(panel.listed().await.len(), 1);
    let shown = panel.get("/cases").await;
    assert_eq!(shown["items"][0]["dropped_at"], Value::Null);
    assert_eq!(panel.count("SELECT count(*) FROM audit_log").await, 0);
    panel.done().await;
}

#[tokio::test]
async fn клиента_можно_больше_не_проверять() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    let body = json!({ "client_id": person.client.0 });
    assert_eq!(panel.post("/skips", body.clone()).await, StatusCode::OK);
    assert_eq!(panel.post("/skips", body).await, StatusCode::OK);
    assert!(panel.listed().await.is_empty());
    let skips = panel.get("/skips").await;
    assert_eq!(skips.as_array().unwrap().len(), 1);
    assert_eq!(skips[0]["client_id"], person.client.0);
    assert_eq!(panel.get("/summary").await["skipped"], 1);
    let shown = panel.get(&format!("/clients/{}", person.client)).await;
    assert_eq!(
        shown,
        json!({ "skipped": true, "cases": [], "suspended": [] })
    );
    panel.rounds(6, &[(person, THREE_HOMES)]).await;
    assert!(panel.listed().await.is_empty());
    let (status, _) = panel
        .ask("DELETE", &format!("/skips/{}", person.client), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(panel.listed().await.len(), 1);
    assert!(panel.get("/skips").await.as_array().unwrap().is_empty());
    let (status, _) = panel
        .ask("POST", "/skips", Some(json!({ "client_id": 999_999 })))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let journal = "SELECT count(*) FROM audit_log WHERE action IN ('antishare.skipped', 'antishare.unskipped')";
    assert_eq!(panel.count(journal).await, 2);
    panel.done().await;
}

#[tokio::test]
async fn поддержке_и_ключам_api_раздел_не_отвечает() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    let reads = [
        "/summary".to_string(),
        "/preview".into(),
        "/cases".into(),
        "/cases?state=done".into(),
        format!("/cases/{}", person.id),
        format!("/clients/{}", person.client),
        "/skips".into(),
        "/measures".into(),
        "/geography".into(),
        "/geography?period=day".into(),
    ];
    let measures = json!({
        "score": 80, "warn": true, "drop": true, "suspend": true, "hours": 24,
        "pause_hours": 24, "spare_paying": false, "hourly": 20, "confirmed": true,
    });
    let writes = [
        ("PUT", "/measures".into(), measures.clone()),
        ("POST", "/measures/resume".into(), json!({})),
        ("POST", "/measures/1/lift".into(), json!({})),
        (
            "POST",
            format!("/cases/{}/warn", person.id),
            json!({ "text": "Привет" }),
        ),
        ("POST", format!("/cases/{}/drop", person.id), json!({})),
        (
            "POST",
            format!("/cases/{}/dismiss", person.id),
            json!({ "days": 7 }),
        ),
        ("POST", format!("/cases/{}/reopen", person.id), json!({})),
        (
            "POST",
            "/skips".into(),
            json!({ "client_id": person.client.0 }),
        ),
        ("DELETE", format!("/skips/{}", person.client), json!({})),
    ];
    let support = principal(panel.admin, AdminRole::Support);
    let viewer = principal(panel.admin, AdminRole::ReadOnly);
    let key = AdminPrincipal {
        permissions: vec![
            Permission::Modules,
            Permission::ClientsRead,
            Permission::ClientsWrite,
        ],
        api_key: Some(1),
        ..principal(panel.admin, AdminRole::Owner)
    };
    let modules_only = AdminPrincipal {
        permissions: vec![Permission::Modules, Permission::ClientsWrite],
        ..principal(panel.admin, AdminRole::Custom)
    };
    let watcher = AdminPrincipal {
        permissions: vec![Permission::Modules, Permission::ClientsRead],
        ..principal(panel.admin, AdminRole::Custom)
    };
    for who in [&support, &viewer, &key, &modules_only] {
        for uri in &reads {
            let (status, body) = panel.ask_as(who.clone(), "GET", uri, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{:?} {uri}", who.role);
            assert!(!body.to_string().contains("192.0.2."));
        }
    }
    for uri in &reads {
        let (status, _) = panel.ask_as(watcher.clone(), "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
    }
    for (who, expected) in [
        (&support, StatusCode::FORBIDDEN),
        (&viewer, StatusCode::FORBIDDEN),
        (&key, StatusCode::FORBIDDEN),
        (&modules_only, StatusCode::FORBIDDEN),
        (&watcher, StatusCode::OK),
    ] {
        let (status, _) = panel
            .ask_as(
                who.clone(),
                "POST",
                "/measures/preview",
                Some(measures.clone()),
            )
            .await;
        assert_eq!(status, expected, "{:?}", who.role);
    }
    for who in [&support, &key, &modules_only, &watcher, &viewer] {
        for (method, uri, body) in &writes {
            let (status, _) = panel
                .ask_as(who.clone(), method, uri, Some(body.clone()))
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{:?} {uri}", who.role);
        }
    }
    {
        let asked = panel.core.asked.lock().unwrap();
        assert!(asked.messages.is_empty() && asked.dropped.is_empty());
    }
    assert_eq!(panel.get("/measures").await["warn"], false);
    assert_eq!(panel.listed().await.len(), 1);
    panel.done().await;
}

#[tokio::test]
async fn адреса_видны_только_в_уликах() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    let case = format!("/cases/{}", person.id);
    panel
        .post(&format!("{case}/dismiss"), json!({ "days": 7 }))
        .await;
    panel.post(&format!("{case}/reopen"), json!({})).await;
    panel
        .post(&format!("{case}/warn"), json!({ "text": "Проверьте" }))
        .await;
    panel.post(&format!("{case}/reopen"), json!({})).await;
    let hides = |text: String| {
        ["192.0.2.", "198.51.100.", "203.0.113."]
            .iter()
            .all(|part| !text.contains(part))
    };
    for uri in [
        "/summary".to_string(),
        "/cases".into(),
        "/preview".into(),
        "/skips".into(),
        "/geography".into(),
        format!("/clients/{}", person.client),
    ] {
        assert!(hides(panel.get(&uri).await.to_string()), "{uri}");
    }
    assert!(!hides(panel.get(&case).await.to_string()));
    let mut conn = panel.db.store.conn().await.unwrap();
    for sql in [
        "SELECT COALESCE(string_agg(a::text, ' '), '') FROM audit_log a",
        "SELECT COALESCE(string_agg(e::text, ' '), '') FROM domain_events e",
        "SELECT COALESCE(string_agg(j::text, ' '), '') FROM jobs j",
        "SELECT COALESCE(string_agg(c::text, ' '), '') FROM antishare_cases c",
        "SELECT COALESCE(string_agg(e::text, ' '), '') FROM antishare_episodes e",
        "SELECT COALESCE(string_agg(w::text, ' '), '') FROM antishare_watch w",
        "SELECT COALESCE(string_agg(s::text, ' '), '') FROM antishare_state s",
    ] {
        let text: String = sqlx::query_scalar(sql)
            .fetch_one(conn.conn())
            .await
            .unwrap();
        assert!(hides(text), "{sql}");
    }
    let notices = take_notices(&mut conn, true, 50, panel.now())
        .await
        .unwrap();
    assert!(hides(format!("{notices:?}")));
    drop(conn);
    panel.done().await;
}

#[tokio::test]
async fn уведомление_готовится_один_раз_и_только_о_новых() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    let take = async |send: bool| {
        let mut conn = panel.db.store.conn().await.unwrap();
        take_notices(&mut conn, send, 50, panel.now())
            .await
            .unwrap()
    };
    let first = take(true).await;
    assert_eq!(
        first,
        [Notice {
            subscription_id: person.id,
            client_id: person.client.0,
            score: 65,
            reason: Some("3 сети одновременно, а устройство в тарифе одно".into()),
            measure: None,
            until: None,
        }]
    );
    assert!(take(true).await.is_empty());
    panel.rounds(6, &[(person, THREE_HOMES)]).await;
    assert!(take(true).await.is_empty());

    let second = panel.paid(1).await;
    panel.rounds(3, &[(second, THREE_HOMES)]).await;
    assert!(take(false).await.is_empty());
    assert!(take(true).await.is_empty());
    assert_eq!(panel.listed().await.len(), 2);
    panel.done().await;
}

#[tokio::test]
async fn старая_и_упавшая_remnawave_объясняются_и_ничего_не_ломают() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    panel.later(5);
    *panel.core.live.lock().unwrap() = Ok(LiveIps {
        nodes: 3,
        silent: vec![node(1), node(2), node(3)],
        found: Vec::new(),
        problem: Some("Эта Remnawave не умеет отдавать адреса клиентов".into()),
    });
    panel.task(ROUND_TASK).await;
    let state = panel.get("/summary").await;
    assert_eq!(
        state["problem"],
        "Эта Remnawave не умеет отдавать адреса клиентов"
    );
    assert_eq!((&state["nodes"], &state["silent"]), (&json!(3), &json!(3)));
    let checked = state["checked_at"].clone();
    panel.later(5);
    *panel.core.live.lock().unwrap() = Err("Remnawave недоступна".into());
    panel.task(ROUND_TASK).await;
    let state = panel.get("/summary").await;
    assert_eq!(state["problem"], "Remnawave недоступна");
    assert_eq!(state["checked_at"], checked);
    assert_eq!(panel.listed().await.len(), 1);
    panel.rounds(1, &[(person, &["192.0.2.10"])]).await;
    assert_eq!(panel.get("/summary").await["problem"], Value::Null);
    panel.done().await;
}

#[tokio::test]
async fn старое_удаляется_само_и_при_выключенном_модуле() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    let calm = panel.paid(3).await;
    panel
        .rounds(3, &[(person, THREE_HOMES), (calm, TWO_HOMES)])
        .await;
    let ips = "SELECT count(*) FROM client_ips";
    let seen = "SELECT count(*) FROM antishare_seen";
    assert_eq!(panel.count(ips).await, 5);
    assert_eq!(panel.count(seen).await, 3);
    panel.task(PRUNE_TASK).await;
    assert_eq!((panel.count(ips).await, panel.count(seen).await), (5, 3));
    panel.core.enabled.store(false, Ordering::SeqCst);
    panel.later(13 * 24 * 60);
    panel.task(PRUNE_TASK).await;
    assert_eq!((panel.count(ips).await, panel.count(seen).await), (5, 3));
    panel.later(25 * 60);
    panel.task(PRUNE_TASK).await;
    assert_eq!((panel.count(ips).await, panel.count(seen).await), (0, 0));
    assert_eq!(panel.count("SELECT count(*) FROM antishare_cases").await, 1);
    panel.later(17 * 24 * 60);
    panel.task(PRUNE_TASK).await;
    for table in ["antishare_cases", "antishare_episodes", "antishare_watch"] {
        let sql = format!("SELECT count(*) FROM {table}");
        assert_eq!(panel.count(&sql).await, 0, "{table}");
    }
    assert_eq!(panel.core.asked.lock().unwrap().live, 3);
    panel.done().await;
}

#[tokio::test]
async fn короткий_срок_хранения_стирает_лишнее() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    panel.config(json!({ "keep_days": 1 }));
    panel.later(25 * 60);
    panel.task(PRUNE_TASK).await;
    assert_eq!(panel.count("SELECT count(*) FROM client_ips").await, 0);
    assert_eq!(panel.count("SELECT count(*) FROM antishare_seen").await, 0);
    let details = panel.get(&format!("/cases/{}?hours=336", person.id)).await;
    assert_eq!(details["keep_days"], 1);
    assert_eq!(details["evidence"]["addresses"], json!([]));
    assert_eq!(panel.listed().await.len(), 1);
    panel.done().await;
}

#[tokio::test]
async fn вместе_с_клиентом_удаляется_всё_про_него() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    let other = panel.paid(1).await;
    *panel.core.devices.lock().unwrap() = Ok(vec![
        device(person, "bbbb-2222-shared-device"),
        device(other, "bbbb-2222-shared-device"),
    ]);
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    panel.task(DEVICES_TASK).await;
    panel
        .post("/skips", json!({ "client_id": person.client.0 }))
        .await;
    {
        let mut conn = panel.db.store.conn().await.unwrap();
        sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
            .bind(person.client.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO antishare_measures (step, subscription_id, score, created_at) \
             VALUES ('warn', $1, 85, now())",
        )
        .bind(person.id)
        .execute(conn.conn())
        .await
        .unwrap();
        assert!(panel.listed().await.is_empty());
        conn.clients().purge(&[person.client]).await.unwrap();
    }
    for table in [
        "client_ips",
        "antishare_seen",
        "antishare_cases",
        "antishare_episodes",
        "antishare_watch",
        "antishare_devices",
        "antishare_measures",
    ] {
        let sql = format!(
            "SELECT count(*) FROM {table} WHERE subscription_id = {}",
            person.id
        );
        assert_eq!(panel.count(&sql).await, 0, "{table}");
    }
    assert_eq!(panel.count("SELECT count(*) FROM antishare_skips").await, 0);
    panel.rounds(3, &[(person, THREE_HOMES)]).await;
    assert_eq!(panel.count("SELECT count(*) FROM client_ips").await, 0);
    panel.done().await;
}

#[tokio::test]
async fn предпросмотр_считает_клиентов_и_платящих_на_каждом_пороге() {
    let Some(panel) = panel().await else { return };
    let strong = panel.paid(1).await;
    let weak = panel.paid(2).await;
    let owner = client(&panel.db.store).await;
    let trial = panel.own(owner, "trial", Some(1)).await;
    panel
        .rounds(
            3,
            &[
                (strong, THREE_HOMES),
                (weak, &["192.0.2.20", "198.51.100.20", "203.0.113.220"]),
                (trial, &["192.0.2.30", "198.51.100.30", "203.0.113.230"]),
            ],
        )
        .await;
    let preview = panel.get("/preview").await;
    assert!(preview["since"].is_string());
    let at = |part: &str, threshold: i64| {
        let found = preview[part]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["threshold"] == threshold)
            .unwrap()
            .clone();
        (
            found["clients"].as_i64().unwrap(),
            found["paying"].as_i64().unwrap(),
        )
    };
    for part in ["week", "month"] {
        assert_eq!(preview[part].as_array().unwrap().len(), 13);
        assert_eq!(at(part, 20), (3, 2));
        assert_eq!(at(part, 45), (3, 2));
        assert_eq!(at(part, 50), (2, 1));
        assert_eq!(at(part, 65), (2, 1));
        assert_eq!(at(part, 70), (0, 0));
    }
    panel.config(json!({ "threshold": 45 }));
    assert_eq!(panel.listed().await.len(), 3);
    panel.config(json!({ "threshold": 80 }));
    assert!(panel.listed().await.is_empty());
    panel.later(8 * 24 * 60);
    let preview = panel.get("/preview").await;
    assert_eq!(preview["week"][0]["clients"], 0);
    assert_eq!(preview["month"][0]["clients"], 3);
    panel.done().await;
}

#[tokio::test]
async fn список_читается_страницами() {
    let Some(panel) = panel().await else { return };
    let mut people = Vec::new();
    for _ in 0..routes::PAGE + 3 {
        people.push(panel.paid(1).await);
    }
    let seen: Vec<(Person, Vec<String>)> = people
        .iter()
        .enumerate()
        .map(|(n, person)| {
            (
                *person,
                vec![format!("192.0.2.{n}"), format!("198.51.100.{n}")],
            )
        })
        .collect();
    let refs: Vec<(Person, Vec<&str>)> = seen
        .iter()
        .map(|(p, ips)| (*p, ips.iter().map(String::as_str).collect()))
        .collect();
    let list: Vec<(Person, &[&str])> = refs.iter().map(|(p, ips)| (*p, ips.as_slice())).collect();
    panel.config(json!({ "threshold": 45 }));
    panel.rounds(3, &list).await;
    let first = panel.get("/cases").await;
    assert_eq!(
        first["items"].as_array().unwrap().len() as i64,
        routes::PAGE
    );
    let next = first["next"].as_i64().unwrap();
    let second = panel.get(&format!("/cases?after={next}")).await;
    assert_eq!(second["items"].as_array().unwrap().len(), 3);
    assert_eq!(second["next"], Value::Null);
    assert_eq!(panel.get("/summary").await["open"], routes::PAGE + 3);
    panel.done().await;
}

fn named(list: &Value) -> Vec<(String, u64)> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let name = item.get("code").or_else(|| item.get("name")).unwrap();
            (
                name.as_str().unwrap().to_string(),
                item["clients"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn география_считает_клиентов_по_странам_и_операторам() {
    let Some(panel) = panel().await else { return };
    let empty = panel.get("/geography").await;
    assert_eq!(empty["clients"], 0);
    assert_eq!(empty["since"], Value::Null);
    assert_eq!(
        (&empty["ready"], &empty["keep_days"]),
        (&json!(true), &json!(14))
    );

    let person = panel.paid(1).await;
    let twin = panel.own(person.client, "trial", Some(1)).await;
    let abroad = panel.paid(1).await;
    let hidden = panel.paid(1).await;
    let bridge = panel.paid(1).await;
    panel.config(json!({ "own_networks": "198.51.100.64/27" }));
    panel
        .rounds(
            1,
            &[
                (person, &["192.0.2.10", "198.51.100.140"]),
                (twin, &["192.0.2.11"]),
                (abroad, &["203.0.113.5"]),
                (hidden, &["203.0.113.70", "203.0.113.130"]),
            ],
        )
        .await;
    panel.config(json!({}));
    panel.rounds(1, &[(bridge, &["198.51.100.70"])]).await;
    panel.config(json!({ "own_networks": "198.51.100.64/27" }));

    let found = panel.get("/geography?period=day").await;
    assert_eq!(found["clients"], 3);
    assert_eq!((&found["hosted"], &found["lost"]), (&json!(1), &json!(0)));
    let pairs = |items: &[(&str, u64)]| -> Vec<(String, u64)> {
        items
            .iter()
            .map(|(name, n)| (name.to_string(), *n))
            .collect()
    };
    assert_eq!(named(&found["countries"]), pairs(&[("KZ", 1), ("RU", 1)]));
    assert_eq!(
        named(&found["operators"]),
        pairs(&[("Казахтелеком", 1), ("МТС", 1), ("Ростелеком", 1)])
    );
    assert_eq!(
        found["operators"][1],
        json!({ "name": "МТС", "country": "RU", "kind": "mobile", "clients": 1 })
    );
    assert_eq!(
        named(&found["hosts"]),
        pairs(&[("Cloudflare", 1), ("Hetzner", 1)])
    );
    assert!(found["since"].is_string());
    for uri in ["/geography", "/geography?period=all"] {
        assert_eq!(panel.get(uri).await["clients"], 3, "{uri}");
    }
    let (status, _) = panel.ask("GET", "/geography?period=year", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    panel.done().await;
}

#[tokio::test]
async fn география_пересчитывается_не_чаще_раза_в_минуту() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    let other = panel.paid(1).await;
    let clients = async || panel.get("/geography").await["clients"].as_u64().unwrap();
    panel.rounds(1, &[(person, &["192.0.2.10"])]).await;
    assert_eq!(clients().await, 1);
    {
        let mut conn = panel.db.store.conn().await.unwrap();
        conn.client_ips()
            .record(
                &[sn_store::SeenIp {
                    subscription_id: SubscriptionId(other.id),
                    ip: ip("192.0.2.20"),
                    node: node(1),
                    at: panel.now(),
                }],
                panel.now() - chrono::Duration::days(14),
            )
            .await
            .unwrap();
    }
    assert_eq!(clients().await, 1);
    panel.later(1);
    assert_eq!(clients().await, 2);

    panel.config(json!({ "own_networks": "192.0.2.20" }));
    assert_eq!(clients().await, 1);
    panel.config(json!({}));
    assert_eq!(clients().await, 2);

    panel.later(60 * 24 * 3);
    assert_eq!(panel.get("/geography?period=day").await["clients"], 0);
    assert_eq!(clients().await, 2);
    panel.config(json!({ "keep_days": 2 }));
    assert_eq!(panel.get("/geography?period=all").await["clients"], 0);
    panel.done().await;
}

#[tokio::test]
async fn без_справочника_сетей_география_это_объясняет() {
    let Some(panel) = panel().await else { return };
    let person = panel.paid(1).await;
    panel.rounds(1, &[(person, &["192.0.2.10"])]).await;
    panel.core.book.store(false, Ordering::SeqCst);
    let found = panel.get("/geography").await;
    assert_eq!(found["ready"], false);
    assert_eq!((&found["clients"], &found["lost"]), (&json!(1), &json!(1)));
    assert_eq!(found["countries"], json!([]));
    assert_eq!(found["operators"], json!([]));
    panel.done().await;
}
