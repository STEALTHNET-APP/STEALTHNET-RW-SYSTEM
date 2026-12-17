use super::*;

const PATH: &str = "/api/admin/auth/bot";
const LINK: &str = "/api/admin/auth/bot/link";
const SETTINGS: &str = "/api/admin/settings/bot_admin";

async fn bot_http() -> Option<Http> {
    let h = http().await?;
    let clock = h.clock.clone();
    let services = Services::new(ServiceDeps {
        store: h.db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks {
            bot_token: Some("123456:TEST".into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let h = Http {
        db: h.db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna: h.remna,
    };
    h.set_bot().await;
    Some(h)
}

#[tokio::test]
async fn привязка_к_боту_через_http() {
    let Some(h) = bot_http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("olga@example.com", AdminRole::Support).await;
    let (status, state) = h.get(PATH, &support).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["enabled"], false);
    assert_eq!(state["linked"], Value::Null);
    let (status, body) = h
        .write(
            Method::POST,
            LINK,
            &support,
            json!({ "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "admin_bot.off");

    let (status, _) = h.get(SETTINGS, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(Method::PUT, SETTINGS, &support, json!({ "enabled": true }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = h
        .write(Method::PUT, SETTINGS, &owner, json!({ "enabled": true }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "enabled": true, "linked": 0 }));

    let (status, body) = h
        .write(
            Method::POST,
            LINK,
            &support,
            json!({ "password": "чужой-пароль-123" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, started) = h
        .write(
            Method::POST,
            LINK,
            &support,
            json!({ "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let link = started["link"].as_str().unwrap();
    assert!(
        link.starts_with("https://t.me/stealth_vpn_bot?start=admlink_"),
        "{link}"
    );
    let user = TelegramProfile {
        id: 8_100,
        username: Some("olga".into()),
        first_name: Some("Ольга".into()),
        last_name: None,
        language_code: None,
        is_premium: false,
    };
    h.services()
        .admin_bot()
        .confirm(link.rsplit_once('=').unwrap().1, &user)
        .await
        .unwrap();
    let (_, state) = h.get(PATH, &support).await;
    assert_eq!(state["linked"]["telegram_id"], 8_100);
    assert_eq!(state["linked"]["name"], "Ольга");
    let (_, state) = h.get(PATH, &owner).await;
    assert_eq!(state["linked"], Value::Null);
    let (_, body) = h.get(SETTINGS, &owner).await;
    assert_eq!(body, json!({ "enabled": true, "linked": 1 }));

    let (status, _, state) = h.send(Method::DELETE, PATH, Some(&support), None).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["linked"], Value::Null);
    let (status, _, _) = h.send(Method::GET, PATH, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключ_api_не_привязывает_telegram() {
    let Some(h) = bot_http().await else { return };
    let owner = h.owner().await;
    h.write(Method::PUT, SETTINGS, &owner, json!({ "enabled": true }))
        .await;
    let (status, key) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Отчёты", "permissions": ["clients_read"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{key}");
    let token = key["token"].as_str().unwrap();
    let (status, _) = h.get(PATH, token).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(Method::POST, LINK, token, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    h.db.cleanup().await;
}
