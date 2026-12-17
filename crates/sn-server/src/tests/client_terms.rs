use super::*;
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};
use sn_remnawave::fake::sample_user;
use sn_store::NewSubscription;

async fn held(h: &Http, client: ClientId, tariff: &Tariff) -> SubscriptionId {
    let user = sample_user(881, "sn_terms");
    h.remna.insert_user(user.clone());
    let mut conn = h.services().store().conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: Some(tariff.id),
            kind: SubscriptionKind::Paid,
            extra_devices: 2,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: RemnaUserId(881),
                username: user.username.clone(),
                short_uuid: Some(user.short_uuid.clone()),
            },
        )
        .await
        .unwrap();
    subscription.id
}

fn path_of(client: ClientId) -> String {
    format!("/api/admin/clients/{}/tariff-blocks", client.0)
}

async fn limits(h: &Http, token: &str, id: SubscriptionId, body: Value) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/subscriptions/{}/actions/limits", id.0),
        token,
        json!({ "limits": body }),
    )
    .await
}

#[tokio::test]
async fn запрет_тарифа_ставит_и_снимает_только_право_на_изменения_клиентов() {
    let Some(h) = http().await else { return };
    h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let client = h.client(8_600_001).await;
    let tariff = h.tariff().await;
    let body = json!({ "tariff_ids": [tariff.id], "reason": "Раздавал доступ" });

    let (status, view) = h
        .write(Method::POST, &path_of(client), &viewer, body.clone())
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{view}");
    let (status, view) = h
        .write(Method::POST, &path_of(client), &support, body)
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, view) = h.get(&path_of(client), &viewer).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["blocks"][0]["tariff_id"], json!(tariff.id), "{view}");
    assert_eq!(view["blocks"][0]["reason"], "Раздавал доступ");
    assert_eq!(view["blocks"][0]["admin"], "support@example.com");

    for (value, found) in [("true", 1), ("false", 0)] {
        let (status, page) = h
            .get(
                &format!("/api/admin/clients?tariff_blocked={value}"),
                &viewer,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["items"].as_array().unwrap().len(), found, "{page}");
    }

    let one = format!("{}/{}", path_of(client), tariff.id.0);
    for (token, expected) in [(&viewer, StatusCode::FORBIDDEN), (&support, StatusCode::OK)] {
        let (status, _, body) = h.send(Method::DELETE, &one, Some(token), None).await;
        assert_eq!(status, expected, "{body}");
    }
    let (_, view) = h.get(&path_of(client), &viewer).await;
    assert_eq!(view["blocks"], json!([]), "{view}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn свою_цену_устройств_ставит_только_право_на_деньги() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let client = h.client(8_600_002).await;
    let tariff = h.tariff().await;
    let id = held(&h, client, &tariff).await;

    for price in [json!(5_000), Value::Null] {
        let (status, body) = limits(&h, &support, id, json!({ "device_price": price })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, body) = limits(&h, &support, id, json!({ "extra_devices": 1 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = limits(&h, &owner, id, json!({ "device_price": 5_000 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut conn = h.services().store().conn().await.unwrap();
    let price = conn.subscriptions().get(id).await.unwrap().device_price;
    assert_eq!(price.map(|p| p.minor), Some(5_000));
    drop(conn);

    let (status, body) = limits(&h, &support, id, json!({ "extra_devices": 2 })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut conn = h.services().store().conn().await.unwrap();
    let price = conn.subscriptions().get(id).await.unwrap().device_price;
    assert_eq!(price.map(|p| p.minor), Some(5_000));
    drop(conn);
    h.db.cleanup().await;
}
