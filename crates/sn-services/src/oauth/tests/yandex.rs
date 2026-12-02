use super::*;

async fn yandex_harness() -> Harness {
    let h = harness().await.expect("local test database required");
    let mut config = full_config();
    config.insert(
        "yandex_client_id".into(),
        serde_json::json!("test-yandex-app"),
    );
    config.insert(
        "yandex_client_secret".into(),
        serde_json::json!("test-yandex-secret"),
    );
    h.services
        .settings_ops()
        .update_module_config(
            ModuleId::Oauth,
            &ModuleConfigUpdate {
                config,
                clear: Vec::new(),
            },
            h.admin,
        )
        .await
        .unwrap();
    h
}

async fn yandex_reply(h: &Harness, flow: &Flow, info: serde_json::Value) {
    Mock::given(method("POST")).and(path("/token"))
        .and(body_string_contains(format!("code={}", flow.code)))
        .and(body_string_contains(format!("code_verifier={}", protocol::code_verifier(&flow.start.browser))))
        .and(body_string_contains("client_id=test-yandex-app"))
        .and(body_string_contains("client_secret=test-yandex-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"access_token":"mock-yandex-access", "token_type":"bearer", "expires_in":3600})))
        .expect(1).mount(&h.google).await;
    Mock::given(method("GET"))
        .and(path("/info"))
        .and(wiremock::matchers::header(
            "Authorization",
            "OAuth mock-yandex-access",
        ))
        .and(wiremock::matchers::query_param("format", "json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(info))
        .expect(1)
        .mount(&h.google)
        .await;
}

#[tokio::test]
async fn яндекс_входит_в_тот_же_аккаунт_один_раз() {
    let h = yandex_harness().await;
    let owner = h.email_client("old@example.com", true, true).await;
    let mut tx = h.services.store().begin().await.unwrap();
    let mut identity = NewIdentity::new(IdentityKind::Yandex, "id:12345", true).unwrap();
    identity.meta = serde_json::json!({"source":"verified-legacy", "namespace":"id", "legacy_user_id":"legacy-77"});
    tx.clients().add_identity(owner, &identity).await.unwrap();
    tx.commit().await.unwrap();
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(&h, &flow, serde_json::json!({"id":"12345", "client_id":"test-yandex-app", "psuid":"different-namespace", "default_email":"unrelated@example.com"})).await;
    h.back(Provider::Yandex, &flow, None).await;
    h.back(Provider::Yandex, &flow, None).await;
    let login = confirmed(h.finish(&flow).await);
    assert_eq!(login.principal.client_id, owner);
    assert!(!login.created);
    let identity = h
        .identities(owner)
        .await
        .into_iter()
        .find(|i| i.kind == IdentityKind::Yandex)
        .unwrap();
    assert_eq!(identity.meta["source"], "verified-legacy");
    assert_eq!(identity.meta["namespace"], "id");
    assert_eq!(h.clients_count().await, 1);
    assert!(h.finish(&flow).await.is_err());
}

#[tokio::test]
async fn новый_яндекс_с_занятой_почтой_отклоняется_без_слияния() {
    let h = yandex_harness().await;
    let owner = h.email_client("old@example.com", true, true).await;
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(&h, &flow, serde_json::json!({"id":"99999", "client_id":"test-yandex-app", "default_email":"Old@Example.com"})).await;
    h.back(Provider::Yandex, &flow, None).await;
    let err = h.finish(&flow).await.unwrap_err();
    assert_eq!(err.code(), "oauth.link_required");
    assert_eq!(h.clients_count().await, 1);
    assert!(
        !h.identities(owner)
            .await
            .iter()
            .any(|i| i.kind == IdentityKind::Yandex)
    );
}

#[tokio::test]
async fn новый_яндекс_регистрирует_аккаунт_без_почты() {
    let h = yandex_harness().await;
    let other = h.email_client("old@example.com", true, true).await;
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(&h, &flow, serde_json::json!({"id":"424242", "client_id":"test-yandex-app", "psuid":"pair-new", "default_email":"fresh@yandex.ru"})).await;
    h.back(Provider::Yandex, &flow, None).await;
    let login = confirmed(h.finish(&flow).await);
    assert!(login.created);
    assert_ne!(login.principal.client_id, other);
    assert_eq!(h.clients_count().await, 2);
    let identities = h.identities(login.principal.client_id).await;
    let yandex = identities
        .iter()
        .find(|i| i.kind == IdentityKind::Yandex)
        .unwrap();
    assert_eq!(yandex.value, "id:424242");
    assert_eq!(yandex.meta["namespace"], "id");
    assert!(!identities.iter().any(|i| i.kind == IdentityKind::Email));
    let mut conn = h.services.store().conn().await.unwrap();
    let via: Vec<String> = sqlx::query_scalar("SELECT via FROM site_signups ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert_eq!(via, ["yandex"]);
    let found = conn
        .clients()
        .find_by_identity(IdentityKind::Yandex, "id:424242")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, login.principal.client_id);
}

#[tokio::test]
async fn psuid_яндекса_находит_прежнего_владельца() {
    let h = yandex_harness().await;
    let owner = h.email_client("scoped@example.com", true, true).await;
    let mut tx = h.services.store().begin().await.unwrap();
    tx.clients()
        .add_identity(
            owner,
            &NewIdentity::new(IdentityKind::Yandex, "psuid:test-yandex-app:pair-123", true)
                .unwrap(),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &flow,
        serde_json::json!({"id":"12345", "client_id":"test-yandex-app", "psuid":"pair-123"}),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(confirmed(h.finish(&flow).await).principal.client_id, owner);
    assert_eq!(
        h.identities(owner)
            .await
            .iter()
            .find(|i| i.kind == IdentityKind::Yandex)
            .unwrap()
            .value,
        "psuid:test-yandex-app:pair-123"
    );
    assert_eq!(h.clients_count().await, 1);
}

#[tokio::test]
async fn привязка_яндекса_только_к_своему_аккаунту_без_конфликтов() {
    let h = yandex_harness().await;
    let owner = h.telegram_client(790001).await;
    let stranger = h.telegram_client(790002).await;
    let principal = h.cabinet(owner).await;
    let flow = Harness::flow(
        h.ops()
            .start_link(&principal, Provider::Yandex, &meta())
            .await
            .unwrap(),
    );
    yandex_reply(
        &h,
        &flow,
        serde_json::json!({"id":"12345", "client_id":"test-yandex-app"}),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert!(matches!(
        h.finish(&flow).await.unwrap(),
        OauthFinish::Linked {
            provider: Provider::Yandex
        }
    ));
    assert!(
        h.identities(stranger)
            .await
            .iter()
            .all(|i| i.kind != IdentityKind::Yandex)
    );
    let other = h.cabinet(stranger).await;
    let next = Harness::flow(
        h.ops()
            .start_link(&other, Provider::Yandex, &meta())
            .await
            .unwrap(),
    );
    // The provider mocks match the original code: reset before a second exchange.
    h.google.reset().await;
    yandex_reply(
        &h,
        &next,
        serde_json::json!({"id":"12345", "client_id":"test-yandex-app"}),
    )
    .await;
    h.back(Provider::Yandex, &next, None).await;
    assert_eq!(h.finish(&next).await.unwrap_err().code(), "oauth.taken");
    assert!(
        h.identities(stranger)
            .await
            .iter()
            .all(|i| i.kind != IdentityKind::Yandex)
    );
}

#[tokio::test]
async fn чужой_state_браузер_или_истёкший_запрос_яндекса_не_меняют_код() {
    let h = yandex_harness().await;
    let flow = h.login_flow(Provider::Yandex).await;
    h.ops()
        .callback(Provider::Yandex, &flow.params(None), Some("wrong-browser"))
        .await
        .unwrap();
    let mut params = flow.params(None);
    params.state = Some("wrong-state".into());
    h.ops()
        .callback(Provider::Yandex, &params, Some(&flow.start.browser))
        .await
        .unwrap();
    h.clock.set(Utc::now() + Duration::minutes(11));
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(h.finish(&flow).await.unwrap_err().code(), "oauth.expired");
    assert!(
        h.google
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|r| r.url.path() != "/token")
    );
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn чужой_client_id_яндекса_отклоняется() {
    let h = yandex_harness().await;
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &flow,
        serde_json::json!({"id":"12345", "client_id":"another-app", "psuid":"pair-123"}),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(h.finish(&flow).await.unwrap_err().code(), "oauth.bad_token");
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn id_и_psuid_разных_владельцев_не_объединяются() {
    let h = yandex_harness().await;
    let a = h.telegram_client(790003).await;
    let b = h.telegram_client(790004).await;
    let mut tx = h.services.store().begin().await.unwrap();
    for (owner, value) in [(a, "id:12345"), (b, "psuid:test-yandex-app:pair-123")] {
        tx.clients()
            .add_identity(
                owner,
                &NewIdentity::new(IdentityKind::Yandex, value, true).unwrap(),
            )
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &flow,
        serde_json::json!({"id":"12345", "client_id":"test-yandex-app", "psuid":"pair-123"}),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(h.finish(&flow).await.unwrap_err().code(), "oauth.taken");
    assert_eq!(h.clients_count().await, 2);
}

#[tokio::test]
async fn ошибка_яндекса_без_секретов_и_без_повтора() {
    let h = yandex_harness().await;
    let flow = h.login_flow(Provider::Yandex).await;
    Mock::given(method("POST")).and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({"error":"invalid_grant", "error_description":format!("echo {} test-yandex-secret", flow.code)})))
        .expect(1).mount(&h.google).await;
    h.back(Provider::Yandex, &flow, None).await;
    h.back(Provider::Yandex, &flow, None).await;
    let err = h.finish(&flow).await.unwrap_err();
    assert_eq!(err.code(), "oauth.refused");
    assert!(!err.to_string().contains(&flow.code));
    assert!(!err.to_string().contains("test-yandex-secret"));
    let mut conn = h.services.store().conn().await.unwrap();
    let text: String =
        sqlx::query_scalar("SELECT error_text FROM oauth_requests WHERE provider='yandex'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert!(!text.contains(&flow.code));
    assert!(!text.contains("test-yandex-secret"));
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn привязка_яндекса_требует_живой_сессии() {
    let h = yandex_harness().await;
    let owner = h.telegram_client(790005).await;
    let principal = h.cabinet(owner).await;
    let flow = Harness::flow(
        h.ops()
            .start_link(&principal, Provider::Yandex, &meta())
            .await
            .unwrap(),
    );
    let mut conn = h.services.store().conn().await.unwrap();
    sqlx::query("UPDATE client_sessions SET revoked_at=now() WHERE client_id=$1")
        .bind(owner.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    yandex_reply(
        &h,
        &flow,
        serde_json::json!({"id":"12345", "client_id":"test-yandex-app"}),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(
        h.finish(&flow).await.unwrap_err().code(),
        "oauth.session_gone"
    );
    assert!(
        h.identities(owner)
            .await
            .iter()
            .all(|i| i.kind != IdentityKind::Yandex)
    );
}

#[tokio::test]
async fn яндекс_подтверждённый_способ_входа() {
    let h = yandex_harness().await;
    let identity = |kind, value: &str, verified| Identity {
        kind,
        value: value.into(),
        verified,
        meta: serde_json::json!({}),
        created_at: Utc::now(),
    };
    let identities = vec![
        identity(IdentityKind::Yandex, "id:12345", true),
        identity(IdentityKind::Google, "google-sub", true),
        identity(IdentityKind::Email, "unconfirmed@example.com", false),
    ];
    let view = h.ops().describe(&identities, false, false);
    assert!(
        view.methods
            .iter()
            .find(|i| i.kind == IdentityKind::Google)
            .unwrap()
            .removable
    );
    assert!(!unconfirmed_only(&[
        identities[0].clone(),
        identities[2].clone()
    ]));
}

#[tokio::test]
async fn плохие_ответы_яндекса_отклоняются() {
    let h = yandex_harness().await;
    for (token_status, token_body, info_status, info_body, expected) in [
        (
            503,
            serde_json::json!({"error_description":"do not expose this"}),
            200,
            serde_json::json!({}),
            "oauth.unavailable",
        ),
        (
            200,
            serde_json::json!({"access_token":""}),
            200,
            serde_json::json!({}),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({"access_token":"local"}),
            503,
            serde_json::json!({}),
            "oauth.unavailable",
        ),
        (
            200,
            serde_json::json!({"access_token":"local"}),
            403,
            serde_json::json!({}),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({"access_token":"local"}),
            200,
            serde_json::json!({"id":"12345"}),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({"access_token":"local"}),
            200,
            serde_json::json!({"id":" 12345", "client_id":"test-yandex-app"}),
            "oauth.bad_token",
        ),
    ] {
        h.google.reset().await;
        let flow = h.login_flow(Provider::Yandex).await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(token_status).set_body_json(token_body))
            .mount(&h.google)
            .await;
        Mock::given(method("GET"))
            .and(path("/info"))
            .respond_with(ResponseTemplate::new(info_status).set_body_json(info_body))
            .mount(&h.google)
            .await;
        h.back(Provider::Yandex, &flow, None).await;
        assert_eq!(h.finish(&flow).await.unwrap_err().code(), expected);
    }
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn непроверенная_связь_яндекса_не_даёт_войти() {
    let h = yandex_harness().await;
    let owner = h.telegram_client(790006).await;
    let mut tx = h.services.store().begin().await.unwrap();
    tx.clients()
        .add_identity(
            owner,
            &NewIdentity::new(IdentityKind::Yandex, "id:12345", false).unwrap(),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &flow,
        serde_json::json!({"id":"12345", "client_id":"test-yandex-app"}),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(h.finish(&flow).await.unwrap_err().code(), "oauth.taken");
}

#[tokio::test]
async fn вход_через_яндекс_с_pkce_s256_по_куке_браузера() {
    let h = yandex_harness().await;
    assert!(h.ops().availability().has(Provider::Yandex));
    let flow = h.login_flow(Provider::Yandex).await;
    assert_eq!(
        query(&flow.start.url, "client_id").as_deref(),
        Some("test-yandex-app")
    );
    assert_eq!(
        query(&flow.start.url, "code_challenge_method").as_deref(),
        Some("S256")
    );
    assert_eq!(
        query(&flow.start.url, "code_challenge"),
        Some(protocol::code_challenge(&protocol::code_verifier(
            &flow.start.browser
        )))
    );
    assert_eq!(
        query(&flow.start.url, "redirect_uri").as_deref(),
        Some("https://panel.example.com/api/client/auth/oauth/yandex/callback")
    );
    let other = h.login_flow(Provider::Yandex).await;
    assert_ne!(flow.state, other.state);
    assert_ne!(flow.start.browser, other.start.browser);
    assert_ne!(
        query(&flow.start.url, "code_challenge"),
        query(&other.start.url, "code_challenge")
    );
}
