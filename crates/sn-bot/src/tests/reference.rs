use super::*;
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::bot_content::{ButtonOverride, ButtonStyle};
use sn_domain::bot_layout::{Audience, LinkButton, MenuMode, Screen as LayoutScreen};
use sn_domain::client::{Languages, Locale};
use sn_domain::ids::{AdminId, RemnaUserId, SquadId};
use sn_domain::module::ModuleId;
use sn_domain::settings::{ClientAccess, SupportMode, keys};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_services::bot_content::{CONSENT_KEY, ContentUpdate, DOCUMENTS_KEY};
use sn_services::bot_layout::LayoutUpdate;
use sn_services::clock::FixedClock;
use sn_services::settings::CoreUpdate;
use sn_store::NewSubscription;
use std::collections::BTreeMap;

const REFERENCE_ENV: &str = "SN_BOT_REFERENCE";
const EXTRA: &str = "777001:EXTRA-secret-token-abcdefgh";
const SITE: &str = "https://vpn.example.com";

pub(super) fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2031, 1, 15, 12, 0, 0).unwrap()
}

pub(super) struct Bench {
    pub db: TestDb,
    pub services: Services,
    pub server: MockServer,
    pub ctx: BotCtx,
    pub admin: AdminId,
}

pub(super) async fn bench() -> Option<Bench> {
    let db = test_store().await?;
    let server = telegram().await;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::with_telegram_api(&server.uri())),
        modules: Arc::new(ModuleRegistry::new(catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(FixedClock::new(now())),
        env: EnvFallbacks {
            bot_token: Some(TOKEN.into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-эталона")
        .await
        .unwrap()
        .0;
    let ctx = BotCtx {
        services: services.clone(),
        api: Arc::new(TelegramApi::new(&server.uri(), TOKEN, None)),
        username: Some("stealth_test_bot".into()),
    };
    Some(Bench {
        db,
        services,
        server,
        ctx,
        admin,
    })
}

pub(super) fn person(id: i64, locale: &str, username: Option<&str>) -> serde_json::Value {
    let mut user = serde_json::json!({
        "id": id, "is_bot": false, "first_name": "Алексей", "language_code": locale
    });
    if let Some(name) = username {
        user["username"] = serde_json::json!(name);
    }
    user
}

pub(super) fn say(update_id: i64, from: &serde_json::Value, text: &str) -> Update {
    let chat = from["id"].as_i64().unwrap();
    serde_json::from_value(serde_json::json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id, "from": from,
            "chat": {"id": chat, "type": "private"}, "date": 1, "text": text
        }
    }))
    .unwrap()
}

pub(super) fn press(update_id: i64, from: &serde_json::Value, data: &str) -> Update {
    let chat = from["id"].as_i64().unwrap();
    serde_json::from_value(serde_json::json!({
        "update_id": update_id,
        "callback_query": {
            "id": format!("cb{update_id}"), "from": from, "data": data,
            "message": {"message_id": 55, "chat": {"id": chat, "type": "private"}, "date": 1}
        }
    }))
    .unwrap()
}

fn target(button: &serde_json::Value) -> String {
    let mut out = if let Some(data) = button["callback_data"].as_str() {
        format!("cb {data}")
    } else if let Some(url) = button["url"].as_str() {
        format!("url {url}")
    } else if let Some(url) = button["web_app"]["url"].as_str() {
        format!("app {url}")
    } else if let Some(text) = button["copy_text"]["text"].as_str() {
        format!("copy {text}")
    } else {
        format!("other {button}")
    };
    if let Some(style) = button["style"].as_str() {
        out.push_str(&format!(" · style {style}"));
    }
    if let Some(emoji) = button["icon_custom_emoji_id"].as_str() {
        out.push_str(&format!(" · emoji {emoji}"));
    }
    out
}

fn keyboard(markup: &serde_json::Value) -> Vec<String> {
    markup["inline_keyboard"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            row.as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|b| {
                    format!(
                        "[{} · {}]",
                        b["text"].as_str().unwrap_or_default(),
                        target(b)
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

const KNOWN: [&str; 7] = [
    "chat_id",
    "text",
    "reply_markup",
    "parse_mode",
    "message_id",
    "commands",
    "language_code",
];

pub(super) fn render(name: &str, body: &serde_json::Value) -> String {
    let mut out = format!("> {name}\n");
    if let Some(id) = body["message_id"].as_i64() {
        out.push_str(&format!("message: {id}\n"));
    }
    if let Some(text) = body["text"].as_str() {
        out.push_str("text:\n");
        out.push_str(text);
        out.push('\n');
    }
    let rows = keyboard(&body["reply_markup"]);
    if !rows.is_empty() {
        out.push_str("keyboard:\n");
        for row in rows {
            out.push_str(&row);
            out.push('\n');
        }
    }
    if let Some(commands) = body["commands"].as_array() {
        out.push_str(&format!(
            "language: {}\n",
            body["language_code"].as_str().unwrap_or("-")
        ));
        for command in commands {
            out.push_str(&format!(
                "/{} — {}\n",
                command["command"].as_str().unwrap_or_default(),
                command["description"].as_str().unwrap_or_default()
            ));
        }
    } else if name == "deleteMyCommands" {
        out.push_str(&format!(
            "language: {}\n",
            body["language_code"].as_str().unwrap_or("-")
        ));
    }
    let extra: BTreeMap<String, serde_json::Value> = body
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, _)| !KNOWN.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    if !extra.is_empty() {
        out.push_str(&format!("extra: {}\n", serde_json::json!(extra)));
    }
    out
}

const RECORDED: [&str; 7] = [
    "sendMessage",
    "editMessageText",
    "sendPhoto",
    "editMessageMedia",
    "deleteMessage",
    "setMyCommands",
    "deleteMyCommands",
];

pub(super) struct Tape {
    seen: usize,
    out: String,
}

impl Tape {
    pub fn new() -> Self {
        Tape {
            seen: 0,
            out: String::new(),
        }
    }

    pub async fn skip(&mut self, server: &MockServer) {
        self.seen = server.received_requests().await.unwrap_or_default().len();
    }

    pub async fn take(&mut self, server: &MockServer, services: &Services, chat: i64, label: &str) {
        let requests = server.received_requests().await.unwrap_or_default();
        let fresh: Vec<wiremock::Request> = requests[self.seen..].to_vec();
        self.seen = requests.len();
        self.out.push_str(&format!("## {label}\n"));
        for request in fresh {
            let name = request.url.path().rsplit('/').next().unwrap_or_default();
            if !RECORDED.contains(&name) {
                continue;
            }
            let body: serde_json::Value =
                serde_json::from_slice(&request.body).unwrap_or(serde_json::Value::Null);
            let to = body["chat_id"].as_i64();
            if to.is_some_and(|to| to != chat) {
                continue;
            }
            self.out.push_str(&render(name, &body));
        }
        let session = crate::session::Session::load(services, chat).await.unwrap();
        if let Some(awaiting) = session.awaiting {
            self.out
                .push_str(&format!("awaiting: {}\n", serde_json::json!(awaiting)));
        }
        self.out.push('\n');
    }

    pub async fn commands(&mut self, server: &MockServer, label: &str) {
        let requests = server.received_requests().await.unwrap_or_default();
        let fresh: Vec<wiremock::Request> = requests[self.seen..].to_vec();
        self.seen = requests.len();
        self.out.push_str(&format!("## {label}\n"));
        for request in fresh {
            let name = request.url.path().rsplit('/').next().unwrap_or_default();
            if name != "setMyCommands" && name != "deleteMyCommands" {
                continue;
            }
            let body: serde_json::Value =
                serde_json::from_slice(&request.body).unwrap_or(serde_json::Value::Null);
            let bot = request
                .url
                .path()
                .split('/')
                .find_map(|part| part.strip_prefix("bot"))
                .and_then(|token| token.split(':').next())
                .unwrap_or_default()
                .to_string();
            self.out.push_str(&format!("bot: {bot}\n"));
            self.out.push_str(&render(name, &body));
        }
        self.out.push('\n');
    }

    pub fn text(&self) -> &str {
        &self.out
    }
}

pub(super) fn check(name: &str, actual: &str) {
    let path = format!(
        "{}/src/tests/reference/{name}.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var(REFERENCE_ENV).is_ok_and(|v| v == "write") {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("нет эталона {path}: запишите его через {REFERENCE_ENV}=write"));
    assert!(
        expected == actual,
        "ответы бота разошлись с эталоном {name}\n--- эталон ---\n{expected}\n--- сейчас ---\n{actual}"
    );
}

async fn tariff(db: &TestDb) -> sn_domain::tariff::Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Обычные".into(),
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
            name: "Стандарт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: CurrencyPrices {
                    usd: Some(299),
                    rub: Some(19_900),
                },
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

pub(super) async fn subscription(
    db: &TestDb,
    tariff: &sn_domain::tariff::Tariff,
    client_id: ClientId,
    remna: i64,
    status: SubscriptionStatus,
    expire_at: DateTime<Utc>,
) -> sn_domain::ids::SubscriptionId {
    let mut conn = db.store.conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id,
            tariff_id: Some(tariff.id),
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: RemnaUserId(remna),
                username: format!("reference_{remna}"),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    conn.subscriptions()
        .apply_mirror(
            subscription.id,
            &RemnaMirror {
                status: Some(status),
                expire_at: Some(expire_at),
                devices_count: Some(1),
                hwid_limit: Some(3),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
    subscription.id
}

pub(super) async fn with_subscriptions(
    bench: &Bench,
    telegram_id: i64,
    statuses: &[SubscriptionStatus],
) -> ClientId {
    let client = client_of(&bench.services, telegram_id).await.unwrap();
    let tariff = tariff(&bench.db).await;
    for (index, status) in statuses.iter().enumerate() {
        let expire_at = match status {
            SubscriptionStatus::Active => now() + Duration::days(20 + index as i64),
            _ => now() - Duration::days(5 + index as i64),
        };
        subscription(
            &bench.db,
            &tariff,
            client.id,
            telegram_id * 10 + index as i64,
            *status,
            expire_at,
        )
        .await;
    }
    client.id
}

pub(super) async fn public_site(services: &Services) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(keys::PUBLIC_URL, &serde_json::json!(SITE), None)
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

pub(super) async fn put_setting(services: &Services, key: &str, value: serde_json::Value) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings().set(key, &value, None).await.unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

pub(super) async fn support(
    services: &Services,
    admin: AdminId,
    mode: SupportMode,
    url: Option<&str>,
) {
    services
        .settings_ops()
        .update_core(
            &CoreUpdate {
                support_mode: Some(mode),
                support_url: url.map(str::to_string),
                ..CoreUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
}

pub(super) async fn english(services: &Services, admin: AdminId) {
    services
        .settings_ops()
        .update_languages(
            &Languages {
                english: true,
                default: Locale::Ru,
            },
            admin,
        )
        .await
        .unwrap();
}

pub(super) async fn modules(services: &Services, list: &[ModuleId], on: bool) {
    for module in list {
        services
            .modules()
            .set_enabled(services.store(), *module, on, None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

pub(super) async fn play(
    bench: &Bench,
    ctx: &BotCtx,
    tape: &mut Tape,
    from: &serde_json::Value,
    steps: &[&str],
    first: i64,
) {
    let chat = from["id"].as_i64().unwrap();
    for (index, step) in steps.iter().enumerate() {
        let id = first + index as i64;
        let update = match step.strip_prefix("cb ") {
            Some(data) => press(id, from, data),
            None => say(id, from, step),
        };
        handle_update(ctx, update).await;
        tape.take(&bench.server, &ctx.services, chat, step).await;
    }
}

pub(super) const SUPPORT_STEPS: [&str; 8] = [
    "cb sup",
    "cb m",
    "/support",
    "/paysupport",
    "/start support",
    "cb sup",
    "Не подключается на телефоне",
    "Ещё вопрос по оплате",
];

pub(super) async fn classic_new(bench: &Bench, ctx: &BotCtx, from: &serde_json::Value) -> String {
    let mut tape = Tape::new();
    tape.skip(&bench.server).await;
    play(
        bench,
        ctx,
        &mut tape,
        from,
        &[
            "/start",
            "cb subs",
            "cb bal",
            "cb docs",
            "cb lang",
            "cb zzz",
            "/language",
            "/help",
            "/menu",
            "Привет",
        ],
        1,
    )
    .await;
    play(bench, ctx, &mut tape, from, &SUPPORT_STEPS, 20).await;
    play(
        bench,
        ctx,
        &mut tape,
        from,
        &["cb sup:1", "cb m", "Это уже в открытое обращение"],
        40,
    )
    .await;
    tape.text().to_string()
}

#[tokio::test]
async fn эталон_классический_новый_клиент() {
    let Some(bench) = bench().await else {
        return;
    };
    let from = person(3101, "ru", Some("morozov_a"));
    let tape = classic_new(&bench, &bench.ctx, &from).await;
    check("classic_new", &tape);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn эталон_одна_и_несколько_подписок() {
    let Some(bench) = bench().await else {
        return;
    };
    let one = person(3102, "ru", Some("one_sub"));
    let many = person(3103, "ru", None);
    let mut tape = Tape::new();
    play(&bench, &bench.ctx, &mut tape, &one, &["/start"], 1).await;
    let client = with_subscriptions(&bench, 3102, &[SubscriptionStatus::Active]).await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &one,
        &["cb m", "cb subs", "cb sup", "/support", "cb docs"],
        2,
    )
    .await;
    let _ = client;
    play(&bench, &bench.ctx, &mut tape, &many, &["/start"], 10).await;
    with_subscriptions(
        &bench,
        3103,
        &[
            SubscriptionStatus::Active,
            SubscriptionStatus::Expired,
            SubscriptionStatus::Active,
        ],
    )
    .await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &many,
        &["cb m", "cb subs", "cb sup", "/support", "/paysupport"],
        11,
    )
    .await;
    check("subscriptions", tape.text());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn эталон_веб_режим() {
    let Some(bench) = bench().await else {
        return;
    };
    public_site(&bench.services).await;
    modules(&bench.services, &[ModuleId::Gifts], true).await;
    bench
        .services
        .bot_layout()
        .update(
            &LayoutUpdate {
                menu_mode: Some(MenuMode::Web),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let from = person(3104, "ru", Some("web_user"));
    let mut tape = Tape::new();
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["/start", "cb sup", "/support", "/paysupport"],
        1,
    )
    .await;
    with_subscriptions(&bench, 3104, &[SubscriptionStatus::Active]).await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["cb m", "cb subs"],
        10,
    )
    .await;
    support(
        &bench.services,
        bench.admin,
        SupportMode::Link,
        Some("https://t.me/help_desk_example"),
    )
    .await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["cb m", "cb sup", "/paysupport"],
        20,
    )
    .await;
    bench
        .services
        .settings_ops()
        .update_client_access(
            &ClientAccess {
                miniapp: false,
                ..ClientAccess::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    play(&bench, &bench.ctx, &mut tape, &from, &["cb m"], 30).await;
    check("web", tape.text());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn эталон_английский() {
    let Some(bench) = bench().await else {
        return;
    };
    english(&bench.services, bench.admin).await;
    put_setting(
        &bench.services,
        DOCUMENTS_KEY,
        serde_json::json!([
            {"title": "Оферта", "title_en": "Offer", "url": "https://example.com/offer"},
            {"title": "Политика", "url": "https://example.com/privacy"}
        ]),
    )
    .await;
    put_setting(&bench.services, CONSENT_KEY, serde_json::json!(false)).await;
    let from = person(3105, "en-GB", None);
    let mut tape = Tape::new();
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &[
            "/start",
            "cb sup",
            "cb m",
            "cb docs",
            "/support",
            "/paysupport",
            "cb lang",
            "cb lang:ru",
            "cb docs",
            "cb lang:en",
        ],
        1,
    )
    .await;
    with_subscriptions(&bench, 3105, &[SubscriptionStatus::Active]).await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["cb m", "cb subs"],
        20,
    )
    .await;
    check("english", tape.text());
    bench.db.cleanup().await;
}

pub(super) async fn extra_ctx(bench: &Bench) -> BotCtx {
    bench
        .services
        .multi_bots()
        .add("Резерв", EXTRA, bench.admin)
        .await
        .unwrap();
    let bots = bench.services.extra_bots();
    BotCtx {
        services: bench.services.scoped_to(&bots[0]),
        api: Arc::new(TelegramApi::new(&bench.server.uri(), EXTRA, None)),
        username: Some("stealth_extra_bot".into()),
    }
}

#[tokio::test]
async fn эталон_дополнительный_бот() {
    let Some(bench) = bench().await else {
        return;
    };
    let extra = extra_ctx(&bench).await;
    let from = person(3106, "ru", Some("extra_user"));
    let tape = classic_new(&bench, &extra, &from).await;
    check("extra_bot", &tape);
    let other = person(3107, "ru", Some("main_user"));
    let mut main = Tape::new();
    main.skip(&bench.server).await;
    play(
        &bench,
        &bench.ctx,
        &mut main,
        &other,
        &["/start", "cb sup", "/support"],
        60,
    )
    .await;
    check("extra_bot_primary", main.text());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn эталон_выключенные_модули() {
    let Some(bench) = bench().await else {
        return;
    };
    modules(
        &bench.services,
        &[ModuleId::Promo, ModuleId::Referral, ModuleId::Options],
        false,
    )
    .await;
    let from = person(3108, "ru", Some("no_modules"));
    let mut tape = Tape::new();
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &[
            "/start",
            "cb x:promo",
            "cb x:referral",
            "cb sup",
            "/support",
        ],
        1,
    )
    .await;
    modules(
        &bench.services,
        &[ModuleId::Gifts, ModuleId::Contests, ModuleId::Promo],
        true,
    )
    .await;
    play(&bench, &bench.ctx, &mut tape, &from, &["cb m"], 10).await;
    check("modules_off", tape.text());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn эталон_изменённые_вручную_кнопки() {
    let Some(bench) = bench().await else {
        return;
    };
    let services = &bench.services;
    services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: [
                    (
                        "menu.greeting".to_string(),
                        Some("Привет, {name}! 👋".to_string()),
                    ),
                    (
                        "sup.prompt".to_string(),
                        Some("Опишите вопрос одним сообщением.".to_string()),
                    ),
                ]
                .into_iter()
                .collect(),
                buttons: [
                    (
                        "menu.btn.support".to_string(),
                        Some(ButtonOverride {
                            text: Some("🆘 Помощь".into()),
                            emoji_id: Some("5368324170671202286".into()),
                            style: Some(ButtonStyle::Danger),
                            hidden: false,
                        }),
                    ),
                    (
                        "menu.btn.promo".to_string(),
                        Some(ButtonOverride {
                            hidden: true,
                            ..ButtonOverride::default()
                        }),
                    ),
                    (
                        "common.btn.menu".to_string(),
                        Some(ButtonOverride {
                            text: Some("🏠 Домой".into()),
                            style: Some(ButtonStyle::Primary),
                            ..ButtonOverride::default()
                        }),
                    ),
                ]
                .into_iter()
                .collect(),
                menu_columns: Some(2),
                en: None,
            },
            bench.admin,
        )
        .await
        .unwrap();
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                links: Some(vec![
                    LinkButton {
                        open_screen: None,
                        key: "link.news".into(),
                        screen: LayoutScreen::Menu,
                        text: "📰 Новости".into(),
                        text_en: String::new(),
                        url: "https://t.me/news_example".into(),
                        style: Some(ButtonStyle::Success),
                        hidden: false,
                        show: Audience::Unsubscribed,
                    },
                    LinkButton {
                        open_screen: None,
                        key: "link.guide".into(),
                        screen: LayoutScreen::Subscription,
                        text: "📘 Инструкция".into(),
                        text_en: String::new(),
                        url: "https://example.com/guide".into(),
                        style: None,
                        hidden: false,
                        show: Audience::All,
                    },
                ]),
                show: [("menu.btn.referral".to_string(), Audience::Subscribed)]
                    .into_iter()
                    .collect(),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    put_setting(
        services,
        DOCUMENTS_KEY,
        serde_json::json!([
            {"title": "Оферта", "url": "https://example.com/offer"},
            {"title": "Возврат", "url": "https://example.com/refund"}
        ]),
    )
    .await;
    put_setting(services, CONSENT_KEY, serde_json::json!(false)).await;
    let from = person(3109, "ru", Some("custom_user"));
    let mut tape = Tape::new();
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["/start", "cb docs", "cb sup", "/support"],
        1,
    )
    .await;
    with_subscriptions(&bench, 3109, &[SubscriptionStatus::Active]).await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["cb m", "cb subs"],
        10,
    )
    .await;
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                layouts: [(
                    "menu".to_string(),
                    Some(vec![
                        vec!["menu.btn.support".to_string(), "link.news".to_string()],
                        vec!["menu.btn.subscription".to_string()],
                        vec![
                            "menu.btn.extend".to_string(),
                            "menu.btn.balance".to_string(),
                        ],
                    ]),
                )]
                .into_iter()
                .collect(),
                ..LayoutUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    support(
        services,
        bench.admin,
        SupportMode::Both,
        Some("https://t.me/help_desk_example"),
    )
    .await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["cb m", "cb sup", "/paysupport", "/support"],
        20,
    )
    .await;
    support(
        services,
        bench.admin,
        SupportMode::Link,
        Some("https://t.me/help_desk_example"),
    )
    .await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &from,
        &["cb m", "cb sup", "/paysupport", "/start support"],
        30,
    )
    .await;
    check("custom_buttons", tape.text());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn эталон_команды_ботов() {
    let Some(bench) = bench().await else {
        return;
    };
    let extra = extra_ctx(&bench).await;
    let mut tape = Tape::new();
    tape.skip(&bench.server).await;
    let api = TelegramApi::new(&bench.server.uri(), TOKEN, None);
    let extra_api = TelegramApi::new(&bench.server.uri(), EXTRA, None);
    let mut applied = None;
    let mut refused = None;
    crate::sync_commands(&api, &bench.services, &mut applied, &mut refused).await;
    tape.commands(&bench.server, "основной, один язык").await;
    let mut extra_applied = None;
    let mut extra_refused = None;
    crate::sync_commands(
        &extra_api,
        &extra.services,
        &mut extra_applied,
        &mut extra_refused,
    )
    .await;
    tape.commands(&bench.server, "дополнительный, один язык")
        .await;
    crate::sync_commands(&api, &bench.services, &mut applied, &mut refused).await;
    tape.commands(&bench.server, "основной, повтор без изменений")
        .await;
    english(&bench.services, bench.admin).await;
    crate::sync_commands(&api, &bench.services, &mut applied, &mut refused).await;
    tape.commands(&bench.server, "основной, два языка").await;
    crate::sync_commands(
        &extra_api,
        &extra.services,
        &mut extra_applied,
        &mut extra_refused,
    )
    .await;
    tape.commands(&bench.server, "дополнительный, два языка")
        .await;
    check("commands", tape.text());
    bench.db.cleanup().await;
}
