use super::mini_account::{Letters, letter_code, local_smtp, mini_http};
use super::*;
use sn_domain::SubscriptionId;
use sn_domain::module::ModuleId;
use sn_domain::settings::TrialSettings;
use sn_domain::tariff::ExtraDevices;
use sn_services::settings::ModuleConfigUpdate;

const DEVICE: &str = "a1b2c3d4e5f60718";
const ROOT: &str = "/api/client/app";

fn squad() -> SquadId {
    SquadId(Uuid::from_u128(1))
}

async fn open(h: &Http) {
    h.remna.set_squads(vec![InternalSquad {
        uuid: squad().0,
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::TRIAL,
                &TrialSettings::single(true, 3, vec![squad()], TrafficPolicy::UNLIMITED, 1),
                None,
            )
            .await
            .unwrap();
    }
    h.services()
        .modules()
        .set_enabled(h.services().store(), ModuleId::AppApi, true, None)
        .await
        .unwrap();
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }

    fn error(&self) -> (u16, String) {
        let body = self.json();
        assert_eq!(body["success"], json!(false), "{}", self.text);
        assert!(
            !body["message"].as_str().unwrap_or_default().is_empty(),
            "{}",
            self.text
        );
        (
            self.status.as_u16(),
            body["error"].as_str().unwrap_or_default().to_string(),
        )
    }
}

struct Call<'a> {
    method: Method,
    path: &'a str,
    token: Option<&'a str>,
    headers: &'a [(&'a str, &'a str)],
    body: Option<String>,
}

fn call<'a>(method: Method, path: &'a str) -> Call<'a> {
    Call {
        method,
        path,
        token: None,
        headers: &[],
        body: None,
    }
}

impl<'a> Call<'a> {
    fn token(mut self, token: &'a str) -> Self {
        self.token = Some(token);
        self
    }

    fn headers(mut self, headers: &'a [(&'a str, &'a str)]) -> Self {
        self.headers = headers;
        self
    }

    fn body(mut self, body: Value) -> Self {
        self.body = Some(body.to_string());
        self
    }

    fn raw(mut self, body: &str) -> Self {
        self.body = Some(body.to_string());
        self
    }

    async fn send(self, h: &Http) -> Reply {
        let mut builder = Request::builder()
            .method(self.method)
            .uri(format!("{ROOT}{}", self.path));
        if let Some(token) = self.token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (name, value) in self.headers {
            builder = builder.header(*name, *value);
        }
        let request = builder
            .body(self.body.map(Body::from).unwrap_or_default())
            .unwrap();
        let response = router(h.state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        Reply {
            status,
            headers,
            text: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }
}

async fn guest(h: &Http) -> (String, Value) {
    let reply = call(Method::POST, "/guest/login")
        .body(json!({ "device_id": DEVICE }))
        .send(h)
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    let body = reply.json();
    (body["auth_token"].as_str().unwrap().to_string(), body)
}

#[tokio::test]
async fn выключенный_модуль_не_открывает_методы_приложения() {
    let Some(h) = http().await else { return };
    for (method, path) in [
        (Method::POST, "/guest/login"),
        (Method::POST, "/key/login"),
        (Method::GET, "/status"),
        (Method::GET, "/plans"),
        (Method::POST, "/payments/create"),
        (Method::GET, "/payment-return"),
        (Method::POST, "/account/login"),
        (Method::GET, "/account/delete"),
        (Method::POST, "/account/delete"),
        (Method::DELETE, "/account/devices/abc"),
        (Method::POST, "/token/refresh"),
    ] {
        let reply = call(method.clone(), path)
            .body(json!({ "device_id": DEVICE }))
            .send(&h)
            .await;
        assert_eq!(reply.error(), (404, "not_found".into()), "{method} {path}");
    }
    let mut conn = h.services().store().conn().await.unwrap();
    let clients: i64 = sqlx::query_scalar("SELECT count(*) FROM clients")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(clients, 0);
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn гость_входит_и_читает_статус() {
    let Some(h) = http().await else { return };
    open(&h).await;
    let reply = call(Method::POST, "/guest/login")
        .body(json!({
            "deviceId": DEVICE,
            "fingerprint": "5f2b5f2b5f2b5f2b",
            "osVersion": 14,
            "device_model": "Pixel 8",
            "appVersion": "1.0.0",
            "lang": "ru",
            "unknown": { "a": 1 }
        }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    assert!(reply.headers.get(header::SET_COOKIE).is_none());
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let body = reply.json();
    assert_eq!(body["success"], json!(true));
    assert_eq!(body["user_type"], "guest");
    assert_eq!(body["email"], Value::Null);
    assert_eq!(body["pending_email"], Value::Null);
    assert_eq!(body["device_bound"], json!(true));
    assert_eq!(body["is_new"], json!(true));
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(body["subscription"]["status"], "trial");
    assert_eq!(body["subscription"]["trial_duration_hours"], 72);
    assert_eq!(body["subscription"]["trial_denied_reason"], Value::Null);
    assert_eq!(body["subscription"]["device_limit"], 1);
    assert_eq!(body["subscription"]["tariff"], Value::Null);
    assert_eq!(body["vpn_profile"]["status"], "active");
    assert_eq!(
        body["vpn_profile"]["config"],
        body["vpn_profile"]["subscription_url"]
    );
    for at in [
        &body["server_time"],
        &body["token_expires_at"],
        &body["subscription"]["expires_at"],
        &body["subscription"]["trial_ends_at"],
    ] {
        let at = at.as_str().unwrap();
        assert!(at.ends_with('Z') && at.len() == 24, "{at}");
    }
    let token = body["auth_token"].as_str().unwrap().to_string();
    let devices = h.remna.devices(h.remna.users()[0].id);
    assert_eq!(devices[0].hwid, DEVICE);
    assert_eq!(devices[0].platform.as_deref(), Some("android"));
    assert_eq!(devices[0].os_version.as_deref(), Some("14"));

    let again = call(Method::POST, "/guest/login")
        .body(json!({ "device_id": DEVICE }))
        .send(&h)
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text);
    assert_eq!(again.json()["is_new"], json!(false));
    assert_eq!(again.json()["user_id"], body["user_id"]);

    for path in ["/status", "/subscription/status"] {
        let reply = call(Method::GET, path).token(&token).send(&h).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        let seen = reply.json();
        assert_eq!(seen["user_id"], body["user_id"]);
        assert_eq!(seen["subscription"], body["subscription"]);
        assert_eq!(seen["vpn_profile"], body["vpn_profile"]);
        assert_eq!(seen["auth_token"], Value::Null);
    }
    let reply = call(Method::GET, "/account/devices")
        .token(&token)
        .headers(&[("x-device-id", DEVICE)])
        .send(&h)
        .await;
    let list = reply.json();
    assert_eq!(list["manageable"], json!(false), "{}", reply.text);
    assert_eq!(
        (list["limit"].clone(), list["used"].clone()),
        (json!(1), json!(1))
    );
    assert_eq!(list["devices"][0]["hwid"], DEVICE);
    assert_eq!(list["devices"][0]["is_current"], json!(true));
    let reply = call(Method::POST, "/token/refresh")
        .token(&token)
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let fresh = reply.json()["auth_token"].as_str().unwrap().to_string();
    assert_ne!(fresh, token);
    assert_eq!(
        call(Method::GET, "/status")
            .token(&fresh)
            .send(&h)
            .await
            .status,
        StatusCode::OK
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn ошибки_приходят_в_одном_виде() {
    let Some(h) = http().await else { return };
    open(&h).await;
    let (token, _) = guest(&h).await;
    let login = "/guest/login";
    for (reply, expected) in [
        (call(Method::POST, login).raw("{"), (400, "invalid_request")),
        (call(Method::POST, login).raw(""), (400, "invalid_request")),
        (
            call(Method::POST, login).body(json!({ "device_id": ["x"] })),
            (400, "invalid_request"),
        ),
        (
            call(Method::POST, login).body(json!({})),
            (400, "invalid_device_id"),
        ),
        (
            call(Method::POST, login).body(json!({ "device_id": "a.b:c_d1234" })),
            (400, "invalid_device_id"),
        ),
        (call(Method::GET, login), (405, "method_not_allowed")),
        (call(Method::GET, "/nothing"), (404, "not_found")),
        (call(Method::GET, "/status"), (401, "unauthorized")),
        (
            call(Method::GET, "/status").token("нет"),
            (401, "unauthorized"),
        ),
        (
            call(Method::GET, "/status").token("wrong"),
            (401, "token_expired"),
        ),
        (
            call(Method::POST, "/payments/create")
                .token(&token)
                .body(json!({})),
            (400, "invalid_request"),
        ),
        (
            call(Method::POST, "/account/register")
                .token(&token)
                .body(json!({})),
            (400, "invalid_request"),
        ),
        (
            call(Method::POST, "/account/register")
                .token(&token)
                .body(json!({ "email": "нет", "password": PASSWORD })),
            (400, "email_invalid"),
        ),
        (
            call(Method::POST, "/account/register")
                .token(&token)
                .body(json!({ "email": "user@example.com", "password": PASSWORD })),
            (503, "mail_unavailable"),
        ),
        (
            call(Method::POST, "/account/devices")
                .token(&token)
                .body(json!({ "device_id": "second-device-1" })),
            (403, "account_required"),
        ),
        (
            call(Method::DELETE, "/account/devices/a1b2c3d4e5f60718").token(&token),
            (403, "account_required"),
        ),
        (
            call(
                Method::GET,
                "/payments/0f6c2a8e-4c1d-4b8e-9a51-2d3f8b7c6e10",
            )
            .token(&token),
            (404, "not_found"),
        ),
        (
            call(Method::POST, "/account/login").body(json!({ "email": "user@example.com" })),
            (400, "invalid_request"),
        ),
        (
            call(Method::POST, "/account/2fa").body(json!({ "code": "123456" })),
            (400, "invalid_request"),
        ),
    ] {
        let path = reply.path.to_string();
        let reply = reply.send(&h).await;
        assert_eq!(reply.error(), (expected.0, expected.1.into()), "{path}");
        assert!(reply.headers.contains_key("x-request-id"), "{path}");
    }
    let reply = call(Method::POST, "/payments/create")
        .token(&token)
        .body(json!({ "tariff_id": 5 }))
        .send(&h)
        .await;
    assert_eq!(reply.json()["fields"], json!(["price_option_id", "method"]));
    let english = [("x-sn-lang", "en")];
    let reply = call(Method::GET, "/status")
        .headers(&english)
        .send(&h)
        .await;
    assert_eq!(reply.json()["message"], "Войдите в приложение.");
    let owner = h.owner().await;
    let (status, _) = h
        .write(
            Method::PUT,
            "/api/admin/settings/languages",
            &owner,
            json!({ "english": true, "default": "ru" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    for (path, text) in [
        ("/status", "Sign in to the app."),
        ("/nothing", "Not found."),
    ] {
        let reply = call(Method::GET, path).headers(&english).send(&h).await;
        assert_eq!(reply.json()["message"], text);
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn частые_входы_и_режим_работ_говорят_когда_повторить() {
    let Some(h) = http().await else { return };
    open(&h).await;
    let (token, _) = guest(&h).await;
    let login = || call(Method::POST, "/guest/login").body(json!({ "device_id": DEVICE }));
    for _ in 1..sn_services::limits::rules::APP_GUEST_IP.limit {
        assert_eq!(login().send(&h).await.status, StatusCode::OK);
    }
    let reply = login().send(&h).await;
    assert_eq!(reply.error(), (429, "rate_limited".into()));
    let wait = reply.json()["retry_after"].as_i64().unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    assert_eq!(
        reply.headers[header::RETRY_AFTER],
        wait.to_string().as_str()
    );
    let owner = h.owner().await;
    let (status, _) = h
        .write(
            Method::PUT,
            "/api/admin/settings/maintenance",
            &owner,
            json!({ "enabled": true, "message_ru": "Переезжаем", "message_en": "", "until": null }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    h.services().set_remna(Some(h.remna.clone()));
    let reply = call(Method::POST, "/token/refresh")
        .token(&token)
        .send(&h)
        .await;
    assert_eq!(reply.error(), (503, "maintenance".into()));
    assert_eq!(reply.json()["message"], "Переезжаем");
    assert_eq!(reply.headers[header::RETRY_AFTER], "300");
    assert_eq!(reply.json()["retry_after"], 300);
    assert_eq!(
        call(Method::GET, "/status")
            .token(&token)
            .send(&h)
            .await
            .status,
        StatusCode::OK
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn тарифы_и_платежи_через_http() {
    let Some(h) = http().await else { return };
    open(&h).await;
    let (token, body) = guest(&h).await;
    let tariff = h.tariff().await;
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
    let reply = call(Method::GET, "/plans").token(&token).send(&h).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let plans = reply.json();
    assert_eq!(plans["success"], json!(true));
    assert_eq!(plans["user_type"], "guest");
    let plan = &plans["plans"][0];
    assert_eq!(plan["id"], json!(tariff.id.to_string()));
    assert_eq!(plan["category"], "Основные");
    assert_eq!(plan["device_limit"], 3);
    assert_eq!(plan["requires_account"], json!(true));
    assert_eq!(plan["available"], json!(false));
    assert_eq!(plan["currency"], "USD");
    assert_eq!(plan["options"][0]["price"], json!(6.99));
    assert_eq!(plans["payment_methods"], json!([]));
    let reply = call(Method::POST, "/payments")
        .token(&token)
        .body(json!({
            "tariffId": tariff.id.0,
            "price_option_id": tariff.periods[0].id.to_string(),
            "method": "cryptopay"
        }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (403, "account_required".into()));
    let reply = call(Method::POST, "/payments/create")
        .token(&token)
        .body(json!({ "tariff_id": "0", "price_option_id": "1", "method": 2 }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (404, "plan_not_found".into()));

    let client: i64 = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_scalar("SELECT id FROM clients WHERE public_id::text = $1")
            .bind(body["user_id"].as_str().unwrap())
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    let payment = h.pending_payment(ClientId(client), &tariff).await;
    let path = format!("/payments/{}", payment.public_id);
    let reply = call(Method::GET, &path).token(&token).send(&h).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let seen = reply.json();
    assert_eq!(seen["status"], "pending");
    assert_eq!(seen["delivered"], json!(false));
    assert_eq!(seen["payment_id"], json!(payment.public_id));
    assert_eq!(seen["tariff_id"], json!(tariff.id.to_string()));
    assert!(seen.get("subscription").is_none());
    let stranger = h.client(5_500).await;
    let foreign = h.pending_payment(stranger, &tariff).await;
    let path = format!("/payments/{}", foreign.public_id);
    let reply = call(Method::GET, &path).token(&token).send(&h).await;
    assert_eq!(reply.error(), (404, "not_found".into()));

    for path in [
        "/payment-return".to_string(),
        format!("/payment-return?order_id={}", payment.public_id),
        "/payment-return?order_id=%22%3E%3Cscript%3E".to_string(),
        "/payment-return?order_id=1&order_id=2".to_string(),
    ] {
        let reply = call(Method::GET, &path).send(&h).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        assert!(
            reply.headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert!(reply.text.contains("Платёж обрабатывается"), "{path}");
        assert!(!reply.text.contains("<script"));
        assert!(!reply.text.contains("<a "));
        let policy = reply.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(policy.starts_with("default-src 'none'"), "{policy}");
        assert_eq!(reply.headers[header::X_FRAME_OPTIONS], "DENY");
        assert_eq!(reply.headers["x-robots-tag"], "noindex, nofollow");
    }
    h.db.cleanup().await;
}

async fn configure(h: &Http, config: Value) {
    let modules = h.services().modules();
    modules
        .set_config(
            h.services().store(),
            ModuleId::AppApi,
            sn_modules::ModuleConfig::from_value(&config),
            None,
        )
        .await
        .unwrap();
}

async fn held(h: &Http, client: ClientId, expire_at: DateTime<Utc>) -> sn_remnawave::RemnaUser {
    let mut user = sn_remnawave::fake::sample_user(4_200, "sn_4200");
    user.expire_at = expire_at;
    if expire_at <= start() {
        user.status = sn_remnawave::UserStatus::Expired;
    }
    h.remna.insert_user(user.clone());
    let mut conn = h.services().store().conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, status, remna_user_id, remna_username, short_uuid) \
         VALUES ($1, 'paid', 'active', $2, $3, $4) RETURNING id",
    )
    .bind(client.0)
    .bind(user.id.0)
    .bind(&user.username)
    .bind(&user.short_uuid)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    conn.subscriptions()
        .apply_mirror(SubscriptionId(id), &user.mirror(None, start()))
        .await
        .unwrap();
    user
}

#[tokio::test]
async fn вход_по_ключу_открывает_статус_и_оплату_но_не_устройства() {
    let Some(h) = http().await else { return };
    open(&h).await;
    let client = h.client(7_700).await;
    let user = held(&h, client, start() + chrono::Duration::days(9)).await;
    let link = user.subscription_url.clone();
    let enter = |body: Value| call(Method::POST, "/key/login").body(body);
    let reply = enter(json!({ "key": link })).send(&h).await;
    assert_eq!(reply.error(), (403, "key_login_disabled".into()));
    configure(&h, json!({ "key_login": true })).await;
    let reply = enter(json!({ "device_id": DEVICE })).send(&h).await;
    assert_eq!(reply.error(), (400, "invalid_request".into()));
    let reply = enter(json!({ "key": "vless://id@203.0.113.7:443" }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (400, "key_unsupported".into()));
    let reply = enter(json!({ "key": "https://example.com/нет" }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (404, "key_not_found".into()));
    for name in ["token", "url", "subscription_key", "subscription_url"] {
        let reply = enter(json!({ name: link })).send(&h).await;
        assert_eq!(reply.status, StatusCode::OK, "{name}: {}", reply.text);
    }

    let reply = enter(json!({ "key": user.short_uuid, "deviceId": DEVICE }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert!(reply.headers.get(header::SET_COOKIE).is_none());
    let body = reply.json();
    assert_eq!(body["user_type"], "key");
    assert_eq!(body["email"], Value::Null);
    assert_eq!(body["subscription"]["status"], "active");
    assert_eq!(body["device_registration"]["status"], "registered");
    assert_eq!(body["device_bound"], json!(true));
    let token = body["auth_token"].as_str().unwrap().to_string();
    for path in ["/status", "/plans"] {
        let reply = call(Method::GET, path).token(&token).send(&h).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.text);
        assert_eq!(reply.json()["user_type"], "key");
    }
    let device = format!("/account/devices/{DEVICE}");
    for (method, path) in [
        (Method::GET, "/account/devices"),
        (Method::POST, "/account/devices"),
        (Method::DELETE, device.as_str()),
        (Method::POST, "/account/register"),
        (Method::POST, "/account/confirm"),
        (Method::GET, "/account/delete"),
        (Method::POST, "/account/delete"),
    ] {
        let reply = call(method.clone(), path)
            .token(&token)
            .body(json!({
                "device_id": "another-device-1",
                "email": "thief@example.com",
                "password": PASSWORD,
                "code": "123456",
                "confirm": true
            }))
            .send(&h)
            .await;
        assert_eq!(
            reply.error(),
            (403, "full_login_required".into()),
            "{method} {path}"
        );
    }
    assert_eq!(h.remna.devices(user.id).len(), 1);
    for path in ["/api/client/me", "/api/client/subscriptions"] {
        let (status, body) = h.get(path, &token).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {body}");
    }
    let reply = call(Method::POST, "/token/refresh")
        .token(&token)
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let fresh = reply.json()["auth_token"].as_str().unwrap().to_string();
    let reply = call(Method::GET, "/status").token(&fresh).send(&h).await;
    assert_eq!(reply.json()["user_type"], "key");
    h.db.cleanup().await;
}

#[tokio::test]
async fn бесплатный_доступ_отдаёт_остаток_и_дату_обновления() {
    let Some(h) = http().await else { return };
    open(&h).await;
    configure(
        &h,
        json!({
            "key_login": true,
            "free": true,
            "free_squad": squad().0.to_string(),
            "free_traffic_gb": "20",
            "free_days": 30
        }),
    )
    .await;
    let client = h.client(7_701).await;
    let user = held(&h, client, start() - chrono::Duration::days(2)).await;
    let reply = call(Method::POST, "/key/login")
        .body(json!({ "key": user.subscription_url, "device_id": DEVICE }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let body = reply.json();
    let subscription = &body["subscription"];
    assert_eq!(subscription["status"], "free");
    assert_eq!(subscription["expires_at"], Value::Null);
    let free = &subscription["free"];
    assert_eq!(free["traffic_limit_bytes"], json!(21_474_836_480_u64));
    assert_eq!(free["traffic_used_bytes"], json!(0));
    assert_eq!(free["traffic_left_bytes"], json!(21_474_836_480_u64));
    assert_eq!(free["period_hours"], json!(720));
    for at in [&free["period_started_at"], &free["refresh_at"]] {
        let at = at.as_str().unwrap();
        assert!(at.ends_with('Z') && at.len() == 24, "{at}");
    }
    assert_eq!(body["vpn_profile"]["status"], "active");
    assert_ne!(
        body["vpn_profile"]["config"],
        json!(user.subscription_url),
        "ссылка бесплатного доступа своя"
    );
    let token = body["auth_token"].as_str().unwrap();
    let reply = call(Method::GET, "/status").token(token).send(&h).await;
    assert_eq!(reply.json()["subscription"], body["subscription"]);
    assert_eq!(reply.json()["vpn_profile"], body["vpn_profile"]);
    h.db.cleanup().await;
}

async fn mailing(h: &Http, login: &str) -> Letters {
    let (port, letters) = local_smtp().await;
    let admin = h
        .services()
        .auth()
        .upsert_owner("owner@example.com", PASSWORD)
        .await
        .unwrap()
        .0;
    let config = json!({
        "transport": "smtp",
        "smtp_host": "127.0.0.1",
        "smtp_port": port,
        "security": "none",
        "from_email": "robot@example.com",
        "login": login,
    });
    let ops = h.services().settings_ops();
    ops.update_module_config(
        ModuleId::Mail,
        &ModuleConfigUpdate {
            config: config.as_object().unwrap().clone(),
            clear: Vec::new(),
        },
        admin,
    )
    .await
    .unwrap();
    ops.toggle_module(ModuleId::Mail, true, admin)
        .await
        .unwrap();
    letters
}

#[tokio::test]
async fn аккаунт_удаляется_одним_подтверждением_и_токен_больше_не_действует() {
    let Some(h) = http().await else { return };
    open(&h).await;
    let (token, body) = guest(&h).await;
    let path = "/account/delete";
    let reply = call(Method::GET, path).send(&h).await;
    assert_eq!(reply.error(), (401, "unauthorized".into()));
    let reply = call(Method::GET, path).token(&token).send(&h).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(
        reply.json(),
        json!({
            "success": true,
            "confirm_by": "confirm",
            "email": null,
            "telegram_linked": false,
            "subscription_expires_at": body["subscription"]["expires_at"],
            "autorenew": false,
            "balance": 0,
            "currency": h.services().settings().currency.code(),
        })
    );
    for wrong in [
        json!({}),
        json!({ "confirm": false }),
        json!({ "confirm": null }),
        json!({ "password": PASSWORD, "code": 123456 }),
    ] {
        let reply = call(Method::POST, path)
            .token(&token)
            .body(wrong)
            .send(&h)
            .await;
        assert_eq!(reply.error(), (400, "invalid_request".into()));
        assert_eq!(reply.json()["fields"], json!(["confirm"]));
    }
    for wrong in ["", "{", r#"{"confirm":"да"}"#] {
        let reply = call(Method::POST, path)
            .token(&token)
            .raw(wrong)
            .send(&h)
            .await;
        assert_eq!(reply.error(), (400, "invalid_request".into()), "{wrong}");
    }
    assert_eq!(h.remna.users().len(), 1);
    let sure = json!({ "confirm": true });
    let reply = call(Method::POST, path)
        .token(&token)
        .body(sure.clone())
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(
        reply.json(),
        json!({ "success": true, "status": "deleted" })
    );
    assert!(h.remna.users().is_empty());
    for (method, path) in [
        (Method::POST, path),
        (Method::GET, path),
        (Method::GET, "/status"),
    ] {
        let reply = call(method, path)
            .token(&token)
            .body(sure.clone())
            .send(&h)
            .await;
        assert_eq!(reply.error(), (401, "token_expired".into()), "{path}");
    }
    let (_, next) = guest(&h).await;
    assert_ne!(next["user_id"], body["user_id"]);
    assert_eq!(next["subscription"]["status"], "expired");
    assert_ne!(next["subscription"]["trial_denied_reason"], Value::Null);
    h.db.cleanup().await;
}

#[tokio::test]
async fn кабинет_без_пароля_удаляется_кодом_из_письма() {
    let Some(h) = mini_http().await else { return };
    let letters = mailing(&h, "code").await;
    open(&h).await;
    let (token, _) = guest(&h).await;
    let reply = call(Method::POST, "/account/register")
        .token(&token)
        .body(json!({ "email": "user@example.com" }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text);
    let code = letter_code(letters.lock().unwrap().last().unwrap());
    let reply = call(Method::POST, "/account/confirm")
        .token(&token)
        .body(json!({ "code": code }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);

    let path = "/account/delete";
    let reply = call(Method::GET, path).token(&token).send(&h).await;
    let terms = reply.json();
    assert_eq!(terms["confirm_by"], "email_code", "{}", reply.text);
    assert_eq!(terms["email"], "user@example.com");
    let before = letters.lock().unwrap().len();
    let reply = call(Method::POST, path)
        .token(&token)
        .body(json!({}))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text);
    let sent = reply.json();
    assert_eq!(
        (sent["success"].clone(), sent["status"].clone()),
        (json!(true), json!("code_sent"))
    );
    assert_eq!(sent["email"], "user@example.com");
    assert!(sent["expires_at"].as_str().unwrap().ends_with('Z'));
    assert!(
        sent["message"]
            .as_str()
            .unwrap()
            .contains("удалить аккаунт")
    );
    assert_eq!(letters.lock().unwrap().len(), before + 1);
    let code = letter_code(letters.lock().unwrap().last().unwrap());
    let reply = call(Method::POST, path)
        .token(&token)
        .body(json!({ "code": code }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json()["status"], "deleted");
    assert_eq!(rows(&h, "client_identities").await, 0);
    assert!(h.remna.users().is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn гость_создаёт_кабинет_и_входит_по_почте() {
    let Some(h) = mini_http().await else { return };
    let letters = mailing(&h, "password").await;
    open(&h).await;
    let (token, body) = guest(&h).await;
    let reply = call(Method::POST, "/account/register")
        .token(&token)
        .body(json!({ "email": "User@Example.com", "password": PASSWORD }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text);
    let sent = reply.json();
    assert_eq!(sent["success"], json!(true));
    assert_eq!(sent["status"], "confirmation_sent");
    assert_eq!(sent["email"], "user@example.com");
    assert!(sent["message"].as_str().unwrap().contains("код"));
    let reply = call(Method::GET, "/status").token(&token).send(&h).await;
    assert_eq!(reply.json()["user_type"], "guest");
    assert_eq!(reply.json()["pending_email"], "user@example.com");
    let code = letter_code(letters.lock().unwrap().last().unwrap());
    let reply = call(Method::POST, "/account/confirm")
        .token(&token)
        .headers(&[("x-device-id", DEVICE)])
        .body(json!({ "code": code }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let account = reply.json();
    assert_eq!(account["user_type"], "account");
    assert_eq!(account["user_id"], body["user_id"]);
    assert_eq!(account["email"], "user@example.com");
    assert_eq!(account["device_bound"], json!(true));
    assert_eq!(account["subscription"], body["subscription"]);

    let reply = call(Method::POST, "/guest/login")
        .body(json!({ "device_id": DEVICE }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (409, "account_required".into()));
    assert_eq!(reply.json()["email_hint"], "u***@example.com");

    let reply = call(Method::POST, "/account/login")
        .body(json!({ "email": "user@example.com", "password": "wrong-password" }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (401, "invalid_credentials".into()));
    let reply = call(Method::POST, "/account/login")
        .body(json!({
            "email": "user@example.com",
            "password": PASSWORD,
            "device_id": "another-device-1"
        }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let entered = reply.json();
    assert_eq!(entered["user_id"], body["user_id"]);
    assert_eq!(
        entered["device_registration"],
        json!({ "status": "limit_reached", "limit": 1, "used": 1 })
    );
    assert_eq!(entered["device_bound"], json!(false));
    let token = entered["auth_token"].as_str().unwrap();
    let reply = call(Method::POST, "/account/devices")
        .token(token)
        .body(json!({ "device_id": "another-device-1" }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (409, "device_limit_reached".into()));
    assert_eq!(reply.json()["devices"][0]["hwid"], DEVICE);
    let path = format!("/account/devices/{DEVICE}");
    let reply = call(Method::DELETE, &path).token(token).send(&h).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(
        reply.json(),
        json!({ "success": true, "status": "removed" })
    );
    let reply = call(Method::POST, "/account/devices")
        .token(token)
        .body(json!({ "device_id": "another-device-1", "os_version": "15" }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    assert_eq!(
        reply.json(),
        json!({ "success": true, "status": "registered", "device_id": "another-device-1" })
    );
    let reply = call(Method::POST, "/account/login")
        .body(json!({ "email": "user@example.com", "password": PASSWORD }))
        .send(&h)
        .await;
    assert_eq!(reply.json()["device_registration"], Value::Null);

    let reply = call(Method::POST, "/account/password/reset")
        .body(json!({ "email": "user@example.com" }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.text);
    assert_eq!(reply.json()["status"], "code_sent");
    let code = letter_code(letters.lock().unwrap().last().unwrap());
    let reply = call(Method::POST, "/account/password/confirm")
        .body(
            json!({ "email": "user@example.com", "code": code, "password": "совсем-новый-пароль" }),
        )
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert_eq!(reply.json()["user_id"], body["user_id"]);
    h.db.cleanup().await;
}

async fn rows(h: &Http, table: &str) -> i64 {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn страница_подписки_получает_тарифы_и_платёж_по_своей_ссылке() {
    let Some(h) = http().await else { return };
    let paths = ["/key/plans", "/key/payments", "/key/payments/status"];
    for path in paths {
        let reply = call(Method::POST, path)
            .body(json!({ "key": "AbC123xYz_-9" }))
            .send(&h)
            .await;
        assert_eq!(reply.error(), (404, "not_found".into()), "{path}");
    }
    open(&h).await;
    let client = h.client(7_800).await;
    let tariff = h.tariff().await;
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
    let user = held(&h, client, start() + chrono::Duration::days(9)).await;
    let link = user.subscription_url.clone();
    let payment = h.pending_payment(client, &tariff).await;
    for config in [json!({}), json!({ "key_login": true })] {
        configure(&h, config).await;
        for path in paths {
            let reply = call(Method::POST, path)
                .body(json!({ "key": link, "payment_id": payment.public_id }))
                .send(&h)
                .await;
            assert_eq!(reply.error(), (403, "key_page_disabled".into()), "{path}");
        }
    }
    configure(&h, json!({ "key_page": true })).await;
    let reply = call(Method::POST, "/key/login")
        .body(json!({ "key": link }))
        .send(&h)
        .await;
    assert_eq!(
        reply.error(),
        (403, "key_login_disabled".into()),
        "вход в приложение остаётся закрытым"
    );
    for path in paths {
        let reply = call(Method::POST, path).body(json!({})).send(&h).await;
        assert_eq!(reply.error(), (400, "invalid_request".into()), "{path}");
        assert_eq!(reply.json()["fields"][0], "key");
        let reply = call(Method::GET, path).send(&h).await;
        assert_eq!(reply.error(), (405, "method_not_allowed".into()), "{path}");
    }

    let reply = call(Method::POST, "/key/plans")
        .headers(&[("origin", "https://sub.example.com")])
        .body(json!({ "key": link }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert!(reply.headers.get(header::SET_COOKIE).is_none());
    assert!(
        reply
            .headers
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none()
    );
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let body = reply.json();
    assert_eq!(body["success"], json!(true));
    assert_eq!(body["subscription"]["status"], "active");
    assert_eq!(body["subscription"]["tariff"], Value::Null);
    let plan = &body["plans"][0];
    assert_eq!(plan["id"], json!(tariff.id.to_string()));
    assert_eq!(plan["device_limit"], 3);
    assert_eq!(plan["current"], json!(false));
    assert_eq!(plan["extra_devices"], 0);
    assert_eq!(plan["options"][0]["price"], json!(6.99));
    let mut fields: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        ["payment_methods", "plans", "subscription", "success"],
        "ни почты, ни ссылки, ни токена входа"
    );
    assert!(!reply.text.contains(&user.short_uuid));

    let reply = call(Method::POST, "/key/payments")
        .body(json!({
            "key": link,
            "tariffId": tariff.id.0,
            "price_option_id": tariff.periods[0].id.to_string(),
            "method": "balance"
        }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (400, "payment_method_unavailable".into()));
    let reply = call(Method::POST, "/key/payments")
        .body(json!({ "key": link }))
        .send(&h)
        .await;
    assert_eq!(reply.error(), (400, "invalid_request".into()));
    assert_eq!(
        reply.json()["fields"],
        json!(["tariff_id", "price_option_id", "method"])
    );
    let status = |id: String| {
        call(Method::POST, "/key/payments/status").body(json!({ "key": link, "paymentId": id }))
    };
    let reply = status(payment.public_id.to_string()).send(&h).await;
    assert_eq!(
        reply.error(),
        (404, "not_found".into()),
        "платёж не за эту подписку"
    );
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "UPDATE orders SET subscription_id = (SELECT id FROM subscriptions WHERE short_uuid = $1) \
             WHERE id = $2",
        )
        .bind(&user.short_uuid)
        .bind(payment.order_id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let reply = status(payment.public_id.to_string()).send(&h).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let seen = reply.json();
    assert_eq!(seen["status"], "pending");
    assert_eq!(seen["delivered"], json!(false));
    assert_eq!(seen["payment_id"], json!(payment.public_id));
    assert_eq!(seen["subscription"]["status"], "active");
    assert!(seen.get("vpn_profile").is_none());

    for table in [
        "client_sessions",
        "app_key_sessions",
        "app_devices",
        "app_free_access",
    ] {
        assert_eq!(rows(&h, table).await, 0, "{table}");
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn после_оплаты_на_странице_подписки_клиент_возвращается_к_ней() {
    let Some(h) = http().await else { return };
    open(&h).await;
    configure(
        &h,
        json!({ "key_page": true, "return_link": "myapp://payment" }),
    )
    .await;
    let client = h.client(7_801).await;
    let tariff = h.tariff().await;
    let payment = h.pending_payment(client, &tariff).await;
    let path = format!("/key/payment-return?order_id={}", payment.public_id);
    for path in [path.as_str(), "/key/payment-return"] {
        let reply = call(Method::GET, path).send(&h).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        assert!(reply.text.contains("Платёж обрабатывается"), "{path}");
        assert!(reply.text.contains("свою страницу подписки"), "{path}");
        assert!(!reply.text.contains("приложени"), "{path}");
        assert!(!reply.text.contains("<a "), "{path}");
        assert_eq!(reply.headers[header::X_FRAME_OPTIONS], "DENY");
        assert_eq!(reply.headers["x-robots-tag"], "noindex, nofollow");
    }
    configure(
        &h,
        json!({ "key_page": true, "page_link": "https://sub.example.com/paid.html" }),
    )
    .await;
    let reply = call(Method::GET, &path).send(&h).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let to = reply.headers[header::LOCATION].to_str().unwrap();
    assert!(
        to.starts_with("https://sub.example.com/paid.html?status=pending&order_id="),
        "{to}"
    );
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(reply.headers[header::REFERRER_POLICY], "no-referrer");
    let reply = call(Method::GET, "/payment-return").send(&h).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.text.contains("Вернитесь в приложение"));
    h.db.cleanup().await;
}

async fn cashier(h: &Http) {
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.settings()
            .set(keys::PUBLIC_URL, &json!("https://panel.example.com"), None)
            .await
            .unwrap();
    }
    let owner = h.owner().await;
    let robokassa = json!({ "enabled": true, "config": {
        "merchant_login": "app-devices",
        "password1": "first-password",
        "password2": "second-password"
    }});
    for (path, body) in [
        ("/api/admin/settings/core", json!({ "currency": "RUB" })),
        ("/api/admin/payments/providers/robokassa", robokassa),
    ] {
        let (status, body) = h.write(Method::PUT, path, &owner, body).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
    h.services()
        .modules()
        .set_enabled(h.services().store(), ModuleId::Options, true, None)
        .await
        .unwrap();
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
}

async fn one_device(h: &Http) -> Tariff {
    let rub = |minor| CurrencyPrices {
        usd: None,
        rub: Some(minor),
    };
    let mut tx = h.services().store().begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Основные".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap();
    let tariff = tx
        .tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category.id,
            name: "1 устройство".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 1,
                extra: Some(ExtraDevices {
                    max: 5,
                    monthly: rub(4_900),
                    monthly_stars: None,
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![squad()],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: rub(24_900),
                stars: None,
                sort: 0,
                active: true,
            }],
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    tariff
}

#[tokio::test]
async fn продление_с_докупленными_устройствами_через_http() {
    let Some(h) = http().await else { return };
    open(&h).await;
    cashier(&h).await;
    configure(&h, json!({ "key_login": true })).await;
    let tariff = one_device(&h).await;
    let client = h.client(7_900).await;
    let user = held(&h, client, start() + chrono::Duration::days(9)).await;
    let bought = async |extra: i32| {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "UPDATE subscriptions SET tariff_id = $1, extra_devices = $2 WHERE short_uuid = $3",
        )
        .bind(tariff.id.0)
        .bind(extra)
        .bind(&user.short_uuid)
        .execute(conn.conn())
        .await
        .unwrap();
    };
    bought(0).await;
    let reply = call(Method::POST, "/key/login")
        .body(json!({ "key": user.short_uuid }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let token = reply.json()["auth_token"].as_str().unwrap().to_string();
    let plans = async || {
        let reply = call(Method::GET, "/plans").token(&token).send(&h).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        reply.json()
    };
    let before = plans().await;
    assert!(before["plans"][0].get("with_extra_devices").is_none());

    bought(2).await;
    let mut after = plans().await;
    let option = tariff.periods[0].id.to_string();
    let block = after["plans"][0]
        .as_object_mut()
        .unwrap()
        .remove("with_extra_devices");
    assert_eq!(
        block,
        Some(json!({
            "extra_devices": 2,
            "device_limit": 3,
            "options": [
                { "id": option, "duration_days": 30, "price": 347, "price_per_month": null }
            ]
        }))
    );
    assert_eq!(after, before, "прежние поля не изменились");
    assert_eq!(after["plans"][0]["options"][0]["price"], 249);

    let order = |extra: Value| {
        let mut body = json!({
            "tariff_id": tariff.id.0,
            "price_option_id": option,
            "method": after["payment_methods"][0]["id"]
        });
        let fields = extra.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(fields);
        body
    };
    for (path, extra, amount, devices) in [
        ("/payments", json!({}), 249, 1),
        ("/payments", json!({ "keep_extra_devices": null }), 249, 1),
        ("/payments", json!({ "keep_extra_devices": false }), 249, 1),
        ("/payments", json!({ "keep_extra_devices": true }), 347, 3),
        (
            "/payments/create",
            json!({ "keepExtraDevices": true }),
            347,
            3,
        ),
    ] {
        let reply = call(Method::POST, path)
            .token(&token)
            .body(order(extra.clone()))
            .send(&h)
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{extra}: {}", reply.text);
        let created = reply.json();
        assert_eq!(created["amount"], json!(amount), "{extra}");
        assert_eq!(created["device_limit"], json!(devices), "{extra}");
        assert_eq!(created["status"], "pending");
    }
    for wrong in [json!("true"), json!(1), json!({})] {
        let reply = call(Method::POST, "/payments")
            .token(&token)
            .body(order(json!({ "keep_extra_devices": wrong })))
            .send(&h)
            .await;
        assert_eq!(reply.error(), (400, "invalid_request".into()));
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_и_опции_по_ссылке_через_http() {
    let Some(h) = super::admin_access::access_http().await else {
        return;
    };
    h.services().set_remna(Some(h.remna.clone()));
    open(&h).await;
    cashier(&h).await;
    let tariff = one_device(&h).await;
    let client = h.client(7_950).await;
    let user = held(&h, client, start() + chrono::Duration::days(9)).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET tariff_id = $1 WHERE short_uuid = $2")
            .bind(tariff.id.0)
            .bind(&user.short_uuid)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let link = user.subscription_url.clone();
    let paths = [
        ("/key/topup/options", "key_topup_disabled"),
        ("/key/topup", "key_topup_disabled"),
        ("/key/items", "key_items_disabled"),
        ("/key/items/checkout", "key_items_disabled"),
    ];
    let full = json!({ "key": link, "amount": 300, "item_id": "devices:1", "method": "robokassa" });
    configure(&h, json!({ "key_page": true, "key_login": true })).await;
    for (path, code) in paths {
        let reply = call(Method::POST, path).body(full.clone()).send(&h).await;
        assert_eq!(reply.error(), (403, code.into()), "{path}");
        let reply = call(Method::GET, path).send(&h).await;
        assert_eq!(reply.error(), (405, "method_not_allowed".into()), "{path}");
    }
    let plans = async || {
        let reply = call(Method::POST, "/key/plans")
            .body(json!({ "key": link }))
            .send(&h)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        reply.json()
    };
    let before = plans().await;
    configure(
        &h,
        json!({ "key_page": true, "key_topup": true, "key_items": true }),
    )
    .await;
    assert_eq!(plans().await, before, "ответ с тарифами прежний");

    for (path, fields) in [
        ("/key/topup/options", json!(["key"])),
        ("/key/topup", json!(["key", "amount", "method"])),
        ("/key/items", json!(["key"])),
        ("/key/items/checkout", json!(["key", "item_id", "method"])),
    ] {
        let reply = call(Method::POST, path).body(json!({})).send(&h).await;
        assert_eq!(reply.error(), (400, "invalid_request".into()), "{path}");
        assert_eq!(reply.json()["fields"], fields, "{path}");
    }

    let reply = call(Method::POST, "/key/items")
        .body(json!({ "key": link }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    let shown = reply.json();
    assert_eq!(shown["traffic"]["available"], json!(false));
    assert_eq!(shown["devices"]["available"], json!(true));
    assert_eq!(shown["devices"]["max_count"], 5);
    assert!(!reply.text.contains(&user.short_uuid));
    let method = shown["payment_methods"][0]["id"].clone();
    let reply = call(Method::POST, "/key/topup/options")
        .body(json!({ "key": link }))
        .send(&h)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert!(reply.json().get("balance").is_none());

    let ended = call(Method::POST, "/key/items/checkout")
        .body(json!({ "key": link, "item_id": "devices:1", "method": method }))
        .send(&h)
        .await;
    assert_eq!(ended.error(), (409, "options_unavailable".into()));
    assert_eq!(rows(&h, "app_page_orders").await, 0);
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "UPDATE subscriptions SET expire_at = now() + interval '9 days' WHERE short_uuid = $1",
        )
        .bind(&user.short_uuid)
        .execute(conn.conn())
        .await
        .unwrap();
    }

    for (path, extra) in [
        ("/key/topup", json!({ "amount": 300 })),
        ("/key/topup", json!({ "amount": "300.00" })),
        ("/key/items/checkout", json!({ "item_id": "devices:1" })),
        ("/key/items/checkout", json!({ "itemId": "devices:1" })),
    ] {
        let mut body = json!({ "key": link, "method": method });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let reply = call(Method::POST, path).body(body).send(&h).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{path}: {}", reply.text);
        let created = reply.json();
        assert_eq!(created["status"], "pending");
        assert_eq!(created["currency"], "RUB");
        let id = created["payment_id"].as_str().unwrap();
        assert_eq!(
            created["payment_url"],
            json!(format!("https://panel.example.com/api/pay/{id}"))
        );
        let reply = call(Method::POST, "/key/payments/status")
            .body(json!({ "key": link, "payment_id": id }))
            .send(&h)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        assert_eq!(reply.json()["tariff_id"], Value::Null);
    }
    assert_eq!(
        rows(&h, "app_page_orders").await,
        2,
        "повторы без новых счетов"
    );
    assert_eq!(
        rows(&h, "client_sessions").await,
        0,
        "страница не открывает сессий"
    );
    h.db.cleanup().await;
}
