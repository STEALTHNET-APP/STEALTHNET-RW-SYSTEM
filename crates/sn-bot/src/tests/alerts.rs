use super::*;
use crate::alerts::Keeper;
use sn_domain::settings::keys;
use sn_domain::support::TicketChannel;
use sn_services::support::OpenTicket;
use wiremock::ResponseTemplate;
use wiremock::matchers::body_partial_json;

fn group_update(update_id: i64, chat: i64, text: &str) -> Update {
    serde_json::from_value(serde_json::json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id, "from": user(9_001),
            "chat": {"id": chat, "type": "supergroup", "title": "Админы", "is_forum": true},
            "date": 1, "text": text
        }
    }))
    .unwrap()
}

fn start_of(link: &str) -> String {
    link.split("startgroup=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap()
        .to_string()
}

async fn forum_api(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path_regex(r"/createForumTopic$"))
        .respond_with(ok(serde_json::json!({
            "message_thread_id": 77, "name": "Поддержка", "icon_color": 7_322_096
        })))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/getChat$"))
        .respond_with(ok(serde_json::json!({
            "id": -100_500, "type": "supergroup", "title": "Админы", "is_forum": true
        })))
        .with_priority(1)
        .mount(server)
        .await;
}

async fn open(services: &Services, telegram: i64, body: &str) {
    let client = services
        .clients()
        .ensure_telegram(
            &sn_domain::client::TelegramProfile {
                id: telegram,
                username: Some("morozov_a".into()),
                first_name: Some("Алексей".into()),
                last_name: None,
                language_code: None,
                is_premium: false,
            },
            sn_domain::client::RegistrationSource::Bot,
            None,
        )
        .await
        .unwrap()
        .0;
    services
        .support()
        .open(
            client.id,
            &OpenTicket {
                subscription_id: None,
                channel: TicketChannel::Cabinet,
                subject: None,
                body: body.into(),
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn уведомления_уходят_в_группу_по_темам() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    forum_api(&server).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::BOT_USERNAME, &"stealth_test_bot", None)
            .await
            .unwrap();
    }
    let link = services.alerts().link().await.unwrap();
    let start = start_of(&link.link);
    handle_update(
        &ctx,
        group_update(1, -100_500, &format!("/start@stealth_test_bot {start}")),
    )
    .await;
    let config = services.alerts().config().await.unwrap();
    assert_eq!(config.chat_id, Some(-100_500));
    assert!(config.forum);
    assert!(last_text(&server).await.contains("Готово"));
    handle_update(
        &ctx,
        group_update(2, -100_777, &format!("/start@stealth_test_bot {start}")),
    )
    .await;
    assert_eq!(
        services.alerts().config().await.unwrap().chat_id,
        Some(-100_500)
    );
    assert!(last_text(&server).await.contains("устарела"));

    let keeper = Keeper::new(
        services.clone(),
        ctx.api.clone(),
        Duration::from_millis(10),
        Duration::from_millis(10),
    )
    .with_group_limit(1_000, Duration::from_secs(60));
    keeper.step(true).await.unwrap();
    open(&services, 7_401, "Не подключается iPhone").await;
    keeper.step(true).await.unwrap();
    let last = sent(&server).await.last().cloned().unwrap();
    assert_eq!(last["chat_id"], -100_500);
    assert_eq!(last["message_thread_id"], 77);
    assert!(last["text"].as_str().unwrap().contains("Новое обращение"));
    assert_eq!(
        services.alerts().topics().await.unwrap().get("Поддержка"),
        Some(&77)
    );

    services
        .alerts()
        .remember_topic("Поддержка", 99)
        .await
        .unwrap();
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .and(body_partial_json(
            serde_json::json!({"message_thread_id": 99}),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: message thread not found"
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    open(&services, 7_402, "Деньги списались, подписки нет").await;
    keeper.step(true).await.unwrap();
    assert_eq!(
        services.alerts().topics().await.unwrap().get("Поддержка"),
        Some(&77)
    );
    let last = sent(&server).await.last().cloned().unwrap();
    assert_eq!(last["message_thread_id"], 77);
    assert!(
        last["text"]
            .as_str()
            .unwrap()
            .contains("Деньги списались, подписки нет")
    );

    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    let checks: Vec<String> = sent(&server)
        .await
        .into_iter()
        .filter_map(|b| b["text"].as_str().map(str::to_string))
        .filter(|t| t.contains("Проверка уведомлений"))
        .collect();
    assert_eq!(checks.len(), 13);
    assert!(
        checks
            .iter()
            .any(|t| t.contains("Сюда будут приходить: перенос в Remnawave и обратно."))
    );
    assert!(
        checks
            .iter()
            .any(|t| t.contains("Сюда будут приходить: сбои вебхука и флуд в боте."))
    );
    assert!(checks.iter().all(|t| !t.contains("remnawave")));
    db.cleanup().await;
}

#[tokio::test]
async fn нода_которая_лежит_уходит_в_группу_без_общего_обхода() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    forum_api(&server).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::BOT_USERNAME, &"stealth_test_bot", None)
            .await
            .unwrap();
    }
    let link = services.alerts().link().await.unwrap();
    let start = start_of(&link.link);
    handle_update(
        &ctx,
        group_update(1, -100_500, &format!("/start@stealth_test_bot {start}")),
    )
    .await;
    let since = chrono::Utc::now() - chrono::Duration::minutes(5);
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO remna_node_states \
             (node_uuid, name, state, since, event, message, seen_at, down_at, alerted_at) \
             VALUES ($1, 'Germany', 'down', $2, 'node.connection_lost', 'connect ETIMEDOUT', $2, $2, NULL)",
        )
        .bind(uuid::Uuid::from_u128(0xde))
        .bind(since)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let keeper = Keeper::new(
        services.clone(),
        ctx.api.clone(),
        Duration::from_millis(10),
        Duration::from_millis(10),
    )
    .with_group_limit(1_000, Duration::from_secs(60));
    keeper.nodes_step().await.unwrap();
    let texts: Vec<String> = sent(&server)
        .await
        .into_iter()
        .filter_map(|b| b["text"].as_str().map(str::to_string))
        .filter(|t| t.contains("Нода Germany не отвечает"))
        .collect();
    assert_eq!(texts.len(), 1, "{texts:?}");
    keeper.nodes_step().await.unwrap();
    let again = sent(&server)
        .await
        .into_iter()
        .filter(|b| {
            b["text"]
                .as_str()
                .is_some_and(|t| t.contains("Нода Germany не отвечает"))
        })
        .count();
    assert_eq!(again, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn ошибка_отправки_не_теряет_остаток_пачки() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    forum_api(&server).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::BOT_USERNAME, &"stealth_test_bot", None)
            .await
            .unwrap();
    }
    let link = services.alerts().link().await.unwrap();
    let start = start_of(&link.link);
    handle_update(
        &ctx,
        group_update(1, -100_500, &format!("/start@stealth_test_bot {start}")),
    )
    .await;
    let keeper = Keeper::new(
        services.clone(),
        ctx.api.clone(),
        Duration::from_millis(10),
        Duration::from_millis(10),
    )
    .with_group_limit(1_000, Duration::from_secs(60));
    keeper.step(true).await.unwrap();
    open(&services, 7_411, "Не подключается iPhone").await;
    open(&services, 7_412, "Медленно работает ночью").await;
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .respond_with(ResponseTemplate::new(429).set_body_json(serde_json::json!({
            "ok": false, "error_code": 429, "description": "Too Many Requests: retry after 1",
            "parameters": {"retry_after": 1}
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    assert!(keeper.step(true).await.is_err());
    keeper.step(true).await.unwrap();
    keeper.step(true).await.unwrap();
    let texts = || async {
        sent(&server)
            .await
            .into_iter()
            .filter_map(|b| b["text"].as_str().map(str::to_string))
            .collect::<Vec<String>>()
    };
    let count = |all: &[String], needle: &str| all.iter().filter(|t| t.contains(needle)).count();
    let all = texts().await;
    assert_eq!(count(&all, "Не подключается iPhone"), 2);
    assert_eq!(count(&all, "Медленно работает ночью"), 1);
    assert!(services.alerts().pending().await.unwrap().is_empty());
    open(&services, 7_413, "Сломанное <b> сообщение").await;
    open(&services, 7_414, "Не открывается ссылка").await;
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .and(body_partial_json(serde_json::json!({"chat_id": -100_500})))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: can't parse entities"
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    keeper.step(true).await.unwrap();
    let all = texts().await;
    assert_eq!(count(&all, "Не открывается ссылка"), 1);
    assert!(services.alerts().pending().await.unwrap().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn сбой_прокси_уходит_в_группу_напрямую_раньше_остальных() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    services
        .alerts()
        .adopt_chat(-100_500, Some("Админы".into()), false)
        .await
        .unwrap();
    let dead = Arc::new(TelegramApi::new("http://127.0.0.1:9", TOKEN, None));
    let keeper = Keeper::new(
        services.clone(),
        dead,
        Duration::from_millis(10),
        Duration::from_millis(10),
    )
    .with_direct(Some(ctx.api.clone()));
    keeper.step(true).await.unwrap();
    open(&services, 7_402, "Не открывается кабинет").await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.audit()
            .record(&sn_services::Actor::System.audit(
                sn_services::egress::DOWN_ACTION,
                "settings",
                None,
                serde_json::json!({
                    "proxy": "socks5h://203.0.113.5:1080",
                    "target": "api.telegram.org",
                    "problem": "Прокси socks5h://203.0.113.5:1080 не отвечает",
                    "routes": "Telegram",
                }),
            ))
            .await
            .unwrap();
    }
    assert!(keeper.step(true).await.is_err());
    let delivered: Vec<String> = sent(&server)
        .await
        .into_iter()
        .filter(|b| b["chat_id"] == -100_500)
        .filter_map(|b| b["text"].as_str().map(str::to_string))
        .collect();
    assert_eq!(delivered.len(), 1, "{delivered:?}");
    assert!(delivered[0].contains("Прокси не отвечает"));
    let pending = services.alerts().pending().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, sn_domain::alerts::AlertKind::Support);
    db.cleanup().await;
}

async fn bound(services: &Services, ctx: &BotCtx) -> Keeper {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::BOT_USERNAME, &"stealth_test_bot", None)
            .await
            .unwrap();
    }
    let link = services.alerts().link().await.unwrap().link;
    let start = link.split("startgroup=").nth(1).unwrap();
    let (start, rights) = start.split_once('&').unwrap();
    assert_eq!(rights, "admin=manage_topics");
    handle_update(
        ctx,
        group_update(1, -100_500, &format!("/start@stealth_test_bot {start}")),
    )
    .await;
    Keeper::new(
        services.clone(),
        ctx.api.clone(),
        Duration::from_millis(10),
        Duration::from_millis(10),
    )
    .with_group_limit(1_000, Duration::from_secs(60))
}

async fn texts(server: &MockServer) -> Vec<(Option<i64>, String)> {
    sent(server)
        .await
        .into_iter()
        .filter_map(|b| {
            Some((
                b["message_thread_id"].as_i64(),
                b["text"].as_str()?.to_string(),
            ))
        })
        .collect()
}

#[tokio::test]
async fn без_права_на_темы_причина_видна_в_группе_и_в_админке() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let keeper = bound(&services, &ctx).await;
    assert!(
        texts(&server)
            .await
            .last()
            .unwrap()
            .1
            .contains("Управление темами")
    );
    Mock::given(method("POST"))
        .and(path_regex(r"/getChat$"))
        .respond_with(ok(serde_json::json!({
            "id": -100_500, "type": "supergroup", "title": "Админы", "is_forum": true
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/createForumTopic$"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400,
            "description": "Bad Request: not enough rights to create a topic"
        })))
        .with_priority(5)
        .mount(&server)
        .await;
    keeper.step(true).await.unwrap();
    assert_eq!(services.alerts().view().await.unwrap().topics_problem, None);

    open(&services, 7_421, "Не подключается iPhone").await;
    keeper.step(true).await.unwrap();
    let all = texts(&server).await;
    let count = |needle: &str, all: &[(Option<i64>, String)]| {
        all.iter().filter(|(_, t)| t.contains(needle)).count()
    };
    assert_eq!(count("Не подключается iPhone", &all), 1);
    assert_eq!(count("не раскладываются по темам", &all), 1);
    assert!(all.iter().all(|(thread, _)| thread.is_none()));
    let problem = services
        .alerts()
        .view()
        .await
        .unwrap()
        .topics_problem
        .unwrap();
    assert!(problem.rights);
    assert!(problem.reason.contains("not enough rights"));

    open(&services, 7_422, "Медленно работает ночью").await;
    keeper.step(true).await.unwrap();
    let all = texts(&server).await;
    assert_eq!(count("Медленно работает ночью", &all), 1);
    assert_eq!(count("не раскладываются по темам", &all), 1);

    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    let checks: Vec<(Option<i64>, String)> = texts(&server)
        .await
        .into_iter()
        .filter(|(_, t)| t.contains("Проверка уведомлений"))
        .collect();
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0].0, None);
    assert!(checks[0].1.contains("обращения в поддержку"));
    assert!(checks[0].1.contains("новые оплаты"));
    assert!(checks[0].1.contains("Темы не создались"));
    assert!(checks[0].1.contains("Управление темами"));

    Mock::given(method("POST"))
        .and(path_regex(r"/createForumTopic$"))
        .respond_with(ok(serde_json::json!({
            "message_thread_id": 77, "name": "Поддержка", "icon_color": 7_322_096
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    let fixed: Vec<(Option<i64>, String)> = texts(&server)
        .await
        .into_iter()
        .filter(|(_, t)| t.contains("Проверка уведомлений"))
        .skip(1)
        .collect();
    assert_eq!(fixed.len(), 13);
    assert!(fixed.iter().all(|(thread, _)| *thread == Some(77)));
    assert_eq!(services.alerts().view().await.unwrap().topics_problem, None);
    db.cleanup().await;
}

#[tokio::test]
async fn другая_причина_отказа_показывается_как_есть_и_пропадает_с_группой() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let keeper = bound(&services, &ctx).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/createForumTopic$"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: the chat is not a forum <b>"
        })))
        .mount(&server)
        .await;
    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    let problem = services
        .alerts()
        .view()
        .await
        .unwrap()
        .topics_problem
        .unwrap();
    assert!(!problem.rights);
    assert_eq!(problem.reason, "Bad Request: the chat is not a forum <b>");
    let last = texts(&server).await.last().cloned().unwrap();
    assert!(last.1.contains("the chat is not a forum &lt;b&gt;"));
    services.alerts().drop_chat(-100_500).await.unwrap();
    assert_eq!(services.alerts().topics_problem().await.unwrap(), None);
    db.cleanup().await;
}

#[test]
fn болтовня_в_группе_не_доходит_до_защиты_от_флуда() {
    let chatter = |text: &str| crate::group_chatter(&group_update(1, -100_500, text));
    for text in ["привет", "/help", "/language", "", "/starting"] {
        assert!(chatter(text), "{text}");
    }
    assert!(!chatter("/start@stealth_test_bot alerts_0123"));
    assert!(!chatter("/start alerts_0123"));
    assert!(!crate::group_chatter(&text_update(2, 9_002, "привет")));
    assert!(!crate::group_chatter(&callback_update(3, 9_002, "buy")));
}

struct Topics {
    calls: std::sync::atomic::AtomicUsize,
    flood_at: Option<usize>,
}

impl wiremock::Respond for Topics {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if Some(call) == self.flood_at {
            return ResponseTemplate::new(429).set_body_json(serde_json::json!({
                "ok": false, "error_code": 429, "description": "Too Many Requests: retry after 1",
                "parameters": {"retry_after": 1}
            }));
        }
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
        ok(serde_json::json!({
            "message_thread_id": 300 + i64::try_from(call).unwrap_or_default(),
            "name": body["name"],
            "icon_color": 7_322_096
        }))
    }
}

async fn topics_api(server: &MockServer, flood_at: Option<usize>) {
    Mock::given(method("POST"))
        .and(path_regex(r"/createForumTopic$"))
        .respond_with(Topics {
            calls: std::sync::atomic::AtomicUsize::new(0),
            flood_at,
        })
        .with_priority(2)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/getChat$"))
        .respond_with(ok(serde_json::json!({
            "id": -100_500, "type": "supergroup", "title": "Админы", "is_forum": true
        })))
        .with_priority(1)
        .mount(server)
        .await;
}

async fn requests(server: &MockServer, name: &str) -> Vec<serde_json::Value> {
    let tail = format!("/{name}");
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with(&tail))
        .filter_map(|r| serde_json::from_slice(&r.body).ok())
        .collect()
}

async fn checks(server: &MockServer) -> Vec<(Option<i64>, String)> {
    texts(server)
        .await
        .into_iter()
        .filter(|(_, t)| t.contains("Проверка уведомлений"))
        .collect()
}

#[tokio::test]
async fn темы_досоздаются_после_паузы_telegram_без_дублей() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, Some(3)).await;
    let keeper = bound(&services, &ctx).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.bot_state()
            .set(
                "alerts.topics_problem",
                &serde_json::json!({"rights": false, "reason": "Too Many Requests: retry after 39"}),
            )
            .await
            .unwrap();
    }
    assert_eq!(services.alerts().view().await.unwrap().topics_problem, None);
    keeper.step(true).await.unwrap();

    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    assert_eq!(checks(&server).await.len(), 3);
    let view = services.alerts().view().await.unwrap();
    assert_eq!(view.topics_problem, None);
    let pending = view.topics_pending.unwrap();
    assert_eq!(pending.topics, 10);
    assert!(pending.wait_secs.is_some());

    open(&services, 7_431, "Не приходит ссылка").await;
    services.alerts().request_test().await.unwrap();
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "createForumTopic").await.len(), 4);
    assert_eq!(checks(&server).await.len(), 3);
    assert!(
        texts(&server)
            .await
            .iter()
            .all(|(_, t)| !t.contains("Не приходит ссылка"))
    );
    assert_eq!(services.alerts().pending().await.unwrap().len(), 1);

    tokio::time::sleep(Duration::from_millis(2_200)).await;
    keeper.step(true).await.unwrap();
    let created = requests(&server, "createForumTopic").await;
    assert_eq!(created.len(), 14);
    let names: std::collections::BTreeSet<String> = created
        .iter()
        .filter_map(|b| b["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(names.len(), 13);
    let topics = services.alerts().topics().await.unwrap();
    assert_eq!(topics.len(), 13);
    let all = checks(&server).await;
    assert_eq!(all.len(), 16, "{all:?}");
    for id in topics.values() {
        assert!(all.iter().any(|(thread, _)| *thread == Some(*id)));
    }
    let support = topics["Поддержка"];
    assert!(
        texts(&server)
            .await
            .iter()
            .any(|(thread, t)| *thread == Some(support) && t.contains("Не приходит ссылка"))
    );
    assert!(services.alerts().pending().await.unwrap().is_empty());
    let view = services.alerts().view().await.unwrap();
    assert_eq!(view.topics_pending, None);
    assert_eq!(view.topics_problem, None);
    assert!(
        texts(&server)
            .await
            .iter()
            .all(|(_, t)| !t.contains("Темы не создались"))
    );
    db.cleanup().await;
}

#[tokio::test]
async fn темы_получают_иконки_и_старые_тоже() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, None).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/getForumTopicIconStickers$"))
        .respond_with(ok(serde_json::json!([
            {"emoji": "💬", "custom_emoji_id": "icon-support", "type": "custom_emoji"},
            {"emoji": "💰", "custom_emoji_id": "icon-sales", "type": "custom_emoji"},
            {"emoji": "⭐️", "custom_emoji_id": "icon-stars", "type": "custom_emoji"},
            {"emoji": "🛒", "custom_emoji_id": "icon-orders", "type": "custom_emoji"}
        ])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/editForumTopic$"))
        .and(body_partial_json(serde_json::json!({"message_thread_id": 42})))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: not enough rights to edit the topic"
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/editForumTopic$"))
        .respond_with(ok(serde_json::json!(true)))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/createForumTopic$"))
        .and(body_partial_json(
            serde_json::json!({"icon_custom_emoji_id": "icon-stars"}),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: ICON_EMOJI_INVALID"
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    let keeper = bound(&services, &ctx).await;
    for (name, id) in [("Поддержка", 41), ("Оплаты", 42), ("Ноды", 43)] {
        services.alerts().remember_topic(name, id).await.unwrap();
    }
    keeper.step(true).await.unwrap();
    let edits = requests(&server, "editForumTopic").await;
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert!(
        edits
            .iter()
            .any(|b| b["message_thread_id"] == 41 && b["icon_custom_emoji_id"] == "icon-support")
    );
    assert!(
        edits
            .iter()
            .any(|b| b["message_thread_id"] == 42 && b["icon_custom_emoji_id"] == "icon-sales")
    );
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "editForumTopic").await.len(), 2);
    let icons = services.alerts().topic_icons().await.unwrap();
    assert_eq!(
        icons.get("Поддержка").map(String::as_str),
        Some("icon-support")
    );
    assert_eq!(icons.get("Оплаты").map(String::as_str), Some("icon-sales"));

    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    let created = requests(&server, "createForumTopic").await;
    let named = |name: &str| -> Vec<serde_json::Value> {
        created
            .iter()
            .filter(|b| b["name"] == name)
            .cloned()
            .collect()
    };
    assert_eq!(named("Заказы")[0]["icon_custom_emoji_id"], "icon-orders");
    assert!(named("Бот")[0].get("icon_custom_emoji_id").is_none());
    let stars = named("Звёзды");
    assert_eq!(stars.len(), 2);
    assert_eq!(stars[0]["icon_custom_emoji_id"], "icon-stars");
    assert!(stars[1].get("icon_custom_emoji_id").is_none());
    assert!(
        services
            .alerts()
            .topics()
            .await
            .unwrap()
            .contains_key("Звёзды")
    );
    assert_eq!(checks(&server).await.len(), 13);
    assert_eq!(services.alerts().view().await.unwrap().topics_problem, None);
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "editForumTopic").await.len(), 2);
    assert_eq!(
        requests(&server, "getForumTopicIconStickers").await.len(),
        1
    );
    db.cleanup().await;
}

#[tokio::test]
async fn проверка_идёт_в_пределах_лимита_группы() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, None).await;
    let keeper = bound(&services, &ctx)
        .await
        .with_group_limit(10, Duration::from_secs(2));
    services.alerts().request_test().await.unwrap();
    keeper.step(false).await.unwrap();
    assert_eq!(checks(&server).await.len(), 5);
    assert_eq!(requests(&server, "createForumTopic").await.len(), 5);
    let pending = services
        .alerts()
        .view()
        .await
        .unwrap()
        .topics_pending
        .unwrap();
    assert_eq!(pending.topics, 8);
    assert_eq!(pending.checks, 8);
    assert_eq!(pending.wait_secs, None);
    for _ in 0..4 {
        if services
            .alerts()
            .view()
            .await
            .unwrap()
            .topics_pending
            .is_none()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2_100)).await;
        keeper.step(false).await.unwrap();
    }
    assert_eq!(checks(&server).await.len(), 13);
    assert_eq!(requests(&server, "createForumTopic").await.len(), 13);
    assert_eq!(services.alerts().view().await.unwrap().topics_pending, None);
    db.cleanup().await;
}

#[tokio::test]
async fn после_переподключения_той_же_группы_темы_не_дублируются() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, None).await;
    let keeper = bound(&services, &ctx).await;
    keeper.step(true).await.unwrap();
    open(&services, 7_441, "Не подключается роутер").await;
    keeper.step(true).await.unwrap();
    let before = services.alerts().topics().await.unwrap();
    assert_eq!(before.len(), 1);
    services.alerts().drop_chat(-100_500).await.unwrap();
    assert!(services.alerts().topics().await.unwrap().is_empty());

    let link = services.alerts().link().await.unwrap();
    handle_update(
        &ctx,
        group_update(
            5,
            -100_500,
            &format!("/start@stealth_test_bot {}", start_of(&link.link)),
        ),
    )
    .await;
    assert_eq!(services.alerts().topics().await.unwrap(), before);
    open(&services, 7_442, "Медленно работает вечером").await;
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "createForumTopic").await.len(), 1);
    let support = before["Поддержка"];
    assert!(
        texts(&server)
            .await
            .iter()
            .any(|(thread, t)| *thread == Some(support) && t.contains("Медленно работает вечером"))
    );

    services.alerts().drop_chat(-100_500).await.unwrap();
    let link = services.alerts().link().await.unwrap();
    handle_update(
        &ctx,
        group_update(
            6,
            -100_777,
            &format!("/start@stealth_test_bot {}", start_of(&link.link)),
        ),
    )
    .await;
    assert_eq!(
        services.alerts().config().await.unwrap().chat_id,
        Some(-100_777)
    );
    assert!(services.alerts().topics().await.unwrap().is_empty());
    db.cleanup().await;
}

async fn close_topic(server: &MockServer, thread: i64, times: u64) {
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .and(body_partial_json(
            serde_json::json!({ "message_thread_id": thread }),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: TOPIC_CLOSED"
        })))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(server)
        .await;
}

async fn rename_topics(services: &Services, routes: &[(sn_domain::alerts::AlertKind, bool, &str)]) {
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-тем-уведомлений")
        .await
        .unwrap()
        .0;
    services
        .alerts()
        .update(
            &sn_services::alerts::AlertsUpdate {
                routes: routes
                    .iter()
                    .map(|(kind, on, topic)| sn_services::alerts::RouteInput {
                        kind: *kind,
                        on: *on,
                        topic: Some((*topic).into()),
                    })
                    .collect(),
            },
            admin,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn закрытую_тему_бот_открывает_а_не_создаёт_рядом_новую() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, None).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/reopenForumTopic$"))
        .respond_with(ok(serde_json::json!(true)))
        .mount(&server)
        .await;
    let keeper = bound(&services, &ctx).await;
    keeper.step(true).await.unwrap();
    open(&services, 7_451, "Не приходит код").await;
    keeper.step(true).await.unwrap();
    let support = services.alerts().topics().await.unwrap()["Поддержка"];

    close_topic(&server, support, 1).await;
    open(&services, 7_452, "Слетела подписка").await;
    keeper.step(true).await.unwrap();
    let reopened = requests(&server, "reopenForumTopic").await;
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0]["message_thread_id"], support);
    assert_eq!(requests(&server, "createForumTopic").await.len(), 1);
    let tries: Vec<(Option<i64>, String)> = texts(&server)
        .await
        .into_iter()
        .filter(|(_, t)| t.contains("Слетела подписка"))
        .collect();
    assert_eq!(tries.len(), 2, "{tries:?}");
    assert!(tries.iter().all(|(thread, _)| *thread == Some(support)));
    assert_eq!(services.alerts().view().await.unwrap().topics_problem, None);

    Mock::given(method("POST"))
        .and(path_regex(r"/reopenForumTopic$"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400,
            "description": "Bad Request: not enough rights to manage topics"
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    close_topic(&server, support, 1).await;
    open(&services, 7_453, "Не открывается кабинет").await;
    keeper.step(true).await.unwrap();
    let all = texts(&server).await;
    let tries: Vec<&(Option<i64>, String)> = all
        .iter()
        .filter(|(_, t)| t.contains("Не открывается кабинет"))
        .collect();
    assert_eq!(tries.len(), 2, "{tries:?}");
    assert_eq!(tries[1].0, None);
    let told: Vec<&(Option<i64>, String)> = all
        .iter()
        .filter(|(_, t)| t.contains("Тема «Поддержка» закрыта"))
        .collect();
    assert_eq!(told.len(), 1, "{all:?}");
    assert_eq!(told[0].0, None);
    assert!(told[0].1.contains("Управление темами"));
    let problem = services
        .alerts()
        .view()
        .await
        .unwrap()
        .topics_problem
        .unwrap();
    assert_eq!(problem.closed.as_deref(), Some("Поддержка"));
    assert!(problem.rights);
    assert_eq!(requests(&server, "createForumTopic").await.len(), 1);

    open(&services, 7_454, "Всё снова работает").await;
    keeper.step(true).await.unwrap();
    assert!(
        texts(&server)
            .await
            .iter()
            .any(|(thread, t)| *thread == Some(support) && t.contains("Всё снова работает"))
    );
    assert_eq!(services.alerts().view().await.unwrap().topics_problem, None);
    assert_eq!(requests(&server, "createForumTopic").await.len(), 1);
    db.cleanup().await;
}

#[tokio::test]
async fn переименованная_в_панели_тема_меняет_название_а_не_создаётся_заново() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, None).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/editForumTopic$"))
        .respond_with(ok(serde_json::json!(true)))
        .mount(&server)
        .await;
    let keeper = bound(&services, &ctx).await;
    keeper.step(true).await.unwrap();
    open(&services, 7_461, "Не работает на телевизоре").await;
    keeper.step(true).await.unwrap();
    let alerts = services.alerts();
    let support = alerts.topics().await.unwrap()["Поддержка"];
    alerts
        .remember_icon("Поддержка", "icon-support")
        .await
        .unwrap();

    rename_topics(
        &services,
        &[(sn_domain::alerts::AlertKind::Support, true, "Обращения")],
    )
    .await;
    let topics = alerts.topics().await.unwrap();
    assert_eq!(topics.get("Обращения"), Some(&support));
    assert!(!topics.contains_key("Поддержка"));
    assert_eq!(
        alerts
            .topic_icons()
            .await
            .unwrap()
            .get("Обращения")
            .map(String::as_str),
        Some("icon-support")
    );

    keeper.step(true).await.unwrap();
    let renames: Vec<serde_json::Value> = requests(&server, "editForumTopic")
        .await
        .into_iter()
        .filter(|b| b.get("name").is_some())
        .collect();
    assert_eq!(renames.len(), 1, "{renames:?}");
    assert_eq!(renames[0]["message_thread_id"], support);
    assert_eq!(renames[0]["name"], "Обращения");
    assert!(renames[0].get("icon_custom_emoji_id").is_none());
    assert!(alerts.topic_renames().await.unwrap().is_empty());

    open(&services, 7_462, "Пропал интернет").await;
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "createForumTopic").await.len(), 1);
    assert!(
        texts(&server)
            .await
            .iter()
            .any(|(thread, t)| *thread == Some(support) && t.contains("Пропал интернет"))
    );
    assert_eq!(
        requests(&server, "editForumTopic")
            .await
            .iter()
            .filter(|b| b.get("name").is_some())
            .count(),
        1
    );
    db.cleanup().await;
}

#[tokio::test]
async fn открытие_и_переименование_тем_ждут_паузу_и_лимит_telegram() {
    use sn_domain::alerts::AlertKind;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    topics_api(&server, None).await;
    for name in ["editForumTopic", "reopenForumTopic"] {
        Mock::given(method("POST"))
            .and(path_regex(format!("/{name}$")))
            .respond_with(ok(serde_json::json!(true)))
            .mount(&server)
            .await;
    }
    let keeper = bound(&services, &ctx)
        .await
        .with_group_limit(4, Duration::from_secs(2));
    let alerts = services.alerts();
    let old = [
        ("Поддержка", 41),
        ("Заказы", 42),
        ("Звёзды", 43),
        ("Возвраты", 44),
        ("Выводы", 45),
    ];
    for (name, thread) in old {
        alerts.remember_topic(name, thread).await.unwrap();
    }
    rename_topics(
        &services,
        &[
            (AlertKind::Support, true, "Обращения"),
            (AlertKind::Orders, true, "Ручные заказы"),
            (AlertKind::Stars, true, "Оплаты звёздами"),
            (AlertKind::Refunds, true, "Возвраты денег"),
            (AlertKind::Withdrawals, true, "Вывод денег"),
            (AlertKind::Clients, false, "Клиенты"),
        ],
    )
    .await;
    let edits = || async {
        requests(&server, "editForumTopic")
            .await
            .into_iter()
            .filter(|b| b.get("name").is_some())
            .count()
    };

    alerts.topics_wait(1).await.unwrap();
    keeper.step(true).await.unwrap();
    assert_eq!(edits().await, 0);

    tokio::time::sleep(Duration::from_millis(2_200)).await;
    keeper.step(true).await.unwrap();
    assert_eq!(edits().await, 4);
    assert_eq!(alerts.topic_renames().await.unwrap().len(), 1);

    close_topic(&server, 41, 2).await;
    open(&services, 7_471, "Не грузится приложение").await;
    keeper.step(true).await.unwrap();
    assert!(requests(&server, "reopenForumTopic").await.is_empty());
    assert_eq!(alerts.pending().await.unwrap().len(), 1);

    tokio::time::sleep(Duration::from_millis(2_100)).await;
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "reopenForumTopic").await.len(), 1);
    assert!(alerts.pending().await.unwrap().is_empty());
    assert_eq!(edits().await, 5);
    assert!(alerts.topic_renames().await.unwrap().is_empty());

    tokio::time::sleep(Duration::from_millis(2_100)).await;
    close_topic(&server, 41, 1).await;
    alerts.topics_wait(1).await.unwrap();
    open(&services, 7_472, "Снова не грузится").await;
    keeper.step(true).await.unwrap();
    assert_eq!(requests(&server, "reopenForumTopic").await.len(), 1);
    assert_eq!(alerts.pending().await.unwrap().len(), 1);

    tokio::time::sleep(Duration::from_millis(2_200)).await;
    keeper.step(true).await.unwrap();
    assert!(alerts.pending().await.unwrap().is_empty());
    assert!(
        texts(&server)
            .await
            .iter()
            .any(|(thread, t)| *thread == Some(41) && t.contains("Снова не грузится"))
    );
    assert_eq!(requests(&server, "createForumTopic").await.len(), 0);
    db.cleanup().await;
}
