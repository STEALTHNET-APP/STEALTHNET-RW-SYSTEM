use super::*;

const CODE: &str = "SN-7K4M-Q2XD-9HPA-RT6W-ZC3B";
const PANEL: &str = "https://panel.example.com";

async fn site() -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(Utc::now()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks {
            public_url: Some(PANEL.into()),
            bot_token: Some("123456:TEST".into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let remna = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(remna.clone()));
    let http = Http {
        db,
        state: AppState::new(
            ServerConfig {
                public_url: Some(PANEL.into()),
                ..ServerConfig::default()
            },
            services,
        ),
        clock,
        remna,
    };
    http.set_bot().await;
    Some(http)
}

async fn migrated(h: &Http) -> ClientId {
    let mut tx = h.services().store().begin().await.unwrap();
    let client = tx
        .clients()
        .create(&sn_store::NewClient {
            locale: sn_domain::client::Locale::Ru,
            registration_source: RegistrationSource::Web,
            note: None,
        })
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO client_access_codes (code_hash, client_id, source) VALUES ($1, $2, 'stealthnet_software')",
    )
    .bind(&sn_services::access_code::code_hash(CODE).unwrap()[..])
    .bind(client.id.0)
    .execute(tx.conn())
    .await
    .unwrap();
    tx.commit().await.unwrap();
    client.id
}

fn cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|cookie| cookie.strip_prefix("sn_client="))
        .and_then(|rest| rest.split(';').next())
        .map(str::to_string)
        .filter(|token| !token.is_empty())
}

async fn offered(h: &Http) -> Value {
    let (status, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(status, StatusCode::OK, "{site}");
    site["access_codes"].clone()
}

async fn switch(h: &Http, owner: &str, on: bool) {
    let (status, _, access) = h
        .send(
            Method::GET,
            "/api/admin/settings/client_access",
            Some(owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{access}");
    let mut access = access;
    access["access_codes"] = json!(on);
    let (status, _, saved) = h
        .send(
            Method::PUT,
            "/api/admin/settings/client_access",
            Some(owner),
            Some(access),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["access_codes"], on);
}

#[tokio::test]
async fn вход_по_коду_открывает_только_привязку_до_telegram() {
    let Some(h) = site().await else { return };
    assert_eq!(offered(&h).await, json!(false));
    let client = migrated(&h).await;
    assert_eq!(offered(&h).await, json!(false));
    let owner = h.owner().await;
    let (status, _, off) = h
        .send(
            Method::POST,
            "/api/client/auth/code",
            None,
            Some(json!({ "code": CODE })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{off}");
    assert_eq!(off["error"]["code"], "access_code.off");
    switch(&h, &owner, true).await;
    assert_eq!(offered(&h).await, json!(true));
    let card_path = format!("/api/admin/clients/{}", client.0);
    let (status, card) = h.get(&card_path, &owner).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["access_code"], true);

    let (status, headers, wrong) = h
        .send(
            Method::POST,
            "/api/client/auth/code",
            None,
            Some(json!({ "code": "SN-2B8C-NDXY-5QKV-T9WE-H4MR" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{wrong}");
    assert_eq!(wrong["error"]["code"], "access_code.wrong");
    assert!(!wrong.to_string().contains("2B8C"));
    assert!(cookie(&headers).is_none());

    let (status, headers, body) = h
        .send(
            Method::POST,
            "/api/client/auth/code",
            None,
            Some(json!({ "code": CODE.to_lowercase() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("7K4M"));
    let token = cookie(&headers).expect("кука сессии кабинета");
    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["must_link_login"], true);
    assert_eq!(me["full_access"], false);
    for path in [
        "/api/client/subscriptions",
        "/api/client/security",
        "/api/client/payments",
    ] {
        let (status, blocked) = h.get(path, &token).await;
        assert_ne!(status, StatusCode::OK, "{path}: {blocked}");
        assert_eq!(blocked["error"]["code"], "auth.link_required", "{path}");
    }
    let (status, options) = h.get("/api/client/auth/code/link", &token).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(
        options,
        json!({ "telegram": true, "email": false, "password": false })
    );
    let (status, _, early) = h
        .send(
            Method::POST,
            "/api/client/auth/code/finish",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{early}");
    assert_eq!(early["error"]["code"], "access_code.not_linked");

    let (status, _, start) = h
        .send(
            Method::POST,
            "/api/client/auth/code/telegram",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{start}");
    let param = start["link"]
        .as_str()
        .unwrap()
        .strip_prefix("https://t.me/stealth_vpn_bot?start=")
        .unwrap()
        .to_string();
    h.services()
        .telegram_links()
        .confirm(
            &param,
            &TelegramProfile {
                id: 9_402,
                username: Some("olga_s".into()),
                first_name: Some("Ольга".into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
        )
        .await
        .unwrap();
    let (status, _, linked) = h
        .send(
            Method::POST,
            "/api/client/auth/code/telegram/status",
            Some(&token),
            Some(json!({ "poll_token": start["poll_token"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    assert_eq!(linked["status"], "linked");

    let (status, headers, done) = h
        .send(
            Method::POST,
            "/api/client/auth/code/finish",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let full = cookie(&headers).expect("новая кука сессии");
    assert_ne!(full, token);
    let (status, _) = h.get("/api/client/subscriptions", &full).await;
    assert_eq!(status, StatusCode::OK);
    let (status, me) = h.get("/api/client/me", &full).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["must_link_login"], false);
    let (status, _) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = h
        .send(
            Method::POST,
            "/api/client/auth/code/telegram",
            Some(&full),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, again) = h
        .send(
            Method::POST,
            "/api/client/auth/code",
            None,
            Some(json!({ "code": CODE })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{again}");
    assert_eq!(offered(&h).await, json!(false));

    let (_, card) = h.get(&card_path, &owner).await;
    assert_eq!(card["access_code"], false);
    let (status, history) = h
        .get(&format!("/api/admin/clients/{}/history", client.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{history}");
    let text = history.to_string();
    assert!(text.contains("client.access_code_login"), "{history}");
    assert!(text.contains("client.access_code_spent"), "{history}");
    h.db.cleanup().await;
}
