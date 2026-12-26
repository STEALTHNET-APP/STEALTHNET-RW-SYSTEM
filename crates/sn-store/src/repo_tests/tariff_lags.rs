use super::fixtures;
use crate::testing::test_store;
use crate::*;
use sn_domain::ids::{RemnaUserId, SubscriptionId, TariffId};
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};

const TRAFFIC: TariffParts = TariffParts {
    traffic: true,
    reset: true,
    ..TariffParts::NONE
};
const DEVICES: TariffParts = TariffParts {
    devices: true,
    ..TariffParts::NONE
};
const SQUADS: TariffParts = TariffParts {
    squads: true,
    ..TariffParts::NONE
};
const RESET: TariffParts = TariffParts {
    reset: true,
    ..TariffParts::NONE
};

async fn tariffs(db: &mut Conn) -> [TariffId; 2] {
    let category = fixtures::category(db, "Обычные").await;
    let mut made = [TariffId(0); 2];
    for (tariff, name) in made.iter_mut().zip(["Базовый", "Премиум"]) {
        let mut form =
            fixtures::tariff(category, vec![fixtures::period(30, 300, 30_000, 200)], &[1]);
        form.name = name.into();
        *tariff = db.tariffs().create(&form).await.unwrap().id;
    }
    made
}

async fn held(db: &mut Conn, tariff: TariffId, number: i64) -> SubscriptionId {
    let client = fixtures::client(db, &fixtures::Person::NOBODY).await;
    let id = db
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: Some(tariff),
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap()
        .id;
    db.subscriptions()
        .link_remna(
            id,
            &RemnaLink {
                user_id: RemnaUserId(number),
                username: format!("client_{number}"),
                short_uuid: Some(format!("short{number}")),
            },
        )
        .await
        .unwrap();
    id
}

async fn lags(db: &mut Conn, tariff: TariffId) -> Vec<(SubscriptionId, TariffLag)> {
    let users = db
        .subscriptions()
        .linked_for_tariff(tariff, None)
        .await
        .unwrap();
    users
        .into_iter()
        .filter_map(|user| Some((user.id, user.lag?)))
        .collect()
}

async fn parts(db: &mut Conn, tariff: TariffId) -> Vec<(SubscriptionId, TariffParts)> {
    let lags = lags(db, tariff).await;
    lags.into_iter().map(|(id, lag)| (id, lag.parts)).collect()
}

#[tokio::test]
async fn пометка_копит_недошедшее_и_относится_к_одному_тарифу() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let [basic, premium] = tariffs(&mut conn).await;
    let first = held(&mut conn, basic, 1).await;
    let second = held(&mut conn, basic, 2).await;
    for missed in [
        vec![(second, TRAFFIC), (first, TRAFFIC)],
        vec![(first, DEVICES)],
    ] {
        conn.subscriptions()
            .mark_tariff_lags(basic, &missed)
            .await
            .unwrap();
    }
    assert_eq!(
        parts(&mut conn, basic).await,
        [(first, TRAFFIC.with(DEVICES)), (second, TRAFFIC)]
    );

    sqlx::query("UPDATE subscriptions SET tariff_id = $2 WHERE id = $1")
        .bind(first.0)
        .bind(premium.0)
        .execute(conn.conn())
        .await
        .unwrap();
    assert!(lags(&mut conn, premium).await.is_empty());
    for (tariff, missed) in [(premium, SQUADS), (basic, TRAFFIC)] {
        conn.subscriptions()
            .mark_tariff_lags(tariff, &[(first, missed)])
            .await
            .unwrap();
    }
    assert_eq!(parts(&mut conn, premium).await, [(first, SQUADS)]);

    for (forgotten, left) in [
        (DEVICES, vec![(second, TRAFFIC)]),
        (TariffParts::ALL, vec![]),
    ] {
        conn.subscriptions()
            .forget_tariff_parts(second, forgotten)
            .await
            .unwrap();
        assert_eq!(parts(&mut conn, basic).await, left);
    }

    sqlx::query("DELETE FROM subscriptions WHERE id = $1")
        .bind(first.0)
        .execute(conn.conn())
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM tariff_lags")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(left, 0);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn принятое_снимает_только_ту_пометку_которую_видели_перед_отправкой() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let [basic, _] = tariffs(&mut conn).await;
    let id = held(&mut conn, basic, 1).await;
    let whole = TRAFFIC.with(DEVICES);
    conn.subscriptions()
        .mark_tariff_lags(basic, &[(id, whole)])
        .await
        .unwrap();
    let seen = lags(&mut conn, basic).await;
    conn.subscriptions()
        .mark_tariff_lags(basic, &[(id, TRAFFIC)])
        .await
        .unwrap();
    conn.subscriptions().clear_tariff_lags(&seen).await.unwrap();
    let fresh = lags(&mut conn, basic).await[0].1;
    assert_eq!(fresh.parts, whole);

    let part = |parts| (id, TariffLag { parts, ..fresh });
    for (sent, left) in [(TRAFFIC, vec![part(DEVICES)]), (DEVICES, vec![])] {
        conn.subscriptions()
            .clear_tariff_lags(&[part(sent)])
            .await
            .unwrap();
        assert_eq!(lags(&mut conn, basic).await, left);
    }
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn новый_период_сброса_ждут_только_не_получившие_трафик() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let [basic, _] = tariffs(&mut conn).await;
    let first = held(&mut conn, basic, 1).await;
    let second = held(&mut conn, basic, 2).await;
    let volume = TRAFFIC.without(RESET);
    conn.subscriptions()
        .mark_tariff_lags(basic, &[(first, volume), (second, DEVICES)])
        .await
        .unwrap();
    let seen = lags(&mut conn, basic).await[0];
    conn.subscriptions().lag_behind_reset(basic).await.unwrap();
    assert_eq!(
        parts(&mut conn, basic).await,
        [(first, TRAFFIC), (second, DEVICES)]
    );
    conn.subscriptions()
        .clear_tariff_lags(&[seen])
        .await
        .unwrap();
    assert_eq!(parts(&mut conn, basic).await, [(second, DEVICES)]);
    drop(conn);
    db.cleanup().await;
}
