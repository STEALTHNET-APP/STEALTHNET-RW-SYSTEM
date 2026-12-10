use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use chrono::{DateTime, Duration, SubsecRound, Utc};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::subscription::SubscriptionKind;
use std::net::IpAddr;
use uuid::Uuid;

const NODE_A: Uuid = Uuid::from_u128(0xa);
const NODE_B: Uuid = Uuid::from_u128(0xb);

fn ip(raw: &str) -> IpAddr {
    raw.parse().unwrap()
}

fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(0)
}

async fn owner(db: &mut impl Db) -> (ClientId, SubscriptionId) {
    let client = client(db, &Person::NOBODY).await;
    let id = subscription(
        db,
        client,
        Sub {
            kind: SubscriptionKind::Paid,
            status: None,
            expire_at: None,
            connected: false,
        },
    )
    .await;
    (client, id)
}

fn seen(subscription_id: SubscriptionId, raw: &str, node: Uuid, at: DateTime<Utc>) -> SeenIp {
    SeenIp {
        subscription_id,
        ip: ip(raw),
        node,
        at,
    }
}

async fn versions(db: &mut impl Db) -> Vec<String> {
    sqlx::query_scalar("SELECT xmin::text || ctid::text FROM client_ips ORDER BY ip")
        .fetch_all(db.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn история_не_переписывает_то_в_чём_ничего_не_изменилось() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (client, id) = owner(&mut conn).await;
    let start = now();
    let cutoff = start - Duration::days(14);
    let first = [
        seen(id, "192.0.2.10", NODE_A, start),
        seen(id, "192.0.2.10", NODE_B, start + Duration::seconds(5)),
        seen(id, "2001:db8::10", NODE_A, start),
    ];
    assert_eq!(conn.client_ips().record(&first, cutoff).await.unwrap(), 2);
    let before = versions(&mut conn).await;

    let soon = start + Duration::minutes(5);
    let again = [
        seen(id, "192.0.2.10", NODE_A, soon),
        seen(id, "2001:db8::10", NODE_A, soon),
    ];
    assert_eq!(conn.client_ips().record(&again, cutoff).await.unwrap(), 0);
    assert_eq!(versions(&mut conn).await, before);

    let found = conn.client_ips().by_client(client, cutoff).await.unwrap();
    assert_eq!(found.len(), 2);
    let v4 = found.iter().find(|f| f.ip == ip("192.0.2.10")).unwrap();
    assert_eq!(v4.client_id, client);
    assert_eq!(v4.subscription_id, id);
    assert_eq!(v4.nodes, vec![NODE_A, NODE_B]);
    assert_eq!(v4.first_seen_at, start);
    assert_eq!(v4.last_seen_at, start + Duration::seconds(5));

    let later = start + Duration::hours(2);
    let moved = [
        seen(id, "192.0.2.10", NODE_A, later),
        seen(id, "2001:db8::10", NODE_B, soon),
    ];
    assert_eq!(conn.client_ips().record(&moved, cutoff).await.unwrap(), 2);
    let found = conn.client_ips().by_subscription(id, cutoff).await.unwrap();
    assert_eq!(found[0].ip, ip("192.0.2.10"));
    assert_eq!(found[0].last_seen_at, later);
    assert_eq!(found[0].nodes, vec![NODE_A, NODE_B]);
    assert_eq!(found[1].nodes, vec![NODE_A, NODE_B]);
    assert_eq!(found[1].last_seen_at, soon);
}

#[tokio::test]
async fn старые_адреса_удаляются_а_показ_не_выходит_за_срок() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (_, id) = owner(&mut conn).await;
    let now = now();
    let keep = Duration::days(14);
    let long_ago = now - Duration::days(40);
    conn.client_ips()
        .record(
            &[
                seen(id, "192.0.2.1", NODE_A, long_ago),
                seen(id, "192.0.2.2", NODE_A, long_ago),
                seen(id, "192.0.2.3", NODE_A, now - Duration::days(13)),
            ],
            long_ago - keep,
        )
        .await
        .unwrap();
    conn.client_ips()
        .record(&[seen(id, "192.0.2.2", NODE_A, now)], long_ago - keep)
        .await
        .unwrap();

    let cutoff = now - keep;
    let shown = conn.client_ips().by_subscription(id, cutoff).await.unwrap();
    assert_eq!(
        shown.iter().map(|s| s.ip).collect::<Vec<_>>(),
        vec![ip("192.0.2.2"), ip("192.0.2.3")]
    );
    assert_eq!(shown[0].first_seen_at, cutoff);

    assert_eq!(conn.client_ips().prune(cutoff, 100).await.unwrap(), 1);
    assert_eq!(conn.client_ips().prune(cutoff, 100).await.unwrap(), 0);

    let later = now + Duration::hours(3);
    conn.client_ips()
        .record(&[seen(id, "192.0.2.2", NODE_A, later)], later - keep)
        .await
        .unwrap();
    let first: DateTime<Utc> =
        sqlx::query_scalar("SELECT first_seen_at FROM client_ips WHERE ip = '192.0.2.2'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(first, later - keep);
}

#[tokio::test]
async fn удаление_клиента_стирает_его_адреса_и_новые_не_пишутся() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (gone, gone_sub) = owner(&mut conn).await;
    let (_, kept_sub) = owner(&mut conn).await;
    let at = now();
    let cutoff = at - Duration::days(14);
    let rows = [
        seen(gone_sub, "192.0.2.1", NODE_A, at),
        seen(kept_sub, "192.0.2.1", NODE_A, at),
    ];
    assert_eq!(conn.client_ips().record(&rows, cutoff).await.unwrap(), 2);
    conn.subscriptions().end(gone_sub, at).await.unwrap();
    conn.clients().soft_delete(gone).await.unwrap();
    conn.clients().purge(&[gone]).await.unwrap();

    assert!(
        conn.client_ips()
            .by_client(gone, cutoff)
            .await
            .unwrap()
            .is_empty()
    );
    let left: Vec<i64> = sqlx::query_scalar("SELECT subscription_id FROM client_ips")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert_eq!(left, vec![kept_sub.0]);

    let unknown = SubscriptionId(kept_sub.0 + 1_000);
    let late = [
        seen(gone_sub, "192.0.2.5", NODE_A, at),
        seen(unknown, "192.0.2.6", NODE_A, at),
    ];
    assert_eq!(conn.client_ips().record(&late, cutoff).await.unwrap(), 0);
}

#[tokio::test]
async fn по_адресу_и_подсети_находятся_клиенты() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let at = now();
    let cutoff = at - Duration::days(14);
    let (first, a) = owner(&mut conn).await;
    let (second, b) = owner(&mut conn).await;
    conn.client_ips()
        .record(
            &[
                seen(a, "192.0.2.1", NODE_A, at),
                seen(b, "192.0.2.1", NODE_A, at),
                seen(b, "192.0.2.200", NODE_A, at),
                seen(b, "198.51.100.1", NODE_A, at),
                seen(b, "2001:db8:1::5", NODE_A, at),
                seen(a, "198.51.100.1", NODE_A, at - Duration::days(20)),
            ],
            cutoff,
        )
        .await
        .unwrap();

    let exact = conn
        .client_ips()
        .by_network(ip("192.0.2.1"), 32, cutoff, 100)
        .await
        .unwrap();
    assert_eq!(
        exact.iter().map(|e| e.client_id).collect::<Vec<_>>(),
        vec![first, second]
    );
    let subnet = conn
        .client_ips()
        .by_network(ip("192.0.2.77"), 24, cutoff, 100)
        .await
        .unwrap();
    assert_eq!(subnet.len(), 3);
    let v6 = conn
        .client_ips()
        .by_network(ip("2001:db8:1::"), 48, cutoff, 100)
        .await
        .unwrap();
    assert_eq!(v6.len(), 1);

    let shared = conn
        .client_ips()
        .clients_on(
            &[ip("192.0.2.1"), ip("198.51.100.1"), ip("203.0.113.1")],
            cutoff,
        )
        .await
        .unwrap();
    assert_eq!(shared.get(&ip("192.0.2.1")), Some(&2));
    assert_eq!(shared.get(&ip("198.51.100.1")), Some(&1));
    assert_eq!(shared.get(&ip("203.0.113.1")), None);
}

#[tokio::test]
async fn на_адресах_и_в_подсетях_считаются_разные_клиенты() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let at = now();
    let cutoff = at - Duration::days(14);
    let (first, a) = owner(&mut conn).await;
    let second_of_first = subscription(
        &mut conn,
        first,
        Sub {
            kind: SubscriptionKind::Trial,
            status: None,
            expire_at: None,
            connected: false,
        },
    )
    .await;
    let (second, b) = owner(&mut conn).await;
    let (_, gone) = owner(&mut conn).await;
    conn.client_ips()
        .record(
            &[
                seen(a, "192.0.2.1", NODE_A, at),
                seen(second_of_first, "192.0.2.1", NODE_A, at),
                seen(b, "192.0.2.1", NODE_A, at),
                seen(gone, "192.0.2.1", NODE_A, at - Duration::days(20)),
                seen(b, "192.0.2.2", NODE_A, at),
                seen(a, "2001:db8:1:2::1", NODE_A, at),
                seen(b, "2001:db8:1:2:ffff:ffff:ffff:ffff", NODE_A, at),
                seen(b, "2001:db8:1:3::", NODE_A, at),
            ],
            cutoff,
        )
        .await
        .unwrap();
    conn.client_ips()
        .record(
            &[seen(gone, "192.0.2.1", NODE_A, cutoff - Duration::days(1))],
            cutoff - Duration::days(2),
        )
        .await
        .unwrap();

    let found = conn
        .client_ips()
        .clients_between(
            &[
                (ip("192.0.2.1"), ip("192.0.2.1")),
                (ip("203.0.113.1"), ip("203.0.113.1")),
                (ip("2001:db8:1:2::"), ip("2001:db8:1:2:ffff:ffff:ffff:ffff")),
                (ip("192.0.2.0"), ip("192.0.2.255")),
                (ip("192.0.2.2"), ip("192.0.2.2")),
            ],
            cutoff,
        )
        .await
        .unwrap();
    assert_eq!(found, [2, 0, 2, 2, 1]);
    assert!(
        conn.client_ips()
            .clients_between(&[], cutoff)
            .await
            .unwrap()
            .is_empty()
    );

    let mut own = conn
        .client_ips()
        .by_subscriptions(&[a, gone], cutoff)
        .await
        .unwrap();
    own.sort_by_key(|seen| seen.ip);
    assert_eq!(
        own.iter()
            .map(|seen| (seen.client_id, seen.subscription_id, seen.ip))
            .collect::<Vec<_>>(),
        [
            (first, a, ip("192.0.2.1")),
            (first, a, ip("2001:db8:1:2::1"))
        ]
    );
    let all = conn
        .client_ips()
        .by_subscriptions(&[a, b, second_of_first], cutoff)
        .await
        .unwrap();
    assert_eq!(
        all.iter().filter(|seen| seen.client_id == second).count(),
        4
    );
    assert_eq!(all.len(), 7);
}

#[test]
fn адрес_не_попадает_в_отладочный_вывод() {
    let at = now();
    let shown = format!(
        "{:?} {:?}",
        seen(SubscriptionId(7), "192.0.2.44", NODE_A, at),
        ClientIp {
            subscription_id: SubscriptionId(7),
            client_id: ClientId(8),
            ip: ip("192.0.2.44"),
            nodes: vec![NODE_A],
            first_seen_at: at,
            last_seen_at: at,
        }
    );
    assert!(!shown.contains("192.0.2.44"), "{shown}");
}

#[tokio::test]
async fn базу_сетей_загружает_кто_то_один() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let at = now();
    let far = at + Duration::days(8);
    assert_eq!(conn.ip_book().record().await.unwrap(), None);
    let claimed = conn
        .ip_book()
        .claim(at, at + Duration::minutes(15), far)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.loaded_at, None);
    assert_eq!(
        conn.ip_book()
            .claim(at, at + Duration::minutes(15), far)
            .await
            .unwrap(),
        None
    );
    assert_eq!(conn.ip_book().data().await.unwrap(), None);

    conn.ip_book()
        .save(&NewIpBook {
            data: b"packed",
            source: "http://127.0.0.1/ip.gz",
            etag: Some("\"one\""),
            published_at: Some(at - Duration::days(1)),
            loaded_at: at,
            ranges: 10,
            networks: 3,
            next_check_at: at + Duration::days(7),
        })
        .await
        .unwrap();
    assert_eq!(
        conn.ip_book().data().await.unwrap(),
        Some((at, b"packed".to_vec()))
    );
    let due = at + Duration::days(7);
    assert!(
        conn.ip_book()
            .claim(due - Duration::minutes(1), due, far)
            .await
            .unwrap()
            .is_none()
    );
    let claimed = conn
        .ip_book()
        .claim(due, due + Duration::minutes(15), due + Duration::days(8))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.etag.as_deref(), Some("\"one\""));
    conn.ip_book()
        .checked(Some("не ответил"), due + Duration::hours(6))
        .await
        .unwrap();
    let record = conn.ip_book().record().await.unwrap().unwrap();
    assert_eq!(record.problem.as_deref(), Some("не ответил"));
    assert_eq!(record.loaded_at, Some(at));

    let back = at - Duration::days(30);
    assert!(
        conn.ip_book()
            .claim(back, back + Duration::minutes(15), back + Duration::days(8))
            .await
            .unwrap()
            .is_some(),
        "часы перевели назад: следующая проверка не должна ждать месяц"
    );
}

#[tokio::test]
async fn вся_история_читается_частями() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = now();
    let (first, paid) = owner(&mut conn).await;
    let (second, other) = owner(&mut conn).await;
    let trial = subscription(
        &mut conn,
        first,
        Sub {
            kind: SubscriptionKind::Trial,
            status: None,
            expire_at: None,
            connected: false,
        },
    )
    .await;
    let old = now - Duration::days(20);
    conn.client_ips()
        .record(
            &[
                seen(paid, "192.0.2.1", NODE_A, now),
                seen(paid, "192.0.2.2", NODE_A, old),
                seen(trial, "192.0.2.3", NODE_B, now),
                seen(other, "2001:db8::4", NODE_A, now - Duration::days(3)),
            ],
            old,
        )
        .await
        .unwrap();
    let mut reader = conn.client_ips().since(now - Duration::days(14));
    let mut parts = Vec::new();
    loop {
        let part = reader.next(2).await.unwrap();
        if part.is_empty() {
            break;
        }
        parts.push(part);
    }
    assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
    let mut found: Vec<(ClientId, String, DateTime<Utc>)> = parts
        .iter()
        .flatten()
        .map(|seen| (seen.client_id, seen.ip.to_string(), seen.last_seen_at))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            (first, "192.0.2.1".to_string(), now),
            (first, "192.0.2.3".into(), now),
            (second, "2001:db8::4".into(), now - Duration::days(3)),
        ]
    );
    assert!(!format!("{parts:?}").contains("192.0.2"));
    db.cleanup().await;
}
