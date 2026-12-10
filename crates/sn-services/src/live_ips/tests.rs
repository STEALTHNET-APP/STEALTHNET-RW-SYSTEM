use super::{NO_DEVICES, Pace, TOO_OLD, addresses, poll};
use crate::checkout::testkit::{Kit, client, kit};
use crate::{Actor, ServiceError};
use sn_domain::ids::{AdminId, RemnaUserId, SubscriptionId};
use sn_domain::subscription::RemnaLink;
use sn_remnawave::fake::{FakeRemnawave, Fault, sample_device, sample_node, sample_user};
use sn_remnawave::models::{ConnectionIp, HwidDevice, NodeUserIps};
use sn_remnawave::{BreakerState, GuardedRemnawave, RemnaError};
use sn_store::Db;
use std::net::IpAddr;
use std::time::Duration;
use uuid::Uuid;

const QUICK: Pace = Pace {
    node: Duration::from_millis(60),
    total: Duration::from_millis(400),
    pause: Duration::from_millis(5),
};
const SEEN: &str = "2026-12-10T11:59:40.000Z";

fn node(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn user(id: i64, ips: &[&str]) -> NodeUserIps {
    NodeUserIps {
        user_id: RemnaUserId(id),
        ips: ips
            .iter()
            .map(|ip| ConnectionIp {
                ip: (*ip).to_string(),
                last_seen: SEEN.to_string(),
            })
            .collect(),
    }
}

fn panel(nodes: u128) -> FakeRemnawave {
    let fake = FakeRemnawave::new();
    fake.set_nodes(
        (1..=nodes)
            .map(|n| sample_node(node(n), &format!("Нода {n}"), "DE"))
            .collect(),
    );
    fake
}

#[tokio::test]
async fn адреса_читаются_со_всех_подключённых_нод() {
    let fake = panel(2);
    let mut off = sample_node(node(8), "Выключена", "DE");
    off.is_disabled = true;
    let mut lost = sample_node(node(9), "Нет связи", "DE");
    lost.is_connected = false;
    fake.set_nodes(vec![
        sample_node(node(1), "Нода 1", "DE"),
        sample_node(node(2), "Нода 2", "DE"),
        off,
        lost,
    ]);
    fake.set_connections(node(1), vec![user(7, &["192.0.2.1", "2001:db8::1"])]);
    fake.set_connections(
        node(2),
        vec![user(7, &["192.0.2.1"]), user(8, &["198.51.100.1"])],
    );
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!((live.nodes, live.silent.len(), live.problem), (2, 0, None));
    let mut found: Vec<(i64, String, Uuid)> = live
        .found
        .iter()
        .map(|seen| (seen.user, seen.ip.to_string(), seen.node))
        .collect();
    found.sort();
    let mut expected = vec![
        (7, "192.0.2.1".to_string(), node(1)),
        (7, "2001:db8::1".to_string(), node(1)),
        (7, "192.0.2.1".to_string(), node(2)),
        (8, "198.51.100.1".to_string(), node(2)),
    ];
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(fake.calls_of("request_node_connections").len(), 2);
}

#[tokio::test]
async fn непонятные_адреса_и_время_пропускаются() {
    let fake = panel(1);
    let mut broken = user(7, &["192.0.2.1", "не адрес", ""]);
    broken.ips.push(ConnectionIp {
        ip: "192.0.2.2".into(),
        last_seen: "давно".into(),
    });
    fake.set_connections(node(1), vec![broken]);
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!(live.found.len(), 1);
    assert!(live.silent.is_empty());
}

#[tokio::test]
async fn без_нод_опрос_пустой() {
    let fake = FakeRemnawave::new();
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!((live.nodes, live.silent.len(), live.problem), (0, 0, None));
    assert_eq!(fake.calls(), ["nodes"]);
}

#[tokio::test]
async fn старая_remnawave_объясняет_чего_не_хватает() {
    let fake = panel(3);
    fake.forget_connections_method();
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!((live.nodes, live.silent.len()), (3, 3));
    assert_eq!(live.problem.as_deref(), Some(TOO_OLD));
    assert!(live.found.is_empty());
}

#[tokio::test]
async fn молчащая_нода_не_мешает_остальным() {
    let fake = panel(7);
    fake.silence_connections(node(2));
    fake.silence_connections(node(5));
    for n in [1, 3, 4, 6, 7] {
        fake.set_connections(node(n), vec![user(n as i64, &["192.0.2.1"])]);
    }
    let live = poll(&fake, QUICK).await.unwrap();
    let mut silent = live.silent.clone();
    silent.sort_unstable();
    assert_eq!((live.nodes, silent), (7, vec![node(2), node(5)]));
    assert_eq!(live.problem, None);
    let mut users: Vec<i64> = live.found.iter().map(|seen| seen.user).collect();
    users.sort_unstable();
    assert_eq!(users, [1, 3, 4, 6, 7]);
}

#[tokio::test]
async fn нод_ждём_не_больше_пяти_сразу() {
    let fake = panel(30);
    for n in 1..=30 {
        fake.silence_connections(node(n));
    }
    let live = poll(
        &fake,
        Pace {
            node: Duration::from_secs(5),
            total: Duration::from_millis(50),
            pause: Duration::from_millis(5),
        },
    )
    .await
    .unwrap();
    assert_eq!((live.nodes, live.silent.len()), (30, 30));
    assert_eq!(fake.calls_of("request_node_connections").len(), 5);
}

#[tokio::test]
async fn тридцать_нод_обходятся_все() {
    let fake = panel(30);
    for n in 1..=30 {
        fake.set_connections(node(n), vec![user(n as i64, &["192.0.2.1"])]);
    }
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!(
        (live.nodes, live.silent.len(), live.found.len()),
        (30, 0, 30)
    );
}

#[tokio::test]
async fn ошибка_одной_ноды_не_останавливает_опрос() {
    let fake = panel(3);
    for n in 1..=3 {
        fake.set_connections(node(n), vec![user(n as i64, &["192.0.2.1"])]);
    }
    fake.fail_on("node_connections", Fault::Decode);
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!((live.nodes, live.silent.len(), live.found.len()), (3, 1, 2));
    assert_eq!(live.problem, None);
}

#[tokio::test]
async fn сбой_панели_останавливает_опрос_и_не_отключает_её_целиком() {
    for fault in [
        Fault::Timeout,
        Fault::ServerError,
        Fault::RateLimited,
        Fault::Unauthorized,
    ] {
        let guard = GuardedRemnawave::new(panel(10));
        for _ in 0..20 {
            guard.inner().fail_on("request_node_connections", fault);
        }
        assert!(poll(&guard, QUICK).await.is_err(), "{fault:?}");
        assert_eq!(
            guard.inner().calls_of("request_node_connections").len(),
            1,
            "{fault:?}"
        );
        assert_eq!(guard.state(), BreakerState::Closed, "{fault:?}");
    }
}

#[tokio::test]
async fn сбой_посреди_опроса_оставляет_то_что_успели_узнать() {
    let guard = GuardedRemnawave::new(panel(9));
    for n in 1..=9 {
        guard
            .inner()
            .set_connections(node(n), vec![user(n as i64, &["192.0.2.1"])]);
    }
    guard.inner().silence_connections(node(1));
    guard.inner().silence_connections(node(2));
    let polling = poll(&guard, QUICK);
    let breaking = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        for _ in 0..20 {
            guard.inner().fail_on("node_connections", Fault::Timeout);
        }
    };
    let (live, ()) = tokio::join!(polling, breaking);
    let live = live.unwrap();
    assert_eq!((live.nodes, live.silent.len(), live.found.len()), (9, 2, 7));
    assert!(live.problem.is_some());
    assert_eq!(guard.state(), BreakerState::Closed);
}

#[tokio::test]
async fn в_текстах_ошибок_нет_адресов() {
    let fake = panel(1);
    fake.fail_on("node_connections", Fault::Decode);
    let live = poll(&fake, QUICK).await.unwrap();
    assert_eq!(live.silent, [node(1)]);
    assert_eq!(
        super::plain_text(RemnaError::Decode("поле ip: 192.0.2.77".into())),
        "не удалось разобрать ответ Remnawave"
    );
}

#[tokio::test]
async fn свои_адреса_собираются_без_повторов_и_выдуманных_имён() {
    let found = addresses(
        [
            "192.0.2.10",
            "[2001:db8::10]",
            "192.0.2.10",
            "",
            "node.example.com",
            "panel.test",
            "localhost",
            "node1",
        ]
        .into_iter()
        .map(str::to_string),
    )
    .await;
    let expected: Vec<IpAddr> = ["192.0.2.10", "2001:db8::10"]
        .iter()
        .map(|ip| ip.parse().unwrap())
        .collect();
    assert_eq!(found, expected);
}

async fn linked(kit: &Kit, id: i64) -> SubscriptionId {
    let owner = client(&kit.services, 5_000 + id).await;
    let user = sample_user(id, &format!("user_{id}"));
    kit.remna.insert_user(user.clone());
    let mut tx = kit.services.store().begin().await.unwrap();
    let subscription = tx
        .subscriptions()
        .create(&sn_store::NewSubscription {
            client_id: owner,
            tariff_id: None,
            kind: sn_domain::subscription::SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: Default::default(),
        })
        .await
        .unwrap();
    tx.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: user.id,
                username: user.username.clone(),
                short_uuid: Some(user.short_uuid.clone()),
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    subscription.id
}

async fn journal(kit: &Kit) -> Vec<(String, serde_json::Value)> {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as("SELECT action, details FROM audit_log ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn адреса_нод_и_хостов_считаются_своими() {
    let Some(kit) = kit().await else { return };
    let mut first = sample_node(node(1), "Нода 1", "DE");
    first.address = "192.0.2.1".into();
    let mut second = sample_node(node(2), "Нода 2", "DE");
    second.address = "node.example.com".into();
    kit.remna.set_nodes(vec![first, second]);
    let found = kit.services.live_ips().own_addresses().await.unwrap();
    assert_eq!(found, ["192.0.2.1".parse::<IpAddr>().unwrap()]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn устройства_читаются_страницами() {
    let Some(kit) = kit().await else { return };
    let seen = chrono::Utc::now();
    for id in 1..=3 {
        kit.remna
            .insert_user(sample_user(id, &format!("user_{id}")));
        let request_ip = ["2001:db8::7", "неизвестно", ""][id as usize - 1];
        kit.remna.add_device(HwidDevice {
            request_ip: (id < 3).then(|| request_ip.to_string()),
            updated_at: seen,
            ..sample_device(
                RemnaUserId(id),
                &format!("device-{id}-0123456789"),
                seen - chrono::Duration::days(40),
            )
        });
    }
    let first = kit.services.live_ips().devices(0).await.unwrap();
    assert_eq!((first.found.len(), first.next), (3, None));
    assert_eq!(first.found[0].model.as_deref(), Some("iPhone 15 Pro"));
    assert_eq!(
        first.found.iter().map(|d| d.ip).collect::<Vec<_>>(),
        ["2001:db8::7".parse().ok(), None, None]
    );
    assert!(first.found.iter().all(|d| d.last_seen == seen));
    let rest = kit.services.live_ips().devices(2).await.unwrap();
    assert_eq!((rest.found.len(), rest.next), (1, None));
    let past = kit.services.live_ips().devices(9).await.unwrap();
    assert_eq!((past.found.len(), past.next), (0, None));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_remnawave_опрос_объясняет_причину() {
    let Some(kit) = kit().await else { return };
    kit.services.set_remna(None);
    assert!(kit.services.live_ips().read().await.is_err());
    assert!(kit.services.live_ips().devices(0).await.is_err());
    assert!(NO_DEVICES.starts_with("Эта Remnawave"));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сброс_подключений_рвёт_их_один_раз_и_пишет_в_журнал() {
    let Some(kit) = kit().await else { return };
    let id = linked(&kit, 41).await;
    let admin = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.admins()
            .create(&sn_store::NewAdmin {
                email: "owner@example.com".into(),
                password_hash: "x".into(),
                role: sn_domain::access::AdminRole::Owner,
                must_change_password: false,
            })
            .await
            .unwrap()
            .id
    };
    let subscriptions = kit.services.subscriptions();
    subscriptions
        .drop_connections(id, Actor::Admin(admin))
        .await
        .unwrap();
    let dropped = kit.remna.calls_of("drop_connections");
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].to_string().contains("41"));
    let (action, details) = journal(&kit).await.pop().unwrap();
    assert_eq!(action, "subscription.drop_connections");
    assert!(details["client_id"].is_number());
    kit.remna.fail_on("drop_connections", Fault::Unauthorized);
    let refused = subscriptions
        .drop_connections(id, Actor::Admin(admin))
        .await;
    assert!(matches!(refused, Err(ServiceError::Remna(_))));
    assert_eq!(journal(&kit).await.len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn клиент_не_может_сбросить_подключения() {
    let Some(kit) = kit().await else { return };
    let id = linked(&kit, 42).await;
    let owner = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions().get(id).await.unwrap().client_id
    };
    let refused = kit
        .services
        .subscriptions()
        .drop_connections(id, Actor::Client(owner))
        .await;
    assert!(matches!(refused, Err(ServiceError::Forbidden)));
    assert!(kit.remna.calls_of("drop_connections").is_empty());
    let missing = kit
        .services
        .subscriptions()
        .drop_connections(SubscriptionId(id.0 + 100), Actor::Admin(AdminId(1)))
        .await;
    assert!(missing.is_err());
    kit.db.cleanup().await;
}
