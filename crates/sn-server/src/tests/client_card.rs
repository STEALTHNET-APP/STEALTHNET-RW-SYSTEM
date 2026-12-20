use super::*;
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};
use sn_remnawave::fake::{sample_device, sample_user};
use sn_store::NewSubscription;

const USER: RemnaUserId = RemnaUserId(772);

async fn linked(h: &Http, client: ClientId) -> SubscriptionId {
    let user = sample_user(USER.0, "sn_card");
    h.remna.insert_user(user.clone());
    let mut device = sample_device(USER, "hw-1", start());
    device.user_agent = Some("python-requests/2.31.0".into());
    h.remna.add_device(device);
    let mut conn = h.services().store().conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: USER,
                username: user.username.clone(),
                short_uuid: Some(user.short_uuid.clone()),
            },
        )
        .await
        .unwrap();
    subscription.id
}

async fn act(h: &Http, token: &str, id: SubscriptionId, action: &str) -> (StatusCode, Value) {
    let path = format!("/api/admin/subscriptions/{}/actions/{action}", id.0);
    let (status, _, body) = h.send(Method::POST, &path, Some(token), None).await;
    (status, body)
}

async fn custom(h: &Http, owner: &str, email: &str, permissions: Value) -> String {
    let token = h.admin(email, AdminRole::Custom).await;
    let (status, me) = h.get("/api/admin/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let id = me["admin"]["admin_id"].as_i64().unwrap();
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            owner,
            json!({ "permissions": permissions }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    token
}

#[tokio::test]
async fn подробности_карточки_по_чтению_а_смена_паролей_по_изменениям() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(7_772).await;
    let id = linked(&h, client).await;
    let reader = custom(&h, &owner, "reader@example.com", json!(["clients_read"])).await;
    let stranger = custom(&h, &owner, "ads@example.com", json!(["utm"])).await;
    for action in ["devices", "removed-devices", "app-links"] {
        let (status, body) = act(&h, &reader, id, action).await;
        assert_eq!(status, StatusCode::OK, "{action}: {body}");
        let (status, body) = act(&h, &stranger, id, action).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action}: {body}");
    }
    for token in [&reader, &stranger] {
        let (status, body) = act(&h, token, id, "change-passwords").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    assert!(h.remna.calls_of("revoke_user").is_empty());

    let (status, body) = act(&h, &owner, id, "change-passwords").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "connections_dropped": true }));
    assert_eq!(
        h.remna.calls_of("revoke_user")[0]["request"],
        json!({ "revokeOnlyPasswords": true })
    );
    assert_eq!(h.remna.devices(USER).len(), 1);
    let (status, page) = h.get("/api/admin/audit", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let entry = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["action"] == "subscription.change_passwords")
        .unwrap();
    assert_eq!(entry["title"], "Сменены пароли подключения");
    h.db.cleanup().await;
}

#[tokio::test]
async fn отметка_приложения_видна_администратору_но_не_клиенту() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(7_772).await;
    let id = linked(&h, client).await;
    let (status, list) = act(&h, &owner, id, "devices").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list[0]["title"], "iPhone 15 Pro");
    assert_eq!(list[0]["agent"], "script");
    assert_eq!(list[0]["user_agent"], "python-requests/2.31.0");

    let token = h.client_token(client).await;
    let path = format!("/api/client/subscriptions/{}/devices", id.0);
    let (status, list) = h.get(&path, &token).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let keys: Vec<&String> = list[0].as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["added_at", "app", "hwid", "os_version", "platform", "title"]
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn в_истории_видно_кто_отключил_устройство() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(7_772).await;
    let id = linked(&h, client).await;
    let (status, list) = act(&h, &owner, id, "removed-devices").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list, json!([]));
    let (status, body) = act(&h, &owner, id, "disconnect-devices").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, list) = act(&h, &owner, id, "removed-devices").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "iPhone 15 Pro");
    assert_eq!(list[0]["by"], "admin");
    assert_eq!(list[0]["admin"], "owner@example.com");
    assert!(list[0].get("hwid").is_none());
    h.db.cleanup().await;
}

#[tokio::test]
async fn отключение_одного_устройства_без_изменения_подписки() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(7773).await;
    let id = linked(&h, client).await;
    h.remna.add_device(sample_device(USER, "hw-2", start()));
    let (_, token) = super::admin_access::custom(
        &h,
        &owner,
        "devices@example.com",
        json!({"permissions":["clients_read","clients_disconnect"]}),
    )
    .await;
    let (status, list) = act(&h, &token, id, "devices").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 2);
    for action in ["disconnect-devices", "extend", "reset-traffic", "delete"] {
        let (status, body) = act(&h, &token, id, action).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action}: {body}");
    }
    let path = format!(
        "/api/admin/subscriptions/{}/actions/disconnect-device",
        id.0
    );
    let reader = h.admin("reader@example.com", AdminRole::ReadOnly).await;
    let body = json!({"hwid":"hw-1"});
    assert_eq!(
        h.write(Method::POST, &path, &reader, body.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.write(Method::POST, &path, &token, json!({})).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, result) = h.write(Method::POST, &path, &token, body).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let (_, list) = act(&h, &token, id, "devices").await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["hwid"], "hw-2");
    h.db.cleanup().await;
}
