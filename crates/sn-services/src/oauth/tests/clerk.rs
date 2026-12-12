use super::*;
use crate::oauth::clerk::proven_by;
use sn_domain::settings::ClientAccess;
use sn_modules::catalog::clerk::ClerkModule;

const PUBLISHABLE: &str = "pk_test_ZmFrZS5leGFtcGxlLnRlc3Qk";
const SECRET: &str = "sk_test_fakeSecret123";
const USER: &str = "user_2anna";

async fn with_clerk(h: &Harness) {
    let ops = h.services.settings_ops();
    ops.update_module_config(
        ModuleId::Clerk,
        &ModuleConfigUpdate {
            config: serde_json::json!({ "publishable_key": PUBLISHABLE, "secret_key": SECRET })
                .as_object()
                .cloned()
                .unwrap(),
            clear: Vec::new(),
        },
        h.admin,
    )
    .await
    .unwrap();
    ops.toggle_module(ModuleId::Clerk, true, h.admin)
        .await
        .unwrap();
    Mock::given(method("GET"))
        .and(path_regex(r"^/fapi/[0-9a-f]+/\.well-known/jwks\.json$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "keys": [{ "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256", "n": IDP_N.trim(), "e": "AQAB" }]
        })))
        .mount(&h.clerk)
        .await;
}

async fn clerk_harness() -> Option<Harness> {
    let h = harness_with(vec![Arc::new(ClerkModule)]).await?;
    with_clerk(&h).await;
    Some(h)
}

fn frontend(h: &Harness) -> String {
    h.services.oauth_endpoints().clerk.frontend.clone().unwrap()
}

fn session_with(h: &Harness, key: &str, user: &str, extra: serde_json::Value) -> String {
    let now = Utc::now().timestamp();
    let mut claims = serde_json::json!({
        "iss": frontend(h),
        "sub": user,
        "azp": PANEL,
        "sid": "sess_2test",
        "iat": now,
        "nbf": now - 5,
        "exp": now + 60,
    });
    for (name, value) in extra.as_object().cloned().unwrap_or_default() {
        if value.is_null() {
            claims.as_object_mut().unwrap().remove(&name);
        } else {
            claims[name] = value;
        }
    }
    sign(key, KID, &claims)
}

fn session(h: &Harness, user: &str) -> String {
    session_with(h, IDP_KEY, user, serde_json::json!({}))
}

fn profile(id: &str, email: &str, strategy: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "object": "user",
        "username": "anna_s",
        "first_name": "Анна",
        "last_name": "Смирнова",
        "primary_email_address_id": "idn_main",
        "email_addresses": [
            {
                "id": "idn_spare",
                "email_address": "spare@example.com",
                "verification": { "status": "verified", "strategy": "email_code" }
            },
            {
                "id": "idn_main",
                "email_address": email,
                "verification": { "status": "verified", "strategy": strategy }
            }
        ],
        "banned": false,
        "locked": false,
    })
}

async fn answer(h: &Harness, user: &serde_json::Value) {
    let id = user["id"].as_str().unwrap();
    Mock::given(method("GET"))
        .and(path(format!("/v1/users/{id}")))
        .and(wiremock::matchers::header(
            "Authorization",
            format!("Bearer {SECRET}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(user))
        .mount(&h.clerk)
        .await;
}

fn origins() -> Vec<String> {
    vec![PANEL.to_string()]
}

async fn enter(h: &Harness, token: &str) -> ServiceResult<OauthFinish> {
    h.ops()
        .clerk_login(token, &origins(), None, None, &meta(), None)
        .await
}

async fn attach(
    h: &Harness,
    principal: &ClientPrincipal,
    token: &str,
) -> ServiceResult<OauthFinish> {
    h.ops()
        .clerk_link(principal, token, &origins(), &meta())
        .await
}

fn clerk_of(identities: &[Identity]) -> Option<&Identity> {
    identities.iter().find(|i| i.kind == IdentityKind::Clerk)
}

#[test]
fn почту_доказывает_только_её_владелец() {
    for strategy in ["email_code", "email_link", "reset_password_email_code"] {
        assert!(proven_by(strategy, "anna@example.com"), "{strategy}");
    }
    assert!(proven_by("from_oauth_google", "anna@gmail.com"));
    assert!(proven_by("from_oauth_token_google", "anna@googlemail.com"));
    assert!(!proven_by("from_oauth_google", "anna@company.example"));
    assert!(proven_by("from_oauth_apple", "anna@icloud.com"));
    assert!(proven_by("from_oauth_apple", "x7@privaterelay.appleid.com"));
    assert!(!proven_by("from_oauth_apple", "anna@company.example"));
    for strategy in [
        "from_oauth_github",
        "from_oauth_microsoft",
        "admin",
        "",
        "ticket",
    ] {
        assert!(!proven_by(strategy, "anna@gmail.com"), "{strategy}");
    }
    assert!(!proven_by("email_code", "без-собаки"));
}

#[tokio::test]
async fn вход_через_clerk_создаёт_клиента_по_токену_сессии() {
    let Some(h) = clerk_harness().await else {
        return;
    };
    answer(&h, &profile(USER, "Anna@Example.com", "email_code")).await;
    let login = confirmed(enter(&h, &session(&h, USER)).await);
    assert!(login.created);
    let identities = h.identities(login.principal.client_id).await;
    let identity = clerk_of(&identities).unwrap();
    assert_eq!(identity.value, USER);
    assert!(identity.verified);
    assert_eq!(identity.meta["email"], "anna@example.com");
    assert_eq!(identity.meta["login"], "anna_s");
    assert_eq!(identity.meta["first_name"], "Анна");
    let email = identities
        .iter()
        .find(|i| i.kind == IdentityKind::Email)
        .unwrap();
    assert_eq!(email.value, "anna@example.com");
    assert!(email.verified);
    {
        let mut conn = h.services.store().conn().await.unwrap();
        let via: Vec<String> = sqlx::query_scalar("SELECT via FROM site_signups ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
        assert_eq!(via, ["clerk"]);
        let audit: serde_json::Value = sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'client.oauth_registered' AND entity_id = $1",
        )
        .bind(login.principal.client_id.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert_eq!(audit["provider"], "clerk");
    }
    let again = confirmed(enter(&h, &session(&h, USER)).await);
    assert_eq!(again.principal.client_id, login.principal.client_id);
    assert!(!again.created);
    assert_eq!(h.clients_count().await, 1);
}

#[tokio::test]
async fn токен_сессии_clerk_проверяется_строго() {
    let Some(h) = clerk_harness().await else {
        return;
    };
    Mock::given(method("GET"))
        .and(path_regex("^/v1/users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile(
            USER,
            "anna@example.com",
            "email_code",
        )))
        .expect(1)
        .mount(&h.clerk)
        .await;
    let now = Utc::now().timestamp();
    let base = serde_json::json!({
        "iss": frontend(&h), "sub": USER, "azp": PANEL, "iat": now, "exp": now + 60,
    });
    let foreign_alg = jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        &base,
        &EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap();
    let no_kid = jsonwebtoken::encode(
        &Header::new(Algorithm::RS256),
        &base,
        &EncodingKey::from_rsa_pem(IDP_KEY.as_bytes()).unwrap(),
    )
    .unwrap();
    let cases = [
        (
            "чужой ключ",
            session_with(&h, STRANGER_KEY, USER, serde_json::json!({})),
        ),
        ("неизвестный kid", sign(IDP_KEY, "other-key", &base)),
        ("без kid", no_kid),
        ("HS256", foreign_alg),
        (
            "истёк",
            session_with(&h, IDP_KEY, USER, serde_json::json!({ "exp": now - 120 })),
        ),
        (
            "без срока",
            session_with(&h, IDP_KEY, USER, serde_json::json!({ "exp": null })),
        ),
        (
            "ещё рано",
            session_with(&h, IDP_KEY, USER, serde_json::json!({ "nbf": now + 120 })),
        ),
        (
            "чужой издатель",
            session_with(
                &h,
                IDP_KEY,
                USER,
                serde_json::json!({ "iss": "https://clerk.example.org" }),
            ),
        ),
        (
            "без azp",
            session_with(&h, IDP_KEY, USER, serde_json::json!({ "azp": null })),
        ),
        (
            "чужой azp",
            session_with(
                &h,
                IDP_KEY,
                USER,
                serde_json::json!({ "azp": "https://shop.example.org" }),
            ),
        ),
        (
            "не пользователь",
            session_with(&h, IDP_KEY, "org_2team", serde_json::json!({})),
        ),
        (
            "пустой user_",
            session_with(&h, IDP_KEY, "user_", serde_json::json!({})),
        ),
        (
            "путь в sub",
            session_with(&h, IDP_KEY, "user_2a/../b", serde_json::json!({})),
        ),
        ("пусто", String::new()),
        ("мусор", "not.a.token".to_string()),
        ("слишком длинный", "x".repeat(9000)),
    ];
    for (case, token) in &cases {
        assert_eq!(refused(enter(&h, token).await), "oauth.bad_token", "{case}");
    }
    let pending = session_with(&h, IDP_KEY, USER, serde_json::json!({ "sts": "pending" }));
    assert_eq!(refused(enter(&h, &pending).await), "oauth.refused");
    assert_eq!(h.clients_count().await, 0);
    let late = session_with(
        &h,
        IDP_KEY,
        USER,
        serde_json::json!({ "exp": now - 10, "azp": format!("{PANEL}/") }),
    );
    assert!(confirmed(enter(&h, &late).await).created);
}

#[tokio::test]
async fn почта_из_clerk_ведёт_в_прежний_аккаунт_только_если_доказана() {
    let Some(h) = clerk_harness().await else {
        return;
    };
    let owner = h.email_client("anna@example.com", true, true).await;
    answer(&h, &profile("user_2code", "anna@example.com", "email_code")).await;
    let login = confirmed(enter(&h, &session(&h, "user_2code")).await);
    assert_eq!(login.principal.client_id, owner);
    assert!(!login.created);
    assert_eq!(
        clerk_of(&h.identities(owner).await).unwrap().value,
        "user_2code"
    );

    let github = h.email_client("boris@example.com", true, true).await;
    answer(
        &h,
        &profile("user_2github", "boris@example.com", "from_oauth_github"),
    )
    .await;
    assert_eq!(
        refused(enter(&h, &session(&h, "user_2github")).await),
        "oauth.email_taken"
    );
    assert!(clerk_of(&h.identities(github).await).is_none());

    let draft = h.email_client("kira@example.com", false, true).await;
    answer(
        &h,
        &profile("user_2draft", "kira@example.com", "email_code"),
    )
    .await;
    assert_eq!(
        refused(enter(&h, &session(&h, "user_2draft")).await),
        "oauth.email_taken"
    );
    assert!(clerk_of(&h.identities(draft).await).is_none());

    let gmail = h.email_client("dina@gmail.com", true, false).await;
    answer(
        &h,
        &profile("user_2google", "dina@gmail.com", "from_oauth_google"),
    )
    .await;
    assert_eq!(
        confirmed(enter(&h, &session(&h, "user_2google")).await)
            .principal
            .client_id,
        gmail
    );

    let mut loose = profile("user_2loose", "anna@example.com", "email_code");
    loose["email_addresses"][1]["verification"]["status"] = serde_json::json!("unverified");
    answer(&h, &loose).await;
    let separate = confirmed(enter(&h, &session(&h, "user_2loose")).await);
    assert!(separate.created);
    assert_ne!(separate.principal.client_id, owner);
    assert!(
        !h.identities(separate.principal.client_id)
            .await
            .iter()
            .any(|i| i.kind == IdentityKind::Email)
    );
    assert_eq!(h.clients_count().await, 5);
}

#[tokio::test]
async fn ответ_clerk_о_пользователе_проверяется() {
    let Some(h) = clerk_harness().await else {
        return;
    };
    let mut banned = profile("user_2banned", "banned@example.com", "email_code");
    banned["banned"] = serde_json::json!(true);
    answer(&h, &banned).await;
    let mut locked = profile("user_2locked", "locked@example.com", "email_code");
    locked["locked"] = serde_json::json!(true);
    answer(&h, &locked).await;
    for (user, status) in [("user_2gone", 404), ("user_2key", 401), ("user_2down", 503)] {
        Mock::given(method("GET"))
            .and(path(format!("/v1/users/{user}")))
            .respond_with(ResponseTemplate::new(status))
            .mount(&h.clerk)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/v1/users/user_2swap"))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile(
            "user_2other",
            "swap@example.com",
            "email_code",
        )))
        .mount(&h.clerk)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/users/user_2junk"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html></html>"))
        .mount(&h.clerk)
        .await;
    for (user, code) in [
        ("user_2banned", "oauth.refused"),
        ("user_2locked", "oauth.refused"),
        ("user_2gone", "oauth.refused"),
        ("user_2key", "oauth.refused"),
        ("user_2down", "oauth.unavailable"),
        ("user_2swap", "oauth.bad_token"),
        ("user_2junk", "oauth.bad_token"),
    ] {
        assert_eq!(refused(enter(&h, &session(&h, user)).await), code, "{user}");
    }
    assert_eq!(h.clients_count().await, 0);
    let blocked = h.email_client("blocked@example.com", true, true).await;
    h.services
        .clients()
        .block(blocked, Some("спам"), crate::Actor::Admin(h.admin))
        .await
        .unwrap();
    answer(
        &h,
        &profile("user_2blocked", "blocked@example.com", "email_code"),
    )
    .await;
    assert_eq!(
        refused(enter(&h, &session(&h, "user_2blocked")).await),
        "oauth.blocked"
    );
    assert!(clerk_of(&h.identities(blocked).await).is_none());
}

#[tokio::test]
async fn привязка_и_отвязка_clerk_в_безопасности() {
    let Some(h) = clerk_harness().await else {
        return;
    };
    let client = h.telegram_client(5_093_118_431).await;
    let principal = h.cabinet(client).await;
    assert_eq!(
        h.ops().logins(client).await.unwrap().can_link,
        vec![Provider::Google, Provider::Apple, Provider::Clerk]
    );
    answer(&h, &profile(USER, "anna@example.com", "email_code")).await;
    assert_eq!(
        attach(&h, &principal, &session(&h, USER)).await.unwrap(),
        OauthFinish::Linked {
            provider: Provider::Clerk
        }
    );
    let view = h.ops().logins(client).await.unwrap();
    let linked = view
        .methods
        .iter()
        .find(|m| m.kind == IdentityKind::Clerk)
        .unwrap();
    assert_eq!(linked.account, "anna@example.com");
    assert!(linked.removable);
    assert_eq!(view.can_link, vec![Provider::Google, Provider::Apple]);
    assert!(
        !h.identities(client)
            .await
            .iter()
            .any(|i| i.kind == IdentityKind::Email)
    );
    assert_eq!(
        attach(&h, &principal, &session(&h, USER)).await.unwrap(),
        OauthFinish::Linked {
            provider: Provider::Clerk
        }
    );
    assert_eq!(
        confirmed(enter(&h, &session(&h, USER)).await)
            .principal
            .client_id,
        client
    );

    let stranger = h.telegram_client(5_093_118_432).await;
    let other = h.cabinet(stranger).await;
    assert_eq!(
        attach(&h, &other, &session(&h, USER))
            .await
            .unwrap_err()
            .code(),
        "oauth.taken"
    );
    answer(
        &h,
        &profile("user_2second", "second@example.com", "email_code"),
    )
    .await;
    assert_eq!(
        attach(&h, &principal, &session(&h, "user_2second"))
            .await
            .unwrap_err()
            .code(),
        "oauth.already_linked"
    );
    let elsewhere = session_with(
        &h,
        IDP_KEY,
        "user_2second",
        serde_json::json!({ "azp": "https://shop.example.org" }),
    );
    assert_eq!(
        attach(&h, &other, &elsewhere).await.unwrap_err().code(),
        "oauth.bad_token"
    );
    assert!(clerk_of(&h.identities(stranger).await).is_none());

    let view = h.ops().unlink(&principal, Provider::Clerk).await.unwrap();
    assert!(view.methods.iter().all(|m| m.kind != IdentityKind::Clerk));
    assert_eq!(
        h.ops()
            .unlink(&principal, Provider::Clerk)
            .await
            .unwrap_err()
            .code(),
        "oauth.not_linked"
    );
}

#[tokio::test]
async fn после_clerk_спрашивается_код_двухфакторного_входа() {
    let Some(h) = clerk_harness().await else {
        return;
    };
    let client = h.email_client("totp@example.com", true, false).await;
    let setup = h.services.auth().client_totp_setup(client).await.unwrap();
    let key = crate::totp::base32_decode(&setup.secret).unwrap();
    let step = (h.services.now().timestamp() / crate::totp::STEP_SECONDS) as u64;
    let code = crate::totp::code_at(&key, step, crate::totp::DIGITS).unwrap();
    h.services
        .auth()
        .client_totp_enable(client, &setup.secret, &code)
        .await
        .unwrap();
    answer(&h, &profile("user_2totp", "totp@example.com", "email_code")).await;
    let result = enter(&h, &session(&h, "user_2totp")).await.unwrap();
    assert!(
        matches!(result, OauthFinish::TotpRequired { .. }),
        "{result:?}"
    );
    let mut conn = h.services.store().conn().await.unwrap();
    let sessions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM client_sessions WHERE client_id = $1")
            .bind(client.0)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(sessions, 0);
}

#[tokio::test]
async fn форма_clerk_только_с_модулем_адресом_сайта_и_входом_на_сайт() {
    let Some(h) = harness_with(vec![Arc::new(ClerkModule)]).await else {
        return;
    };
    assert!(!h.ops().availability().clerk);
    assert_eq!(h.ops().clerk_public(), None);
    assert_eq!(refused(enter(&h, "token").await), "oauth.not_configured");
    with_clerk(&h).await;
    h.services
        .settings_ops()
        .toggle_module(ModuleId::Oauth, false, h.admin)
        .await
        .unwrap();
    let available = h.ops().availability();
    assert!(available.clerk);
    assert!(!available.google);
    assert!(
        serde_json::to_value(available)
            .unwrap()
            .get("clerk")
            .is_none()
    );
    assert_eq!(
        h.ops().clerk_public(),
        Some(ClerkPublic {
            publishable_key: PUBLISHABLE.into(),
            frontend_api: "fake.example.test".into(),
        })
    );
    let client = h.telegram_client(5_093_118_433).await;
    let principal = h.cabinet(client).await;
    for (address, shown) in [
        ("http://203.0.113.10:8080", false),
        ("http://localhost:5173/", true),
    ] {
        {
            let mut conn = h.services.store().conn().await.unwrap();
            conn.settings()
                .set(keys::PUBLIC_URL, &serde_json::json!(address), None)
                .await
                .unwrap();
        }
        h.services.reload().await.unwrap();
        assert_eq!(h.ops().availability().clerk, shown, "{address}");
        assert_eq!(h.ops().clerk_public().is_some(), shown, "{address}");
    }
    let access = ClientAccess {
        site_login: false,
        ..h.services.settings().client_access
    };
    h.services
        .settings_ops()
        .update_client_access(&access, h.admin)
        .await
        .unwrap();
    assert!(!h.ops().availability().clerk);
    assert_eq!(h.ops().clerk_public(), None);
    assert_eq!(refused(enter(&h, "token").await), "auth.site_off");
    assert_eq!(
        attach(&h, &principal, "token").await.unwrap_err().code(),
        "oauth.not_configured"
    );
}

#[tokio::test]
async fn регистрация_через_clerk_держит_пределы_и_просит_капчу() {
    let Some(h) = limited_with(
        vec![Arc::new(ClerkModule)],
        serde_json::json!({
            "site_minute": 1,
            "captcha": "turnstile",
            "captcha_site_key": "0x4AAAAAAAsite",
            "captcha_secret": "0x4AAAAAAAsecret-key",
            "captcha_signup": false,
        }),
    )
    .await
    else {
        return;
    };
    with_clerk(&h).await;
    let _verify = crate::scenario_tests::siteverify::siteverify(&h.services).await;
    signups_made(&h).await;
    answer(
        &h,
        &profile("user_2human", "human@example.com", "email_code"),
    )
    .await;
    let token = session(&h, "user_2human");
    assert_eq!(refused(enter(&h, &token).await), antibot::CAPTCHA_REQUIRED);
    assert_eq!(h.clients_count().await, 0);
    let login = confirmed(
        h.ops()
            .clerk_login(&token, &origins(), None, None, &meta(), Some("ok:signup"))
            .await,
    );
    assert!(login.created);
    let mut conn = h.services.store().conn().await.unwrap();
    let via: Vec<String> =
        sqlx::query_scalar("SELECT via FROM site_signups WHERE client_id IS NOT NULL")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(via, ["clerk"]);
}

#[tokio::test]
async fn предел_аккаунтов_с_адреса_действует_на_clerk() {
    let Some(h) = limited_with(
        vec![Arc::new(ClerkModule)],
        serde_json::json!({ "site_address_day": 1 }),
    )
    .await
    else {
        return;
    };
    with_clerk(&h).await;
    answer(
        &h,
        &profile("user_2first", "first@example.com", "email_code"),
    )
    .await;
    answer(&h, &profile("user_2next", "next@example.com", "email_code")).await;
    assert!(confirmed(enter(&h, &session(&h, "user_2first")).await).created);
    assert_eq!(
        refused(enter(&h, &session(&h, "user_2next")).await),
        signups::LIMIT_CODE
    );
    assert!(!confirmed(enter(&h, &session(&h, "user_2first")).await).created);
    assert_eq!(h.clients_count().await, 1);
}
