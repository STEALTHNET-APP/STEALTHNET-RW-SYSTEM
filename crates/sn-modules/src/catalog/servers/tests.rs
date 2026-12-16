use super::store::{KEEP_HOURS, SERVERS_MAX};
use super::*;
use crate::catalog::web::ClientAddr;
use crate::context::{BalanceChange, CoreApi, NodeOnline, Notification, RateLimit, ReachNode};
use crate::ip_networks::{IpBookState, IpNetwork};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{Duration as Span, TimeZone};
use serde_json::{Value, json};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::{Currency, Money};
use sn_domain::settings::CoreSettings;
use sn_store::testing::TestDb;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use tower::ServiceExt;
use uuid::Uuid;

mod quality;

const PANEL: &str = "https://panel.example.com";
const FROM: &str = "203.0.113.7";

struct Dir(PathBuf);

impl Dir {
    fn new(files: &[(&str, &[u8])]) -> Self {
        let path = std::env::temp_dir().join(format!("sn-agent-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        for (name, bytes) in files {
            std::fs::write(path.join(name), bytes).unwrap();
        }
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ServersCore {
    now: Mutex<DateTime<Utc>>,
    config: Mutex<ModuleConfig>,
    address: Mutex<Option<String>>,
    dir: Mutex<Option<PathBuf>>,
    nodes: Vec<NodeOnline>,
    reach: Mutex<Vec<ReachNode>>,
    book: Mutex<bool>,
    calls: Mutex<Vec<&'static str>>,
    hits: Mutex<HashMap<(&'static str, String), u32>>,
}

impl ServersCore {
    fn pass(&self, span: Span) {
        *self.now.lock().unwrap() += span;
        self.hits.lock().unwrap().clear();
    }
}

#[async_trait]
impl CoreApi for ServersCore {
    async fn change_balance(&self, _change: BalanceChange) -> Result<Money, ModuleError> {
        Err(ModuleError::NotImplemented("change_balance"))
    }

    async fn add_days(
        &self,
        _id: SubscriptionId,
        _days: u32,
        _reason: &str,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("add_days"))
    }

    async fn notify(
        &self,
        _client_id: ClientId,
        _notification: Notification,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("notify"))
    }

    async fn enqueue(&self, _job: JobPayload) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("enqueue"))
    }

    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }

    async fn within_rate_limit(&self, limit: RateLimit, key: &str) -> Result<bool, ModuleError> {
        let mut hits = self.hits.lock().unwrap();
        let seen = hits.entry((limit.scope, key.to_string())).or_default();
        *seen += 1;
        Ok(*seen <= limit.limit)
    }

    async fn nodes_online(&self) -> Result<Vec<NodeOnline>, ModuleError> {
        Ok(self.nodes.clone())
    }

    async fn reach_nodes(&self) -> Result<Vec<ReachNode>, ModuleError> {
        self.calls.lock().unwrap().push("reach_nodes");
        Ok(self.reach.lock().unwrap().clone())
    }

    async fn ip_networks(&self, ips: &[IpAddr]) -> Result<Vec<IpNetwork>, ModuleError> {
        let ready = *self.book.lock().unwrap();
        Ok(ips
            .iter()
            .map(|ip| quality::network(*ip).filter(|_| ready).unwrap_or_default())
            .collect())
    }

    async fn ip_book(&self) -> Result<IpBookState, ModuleError> {
        Ok(IpBookState {
            ready: *self.book.lock().unwrap(),
            ..IpBookState::default()
        })
    }

    async fn refresh_ip_book(&self) -> Result<IpBookState, ModuleError> {
        self.calls.lock().unwrap().push("refresh_ip_book");
        self.ip_book().await
    }

    fn module_config(&self, _module: ModuleId) -> ModuleConfig {
        self.config.lock().unwrap().clone()
    }

    fn core_settings(&self) -> Arc<CoreSettings> {
        Arc::new(CoreSettings {
            public_url: self.address.lock().unwrap().clone(),
            ..CoreSettings::default()
        })
    }

    fn agent_dir(&self) -> Option<PathBuf> {
        self.dir.lock().unwrap().clone()
    }
}

struct Bench {
    db: TestDb,
    core: Arc<ServersCore>,
    module: ServersModule,
    admin: Router,
    public: Router,
    boss: AdminPrincipal,
    _dir: Dir,
}

fn start() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
}

fn node(name: &str) -> NodeOnline {
    NodeOnline {
        uuid: Uuid::new_v4(),
        name: name.to_string(),
        online: 0,
        connected: true,
    }
}

async fn bench() -> Option<Bench> {
    let db = sn_store::testing::test_store().await?;
    let dir = Dir::new(&[
        ("x86_64", b"intel".as_slice()),
        ("aarch64", b"arm".as_slice()),
    ]);
    let core = Arc::new(ServersCore {
        now: Mutex::new(start()),
        config: Mutex::new(ModuleConfig::default()),
        address: Mutex::new(Some(format!("{PANEL}/"))),
        dir: Mutex::new(Some(dir.0.clone())),
        nodes: vec![node("Германия"), node("Финляндия")],
        reach: Mutex::default(),
        book: Mutex::new(true),
        calls: Mutex::default(),
        hits: Mutex::default(),
    });
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    };
    let module = ServersModule::default();
    let boss = {
        let mut conn = db.store.conn().await.unwrap();
        let id = conn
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
        principal(id, AdminRole::Owner, Vec::new())
    };
    Some(Bench {
        admin: module.admin_routes(ctx.clone()).unwrap(),
        public: module.public_routes(ctx).unwrap(),
        module,
        boss,
        db,
        core,
        _dir: dir,
    })
}

fn principal(admin_id: AdminId, role: AdminRole, permissions: Vec<Permission>) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role,
        permissions,
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

impl Bench {
    fn ctx(&self) -> ModuleContext {
        ModuleContext {
            store: self.db.store.clone(),
            core: self.core.clone(),
            currency: Currency::Rub,
        }
    }

    async fn ask(
        &self,
        method: &str,
        uri: &str,
        body: Value,
        who: &AdminPrincipal,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .extension(who.clone());
        let body = if method == "GET" {
            Body::empty()
        } else {
            request = request.header("content-type", "application/json");
            Body::from(body.to_string())
        };
        let (status, text) = send(&self.admin, request.body(body).unwrap()).await;
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn boss(&self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
        self.ask(method, uri, body, &self.boss).await
    }

    async fn ok(&self, method: &str, uri: &str, body: Value) -> Value {
        let (status, value) = self.boss(method, uri, body).await;
        assert_eq!(status, StatusCode::OK, "{method} {uri}: {value}");
        value
    }

    async fn get(&self, uri: &str) -> (StatusCode, String) {
        send(&self.public, Request::get(uri).body(Body::empty()).unwrap()).await
    }

    async fn enroll(&self, code: &str) -> (StatusCode, String) {
        let address: IpAddr = FROM.parse().unwrap();
        send(
            &self.public,
            Request::post("/enroll")
                .extension(ClientAddr(Some(address)))
                .body(Body::from(code.to_string()))
                .unwrap(),
        )
        .await
    }

    async fn report(&self, token: &str, body: impl Into<Body>) -> (StatusCode, String) {
        self.post("/report", token, body).await
    }

    async fn post(&self, uri: &str, token: &str, body: impl Into<Body>) -> (StatusCode, String) {
        let address: IpAddr = FROM.parse().unwrap();
        send(
            &self.public,
            Request::post(uri)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .extension(ClientAddr(Some(address)))
                .body(body.into())
                .unwrap(),
        )
        .await
    }

    async fn add(&self, name: &str) -> (i64, String) {
        let install = self.ok("POST", "/add", json!({ "name": name })).await;
        (install["id"].as_i64().unwrap(), code_of(&install))
    }

    async fn joined(&self, name: &str) -> (i64, String) {
        let (id, code) = self.add(name).await;
        let (status, reply) = self.enroll(&code).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        (id, token_of(&reply))
    }

    async fn server(&self, id: i64) -> Value {
        self.ok("GET", "/status", Value::Null).await["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    async fn run(&self, sql: &str) {
        let mut conn = self.db.store.conn().await.unwrap();
        sqlx::query(sql).execute(conn.conn()).await.unwrap();
    }

    async fn texts(&self, sql: &str) -> Vec<String> {
        let mut conn = self.db.store.conn().await.unwrap();
        sqlx::query_scalar(sql)
            .fetch_all(conn.conn())
            .await
            .unwrap()
    }

    async fn number(&self, sql: &str) -> i64 {
        let mut conn = self.db.store.conn().await.unwrap();
        sqlx::query_scalar(sql)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    }

    async fn check(&self) {
        self.module.run_task(&self.ctx(), CHECK_TASK).await.unwrap();
    }

    async fn notices(&self, send: bool) -> Vec<ServerNotice> {
        let mut tx = self.db.store.begin().await.unwrap();
        let found = take_notices(&mut tx, send, self.core.now()).await.unwrap();
        tx.commit().await.unwrap();
        found
    }

    async fn told(&self) -> Vec<(Notice, Kind)> {
        self.notices(true)
            .await
            .into_iter()
            .map(|n| (n.notice, n.kind))
            .collect()
    }

    async fn minute(&self, token: &str, body: Value) {
        self.core.pass(Span::minutes(1));
        let (status, reply) = self.report(token, body.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        self.check().await;
    }

    async fn history(&self, id: i64, packets: i64) {
        let now = self.core.now().to_rfc3339();
        self.run(&format!(
            "INSERT INTO agent_samples (server_id, at, cpu, steal, rx, tx, packets, lost, cookies, queue) \
             SELECT {id}, t, 20, 0, {packets} * 900, {packets} * 900, {packets}, 0, 0, 0 \
             FROM generate_series('{now}'::timestamptz - interval '24 hours', \
                                  '{now}'::timestamptz - interval '1 minute', interval '1 minute') t"
        ))
        .await;
    }
}

fn code_of(install: &Value) -> String {
    let command = install["command"].as_str().unwrap();
    command.rsplit(' ').next().unwrap().to_string()
}

fn token_of(reply: &str) -> String {
    reply
        .lines()
        .find_map(|line| line.strip_prefix("token="))
        .unwrap()
        .to_string()
}

fn calm() -> Value {
    json!({
        "agent": "1.0.0", "os": "Debian GNU/Linux 12", "kernel": "6.1.0-28-amd64", "arch": "x86_64",
        "cores": 2, "uptime": 3600, "seconds": 60, "cpu": 12.5, "cpu_peak": 40.0, "steal": 0.5,
        "mem_used": 1_000_000_000_i64, "mem_total": 4_000_000_000_i64,
        "disk_used": 10_000_000_000_i64, "disk_total": 40_000_000_000_i64,
        "rx": 1_000_000, "tx": 2_000_000, "rx_peak": 5_000_000, "tx_peak": 6_000_000,
        "packets": 900, "packets_peak": 4000, "lost": 0.0, "cookies": 0.0, "queue": 0.0,
        "tcp": 120, "conntrack": 400, "conntrack_max": 262_144
    })
}

fn with(changes: Value) -> Value {
    let mut body = calm();
    for (key, value) in changes.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

#[test]
fn агент_и_панель_понимают_друг_друга() {
    assert_eq!(sn_agent::VERSION, AGENT);
    assert_eq!(
        sn_agent::send::REPORT,
        format!("/api/public/m/{}/report", ModuleId::Servers.as_str())
    );
    let sent = sn_agent::report::Report {
        about: sn_agent::machine::About {
            os: Some("Debian GNU/Linux 12".into()),
            kernel: Some("6.1.0-28-amd64".into()),
            cores: Some(4),
        },
        level: sn_agent::machine::Level {
            uptime: Some(86_400),
            memory: Some(sn_agent::machine::Volume { used: 1, total: 2 }),
            disk: Some(sn_agent::machine::Volume { used: 3, total: 4 }),
            tcp: Some(5),
            conntrack: Some(6),
            conntrack_max: Some(7),
        },
        rates: sn_agent::meter::Rates {
            seconds: 60.0,
            cpu: Some(12.5),
            cpu_peak: Some(50.0),
            steal: Some(1.0),
            rx: 8.0,
            tx: 9.0,
            rx_peak: 10.0,
            tx_peak: 11.0,
            packets: 12.0,
            packets_peak: 13.0,
            lost: 14.0,
            cookies: 15.0,
            queue: 16.0,
        },
    };
    let body = sent.json();
    let read = report::Report::parse(body.as_bytes()).unwrap();
    let mut named: HashSet<&str> = ["agent", "os", "kernel", "arch", "cores", "seconds"].into();
    let numbers: [(&str, Option<f64>, f64); 20] = [
        ("cpu", read.cpu.map(f64::from), 12.5),
        ("cpu_peak", read.cpu_peak.map(f64::from), 50.0),
        ("steal", read.steal.map(f64::from), 1.0),
        ("mem_used", read.mem_used.map(|n| n as f64), 1.0),
        ("mem_total", read.mem_total.map(|n| n as f64), 2.0),
        ("disk_used", read.disk_used.map(|n| n as f64), 3.0),
        ("disk_total", read.disk_total.map(|n| n as f64), 4.0),
        ("tcp", read.tcp.map(|n| n as f64), 5.0),
        ("conntrack", read.conntrack.map(|n| n as f64), 6.0),
        ("conntrack_max", read.conntrack_max.map(|n| n as f64), 7.0),
        ("rx", read.rx.map(|n| n as f64), 8.0),
        ("tx", read.tx.map(|n| n as f64), 9.0),
        ("rx_peak", read.rx_peak.map(|n| n as f64), 10.0),
        ("tx_peak", read.tx_peak.map(|n| n as f64), 11.0),
        ("packets", read.packets.map(|n| n as f64), 12.0),
        ("packets_peak", read.packets_peak.map(|n| n as f64), 13.0),
        ("lost", read.lost.map(f64::from), 14.0),
        ("cookies", read.cookies.map(f64::from), 15.0),
        ("queue", read.queue.map(f64::from), 16.0),
        ("uptime", read.uptime.map(|n| n as f64), 86_400.0),
    ];
    for (key, value, expected) in numbers {
        assert_eq!(value, Some(expected), "{key}");
        named.insert(key);
    }
    assert_eq!(read.system.agent.as_deref(), Some(AGENT));
    assert_eq!(read.system.os.as_deref(), Some("Debian GNU/Linux 12"));
    assert_eq!(read.system.cores, Some(4));
    assert!(read.system.arch.is_some() && read.system.kernel.is_some());
    let keys: Value = serde_json::from_str(&body).unwrap();
    for key in keys.as_object().unwrap().keys() {
        assert!(named.contains(key.as_str()), "панель не знает поле {key}");
    }
}

#[test]
fn старый_и_новый_агент_разбираются_одинаково_спокойно() {
    let old = report::Report::parse(br#"{"cpu": 10, "rx": 5}"#).unwrap();
    assert_eq!(old.cpu, Some(10.0));
    assert_eq!(old.tx, None);
    assert_eq!(old.system, report::System::default());
    let new = report::Report::parse(
        r#"{"agent": "9.0.0", "cpu": 10, "порты": [443, 8443], "quality": {"a": 1}, "steal": "много"}"#
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(new.system.agent.as_deref(), Some("9.0.0"));
    assert_eq!(new.cpu, Some(10.0));
    assert_eq!(new.steal, None);
    assert_eq!(
        report::Report::parse(b"{}"),
        Some(report::Report::default())
    );
    for broken in [
        &b""[..],
        b"[]",
        b"null",
        b"42",
        b"\"a\"",
        b"{\"cpu\":",
        b"\xff\xfe",
    ] {
        assert!(report::Report::parse(broken).is_none());
    }
}

#[test]
fn невозможные_значения_обрезаются() {
    let long = "я".repeat(500);
    let body = json!({
        "os": format!("\u{1b}[31m{long}"), "kernel": "\n\t", "cpu": 900, "steal": -5,
        "rx": 1e300, "cores": -1, "tcp": 1e18, "lost": -3.5, "uptime": 12.9
    });
    let read = report::Report::parse(body.to_string().as_bytes()).unwrap();
    assert_eq!(read.system.os.unwrap().chars().count(), 60);
    assert_eq!(read.system.kernel, None);
    assert_eq!(read.cpu, Some(100.0));
    assert_eq!(read.steal, Some(0.0));
    assert_eq!(read.rx, Some(10_000_000_000_000_000));
    assert_eq!(read.system.cores, Some(0));
    assert_eq!(read.tcp, Some(1_000_000_000_000));
    assert_eq!(read.lost, Some(0.0));
    assert_eq!(read.uptime, Some(12));
}

#[test]
fn команда_установки_проходит_проверку_оболочкой() {
    let mut sums = setup::Sums::new();
    sums.insert("x86_64", "a".repeat(64));
    let script = setup::script(PANEL, &sums);
    assert!(script.contains(&format!("panel='{PANEL}'")));
    assert!(script.contains(&format!("version='{AGENT}'")));
    assert!(script.contains(&format!("sum_x86_64='{}'", "a".repeat(64))));
    assert!(script.contains("sum_aarch64=''"));
    assert!(!script.contains("{{"));
    assert!(script.ends_with("main \"$@\"\n"));
    for text in [script, setup::refusal(true), setup::refusal(false)] {
        let path = Dir::new(&[("install.sh", text.as_bytes())]);
        let checked = std::process::Command::new("sh")
            .arg("-n")
            .arg(path.0.join("install.sh"))
            .output();
        if let Ok(output) = checked {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn служба_агента_без_прав_и_без_портов() {
    let unit = include_str!("install.sh")
        .split("<<'UNIT'\n")
        .nth(1)
        .and_then(|rest| rest.split("\nUNIT\n").next())
        .unwrap();
    for line in [
        "DynamicUser=yes",
        "CapabilityBoundingSet=",
        "AmbientCapabilities=",
        "NoNewPrivileges=yes",
        "ProtectSystem=strict",
        "ProtectHome=yes",
        "PrivateDevices=yes",
        "SocketBindDeny=any",
        "SystemCallFilter=@system-service",
        "MemoryMax=64M",
        "CPUQuota=20%",
        "StandardInput=file:/etc/stealthnet-agent/config",
    ] {
        assert!(unit.lines().any(|l| l == line), "{line}");
    }
    for word in ["User=root", "ReadWritePaths", "docker", "network-online"] {
        assert!(!unit.contains(word), "{word}");
    }
}

#[tokio::test]
async fn сервер_ставится_по_коду_и_присылает_показатели() {
    let Some(b) = bench().await else {
        return;
    };
    let status = b.ok("GET", "/status", Value::Null).await;
    assert_eq!(status["address"], PANEL);
    assert_eq!(status["ready"], true);
    assert_eq!(status["agent"], AGENT);
    assert_eq!(status["limits"]["packets"], 20_000);
    assert_eq!(status["servers"], json!([]));

    let install = b
        .ok("POST", "/add", json!({ "name": "  Панель   и бот " }))
        .await;
    let id = install["id"].as_i64().unwrap();
    let code = code_of(&install);
    assert_eq!(
        install["command"],
        format!("curl -fsSL {PANEL}/api/public/m/servers/install | sh -s -- {code}")
    );
    let server = b.server(id).await;
    assert_eq!(server["name"], "Панель и бот");
    assert_eq!(server["state"], "waiting");
    assert_eq!(server["enrolled"], false);
    assert!(server["code_until"].is_string());
    assert_eq!(server["last"], Value::Null);
    assert_eq!(server["system"], Value::Null);
    assert_eq!(server["line"].as_array().unwrap().len(), 96);

    let (status, reply) = b.enroll(&code.to_lowercase()).await;
    assert_eq!(status, StatusCode::OK);
    let config = sn_agent::config::Config::parse(&reply).unwrap();
    assert_eq!(config.panel, PANEL);
    let server = b.server(id).await;
    assert_eq!(server["state"], "waiting");
    assert_eq!(server["enrolled"], true);
    assert_eq!(server["code_until"], Value::Null);

    let (status, reply) = b.report(&config.token, calm().to_string()).await;
    assert_eq!(status, StatusCode::OK);
    let mut pace = sn_agent::pace::Pace::default();
    let step = pace.next(sn_agent::pace::Outcome::Accepted(reply));
    assert_eq!(step.wait, PACE);
    let server = b.server(id).await;
    assert_eq!(server["state"], "ok");
    assert_eq!(server["last"]["cpu"], 12.5);
    assert_eq!(server["last"]["rx_peak"], 5_000_000);
    assert_eq!(server["last"]["at"], "2026-12-10T12:00:00Z");
    assert_eq!(server["system"]["os"], "Debian GNU/Linux 12");
    assert_eq!(server["system"]["agent"], "1.0.0");
    assert_eq!(server["line"][95], 3_000_000);
    assert_eq!(server["line"][94], Value::Null);

    let day = b.ok("GET", &format!("/{id}/day"), Value::Null).await;
    assert_eq!(day["step"], 300);
    assert_eq!(day["cpu"].as_array().unwrap().len(), 288);
    assert_eq!(day["cpu"][287], 12.5);
    assert_eq!(day["memory"][287], 25.0);
    assert_eq!(day["rx_peak"][287], 5_000_000.0);
    assert_eq!(day["cpu"][286], Value::Null);
    assert_eq!(day["spans"], json!([]));

    b.core.pass(Span::minutes(6));
    let server = b.server(id).await;
    assert_eq!(server["state"], "lost");
    assert_eq!(server["lost_since"], "2026-12-10T12:00:00Z");
    b.db.cleanup().await;
}

#[tokio::test]
async fn код_одноразовый_и_живёт_час() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, code) = b.add("Мост").await;
    let mut wrong = vec![
        String::new(),
        "0000-0000-0000".to_string(),
        "x".repeat(200),
        "' OR 1=1 --".to_string(),
        format!("{code}0"),
    ];
    b.core.pass(Span::minutes(61));
    wrong.push(code.clone());
    for code in &wrong {
        let (status, reply) = b.enroll(code).await;
        assert_eq!(
            (status, reply.as_str()),
            (StatusCode::FORBIDDEN, ""),
            "{code}"
        );
    }
    let again = code_of(&b.ok("POST", &format!("/{id}/code"), json!({})).await);
    assert_ne!(again, code);
    b.core.pass(Span::minutes(1));
    assert_eq!(b.enroll(&code).await.0, StatusCode::FORBIDDEN);
    assert_eq!(b.enroll(&again).await.0, StatusCode::OK);
    assert_eq!(b.enroll(&again).await.0, StatusCode::FORBIDDEN);
    let (status, _) = b.enroll(&"x".repeat(1000)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    b.core.pass(Span::minutes(1));
    for _ in 0..10 {
        assert_eq!(b.enroll("0000-0000-0000").await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(
        b.enroll("0000-0000-0000").await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    b.db.cleanup().await;
}

#[tokio::test]
async fn чужой_и_отозванный_токен_отклоняется_без_подробностей() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    assert_eq!(b.report(&token, calm().to_string()).await.0, StatusCode::OK);
    let other = secret::token();
    for wrong in ["", "sna_", "nonsense", other.as_str(), &token[..20]] {
        let (status, reply) = b.report(wrong, calm().to_string()).await;
        assert_eq!(
            (status, reply.as_str()),
            (StatusCode::UNAUTHORIZED, ""),
            "{wrong}"
        );
    }
    let (status, _) = send(
        &b.public,
        Request::post("/report")
            .body(Body::from(calm().to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    b.core.pass(Span::minutes(1));
    let again = code_of(&b.ok("POST", &format!("/{id}/code"), json!({})).await);
    assert_eq!(b.report(&token, calm().to_string()).await.0, StatusCode::OK);
    let (_, reply) = b.enroll(&again).await;
    let fresh = token_of(&reply);
    assert_eq!(
        b.report(&token, calm().to_string()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(b.report(&fresh, calm().to_string()).await.0, StatusCode::OK);

    b.core.pass(Span::minutes(1));
    let pending = code_of(&b.ok("POST", &format!("/{id}/code"), json!({})).await);
    let status = b.ok("POST", &format!("/{id}/revoke"), json!({})).await;
    assert_eq!(status["servers"][0]["state"], "revoked");
    assert_eq!(
        b.report(&fresh, calm().to_string()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(b.enroll(&pending).await.0, StatusCode::FORBIDDEN);
    let code = code_of(&b.ok("POST", &format!("/{id}/code"), json!({})).await);
    let (_, reply) = b.enroll(&code).await;
    let last = token_of(&reply);
    b.core.pass(Span::minutes(1));
    assert_eq!(b.report(&last, calm().to_string()).await.0, StatusCode::OK);
    assert_eq!(b.server(id).await["state"], "ok");

    let status = b.ok("DELETE", &format!("/{id}"), json!({})).await;
    assert_eq!(status["servers"], json!([]));
    assert_eq!(
        b.report(&last, calm().to_string()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(b.number("SELECT count(*) FROM agent_samples").await, 0);
    b.db.cleanup().await;
}

#[tokio::test]
async fn большой_и_частый_запрос_отклоняется() {
    let Some(b) = bench().await else {
        return;
    };
    let (_, token) = b.joined("Германия").await;
    let big = json!({ "os": "x".repeat(intake::REPORT_MAX) }).to_string();
    assert_eq!(b.report(&token, big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    b.core.pass(Span::minutes(1));
    for broken in ["", "[]", "{", "не json"] {
        assert_eq!(b.report(&token, broken).await.0, StatusCode::BAD_REQUEST);
    }
    b.core.pass(Span::minutes(1));
    for _ in 0..6 {
        assert_eq!(b.report(&token, calm().to_string()).await.0, StatusCode::OK);
    }
    assert_eq!(
        b.report(&token, calm().to_string()).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(b.number("SELECT count(*) FROM agent_samples").await, 1);
    b.core.pass(Span::minutes(1));
    let other = secret::token();
    for _ in 0..600 {
        assert_eq!(b.report(&other, "{}").await.0, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        b.report(&token, "{}").await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    b.db.cleanup().await;
}

#[tokio::test]
async fn токен_и_код_не_хранятся_открытыми_и_не_попадают_в_журнал() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, code) = b.add("Германия").await;
    let (_, reply) = b.enroll(&code).await;
    let token = token_of(&reply);
    b.report(&token, calm().to_string()).await;
    let next = code_of(&b.ok("POST", &format!("/{id}/code"), json!({})).await);
    let status = b.ok("GET", "/status", Value::Null).await.to_string();
    let mut stored = b
        .texts("SELECT row_to_json(t)::text FROM agent_servers t")
        .await;
    stored.extend(
        b.texts("SELECT row_to_json(t)::text FROM agent_samples t")
            .await,
    );
    stored.extend(
        b.texts("SELECT row_to_json(t)::text FROM audit_log t")
            .await,
    );
    stored.push(status);
    let all = stored.join("\n");
    assert!(all.contains("infra.server_enrolled"), "{all}");
    for secret in [&token, &code, &next] {
        let bare = secret.replace('-', "");
        assert!(
            !all.contains(secret.as_str()) && !all.contains(&bare),
            "{secret}"
        );
        let tail = secret.trim_start_matches("sna_");
        assert!(!all.contains(tail), "{tail}");
    }
    assert_eq!(
        b.texts("SELECT action FROM audit_log ORDER BY id").await,
        [ADDED_AUDIT, ENROLLED_AUDIT, CODE_AUDIT]
    );
    b.db.cleanup().await;
}

#[tokio::test]
async fn раздел_закрыт_правом_и_изменения_в_журнале() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, _) = b.joined("Германия").await;
    let stranger = principal(
        b.boss.admin_id,
        AdminRole::Support,
        vec![Permission::Marketing],
    );
    for (method, uri) in [
        ("GET", "/status".to_string()),
        ("POST", "/add".to_string()),
        ("GET", format!("/{id}/day")),
        ("GET", "/quality".to_string()),
        ("GET", format!("/quality/{id}")),
        ("POST", format!("/{id}/code")),
        ("PUT", format!("/{id}")),
        ("POST", format!("/{id}/revoke")),
        ("DELETE", format!("/{id}")),
    ] {
        let body = json!({ "name": "Чужой", "muted": true });
        let (status, _) = b.ask(method, &uri, body, &stranger).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let keeper = principal(
        b.boss.admin_id,
        AdminRole::Support,
        vec![Permission::Infrastructure],
    );
    let (status, _) = b.ask("GET", "/status", Value::Null, &keeper).await;
    assert_eq!(status, StatusCode::OK);

    b.db.cleanup().await;
}

#[tokio::test]
async fn сервер_привязывается_к_ноде_и_меняется() {
    let Some(b) = bench().await else {
        return;
    };
    let (germany, finland) = (b.core.nodes[0].uuid, b.core.nodes[1].uuid);
    let install = b
        .ok("POST", "/add", json!({ "name": "DE-1", "node": germany }))
        .await;
    let id = install["id"].as_i64().unwrap();
    let server = b.server(id).await;
    assert_eq!(server["node"], germany.to_string());
    assert_eq!(server["node_name"], "Германия");
    for (body, text) in [
        (json!({ "name": "DE-2", "node": germany }), "уже привязана"),
        (json!({ "name": "DE-2", "node": Uuid::new_v4() }), "нет"),
        (json!({ "name": "   " }), "название"),
        (json!({ "name": "я".repeat(41) }), "длиннее"),
    ] {
        let (status, value) = b.boss("POST", "/add", body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            value["error"]["message"].as_str().unwrap().contains(text),
            "{value}"
        );
    }
    let uri = format!("/{id}");
    let view = b.ok("PUT", &uri, json!({ "muted": true })).await;
    assert_eq!(view["servers"][0]["muted"], true);
    assert_eq!(view["servers"][0]["node"], germany.to_string());
    b.ok("PUT", &uri, json!({ "muted": true })).await;
    let view = b
        .ok("PUT", &uri, json!({ "limits": { "cpu": 70, "disk": 0 } }))
        .await;
    assert_eq!(
        view["servers"][0]["limits"],
        json!({ "cpu": 70, "disk": 0 })
    );
    assert_eq!(view["limits"]["cpu"], 90);
    for bad in [
        json!({ "cpu": 101 }),
        json!({ "cpu": "70" }),
        json!({ "нет": 1 }),
    ] {
        let (status, _) = b.boss("PUT", &uri, json!({ "limits": bad })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let view = b
        .ok("PUT", &uri, json!({ "name": "DE-1", "node": germany }))
        .await;
    assert_eq!(view["servers"][0]["node_name"], "Германия");
    let view = b
        .ok("PUT", &uri, json!({ "name": "FI-1", "node": finland }))
        .await;
    assert_eq!(view["servers"][0]["name"], "FI-1");
    assert_eq!(view["servers"][0]["node_name"], "Финляндия");
    let view = b
        .ok("PUT", &uri, json!({ "name": "Свой", "node": null }))
        .await;
    assert_eq!(view["servers"][0]["node"], Value::Null);
    assert_eq!(view["servers"][0]["node_name"], Value::Null);
    let (status, _) = b.boss("PUT", "/999", json!({ "muted": true })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    b.ok("DELETE", &uri, json!({})).await;
    b.ok("DELETE", &uri, json!({})).await;
    assert_eq!(
        b.texts("SELECT action FROM audit_log ORDER BY id").await,
        [
            ADDED_AUDIT,
            CHANGED_AUDIT,
            CHANGED_AUDIT,
            CHANGED_AUDIT,
            CHANGED_AUDIT,
            REMOVED_AUDIT
        ]
    );
    b.run(&format!(
        "INSERT INTO agent_servers (name) SELECT 'S' || n FROM generate_series(1, {SERVERS_MAX}) n"
    ))
    .await;
    let (status, _) = b.boss("POST", "/add", json!({ "name": "Лишний" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    b.db.cleanup().await;
}

#[tokio::test]
async fn без_адреса_или_файлов_агента_установка_объясняет_причину() {
    let Some(b) = bench().await else {
        return;
    };
    let (status, script) = b.get("/install").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        script.contains("panel='https://panel.example.com'"),
        "{script}"
    );
    let sum = hex::encode(secret::hash("intel"));
    assert!(script.contains(&format!("sum_x86_64='{sum}'")));
    assert_eq!(
        b.get("/agent/x86_64").await,
        (StatusCode::OK, "intel".into())
    );
    assert_eq!(
        b.get("/agent/aarch64").await,
        (StatusCode::OK, "arm".into())
    );
    for other in ["armv7l", "..", "%2e%2e", "..%2fx86_64", "X86_64"] {
        let (status, _) = b.get(&format!("/agent/{other}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{other}");
    }
    let (id, code) = b.add("Германия").await;
    for address in [
        None,
        Some("http://panel.example.com"),
        Some("https://panel.example.com';rm -rf /"),
        Some("панель"),
    ] {
        *b.core.address.lock().unwrap() = address.map(str::to_string);
        let (_, script) = b.get("/install").await;
        assert!(
            script.contains("не задан адрес с https"),
            "{address:?}: {script}"
        );
        assert!(!script.contains("rm -rf /"), "{script}");
        assert_eq!(
            b.ok("GET", "/status", Value::Null).await["address"],
            Value::Null
        );
        let (status, _) = b.boss("POST", "/add", json!({ "name": "Ещё" })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = b.boss("POST", &format!("/{id}/code"), json!({})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(b.enroll(&code).await.0, StatusCode::SERVICE_UNAVAILABLE);
    }
    *b.core.address.lock().unwrap() = Some("https://панель.рф:8443/кабинет".into());
    assert_eq!(
        b.ok("GET", "/status", Value::Null).await["address"],
        "https://xn--80aksgi6f.xn--p1ai:8443"
    );
    *b.core.dir.lock().unwrap() = None;
    let (_, script) = b.get("/install").await;
    assert!(script.contains("нет файлов агента"), "{script}");
    assert_eq!(b.get("/agent/x86_64").await.0, StatusCode::NOT_FOUND);
    assert_eq!(b.ok("GET", "/status", Value::Null).await["ready"], false);
    b.db.cleanup().await;
}

#[tokio::test]
async fn обычный_рост_нагрузки_не_считается_атакой() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    b.history(id, 40_000).await;
    for packets in [60_000, 90_000, 118_000, 118_000, 118_000] {
        b.minute(
            &token,
            with(
                json!({ "packets": packets, "rx": packets * 900, "cookies": 300.0, "queue": 50.0 }),
            ),
        )
        .await;
    }
    for _ in 0..4 {
        b.minute(
            &token,
            with(json!({ "packets": 900_000, "rx": 800_000_000 })),
        )
        .await;
    }
    assert_eq!(b.told().await, []);
    assert_eq!(b.number("SELECT count(*) FROM agent_incidents").await, 0);
    b.db.cleanup().await;
}

#[tokio::test]
async fn атака_открывается_двумя_замерами_и_закрывается_после_тишины() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    b.history(id, 40_000).await;
    let flood =
        with(json!({ "packets": 372_000, "rx": 330_000_000, "cookies": 800.0, "cpu": 99.0 }));
    b.minute(&token, flood.clone()).await;
    assert_eq!(b.told().await, []);
    b.minute(&token, flood.clone()).await;
    let notices = b.notices(true).await;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].kind, Kind::Attack);
    assert_eq!(notices[0].name, "Германия");
    assert_eq!(notices[0].value, Some(372_000.0));
    assert_eq!(notices[0].usual, Some(40_000.0));
    assert_eq!(notices[0].signs, [Sign::Cookies]);
    let server = b.server(id).await;
    assert_eq!(server["troubles"][0]["kind"], "attack");
    assert_eq!(server["troubles"][0]["signs"], json!(["cookies"]));
    for _ in 0..30 {
        b.minute(&token, flood.clone()).await;
    }
    assert_eq!(b.told().await, []);
    assert_eq!(
        b.number("SELECT count(*) FROM agent_incidents").await,
        1,
        "пока идёт атака, о занятом процессоре отдельно не сообщаем"
    );
    for _ in 0..9 {
        b.minute(&token, with(json!({ "packets": 41_000 }))).await;
    }
    assert_eq!(b.told().await, []);
    b.minute(&token, with(json!({ "packets": 41_000 }))).await;
    assert_eq!(b.told().await, [(Notice::Closed, Kind::Attack)]);
    let day = b.ok("GET", &format!("/{id}/day"), Value::Null).await;
    assert_eq!(day["spans"][0]["kind"], "attack");
    assert_eq!(day["spans"][0]["from"], "2026-12-10T12:01:00Z");
    assert_eq!(day["spans"][0]["to"], "2026-12-10T12:32:00Z");
    assert_eq!(b.server(id).await["troubles"], json!([]));

    for _ in 0..2 {
        b.minute(&token, flood.clone()).await;
    }
    let notices = b.notices(true).await;
    assert_eq!(
        notices[0].usual,
        Some(40_000.0),
        "прошлая атака не поднимает обычный уровень"
    );
    b.db.cleanup().await;
}

#[tokio::test]
async fn без_истории_атаки_нет_а_поток_подделок_виден_сразу() {
    let Some(b) = bench().await else {
        return;
    };
    let (_, token) = b.joined("Новый").await;
    for _ in 0..5 {
        b.minute(
            &token,
            with(json!({ "packets": 500_000, "rx": 400_000_000, "queue": 100.0 })),
        )
        .await;
    }
    assert_eq!(b.told().await, []);
    for _ in 0..2 {
        b.minute(&token, with(json!({ "packets": 9000, "cookies": 4000.0 })))
            .await;
    }
    assert_eq!(b.told().await, [(Notice::Opened, Kind::Attack)]);
    b.db.cleanup().await;
}

#[tokio::test]
async fn перегрузка_сообщается_один_раз_и_закрывается() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    let busy = with(json!({
        "cpu": 98.0, "steal": 35.0, "mem_used": 3_900_000_000_i64, "disk_used": 39_000_000_000_i64
    }));
    for _ in 0..2 {
        b.minute(&token, busy.clone()).await;
    }
    assert_eq!(b.told().await, [(Notice::Opened, Kind::Disk)]);
    for _ in 0..5 {
        b.minute(&token, busy.clone()).await;
    }
    assert_eq!(b.told().await, []);
    for _ in 0..30 {
        b.minute(&token, busy.clone()).await;
    }
    let mut told = b.told().await;
    told.sort_by_key(|(_, kind)| *kind);
    assert_eq!(
        told,
        [
            (Notice::Opened, Kind::Cpu),
            (Notice::Opened, Kind::Steal),
            (Notice::Opened, Kind::Memory)
        ]
    );
    assert_eq!(b.server(id).await["troubles"].as_array().unwrap().len(), 4);
    b.minute(&token, calm()).await;
    assert_eq!(b.told().await, [(Notice::Closed, Kind::Disk)]);
    for _ in 0..4 {
        b.minute(&token, calm()).await;
    }
    let mut told = b.told().await;
    told.sort_by_key(|(_, kind)| *kind);
    assert_eq!(
        told,
        [
            (Notice::Closed, Kind::Cpu),
            (Notice::Closed, Kind::Steal),
            (Notice::Closed, Kind::Memory)
        ]
    );
    assert_eq!(b.server(id).await["troubles"], json!([]));
    b.db.cleanup().await;
}

#[tokio::test]
async fn пропавший_сервер_замечается_и_возвращается_без_дребезга() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    b.add("Ещё не установлен").await;
    for _ in 0..3 {
        b.minute(&token, calm()).await;
    }
    for _ in 0..5 {
        b.core.pass(Span::minutes(1));
        b.check().await;
    }
    assert_eq!(b.told().await, []);
    b.core.pass(Span::minutes(1));
    b.check().await;
    let notices = b.notices(true).await;
    assert_eq!(notices.len(), 1);
    assert_eq!(
        (notices[0].notice, notices[0].kind),
        (Notice::Opened, Kind::Lost)
    );
    assert_eq!(notices[0].since, start() + Span::minutes(3));
    for _ in 0..30 {
        b.core.pass(Span::minutes(1));
        b.check().await;
    }
    assert_eq!(b.told().await, []);
    b.minute(&token, calm()).await;
    assert_eq!(b.server(id).await["state"], "ok");
    assert_eq!(
        b.told().await,
        [],
        "один ответ ещё не значит, что сервер вернулся"
    );
    b.minute(&token, calm()).await;
    b.minute(&token, calm()).await;
    assert_eq!(b.told().await, [(Notice::Closed, Kind::Lost)]);
    let day = b.ok("GET", &format!("/{id}/day"), Value::Null).await;
    assert_eq!(day["spans"][0]["kind"], "lost");
    b.db.cleanup().await;
}

#[tokio::test]
async fn после_перезапуска_панели_даётся_время_на_связь() {
    let Some(b) = bench().await else {
        return;
    };
    let (_, token) = b.joined("Германия").await;
    b.minute(&token, calm()).await;
    b.core.pass(Span::hours(3));
    for _ in 0..19 {
        b.core.pass(Span::minutes(1));
        b.check().await;
        assert_eq!(b.told().await, []);
    }
    for _ in 0..3 {
        b.core.pass(Span::minutes(1));
        b.check().await;
    }
    assert_eq!(b.told().await, [(Notice::Opened, Kind::Lost)]);
    b.db.cleanup().await;
}

#[tokio::test]
async fn молчание_по_серверу_и_выключенные_уведомления() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    let full = with(json!({ "disk_used": 39_000_000_000_i64 }));
    b.ok("PUT", &format!("/{id}"), json!({ "muted": true }))
        .await;
    b.minute(&token, full.clone()).await;
    b.minute(&token, full.clone()).await;
    assert_eq!(b.told().await, []);
    b.minute(&token, calm()).await;
    assert_eq!(b.told().await, []);
    b.ok("PUT", &format!("/{id}"), json!({ "muted": false }))
        .await;
    b.minute(&token, full.clone()).await;
    b.minute(&token, full.clone()).await;
    assert_eq!(b.notices(false).await.len(), 0);
    assert_eq!(
        b.told().await,
        [],
        "пока уведомления выключены, они не копятся"
    );
    b.minute(&token, calm()).await;
    assert_eq!(
        b.told().await,
        [],
        "о конце того, о чём не сообщали, не пишем"
    );
    b.minute(&token, full.clone()).await;
    b.minute(&token, full).await;
    b.minute(&token, calm()).await;
    assert_eq!(b.told().await, [], "началось и кончилось между проверками");
    b.ok("PUT", &format!("/{id}"), json!({ "limits": { "disk": 0 } }))
        .await;
    b.minute(&token, with(json!({ "disk_used": 40_000_000_000_i64 })))
        .await;
    b.minute(&token, with(json!({ "disk_used": 40_000_000_000_i64 })))
        .await;
    assert_eq!(b.told().await, []);
    b.db.cleanup().await;
}

#[tokio::test]
async fn старое_удаляется_а_последний_замер_остаётся() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    b.minute(&token, with(json!({ "disk_used": 39_000_000_000_i64 })))
        .await;
    b.minute(&token, with(json!({ "disk_used": 39_000_000_000_i64 })))
        .await;
    b.minute(&token, calm()).await;
    assert_eq!(b.number("SELECT count(*) FROM agent_incidents").await, 1);
    b.core.pass(Span::hours(KEEP_HOURS + 1));
    b.module.run_task(&b.ctx(), CLEAN_TASK).await.unwrap();
    assert_eq!(b.number("SELECT count(*) FROM agent_samples").await, 1);
    assert_eq!(b.number("SELECT count(*) FROM agent_incidents").await, 0);
    assert_eq!(b.server(id).await["state"], "lost");
    b.db.cleanup().await;
}

#[tokio::test]
async fn давняя_перегрузка_без_данных_закрывается_молча() {
    let Some(b) = bench().await else {
        return;
    };
    let (id, token) = b.joined("Германия").await;
    let full = with(json!({ "disk_used": 39_000_000_000_i64 }));
    b.minute(&token, full.clone()).await;
    b.minute(&token, full).await;
    assert_eq!(b.told().await, [(Notice::Opened, Kind::Disk)]);
    for _ in 0..62 {
        b.core.pass(Span::minutes(1));
        b.check().await;
    }
    assert_eq!(b.told().await, [(Notice::Opened, Kind::Lost)]);
    assert_eq!(b.server(id).await["troubles"], json!([]));
    b.db.cleanup().await;
}

#[test]
fn пороги_в_настройках_проверяются() {
    let module = ServersModule::default();
    let config = |value: Value| ModuleConfig::from_value(&value);
    assert!(module.validate_config(&ModuleConfig::default()).is_ok());
    assert!(
        module
            .validate_config(&config(json!({ "cpu": "80", "disk": 0 })))
            .is_ok()
    );
    assert!(
        module
            .validate_config(&config(json!({ "offline": 1 })))
            .is_err()
    );
    assert!(
        module
            .validate_config(&config(json!({ "ratio": "много" })))
            .is_err()
    );
    assert_eq!(module.settings_schema().len(), 8);
    assert!(module.cleanup_tasks().is_empty());
}
