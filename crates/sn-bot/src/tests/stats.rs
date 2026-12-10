use super::*;
use crate::stats::{StatsBot, handle};
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_modules::CoreApi;
use sn_modules::catalog::analytics::spans;
use sn_modules::catalog::stats_bot::{STATUS_KEY, store};
use wiremock::Request;

const OWN: &str = "777002:STATS-secret-token-abcdefgh";
const PARTNER: i64 = 5_120_044;
const ASK: &str = "01:03:2026:00:00|31:03:2026:23:59|north_blog";

async fn documents(server: &MockServer) -> Vec<String> {
    requests(server, "sendDocument")
        .await
        .into_iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect()
}

async fn requests(server: &MockServer, name: &str) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path().ends_with(&format!("/{name}")))
        .collect()
}

async fn accept_documents(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path_regex(r"/sendDocument$"))
        .respond_with(ok(serde_json::json!({
            "message_id": 101, "chat": {"id": 1, "type": "private"}, "date": 0
        })))
        .mount(server)
        .await;
}

async fn updates(server: &MockServer, batches: Vec<Vec<serde_json::Value>>) {
    for batch in batches {
        Mock::given(method("POST"))
            .and(path_regex(r"/getUpdates$"))
            .respond_with(ok(serde_json::json!(batch)))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path_regex(r"/getUpdates$"))
        .respond_with(ok(serde_json::json!([])).set_delay(Duration::from_millis(100)))
        .with_priority(9)
        .mount(server)
        .await;
}

fn text_of(update_id: i64, from: i64, text: &str) -> serde_json::Value {
    serde_json::json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id, "from": user(from),
            "chat": {"id": from, "type": "private"}, "date": 1, "text": text
        }
    })
}

fn button_of(update_id: i64, from: i64, data: &str) -> serde_json::Value {
    serde_json::json!({
        "update_id": update_id,
        "callback_query": {
            "id": format!("cb{update_id}"), "from": user(from), "data": data,
            "message": {"message_id": 55, "chat": {"id": from, "type": "private"}, "date": 1}
        }
    })
}

async fn turn(services: &Services, on: bool) {
    services
        .modules()
        .set_enabled(services.store(), ModuleId::StatsBot, on, None)
        .await
        .unwrap();
}

async fn admin(services: &Services) -> AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-статистики")
        .await
        .unwrap()
        .0
}

async fn open(services: &Services, id: i64, sources: &[&str]) {
    let owner = admin(services).await;
    let sources: Vec<String> = sources.iter().map(|s| s.to_string()).collect();
    let mut conn = services.store().conn().await.unwrap();
    store::add(&mut conn, id, "Партнёр", &sources, owner)
        .await
        .unwrap();
}

async fn ready(services: &Services) {
    spans::refresh(
        services.store(),
        services.settings().currency,
        Some(chrono::Duration::zero()),
    )
    .await
    .unwrap();
}

async fn bench() -> Option<(TestDb, Services, MockServer, BotCtx)> {
    let (db, services, server, ctx) = setup().await?;
    accept_documents(&server).await;
    ready(&services).await;
    turn(&services, true).await;
    Some((db, services, server, ctx))
}

fn own_api(server: &MockServer) -> TelegramApi {
    TelegramApi::new(&server.uri(), OWN, None)
}

async fn push(services: &Services, server: &MockServer, update: serde_json::Value) {
    handle(
        &own_api(server),
        services,
        serde_json::from_value(update).unwrap(),
    )
    .await
    .unwrap();
}

async fn until<F: Future<Output = bool>>(what: &str, mut check: impl FnMut() -> F) {
    let started = std::time::Instant::now();
    while !check().await {
        assert!(started.elapsed() < Duration::from_secs(20), "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn config(server: &MockServer) -> BotConfig {
    BotConfig {
        api_base: server.uri(),
        poll_timeout: Duration::from_secs(1),
        ..BotConfig::default()
    }
}

async fn status(services: &Services) -> serde_json::Value {
    let mut conn = services.store().conn().await.unwrap();
    conn.bot_state()
        .get(STATUS_KEY)
        .await
        .unwrap()
        .unwrap_or_default()
}

#[tokio::test]
async fn обычный_бот_отвечает_только_тем_у_кого_есть_доступ() {
    let Some((db, services, server, ctx)) = bench().await else {
        return;
    };
    open(&services, PARTNER, &["north_blog"]).await;
    handle_update(&ctx, text_update(1, PARTNER, ASK)).await;
    let files = documents(&server).await;
    assert_eq!(files.len(), 1);
    assert!(files[0].contains("north_blog-2026-03-01-2026-03-31.xlsx"));
    assert!(files[0].contains("01.03.2026 00:00 – 31.03.2026 23:59"));
    assert!(files[0].contains("<code>north_blog</code>"));
    assert!(sent(&server).await.is_empty());
    assert!(client_of(&services, PARTNER).await.is_none());
    db.cleanup().await;
}

async fn shop_answers(
    prepare: impl AsyncFnOnce(&Services),
    from: i64,
    text: &str,
) -> Option<(Vec<serde_json::Value>, usize, bool)> {
    let (db, services, server, ctx) = setup().await?;
    accept_documents(&server).await;
    ready(&services).await;
    prepare(&services).await;
    handle_update(&ctx, text_update(1, from, text)).await;
    let out = (
        sent(&server).await,
        documents(&server).await.len(),
        client_of(&services, from).await.is_some(),
    );
    db.cleanup().await;
    Some(out)
}

#[tokio::test]
async fn обычный_бот_без_доступа_ведёт_себя_как_раньше() {
    let Some(before) = shop_answers(async |_: &Services| {}, PARTNER, ASK).await else {
        return;
    };
    assert_eq!(before.1, 0);
    assert!(!before.0.is_empty(), "обычный бот отвечает на любой текст");
    let cases: [(&str, Option<Vec<serde_json::Value>>); 5] = [
        (
            "модуль включён, доступа нет",
            shop_answers(
                async |s: &Services| {
                    turn(s, true).await;
                    open(s, PARTNER + 1, &["north_blog"]).await;
                },
                PARTNER,
                ASK,
            )
            .await
            .map(|o| o.0),
        ),
        (
            "чужой источник",
            shop_answers(
                async |s: &Services| {
                    turn(s, true).await;
                    open(s, PARTNER, &["tg_city"]).await;
                },
                PARTNER,
                ASK,
            )
            .await
            .map(|o| o.0),
        ),
        (
            "модуль выключен",
            shop_answers(
                async |s: &Services| {
                    open(s, PARTNER, &["north_blog"]).await;
                },
                PARTNER,
                ASK,
            )
            .await
            .map(|o| o.0),
        ),
        (
            "есть свой бот",
            shop_answers(
                async |s: &Services| {
                    turn(s, true).await;
                    open(s, PARTNER, &["north_blog"]).await;
                    let owner = admin(s).await;
                    s.connect_stats_bot(Some(OWN), owner).await.unwrap();
                },
                PARTNER,
                ASK,
            )
            .await
            .map(|o| o.0),
        ),
        (
            "доступ приостановлен",
            shop_answers(
                async |s: &Services| {
                    turn(s, true).await;
                    open(s, PARTNER, &["north_blog"]).await;
                    let mut conn = s.store().conn().await.unwrap();
                    store::pause(&mut conn, PARTNER, true).await.unwrap();
                },
                PARTNER,
                ASK,
            )
            .await
            .map(|o| o.0),
        ),
    ];
    for (name, after) in cases {
        assert_eq!(after.unwrap(), before.0, "{name}");
    }
}

#[tokio::test]
async fn свой_бот_старт_кнопки_и_тишина() {
    let Some((db, services, server, _)) = bench().await else {
        return;
    };
    push(&services, &server, text_of(1, PARTNER, "/start")).await;
    let text = last_text(&server).await;
    assert_eq!(
        text,
        format!("Ваш Telegram ID: <code>{PARTNER}</code>\n\nПередайте его администратору.")
    );
    assert_eq!(copy_texts(&server).await, [PARTNER.to_string()]);
    assert!(last_buttons(&server).await.is_empty());
    let quiet = sent(&server).await.len();
    for update in [
        text_of(2, PARTNER, ASK),
        text_of(3, PARTNER, "привет"),
        text_of(4, PARTNER, "/help"),
        button_of(5, PARTNER, "st:today"),
        serde_json::json!({
            "update_id": 6,
            "message": {
                "message_id": 6, "from": user(PARTNER),
                "chat": {"id": -100, "type": "supergroup"}, "date": 1, "text": "/start"
            }
        }),
    ] {
        push(&services, &server, update).await;
    }
    assert_eq!(sent(&server).await.len(), quiet);
    assert!(documents(&server).await.is_empty());
    open(&services, PARTNER, &["north_blog", "tg_city"]).await;
    push(&services, &server, text_of(7, PARTNER, "/start")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("<code>north_blog</code>, <code>tg_city</code>"),
        "{text}"
    );
    assert!(text.contains("|north_blog</code>"), "{text}");
    assert_eq!(
        last_labels(&server).await,
        ["Сегодня", "Вчера", "7 дней", "Этот месяц"]
    );
    assert_eq!(
        last_buttons(&server).await,
        ["st:today", "st:yesterday", "st:week", "st:month"]
    );
    let quiet = sent(&server).await.len();
    push(&services, &server, button_of(8, PARTNER, "st:yesterday")).await;
    push(&services, &server, button_of(9, PARTNER, "st:year")).await;
    push(&services, &server, button_of(10, PARTNER, "buy")).await;
    push(&services, &server, text_of(11, PARTNER, ASK)).await;
    push(
        &services,
        &server,
        text_of(12, PARTNER, "01:03:2026:00:00|31:03:2026:23:59|vk_ads"),
    )
    .await;
    assert_eq!(sent(&server).await.len(), quiet);
    let files = documents(&server).await;
    assert_eq!(files.len(), 2);
    assert!(files[0].contains("<code>north_blog</code>, <code>tg_city</code>"));
    {
        let mut conn = db.store.conn().await.unwrap();
        store::remove(&mut conn, PARTNER).await.unwrap();
    }
    push(&services, &server, text_of(13, PARTNER, ASK)).await;
    push(&services, &server, button_of(14, PARTNER, "st:today")).await;
    assert_eq!(documents(&server).await.len(), 2);
    assert!(client_of(&services, PARTNER).await.is_none());
    db.cleanup().await;
}

#[tokio::test]
async fn десять_файлов_в_минуту_и_хватит() {
    let Some((db, services, server, _)) = bench().await else {
        return;
    };
    open(&services, PARTNER, &["north_blog"]).await;
    for n in 0..12 {
        push(&services, &server, text_of(n, PARTNER, ASK)).await;
    }
    assert_eq!(documents(&server).await.len(), 10);
    assert_eq!(
        last_text(&server).await,
        "Слишком часто. Повторите через минуту."
    );
    db.cleanup().await;
}

#[tokio::test]
async fn токен_основного_и_дополнительного_бота_не_подходит() {
    let Some((db, services, _server, _)) = bench().await else {
        return;
    };
    let owner = admin(&services).await;
    for (token, code) in [
        ("мусор", "Токен выглядит как"),
        ("123456:OTHER-secret-token-abcdefgh", "Это основной бот"),
    ] {
        let err = services
            .connect_stats_bot(Some(token), owner)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains(code), "{err}");
        assert!(!err.contains("secret-token"), "{err}");
    }
    services
        .multi_bots()
        .add("Резерв", "777003:EXTRA-secret-token-abcdefgh", owner)
        .await
        .unwrap();
    services
        .multi_bots()
        .set_enabled(777_003, false, owner)
        .await
        .unwrap();
    let err = services
        .connect_stats_bot(Some("777003:EXTRA-secret-token-abcdefgh"), owner)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Это дополнительный бот"), "{err}");
    assert_eq!(services.stats_bot().token().await.unwrap(), None);
    services.connect_stats_bot(Some(OWN), owner).await.unwrap();
    let err = services
        .multi_bots()
        .add("Статистика", OWN, owner)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Бот статистики"), "{err}");
    let err = services
        .settings_ops()
        .update_bot(
            &sn_services::settings::BotUpdate {
                token: Some(OWN.into()),
                ..Default::default()
            },
            owner,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Бот статистики"), "{err}");
    let sealed: Vec<String> =
        sqlx::query_scalar("SELECT details::text FROM audit_log WHERE action LIKE 'stats_bot.%'")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    assert!(!sealed.is_empty());
    assert!(sealed.iter().all(|text| !text.contains("secret-token")));
    db.cleanup().await;
}

#[tokio::test]
async fn один_получатель_чужой_вебхук_снят_и_сразу_стоп_при_выключении() {
    let Some((db, services, server, _)) = bench().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path_regex(r"/getWebhookInfo$"))
        .respond_with(ok(
            serde_json::json!({ "url": "https://elsewhere.example/hook", "pending_update_count": 0 }),
        ))
        .with_priority(1)
        .mount(&server)
        .await;
    updates(
        &server,
        vec![vec![
            text_of(10, PARTNER, "/start"),
            text_of(11, PARTNER, ASK),
        ]],
    )
    .await;
    open(&services, PARTNER, &["north_blog"]).await;
    let owner = admin(&services).await;
    let cancel = CancellationToken::new();
    let first = tokio::spawn(StatsBot::new(services.clone(), config(&server)).run(cancel.clone()));
    let second = tokio::spawn(StatsBot::new(services.clone(), config(&server)).run(cancel.clone()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(requests(&server, "getMe").await.is_empty());
    services.connect_stats_bot(Some(OWN), owner).await.unwrap();
    until("файл не пришёл", async || {
        documents(&server).await.len() == 1
    })
    .await;
    assert_eq!(requests(&server, "deleteWebhook").await.len(), 1);
    assert_eq!(requests(&server, "getMe").await.len(), 1);
    let polls = requests(&server, "getUpdates").await;
    assert!(
        polls
            .iter()
            .all(|r| r.url.path().starts_with("/bot777002:"))
    );
    let saved = status(&services).await;
    assert_eq!(saved["username"], "stealth_test_bot", "{saved}");
    assert_eq!(saved["status"]["state"], "running", "{saved}");
    until(
        "место в очереди не сохранено",
        async || {
            requests(&server, "getUpdates").await.iter().any(|r| {
                serde_json::from_slice::<serde_json::Value>(&r.body).unwrap()["offset"] == 12
            })
        },
    )
    .await;
    turn(&services, false).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let stopped = requests(&server, "getUpdates").await.len();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(requests(&server, "getUpdates").await.len(), stopped);
    turn(&services, true).await;
    services.stats_bot_changed().notify_waiters();
    until("бот не вернулся", async || {
        requests(&server, "getUpdates").await.len() > stopped
    })
    .await;
    services.connect_stats_bot(None, owner).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let stopped = requests(&server, "getUpdates").await.len();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(requests(&server, "getUpdates").await.len(), stopped);
    assert_eq!(documents(&server).await.len(), 1);
    cancel.cancel();
    first.await.unwrap();
    second.await.unwrap();
    db.cleanup().await;
}

#[tokio::test]
async fn плохой_токен_виден_в_состоянии() {
    let Some((db, services, server, _)) = bench().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path_regex(r"/bot777002:.*/getMe$"))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "ok": false, "error_code": 401, "description": "Unauthorized"
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    let owner = admin(&services).await;
    services.connect_stats_bot(Some(OWN), owner).await.unwrap();
    let cancel = CancellationToken::new();
    let task = tokio::spawn(StatsBot::new(services.clone(), config(&server)).run(cancel.clone()));
    until("состояние не сохранено", async || {
        status(&services).await["status"]["problem"] == "bad_token"
    })
    .await;
    let saved = status(&services).await.to_string();
    assert!(!saved.contains("secret-token"), "{saved}");
    cancel.cancel();
    task.await.unwrap();
    db.cleanup().await;
}
