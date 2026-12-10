use super::*;
use crate::checkout::testkit::{Kit, kit};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const LONG: Duration = Duration::from_secs(120);
const CLIENT_IPS: [&str; 3] = ["203.0.113.7", "2001:db8::17", "198.51.100.77"];

async fn put(kit: &Kit, scope: &str, data: Value, days: i32) -> i64 {
    let kind = match scope {
        "node" => Some("node"),
        "service" => None,
        _ => Some("user"),
    };
    let payload = json!({ "scope": scope, "event": format!("{scope}.test"), "data": data });
    sqlx::query_scalar(
        "INSERT INTO remna_events \
             (body_sha256, scope, event, occurred_at, subject_kind, subject_id, payload, received_at) \
         VALUES (decode(md5(random()::text), 'hex'), $1, $1 || '.test', now() - make_interval(days => $4), \
                 $2, '1', $3, now() - make_interval(days => $4)) RETURNING id",
    )
    .bind(scope)
    .bind(kind)
    .bind(payload)
    .bind(days)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap()
}

fn device(ip: Value) -> Value {
    json!({
        "user": { "id": 1, "username": "sn_x" },
        "hwidUserDevice": { "hwid": "hw-1", "platform": "iOS", "userAgent": "Happ/3.2.1", "requestIp": ip },
    })
}

fn report(ip: &str) -> Value {
    json!({
        "node": { "name": "NL-2" },
        "user": { "id": 1 },
        "report": { "actionReport": { "blocked": true, "ip": ip, "blockDuration": 3600 } },
    })
}

fn node() -> Value {
    json!({ "uuid": "00000000-0000-4000-8000-000000000002", "name": "NL-2", "address": "192.0.2.22" })
}

async fn stored(kit: &Kit) -> BTreeMap<i64, Value> {
    sqlx::query_as::<_, (i64, Value)>("SELECT id, payload FROM remna_events")
        .fetch_all(kit.services.store().pool())
        .await
        .unwrap()
        .into_iter()
        .collect()
}

fn without_addresses(rows: &BTreeMap<i64, Value>) -> BTreeMap<i64, Value> {
    let mut rows = rows.clone();
    for payload in rows.values_mut() {
        for (parent, key) in [
            ("/data/hwidUserDevice", "requestIp"),
            ("/data/report/actionReport", "ip"),
        ] {
            if let Some(map) = payload.pointer_mut(parent).and_then(Value::as_object_mut) {
                map.remove(key);
            }
        }
    }
    rows
}

#[tokio::test]
async fn прежние_записи_чистятся_от_адресов_пачками_и_после_перезапуска() {
    let Some(kit) = kit().await else { return };
    for _ in 0..3 {
        put(&kit, "user_hwid_devices", device(json!(CLIENT_IPS[0])), 1).await;
        put(&kit, "node", node(), 1).await;
        put(&kit, "user_hwid_devices", device(json!(CLIENT_IPS[1])), 1).await;
        put(&kit, "torrent_blocker", report(CLIENT_IPS[2]), 1).await;
        put(
            &kit,
            "user",
            json!({ "user": { "id": 1, "username": "sn_x" }, "meta": null }),
            1,
        )
        .await;
    }
    put(&kit, "user_hwid_devices", device(Value::Null), 1).await;
    put(&kit, "user_hwid_devices", json!({ "error": "сбой" }), 1).await;
    put(&kit, "torrent_blocker", Value::Null, 1).await;
    put(
        &kit,
        "service",
        json!({ "loginAttempt": { "username": "admin", "ip": "192.0.2.50" } }),
        1,
    )
    .await;
    let before = stored(&kit).await;
    let expected = without_addresses(&before);

    let first = sweep(&kit.services, 4, Duration::ZERO).await.unwrap();
    assert_eq!(first.scrubbed, 3);
    assert!(first.more);
    let halfway = stored(&kit).await;
    assert_ne!(halfway, before);
    assert_ne!(halfway, expected);

    let rest = sweep(&kit.services, 4, LONG).await.unwrap();
    assert!(!rest.more);
    assert_eq!(rest.scrubbed, 7);
    assert_eq!(rest.expired, 0);
    let after = stored(&kit).await;
    assert_eq!(after, expected);
    let text = serde_json::to_string(&after).unwrap();
    assert!(CLIENT_IPS.iter().all(|ip| !text.contains(ip)));
    assert!(text.contains("192.0.2.22"));
    assert!(text.contains("192.0.2.50"));

    assert_eq!(
        sweep(&kit.services, 4, LONG).await.unwrap(),
        SweepRun::default()
    );
    assert_eq!(stored(&kit).await, expected);

    put(&kit, "user_hwid_devices", device(json!(CLIENT_IPS[0])), 0).await;
    let returned = sweep(&kit.services, 4, LONG).await.unwrap();
    assert_eq!(returned.scrubbed, 1);
    let text = serde_json::to_string(&stored(&kit).await).unwrap();
    assert!(!text.contains(CLIENT_IPS[0]));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn записи_о_клиентах_живут_девяносто_дней_а_история_нод_остаётся() {
    let Some(kit) = kit().await else { return };
    let mut kept = Vec::new();
    for _ in 0..4 {
        put(&kit, "user", json!({ "user": { "id": 1 } }), 400).await;
        kept.push(put(&kit, "node", node(), 400).await);
        put(&kit, "user_hwid_devices", device(json!(CLIENT_IPS[0])), 91).await;
        put(&kit, "torrent_blocker", report(CLIENT_IPS[2]), 91).await;
        kept.push(put(&kit, "service", json!({ "panelVersion": "3.4.11" }), 400).await);
    }
    kept.push(put(&kit, "user", json!({ "user": { "id": 1 } }), 89).await);
    kept.push(put(&kit, "node", node(), 200).await);
    kept.push(put(&kit, "user_hwid_devices", device(Value::Null), 0).await);

    let first = sweep(&kit.services, 5, Duration::ZERO).await.unwrap();
    assert_eq!(first.expired, 3);
    assert!(first.more);
    let rest = sweep(&kit.services, 5, LONG).await.unwrap();
    assert_eq!(rest.expired, 9);
    assert!(!rest.more);
    assert_eq!(stored(&kit).await.into_keys().collect::<Vec<_>>(), kept);
    let idle = sweep(&kit.services, 5, LONG).await.unwrap();
    assert_eq!((idle.expired, idle.scrubbed), (0, 0));
    assert_eq!(stored(&kit).await.len(), kept.len());

    sqlx::query("UPDATE remna_events SET received_at = received_at - interval '2 days'")
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    assert_eq!(sweep(&kit.services, 5, LONG).await.unwrap().expired, 1);
    assert_eq!(stored(&kit).await.len(), kept.len() - 1);
    kit.db.cleanup().await;
}
