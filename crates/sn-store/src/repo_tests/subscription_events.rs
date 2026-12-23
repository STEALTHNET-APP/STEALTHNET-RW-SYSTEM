use crate::testing::test_store;
use crate::*;
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::events::{DomainEvent, SubscriptionEndReason, SubscriptionField};
use sn_domain::ids::{ClientId, RemnaUserId, SubscriptionId};
use sn_domain::subscription::{RemnaLink, RemnaMirror, SubscriptionStatus};

fn at(day: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, day, 9, 0, 0).unwrap()
}

fn mirror(expire: DateTime<Utc>, updated: DateTime<Utc>) -> RemnaMirror {
    RemnaMirror {
        status: Some(SubscriptionStatus::Active),
        expire_at: Some(expire),
        traffic_used_bytes: Some(10),
        traffic_limit_bytes: Some(1000),
        hwid_limit: Some(3),
        remna_updated_at: Some(updated),
        ..RemnaMirror::default()
    }
}

fn link(short: &str) -> RemnaLink {
    RemnaLink {
        user_id: RemnaUserId(1),
        username: "sn_1".into(),
        short_uuid: Some(short.into()),
    }
}

async fn client(store: &Store) -> ClientId {
    let id: i64 =
        sqlx::query_scalar("INSERT INTO clients (registration_source) VALUES ('bot') RETURNING id")
            .fetch_one(store.pool())
            .await
            .unwrap();
    ClientId(id)
}

async fn subscription(store: &Store, client: ClientId) -> SubscriptionId {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind) VALUES ($1, 'paid') RETURNING id",
    )
    .bind(client.0)
    .fetch_one(store.pool())
    .await
    .unwrap();
    SubscriptionId(id)
}

async fn module(store: &Store, id: &str, events: &[&str]) {
    let admin: i64 = sqlx::query_scalar(
        "INSERT INTO admins (email, password_hash, role) VALUES ($1, 'x', 'owner') RETURNING id",
    )
    .bind(id)
    .fetch_one(store.pool())
    .await
    .unwrap();
    let key: i64 = sqlx::query_scalar(
        "INSERT INTO api_keys (name, token_prefix, token_hash, permissions, created_by) \
         VALUES ($1, 'p', $2, '{clients_read}', $3) RETURNING id",
    )
    .bind(id)
    .bind(id.as_bytes())
    .bind(admin)
    .fetch_one(store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ext_modules (id, manifest, events, api_key_id, installed_by) VALUES ($1, '{}', $2, $3, $4)",
    )
    .bind(id)
    .bind(events)
    .bind(key)
    .bind(admin)
    .execute(store.pool())
    .await
    .unwrap();
}

async fn queued(store: &Store) -> Vec<(String, DomainEvent)> {
    let rows: Vec<(String, sqlx::types::Json<DomainEvent>)> =
        sqlx::query_as("SELECT module_id, payload FROM ext_module_deliveries ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    rows.into_iter().map(|(id, event)| (id, event.0)).collect()
}

async fn written(store: &Store) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM domain_events")
        .fetch_one(store.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn без_подписчика_изменения_и_окончание_в_события_не_пишутся() {
    let Some(db) = test_store().await else { return };
    let store = &db.store;
    module(store, "old", &["subscription_status_changed"]).await;
    let person = client(store).await;
    let sub = subscription(store, person).await;
    let mut conn = store.conn().await.unwrap();
    let mut subs = conn.subscriptions();
    subs.link_remna(sub, &link("a")).await.unwrap();
    assert!(
        subs.apply_mirror(sub, &mirror(at(20), at(1)))
            .await
            .unwrap()
    );
    assert!(
        subs.apply_mirror(sub, &mirror(at(25), at(2)))
            .await
            .unwrap()
    );
    subs.link_remna(sub, &link("b")).await.unwrap();
    assert!(
        subs.end_live(sub, at(3), SubscriptionEndReason::Deleted)
            .await
            .unwrap()
    );
    assert_eq!(written(store).await, 0);
    assert!(queued(store).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn подписанный_модуль_узнаёт_что_изменилось_и_чем_кончилось() {
    let Some(db) = test_store().await else { return };
    let store = &db.store;
    module(store, "old", &["subscription_status_changed"]).await;
    module(
        store,
        "fresh",
        &["subscription_changed", "subscription_ended"],
    )
    .await;
    let person = client(store).await;
    let sub = subscription(store, person).await;
    let mut conn = store.conn().await.unwrap();
    let mut subs = conn.subscriptions();
    subs.link_remna(sub, &link("a")).await.unwrap();
    subs.apply_mirror(sub, &mirror(at(20), at(1)))
        .await
        .unwrap();
    assert!(queued(store).await.is_empty());

    let used = RemnaMirror {
        traffic_used_bytes: Some(500),
        ..mirror(at(20), at(2))
    };
    subs.apply_mirror(sub, &used).await.unwrap();
    assert!(queued(store).await.is_empty());

    let wider = RemnaMirror {
        traffic_limit_bytes: Some(2000),
        hwid_limit: Some(5),
        ..mirror(at(25), at(3))
    };
    subs.apply_mirror(sub, &wider).await.unwrap();
    assert!(
        !subs
            .apply_mirror(sub, &mirror(at(11), at(1)))
            .await
            .unwrap()
    );
    subs.link_remna(sub, &link("b")).await.unwrap();
    subs.link_remna(sub, &link("b")).await.unwrap();
    assert!(
        subs.end_live(sub, at(4), SubscriptionEndReason::Deleted)
            .await
            .unwrap()
    );
    assert!(
        !subs
            .end_live(sub, at(5), SubscriptionEndReason::Deleted)
            .await
            .unwrap()
    );
    subs.apply_mirror(sub, &mirror(at(28), at(6)))
        .await
        .unwrap();

    let changed = |changed: Vec<SubscriptionField>| DomainEvent::SubscriptionChanged {
        subscription_id: sub,
        client_id: person,
        changed,
    };
    let expected = [
        changed(vec![
            SubscriptionField::ExpireAt,
            SubscriptionField::TrafficLimit,
            SubscriptionField::DeviceLimit,
        ]),
        changed(vec![SubscriptionField::Link]),
        DomainEvent::SubscriptionEnded {
            subscription_id: sub,
            client_id: person,
            reason: SubscriptionEndReason::Deleted,
        },
    ];
    assert_eq!(
        queued(store).await,
        expected.map(|event| ("fresh".to_string(), event))
    );
    db.cleanup().await;
}

#[tokio::test]
async fn закрытые_по_сроку_подписки_приходят_с_причиной() {
    let Some(db) = test_store().await else { return };
    let store = &db.store;
    module(store, "fresh", &["subscription_ended"]).await;
    let person = client(store).await;
    let past = subscription(store, person).await;
    let live = subscription(store, person).await;
    let mut conn = store.conn().await.unwrap();
    let mut subs = conn.subscriptions();
    let gone = RemnaMirror {
        status: Some(SubscriptionStatus::Expired),
        ..mirror(at(1), at(1))
    };
    subs.apply_mirror(past, &gone).await.unwrap();
    subs.apply_mirror(live, &mirror(at(28), at(1)))
        .await
        .unwrap();
    let ended = subs
        .end_expired(at(10), at(10) + Duration::hours(1), 50)
        .await
        .unwrap();
    assert_eq!(ended.len(), 1);
    assert_eq!(
        queued(store).await,
        [(
            "fresh".to_string(),
            DomainEvent::SubscriptionEnded {
                subscription_id: past,
                client_id: person,
                reason: SubscriptionEndReason::Expired,
            }
        )]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn удалённая_клиентом_подписка_приходит_один_раз() {
    let Some(db) = test_store().await else { return };
    let store = &db.store;
    module(store, "fresh", &["subscription_ended"]).await;
    let person = client(store).await;
    let sub = subscription(store, person).await;
    let mut conn = store.conn().await.unwrap();
    let mut subs = conn.subscriptions();
    assert!(subs.end_by_client(sub, at(4)).await.unwrap());
    assert!(!subs.end_by_client(sub, at(5)).await.unwrap());
    assert_eq!(
        queued(store).await,
        [(
            "fresh".to_string(),
            DomainEvent::SubscriptionEnded {
                subscription_id: sub,
                client_id: person,
                reason: SubscriptionEndReason::Deleted,
            }
        )]
    );
    db.cleanup().await;
}
