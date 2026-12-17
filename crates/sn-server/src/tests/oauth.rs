use super::*;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use sn_domain::client::{IdentityKind, NewIdentity};
use sn_modules::catalog::oauth::OauthModule;
use sn_services::oauth::{ClerkEndpoints, Endpoints, OauthEndpoints, YandexEndpoints, protocol};
use std::sync::atomic::{AtomicU32, Ordering};
use wiremock::matchers::{body_string_contains, method, path, path_regex};
use wiremock::{Mock, MockServer};

const IDP_KEY: &str = include_str!("../../../sn-services/src/oauth/testdata/idp_key.pem");
const IDP_N: &str = include_str!("../../../sn-services/src/oauth/testdata/idp_key.n");
const APPLE_KEY: &str = include_str!("../../../sn-services/src/oauth/testdata/apple_key.p8");
const GOOGLE_ID: &str = "1234-test.apps.googleusercontent.com";
const SERVICES_ID: &str = "com.example.signin";
const YANDEX_ID: &str = "test-yandex-app";
const YANDEX_SECRET: &str = "test-yandex-secret";
const PANEL: &str = "https://panel.example.com";
const KID: &str = "idp-1";

static CODES: AtomicU32 = AtomicU32::new(0);

async fn legacy_client(h: &OauthHttp, telegram_id: i64, old_id: &str) -> ClientId {
    let client = h.http.client(telegram_id).await;
    let mut conn = h.http.services().store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO legacy_ids (entity, old_id, new_id) VALUES ('bedolaga:client', $1, $2)",
    )
    .bind(old_id)
    .bind(client.0)
    .execute(conn.conn())
    .await
    .unwrap();
    client
}

const YANDEX_IMPORT: &str = "/api/admin/import/yandex-identity";

#[tokio::test]
async fn перенос_связи_яндекса_повторяется_без_изменений() {
    let Some(h) = oauth_http().await else { return };
    let token = h.http.owner().await;
    let client = legacy_client(&h, 790100, "legacy-77").await;
    let payload = json!({
        "source": "bedolaga",
        "legacy_user_id": "legacy-77",
        "namespace": "id",
        "subject": "12345",
        "verified": true,
        "provenance": "users.yandex_id из копии базы прежней панели",
    });
    for expected in [true, false] {
        let (status, body) = h
            .http
            .write(Method::POST, YANDEX_IMPORT, &token, payload.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["client_id"], client.0);
        assert_eq!(body["imported"], expected);
    }
    let mut conn = h.http.services().store().conn().await.unwrap();
    let identities = conn.clients().identities(client).await.unwrap();
    let yandex: Vec<_> = identities
        .iter()
        .filter(|i| i.kind == IdentityKind::Yandex)
        .collect();
    assert_eq!(yandex.len(), 1);
    assert_eq!(yandex[0].value, "id:12345");
    assert!(yandex[0].verified);
    assert_eq!(yandex[0].meta["source"], "bedolaga");
    assert_eq!(yandex[0].meta["legacy_user_id"], "legacy-77");
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'client.yandex_identity_imported' AND entity_id = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(audits, 1);
}

#[tokio::test]
async fn перенос_связи_яндекса_только_владельцу() {
    let Some(h) = oauth_http().await else { return };
    let owner = h.http.owner().await;
    let client = legacy_client(&h, 790109, "solo").await;
    let payload = json!({
        "source": "bedolaga",
        "legacy_user_id": "solo",
        "namespace": "id",
        "subject": "424242",
        "verified": true,
        "provenance": "users.yandex_id",
    });
    let (status, _, _) = h
        .http
        .send(Method::POST, YANDEX_IMPORT, None, Some(payload.clone()))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for (email, role) in [
        ("admin@example.com", AdminRole::Admin),
        ("support@example.com", AdminRole::Support),
        ("readonly@example.com", AdminRole::ReadOnly),
    ] {
        let token = h.http.admin(email, role).await;
        let (status, body) = h
            .http
            .write(Method::POST, YANDEX_IMPORT, &token, payload.clone())
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{email}: {body}");
    }
    let (status, created) = h
        .http
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({
                "name": "Перенос",
                "permissions": ["settings", "money", "clients_write"],
                "expires_in_days": 30,
                "password": PASSWORD,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();
    let (status, _) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &key, payload.clone())
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut conn = h.http.services().store().conn().await.unwrap();
    assert!(
        conn.clients()
            .identities(client)
            .await
            .unwrap()
            .iter()
            .all(|i| i.kind != IdentityKind::Yandex)
    );
    drop(conn);
    let (status, body) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &owner, payload)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["imported"], true);
}

#[tokio::test]
async fn перенос_связи_яндекса_отвергает_непроверенное_и_конфликты() {
    let Some(h) = oauth_http().await else { return };
    let owner = h.http.owner().await;
    legacy_client(&h, 790101, "a").await;
    let b = legacy_client(&h, 790102, "b").await;
    let base = json!({
        "source": "bedolaga",
        "legacy_user_id": "a",
        "namespace": "psuid",
        "subject": "pair-123",
        "oauth_client_id": "old-app",
        "verified": true,
        "provenance": "user_oauth_providers.provider_id, приложение прежней панели",
    });
    for (field, bad) in [
        ("verified", json!(false)),
        ("oauth_client_id", Value::Null),
        ("provenance", json!("")),
        ("subject", json!(" pair-123")),
        ("legacy_user_id", json!("a\n")),
    ] {
        let mut payload = base.clone();
        payload[field] = bad;
        let (status, body) = h
            .http
            .write(Method::POST, YANDEX_IMPORT, &owner, payload)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {body}");
        assert_eq!(body["error"]["code"], "import.yandex_invalid", "{body}");
    }
    let mut extra = base.clone();
    extra["email"] = json!("someone@example.com");
    let (status, _) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &owner, extra)
        .await;
    assert!(status.is_client_error());
    let mut unknown = base.clone();
    unknown["legacy_user_id"] = json!("missing");
    let (_, body) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &owner, unknown)
        .await;
    assert_eq!(body["error"]["code"], "import.yandex_unmapped");
    let (status, body) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &owner, base.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut conflict = base.clone();
    conflict["legacy_user_id"] = json!("b");
    let (_, body) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &owner, conflict)
        .await;
    assert_eq!(body["error"]["code"], "import.yandex_conflict");
    let mut changed = base;
    changed["subject"] = json!("pair-456");
    let (_, body) = h
        .http
        .write(Method::POST, YANDEX_IMPORT, &owner, changed)
        .await;
    assert_eq!(body["error"]["code"], "import.yandex_conflict");
    let mut conn = h.http.services().store().conn().await.unwrap();
    assert!(
        conn.clients()
            .identities(b)
            .await
            .unwrap()
            .iter()
            .all(|i| i.kind != IdentityKind::Yandex)
    );
}

#[tokio::test]
async fn вход_через_яндекс_по_http_с_кукой_и_редиректом() {
    let Some(h) = oauth_http().await else { return };
    let owner = h.http.owner().await;
    let client = h.http.client(790103).await;
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(site["oauth"]["yandex"], false);
    let (status, body) = h
        .http
        .write(
            Method::PUT,
            "/api/admin/modules/oauth/config",
            &owner,
            json!({
                "config": { "yandex_client_id": YANDEX_ID, "yandex_client_secret": YANDEX_SECRET },
                "clear": [],
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(YANDEX_SECRET));
    let mut tx = h.http.services().store().begin().await.unwrap();
    tx.clients()
        .add_identity(
            client,
            &NewIdentity::new(IdentityKind::Yandex, "id:12345", true).unwrap(),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(site["oauth"]["yandex"], true);
    let start = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/yandex",
            &[("origin", PANEL.into())],
            None,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.body);
    let cookie = start.cookie("sn_oauth").unwrap();
    for part in [
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Max-Age=600",
        "Path=/api/client/auth/oauth",
    ] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let browser = value_of(&cookie);
    let url = start.body["url"].as_str().unwrap();
    assert!(url.starts_with(&format!("{}/authorize?", h.yandex.uri())));
    let state = query(url, "state").unwrap();
    assert_eq!(query(url, "code_challenge_method").as_deref(), Some("S256"));
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains(format!(
            "code_verifier={}",
            protocol::code_verifier(&browser)
        )))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({ "access_token": "test-access" })),
        )
        .expect(1)
        .mount(&h.yandex)
        .await;
    Mock::given(method("GET"))
        .and(path("/info"))
        .and(wiremock::matchers::header(
            "Authorization",
            "OAuth test-access",
        ))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({ "id": "12345", "client_id": YANDEX_ID })),
        )
        .expect(1)
        .mount(&h.yandex)
        .await;
    let back = h
        .raw(
            Method::GET,
            &format!(
                "/api/client/auth/oauth/yandex/callback?state={state}&code=local-code&redirect=https://evil.example"
            ),
            &[("cookie", format!("sn_oauth={browser}"))],
            None,
        )
        .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER);
    assert_eq!(back.location(), Some("/cabinet/login?oauth=yandex"));
    let done = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/finish",
            &[
                ("cookie", format!("sn_oauth={browser}")),
                ("origin", PANEL.into()),
            ],
            None,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.body["login"]["created"], false);
    assert!(done.cookie("sn_client").is_some());
    assert!(done.cookie("sn_oauth").unwrap().contains("Max-Age=0"));
    assert!(!done.body.to_string().contains("test-access"));
    let session = value_of(&done.cookie("sn_client").unwrap());
    let (status, logins) = h.http.get("/api/client/security/logins", &session).await;
    assert_eq!(status, StatusCode::OK, "{logins}");
    assert!(
        logins["methods"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["kind"] == "yandex" && m["account"] == "аккаунт Яндекс")
    );
}

struct OauthHttp {
    http: Http,
    google: MockServer,
    apple: MockServer,
    yandex: MockServer,
    clerk: MockServer,
}

async fn jwks(server: &MockServer) -> Endpoints {
    Mock::given(method("GET"))
        .and(path_regex("^/keys/"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "keys": [{ "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256", "n": IDP_N.trim(), "e": "AQAB" }]
        })))
        .mount(server)
        .await;
    Endpoints {
        jwks: format!("{}/keys/{}", server.uri(), Uuid::new_v4().simple()),
        ..Endpoints::at(&server.uri())
    }
}

async fn oauth_http() -> Option<OauthHttp> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(Utc::now()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(
            ModuleRegistry::new(vec![
                Arc::new(OauthModule),
                Arc::new(sn_modules::catalog::antibot::AntibotModule),
                Arc::new(sn_modules::catalog::clerk::ClerkModule),
            ])
            .unwrap(),
        ),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks {
            public_url: Some(PANEL.into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let google = MockServer::start().await;
    let apple = MockServer::start().await;
    let yandex = MockServer::start().await;
    let clerk = MockServer::start().await;
    services.set_oauth_endpoints(OauthEndpoints {
        google: jwks(&google).await,
        apple: jwks(&apple).await,
        yandex: YandexEndpoints::at(&yandex.uri()),
        clerk: ClerkEndpoints {
            api: format!("{}/v1", clerk.uri()),
            frontend: Some(format!("{}/fapi/{}", clerk.uri(), Uuid::new_v4().simple())),
        },
    });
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
    let owner = http.owner().await;
    let (status, body) = http
        .write(
            Method::PUT,
            "/api/admin/modules/oauth/config",
            &owner,
            json!({ "config": {
                "google_client_id": GOOGLE_ID,
                "google_client_secret": "GOCSPX-test",
                "apple_services_id": SERVICES_ID,
                "apple_team_id": "TEAM123456",
                "apple_key_id": "KEY1234567",
                "apple_private_key": APPLE_KEY,
            }}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["config"]["apple_team_id"], "TEAM123456");
    assert!(
        body["config"]
            .get("apple_private_key")
            .is_none_or(|v| v.as_str() != Some(APPLE_KEY))
    );
    let (status, body) = http
        .write(
            Method::PATCH,
            "/api/admin/modules/oauth",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], true);
    assert_eq!(body["warning"], Value::Null);
    Some(OauthHttp {
        http,
        google,
        apple,
        yandex,
        clerk,
    })
}

struct Raw {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Raw {
    fn cookies(&self) -> Vec<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok().map(str::to_string))
            .collect()
    }

    fn cookie(&self, name: &str) -> Option<String> {
        self.cookies()
            .into_iter()
            .find(|c| c.starts_with(&format!("{name}=")))
    }

    fn location(&self) -> Option<&str> {
        self.headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
    }
}

fn value_of(cookie: &str) -> String {
    cookie
        .split(';')
        .next()
        .and_then(|pair| pair.split_once('='))
        .map(|(_, v)| v.to_string())
        .unwrap_or_default()
}

fn query(url: &str, key: &str) -> Option<String> {
    url.split_once('?')?
        .1
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
}

impl OauthHttp {
    async fn raw(
        &self,
        method: Method,
        uri: &str,
        headers: &[(&str, String)],
        body: Option<(&str, String)>,
    ) -> Raw {
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, value.as_str());
        }
        let request = match body {
            Some((kind, body)) => builder
                .header(header::CONTENT_TYPE, kind)
                .body(Body::from(body))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let response = router(self.http.state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        Raw {
            status,
            headers,
            body: body_json(response).await,
        }
    }

    async fn reply(
        &self,
        server: &MockServer,
        audience: &str,
        browser: &str,
        code: &str,
        sub: &str,
        extra: Value,
    ) {
        let now = Utc::now().timestamp();
        let mut claims = json!({
            "iss": server.uri(), "aud": audience, "sub": sub, "nonce": protocol::nonce(browser),
            "iat": now, "exp": now + 600,
        });
        for (key, value) in extra.as_object().cloned().unwrap_or_default() {
            claims[key] = value;
        }
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(KID.into());
        let token = jsonwebtoken::encode(
            &header,
            &claims,
            &EncodingKey::from_rsa_pem(IDP_KEY.as_bytes()).unwrap(),
        )
        .unwrap();
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains(format!("code={code}")))
            .respond_with(
                wiremock::ResponseTemplate::new(200).set_body_json(json!({ "id_token": token })),
            )
            .mount(server)
            .await;
    }
}

fn code() -> String {
    format!("srv-{:08}-end", CODES.fetch_add(1, Ordering::Relaxed))
}

#[tokio::test]
async fn вход_через_google_и_apple_по_http_с_куками_и_переадресацией() {
    let Some(h) = oauth_http().await else { return };
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(
        site["oauth"],
        json!({ "google": true, "apple": true, "yandex": false })
    );
    let started = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/google",
            &[("origin", PANEL.into())],
            Some(("application/json", json!({ "ref": "FRIEND42" }).to_string())),
        )
        .await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.body);
    let url = started.body["url"].as_str().unwrap().to_string();
    assert!(url.starts_with(&format!("{}/authorize?", h.google.uri())));
    let cookie = started.cookie("sn_oauth").unwrap();
    assert!(cookie.contains("Path=/api/client/auth/oauth"), "{cookie}");
    assert!(
        cookie.contains("HttpOnly")
            && cookie.contains("SameSite=Lax")
            && cookie.contains("Max-Age=600"),
        "{cookie}"
    );
    assert!(cookie.contains("Secure"), "{cookie}");
    assert!(started.body.get("browser").is_none());
    let browser = value_of(&cookie);
    let state = query(&url, "state").unwrap();
    let google_code = code();
    h.reply(
        &h.google,
        GOOGLE_ID,
        &browser,
        &google_code,
        "9001",
        json!({ "email": "neo@gmail.com", "email_verified": true }),
    )
    .await;
    let back = h
        .raw(
            Method::GET,
            &format!("/api/client/auth/oauth/google/callback?state={state}&code={google_code}&scope=openid"),
            &[("cookie", format!("sn_oauth={browser}"))],
            None,
        )
        .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER);
    assert_eq!(back.location(), Some("/cabinet/login?oauth=google"));
    let evil = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/finish",
            &[
                ("cookie", format!("sn_oauth={browser}")),
                ("origin", "https://evil.example".into()),
                ("sec-fetch-site", "cross-site".into()),
            ],
            None,
        )
        .await;
    assert_eq!(evil.status, StatusCode::FORBIDDEN);
    let done = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/finish",
            &[
                ("cookie", format!("sn_oauth={browser}")),
                ("origin", PANEL.into()),
            ],
            None,
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.body["status"], "confirmed");
    assert_eq!(done.body["login"]["created"], true);
    let session = done.cookie("sn_client").unwrap();
    assert!(session.contains("SameSite=Lax"));
    let cleared = done.cookie("sn_oauth").unwrap();
    assert!(cleared.contains("Max-Age=0"), "{cleared}");
    let token = value_of(&session);
    let (status, me) = h.http.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["email"], "neo@gmail.com");
    let again = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/finish",
            &[("cookie", format!("sn_oauth={browser}"))],
            None,
        )
        .await;
    assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(again.body["error"]["code"], "oauth.no_request");

    let (status, logins) = h.http.get("/api/client/security/logins", &token).await;
    assert_eq!(status, StatusCode::OK, "{logins}");
    assert_eq!(logins["can_link"], json!(["apple"]));
    let link = h
        .raw(
            Method::POST,
            "/api/client/security/logins/apple",
            &[("authorization", format!("Bearer {token}"))],
            None,
        )
        .await;
    assert_eq!(link.status, StatusCode::OK, "{}", link.body);
    let cookie = link.cookie("sn_oauth").unwrap();
    assert!(
        cookie.contains("SameSite=None") && cookie.contains("Secure"),
        "{cookie}"
    );
    let browser = value_of(&cookie);
    let url = link.body["url"].as_str().unwrap().to_string();
    assert_eq!(query(&url, "response_mode").as_deref(), Some("form_post"));
    let state = query(&url, "state").unwrap();
    let apple_code = code();
    h.reply(
        &h.apple,
        SERVICES_ID,
        &browser,
        &apple_code,
        "000111.apple",
        json!({ "email": "relay1@privaterelay.appleid.com", "email_verified": "true", "is_private_email": "true" }),
    )
    .await;
    let back = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/apple/callback",
            &[
                ("cookie", format!("sn_oauth={browser}")),
                ("origin", "https://appleid.apple.com".into()),
                ("sec-fetch-site", "cross-site".into()),
            ],
            Some((
                "application/x-www-form-urlencoded",
                format!("state={state}&code={apple_code}&user=%7B%22name%22%3A%7B%22firstName%22%3A%22Neo%22%7D%7D"),
            )),
        )
        .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER);
    assert_eq!(back.location(), Some("/cabinet/security?oauth=apple"));
    let linked = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/finish",
            &[("cookie", format!("sn_oauth={browser}"))],
            None,
        )
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.body);
    assert_eq!(
        linked.body,
        json!({ "status": "linked", "provider": "apple" })
    );
    let (status, logins) = h.http.get("/api/client/security/logins", &token).await;
    assert_eq!(status, StatusCode::OK);
    let kinds: Vec<&str> = logins["methods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["google", "email", "apple"]);
    let apple = logins["methods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["kind"] == "apple")
        .unwrap();
    assert_eq!(apple["account"], "почта скрыта");
    assert_eq!(apple["removable"], true);
    let (status, _, after) = h
        .http
        .send(
            Method::DELETE,
            "/api/client/security/logins/google",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert!(
        after["methods"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["kind"] != "google")
    );
    let (status, _, refused) = h
        .http
        .send(
            Method::DELETE,
            "/api/client/security/logins/apple",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "oauth.last_method");
    let (status, _, _) = h
        .http
        .send(
            Method::DELETE,
            "/api/client/security/logins/github",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ответ_без_куки_и_выключенный_модуль_не_пускают() {
    let Some(h) = oauth_http().await else { return };
    let started = h
        .raw(Method::POST, "/api/client/auth/oauth/apple", &[], None)
        .await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.body);
    let url = started.body["url"].as_str().unwrap().to_string();
    let state = query(&url, "state").unwrap();
    let back = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/apple/callback",
            &[],
            Some((
                "application/x-www-form-urlencoded",
                format!("state={state}&code=stolen"),
            )),
        )
        .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER);
    assert_eq!(back.location(), Some("/cabinet/login?oauth=apple"));
    let finish = h
        .raw(Method::POST, "/api/client/auth/oauth/finish", &[], None)
        .await;
    assert_eq!(finish.body["error"]["code"], "oauth.no_request");
    let junk = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/apple/callback",
            &[],
            Some(("application/json", "{}".into())),
        )
        .await;
    assert_eq!(junk.status, StatusCode::SEE_OTHER);
    let owner = h.http.owner().await;
    let (status, _) = h
        .http
        .write(
            Method::PATCH,
            "/api/admin/modules/oauth",
            &owner,
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(
        site["oauth"],
        json!({ "google": false, "apple": false, "yandex": false })
    );
    let refused = h
        .raw(Method::POST, "/api/client/auth/oauth/google", &[], None)
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["error"]["code"], "oauth.not_configured");
}

#[tokio::test]
async fn старт_входа_через_google_запоминает_метку_сайта() {
    let Some(h) = oauth_http().await else { return };
    let started = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/google",
            &[("origin", PANEL.into())],
            Some((
                "application/json",
                json!({ "ref": "FRIEND42", "utm": { "source": "tiktok", "campaign": "osen", "term": "bad value" } })
                    .to_string(),
            )),
        )
        .await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.body);
    let broken = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/google",
            &[("origin", PANEL.into())],
            Some(("application/json", json!({ "utm": ["s_vk"] }).to_string())),
        )
        .await;
    assert_eq!(broken.status, StatusCode::OK, "{}", broken.body);
    let mut conn = h.http.services().store().conn().await.unwrap();
    let saved: Vec<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT referral, utm FROM oauth_requests ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(
        saved,
        vec![
            (Some("FRIEND42".into()), Some("s_tiktok__k_osen".into())),
            (None, None)
        ]
    );
}

#[tokio::test]
async fn отказ_с_капчей_не_снимает_куку_входа_а_с_ответом_аккаунт_создаётся() {
    let Some(h) = oauth_http().await else { return };
    let services = h.http.services();
    super::captcha::antibot_on(
        &h.http,
        json!({
            "site_minute": 1,
            "captcha": "turnstile",
            "captcha_site_key": "0x4AAAAAAAsite",
            "captcha_secret": super::captcha::SECRET,
            "captcha_signup": false,
        }),
    )
    .await;
    let _verify = super::captcha::siteverify(&h.http).await;
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(site["captcha"], Value::Null);
    assert_eq!(
        site["captcha_spare"],
        json!({ "provider": "turnstile", "site_key": "0x4AAAAAAAsite" })
    );
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO site_signups (via, created_at) VALUES ('code', now()), ('code', now() + interval '1 minute')",
        )
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let started = h
        .raw(
            Method::POST,
            "/api/client/auth/oauth/google",
            &[("origin", PANEL.into())],
            Some(("application/json", "{}".into())),
        )
        .await;
    let browser = value_of(&started.cookie("sn_oauth").unwrap());
    let state = query(started.body["url"].as_str().unwrap(), "state").unwrap();
    let google_code = code();
    h.reply(
        &h.google,
        GOOGLE_ID,
        &browser,
        &google_code,
        "9101",
        json!({ "email": "wave@gmail.com", "email_verified": true }),
    )
    .await;
    h.raw(
        Method::GET,
        &format!("/api/client/auth/oauth/google/callback?state={state}&code={google_code}"),
        &[("cookie", format!("sn_oauth={browser}"))],
        None,
    )
    .await;
    let finish = |body: Value| {
        let h = &h;
        let browser = browser.clone();
        async move {
            h.raw(
                Method::POST,
                "/api/client/auth/oauth/finish",
                &[
                    ("cookie", format!("sn_oauth={browser}")),
                    ("origin", PANEL.into()),
                ],
                Some(("application/json", body.to_string())),
            )
            .await
        }
    };
    for (body, code) in [
        (json!({}), "antibot.captcha"),
        (json!({ "captcha": "bad" }), "antibot.failed"),
    ] {
        let asked = finish(body).await;
        assert_eq!(asked.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(asked.body["error"]["code"], code);
        assert!(asked.cookie("sn_oauth").is_none(), "кука входа остаётся");
        assert!(asked.cookie("sn_client").is_none());
    }
    let done = finish(json!({ "captcha": "ok:signup" })).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.body["login"]["created"], true);
    assert!(done.cookie("sn_client").is_some());
    assert!(done.cookie("sn_oauth").unwrap().contains("Max-Age=0"));
}

const CLERK_PUBLISHABLE: &str = "pk_test_ZmFrZS5leGFtcGxlLnRlc3Qk";
const CLERK_SECRET: &str = "sk_test_fakeSecret123";

impl OauthHttp {
    fn clerk_session(&self, user: &str) -> String {
        let now = Utc::now().timestamp();
        let frontend = self
            .http
            .services()
            .oauth_endpoints()
            .clerk
            .frontend
            .clone()
            .unwrap();
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(KID.into());
        jsonwebtoken::encode(
            &header,
            &json!({ "iss": frontend, "sub": user, "azp": PANEL, "iat": now, "nbf": now, "exp": now + 60 }),
            &EncodingKey::from_rsa_pem(IDP_KEY.as_bytes()).unwrap(),
        )
        .unwrap()
    }

    async fn clerk_user(&self, id: &str, email: &str) {
        Mock::given(method("GET"))
            .and(path(format!("/v1/users/{id}")))
            .and(wiremock::matchers::header(
                "Authorization",
                format!("Bearer {CLERK_SECRET}").as_str(),
            ))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
                "id": id,
                "primary_email_address_id": "idn_main",
                "email_addresses": [{
                    "id": "idn_main",
                    "email_address": email,
                    "verification": { "status": "verified", "strategy": "email_code" }
                }],
            })))
            .mount(&self.clerk)
            .await;
    }

    async fn clerk_post(&self, path: &str, headers: &[(&str, String)], body: Value) -> Raw {
        self.raw(
            Method::POST,
            path,
            headers,
            Some(("application/json", body.to_string())),
        )
        .await
    }
}

#[tokio::test]
async fn вход_и_привязка_через_clerk_по_http() {
    let Some(h) = oauth_http().await else { return };
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(site["clerk"], Value::Null);
    let owner = h.http.owner().await;
    let (status, body) = h
        .http
        .write(
            Method::PUT,
            "/api/admin/modules/clerk/config",
            &owner,
            json!({ "config": { "publishable_key": CLERK_PUBLISHABLE, "secret_key": CLERK_SECRET } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(CLERK_SECRET));
    let (status, body) = h
        .http
        .write(
            Method::PATCH,
            "/api/admin/modules/clerk",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], true);
    assert_eq!(body["warning"], sn_modules::catalog::clerk::TEST_KEYS);
    Mock::given(method("GET"))
        .and(path_regex(r"^/fapi/[0-9a-f]+/\.well-known/jwks\.json$"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "keys": [{ "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256", "n": IDP_N.trim(), "e": "AQAB" }]
        })))
        .mount(&h.clerk)
        .await;
    let (_, _, site) = h
        .http
        .send(Method::GET, "/api/public/site", None, None)
        .await;
    assert_eq!(
        site["clerk"],
        json!({ "publishable_key": CLERK_PUBLISHABLE, "frontend_api": "fake.example.test" })
    );
    assert_eq!(
        site["oauth"],
        json!({ "google": true, "apple": true, "yandex": false })
    );

    let dir = std::env::temp_dir().join(format!("sn-web-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("index.html"),
        "<!doctype html><title>STEALTHNET</title>",
    )
    .unwrap();
    let mut state = h.http.state.clone();
    state.config = Arc::new(ServerConfig {
        web_dir: Some(dir.clone()),
        public_url: Some(PANEL.into()),
        ..ServerConfig::default()
    });
    let (status, page, _) = fetch(&state, Method::GET, "/cabinet/login").await;
    assert_eq!(status, StatusCode::OK);
    let report = page[header::CONTENT_SECURITY_POLICY_REPORT_ONLY]
        .to_str()
        .unwrap();
    assert!(
        report.contains("script-src 'self' https://fake.example.test https://challenges.cloudflare.com https://*.protect.clerk.com;"),
        "{report}"
    );
    assert!(
        report.contains(
            "connect-src 'self' https://fake.example.test https://*.protect.clerk.com:*;"
        ),
        "{report}"
    );
    let (_, admin, _) = fetch(&state, Method::GET, "/admin/clients").await;
    assert!(
        !admin[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("clerk")
    );
    std::fs::remove_dir_all(&dir).ok();

    h.clerk_user("user_2neo", "Neo@Example.com").await;
    let token = h.clerk_session("user_2neo");
    let evil = h
        .clerk_post(
            "/api/client/auth/clerk",
            &[
                ("origin", "https://evil.example".into()),
                ("sec-fetch-site", "cross-site".into()),
            ],
            json!({ "token": token }),
        )
        .await;
    assert_eq!(evil.status, StatusCode::FORBIDDEN);
    assert!(evil.cookie("sn_client").is_none());
    let bad = h
        .clerk_post(
            "/api/client/auth/clerk",
            &[("origin", PANEL.into())],
            json!({ "token": "not.a.token" }),
        )
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad.body["error"]["code"], "oauth.bad_token");
    assert!(bad.cookie("sn_client").is_none());
    let done = h
        .clerk_post(
            "/api/client/auth/clerk",
            &[("origin", PANEL.into())],
            json!({ "token": token, "ref": "FRIEND42" }),
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.body["status"], "confirmed");
    assert_eq!(done.body["login"]["created"], true);
    let session = done.cookie("sn_client").unwrap();
    assert!(
        session.contains("SameSite=Lax") && session.contains("HttpOnly"),
        "{session}"
    );
    let (status, me) = h.http.get("/api/client/me", &value_of(&session)).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["email"], "neo@example.com");
    let redirect = h
        .clerk_post(
            "/api/client/auth/oauth/clerk",
            &[("origin", PANEL.into())],
            json!({}),
        )
        .await;
    assert_eq!(redirect.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(redirect.body["error"]["code"], "oauth.not_configured");

    let client = h.http.client(790300).await;
    let bearer = h.http.client_token(client).await;
    let (status, logins) = h.http.get("/api/client/security/logins", &bearer).await;
    assert_eq!(status, StatusCode::OK, "{logins}");
    assert_eq!(logins["can_link"], json!(["google", "apple", "clerk"]));
    let auth = [("authorization", format!("Bearer {bearer}"))];
    let empty = h
        .raw(
            Method::POST,
            "/api/client/security/logins/clerk",
            &auth,
            None,
        )
        .await;
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(empty.body["error"]["code"], "oauth.bad_token");
    h.clerk_user("user_2trinity", "trinity@example.com").await;
    let linked = h
        .clerk_post(
            "/api/client/security/logins/clerk",
            &auth,
            json!({ "token": h.clerk_session("user_2trinity") }),
        )
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.body);
    assert_eq!(
        linked.body,
        json!({ "status": "linked", "provider": "clerk" })
    );
    let taken = h
        .clerk_post(
            "/api/client/security/logins/clerk",
            &auth,
            json!({ "token": h.clerk_session("user_2neo") }),
        )
        .await;
    assert_eq!(taken.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(taken.body["error"]["code"], "oauth.taken");
    let (status, logins) = h.http.get("/api/client/security/logins", &bearer).await;
    assert_eq!(status, StatusCode::OK, "{logins}");
    assert!(
        logins["methods"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["kind"] == "clerk"
                && m["account"] == "trinity@example.com"
                && m["removable"] == true)
    );
    let (status, _, view) = h
        .http
        .send(
            Method::DELETE,
            "/api/client/security/logins/clerk",
            Some(&bearer),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(
        view["methods"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["kind"] != "clerk")
    );
}

#[tokio::test]
async fn новый_клиент_из_google_apple_яндекса_и_clerk_сначала_принимает_документы() {
    let Some(h) = oauth_http().await else { return };
    let owner = h.http.owner().await;
    for (id, config) in [
        (
            "oauth",
            json!({ "yandex_client_id": YANDEX_ID, "yandex_client_secret": YANDEX_SECRET }),
        ),
        (
            "clerk",
            json!({ "publishable_key": CLERK_PUBLISHABLE, "secret_key": CLERK_SECRET }),
        ),
    ] {
        let (status, body) = h
            .http
            .write(
                Method::PUT,
                &format!("/api/admin/modules/{id}/config"),
                &owner,
                json!({ "config": config, "clear": [] }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = h
        .http
        .write(
            Method::PATCH,
            "/api/admin/modules/clerk",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    super::consent::publish(
        &h.http,
        &owner,
        "https://example.com/offer",
        json!({ "site": true }),
    )
    .await;

    for provider in ["google", "apple", "yandex"] {
        let started = h
            .raw(
                Method::POST,
                &format!("/api/client/auth/oauth/{provider}"),
                &[("origin", PANEL.into())],
                None,
            )
            .await;
        assert_eq!(started.status, StatusCode::OK, "{}", started.body);
        let browser = value_of(&started.cookie("sn_oauth").unwrap());
        let state = query(started.body["url"].as_str().unwrap(), "state").unwrap();
        let code = code();
        let cookie = [("cookie", format!("sn_oauth={browser}"))];
        let callback = format!("/api/client/auth/oauth/{provider}/callback");
        let back = match provider {
            "apple" => {
                h.reply(
                    &h.apple,
                    SERVICES_ID,
                    &browser,
                    &code,
                    "000222.apple",
                    json!({ "email": "relay2@privaterelay.appleid.com", "email_verified": "true" }),
                )
                .await;
                h.raw(
                    Method::POST,
                    &callback,
                    &cookie,
                    Some((
                        "application/x-www-form-urlencoded",
                        format!("state={state}&code={code}"),
                    )),
                )
                .await
            }
            _ => {
                if provider == "google" {
                    h.reply(
                        &h.google,
                        GOOGLE_ID,
                        &browser,
                        &code,
                        "9100",
                        json!({ "email": "trinity@gmail.com", "email_verified": true }),
                    )
                    .await;
                } else {
                    Mock::given(method("POST"))
                        .and(path("/token"))
                        .respond_with(
                            wiremock::ResponseTemplate::new(200)
                                .set_body_json(json!({ "access_token": "test-access" })),
                        )
                        .mount(&h.yandex)
                        .await;
                    Mock::given(method("GET"))
                        .and(path("/info"))
                        .respond_with(
                            wiremock::ResponseTemplate::new(200)
                                .set_body_json(json!({ "id": "777001", "client_id": YANDEX_ID })),
                        )
                        .mount(&h.yandex)
                        .await;
                }
                h.raw(
                    Method::GET,
                    &format!("{callback}?state={state}&code={code}"),
                    &cookie,
                    None,
                )
                .await
            }
        };
        assert_eq!(back.status, StatusCode::SEE_OTHER, "{provider}");
        let done = h
            .raw(
                Method::POST,
                "/api/client/auth/oauth/finish",
                &[
                    ("cookie", format!("sn_oauth={browser}")),
                    ("origin", PANEL.into()),
                ],
                None,
            )
            .await;
        assert_eq!(done.status, StatusCode::OK, "{provider}: {}", done.body);
        assert_eq!(done.body["login"]["created"], true, "{provider}");
        let token = value_of(&done.cookie("sn_client").unwrap());
        super::consent::passes_gate(&h.http, &token).await;
    }

    Mock::given(method("GET"))
        .and(path_regex(r"^/fapi/[0-9a-f]+/\.well-known/jwks\.json$"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "keys": [{ "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256", "n": IDP_N.trim(), "e": "AQAB" }]
        })))
        .mount(&h.clerk)
        .await;
    h.clerk_user("user_2morpheus", "morpheus@example.com").await;
    let done = h
        .clerk_post(
            "/api/client/auth/clerk",
            &[("origin", PANEL.into())],
            json!({ "token": h.clerk_session("user_2morpheus") }),
        )
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(done.body["login"]["created"], true);
    let token = value_of(&done.cookie("sn_client").unwrap());
    super::consent::passes_gate(&h.http, &token).await;
}
