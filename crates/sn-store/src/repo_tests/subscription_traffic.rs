use crate::testing::test_store;
use crate::*;
use chrono::{DateTime, TimeZone, Utc};
use sn_domain::ids::{ClientId, RemnaUserId, SubscriptionId};

const GB: i64 = 1 << 30;

fn at(day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, day, hour, 0, 0).unwrap()
}

async fn subscription(store: &Store, client: i64, used: i64, limit: Option<i64>) -> SubscriptionId {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, remna_user_id, status, expire_at, traffic_used_bytes, traffic_limit_bytes) \
         VALUES ($1, 'paid', (SELECT COALESCE(max(remna_user_id), 0) + 1 FROM subscriptions), 'active', '2030-01-01', $2, $3) \
         RETURNING id",
    )
    .bind(client)
    .bind(used)
    .bind(limit)
    .fetch_one(store.pool())
    .await
    .unwrap();
    SubscriptionId(id)
}

async fn client(store: &Store, telegram: &str) -> i64 {
    let id: i64 =
        sqlx::query_scalar("INSERT INTO clients (registration_source) VALUES ('bot') RETURNING id")
            .fetch_one(store.pool())
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO client_identities (client_id, kind, value) VALUES ($1, 'telegram', $2)",
    )
    .bind(id)
    .bind(telegram)
    .execute(store.pool())
    .await
    .unwrap();
    id
}

async fn read(store: &Store, id: SubscriptionId, user: i64, gb: i64, at: DateTime<Utc>) -> u64 {
    let mut conn = store.conn().await.unwrap();
    conn.subscription_traffic()
        .record(
            &[TrafficRead {
                subscription_id: id,
                remna_user_id: RemnaUserId(user),
                lifetime_bytes: u64::try_from(gb * GB).unwrap(),
            }],
            at,
        )
        .await
        .unwrap()
}

async fn spent(store: &Store, period: TrafficPeriod, now: DateTime<Utc>) -> Vec<(i64, i64)> {
    list(store, period, TrafficSort::Period, None, now)
        .await
        .items
        .iter()
        .map(|row| (row.client_id.0, row.period_bytes / GB))
        .collect()
}

async fn list(
    store: &Store,
    period: TrafficPeriod,
    sort: TrafficSort,
    search: Option<&str>,
    now: DateTime<Utc>,
) -> TrafficPage {
    let mut conn = store.conn().await.unwrap();
    conn.subscription_traffic()
        .page(
            &TrafficQuery {
                period,
                sort,
                ascending: false,
                search: search.map(str::to_string),
                offset: 0,
                limit: 50,
            },
            now,
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn расход_делится_по_дням_и_не_теряется_при_сбросе() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let one = client(store, "5400000001").await;
    let sub = subscription(store, one, 0, None).await;

    read(store, sub, 1, 100, at(1, 12)).await;
    assert_eq!(spent(store, TrafficPeriod::Month, at(1, 13)).await, []);
    read(store, sub, 1, 110, at(1, 18)).await;
    assert_eq!(
        spent(store, TrafficPeriod::Today, at(1, 19)).await,
        [(one, 10)]
    );

    read(store, sub, 1, 122, at(2, 6)).await;
    assert_eq!(
        spent(store, TrafficPeriod::Today, at(2, 7)).await,
        [(one, 6)]
    );
    assert_eq!(
        spent(store, TrafficPeriod::Week, at(2, 7)).await,
        [(one, 22)]
    );

    assert_eq!(
        read(store, sub, 1, 120, at(2, 5)).await,
        0,
        "старые данные не пишутся"
    );
    read(store, sub, 1, 121, at(2, 8)).await;
    assert_eq!(
        spent(store, TrafficPeriod::Week, at(2, 9)).await,
        [(one, 22)]
    );

    read(store, sub, 1, 2, at(2, 10)).await;
    read(store, sub, 1, 5, at(2, 11)).await;
    assert_eq!(
        spent(store, TrafficPeriod::Week, at(2, 12)).await,
        [(one, 27)]
    );
    assert_eq!(
        spent(store, TrafficPeriod::All, at(2, 12)).await,
        [(one, 127)]
    );

    assert_eq!(spent(store, TrafficPeriod::Today, at(3, 1)).await, []);
    assert_eq!(
        spent(store, TrafficPeriod::Week, at(8, 1)).await,
        [(one, 11)]
    );
    assert_eq!(spent(store, TrafficPeriod::Week, at(9, 1)).await, []);
    assert_eq!(
        spent(store, TrafficPeriod::Month, at(9, 1)).await,
        [(one, 27)]
    );

    for day in 3..=30 {
        read(store, sub, 1, 5 + i64::from(day), at(day, 0)).await;
    }
    let marks: i32 = sqlx::query_scalar("SELECT cardinality(marks) FROM subscription_traffic")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(marks, 30);
    db.cleanup().await;
}

#[tokio::test]
async fn сутки_начинаются_по_поясу_из_настроек() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES ('remnawave.utc_offset_minutes', '180') \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .execute(store.pool())
    .await
    .unwrap();
    let one = client(store, "5400000001").await;
    let sub = subscription(store, one, 0, None).await;
    read(store, sub, 1, 100, at(1, 20)).await;
    read(store, sub, 1, 110, at(1, 21)).await;
    read(store, sub, 1, 113, at(1, 22)).await;
    assert_eq!(
        spent(store, TrafficPeriod::Today, at(1, 22)).await,
        [(one, 3)]
    );
    assert_eq!(
        spent(store, TrafficPeriod::Today, at(2, 20)).await,
        [(one, 3)]
    );
    assert_eq!(spent(store, TrafficPeriod::Today, at(2, 21)).await, []);
    db.cleanup().await;
}

#[tokio::test]
async fn список_складывает_подписки_ищет_и_сортирует() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let one = client(store, "5400000001").await;
    let two = client(store, "5400000002").await;
    let gone = client(store, "5400000003").await;
    let first = subscription(store, one, 10 * GB, Some(100 * GB)).await;
    let second = subscription(store, one, 30 * GB, None).await;
    let third = subscription(store, two, 90 * GB, Some(100 * GB)).await;
    let deleted = subscription(store, gone, 0, None).await;
    let unread = subscription(store, two, 7 * GB, None).await;
    for (n, sub) in [first, second, third, deleted].into_iter().enumerate() {
        read(store, sub, n as i64 + 1, 50, at(1, 1)).await;
        read(store, sub, n as i64 + 1, 60 + n as i64, at(1, 2)).await;
    }
    sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
        .bind(gone)
        .execute(store.pool())
        .await
        .unwrap();

    let now = at(1, 3);
    let page = list(store, TrafficPeriod::Month, TrafficSort::Period, None, now).await;
    assert_eq!(
        (page.clients, page.bytes / GB, page.top_bytes / GB),
        (2, 33, 21)
    );
    let row = &page.items[0];
    assert_eq!(row.client_id, ClientId(one));
    assert_eq!((row.period_bytes / GB, row.total_bytes / GB), (21, 121));
    assert_eq!((row.subscriptions, row.total_partial), (2, false));
    assert_eq!(
        (row.used_bytes, row.limit_bytes),
        (Some(10 * GB), Some(100 * GB))
    );
    assert_eq!(row.telegram_id.as_deref(), Some("5400000001"));
    let other = &page.items[1];
    assert!(other.total_partial, "непрочитанная подписка {unread:?}");
    assert_eq!(other.total_bytes / GB, 69);

    let tight = list(store, TrafficPeriod::Month, TrafficSort::Limit, None, now).await;
    assert_eq!(tight.items[0].client_id, ClientId(two));
    let found = list(
        store,
        TrafficPeriod::Month,
        TrafficSort::Total,
        Some("5400000002"),
        now,
    )
    .await;
    assert_eq!(
        (found.clients, found.items[0].client_id),
        (1, ClientId(two))
    );

    let mut conn = store.conn().await.unwrap();
    let state = conn.subscription_traffic().state().await.unwrap();
    assert_eq!((state.live, state.waiting), (4, 1));
    assert_eq!(state.since, Some(at(1, 1)));
    drop(conn);
    db.cleanup().await;
}
