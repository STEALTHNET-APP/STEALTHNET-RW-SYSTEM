use super::documents::LIST;
use super::gram::{gram_http, gram_payment};
use super::mini_account::{Letters, letter_code, local_smtp, mini_http};
use super::*;
use sn_domain::client::{IdentityKind, NewIdentity};
use sn_domain::module::ModuleId;
use sn_services::settings::ModuleConfigUpdate;
use sn_store::SessionChannel;

const OFFER: &str = "https://example.com/offer";
const ACCEPT: &str = "/api/client/consent";
const REGISTER: &str = "/api/client/auth/email/register";

pub(super) async fn publish(h: &Http, owner: &str, url: &str, switches: Value) -> Value {
    let mut body = json!({
        "consent": false,
        "items": [
            { "title": "Публичная оферта", "title_en": "Public offer", "url": url },
            { "title": "Политика конфиденциальности", "url": "https://example.com/privacy" },
        ],
    });
    for (key, value) in switches.as_object().unwrap() {
        body[key] = value.clone();
    }
    let (status, view) = h.write(Method::PUT, LIST, owner, body).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view
}

pub(super) async fn asked(h: &Http, token: &str) -> Value {
    let (status, me) = h.get("/api/client/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["must_accept"].clone()
}

async fn opens(h: &Http, token: &str) {
    assert_eq!(asked(h, token).await, Value::Null);
    let (status, body) = h.get("/api/client/subscriptions", token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

pub(super) async fn passes_gate(h: &Http, token: &str) {
    let ask = asked(h, token).await;
    assert_eq!(ask["documents"][0]["title"], "Публичная оферта", "{ask}");
    assert_eq!(ask["documents"][0]["title_en"], "Public offer");
    assert_eq!(ask["documents"][0]["url"], OFFER);
    for path in [
        "/api/client/subscriptions",
        "/api/client/payments",
        "/api/client/catalog",
        "/api/client/security/logins",
        "/api/client/m/referral/me",
    ] {
        let (status, body) = h.get(path, token).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {body}");
        assert_eq!(body["error"]["code"], "consent.required", "{path}");
    }
    let (status, body) = h
        .write(Method::POST, "/api/client/trial", token, json!({}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "consent.required");
    let (status, body) = h
        .write(Method::POST, ACCEPT, token, json!({ "version": "старая" }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "consent.changed");
    for _ in 0..2 {
        let (status, body) = h
            .write(
                Method::POST,
                ACCEPT,
                token,
                json!({ "version": ask["version"] }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    opens(h, token).await;
}

async fn session(h: &Http, client: ClientId, channel: SessionChannel) -> String {
    h.services()
        .auth()
        .client_session_for(client, channel, &Default::default(), false)
        .await
        .unwrap()
        .token
}

fn session_cookie(headers: &HeaderMap) -> String {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|cookie| cookie.strip_prefix("sn_client="))
        .and_then(|rest| rest.split(';').next())
        .unwrap()
        .to_string()
}

async fn mail(h: &Http, login: &str, confirm: bool) -> Letters {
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
        "confirm_signup": confirm,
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

async fn post(h: &Http, path: &str, body: Value) -> (HeaderMap, Value) {
    let (status, headers, body) = h.send(Method::POST, path, None, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    (headers, body)
}

async fn signup_consent(h: &Http) -> Value {
    let (status, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(status, StatusCode::OK, "{site}");
    site["signup_consent"].clone()
}

async fn consents(h: &Http, owner: &str, client: ClientId) -> Value {
    let (status, card) = h
        .get(&format!("/api/admin/clients/{}", client.0), owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    card["consents"].clone()
}

async fn rows(h: &Http) -> i64 {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM client_consents")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn выключенные_переключатели_ничего_не_спрашивают() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (_, before) = h.get(LIST, &owner).await;
    for key in ["site", "miniapp", "existing"] {
        assert_eq!(before[key], false, "{key}");
    }
    let view = publish(&h, &owner, OFFER, json!({ "consent": true })).await;
    for key in ["site", "miniapp", "existing"] {
        assert_eq!(view[key], false, "{key}");
    }
    let client = h.client(810_001).await;
    for channel in [SessionChannel::Cabinet, SessionChannel::Miniapp] {
        let token = session(&h, client, channel).await;
        opens(&h, &token).await;
        let (status, body) = h
            .write(Method::POST, ACCEPT, &token, json!({ "version": "любая" }))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    assert_eq!(signup_consent(&h).await, Value::Null);
    assert_eq!(rows(&h).await, 0);
    assert_eq!(consents(&h, &owner, client).await, Value::Null);
}

#[tokio::test]
async fn запрос_без_новых_полей_не_сбрасывает_переключатели() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    publish(
        &h,
        &owner,
        OFFER,
        json!({ "site": true, "miniapp": true, "existing": true }),
    )
    .await;
    let since = h.services().bot_content().client_consent.clone();
    let view = publish(&h, &owner, "https://example.com/offer-2", json!({})).await;
    for key in ["site", "miniapp", "existing"] {
        assert_eq!(view[key], true, "{key}");
    }
    let view = publish(&h, &owner, OFFER, json!({ "site": true })).await;
    assert_eq!(view["site"], true);
    assert_eq!(h.services().bot_content().client_consent, since);
    let view = publish(&h, &owner, OFFER, json!({ "miniapp": false })).await;
    assert_eq!(
        (&view["site"], &view["miniapp"], &view["existing"]),
        (&json!(true), &json!(false), &json!(true))
    );
    let manager = h.admin("support@example.com", AdminRole::Support).await;
    let (status, _) = h
        .write(
            Method::PUT,
            LIST,
            &manager,
            json!({ "consent": false, "items": [], "site": false }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn почта_с_паролем_спрашивает_на_экране_или_галочкой() {
    let Some(h) = mini_http().await else { return };
    mail(&h, "password", false).await;
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let version = signup_consent(&h).await;
    assert!(version.is_string());

    let (headers, _) = post(
        &h,
        REGISTER,
        json!({ "email": "anna@example.com", "password": PASSWORD }),
    )
    .await;
    passes_gate(&h, &session_cookie(&headers)).await;

    let (headers, _) = post(
        &h,
        REGISTER,
        json!({ "email": "boris@example.com", "password": PASSWORD, "consent": version }),
    )
    .await;
    opens(&h, &session_cookie(&headers)).await;
    let (headers, _) = post(
        &h,
        "/api/client/auth/email/password",
        json!({ "email": "boris@example.com", "password": PASSWORD }),
    )
    .await;
    opens(&h, &session_cookie(&headers)).await;

    let (headers, _) = post(
        &h,
        REGISTER,
        json!({ "email": "vera@example.com", "password": PASSWORD, "consent": "прежняя версия" }),
    )
    .await;
    passes_gate(&h, &session_cookie(&headers)).await;
}

#[tokio::test]
async fn галочка_доживает_до_подтверждения_почты() {
    let Some(h) = mini_http().await else { return };
    let letters = mail(&h, "password", true).await;
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let version = signup_consent(&h).await;
    for (email, ticked, moved) in [
        ("anna@example.com", true, false),
        ("boris@example.com", false, false),
        ("vera@example.com", true, true),
    ] {
        let mut body = json!({ "email": email, "password": PASSWORD });
        if ticked {
            body["consent"] = version.clone();
        }
        let (_, sent) = post(&h, REGISTER, body).await;
        assert_eq!(sent["status"], "code_sent");
        if moved {
            publish(&h, &owner, "https://example.com/offer-2", json!({})).await;
        }
        let code = letter_code(letters.lock().unwrap().last().unwrap());
        let (headers, _) = post(
            &h,
            "/api/client/auth/email/register/confirm",
            json!({ "email": email, "signup_token": sent["signup_token"], "code": code }),
        )
        .await;
        let token = session_cookie(&headers);
        if moved {
            assert!(asked(&h, &token).await.is_object(), "документы сменились");
        } else if ticked {
            opens(&h, &token).await;
        } else {
            passes_gate(&h, &token).await;
        }
    }
}

#[tokio::test]
async fn вход_по_коду_из_письма_спрашивает_нового_клиента() {
    let Some(h) = mini_http().await else { return };
    let letters = mail(&h, "code", false).await;
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    post(
        &h,
        "/api/client/auth/email",
        json!({ "email": "anna@example.com" }),
    )
    .await;
    let code = letter_code(letters.lock().unwrap().last().unwrap());
    let (headers, _) = post(
        &h,
        "/api/client/auth/email/verify",
        json!({ "email": "anna@example.com", "code": code }),
    )
    .await;
    passes_gate(&h, &session_cookie(&headers)).await;
}

async fn bot_consent(h: &Http, telegram: i64, version: &Value) {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO bot_consents (telegram_id, version, documents) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(telegram)
    .bind(version.as_str().unwrap())
    .bind(json!([{ "title": "Публичная оферта", "url": OFFER }]))
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn through_telegram(h: &Http, telegram: i64) -> String {
    let (_, started) = post(h, "/api/client/auth/telegram", json!({})).await;
    let code = started["link"]
        .as_str()
        .unwrap()
        .rsplit_once("auth_")
        .unwrap()
        .1
        .to_string();
    h.services()
        .auth()
        .confirm_telegram_login(
            &code,
            &TelegramProfile {
                id: telegram,
                username: None,
                first_name: Some("Алексей".into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
        )
        .await
        .unwrap();
    let (headers, _) = post(
        h,
        "/api/client/auth/telegram/status",
        json!({ "poll_token": started["poll_token"] }),
    )
    .await;
    session_cookie(&headers)
}

#[tokio::test]
async fn вход_через_telegram_засчитывает_согласие_из_бота() {
    let Some(h) = mini_http().await else { return };
    let owner = h.owner().await;
    h.set_bot().await;
    h.services().reload().await.unwrap();
    publish(
        &h,
        &owner,
        OFFER,
        json!({ "site": true, "miniapp": true, "consent": true }),
    )
    .await;
    let version = signup_consent(&h).await;
    let fresh = through_telegram(&h, 820_001).await;
    passes_gate(&h, &fresh).await;

    bot_consent(&h, 820_002, &version).await;
    let known = through_telegram(&h, 820_002).await;
    opens(&h, &known).await;
    let client = h.client(820_002).await;
    let mini = session(&h, client, SessionChannel::Miniapp).await;
    opens(&h, &mini).await;
    let list = consents(&h, &owner, client).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["channel"], "bot");
    assert_eq!(list[0]["current"], true);
    assert_eq!(list[0]["ip"], Value::Null);
}

#[tokio::test]
async fn мини_приложение_и_сайт_включаются_отдельно() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "miniapp": true })).await;
    assert_eq!(signup_consent(&h).await, Value::Null);
    let client = h.client(830_001).await;
    let site = session(&h, client, SessionChannel::Cabinet).await;
    opens(&h, &site).await;
    let mini = session(&h, client, SessionChannel::Miniapp).await;
    assert!(asked(&h, &mini).await.is_object());
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    opens(&h, &site).await;
    passes_gate(&h, &mini).await;

    let next = h.client(830_002).await;
    let site = session(&h, next, SessionChannel::Cabinet).await;
    let mini = session(&h, next, SessionChannel::Miniapp).await;
    passes_gate(&h, &site).await;
    opens(&h, &mini).await;
    publish(&h, &owner, OFFER, json!({ "site": false })).await;
    let last = h.client(830_003).await;
    let site = session(&h, last, SessionChannel::Cabinet).await;
    opens(&h, &site).await;
}

#[tokio::test]
async fn смена_документов_спрашивает_снова_а_пустой_список_никого() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let client = h.client(840_001).await;
    let token = session(&h, client, SessionChannel::Cabinet).await;
    passes_gate(&h, &token).await;
    publish(&h, &owner, "https://example.com/offer-2", json!({})).await;
    let ask = asked(&h, &token).await;
    assert_eq!(ask["documents"][0]["url"], "https://example.com/offer-2");
    let (status, _) = h
        .write(
            Method::POST,
            ACCEPT,
            &token,
            json!({ "version": ask["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    opens(&h, &token).await;
    let list = consents(&h, &owner, client).await;
    assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
    assert_eq!(
        (&list[0]["current"], &list[1]["current"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        list[0]["documents"][0]["url"],
        "https://example.com/offer-2"
    );
    publish(&h, &owner, OFFER, json!({})).await;
    opens(&h, &token).await;

    let (status, view) = h
        .write(
            Method::PUT,
            LIST,
            &owner,
            json!({ "consent": true, "items": [] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["site"], true);
    let next = h.client(840_002).await;
    let token = session(&h, next, SessionChannel::Cabinet).await;
    opens(&h, &token).await;
    assert_eq!(signup_consent(&h).await, Value::Null);
}

#[tokio::test]
async fn прежних_клиентов_спрашивает_только_отдельная_галочка() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let old = h.client(850_001).await;
    let site = session(&h, old, SessionChannel::Cabinet).await;
    let mini = session(&h, old, SessionChannel::Miniapp).await;
    publish(&h, &owner, OFFER, json!({ "site": true, "miniapp": true })).await;
    opens(&h, &site).await;
    opens(&h, &mini).await;
    publish(&h, &owner, OFFER, json!({ "existing": true })).await;
    assert!(asked(&h, &mini).await.is_object());
    passes_gate(&h, &site).await;
    opens(&h, &mini).await;

    let late = h.client(850_002).await;
    publish(
        &h,
        &owner,
        OFFER,
        json!({ "existing": false, "site": false }),
    )
    .await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let token = session(&h, late, SessionChannel::Cabinet).await;
    opens(&h, &token).await;
}

#[tokio::test]
async fn до_согласия_можно_выйти_и_сменить_язык() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let client = h.client(860_001).await;
    let token = session(&h, client, SessionChannel::Cabinet).await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/client/locale",
            &token,
            json!({ "locale": "ru" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(Method::POST, "/api/client/auth/logout", &token, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn приложение_и_страница_оплаты_работают_без_согласия() {
    let chain = wiremock::MockServer::start().await;
    let Some(h) = gram_http(&chain).await else {
        return;
    };
    let owner = h.owner().await;
    publish(
        &h,
        &owner,
        OFFER,
        json!({ "site": true, "miniapp": true, "existing": true }),
    )
    .await;
    h.services()
        .modules()
        .set_enabled(h.services().store(), ModuleId::AppApi, true, None)
        .await
        .unwrap();
    let client = h.client(870_001).await;
    let token = session(&h, client, SessionChannel::Cabinet).await;
    assert!(asked(&h, &token).await.is_object());
    let (status, body) = h.get("/api/client/app/status", &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tariff = h.tariff().await;
    let (payment, _) = gram_payment(&h, client, &tariff, "SN-ABCDEFGH").await;
    let (status, _, body) = h
        .send(
            Method::GET,
            &format!("/api/public/pay/{}", payment.public_id),
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn карточка_показывает_когда_и_с_чем_согласился_клиент() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let client = h.client(880_001).await;
    let token = session(&h, client, SessionChannel::Cabinet).await;
    let version = asked(&h, &token).await["version"].clone();
    let request = Request::builder()
        .method(Method::POST)
        .uri(ACCEPT)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::USER_AGENT, "Mozilla/5.0 (Macintosh) Safari/605.1")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [203, 0, 113, 7],
            4000,
        ))))
        .body(Body::from(json!({ "version": version }).to_string()))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let list = consents(&h, &owner, client).await;
    assert_eq!(list[0]["channel"], "site");
    assert_eq!(list[0]["current"], true);
    assert_eq!(list[0]["ip"], "203.0.113.7");
    assert_eq!(
        list[0]["user_agent"],
        "Mozilla/5.0 (Macintosh) Safari/605.1"
    );
    assert_eq!(list[0]["documents"][0]["title"], "Публичная оферта");
    assert!(list[0].get("version").is_none());
    let path = format!("/api/admin/clients/{}", client.0);
    let (status, _, _) = h.send(Method::GET, &path, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = h.get(&path, &token).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn выданный_пароль_меняют_после_согласия() {
    let Some(h) = mini_http().await else { return };
    let owner = h.owner().await;
    publish(&h, &owner, OFFER, json!({ "site": true })).await;
    let client = h.client(890_001).await;
    let mut tx = h.services().store().begin().await.unwrap();
    tx.clients()
        .add_identity(
            client,
            &NewIdentity::new(IdentityKind::Email, "gleb@example.com", true).unwrap(),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, issued) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/password", client.0),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    let (headers, _) = post(
        &h,
        "/api/client/auth/email/password",
        json!({ "email": "gleb@example.com", "password": issued["password"] }),
    )
    .await;
    let token = session_cookie(&headers);
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["must_change_password"], true);
    let change = json!({ "password": "новый-пароль-глеба" });
    let (status, early) = h
        .write(
            Method::POST,
            "/api/client/security/password",
            &token,
            change.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(early["error"]["code"], "consent.required");
    let (status, body) = h
        .write(
            Method::POST,
            ACCEPT,
            &token,
            json!({ "version": me["must_accept"]["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/client/security/password",
            &token,
            change,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    opens(&h, &token).await;
}

#[tokio::test]
async fn галочка_перед_оплатой_действует_на_каждый_платёж_только_в_кабинете() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(810_101).await;
    let site = session(&h, client, SessionChannel::Cabinet).await;
    let app_client = h.client(810_102).await;
    let mini = session(&h, app_client, SessionChannel::Miniapp).await;
    let third = h.client(810_103).await;
    let optional = session(&h, third, SessionChannel::Cabinet).await;
    let tariff = h.tariff().await;
    let cart = json!({"tariff_id":tariff.id.0, "period_id":tariff.periods[0].id.0});
    let body = json!({"cart":cart, "provider":"balance"});
    let checkout = "/api/client/checkout";
    let (_, _, initial) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(initial["payment_consents"], json!([]));
    let docs = publish(
        &h,
        &owner,
        OFFER,
        json!({"items":[
            {"title":"Оферта","url":OFFER},
            {"title":"Возврат","url":"https://example.com/refund"},
            {"title":"Обработка данных","url":"https://example.com/data"}
        ]}),
    )
    .await;
    let mut items = docs["items"].clone();
    let mut rules = json!({
        "terms":{"mode":"required","text":"Принимаю условия","text_en":"I accept","document_ids":[items[0]["id"],items[1]["id"]]},
        "personal":{"mode":"required","text":"Соглашаюсь на обработку данных","document_ids":[items[2]["id"]]}
    });
    let save = async |items: &Value, rules: &Value| {
        h.write(
            Method::PUT,
            LIST,
            &owner,
            json!({"consent":false,"items":items,"payment":rules}),
        )
        .await
    };
    let mut wrong = rules.clone();
    wrong["personal"]["document_ids"] = json!([]);
    assert_eq!(
        save(&items, &wrong).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    wrong["personal"]["document_ids"] = json!([items[0]["id"]]);
    assert_eq!(
        save(&items, &wrong).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, saved) = save(&items, &rules).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, _, public) = h.send(Method::GET, "/api/public/site", None, None).await;
    let prompts = &public["payment_consents"];
    assert_eq!(prompts.as_array().unwrap().len(), 2);
    assert_eq!(prompts[0]["required"], true);
    assert_eq!(prompts[0]["text_en"], "I accept");
    assert_eq!(prompts[0]["documents"][0]["url"], OFFER);
    assert_eq!(
        prompts[0]["documents"][1]["url"],
        "https://example.com/refund"
    );
    assert_eq!(prompts[1]["documents"].as_array().unwrap().len(), 1);
    assert_eq!(
        prompts[1]["documents"][0]["url"],
        "https://example.com/data"
    );
    let terms = &prompts[0]["version"];
    let personal = &prompts[1]["version"];
    assert_ne!(terms, personal);
    for partial in [json!([terms]), json!([personal]), json!([terms, terms])] {
        let mut attempt = body.clone();
        attempt["payment_consents"] = partial;
        let (status, reason) = h.write(Method::POST, checkout, &site, attempt).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reason}");
        assert_eq!(reason["error"]["code"], "consent.payment_required");
    }
    assert!(asked(&h, &site).await.is_null());
    let (status, _) = h
        .write(Method::POST, "/api/client/quote", &site, cart.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    for (path, request) in [
        (checkout, body.clone()),
        (
            "/api/client/items/checkout",
            json!({"item":{"module":"gifts","kind":"gift","payload":cart},"provider":"balance"}),
        ),
        (
            "/api/client/topup",
            json!({"provider":"cryptopay","amount":"10"}),
        ),
    ] {
        let (status, result) = h.write(Method::POST, path, &site, request).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
        assert_eq!(
            result["error"]["code"], "consent.payment_required",
            "{path}: {result}"
        );
    }
    for id in [client, app_client, third] {
        let (status, funded) = h
            .write(
                Method::POST,
                &format!("/api/admin/clients/{}/balance", id.0),
                &owner,
                json!({
                    "delta": {"minor": 699, "currency": "USD"},
                    "comment": "тест",
                    "idempotency_key": format!("consent-{}", id.0),
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{funded}");
    }
    h.services().set_remna(Some(h.remna.clone()));
    let mut confirmed = body.clone();
    confirmed["payment_consents"] = json!([terms, personal]);
    let (status, paid) = h
        .write(Method::POST, checkout, &site, confirmed.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    let (_, denied) = h.write(Method::POST, checkout, &site, body.clone()).await;
    assert_eq!(denied["error"]["code"], "consent.payment_required");
    items[0]["url"] = json!("https://example.com/new");
    let edited = publish(&h, &owner, OFFER, json!({"items":items})).await;
    assert_eq!(edited["payment"]["terms"]["mode"], "required");
    assert_eq!(edited["payment"]["personal"]["mode"], "required");
    let (_, stale) = h.write(Method::POST, checkout, &site, confirmed).await;
    assert_eq!(stale["error"]["code"], "consent.payment_changed");
    h.services().set_remna(Some(h.remna.clone()));
    let (status, paid) = h.write(Method::POST, checkout, &mini, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    rules["terms"]["mode"] = json!("off");
    rules["personal"]["mode"] = json!("optional");
    assert_eq!(save(&items, &rules).await.0, StatusCode::OK);
    h.services().set_remna(Some(h.remna.clone()));
    let (status, paid) = h.write(Method::POST, checkout, &optional, body).await;
    assert_eq!(status, StatusCode::OK, "{paid}");
}

#[tokio::test]
async fn устаревшая_версия_необязательной_галочки_не_мешает_оплате() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(810_111).await;
    let site = session(&h, client, SessionChannel::Cabinet).await;
    let tariff = h.tariff().await;
    let cart = json!({"tariff_id":tariff.id.0, "period_id":tariff.periods[0].id.0});
    let items = publish(&h, &owner, OFFER, json!({})).await["items"].clone();
    let rules = json!({
        "terms":{"mode":"required","text":"Принимаю условия","document_ids":[items[0]["id"]]},
        "personal":{"mode":"optional","text":"Соглашаюсь на обработку данных","document_ids":[items[1]["id"]]}
    });
    let (status, saved) = h
        .write(
            Method::PUT,
            LIST,
            &owner,
            json!({"consent":false,"items":items,"payment":rules}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, _, public) = h.send(Method::GET, "/api/public/site", None, None).await;
    let terms = public["payment_consents"][0]["version"].clone();
    assert_eq!(public["payment_consents"][1]["required"], false);
    let (status, funded) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/balance", client.0),
            &owner,
            json!({
                "delta": {"minor": 699, "currency": "USD"},
                "comment": "тест",
                "idempotency_key": format!("consent-stale-{}", client.0),
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{funded}");
    h.services().set_remna(Some(h.remna.clone()));
    let stale = "0123456789abcdef01234567";
    let pay =
        |consents: Value| json!({"cart":cart, "provider":"balance", "payment_consents":consents});
    let (status, refused) = h
        .write(
            Method::POST,
            "/api/client/checkout",
            &site,
            pay(json!([stale])),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "consent.payment_changed");
    let (status, paid) = h
        .write(
            Method::POST,
            "/api/client/checkout",
            &site,
            pay(json!([terms, stale])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
}
