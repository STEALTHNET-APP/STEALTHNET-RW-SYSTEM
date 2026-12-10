use super::app_links::subscription;
use super::*;
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_remnawave::fake::Fault;
use sn_remnawave::{ConnectionKeys, Secret};

const SETTINGS: &str = "/api/admin/settings/remnawave";
const PANEL: &str = "/api/admin/remnawave/panel";
const KEY: &str = "vless://11111111-1111-4111-8111-111111111111@node.example.com:443#One";

async fn custom(h: &Http, owner: &str, email: &str, permissions: Value) -> String {
    let token = h.admin(email, AdminRole::Custom).await;
    let (_, me) = h.get("/api/admin/me", &token).await;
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

async fn panel_address(h: &Http, url: &str) {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.settings()
        .set_as(sn_domain::settings::keys::REMNA_URL, &url, None)
        .await
        .unwrap();
}

async fn browser_address(h: &Http, owner: &str, url: &str) -> (StatusCode, Value) {
    let saved = h
        .write(Method::PUT, SETTINGS, owner, json!({ "browser_url": url }))
        .await;
    h.services().set_remna(Some(h.remna.clone()));
    saved
}

fn card(id: SubscriptionId) -> String {
    format!("/api/admin/subscriptions/{}", id.0)
}

fn keys(id: SubscriptionId) -> String {
    format!("{}/connection-keys", card(id))
}

async fn page(h: &Http, id: SubscriptionId, token: &str) -> Value {
    let (status, body) = h.get(&card(id), token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body.get("remna_page").cloned().unwrap_or(Value::Null)
}

#[tokio::test]
async fn кнопка_открыть_в_remnawave_берёт_адрес_который_откроется_в_браузере() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(5_093_120_001).await;
    let id = subscription(&h, client, 701).await;

    assert_eq!(page(&h, id, &owner).await, Value::Null);
    panel_address(&h, "http://remnawave:3000").await;
    assert_eq!(page(&h, id, &owner).await, Value::Null);
    let (_, view) = h.get(SETTINGS, &owner).await;
    assert_eq!(view["url"], "http://remnawave:3000");
    assert_eq!(view["browser_url"], Value::Null);
    assert_eq!(view["panel_url"], Value::Null);
    assert_eq!(h.get(PANEL, &owner).await.1["url"], Value::Null);

    let (status, view) = browser_address(
        &h,
        &owner,
        "https://panel.example.com/dashboard/home?caddy=hush",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["browser_url"], "https://panel.example.com");
    assert_eq!(view["url"], "http://remnawave:3000");
    assert_eq!(
        page(&h, id, &owner).await,
        "https://panel.example.com/dashboard/open/user/701"
    );
    assert_eq!(
        h.get(PANEL, &owner).await.1["url"],
        "https://panel.example.com"
    );

    let (status, refused) = browser_address(&h, &owner, "panel.example.com").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let (status, _) = browser_address(&h, &owner, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page(&h, id, &owner).await, Value::Null);
    panel_address(&h, "https://remna.example.com/").await;
    assert_eq!(
        page(&h, id, &owner).await,
        "https://remna.example.com/dashboard/open/user/701"
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn адрес_remnawave_видят_только_с_инфраструктурой_или_настройками() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(5_093_120_002).await;
    let id = subscription(&h, client, 702).await;
    panel_address(&h, "https://remna.example.com").await;
    let link = "https://remna.example.com/dashboard/open/user/702";
    for (n, permission) in ["infrastructure", "settings"].into_iter().enumerate() {
        let token = custom(
            &h,
            &owner,
            &format!("part{n}@example.com"),
            json!(["clients_read", permission]),
        )
        .await;
        assert_eq!(page(&h, id, &token).await, link, "{permission}");
        let (status, _) = h.get(PANEL, &token).await;
        assert_eq!(status, StatusCode::OK, "{permission}");
    }
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, body) = h.get(&card(id), &support).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["subscription_url"].is_string(), "{body}");
    assert!(!body.to_string().contains("remna.example.com"), "{body}");
    let (status, _) = h.get(PANEL, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    h.db.cleanup().await;
}

#[tokio::test]
async fn без_пользователя_в_remnawave_кнопки_нет_а_при_сбое_она_остаётся() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(5_093_120_003).await;
    panel_address(&h, "https://remna.example.com").await;
    let id = subscription(&h, client, 703).await;
    h.remna.fail_on("get_user", Fault::ServerError);
    assert_eq!(
        page(&h, id, &owner).await,
        "https://remna.example.com/dashboard/open/user/703"
    );

    let stray = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.subscriptions()
            .create(&sn_store::NewSubscription {
                client_id: client,
                tariff_id: None,
                kind: sn_domain::subscription::SubscriptionKind::Paid,
                extra_devices: 0,
                autorenew: sn_domain::subscription::AutoRenewState::default(),
            })
            .await
            .unwrap()
            .id
    };
    assert_eq!(page(&h, stray, &owner).await, Value::Null);
    let (status, body) = h.get(&keys(stray), &owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("не связана"),
        "{body}"
    );

    sn_remnawave::RemnawaveApi::delete_user(h.remna.as_ref(), RemnaUserId(703))
        .await
        .unwrap();
    let (status, body) = h.get(&keys(id), &owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "subscription.keys");
    assert_eq!(page(&h, id, &owner).await, Value::Null);
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключи_подписки_видит_тот_кто_видит_ссылку_но_не_ключ_api() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(5_093_120_004).await;
    let id = subscription(&h, client, 704).await;
    h.remna.set_connection_keys(
        RemnaUserId(704),
        ConnectionKeys {
            enabled_keys: vec![Secret::new(KEY)],
            disabled_keys: Vec::new(),
            hidden_keys: vec![Secret::new("trojan://x@node.example.com:443#%E0%A4%A")],
        },
    );

    let (status, _, _) = h.send(Method::GET, &keys(id), None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let stranger = custom(
        &h,
        &owner,
        "money@example.com",
        json!(["money", "settings"]),
    )
    .await;
    let (status, body) = h.get(&keys(id), &stranger).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Выгрузка", "permissions": ["clients_read"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let api_key = created["token"].as_str().unwrap().to_string();
    let (status, _) = h.get(&card(id), &api_key).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = h.get(&keys(id), &api_key).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    assert!(
        h.remna.calls_of("connection_keys").is_empty(),
        "без кнопки ключи не запрашиваются"
    );
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, headers, body) = h.send(Method::GET, &keys(id), Some(&support), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body,
        json!({ "active": [KEY], "disabled": [], "hidden": ["trojan://x@node.example.com:443#%E0%A4%A"] })
    );
    h.remna.fail_on("connection_keys", Fault::Forbidden);
    let (status, body) = h.get(&keys(id), &support).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("connection-keys"),
        "{body}"
    );
    let (status, _) = h.get(&keys(SubscriptionId(987_654)), &support).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.db.cleanup().await;
}
