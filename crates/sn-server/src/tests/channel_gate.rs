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
    let currency = h.services().settings().currency;
    assert_eq!(
        view["channel"],
        json!({
            "mode": "require", "chat": "@service_news", "title": "Новости сервиса", "link": null,
            "url": "https://t.me/service_news", "remind_days": 7, "problem": null,
            "member_hours": 6, "remind_min": 1, "remind_max": 90, "bonus": null,
            "currency": currency,
            "bonus_given": { "clients": 0, "amount": { "minor": 0, "currency": currency } }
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
        json!({ "name": "Новости сервиса", "url": "https://t.me/service_news", "bonus": null })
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

const BONUS_PATH: &str = "/api/client/channel/bonus";

async fn claim(h: &Http, token: &str) -> (StatusCode, Value) {
    let (status, _, body) = h.send(Method::POST, BONUS_PATH, Some(token), None).await;
    (status, body)
}

async fn offer(h: &Http, token: &str) -> Value {
    let (status, me) = h.get("/api/client/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["channel_bonus"].clone()
}

#[tokio::test]
async fn бонус_за_подписку_виден_клиенту_и_начисляется_один_раз() {
    let telegram = MockServer::start().await;
    let members = serve(&telegram).await;
    let Some(h) = channel_http(&telegram).await else {
        return;
    };
    let owner = h.owner().await;
    let currency = h.services().settings().currency;
    let money = |minor: i64| json!({ "minor": minor, "currency": currency });
    let client = h.client(921).await;
    let token = h.client_token(client).await;
    assert_eq!(offer(&h, &token).await, Value::Null);

    let (status, body) = save(
        &h,
        &owner,
        json!({ "mode": "suggest", "chat": "@service_news", "bonus_minor": 100_001 }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["error"]["message"],
        format!(
            "Бонус за подписку: от 0 до {}, пустое поле — без бонуса",
            sn_domain::format::money(sn_domain::money::Money::new(100_000, currency))
        )
    );
    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "suggest", "chat": "@service_news", "bonus_minor": 5000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["channel"]["bonus"], money(5000));
    let details: Value = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'settings.bot_channel' ORDER BY id DESC LIMIT 1",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(details["bonus"], money(5000));
    assert_eq!(details["bonus_before"], Value::Null);

    assert_eq!(
        offer(&h, &token).await,
        json!({ "amount": money(5000), "name": "Новости сервиса", "url": "https://t.me/service_news", "member": false })
    );
    let (status, body) = claim(&h, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "result": "outside" }));

    members.status(921, "member");
    let (status, body) = claim(&h, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "result": "granted", "amount": money(5000) }));
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["balance"], money(5000));
    assert_eq!(me["channel_bonus"], Value::Null);
    let (_, body) = claim(&h, &token).await;
    assert_eq!(body, json!({ "result": "received" }));
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["balance"], money(5000), "второй раз не начисляется");
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let notices: Vec<Value> = sqlx::query_scalar(
            "SELECT payload -> 'params' FROM jobs WHERE payload ->> 'template' = 'channel_bonus' \
             AND (payload ->> 'client_id')::bigint = $1",
        )
        .bind(client.0)
        .fetch_all(conn.conn())
        .await
        .unwrap();
        assert_eq!(notices, vec![json!({ "amount": money(5000) })]);
        let audit: Value = sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'client.channel_bonus' AND entity_id = $1",
        )
        .bind(client.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert_eq!(
            audit,
            json!({ "amount": money(5000), "chat": "@service_news", "telegram_id": 921, "channel": "cabinet" })
        );
    }
    let (_, view) = h.get(SETTINGS, &owner).await;
    assert_eq!(
        view["channel"]["bonus_given"],
        json!({ "clients": 1, "amount": money(5000) })
    );

    let hidden = h.client(922).await;
    let hidden_token = h.client_token(hidden).await;
    assert_ne!(offer(&h, &hidden_token).await, Value::Null);
    let (status, _, _) = h
        .send(Method::DELETE, BONUS_PATH, Some(&hidden_token), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(offer(&h, &hidden_token).await, Value::Null);

    let busy = h.client(924).await;
    let busy_token = h.client_token(busy).await;
    for _ in 0..sn_services::limits::rules::CHANNEL_BONUS_CLIENT.limit {
        assert_eq!(
            claim(&h, &busy_token).await.1,
            json!({ "result": "outside" })
        );
    }
    let (status, body) = claim(&h, &busy_token).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");

    let blocked = h.client(923).await;
    members.status(923, "member");
    sql(
        &h,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        blocked.0,
    )
    .await;
    let card = h.services().clients().card(blocked).await.unwrap();
    let bonus = h.services().channel_bonus();
    assert_eq!(
        bonus.offer(&card.client, &card.identities).await.unwrap(),
        None
    );
    assert_eq!(
        bonus
            .claim(blocked, 923, sn_domain::access::ClientChannel::Miniapp)
            .await
            .unwrap(),
        sn_services::channel_bonus::Claim::Unavailable
    );

    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "require", "chat": "@service_news", "bonus_minor": 5000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(
        site["channel"],
        json!({ "name": "Новости сервиса", "url": "https://t.me/service_news", "bonus": money(5000) })
    );
    let (status, body) = mini(&h, 926).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    members.status(926, "member");
    let (status, body) = mini(&h, 926).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let gated = body["principal"]["client_id"].as_i64().unwrap();
    let mini_token = body["token"].as_str().unwrap().to_string();
    let (_, me) = h.get("/api/client/me", &mini_token).await;
    assert_eq!(
        me["balance"],
        money(5000),
        "после проверки подписки бонус уже на балансе"
    );
    assert_eq!(me["channel_bonus"], Value::Null);
    let (status, _) = mini(&h, 926).await;
    assert_eq!(status, StatusCode::OK);
    let (_, me) = h.get("/api/client/me", &mini_token).await;
    assert_eq!(me["balance"], money(5000), "повторный вход не начисляет");
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let channels: Vec<String> = sqlx::query_scalar(
            "SELECT details ->> 'channel' FROM audit_log WHERE action = 'client.channel_bonus' AND entity_id = $1",
        )
        .bind(gated)
        .fetch_all(conn.conn())
        .await
        .unwrap();
        assert_eq!(channels, vec!["miniapp".to_string()]);
        let notices: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE payload ->> 'template' = 'channel_bonus' \
             AND (payload ->> 'client_id')::bigint = $1",
        )
        .bind(gated)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert_eq!(notices, 1, "о бонусе из мини-приложения бот пишет клиенту");
    }

    let (status, _) = save(
        &h,
        &owner,
        json!({ "mode": "off", "chat": "@service_news", "bonus_minor": 5000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let late = h.client(925).await;
    let late_token = h.client_token(late).await;
    assert_eq!(offer(&h, &late_token).await, Value::Null);
    assert_eq!(
        claim(&h, &late_token).await.1,
        json!({ "result": "unavailable" })
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn кабинет_помнит_подписку_и_предлагает_сразу_получить_бонус() {
    let telegram = MockServer::start().await;
    let members = serve(&telegram).await;
    let Some(h) = channel_http(&telegram).await else {
        return;
    };
    let owner = h.owner().await;
    let currency = h.services().settings().currency;
    let money = |minor: i64| json!({ "minor": minor, "currency": currency });
    let (status, view) = save(
        &h,
        &owner,
        json!({ "mode": "suggest", "chat": "@service_news", "bonus_minor": 5000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");

    let client = h.client(931).await;
    let token = h.client_token(client).await;
    assert_eq!(
        offer(&h, &token).await["member"],
        json!(false),
        "подписку ещё не проверяли"
    );
    members.status(931, "member");
    h.services().channel().membership(CHAT, 931).await.unwrap();
    sql(
        &h,
        "UPDATE channel_members SET checked_at = now() - interval '30 days' WHERE telegram_id = $1",
        931,
    )
    .await;
    assert_eq!(
        offer(&h, &token).await,
        json!({ "amount": money(5000), "name": "Новости сервиса", "url": "https://t.me/service_news", "member": true })
    );
    assert_eq!(
        asked(&telegram, 931).await,
        1,
        "карточка сама Telegram не спрашивает"
    );
    let (status, body) = claim(&h, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "result": "granted", "amount": money(5000) }));
    assert_eq!(
        asked(&telegram, 931).await,
        2,
        "«Получить» проверяет подписку заново"
    );
    assert_eq!(offer(&h, &token).await, Value::Null);

    let left = h.client(932).await;
    let left_token = h.client_token(left).await;
    h.services().channel().membership(CHAT, 932).await.unwrap();
    assert_eq!(offer(&h, &left_token).await["member"], json!(false));
    h.db.cleanup().await;
}
