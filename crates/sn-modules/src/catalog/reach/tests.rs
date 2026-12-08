use super::store::{self, ReachNotice};
use super::*;
use crate::context::{BalanceChange, CoreApi, Notification};
use chrono::{DateTime, TimeZone, Utc};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::{Currency, Money};
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn at(minute: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 8, 9, 0, 0).unwrap() + chrono::Duration::minutes(minute)
}

fn fail(problem: &str) -> Verdict {
    Verdict::Fail {
        problem: problem.into(),
        target: "203.0.113.5:443".into(),
    }
}

#[test]
fn три_неудачи_подряд_закрывают_ноду_две_удачи_открывают() {
    let mut track = Track::new(at(0));
    assert_eq!(track.step(Verdict::Pass, at(0)), Change::Same);
    assert_eq!(track.state, State::Open);
    assert_eq!(track.step(fail("порт 443 закрыт"), at(5)), Change::Same);
    assert_eq!(track.step(fail("порт 443 закрыт"), at(10)), Change::Same);
    assert_eq!(track.state, State::Open);
    assert_eq!(track.step(fail("TLS оборвался"), at(15)), Change::Blocked);
    assert_eq!(track.state, State::Blocked);
    assert_eq!(track.blocked_at, Some(at(5)));
    assert_eq!(track.since, at(15));
    assert_eq!(track.problem.as_deref(), Some("TLS оборвался"));
    assert_eq!(track.step(fail("TLS оборвался"), at(20)), Change::Same);
    assert_eq!(track.step(Verdict::Pass, at(25)), Change::Same);
    assert_eq!(track.state, State::Blocked);
    assert_eq!(track.problem.as_deref(), Some("TLS оборвался"));
    assert_eq!(track.step(Verdict::Hold, at(30)), Change::Same);
    assert_eq!(track.step(Verdict::Pass, at(35)), Change::Opened);
    assert_eq!(track.state, State::Open);
    assert_eq!(track.since, at(35));
    assert_eq!(track.problem, None);
    assert_eq!(track.blocked_at, Some(at(5)));
}

#[test]
fn удача_между_неудачами_сбрасывает_счёт() {
    let mut track = Track::new(at(0));
    for minute in [0, 5] {
        assert_eq!(track.step(fail("порт закрыт"), at(minute)), Change::Same);
    }
    assert_eq!(track.state, State::Unknown);
    assert_eq!(track.step(Verdict::Pass, at(10)), Change::Same);
    for minute in [15, 20] {
        assert_eq!(track.step(fail("порт закрыт"), at(minute)), Change::Same);
    }
    assert_eq!(track.state, State::Open);
    assert_eq!(track.step(fail("порт закрыт"), at(25)), Change::Blocked);
    assert_eq!(track.blocked_at, Some(at(15)));
}

#[test]
fn исключённая_нода_снимается_без_уведомления() {
    let mut track = Track::new(at(0));
    for minute in [0, 5, 10] {
        track.step(fail("порт закрыт"), at(minute));
    }
    assert_eq!(track.state, State::Blocked);
    assert_eq!(
        track.step(Verdict::Skip(SKIP_LISTED.into()), at(15)),
        Change::Dropped
    );
    assert_eq!(track.state, State::Skipped);
    assert_eq!(
        track.step(Verdict::Skip(SKIP_LISTED.into()), at(20)),
        Change::Same
    );
    assert_eq!(track.since, at(15));
    assert_eq!(track.step(fail("порт закрыт"), at(25)), Change::Same);
    assert_eq!(track.state, State::Unknown);
}

#[test]
fn внутренние_адреса_не_проверяются() {
    for address in [
        "10.0.0.5",
        "192.168.1.10",
        "172.16.0.1",
        "100.64.1.1",
        "127.0.0.1",
        "169.254.1.1",
        "localhost",
        "node1",
        "nl.internal",
        "[::1]",
        "fd00::5",
        "fe80::1",
        "",
    ] {
        assert!(internal(address), "{address}");
    }
    for address in [
        "203.0.113.5",
        "nl-1.example.com",
        "2001:db8::5",
        "100.128.0.1",
    ] {
        assert!(!internal(address), "{address}");
    }
}

fn config(pairs: &[(&str, &str)]) -> ModuleConfig {
    ModuleConfig(
        pairs
            .iter()
            .map(|(k, v)| {
                (
                    (*k).to_string(),
                    serde_json::Value::String((*v).to_string()),
                )
            })
            .collect(),
    )
}

#[test]
fn настройки_проверяются_и_пароль_не_уходит_на_новый_прокси() {
    let module = ReachModule;
    assert!(module.validate_config(&config(&[])).is_err());
    assert!(
        module
            .validate_config(&config(&[("via", "direct")]))
            .is_ok()
    );
    let ok = config(&[
        ("proxy", "socks5h://203.0.113.5:1080"),
        ("username", "shop"),
        ("password", "secret"),
        ("every", "5"),
    ]);
    assert!(module.validate_config(&ok).is_ok());
    for bad in [
        config(&[("proxy", "https://203.0.113.5:443")]),
        config(&[("proxy", "socks5://shop:secret@203.0.113.5:1080")]),
        config(&[("proxy", "socks5://203.0.113.5:1080"), ("every", "0")]),
        config(&[("proxy", "socks5://203.0.113.5:1080"), ("every", "61")]),
        config(&[("via", "moon")]),
    ] {
        assert!(module.validate_config(&bad).is_err(), "{:?}", bad.0);
    }
    assert_eq!(
        module.config_warning(&config(&[])),
        Some("Укажите адрес прокси в России: без него проверка не идёт")
    );
    assert_eq!(module.config_warning(&config(&[("via", "direct")])), None);

    let before = config(&[
        ("proxy", "socks5h://203.0.113.5:1080"),
        ("username", "shop"),
    ]);
    let moved = config(&[
        ("proxy", "socks5h://198.51.100.9:1080"),
        ("username", "shop"),
        ("password", "secret"),
    ]);
    assert!(matches!(
        module.validate_change(&before, &moved, &[]),
        Err(ModuleError::SecretsAgain(_))
    ));
    assert!(
        module
            .validate_change(&before, &moved, &["password"])
            .is_ok()
    );
    let same = config(&[
        ("proxy", "socks5h://203.0.113.5:1080"),
        ("username", "shop"),
        ("password", "secret"),
        ("every", "10"),
    ]);
    assert!(module.validate_change(&before, &same, &[]).is_ok());
    let direct = config(&[("via", "direct"), ("password", "secret")]);
    assert!(module.validate_change(&before, &direct, &[]).is_ok());

    let settings = Settings::from_config(&config(&[
        ("every", "99"),
        ("skip", " NL-2, de-1 ;\nFI-1 "),
    ]));
    assert_eq!(settings.every, EVERY_DEFAULT);
    assert!(settings.skipped("nl-2"));
    assert!(settings.skipped(" DE-1 "));
    assert!(settings.skipped("fi-1"));
    assert!(!settings.skipped("NL-1"));
}

#[derive(Clone, Copy)]
enum Reply {
    Open(u16),
    Closed,
}

#[derive(Clone)]
struct Socks {
    port: u16,
    map: Arc<Mutex<HashMap<String, Reply>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Socks {
    fn set(&self, target: &str, reply: Reply) {
        self.map.lock().unwrap().insert(target.to_string(), reply);
    }

    fn seen(&self) -> Vec<String> {
        let mut seen = self.seen.lock().unwrap().clone();
        seen.sort();
        seen
    }

    fn address(&self) -> String {
        format!("socks5h://127.0.0.1:{}", self.port)
    }
}

async fn answer(
    tcp: &mut TcpStream,
    map: &Mutex<HashMap<String, Reply>>,
    seen: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut head = [0u8; 2];
    tcp.read_exact(&mut head).await?;
    let mut methods = vec![0u8; usize::from(head[1])];
    tcp.read_exact(&mut methods).await?;
    tcp.write_all(&[5, 0]).await?;
    let mut request = [0u8; 4];
    tcp.read_exact(&mut request).await?;
    let host = match request[3] {
        3 => {
            let mut size = [0u8; 1];
            tcp.read_exact(&mut size).await?;
            let mut name = vec![0u8; usize::from(size[0])];
            tcp.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).to_string()
        }
        1 => {
            let mut addr = [0u8; 4];
            tcp.read_exact(&mut addr).await?;
            Ipv4Addr::from(addr).to_string()
        }
        _ => {
            let mut addr = [0u8; 16];
            tcp.read_exact(&mut addr).await?;
            Ipv6Addr::from(addr).to_string()
        }
    };
    let mut port = [0u8; 2];
    tcp.read_exact(&mut port).await?;
    let target = format!("{host}:{}", u16::from_be_bytes(port));
    seen.lock().unwrap().push(target.clone());
    let reply = map.lock().unwrap().get(&target).copied();
    match reply {
        None => tcp.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]).await,
        Some(Reply::Closed) => tcp.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await,
        Some(Reply::Open(port)) => {
            let mut up = TcpStream::connect(("127.0.0.1", port)).await?;
            tcp.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await?;
            tokio::io::copy_bidirectional(tcp, &mut up)
                .await
                .map(|_| ())
        }
    }
}

async fn socks() -> Socks {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let stub = Socks {
        port,
        map: Arc::new(Mutex::new(HashMap::new())),
        seen: Arc::new(Mutex::new(Vec::new())),
    };
    let (map, seen) = (stub.map.clone(), stub.seen.clone());
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let (map, seen) = (map.clone(), seen.clone());
            tokio::spawn(async move {
                let _ = answer(&mut tcp, &map, &seen).await;
            });
        }
    });
    stub
}

async fn listener(rude: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                if rude {
                    return;
                }
                let mut sink = [0u8; 64];
                while matches!(tcp.read(&mut sink).await, Ok(n) if n > 0) {}
            });
        }
    });
    port
}

fn node(n: u128, name: &str, address: &str, targets: &[(u16, Option<&str>)]) -> ReachNode {
    ReachNode {
        uuid: Uuid::from_u128(n),
        name: name.into(),
        address: address.into(),
        serving: true,
        targets: targets
            .iter()
            .map(|(port, sni)| ReachTarget {
                port: *port,
                sni: sni.map(str::to_string),
            })
            .collect(),
    }
}

#[tokio::test]
async fn круг_проверки_судит_каждую_ноду() {
    let stub = socks().await;
    let open = listener(false).await;
    let rude = listener(true).await;
    stub.set("a.example.test:443", Reply::Open(open));
    stub.set("b.example.test:443", Reply::Open(open));
    stub.set("b.example.test:8443", Reply::Closed);
    stub.set("g.example.test:443", Reply::Open(rude));
    let mut down = node(6, "F-1", "f.example.test", &[(443, None)]);
    down.serving = false;
    let nodes = vec![
        node(1, "A-1", "a.example.test", &[(443, None)]),
        node(2, "B-1", "b.example.test", &[(443, None), (8443, None)]),
        node(3, "C-1", "10.0.0.5", &[(443, None)]),
        node(4, "D-1", "d.example.test", &[(443, None)]),
        node(5, "E-1", "e.example.test", &[]),
        down,
        node(
            7,
            "G-1",
            "g.example.test",
            &[(443, Some("www.example.test"))],
        ),
        node(8, "H-1", "h.example.test", &[(443, None)]),
    ];
    let settings = Settings::from_config(&config(&[("proxy", &stub.address()), ("skip", "d-1")]));
    let proxy = settings.proxy().unwrap();
    let done = survey(&nodes, &settings, proxy, Duration::from_secs(5)).await;
    let verdicts: Vec<(&str, &Verdict)> = done
        .verdicts
        .iter()
        .map(|(_, name, verdict)| (name.as_str(), verdict))
        .collect();
    assert_eq!(verdicts[0], ("A-1", &Verdict::Pass));
    assert_eq!(
        verdicts[1],
        (
            "B-1",
            &Verdict::Fail {
                problem: "через прокси порт 8443 закрыт".into(),
                target: "b.example.test:8443".into(),
            }
        )
    );
    assert_eq!(verdicts[2], ("C-1", &Verdict::Skip(SKIP_INTERNAL.into())));
    assert_eq!(verdicts[3], ("D-1", &Verdict::Skip(SKIP_LISTED.into())));
    assert_eq!(verdicts[4], ("E-1", &Verdict::Skip(SKIP_EMPTY.into())));
    assert_eq!(verdicts[5], ("F-1", &Verdict::Hold));
    match verdicts[6] {
        ("G-1", Verdict::Fail { problem, target }) => {
            assert!(problem.contains("www.example.test"), "{problem}");
            assert_eq!(target, "g.example.test:443 · www.example.test");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(verdicts[7], ("H-1", &Verdict::Hold));
    assert_eq!(
        done.refused.as_deref(),
        Some("прокси не пускает к этому адресу")
    );
    assert_eq!(
        stub.seen(),
        [
            "a.example.test:443",
            "b.example.test:443",
            "b.example.test:8443",
            "g.example.test:443",
            "h.example.test:443"
        ]
    );
}

struct ReachCore {
    nodes: Mutex<Result<Vec<ReachNode>, String>>,
    config: Mutex<ModuleConfig>,
    now: Mutex<DateTime<Utc>>,
}

#[async_trait]
impl CoreApi for ReachCore {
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

    fn module_enabled(&self, module: ModuleId) -> bool {
        module == ModuleId::Reach
    }

    fn module_config(&self, module: ModuleId) -> ModuleConfig {
        if module == ModuleId::Reach {
            self.config.lock().unwrap().clone()
        } else {
            ModuleConfig::default()
        }
    }

    async fn reach_nodes(&self) -> Result<Vec<ReachNode>, ModuleError> {
        self.nodes
            .lock()
            .unwrap()
            .clone()
            .map_err(ModuleError::Core)
    }
}

async fn notices(store: &sn_store::Store, send: bool, now: DateTime<Utc>) -> Vec<ReachNotice> {
    let mut tx = store.begin().await.unwrap();
    let found = store::take_notices(&mut tx, send, now).await.unwrap();
    tx.commit().await.unwrap();
    found
}

#[tokio::test]
async fn блокировка_и_разблокировка_дают_эпизод_и_уведомления() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let stub = socks().await;
    let open = listener(false).await;
    stub.set("a.example.test:443", Reply::Open(open));
    stub.set("b.example.test:443", Reply::Closed);
    let core = Arc::new(ReachCore {
        nodes: Mutex::new(Ok(vec![
            node(1, "A-1", "a.example.test", &[(443, None)]),
            node(2, "B-1", "b.example.test", &[(443, None)]),
        ])),
        config: Mutex::new(config(&[("proxy", &stub.address()), ("every", "5")])),
        now: Mutex::new(at(0)),
    });
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    };
    let tick = |minute: i64| {
        *core.now.lock().unwrap() = at(minute);
    };
    for minute in [0, 2, 5, 10] {
        tick(minute);
        ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    }
    let mut conn = db.store.conn().await.unwrap();
    let point = store::point(&mut conn).await.unwrap().unwrap();
    assert_eq!(point.checked_at, Some(at(10)));
    assert_eq!(point.problem, None);
    let views = store::nodes(&mut conn).await.unwrap();
    assert_eq!(views[0].state, State::Open);
    assert_eq!(views[1].state, State::Blocked);
    assert_eq!(views[1].blocked_at, Some(at(0)));
    assert_eq!(views[1].fails, 3);
    assert_eq!(
        views[1].problem.as_deref(),
        Some("через прокси порт 443 закрыт")
    );
    drop(conn);
    assert_eq!(
        notices(&db.store, true, at(10)).await,
        vec![ReachNotice::Blocked {
            name: "B-1".into(),
            since: at(0),
            problem: Some("через прокси порт 443 закрыт".into()),
        }]
    );
    assert!(notices(&db.store, true, at(11)).await.is_empty());

    stub.set("b.example.test:443", Reply::Open(open));
    for minute in [15, 20] {
        tick(minute);
        ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    }
    assert_eq!(
        notices(&db.store, true, at(20)).await,
        vec![ReachNotice::Opened {
            name: "B-1".into(),
            blocked_at: at(0),
            opened_at: at(20),
        }]
    );
    let mut conn = db.store.conn().await.unwrap();
    let blocks = store::blocks(&mut conn, at(-60), at(60)).await.unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].name, "B-1");
    assert_eq!(blocks[0].started_at, at(0));
    assert_eq!(blocks[0].ended_at, Some(at(20)));
    drop(conn);

    stub.set("b.example.test:443", Reply::Closed);
    for minute in [25, 30, 35] {
        tick(minute);
        ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    }
    assert_eq!(notices(&db.store, false, at(35)).await, vec![]);
    stub.set("b.example.test:443", Reply::Open(open));
    for minute in [40, 45] {
        tick(minute);
        ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    }
    assert_eq!(notices(&db.store, true, at(45)).await, vec![]);

    stub.set("b.example.test:443", Reply::Closed);
    for minute in [50, 55, 60] {
        tick(minute);
        ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    }
    assert_eq!(notices(&db.store, true, at(60)).await.len(), 1);
    *core.nodes.lock().unwrap() = Ok(vec![node(1, "A-1", "a.example.test", &[(443, None)])]);
    tick(65);
    ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let views = store::nodes(&mut conn).await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].name, "A-1");
    let blocks = store::blocks(&mut conn, at(-60), at(120)).await.unwrap();
    let ends: Vec<(DateTime<Utc>, Option<DateTime<Utc>>)> =
        blocks.iter().map(|b| (b.started_at, b.ended_at)).collect();
    assert_eq!(
        ends,
        vec![
            (at(0), Some(at(20))),
            (at(25), Some(at(45))),
            (at(50), Some(at(65)))
        ]
    );
    drop(conn);
    assert!(notices(&db.store, true, at(65)).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn сбой_прокси_не_винит_ноды_и_даёт_уведомление_о_точке() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead.local_addr().unwrap().port();
    drop(dead);
    let core = Arc::new(ReachCore {
        nodes: Mutex::new(Ok(vec![node(1, "A-1", "a.example.test", &[(443, None)])])),
        config: Mutex::new(config(&[
            ("proxy", &format!("socks5h://127.0.0.1:{dead_port}")),
            ("every", "1"),
        ])),
        now: Mutex::new(at(0)),
    });
    let ctx = ModuleContext {
        store: db.store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    };
    for minute in 0..4 {
        *core.now.lock().unwrap() = at(minute);
        ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    }
    let mut conn = db.store.conn().await.unwrap();
    assert!(store::nodes(&mut conn).await.unwrap().is_empty());
    let point = store::point(&mut conn).await.unwrap().unwrap();
    assert_eq!(point.fails, 4);
    assert_eq!(point.since, Some(at(0)));
    assert_eq!(point.problem.as_deref(), Some("прокси не отвечает"));
    drop(conn);
    assert_eq!(
        notices(&db.store, true, at(4)).await,
        vec![ReachNotice::Stalled {
            since: at(0),
            problem: Some("прокси не отвечает".into()),
        }]
    );

    let stub = socks().await;
    let open = listener(false).await;
    stub.set("a.example.test:443", Reply::Open(open));
    *core.config.lock().unwrap() = config(&[("proxy", &stub.address()), ("every", "1")]);
    *core.now.lock().unwrap() = at(5);
    ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    assert_eq!(
        notices(&db.store, true, at(5)).await,
        vec![ReachNotice::Resumed {
            since: at(0),
            resumed_at: at(5),
        }]
    );

    *core.nodes.lock().unwrap() = Err("Remnawave не отвечает".into());
    *core.now.lock().unwrap() = at(6);
    ReachModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let point = store::point(&mut conn).await.unwrap().unwrap();
    assert_eq!(
        point.problem.as_deref(),
        Some("нет списка нод из Remnawave: Remnawave не отвечает")
    );
    assert_eq!(store::nodes(&mut conn).await.unwrap().len(), 1);
    drop(conn);
    db.cleanup().await;
}
