use super::*;
use sn_services::auth::sign_init_data;
use std::collections::HashMap;
use std::sync::Mutex;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

const BOT: &str = "123456:TEST-token";
const BOT_ID: i64 = 123_456;
const CHAT: i64 = -1_001_234_567_890;
const CLOSED: i64 = -1_009_876_543_210;
const SETTINGS: &str = "/api/admin/settings/bot";
const CHECK: &str = "/api/admin/settings/bot/channel/check";
const MINIAPP: &str = "/api/client/auth/miniapp";
const NOT_ADMIN: &str = "бот не администратор канала: добавьте его в администраторы";

fn answer(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "ok": true, "result": result }))
}

fn refusal(description: &str) -> ResponseTemplate {
    ResponseTemplate::new(400)
        .set_body_json(json!({ "ok": false, "error_code": 400, "description": description }))
}

fn body_of(request: &wiremock::Request) -> Value {
    serde_json::from_slice(&request.body).unwrap_or_default()
}

struct Chats;

impl Respond for Chats {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let chat = body_of(request)["chat_id"].clone();
        if chat == json!("@service_news") || chat == json!(CHAT) {
            answer(json!({
                "id": CHAT, "type": "channel", "title": "Новости сервиса", "username": "service_news"
            }))
        } else if chat == json!(CLOSED) {
            answer(json!({ "id": CLOSED, "type": "channel", "title": "Закрытый клуб" }))
        } else if chat == json!("@alex_person") {
            answer(json!({ "id": 5_550_001, "type": "private", "first_name": "Алексей" }))
        } else {
            refusal("Bad Request: chat not found")
        }
    }
}

#[derive(Clone, Default)]
struct Members(Arc<Mutex<HashMap<i64, Result<Value, String>>>>);

impl Members {
    fn status(&self, user: i64, status: &str) {
        self.0.lock().unwrap().insert(
            user,
            Ok(json!({ "status": status, "user": { "id": user, "is_bot": user == BOT_ID, "first_name": "Алексей" } })),
        );
    }

    fn fail(&self, user: i64, description: &str) {
        self.0
            .lock()
            .unwrap()
            .insert(user, Err(description.to_string()));
    }
}

impl Respond for Members {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let user = body_of(request)["user_id"].as_i64().unwrap_or_default();
        match self.0.lock().unwrap().get(&user).cloned() {
            Some(Ok(member)) => answer(member),
            Some(Err(description)) => refusal(&description),
            None => answer(json!({ "status": "left", "user": { "id": user, "is_bot": false } })),
        }
    }
}

async fn serve(server: &MockServer) -> Members {
    let members = Members::default();
    members.status(BOT_ID, "administrator");
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(format!("/bot{BOT}/getChat")))
        .respond_with(Chats)
        .mount(server)
        .await;
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(format!("/bot{BOT}/getChatMember")))
        .respond_with(members.clone())
        .mount(server)
        .await;
    members
}

async fn calls(server: &MockServer, method_name: &str) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path().ends_with(&format!("/{method_name}")))
        .map(body_of)
        .collect()
}

async fn asked(server: &MockServer, user: i64) -> usize {
    calls(server, "getChatMember")
        .await
        .iter()
        .filter(|body| body["user_id"] == user)
        .count()
}

async fn channel_http(server: &MockServer) -> Option<Http> {
    let h = http().await?;
    let services = Services::new(ServiceDeps {
        store: h.db.store.clone(),
        payments: Arc::new(ProviderRegistry::with_telegram_api(&server.uri())),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: h.clock.clone(),
        env: EnvFallbacks {
            bot_token: Some(BOT.into()),
            telegram_api: Some(server.uri()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    services.set_remna(Some(h.remna.clone()));
    Some(Http {
        state: AppState::new(ServerConfig::default(), services),
        ..h
    })
}

async fn save(h: &Http, token: &str, channel: Value) -> (StatusCode, Value) {
    h.write(Method::PUT, SETTINGS, token, json!({ "channel": channel }))
        .await
}

fn init_data(h: &Http, telegram: i64) -> String {
    let user = format!(r#"{{"id":{telegram},"first_name":"Алексей"}}"#);
    let auth_date = h.services().now().timestamp().to_string();
    let hash = sign_init_data(&[("auth_date", &auth_date), ("user", &user)], BOT);
    let encoded: String = user
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("auth_date={auth_date}&user={encoded}&hash={hash}")
}

async fn mini(h: &Http, telegram: i64) -> (StatusCode, Value) {
    let (status, _, body) = h
        .send(
            Method::POST,
            MINIAPP,
            None,
            Some(json!({ "init_data": init_data(h, telegram) })),
        )
        .await;
    (status, body)
}

async fn sql(h: &Http, query: &str, id: i64) {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query(query)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

#[tokio::test]
async fn канал_сохраняется_только_когда_бот_его_администратор() {
    let telegram = MockServer::start().await;
    let members = serve(&telegram).await;
    let Some(h) = channel_http(&telegram).await else {
        return;
    };
    let owner = h.owner().await;
    let (status, view) = h.get(SETTINGS, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["channel"]["mode"], "off");
    assert_eq!(view["channel"]["remind_days"], 7);
    assert_eq!(view["channel"]["member_hours"], 6);
    assert_eq!(view["channel"]["problem"], Value::Null);

    for (channel, message) in [
        (
            json!({ "mode": "require", "chat": "" }),
            "Канал: укажите канал: его имя (@channel) или номер (-100…)",
        ),
        (
            json!({ "mode": "require", "chat": "https://t.me/+AbCdEf" }),
            "Канал: это пригласительная ссылка: её место в поле «Ссылка для кнопки», а здесь укажите номер канала (-100…)",
        ),
        (
            json!({ "mode": "require", "chat": "@service_news", "remind_days": 0 }),
            "Напоминание: число дней от 1 до 90",
        ),
        (
            json!({ "mode": "require", "chat": "@service_news", "link": "https://example.com/news" }),
            "Ссылка для кнопки: ссылка на Telegram вида https://t.me/+AbCdEf или https://t.me/channel",
        ),
        (
            json!({ "mode": "require", "chat": "@alex_person" }),
            "Это не канал: укажите канал, а не бота, человека или обычную группу",
        ),
        (
            json!({ "mode": "suggest", "chat": "@missing_news" }),
            "Канал не найден: проверьте канал и что бот в нём администратор",
        ),
        (
            json!({ "mode": "require", "chat": CLOSED.to_string() }),
            "Ссылка для кнопки: у канала нет открытого имени, вставьте пригласительную ссылку https://t.me/+…",
        ),
    ] {
        let (status, body) = save(&h, &owner, channel.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{channel}: {body}"
        );
        assert_eq!(body["error"]["message"], message, "{channel}");
    }

    members.status(BOT_ID, "member");
    let (status, body) = save(
        &h,
        &owner,
        json!({ "mode": "require", "chat": "@service_news" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "channel.not_admin");
    assert_eq!(
        body["error"]["message"],
        "Бот не администратор канала «Новости сервиса»: добавьте его в администраторы и сохраните ещё раз"
    );

    members.status(BOT_ID, "administrator");
    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "require", "chat": "https://t.me/service_news", "link": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(
        view["channel"],
        json!({
            "mode": "require", "chat": "@service_news", "title": "Новости сервиса", "link": null,
            "url": "https://t.me/service_news", "remind_days": 7, "problem": null,
            "member_hours": 6, "remind_min": 1, "remind_max": 90
        })
    );
    let details: Vec<Value> = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'settings.bot_channel' ORDER BY id",
        )
        .fetch_all(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(
        details,
        vec![json!({
            "channel_mode": "require", "channel_mode_before": "off",
            "channel": "@service_news", "channel_before": null
        })]
    );

    let looked = calls(&telegram, "getChat").await.len();
    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "require", "chat": "@service_news", "link": "t.me/+AbCdEf", "remind_days": 3 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["channel"]["url"], "https://t.me/+AbCdEf");
    assert_eq!(view["channel"]["remind_days"], 3);
    assert_eq!(
        calls(&telegram, "getChat").await.len(),
        looked,
        "тот же канал повторно не проверяется"
    );

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, _) = save(&h, &support, json!({ "mode": "off" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h.send(Method::POST, CHECK, Some(&support), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    members.fail(BOT_ID, "Bad Request: member list is inaccessible");
    let (status, _, view) = h.send(Method::POST, CHECK, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["channel"]["problem"]["reason"], NOT_ADMIN);
    assert_eq!(view["channel"]["problem"]["chat_id"], CHAT);
    members.status(BOT_ID, "administrator");
    let (status, _, view) = h.send(Method::POST, CHECK, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["channel"]["problem"], Value::Null);

    let (status, view) = save(&h, &owner, json!({ "mode": "off", "chat": "" })).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["channel"]["mode"], "off");
    assert_eq!(view["channel"]["chat"], Value::Null);
    h.db.cleanup().await;
}

#[tokio::test]
async fn мини_приложение_ждёт_подписки_кроме_платящих() {
    let telegram = MockServer::start().await;
    let members = serve(&telegram).await;
    let Some(h) = channel_http(&telegram).await else {
        return;
    };
    let owner = h.owner().await;
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["channel"], Value::Null);
    let (status, body) = mini(&h, 901).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "suggest", "chat": "@service_news" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["channel"], Value::Null);
    let (status, body) = mini(&h, 902).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "require", "chat": "@service_news" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(
        site["channel"],
        json!({ "name": "Новости сервиса", "url": "https://t.me/service_news" })
    );

    let (status, body) = mini(&h, 903).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "channel.required");
    assert_eq!(
        body["error"]["message"],
        "Подпишитесь на наш канал, чтобы пользоваться приложением."
    );
    members.status(903, "member");
    let (status, body) = mini(&h, 903).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = mini(&h, 901).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let manual = h.client(904).await;
    sql(
        &h,
        "INSERT INTO subscriptions (client_id, kind) VALUES ($1, 'manual')",
        manual.0,
    )
    .await;
    let (status, body) = mini(&h, 904).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(asked(&telegram, 904).await, 0, "платящего не проверяем");

    let tariff = h.tariff().await;
    let buyer = h.client(905).await;
    let payment = h.pending_payment(buyer, &tariff).await;
    let (status, _) = mini(&h, 905).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "неоплаченный счёт не в счёт");
    sql(
        &h,
        "UPDATE payments SET status = 'refunded', paid_at = now() WHERE id = $1",
        payment.id.0,
    )
    .await;
    let (status, body) = mini(&h, 905).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let trial = h.client(906).await;
    sql(
        &h,
        "INSERT INTO subscriptions (client_id, kind) VALUES ($1, 'trial'), ($1, 'promo')",
        trial.0,
    )
    .await;
    let (status, _) = mini(&h, 906).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "пробный и промокод не освобождают"
    );

    members.fail(907, "Bad Request: member list is inaccessible");
    let (status, body) = mini(&h, 907).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, view) = h.get(SETTINGS, &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["channel"]["problem"]["reason"], NOT_ADMIN);
    h.db.cleanup().await;
}
