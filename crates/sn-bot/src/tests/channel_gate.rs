use super::*;
use crate::channel::CHECK;
use serde_json::{Value, json};
use sn_domain::channel::ChannelMode;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_services::channel::ChannelUpdate;
use sn_services::settings::BotUpdate;
use std::collections::HashMap;
use std::sync::Mutex;
use wiremock::{Request, Respond};

const CHAT: i64 = -1_001_234_567_890;
const BOT_ID: i64 = 123_456;
const GATE: &str = "подпишитесь на наш канал «Новости сервиса»";
const SUGGEST: &str = "Подпишитесь на наш канал «Новости сервиса»: там новости сервиса и акции.";
const NOT_YET: &str =
    "Подписка пока не видна. Подпишитесь на канал и нажмите «Проверить подписку» ещё раз.";
const MENU: &str = "Подписки пока нет";

#[derive(Clone, Default)]
struct Members(Arc<Mutex<HashMap<i64, Value>>>);

impl Members {
    fn status(&self, user: i64, status: &str) {
        self.answer(
            user,
            json!({ "ok": true, "result": { "status": status, "user": user_json(user) } }),
        );
    }

    fn restricted(&self, user: i64, is_member: bool) {
        self.answer(
            user,
            json!({ "ok": true, "result": {
                "status": "restricted", "is_member": is_member, "user": user_json(user)
            } }),
        );
    }

    fn fail(&self, user: i64, description: &str) {
        self.answer(
            user,
            json!({ "ok": false, "error_code": 400, "description": description }),
        );
    }

    fn answer(&self, user: i64, answer: Value) {
        self.0.lock().unwrap().insert(user, answer);
    }
}

fn user_json(id: i64) -> Value {
    json!({ "id": id, "is_bot": id == BOT_ID, "first_name": "Алексей" })
}

impl Respond for Members {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let user = body["user_id"].as_i64().unwrap_or_default();
        let answer = self.0.lock().unwrap().get(&user).cloned().unwrap_or_else(
            || json!({ "ok": true, "result": { "status": "left", "user": user_json(user) } }),
        );
        let status = answer["error_code"]
            .as_u64()
            .and_then(|code| u16::try_from(code).ok())
            .unwrap_or(200);
        ResponseTemplate::new(status).set_body_json(answer)
    }
}

async fn channel_setup() -> Option<(TestDb, Services, MockServer, BotCtx, Members, AdminId)> {
    let db = test_store().await?;
    let server = telegram().await;
    let members = Members::default();
    members.status(BOT_ID, "administrator");
    Mock::given(method("POST"))
        .and(path_regex(r"/getChat$"))
        .respond_with(ok(json!({
            "id": CHAT, "type": "channel", "title": "Новости сервиса", "username": "service_news"
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/getChatMember$"))
        .respond_with(members.clone())
        .mount(&server)
        .await;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::with_telegram_api(&server.uri())),
        modules: Arc::new(ModuleRegistry::new(catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(SystemClock),
        env: EnvFallbacks {
            bot_token: Some(TOKEN.into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-канала")
        .await
        .unwrap()
        .0;
    let ctx = BotCtx {
        services: services.clone(),
        api: Arc::new(TelegramApi::new(&server.uri(), TOKEN, None)),
        username: Some("stealth_test_bot".into()),
    };
    Some((db, services, server, ctx, members, admin))
}

async fn channel(services: &Services, admin: AdminId, mode: ChannelMode) {
    channel_bonus(services, admin, mode, None).await;
}

async fn channel_bonus(services: &Services, admin: AdminId, mode: ChannelMode, bonus: Option<i64>) {
    let update = BotUpdate {
        channel: Some(ChannelUpdate {
            mode,
            chat: Some("@service_news".into()),
            link: None,
            remind_days: Some(7),
            bonus_minor: bonus,
        }),
        ..BotUpdate::default()
    };
    let view = services
        .settings_ops()
        .update_bot(&update, admin)
        .await
        .unwrap();
    assert_eq!(view.channel.mode, mode);
    assert_eq!(view.channel.title.as_deref(), Some("Новости сервиса"));
}

async fn links(server: &MockServer) -> Vec<(String, String)> {
    sent(server)
        .await
        .last()
        .and_then(|b| b["reply_markup"]["inline_keyboard"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .flat_map(|row| row.as_array().cloned().unwrap_or_default())
        .filter_map(|b| {
            Some((
                b["text"].as_str()?.to_string(),
                b["url"].as_str()?.to_string(),
            ))
        })
        .collect()
}

fn link(text: &str, url: &str) -> (String, String) {
    (text.to_string(), url.to_string())
}

async fn alerts(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with("/answerCallbackQuery"))
        .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .filter(|b| b["show_alert"] == true)
        .filter_map(|b| b["text"].as_str().map(str::to_string))
        .collect()
}

async fn asked(server: &MockServer, user: i64) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with("/getChatMember"))
        .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .filter(|b| b["user_id"] == user)
        .count()
}

async fn customer(db: &TestDb, client: ClientId) {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query("INSERT INTO subscriptions (client_id, kind) VALUES ($1, 'manual')")
        .bind(client.0)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn tickets(db: &TestDb, client: ClientId) -> i64 {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT count(*) FROM ticket_messages m JOIN tickets t ON t.id = m.ticket_id \
         WHERE t.client_id = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn требование_закрывает_бота_до_подписки_и_помнит_параметр_старта() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Gifts, true, None)
        .await
        .unwrap();
    channel(&services, admin, ChannelMode::Require).await;
    let (referrer, _) = services
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id: 700,
                username: None,
                first_name: Some("Ксения".into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
            RegistrationSource::Bot,
            None,
        )
        .await
        .unwrap();
    let code = {
        let mut conn = db.store.conn().await.unwrap();
        referral::ensure_code(&mut conn, referrer.id).await.unwrap()
    };
    let param = format!("ref_{code}__gift_ABCD-EFGH-JKMN__s_tiktok");
    handle_update(&ctx, text_update(1, 801, &format!("/start {param}"))).await;
    let text = last_text(&server).await;
    assert!(text.contains(GATE), "{text}");
    assert_eq!(
        links(&server).await,
        vec![link("Подписаться на канал", "https://t.me/service_news")]
    );
    assert_eq!(
        last_labels(&server).await,
        vec!["Подписаться на канал", "Проверить подписку", "Поддержка"]
    );
    assert_eq!(
        last_buttons(&server).await,
        vec![CHECK.to_string(), "sup".to_string()]
    );
    let client = client_of(&services, 801)
        .await
        .expect("клиент записан ещё до подписки");
    services.events().dispatch_pending(50).await.unwrap();
    {
        let mut conn = db.store.conn().await.unwrap();
        let origin = utm::for_client(&mut conn, client.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(origin.utm.source.as_deref(), Some("tiktok"));
    }
    let overview = referral::overview(&services.module_context(), referrer.id)
        .await
        .unwrap();
    assert_eq!(overview.invited, 1);
    assert_eq!(
        Session::load(&services, 801).await.unwrap().pending_start,
        Some(param.clone())
    );

    handle_update(&ctx, callback_update(2, 801, CHECK)).await;
    assert_eq!(alerts(&server).await, vec![NOT_YET.to_string()]);
    handle_update(&ctx, text_update(3, 801, "/menu")).await;
    assert!(last_text(&server).await.contains(GATE));
    handle_update(&ctx, text_update(4, 801, "просто текст")).await;
    assert!(last_text(&server).await.contains(GATE));
    assert_eq!(
        asked(&server, 801).await,
        2,
        "кнопка проверки спрашивает Telegram заново, остальное берёт отказ из памяти"
    );
    handle_update(&ctx, callback_update(5, 801, "sup")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Опишите вопрос одним сообщением")
    );
    handle_update(&ctx, text_update(6, 801, "/start support")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Опишите вопрос одним сообщением")
    );
    assert_eq!(
        Session::load(&services, 801).await.unwrap().pending_start,
        Some(param.clone()),
        "параметр старта не теряется на других экранах и в поддержке"
    );

    members.status(801, "member");
    handle_update(&ctx, callback_update(7, 801, CHECK)).await;
    assert_eq!(alerts(&server).await.len(), 1);
    let text = last_text(&server).await;
    assert!(text.contains("Подарка с таким кодом нет"), "{text}");
    assert_eq!(
        Session::load(&services, 801).await.unwrap().pending_start,
        None
    );
    let checked = asked(&server, 801).await;
    handle_update(&ctx, text_update(8, 801, "/start")).await;
    assert!(last_text(&server).await.contains(MENU));
    assert_eq!(
        asked(&server, 801).await,
        checked,
        "подписка запомнена на часы"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn после_подписки_обычный_старт_открывает_отложенную_ссылку() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Gifts, true, None)
        .await
        .unwrap();
    channel(&services, admin, ChannelMode::Require).await;
    handle_update(&ctx, text_update(1, 807, "/start gift_ABCD-EFGH-JKMN")).await;
    assert!(last_text(&server).await.contains(GATE));
    members.status(807, "member");
    handle_update(&ctx, text_update(2, 807, "/start")).await;
    assert!(
        last_text(&server).await.contains(GATE),
        "отказ помнится минуту, сразу открывает только кнопка проверки"
    );
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "UPDATE channel_members SET checked_at = checked_at - make_interval(mins => 2) \
             WHERE telegram_id = $1",
        )
        .bind(807_i64)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    handle_update(&ctx, text_update(3, 807, "/start")).await;
    let text = last_text(&server).await;
    assert!(text.contains("Подарка с таким кодом нет"), "{text}");
    handle_update(&ctx, text_update(4, 807, "/start")).await;
    assert!(last_text(&server).await.contains(MENU));
    db.cleanup().await;
}

#[tokio::test]
async fn поддержка_работает_пока_бот_закрыт() {
    let Some((db, services, server, ctx, _members, admin)) = channel_setup().await else {
        return;
    };
    channel(&services, admin, ChannelMode::Require).await;
    handle_update(&ctx, text_update(1, 802, "/start")).await;
    assert!(last_text(&server).await.contains(GATE));
    let client = client_of(&services, 802).await.unwrap();
    handle_update(&ctx, callback_update(2, 802, "sup")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Опишите вопрос одним сообщением")
    );
    handle_update(
        &ctx,
        text_update(3, 802, "Не получается подписаться на канал"),
    )
    .await;
    let text = last_text(&server).await;
    assert!(text.contains("отправлено"), "{text}");
    handle_update(&ctx, text_update(4, 802, "Канал не открывается")).await;
    let text = last_text(&server).await;
    assert!(text.contains("добавлено в обращение"), "{text}");
    assert_eq!(tickets(&db, client.id).await, 2);
    handle_update(&ctx, text_update(5, 802, "/start support")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Опишите вопрос одним сообщением")
    );
    handle_update(&ctx, callback_update(6, 802, "buy")).await;
    assert!(last_text(&server).await.contains(GATE));
    db.cleanup().await;
}

#[tokio::test]
async fn платившему_бот_открыт_и_напоминает_раз_в_период() {
    let Some((db, services, server, ctx, _members, admin)) = channel_setup().await else {
        return;
    };
    channel(&services, admin, ChannelMode::Require).await;
    handle_update(&ctx, text_update(1, 803, "/start")).await;
    assert!(last_text(&server).await.contains(GATE));
    let client = client_of(&services, 803).await.unwrap();
    customer(&db, client.id).await;
    let before = sent(&server).await.len();
    handle_update(&ctx, text_update(2, 803, "/start")).await;
    let messages = sent(&server).await;
    assert_eq!(messages.len(), before + 2, "главное меню и напоминание");
    let menu = messages[before]["text"].as_str().unwrap_or_default();
    assert!(!menu.contains(GATE), "{menu}");
    assert_eq!(messages[before + 1]["text"], SUGGEST);
    assert_eq!(
        links(&server).await,
        vec![link("Подписаться на канал", "https://t.me/service_news")]
    );
    let before = sent(&server).await.len();
    handle_update(&ctx, text_update(3, 803, "/start")).await;
    assert_eq!(
        sent(&server).await.len(),
        before + 1,
        "второй раз за неделю не напоминаем"
    );
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "UPDATE channel_reminders SET sent_at = sent_at - make_interval(days => 8) \
             WHERE telegram_id = $1",
        )
        .bind(803_i64)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    handle_update(&ctx, text_update(4, 803, "/start")).await;
    assert_eq!(last_text(&server).await, SUGGEST);
    handle_update(&ctx, callback_update(5, 803, "subs")).await;
    assert!(!last_text(&server).await.contains(GATE));
    db.cleanup().await;
}

#[tokio::test]
async fn совет_не_закрывает_бота_и_напоминает_новому_сразу() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    channel(&services, admin, ChannelMode::Suggest).await;
    handle_update(&ctx, text_update(1, 804, "/start")).await;
    let messages = sent(&server).await;
    let count = messages.len();
    assert!(
        messages[count - 2]["text"]
            .as_str()
            .unwrap_or_default()
            .contains(MENU)
    );
    assert_eq!(messages[count - 1]["text"], SUGGEST);
    handle_update(&ctx, callback_update(2, 804, CHECK)).await;
    assert!(alerts(&server).await.is_empty());
    assert!(last_text(&server).await.contains(MENU));

    members.restricted(805, true);
    handle_update(&ctx, text_update(3, 805, "/start")).await;
    assert!(last_text(&server).await.contains(MENU));
    handle_update(&ctx, text_update(4, 805, "/start")).await;
    assert!(last_text(&server).await.contains(MENU));
    assert_eq!(asked(&server, 805).await, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn без_прав_в_канале_бот_пропускает_всех_и_показывает_причину() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    channel(&services, admin, ChannelMode::Require).await;
    let inaccessible = "Bad Request: member list is inaccessible";
    members.fail(806, inaccessible);
    members.fail(BOT_ID, inaccessible);
    let before = sent(&server).await.len();
    handle_update(&ctx, text_update(1, 806, "/start")).await;
    assert_eq!(sent(&server).await.len(), before + 1, "без напоминания");
    assert!(last_text(&server).await.contains(MENU));
    let problem = services
        .channel()
        .problem()
        .await
        .unwrap()
        .expect("причина записана");
    assert_eq!(problem.chat_id, CHAT);
    assert_eq!(
        problem.reason,
        "бот не администратор канала: добавьте его в администраторы"
    );
    let view = services.settings_ops().check_channel(admin).await.unwrap();
    assert_eq!(view.channel.problem, Some(problem));

    members.status(BOT_ID, "administrator");
    members.status(806, "kicked");
    let view = services.settings_ops().check_channel(admin).await.unwrap();
    assert_eq!(view.channel.problem, None);
    handle_update(&ctx, text_update(2, 806, "/start")).await;
    assert!(last_text(&server).await.contains(GATE));
    db.cleanup().await;
}

const REWARD: i64 = 5_000;

async fn rubles(services: &Services) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(sn_domain::settings::keys::CURRENCY, &json!("RUB"), None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

fn reward() -> String {
    sn_domain::format::money_exact(sn_domain::money::Money::new(
        REWARD,
        sn_domain::money::Currency::Rub,
    ))
}

async fn rewards(db: &TestDb, client: ClientId) -> Vec<(i64, String)> {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT delta_minor, idempotency_key FROM balance_entries \
         WHERE client_id = $1 AND kind = 'channel_bonus' ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn бонус_из_напоминания_начисляется_по_кнопке_один_раз() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    rubles(&services).await;
    channel_bonus(&services, admin, ChannelMode::Suggest, Some(REWARD)).await;
    handle_update(&ctx, text_update(1, 811, "/start")).await;
    let text = last_text(&server).await;
    assert_eq!(
        text,
        format!(
            "{SUGGEST}\n\nЗа подписку начислим <b>{}</b> на баланс — подпишитесь и нажмите «Получить {}».",
            reward(),
            reward()
        )
    );
    assert_eq!(
        last_labels(&server).await,
        vec![
            "Подписаться на канал".to_string(),
            format!("Получить {}", reward())
        ]
    );
    assert_eq!(last_buttons(&server).await, vec![crate::channel::BONUS]);
    let client = client_of(&services, 811).await.unwrap();

    handle_update(&ctx, callback_update(2, 811, crate::channel::BONUS)).await;
    assert_eq!(
        alerts(&server).await,
        vec![format!(
            "Подписка пока не видна. Подпишитесь на канал и нажмите «Получить {}» ещё раз.",
            reward()
        )]
    );
    assert!(rewards(&db, client.id).await.is_empty());

    members.status(811, "member");
    handle_update(&ctx, callback_update(3, 811, crate::channel::BONUS)).await;
    assert_eq!(alerts(&server).await.len(), 1);
    assert_eq!(
        last_text(&server).await,
        format!(
            "Подписка на канал «Новости сервиса» подтверждена, на баланс начислено <b>{}</b>.",
            reward()
        )
    );
    assert_eq!(last_buttons(&server).await, vec!["bal"]);
    assert_eq!(
        rewards(&db, client.id).await,
        vec![(REWARD, format!("channel_bonus:client:{}", client.id.0))]
    );

    handle_update(&ctx, callback_update(4, 811, crate::channel::BONUS)).await;
    assert_eq!(
        alerts(&server).await.last().map(String::as_str),
        Some("Бонус за подписку уже начислен.")
    );
    handle_update(&ctx, text_update(5, 811, "/start")).await;
    assert!(last_text(&server).await.contains(MENU));
    assert_eq!(rewards(&db, client.id).await.len(), 1);
    {
        let mut conn = db.store.conn().await.unwrap();
        let jobs: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE payload ->> 'template' = 'channel_bonus'",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert_eq!(jobs, 0, "в боте сумма уже в ответе, уведомление не нужно");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn требование_с_бонусом_начисляет_после_проверки_подписки() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    rubles(&services).await;
    channel_bonus(&services, admin, ChannelMode::Require, Some(REWARD)).await;
    handle_update(&ctx, text_update(1, 812, "/start")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains(&format!(
            "«Новости сервиса». За подписку начислим <b>{}</b> на баланс.",
            reward()
        )),
        "{text}"
    );
    let client = client_of(&services, 812).await.unwrap();
    members.status(812, "member");
    let before = sent(&server).await.len();
    handle_update(&ctx, callback_update(2, 812, CHECK)).await;
    let messages = sent(&server).await;
    assert_eq!(messages.len(), before + 2, "меню и сообщение о бонусе");
    assert!(
        messages[before]["text"]
            .as_str()
            .unwrap_or_default()
            .contains(MENU)
    );
    assert_eq!(
        messages[before + 1]["text"],
        format!(
            "Подписка на канал «Новости сервиса» подтверждена, на баланс начислено <b>{}</b>.",
            reward()
        )
    );
    assert_eq!(rewards(&db, client.id).await.len(), 1);
    let before = sent(&server).await.len();
    handle_update(&ctx, text_update(3, 812, "/start")).await;
    assert_eq!(
        sent(&server).await.len(),
        before + 1,
        "второй раз бонуса нет"
    );
    assert_eq!(rewards(&db, client.id).await.len(), 1);
    db.cleanup().await;
}

#[tokio::test]
async fn подписчику_бонус_начисляется_при_старте_а_без_суммы_ничего_не_меняется() {
    let Some((db, services, server, ctx, members, admin)) = channel_setup().await else {
        return;
    };
    rubles(&services).await;
    channel(&services, admin, ChannelMode::Suggest).await;
    members.status(813, "member");
    let before = sent(&server).await.len();
    handle_update(&ctx, text_update(1, 813, "/start")).await;
    assert_eq!(
        sent(&server).await.len(),
        before + 1,
        "без суммы только меню"
    );
    let client = client_of(&services, 813).await.unwrap();
    assert!(rewards(&db, client.id).await.is_empty());

    channel_bonus(&services, admin, ChannelMode::Suggest, Some(REWARD)).await;
    handle_update(&ctx, text_update(2, 813, "/start")).await;
    assert_eq!(
        last_text(&server).await,
        format!(
            "Подписка на канал «Новости сервиса» подтверждена, на баланс начислено <b>{}</b>.",
            reward()
        )
    );
    assert_eq!(rewards(&db, client.id).await.len(), 1);

    channel_bonus(&services, admin, ChannelMode::Off, Some(REWARD)).await;
    members.status(814, "member");
    let before = sent(&server).await.len();
    handle_update(&ctx, text_update(3, 814, "/start")).await;
    assert_eq!(sent(&server).await.len(), before + 1);
    let other = client_of(&services, 814).await.unwrap();
    assert!(
        rewards(&db, other.id).await.is_empty(),
        "при выключенной подписке бонуса нет"
    );
    db.cleanup().await;
}
