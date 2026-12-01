use super::*;
use sn_domain::subscription::{AutoRenewState, SubscriptionKind};
use sn_store::NewSubscription;

async fn subscription(h: &Http, client: ClientId, online_at: Option<DateTime<Utc>>, ended: bool) {
    let mut conn = h.services().store().conn().await.unwrap();
    let created = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: SubscriptionKind::Manual,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    sqlx::query(
        "UPDATE subscriptions SET online_at = $2, ended_at = CASE WHEN $3 THEN now() END WHERE id = $1",
    )
    .bind(created.id.0)
    .bind(online_at)
    .bind(ended)
    .execute(conn.conn())
    .await
    .unwrap();
}

fn row(list: &Value, client: ClientId) -> Value {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["client"]["id"] == client.0)
        .cloned()
        .unwrap_or_else(|| panic!("нет клиента {} в {list}", client.0))
}

fn seen(item: &Value) -> Option<DateTime<Utc>> {
    serde_json::from_value(item["seen_at"].clone()).unwrap()
}

#[tokio::test]
async fn список_клиентов_отдаёт_последний_онлайн_vpn_и_признак_онлайн() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let now = start();
    let online = h.client(5_300_000_001).await;
    subscription(&h, online, Some(now - Duration::minutes(5)), false).await;
    let recent = h.client(5_300_000_002).await;
    subscription(&h, recent, Some(now - Duration::days(1)), true).await;
    subscription(&h, recent, Some(now - Duration::days(2)), false).await;
    let edge = h.client(5_300_000_003).await;
    subscription(&h, edge, Some(now - Duration::minutes(16)), false).await;
    let never = h.client(5_300_000_004).await;
    subscription(&h, never, None, false).await;
    let bare = h.client(5_300_000_005).await;

    let (status, list) = h.get("/api/admin/clients?limit=50", &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");

    let item = row(&list, online);
    assert_eq!(item["online"], true, "{item}");
    assert_eq!(seen(&item), Some(now - Duration::minutes(5)));

    let item = row(&list, recent);
    assert_eq!(item["online"], false, "{item}");
    assert_eq!(seen(&item), Some(now - Duration::days(1)));

    let item = row(&list, edge);
    assert_eq!(item["online"], false, "{item}");
    assert_eq!(seen(&item), Some(now - Duration::minutes(16)));

    for client in [never, bare] {
        let item = row(&list, client);
        assert_eq!(item["online"], false, "{item}");
        assert!(item["seen_at"].is_null(), "{item}");
    }

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, list) = h.get("/api/admin/clients?limit=50", &support).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(row(&list, online)["online"], true);
    h.db.cleanup().await;
}
