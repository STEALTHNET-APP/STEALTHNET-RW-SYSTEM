use super::fixtures::*;
use crate::testing::empty_test_store;
use crate::*;
use chrono::{DateTime, Utc};
use sn_domain::ids::SubscriptionId;
use sn_domain::subscription::SubscriptionKind;
use std::borrow::Cow;

const DEVICES_BY_PLACE: i64 = 1_590;
const SUBSCRIPTION_DEVICE_PRICE: i64 = 1791;
const AUTORENEW_PERIOD_PINNED: i64 = 1745;
const OWN_SUBSCRIPTIONS: i64 = 1763;

async fn subscriber(db: &mut impl Db) -> SubscriptionId {
    let client = client(db, &Person::NOBODY).await;
    subscription(
        db,
        client,
        Sub {
            kind: SubscriptionKind::Paid,
            status: None,
            expire_at: None,
            connected: false,
        },
    )
    .await
}

async fn suspicion(db: &mut impl Db, score: i32, reasons: &[(&str, i32)]) -> SubscriptionId {
    let id = subscriber(db).await;
    let reasons: Vec<serde_json::Value> = reasons
        .iter()
        .map(|(kind, points)| {
            serde_json::json!({ "kind": kind, "points": points, "text": kind, "details": {} })
        })
        .collect();
    sqlx::query(
        "INSERT INTO antishare_cases (subscription_id, score, reasons, first_at, last_at) \
         VALUES ($1, $2, $3, now(), now())",
    )
    .bind(id.0)
    .bind(score)
    .bind(serde_json::Value::Array(reasons.clone()))
    .execute(db.conn())
    .await
    .unwrap();
    for reason in &reasons {
        let kind = reason["kind"].as_str().unwrap();
        if kind == "repeats" {
            continue;
        }
        sqlx::query(
            "INSERT INTO antishare_episodes (subscription_id, kind, started_at, ended_at) \
             VALUES ($1, $2, now(), now())",
        )
        .bind(id.0)
        .bind(kind)
        .execute(db.conn())
        .await
        .unwrap();
    }
    id
}

async fn change(db: &mut impl Db, id: SubscriptionId, what: &str) {
    sqlx::query(&format!(
        "UPDATE antishare_cases SET {what} WHERE subscription_id = $1"
    ))
    .bind(id.0)
    .execute(db.conn())
    .await
    .unwrap();
}

async fn left(db: &mut impl Db, id: SubscriptionId) -> Option<(i32, String)> {
    sqlx::query_as(
        "SELECT score, coalesce((SELECT string_agg(r ->> 'kind', ' ' ORDER BY n) \
             FROM jsonb_array_elements(reasons) WITH ORDINALITY AS x (r, n)), '') \
         FROM antishare_cases WHERE subscription_id = $1",
    )
    .bind(id.0)
    .fetch_optional(db.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn при_обновлении_уходят_подозрения_по_одинаковому_устройству() {
    let Some(db) = empty_test_store().await else {
        return;
    };
    let old = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| {
                    m.version < DEVICES_BY_PLACE
                        || [
                            SUBSCRIPTION_DEVICE_PRICE,
                            AUTORENEW_PERIOD_PINNED,
                            OWN_SUBSCRIPTIONS,
                        ]
                        .contains(&m.version)
                })
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    old.run(db.store.pool()).await.unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let alone = suspicion(&mut conn, 90, &[("device", 90)]).await;
    let hosted = suspicion(&mut conn, 91, &[("device", 90), ("hosting", 8)]).await;
    let warned_before = suspicion(&mut conn, 70, &[("device", 70)]).await;
    change(&mut conn, warned_before, "warned_at = now()").await;
    let mixed = suspicion(
        &mut conn,
        99,
        &[
            ("device", 90),
            ("countries", 70),
            ("networks", 45),
            ("repeats", 30),
            ("hosting", 8),
        ],
    )
    .await;
    let weak = suspicion(&mut conn, 92, &[("device", 90), ("countries", 25)]).await;
    let foreign = suspicion(&mut conn, 85, &[("networks", 85)]).await;
    let decided = suspicion(&mut conn, 70, &[("device", 70)]).await;
    change(
        &mut conn,
        decided,
        "decision = 'dismissed', decided_at = now()",
    )
    .await;
    for id in [alone, mixed] {
        sqlx::query("INSERT INTO antishare_devices (device, subscription_id) VALUES ('0a1b', $1)")
            .bind(id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO antishare_state (id, since, devices_at) VALUES (1, now(), now())")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);

    db.store.migrate().await.unwrap();

    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(left(&mut conn, alone).await, None);
    assert_eq!(left(&mut conn, hosted).await, Some((0, String::new())));
    assert_eq!(
        left(&mut conn, warned_before).await,
        Some((0, String::new()))
    );
    assert_eq!(
        left(&mut conn, mixed).await,
        Some((89, "countries networks repeats hosting".into()))
    );
    assert_eq!(left(&mut conn, weak).await, Some((25, "countries".into())));
    assert_eq!(
        left(&mut conn, foreign).await,
        Some((85, "networks".into()))
    );
    assert_eq!(left(&mut conn, decided).await, Some((70, "device".into())));
    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT kind FROM antishare_episodes ORDER BY kind")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(kinds, ["countries", "hosting", "networks"]);
    let devices: i64 = sqlx::query_scalar("SELECT count(*) FROM antishare_devices")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(devices, 0);
    let (since, checked): (Option<DateTime<Utc>>, Option<DateTime<Utc>>) =
        sqlx::query_as("SELECT since, devices_at FROM antishare_state")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert!(since.is_some());
    assert_eq!(checked, None);
    drop(conn);
    db.cleanup().await;
}
