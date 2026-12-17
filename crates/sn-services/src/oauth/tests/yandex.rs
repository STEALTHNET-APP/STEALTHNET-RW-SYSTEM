use super::*;

async fn with_yandex(h: &Harness) {
    let mut config = full_config();
    config.insert("yandex_client_id".into(), serde_json::json!(YANDEX_ID));
    config.insert(
        "yandex_client_secret".into(),
        serde_json::json!(YANDEX_SECRET),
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
}

async fn yandex_harness() -> Option<Harness> {
    let h = harness().await?;
    with_yandex(&h).await;
    Some(h)
}

fn access(flow: &Flow) -> String {
    format!("access-{}", flow.code)
}

async fn yandex_reply(h: &Harness, flow: &Flow, info: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains(format!("code={}", flow.code)))
        .and(body_string_contains(format!(
            "code_verifier={}",
            protocol::code_verifier(&flow.start.browser)
        )))
        .and(body_string_contains(format!("client_id={YANDEX_ID}")))
        .and(body_string_contains(format!(
            "client_secret={YANDEX_SECRET}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": access(flow), "token_type": "bearer", "expires_in": 3600
        })))
        .expect(1)
        .mount(&h.yandex)
        .await;
    Mock::given(method("GET"))
        .and(path("/info"))
        .and(wiremock::matchers::header(
            "Authorization",
            format!("OAuth {}", access(flow)).as_str(),
        ))
        .and(wiremock::matchers::query_param("format", "json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(info))
        .expect(1)
        .mount(&h.yandex)
        .await;
}

async fn yandex_sign_in(h: &Harness, info: serde_json::Value) -> ServiceResult<OauthFinish> {
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(h, &flow, info).await;
    h.back(Provider::Yandex, &flow, None).await;
    h.finish(&flow).await
}

fn profile(id: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut info = serde_json::json!({ "id": id, "client_id": YANDEX_ID, "login": "ivan.petrov" });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        info[key] = value;
    }
    info
}

async fn add_yandex(h: &Harness, client: ClientId, value: &str, verified: bool) {
    let mut tx = h.services.store().begin().await.unwrap();
    tx.clients()
        .add_identity(
            client,
            &NewIdentity::new(IdentityKind::Yandex, value, verified).unwrap(),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

fn yandex_of(identities: &[Identity]) -> Option<&Identity> {
    identities.iter().find(|i| i.kind == IdentityKind::Yandex)
}

#[tokio::test]
async fn вход_через_яндекс_с_pkce_s256_по_куке_браузера() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    assert!(h.ops().availability().has(Provider::Yandex));
    let flow = h.login_flow(Provider::Yandex).await;
    assert!(
        flow.start
            .url
            .starts_with(&format!("{}/authorize?", h.yandex.uri()))
    );
    assert_eq!(
        query(&flow.start.url, "client_id").as_deref(),
        Some(YANDEX_ID)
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

#[tokio::test]
async fn новый_яндекс_регистрирует_аккаунт_без_почты() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let other = h.email_client("old@example.com", true, true).await;
    let login = confirmed(
        yandex_sign_in(
            &h,
            profile(
                "424242",
                serde_json::json!({ "psuid": "pair-new", "default_email": "fresh@yandex.ru" }),
            ),
        )
        .await,
    );
    assert!(login.created);
    assert_ne!(login.principal.client_id, other);
    assert_eq!(h.clients_count().await, 2);
    let identities = h.identities(login.principal.client_id).await;
    let yandex = yandex_of(&identities).unwrap();
    assert_eq!(yandex.value, "id:424242");
    assert!(yandex.verified);
    assert_eq!(
        yandex.meta,
        serde_json::json!({ "namespace": "id", "email": "fresh@yandex.ru", "login": "ivan.petrov" })
    );
    assert!(!identities.iter().any(|i| i.kind == IdentityKind::Email));
    let mut conn = h.services.store().conn().await.unwrap();
    let via: Vec<String> = sqlx::query_scalar("SELECT via FROM site_signups ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert_eq!(via, ["yandex"]);
    let audit: serde_json::Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'client.oauth_registered' AND entity_id = $1",
    )
    .bind(login.principal.client_id.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(audit["provider"], "yandex");
    let found = conn
        .clients()
        .find_by_identity(IdentityKind::Yandex, "id:424242")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, login.principal.client_id);
}

#[tokio::test]
async fn яндекс_входит_в_тот_же_аккаунт_один_раз() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.email_client("old@example.com", true, true).await;
    let mut tx = h.services.store().begin().await.unwrap();
    let mut identity = NewIdentity::new(IdentityKind::Yandex, "id:12345", true).unwrap();
    identity.meta = serde_json::json!({ "source": "bedolaga", "namespace": "id", "legacy_user_id": "legacy-77" });
    tx.clients().add_identity(owner, &identity).await.unwrap();
    tx.commit().await.unwrap();
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &flow,
        profile(
            "12345",
            serde_json::json!({ "psuid": "different-namespace", "default_email": "unrelated@example.com" }),
        ),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    h.back(Provider::Yandex, &flow, None).await;
    let login = confirmed(h.finish(&flow).await);
    assert_eq!(login.principal.client_id, owner);
    assert!(!login.created);
    let identities = h.identities(owner).await;
    let identity = yandex_of(&identities).unwrap();
    assert_eq!(identity.meta["source"], "bedolaga");
    assert_eq!(identity.meta["namespace"], "id");
    assert_eq!(identity.meta["email"], "unrelated@example.com");
    assert_eq!(h.clients_count().await, 1);
    assert!(h.finish(&flow).await.is_err());
}

#[tokio::test]
async fn новый_яндекс_с_занятой_почтой_отклоняется_без_слияния() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.email_client("old@example.com", true, true).await;
    let err = yandex_sign_in(
        &h,
        profile(
            "99999",
            serde_json::json!({ "default_email": "Old@Example.com" }),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "oauth.link_required");
    assert!(err.to_string().contains("привяжите Яндекс"));
    assert_eq!(h.clients_count().await, 1);
    assert!(yandex_of(&h.identities(owner).await).is_none());
    let unconfirmed = h.email_client("draft@example.com", false, true).await;
    let err = yandex_sign_in(
        &h,
        profile(
            "99998",
            serde_json::json!({ "default_email": "draft@example.com" }),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "oauth.link_required");
    assert!(yandex_of(&h.identities(unconfirmed).await).is_none());
    assert_eq!(h.clients_count().await, 2);
    let mut conn = h.services.store().conn().await.unwrap();
    let signups: i64 = sqlx::query_scalar("SELECT count(*) FROM site_signups")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(signups, 0);
}

#[tokio::test]
async fn прежний_яндекс_входит_даже_если_его_почта_есть_у_другого_аккаунта() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.telegram_client(790007).await;
    add_yandex(&h, owner, "id:55555", true).await;
    let stranger = h.email_client("shared@example.com", true, true).await;
    let login = confirmed(
        yandex_sign_in(
            &h,
            profile(
                "55555",
                serde_json::json!({ "default_email": "shared@example.com" }),
            ),
        )
        .await,
    );
    assert_eq!(login.principal.client_id, owner);
    assert!(yandex_of(&h.identities(stranger).await).is_none());
    assert_eq!(h.clients_count().await, 2);
}

#[tokio::test]
async fn psuid_яндекса_находит_прежнего_владельца_при_каждом_входе() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.email_client("scoped@example.com", true, true).await;
    let alias = format!("psuid:{YANDEX_ID}:pair-123");
    add_yandex(&h, owner, &alias, true).await;
    for _ in 0..2 {
        let login = confirmed(
            yandex_sign_in(
                &h,
                profile("12345", serde_json::json!({ "psuid": "pair-123" })),
            )
            .await,
        );
        assert_eq!(login.principal.client_id, owner);
        assert!(!login.created);
    }
    let identities = h.identities(owner).await;
    let identity = yandex_of(&identities).unwrap();
    assert_eq!(identity.value, alias);
    assert_eq!(identity.meta["namespace"], "psuid");
    assert_eq!(h.clients_count().await, 1);
    let login = confirmed(
        yandex_sign_in(
            &h,
            profile("67890", serde_json::json!({ "psuid": "pair-other" })),
        )
        .await,
    );
    assert!(login.created, "другой Яндекс получает свой аккаунт");
    assert_eq!(h.clients_count().await, 2);
}

#[tokio::test]
async fn id_и_psuid_разных_владельцев_не_объединяются() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let a = h.telegram_client(790003).await;
    let b = h.telegram_client(790004).await;
    add_yandex(&h, a, "id:12345", true).await;
    add_yandex(&h, b, &format!("psuid:{YANDEX_ID}:pair-123"), true).await;
    let err = yandex_sign_in(
        &h,
        profile("12345", serde_json::json!({ "psuid": "pair-123" })),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "oauth.taken");
    assert!(err.to_string().contains("аккаунты не объединены"));
    assert_eq!(h.clients_count().await, 2);
    assert_eq!(yandex_of(&h.identities(a).await).unwrap().value, "id:12345");
}

#[tokio::test]
async fn непроверенная_связь_яндекса_не_даёт_войти() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.telegram_client(790006).await;
    add_yandex(&h, owner, "id:12345", false).await;
    let err = yandex_sign_in(&h, profile("12345", serde_json::json!({})))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "oauth.taken");
    assert_eq!(h.clients_count().await, 1);
}

#[tokio::test]
async fn привязка_яндекса_только_к_своему_аккаунту_без_конфликтов() {
    let Some(h) = yandex_harness().await else {
        return;
    };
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
        profile(
            "12345",
            serde_json::json!({ "default_email": "owner@yandex.ru" }),
        ),
    )
    .await;
    assert_eq!(
        h.back(Provider::Yandex, &flow, None).await.purpose,
        Purpose::Link
    );
    assert!(matches!(
        h.finish(&flow).await.unwrap(),
        OauthFinish::Linked {
            provider: Provider::Yandex
        }
    ));
    let linked = h.identities(owner).await;
    let identity = yandex_of(&linked).unwrap();
    assert_eq!(identity.value, "id:12345");
    assert_eq!(identity.meta["email"], "owner@yandex.ru");
    let mut conn = h.services.store().conn().await.unwrap();
    let notice: serde_json::Value = sqlx::query_scalar(
        "SELECT payload->'params' FROM jobs WHERE payload->>'template' = 'oauth_linked' \
         AND (payload->>'client_id')::bigint = $1",
    )
    .bind(owner.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(notice["provider"], "Яндекс");
    drop(conn);
    let other = h.cabinet(stranger).await;
    let next = Harness::flow(
        h.ops()
            .start_link(&other, Provider::Yandex, &meta())
            .await
            .unwrap(),
    );
    yandex_reply(&h, &next, profile("12345", serde_json::json!({}))).await;
    h.back(Provider::Yandex, &next, None).await;
    assert_eq!(h.finish(&next).await.unwrap_err().code(), "oauth.taken");
    assert!(yandex_of(&h.identities(stranger).await).is_none());
    assert_eq!(
        h.ops()
            .start_link(&principal, Provider::Yandex, &meta())
            .await
            .unwrap_err()
            .code(),
        "oauth.already_linked"
    );
}

#[tokio::test]
async fn привязка_и_отвязка_яндекса_в_безопасности() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.telegram_client(790008).await;
    let principal = h.cabinet(owner).await;
    let before = h.ops().logins(owner).await.unwrap();
    assert!(before.can_link.contains(&Provider::Yandex));
    let flow = Harness::flow(
        h.ops()
            .start_link(&principal, Provider::Yandex, &meta())
            .await
            .unwrap(),
    );
    yandex_reply(&h, &flow, profile("777", serde_json::json!({}))).await;
    h.back(Provider::Yandex, &flow, None).await;
    h.finish(&flow).await.unwrap();
    let logins = h.ops().logins(owner).await.unwrap();
    assert!(!logins.can_link.contains(&Provider::Yandex));
    let method = logins
        .methods
        .iter()
        .find(|m| m.kind == IdentityKind::Yandex)
        .unwrap();
    assert_eq!(method.account, "аккаунт Яндекс");
    assert!(method.removable);
    let after = h.ops().unlink(&principal, Provider::Yandex).await.unwrap();
    assert!(after.methods.iter().all(|m| m.kind != IdentityKind::Yandex));
    assert!(after.can_link.contains(&Provider::Yandex));
    assert!(yandex_of(&h.identities(owner).await).is_none());
    let mut conn = h.services.store().conn().await.unwrap();
    let unlinked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'client.oauth_unlinked' \
         AND entity_id = $1 AND details->>'provider' = 'yandex'",
    )
    .bind(owner.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(unlinked, 1);
    drop(conn);
    let only = confirmed(yandex_sign_in(&h, profile("888", serde_json::json!({}))).await);
    assert!(only.created);
    let session = h.cabinet(only.principal.client_id).await;
    assert_eq!(
        h.ops()
            .unlink(&session, Provider::Yandex)
            .await
            .unwrap_err()
            .code(),
        "oauth.last_method"
    );
    assert!(yandex_of(&h.identities(only.principal.client_id).await).is_some());
}

#[tokio::test]
async fn привязка_яндекса_требует_живой_сессии() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let owner = h.telegram_client(790005).await;
    let principal = h.cabinet(owner).await;
    let flow = Harness::flow(
        h.ops()
            .start_link(&principal, Provider::Yandex, &meta())
            .await
            .unwrap(),
    );
    let mut conn = h.services.store().conn().await.unwrap();
    sqlx::query("UPDATE client_sessions SET revoked_at = now() WHERE client_id = $1")
        .bind(owner.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    yandex_reply(&h, &flow, profile("12345", serde_json::json!({}))).await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(
        h.finish(&flow).await.unwrap_err().code(),
        "oauth.session_gone"
    );
    assert!(yandex_of(&h.identities(owner).await).is_none());
}

#[tokio::test]
async fn подтверждение_почты_отвязывает_яндекс_привязанный_до_него() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let client = h.email_client("late@example.com", false, true).await;
    add_yandex(&h, client, "id:31337", true).await;
    let mut tx = h.services.store().begin().await.unwrap();
    assert_eq!(
        confirm_email(&mut tx, client, "late@example.com")
            .await
            .unwrap(),
        1
    );
    tx.commit().await.unwrap();
    let identities = h.identities(client).await;
    assert!(yandex_of(&identities).is_none());
    assert!(
        identities
            .iter()
            .any(|i| i.kind == IdentityKind::Email && i.verified)
    );
    let mut conn = h.services.store().conn().await.unwrap();
    let providers: serde_json::Value = sqlx::query_scalar(
        "SELECT payload->'params'->'providers' FROM jobs WHERE payload->>'template' = 'oauth_unlinked' \
         AND (payload->>'client_id')::bigint = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(providers, serde_json::json!(["yandex"]));
    let audit: serde_json::Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'client.oauth_unlinked_on_confirm' AND entity_id = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(audit["providers"], serde_json::json!(["yandex"]));
}

#[tokio::test]
async fn чужой_state_браузер_или_истёкший_запрос_яндекса_не_меняют_код() {
    let Some(h) = yandex_harness().await else {
        return;
    };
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
        h.yandex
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
    let Some(h) = yandex_harness().await else {
        return;
    };
    let err = yandex_sign_in(
        &h,
        serde_json::json!({ "id": "12345", "client_id": "another-app", "psuid": "pair-123" }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "oauth.bad_token");
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn ошибка_яндекса_без_секретов_и_без_повтора() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let flow = h.login_flow(Provider::Yandex).await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant",
            "error_description": format!("echo {} {YANDEX_SECRET}", flow.code)
        })))
        .expect(1)
        .mount(&h.yandex)
        .await;
    h.back(Provider::Yandex, &flow, None).await;
    h.back(Provider::Yandex, &flow, None).await;
    let err = h.finish(&flow).await.unwrap_err();
    assert_eq!(err.code(), "oauth.refused");
    assert!(!err.to_string().contains(&flow.code));
    assert!(!err.to_string().contains(YANDEX_SECRET));
    let mut conn = h.services.store().conn().await.unwrap();
    let text: String =
        sqlx::query_scalar("SELECT error_text FROM oauth_requests WHERE provider = 'yandex'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert!(!text.contains(&flow.code));
    assert!(!text.contains(YANDEX_SECRET));
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn плохие_ответы_яндекса_отклоняются() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    for (token_status, token_body, info_status, info_body, expected) in [
        (
            503,
            serde_json::json!({ "error_description": "do not expose this" }),
            200,
            serde_json::json!({}),
            "oauth.unavailable",
        ),
        (
            200,
            serde_json::json!({ "access_token": "" }),
            200,
            serde_json::json!({}),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({ "access_token": "local" }),
            503,
            serde_json::json!({}),
            "oauth.unavailable",
        ),
        (
            200,
            serde_json::json!({ "access_token": "local" }),
            401,
            serde_json::json!({}),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({ "access_token": "local" }),
            200,
            serde_json::json!({ "id": "12345" }),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({ "access_token": "local" }),
            200,
            serde_json::json!({ "id": " 12345", "client_id": YANDEX_ID }),
            "oauth.bad_token",
        ),
        (
            200,
            serde_json::json!({ "access_token": "local" }),
            200,
            serde_json::json!({ "id": "", "client_id": YANDEX_ID }),
            "oauth.bad_token",
        ),
    ] {
        h.yandex.reset().await;
        let flow = h.login_flow(Provider::Yandex).await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(token_status).set_body_json(token_body))
            .mount(&h.yandex)
            .await;
        Mock::given(method("GET"))
            .and(path("/info"))
            .respond_with(ResponseTemplate::new(info_status).set_body_json(info_body))
            .mount(&h.yandex)
            .await;
        h.back(Provider::Yandex, &flow, None).await;
        assert_eq!(h.finish(&flow).await.unwrap_err().code(), expected);
    }
    assert_eq!(h.clients_count().await, 0);
}

#[tokio::test]
async fn яндекс_подтверждённый_способ_входа() {
    let Some(h) = yandex_harness().await else {
        return;
    };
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
async fn два_одновременных_входа_одним_яндексом_создают_один_аккаунт() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let first = h.login_flow(Provider::Yandex).await;
    let second = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &first,
        profile("6060", serde_json::json!({ "psuid": "pair-6060" })),
    )
    .await;
    yandex_reply(&h, &second, profile("6060", serde_json::json!({}))).await;
    let (a, b) = tokio::join!(
        h.back(Provider::Yandex, &first, None),
        h.back(Provider::Yandex, &second, None)
    );
    assert_eq!((a.purpose, b.purpose), (Purpose::Login, Purpose::Login));
    let one = confirmed(h.finish(&first).await);
    let two = confirmed(h.finish(&second).await);
    assert_eq!(one.principal.client_id, two.principal.client_id);
    assert!(one.created != two.created);
    assert_eq!(h.clients_count().await, 1);
    let mut conn = h.services.store().conn().await.unwrap();
    let (identities, signups): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM client_identities WHERE kind = 'yandex'), \
                (SELECT count(*) FROM site_signups WHERE via = 'yandex')",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!((identities, signups), (1, 1));
}

#[tokio::test]
async fn предел_аккаунтов_с_адреса_действует_на_яндекс() {
    let Some(h) = limited(serde_json::json!({ "site_address_day": 1 })).await else {
        return;
    };
    with_yandex(&h).await;
    let first = confirmed(yandex_sign_in(&h, profile("7001", serde_json::json!({}))).await);
    assert!(first.created);
    let refused = yandex_sign_in(&h, profile("7002", serde_json::json!({})))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), signups::LIMIT_CODE);
    assert_eq!(h.clients_count().await, 1);
    let again = confirmed(yandex_sign_in(&h, profile("7001", serde_json::json!({}))).await);
    assert!(!again.created);
    let mut conn = h.services.store().conn().await.unwrap();
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT via, address FROM site_signups ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(rows, [("yandex".to_string(), "203.0.113.7".to_string())]);
    let day = signups::day(&mut conn).await.unwrap();
    assert_eq!((day.created, day.address), (1, 1));
}

#[tokio::test]
async fn сверх_минутного_предела_яндекс_просит_капчу_и_помнит_psuid() {
    let Some(h) = limited(serde_json::json!({
        "site_minute": 1,
        "captcha": "turnstile",
        "captcha_site_key": "0x4AAAAAAAsite",
        "captcha_secret": "0x4AAAAAAAsecret-key",
        "captcha_signup": false,
    }))
    .await
    else {
        return;
    };
    with_yandex(&h).await;
    let _verify = crate::scenario_tests::siteverify::siteverify(&h.services).await;
    signups_made(&h).await;
    let flow = h.login_flow(Provider::Yandex).await;
    yandex_reply(
        &h,
        &flow,
        profile("8080", serde_json::json!({ "psuid": "pair-8080" })),
    )
    .await;
    h.back(Provider::Yandex, &flow, None).await;
    assert_eq!(held(&h).await, (1, 1));
    let asked = h.finish(&flow).await.unwrap_err();
    assert_eq!(asked.code(), antibot::CAPTCHA_REQUIRED);
    let login = confirmed(
        h.ops()
            .finish_with(Some(&flow.start.browser), &meta(), Some("ok:signup"))
            .await,
    );
    assert!(login.created);
    assert_eq!(held(&h).await, (0, 0));
    assert_eq!(
        yandex_of(&h.identities(login.principal.client_id).await)
            .unwrap()
            .value,
        "id:8080"
    );
    let mut conn = h.services.store().conn().await.unwrap();
    let via: Vec<String> =
        sqlx::query_scalar("SELECT via FROM site_signups WHERE client_id IS NOT NULL")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(via, ["yandex"]);
}

#[tokio::test]
async fn вход_через_яндекс_держит_блокировки_и_id_и_psuid() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let alias = format!("psuid:{YANDEX_ID}:pair-4040");
    let claims = IdClaims {
        provider: Provider::Yandex,
        sub: "id:4040".into(),
        subject_alias: Some(alias.clone()),
        email: None,
        email_verified: false,
        private_email: false,
        hosted_domain: None,
        name: None,
        first_name: None,
        last_name: None,
        login: None,
        proven: false,
    };
    let taken = |subject: String| {
        let store = h.services.store().clone();
        async move {
            let mut tx = store.begin().await.unwrap();
            let free: bool =
                sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1, hashtext($2))")
                    .bind(LOCK_SPACE)
                    .bind(format!("yandex:{subject}"))
                    .fetch_one(tx.conn())
                    .await
                    .unwrap();
            tx.rollback().await.unwrap();
            !free
        }
    };
    let mut tx = h.services.store().begin().await.unwrap();
    let resolved = resolve_subject(&mut tx, &claims).await.unwrap().unwrap();
    assert_eq!(resolved.sub, "id:4040");
    assert!(taken("id:4040".into()).await);
    assert!(taken(alias.clone()).await);
    assert!(!taken("id:4041".into()).await);
    tx.rollback().await.unwrap();
    assert!(!taken("id:4040".into()).await);
    assert!(!taken(alias).await);
}

async fn called(h: &Harness, client: ClientId) -> (Option<String>, Option<String>) {
    let mut conn = h.services.store().conn().await.unwrap();
    let person = conn.clients().people(&[client]).await.unwrap();
    let person = person.into_values().next().unwrap();
    let card = h.services.clients().card(client).await.unwrap();
    assert_eq!(card.login_name, person.name);
    (person.name, person.email)
}

async fn found(h: &Harness, query: &str) -> Vec<ClientId> {
    let mut conn = h.services.store().conn().await.unwrap();
    conn.clients()
        .search(
            &sn_store::ClientFilter {
                query: Some(query.into()),
                ..sn_store::ClientFilter::default()
            },
            sn_domain::paging::PageRequest::default(),
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.client.id)
        .collect()
}

#[tokio::test]
async fn вошедший_через_яндекс_назван_началом_почты_и_находится_по_ней() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let extra = serde_json::json!({ "default_email": "Fresh.Start@example.com" });
    let login = confirmed(yandex_sign_in(&h, profile("424243", extra)).await);
    let id = login.principal.client_id;
    assert_eq!(called(&h, id).await, (Some("fresh.start".into()), None));
    for query in ["fresh.start@example.com", "fresh.start", "ivan.petrov"] {
        assert_eq!(found(&h, query).await, [id], "{query}");
    }
    let identities = h.identities(id).await;
    assert_eq!(identities.len(), 1);
    assert!(!identities[0].takes_letters());
    let mut conn = h.services.store().conn().await.unwrap();
    let owner = conn
        .clients()
        .find_by_identity(IdentityKind::Email, "fresh.start@example.com")
        .await
        .unwrap();
    assert!(owner.is_none(), "почта Яндекса стала способом входа");
}

#[tokio::test]
async fn прежний_клиент_яндекса_получает_имя_после_следующего_входа() {
    let Some(h) = yandex_harness().await else {
        return;
    };
    let mut tx = h.services.store().begin().await.unwrap();
    let client = tx
        .clients()
        .create(&NewClient {
            locale: sn_domain::client::Locale::Ru,
            registration_source: RegistrationSource::Web,
            note: None,
        })
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    add_yandex(&h, client, "id:31337", true).await;
    assert_eq!(called(&h, client).await, (None, None));
    assert!(found(&h, "ivan.petrov").await.is_empty());
    let login = confirmed(yandex_sign_in(&h, profile("31337", serde_json::json!({}))).await);
    assert_eq!(login.principal.client_id, client);
    assert_eq!(called(&h, client).await, (Some("ivan.petrov".into()), None));
    let extra = serde_json::json!({ "default_email": "later@example.com" });
    confirmed(yandex_sign_in(&h, profile("31337", extra)).await);
    assert_eq!(called(&h, client).await, (Some("later".into()), None));
    assert_eq!(found(&h, "later").await, [client]);
    assert_eq!(h.clients_count().await, 1);
}
