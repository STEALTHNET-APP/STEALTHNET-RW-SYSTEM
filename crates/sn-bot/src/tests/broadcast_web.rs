use super::*;
use crate::broadcast::TelegramSender;
use chrono::{Duration, Utc};
use sn_domain::bot_content::ButtonStyle;
use sn_domain::bot_layout::MenuMode;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::settings::{ClientAccess, SupportMode, keys};
use sn_modules::catalog::broadcast::{
    self, Audience, BotSection, ButtonSpec, Channel, Draft, Engine, EngineConfig, RuleDraft,
    Sender, Status, TestResult, TestTarget, Trigger, Unit,
};
use sn_modules::{BotSender, OutButton, Outgoing};
use sn_services::bot_layout::LayoutUpdate;
use sn_services::settings::CoreUpdate;
use std::time::Instant;
use tokio::sync::oneshot;

const APP: &str = "https://vpn.example.com/app";

fn app(path: &str) -> String {
    format!("app {APP}{path}")
}

fn cb(data: &str) -> String {
    format!("cb {data}")
}

async fn owner(services: &Services) -> AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-веб-рассылок")
        .await
        .unwrap()
        .0
}

async fn public_url(services: &Services, url: &str) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(keys::PUBLIC_URL, &serde_json::json!(url), None)
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

async fn switch(services: &Services, modules: &[ModuleId], on: bool) {
    for module in modules {
        services
            .modules()
            .set_enabled(services.store(), *module, on, None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

async fn set_mode(services: &Services, admin: AdminId, mode: MenuMode) {
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                menu_mode: Some(mode),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
}

async fn person(services: &Services, telegram_id: i64) -> ClientId {
    let (client, _) = services
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id: telegram_id,
                username: None,
                first_name: Some("Алексей".into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
            RegistrationSource::Bot,
            None,
        )
        .await
        .unwrap();
    client.id
}

fn section(text: &str, section: BotSection) -> ButtonSpec {
    ButtonSpec {
        text: text.into(),
        url: None,
        section: Some(section),
        style: None,
        emoji_id: None,
    }
}

fn draft(text: &str, buttons: Vec<ButtonSpec>) -> Draft {
    Draft {
        channel: Channel::Bot,
        subject: None,
        text: text.into(),
        image_id: None,
        poster_id: None,
        buttons,
        audience: Audience::All,
        site: None,
    }
}

fn target(button: &serde_json::Value) -> String {
    if let Some(url) = button["web_app"]["url"].as_str() {
        format!("app {url}")
    } else if let Some(url) = button["url"].as_str() {
        format!("url {url}")
    } else {
        cb(button["callback_data"].as_str().unwrap_or_default())
    }
}

async fn messages_to(server: &MockServer, chat: i64) -> Vec<(String, Vec<serde_json::Value>)> {
    sent(server)
        .await
        .into_iter()
        .filter(|body| body["chat_id"].as_i64() == Some(chat))
        .map(|body| {
            let buttons = body["reply_markup"]["inline_keyboard"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .flat_map(|row| row.as_array().cloned().unwrap_or_default())
                .collect();
            (
                body["text"].as_str().unwrap_or_default().to_string(),
                buttons,
            )
        })
        .collect()
}

async fn last_to(server: &MockServer, chat: i64) -> Vec<serde_json::Value> {
    messages_to(server, chat)
        .await
        .pop()
        .map(|(_, buttons)| buttons)
        .unwrap_or_default()
}

fn targets(buttons: &[serde_json::Value]) -> Vec<String> {
    buttons.iter().map(target).collect()
}

fn menu_target(menu: &[serde_json::Value], label: &str) -> String {
    menu.iter()
        .find(|b| b["text"] == label)
        .map(target)
        .unwrap_or_else(|| panic!("в меню нет кнопки {label}: {menu:?}"))
}

fn engine_config() -> EngineConfig {
    EngineConfig {
        per_second: 100,
        idle: std::time::Duration::from_millis(40),
        retry_pause: std::time::Duration::from_millis(40),
        lease: std::time::Duration::from_secs(2),
        grace: std::time::Duration::from_secs(2),
        ..EngineConfig::default()
    }
}

struct Running {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<()>,
}

impl Running {
    fn start(services: &Services, server: &MockServer) -> Running {
        let sender: Arc<dyn BotSender> =
            Arc::new(TelegramSender::new(services.clone(), &server.uri()));
        let (stop, stopped) = oneshot::channel::<()>();
        let handle = tokio::spawn(
            Engine::new(
                services.module_context(),
                Sender::Bot(sender),
                || true,
                engine_config(),
            )
            .run(async move {
                let _ = stopped.await;
            }),
        );
        Running { stop, handle }
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        self.handle.await.unwrap();
    }
}

async fn broadcast_to(
    services: &Services,
    server: &MockServer,
    chat: i64,
    buttons: Vec<ButtonSpec>,
) -> Vec<serde_json::Value> {
    let ctx = services.module_context();
    let created = broadcast::create(&ctx, &draft("Новые серверы", buttons), None)
        .await
        .unwrap();
    broadcast::start(&ctx, created.id, None, None)
        .await
        .unwrap();
    let running = Running::start(services, server);
    let started = Instant::now();
    loop {
        let view = broadcast::view(&ctx, created.id).await.unwrap();
        if view.status == Status::Done {
            break;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "рассылка не закончилась: {view:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    running.stop().await;
    let (text, buttons) = messages_to(server, chat).await.pop().unwrap();
    assert_eq!(text, "Новые серверы");
    buttons
}

async fn shown(sender: &TelegramSender, server: &MockServer, buttons: &[OutButton]) -> Vec<String> {
    let delivery = sender
        .send(
            42,
            &Outgoing {
                html: "Разделы",
                media: None,
                media_id: None,
                media_optional: false,
                buttons,
            },
        )
        .await;
    assert!(delivery.is_sent(), "{delivery:?}");
    targets(&last_to(server, 42).await)
}

#[tokio::test]
async fn в_веб_режиме_кнопки_разделов_рассылки_ведут_туда_же_что_главное_меню() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    switch(
        &services,
        &[ModuleId::Promo, ModuleId::Referral, ModuleId::Options],
        true,
    )
    .await;
    public_url(&services, "https://vpn.example.com").await;
    let admin = owner(&services).await;
    person(&services, 941).await;
    let buttons = || {
        vec![
            ButtonSpec {
                style: Some(ButtonStyle::Success),
                ..section("Продлить", BotSection::Buy)
            },
            section("Пополнить", BotSection::Balance),
            section("Промокод", BotSection::Promo),
            section("Друзья", BotSection::Referral),
            section("Меню", BotSection::Menu),
            ButtonSpec {
                text: "Новости".into(),
                url: Some("t.me/stealth_news".into()),
                section: None,
                style: None,
                emoji_id: None,
            },
        ]
    };

    let classic = broadcast_to(&services, &server, 941, buttons()).await;
    assert_eq!(
        targets(&classic),
        [
            cb("n:buy"),
            cb("n:bal"),
            cb("n:x:promo"),
            cb("n:x:referral"),
            cb("n:m"),
            "url https://t.me/stealth_news".to_string(),
        ]
    );
    handle_update(&ctx, text_update(1, 941, "/start")).await;
    let classic_menu = last_to(&server, 941).await;

    set_mode(&services, admin, MenuMode::Web).await;
    let web = broadcast_to(&services, &server, 941, buttons()).await;
    assert_eq!(
        targets(&web),
        [
            app("/plans"),
            app("/topup"),
            app("/promo"),
            app("/friends"),
            cb("n:m"),
            "url https://t.me/stealth_news".to_string(),
        ]
    );
    assert_eq!(web[0]["text"], "Продлить");
    assert_eq!(web[0]["style"], "success");
    assert!(web[0].get("callback_data").is_none(), "{:?}", web[0]);
    handle_update(&ctx, text_update(2, 941, "/start")).await;
    let web_menu = last_to(&server, 941).await;

    for (label, index) in [
        ("Купить подписку", 0),
        ("Баланс", 1),
        ("Промокод", 2),
        ("Пригласить друга", 3),
    ] {
        assert_eq!(
            menu_target(&web_menu, label),
            target(&web[index]),
            "{label}"
        );
        assert_eq!(
            menu_target(&classic_menu, label).replacen("cb ", "cb n:", 1),
            target(&classic[index]),
            "{label}"
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn каждый_раздел_рассылки_в_обоих_режимах() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    switch(
        &services,
        &[
            ModuleId::Promo,
            ModuleId::Referral,
            ModuleId::Options,
            ModuleId::Gifts,
        ],
        true,
    )
    .await;
    public_url(&services, "https://vpn.example.com").await;
    let admin = owner(&services).await;
    let sender = TelegramSender::new(services.clone(), &server.uri());
    let buttons: Vec<OutButton> = BotSection::ALL
        .into_iter()
        .map(|key| section(key.title(), key).out())
        .collect();

    assert_eq!(
        shown(&sender, &server, &buttons).await,
        [
            cb("n:m"),
            cb("n:subs"),
            cb("n:buy"),
            cb("n:trial"),
            cb("n:bal"),
            cb("n:sup"),
            cb("n:x:promo"),
            cb("n:x:referral"),
            cb("n:x:options"),
            cb("n:x:gifts"),
            cb("n:x:contests"),
            cb("n:docs"),
        ]
    );

    set_mode(&services, admin, MenuMode::Web).await;
    assert_eq!(
        shown(&sender, &server, &buttons).await,
        [
            cb("n:m"),
            app(""),
            app("/plans"),
            app("/trial"),
            app("/topup"),
            app("/support"),
            app("/promo"),
            app("/friends"),
            app("/addons"),
            app("/gifts"),
            cb("n:x:contests"),
            cb("n:docs"),
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn без_модуля_мини_приложения_или_со_своей_поддержкой_кнопка_остаётся_в_чате() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    switch(&services, &[ModuleId::Promo, ModuleId::Referral], true).await;
    switch(&services, &[ModuleId::Options], false).await;
    public_url(&services, "https://vpn.example.com").await;
    let admin = owner(&services).await;
    set_mode(&services, admin, MenuMode::Web).await;
    let sender = TelegramSender::new(services.clone(), &server.uri());
    let buttons: Vec<OutButton> = [
        section("Продлить", BotSection::Buy),
        section("Промокод", BotSection::Promo),
        section("Докупить", BotSection::Options),
        section("Поддержка", BotSection::Support),
    ]
    .iter()
    .map(ButtonSpec::out)
    .collect();

    assert_eq!(
        shown(&sender, &server, &buttons).await,
        [
            app("/plans"),
            app("/promo"),
            cb("n:x:options"),
            app("/support"),
        ]
    );

    switch(&services, &[ModuleId::Promo], false).await;
    services
        .settings_ops()
        .update_core(
            &CoreUpdate {
                support_url: Some("https://t.me/help_chat".into()),
                support_mode: Some(SupportMode::Link),
                ..CoreUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    assert_eq!(
        shown(&sender, &server, &buttons).await,
        [
            app("/plans"),
            cb("n:x:promo"),
            cb("n:x:options"),
            cb("n:sup"),
        ]
    );

    services
        .settings_ops()
        .update_client_access(
            &ClientAccess {
                miniapp: false,
                ..ClientAccess::default()
            },
            admin,
        )
        .await
        .unwrap();
    assert_eq!(
        shown(&sender, &server, &buttons).await,
        [cb("n:buy"), cb("n:x:promo"), cb("n:x:options"), cb("n:sup")]
    );
    assert_eq!(services.bot_content().content.menu_mode(), MenuMode::Web);
    db.cleanup().await;
}

#[tokio::test]
async fn проверочная_отправка_и_авторассылка_в_веб_режиме_открывают_мини_приложение() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    public_url(&services, "https://vpn.example.com").await;
    let admin = owner(&services).await;
    set_mode(&services, admin, MenuMode::Web).await;
    let client = person(&services, 944).await;
    services.set_bot_sender(Some(Arc::new(TelegramSender::new(
        services.clone(),
        &server.uri(),
    ))));
    let ctx = services.module_context();

    let report = broadcast::send_test(
        &ctx,
        &draft("Проверка", vec![section("Продлить", BotSection::Buy)]),
        TestTarget::Client(client),
        Some(admin),
    )
    .await
    .unwrap();
    assert_eq!(report.result, TestResult::Sent);
    assert_eq!(targets(&last_to(&server, 944).await), [app("/plans")]);

    broadcast::create_rule(
        &ctx,
        &RuleDraft {
            trigger: Trigger::NoSubscription,
            amount: 1,
            unit: Unit::Hours,
            percent: None,
            with_autorenew: false,
            channel: Channel::Bot,
            subject: None,
            text: "Подписка ждёт".into(),
            image_id: None,
            poster_id: None,
            buttons: vec![
                section("Выбрать тариф", BotSection::Buy),
                section("Попробовать", BotSection::Trial),
                section("Меню", BotSection::Menu),
            ],
            en: None,
            enabled: true,
            audience: None,
            promo: None,
            site: None,
        },
        Some(admin),
    )
    .await
    .unwrap();
    let checked =
        broadcast::check_rules(&ctx, Utc::now() + Duration::hours(1) + Duration::minutes(5))
            .await
            .unwrap();
    assert_eq!(checked.cases, 1);
    let running = Running::start(&services, &server);
    let started = Instant::now();
    let auto = loop {
        if let Some((_, buttons)) = messages_to(&server, 944)
            .await
            .into_iter()
            .find(|(text, _)| text == "Подписка ждёт")
        {
            break buttons;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "авторассылка не пришла"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    };
    running.stop().await;
    assert_eq!(targets(&auto), [app("/plans"), app("/trial"), cb("n:m")]);
    db.cleanup().await;
}
