use crate::checkout::testkit::*;
use crate::referral_network::{
    ACTIVE, BRANCH_MAX, Branch, CHILDREN, MORE, NODES_MAX, Network, NetworkNode,
};
use sn_domain::ids::ClientId;
use sn_store::{Db, NetworkState};
use std::collections::HashSet;
use std::time::{Duration, Instant};

async fn link(kit: &Kit, client: ClientId, referrer: ClientId) {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.referrals().set(client, referrer, None).await.unwrap();
}

fn ids(nodes: &[NetworkNode]) -> Vec<ClientId> {
    nodes.iter().map(|node| node.client.client_id).collect()
}

async fn around(kit: &Kit, id: ClientId) -> Network {
    kit.services
        .referral_network()
        .around(id, true)
        .await
        .unwrap()
}

#[tokio::test]
async fn видно_кто_пригласил_и_три_уровня_вниз() {
    let Some(kit) = kit().await else { return };
    let mut line = Vec::new();
    for n in 0..7 {
        line.push(client(&kit.services, 9_100 + n).await);
    }
    for pair in line.windows(2) {
        link(&kit, pair[1], pair[0]).await;
    }
    let side = client(&kit.services, 9_150).await;
    link(&kit, side, line[2]).await;

    let network = around(&kit, line[2]).await;
    assert_eq!(ids(&network.above), vec![line[0], line[1]]);
    assert!(!network.looped);
    assert!(!network.above_more);
    assert_eq!(
        network
            .nodes
            .iter()
            .map(|node| (node.client.client_id, node.parent, node.invited))
            .collect::<Vec<_>>(),
        vec![
            (line[2], None, 2),
            (line[3], Some(line[2]), 1),
            (side, Some(line[2]), 0),
            (line[4], Some(line[3]), 1),
            (line[5], Some(line[4]), 1),
        ],
        "сначала те, кто сам приглашает; глубже трёх уровней не грузим"
    );
    assert!(network.nodes.iter().all(|node| node.earned.is_some()));
    let closed = kit
        .services
        .referral_network()
        .around(line[2], false)
        .await
        .unwrap();
    assert!(closed.nodes.iter().all(|node| node.earned.is_none()));
    assert!(closed.above.iter().all(|node| node.earned.is_none()));
    assert!(closed.nodes.iter().all(|node| node.paid.is_none()));
    assert!(
        closed
            .nodes
            .iter()
            .all(|node| node.state == NetworkState::Empty)
    );
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        for (id, status) in [(line[3], "active"), (line[4], "expired"), (side, "active")] {
            sqlx::query(
                "INSERT INTO subscriptions (client_id, kind, status) VALUES ($1, 'trial', $2)",
            )
            .bind(id.0)
            .bind(status)
            .execute(conn.conn())
            .await
            .unwrap();
        }
        sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
            .bind(side.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    assert_eq!(
        around(&kit, line[2])
            .await
            .nodes
            .iter()
            .map(|node| node.state)
            .collect::<Vec<_>>(),
        vec![
            NetworkState::Empty,
            NetworkState::Active,
            NetworkState::Blocked,
            NetworkState::Ended,
            NetworkState::Empty,
        ]
    );

    let active = kit
        .services
        .referral_network()
        .most_active(0, false)
        .await
        .unwrap();
    assert_eq!(active.nodes[0].client.client_id, line[2]);
    assert_eq!(active.nodes.len(), 6);
    assert_eq!(active.next, None);
    assert!(
        kit.services
            .referral_network()
            .around(ClientId(999_999), false)
            .await
            .is_err()
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn круговые_приглашения_не_вешают_запрос() {
    let Some(kit) = kit().await else { return };
    let a = client(&kit.services, 9_201).await;
    let b = client(&kit.services, 9_202).await;
    let c = client(&kit.services, 9_203).await;
    let tail = client(&kit.services, 9_204).await;
    link(&kit, b, a).await;
    link(&kit, c, b).await;
    link(&kit, a, c).await;
    link(&kit, tail, a).await;

    let whole = tokio::time::timeout(Duration::from_secs(10), around(&kit, a))
        .await
        .unwrap();
    assert!(whole.looped);
    let shown = ids(&whole.nodes);
    assert_eq!(shown.iter().collect::<HashSet<_>>().len(), shown.len());
    assert_eq!(shown, vec![a, b, tail, c]);
    assert_eq!(ids(&whole.above), vec![b, c]);

    let size = kit.services.referral_network().branch(a).await.unwrap();
    assert_eq!(
        size,
        Branch {
            people: 3,
            more: false
        }
    );

    let outside = around(&kit, tail).await;
    assert!(outside.looped);
    assert_eq!(ids(&outside.nodes), vec![tail]);
    assert_eq!(ids(&outside.above), vec![b, c, a]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сеть_на_сто_тысяч_отдаётся_частями_и_быстро() {
    let Some(kit) = kit().await else { return };
    let root = client(&kit.services, 9_301).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO clients (locale, registration_source) \
             SELECT locale, registration_source FROM clients CROSS JOIN generate_series(1, 100000) WHERE id = $1",
        )
        .bind(root.0)
        .execute(conn.conn())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO referral_links (client_id, referrer_id) \
             SELECT id, CASE WHEN id <= $1 + 40000 THEN $1 ELSE $1 + (id - $1) / 400 END \
             FROM clients WHERE id > $1",
        )
        .bind(root.0)
        .execute(conn.conn())
        .await
        .unwrap();
        sqlx::query("ANALYZE clients, referral_links")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let started = Instant::now();
    let network = around(&kit, root).await;
    let took = started.elapsed();
    let shown = i64::try_from(network.nodes.len()).unwrap();
    assert!(shown > CHILDREN * 3 && shown <= NODES_MAX, "{shown}");
    assert_eq!(network.nodes[0].invited, 40_000);
    assert_eq!(network.loaded[&root], CHILDREN);
    assert!(took < Duration::from_secs(5), "{took:?}");

    let ops = kit.services.referral_network();
    let started = Instant::now();
    let more = ops.children(root, CHILDREN, false).await.unwrap();
    assert_eq!(more.nodes.len(), MORE as usize);
    assert_eq!(more.next, Some(CHILDREN + MORE));
    let first: HashSet<ClientId> = ids(&network.nodes).into_iter().collect();
    assert!(
        ids(&more.nodes).iter().all(|id| !first.contains(id)),
        "догрузка не повторяет показанных"
    );
    assert_eq!(
        ops.branch(root).await.unwrap(),
        Branch {
            people: BRANCH_MAX,
            more: true
        }
    );
    let active = ops.most_active(0, true).await.unwrap();
    assert_eq!(active.nodes.len(), ACTIVE as usize);
    assert_eq!(active.nodes[0].client.client_id, root);
    assert_eq!(active.next, Some(ACTIVE));
    let took = started.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    kit.db.cleanup().await;
}
