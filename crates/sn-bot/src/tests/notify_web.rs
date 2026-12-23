use super::stars::{paid_update, stars_invoice};
use super::*;
use crate::notify::templates;
use serde_json::json;
use sn_domain::bot_layout::MenuMode;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::payment::providers;
use sn_domain::settings::{ClientAccess, SupportMode, keys};
use sn_modules::catalog::antishare::measures as sharing;
use sn_modules::catalog::{contests, gifts, limits, oauth, torrents};
use sn_services::bot_layout::LayoutUpdate;
use sn_services::settings::{CoreUpdate, ModuleConfigUpdate};

pub(super) const APP: &str = "https://vpn.example.com/app";

pub(super) fn app(path: &str) -> String {
    format!("app {APP}{path}")
}

pub(super) fn cb(data: &str) -> String {
    format!("cb {data}")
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

pub(super) async fn shown_to(server: &MockServer, chat: i64) -> Vec<(String, String)> {
    sent(server)
        .await
        .into_iter()
        .rfind(|body| body["chat_id"].as_i64() == Some(chat))
        .and_then(|body| body["reply_markup"]["inline_keyboard"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .flat_map(|row| row.as_array().cloned().unwrap_or_default())
        .map(|b| {
            (
                b["text"].as_str().unwrap_or_default().to_string(),
                target(&b),
            )
        })
        .collect()
}

pub(super) fn targets(shown: &[(String, String)]) -> Vec<String> {
    shown.iter().map(|(_, target)| target.clone()).collect()
}

fn labels(shown: &[(String, String)]) -> Vec<String> {
    shown.iter().map(|(label, _)| label.clone()).collect()
}

pub(super) async fn menu_mode(services: &Services, mode: MenuMode) -> AdminId {
    let (admin, _) = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-веб-уведомлений")
        .await
        .unwrap();
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(keys::PUBLIC_URL, &json!("https://vpn.example.com"), None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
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
    admin
}

pub(super) async fn miniapp_off(services: &Services, admin: AdminId) {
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

async fn email_without_code(services: &Services, admin: AdminId) {
    let config = json!({ "transport": "none", "link_without_code": true });
    services
        .settings_ops()
        .update_module_config(
            ModuleId::Mail,
            &ModuleConfigUpdate {
                config: config.as_object().unwrap().clone(),
                clear: Vec::new(),
            },
            admin,
        )
        .await
        .unwrap();
}

async fn support(services: &Services, admin: AdminId, mode: SupportMode, url: Option<&str>) {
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

struct Case {
    template: &'static str,
    params: serde_json::Value,
    data: &'static str,
    web: Option<&'static str>,
}

fn case(
    template: &'static str,
    params: serde_json::Value,
    data: &'static str,
    web: Option<&'static str>,
) -> Case {
    Case {
        template,
        params,
        data,
        web,
    }
}

fn cases() -> Vec<Case> {
    let traffic = json!({
        "when": "Сегодня", "per": "в день", "used": "9 ГБ", "limit": "10 ГБ",
        "until": "завтра в 00:00"
    });
    let gift = json!({"tariff": "Стандарт", "days": 30, "code": "GIFT-7F3K"});
    let contest = json!({"title": "Зимний розыгрыш", "prize": "Месяц подписки"});
    vec![
        case(
            templates::PAYMENT_PAID,
            json!({"amount": "299 ₽"}),
            "subs",
            Some(""),
        ),
        case(templates::SUBSCRIPTION_READY, json!({}), "subs", Some("")),
        case(templates::SUBSCRIPTION_RENEWED, json!({}), "subs", Some("")),
        case(
            templates::ORDER_FULFILLED,
            json!({"order_kind": "renewal"}),
            "subs",
            Some(""),
        ),
        case(
            templates::SUBSCRIPTION_LINK,
            json!({"url": "https://sub.example.com/s/k3Jd9"}),
            "subs",
            Some(""),
        ),
        case(limits::TEMPLATE_WARNING, traffic.clone(), "subs", Some("")),
        case(limits::TEMPLATE_RESTRICTED, traffic, "subs", Some("")),
        case(limits::TEMPLATE_LIFTED, json!({}), "subs", Some("")),
        case(
            torrents::TEMPLATE_WARNING,
            json!({}),
            "sup",
            Some("/support"),
        ),
        case(
            torrents::TEMPLATE_RESTRICTED,
            json!({"until": "завтра в 00:00"}),
            "sup",
            Some("/support"),
        ),
        case(torrents::TEMPLATE_LIFTED, json!({}), "subs", Some("")),
        case(
            sharing::TEMPLATE_WARNING,
            json!({}),
            "sup",
            Some("/support"),
        ),
        case(
            sharing::TEMPLATE_SUSPENDED,
            json!({"until": "завтра в 00:00"}),
            "sup",
            Some("/support"),
        ),
        case(sharing::TEMPLATE_RESUMED, json!({}), "subs", Some("")),
        case(
            templates::TOPUP_DONE,
            json!({"amount": "100 ₽"}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::AUTORENEW_UPCOMING,
            json!({}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::EMAIL_BONUS,
            json!({"amount": {"minor": 5000, "currency": "RUB"}}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::CHANNEL_BONUS,
            json!({"amount": {"minor": 5000, "currency": "RUB"}}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::AUTORENEW_FAILED,
            json!({"missing": "50 ₽"}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::AUTORENEW_REMINDER,
            json!({}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::PAYMENT_CREDITED,
            json!({"text": "Зачислили 100 ₽ на баланс"}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::REPEAT_CREDITED,
            json!({"text": "Повторную оплату зачислили на баланс"}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::SUBSCRIPTION_EXPIRING,
            json!({}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::SUBSCRIPTION_GRACE,
            json!({"expire_at": "2026-12-05T10:00:00Z"}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::AUTORENEW_CHARGE_FAILED,
            json!({"balance_off": true}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::AUTORENEW_DISABLED,
            json!({}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::AUTORENEW_TURNED_OFF,
            json!({}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::RENEWAL_CANCELLED,
            json!({"provider_title": "Lava.top"}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::RENEWAL_UPCOMING,
            json!({"provider_title": "Antilopay", "amount": "299 ₽"}),
            "subs",
            Some(""),
        ),
        case(
            templates::RENEWAL_PAST_DUE,
            json!({"provider_title": "Platega", "amount": "299 ₽"}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::AUTORENEW_AFTER_OFF,
            json!({}),
            "sup",
            Some("/support"),
        ),
        case(
            templates::PAYMENT_REVIEW,
            json!({"text": "Оплату проверяем вручную"}),
            "sup",
            Some("/support"),
        ),
        case(
            templates::REPEAT_REVIEW,
            json!({"text": "Повторную оплату проверяем вручную"}),
            "sup",
            Some("/support"),
        ),
        case(oauth::TEMPLATE_UNLINKED, json!({}), "sup", Some("/support")),
        case(
            oauth::TEMPLATE_PASSWORD_ISSUED,
            json!({}),
            "sup",
            Some("/support"),
        ),
        case(
            oauth::TEMPLATE_LINKED,
            json!({"provider": "Google", "account": "alex@example.com"}),
            "sup",
            Some("/support"),
        ),
        case(templates::TELEGRAM_SET, json!({}), "sup", Some("/support")),
        case(
            templates::EMAIL_REMOVED,
            json!({"email": "alex@example.com"}),
            "sup",
            Some("/support"),
        ),
        case(
            templates::EMAIL_SET,
            json!({"email": "alex@example.com"}),
            "em",
            Some("/profile/email"),
        ),
        case(gifts::TEMPLATE_READY, gift.clone(), "gl", Some("/gifts")),
        case(gifts::TEMPLATE_REDEEMED, gift, "gl", Some("/gifts")),
        case(
            templates::REFERRAL_CREDIT,
            json!({"amount": "50 ₽"}),
            "x:referral",
            Some("/friends"),
        ),
        case(
            templates::REFERRAL_ADMIN_CREDIT,
            json!({"amount": {"minor": 30000, "currency": "RUB"}}),
            "x:referral",
            Some("/friends"),
        ),
        case(
            templates::BALANCE_CREDIT,
            json!({"amount": {"minor": 30000, "currency": "RUB"}}),
            "bal",
            Some("/topup"),
        ),
        case(
            templates::BALANCE_DEBIT,
            json!({"amount": {"minor": 30000, "currency": "RUB"}}),
            "sup",
            Some("/support"),
        ),
        case(
            templates::PERSONAL_DISCOUNT,
            json!({"percent": 20, "once": true, "tariffs": [], "ends_at": null}),
            "buy",
            Some("/plans"),
        ),
        case(
            templates::REFERRAL_REWARD,
            json!({"days": 30, "plan": null}),
            "x:referral",
            Some("/friends"),
        ),
        case(
            templates::REFERRAL_REWARD_WAITING,
            json!({"days": 30, "plan": null}),
            "x:referral",
            Some("/friends"),
        ),
        case(
            templates::WITHDRAWAL_REJECTED,
            json!({"amount": "500 ₽", "comment": "Неверные реквизиты"}),
            "x:referral",
            Some("/friends"),
        ),
        case(contests::TEMPLATE_WON, contest.clone(), "x:contests", None),
        case(contests::TEMPLATE_WAITING, contest, "x:contests", None),
    ]
}

fn handler(server: &MockServer) -> NotifyHandler {
    NotifyHandler::new(&BotConfig {
        api_base: server.uri(),
        send: crate::SendLimits {
            per_second: 1000.0,
            per_chat: 1000.0,
            chat_burst: 1000.0,
            ..crate::SendLimits::default()
        },
        ..BotConfig::default()
    })
}

static NEXT_CHAT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(9_400_001);

async fn delivered(
    services: &Services,
    server: &MockServer,
    template: &str,
    params: &serde_json::Value,
) -> Vec<(String, String)> {
    let chat = NEXT_CHAT.fetch_add(7_919, std::sync::atomic::Ordering::Relaxed);
    let (client, _) = services
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id: chat,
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
    let done = notify(
        services,
        &handler(server),
        client.id,
        template,
        params.clone(),
    )
    .await;
    assert_eq!(done, JobResult::Done, "{template}");
    shown_to(server, chat).await
}

#[tokio::test]
async fn каждая_кнопка_уведомления_в_веб_режиме_ведёт_в_тот_же_раздел_что_главное_меню() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    const CHAT: i64 = 9481;
    switch(&services, &[ModuleId::Gifts, ModuleId::Referral], true).await;
    let admin = menu_mode(&services, MenuMode::Classic).await;
    email_without_code(&services, admin).await;
    handle_update(&ctx, text_update(1, CHAT, "/start")).await;

    let mut classic = Vec::new();
    for case in cases() {
        let shown = delivered(&services, &server, case.template, &case.params).await;
        assert_eq!(targets(&shown), [cb(case.data)], "{}", case.template);
        classic.push(shown);
    }

    menu_mode(&services, MenuMode::Web).await;
    handle_update(&ctx, callback_update(2, CHAT, "m")).await;
    let menu = targets(&shown_to(&server, CHAT).await);
    for (case, before) in cases().iter().zip(&classic) {
        let shown = delivered(&services, &server, case.template, &case.params).await;
        let wanted = case.web.map_or_else(|| cb(case.data), app);
        assert_eq!(
            targets(&shown),
            std::slice::from_ref(&wanted),
            "{}",
            case.template
        );
        assert_eq!(labels(&shown), labels(before), "{}", case.template);
        if case.web.is_some() {
            assert!(menu.contains(&wanted), "{}: {menu:?}", case.template);
        }
    }

    miniapp_off(&services, admin).await;
    for case in cases() {
        let shown = delivered(&services, &server, case.template, &case.params).await;
        assert_eq!(targets(&shown), [cb(case.data)], "{}", case.template);
    }
    assert_eq!(services.bot_content().content.menu_mode(), MenuMode::Web);
    db.cleanup().await;
}

#[tokio::test]
async fn продлить_в_напоминании_минует_вопрос_продлить_или_новая() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let expiring = templates::SUBSCRIPTION_EXPIRING;
    let shown = delivered(&services, &server, expiring, &json!({})).await;
    assert_eq!(targets(&shown), [cb("buy")]);
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                buy_ask: Some(true),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    let shown = delivered(&services, &server, expiring, &json!({})).await;
    assert_eq!(targets(&shown), [cb("buy:renew")]);
    menu_mode(&services, MenuMode::Web).await;
    let shown = delivered(&services, &server, expiring, &json!({})).await;
    assert_eq!(targets(&shown), [app("/plans")]);
    db.cleanup().await;
}

#[tokio::test]
async fn кнопка_уведомления_остаётся_в_чате_когда_раздела_нет_или_он_выключен() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    switch(&services, &[ModuleId::Gifts, ModuleId::Referral], false).await;
    let admin = menu_mode(&services, MenuMode::Web).await;
    let gift = json!({"tariff": "Стандарт", "days": 30, "code": "GIFT-7F3K"});
    let off = [
        (gifts::TEMPLATE_READY, gift, "gl"),
        (
            templates::REFERRAL_CREDIT,
            json!({"amount": "50 ₽"}),
            "x:referral",
        ),
        (
            templates::EMAIL_SET,
            json!({"email": "alex@example.com"}),
            "em",
        ),
    ];
    for (template, params, data) in &off {
        let shown = delivered(&services, &server, template, params).await;
        assert_eq!(targets(&shown), [cb(data)], "{template}");
    }

    switch(&services, &[ModuleId::Gifts, ModuleId::Referral], true).await;
    email_without_code(&services, admin).await;
    for ((template, params, _), path) in off.iter().zip(["/gifts", "/friends", "/profile/email"]) {
        let shown = delivered(&services, &server, template, params).await;
        assert_eq!(targets(&shown), [app(path)], "{template}");
    }

    let review = json!({"text": "Оплату проверяем вручную"});
    support(
        &services,
        admin,
        SupportMode::Both,
        Some("https://t.me/help_chat"),
    )
    .await;
    let shown = delivered(&services, &server, templates::PAYMENT_REVIEW, &review).await;
    assert_eq!(targets(&shown), [app("/support")]);
    support(
        &services,
        admin,
        SupportMode::Link,
        Some("https://t.me/help_chat"),
    )
    .await;
    let shown = delivered(&services, &server, templates::PAYMENT_REVIEW, &review).await;
    assert_eq!(targets(&shown), [cb("sup")]);

    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider(providers::BALANCE),
                &json!({"enabled": false}),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let shown = delivered(
        &services,
        &server,
        templates::TOPUP_DONE,
        &json!({"amount": "100 ₽"}),
    )
    .await;
    assert_eq!(targets(&shown), [app("/profile")]);
    db.cleanup().await;
}

#[tokio::test]
async fn ответ_поддержки_в_веб_режиме_открывает_только_переписку_в_мини_приложении() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let reply = json!({"body": "Проверили, всё работает", "ticket_id": 7});
    let ticket = [app("/support/7"), cb("sup:7")];
    let shown = delivered(&services, &server, templates::SUPPORT_REPLY, &reply).await;
    assert_eq!(targets(&shown), ticket);
    menu_mode(&services, MenuMode::Web).await;
    let shown = delivered(&services, &server, templates::SUPPORT_REPLY, &reply).await;
    assert_eq!(targets(&shown), [app("/support/7")]);
    assert_eq!(labels(&shown), ["Открыть переписку"]);

    hide(&services, admin, "notify.btn.ticket", true).await;
    let shown = delivered(&services, &server, templates::SUPPORT_REPLY, &reply).await;
    assert_eq!(targets(&shown), [app("/support/7")]);
    assert_eq!(labels(&shown), ["Ответить"]);
    hide(&services, admin, "notify.btn.ticket", false).await;

    let chat = "https://t.me/help_chat";
    support(&services, admin, SupportMode::Link, Some(chat)).await;
    let shown = delivered(&services, &server, templates::SUPPORT_REPLY, &reply).await;
    assert_eq!(targets(&shown), [cb("sup:7")]);
    support(&services, admin, SupportMode::Tickets, None).await;

    miniapp_off(&services, admin).await;
    let shown = delivered(&services, &server, templates::SUPPORT_REPLY, &reply).await;
    assert_eq!(targets(&shown), [cb("sup:7")]);
    db.cleanup().await;
}

async fn hide(services: &Services, admin: AdminId, key: &str, hidden: bool) {
    let button = sn_domain::bot_content::ButtonOverride {
        hidden,
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(
            &sn_services::bot_content::ContentUpdate {
                buttons: std::collections::BTreeMap::from([(key.to_string(), Some(button))]),
                ..Default::default()
            },
            admin,
        )
        .await
        .unwrap();
}

async fn address(services: &Services, url: &str) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(keys::PUBLIC_URL, &json!(url), None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

#[tokio::test]
async fn одобренный_перенос_в_веб_режиме_открывает_подписку_в_мини_приложении() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    let approved = templates::CARRYOVER_APPROVED;
    let params = json!({"service": "Другой сервис", "days": 30, "answer": "Добро пожаловать"});
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let shown = delivered(&services, &server, approved, &params).await;
    assert_eq!(shown, []);
    menu_mode(&services, MenuMode::Web).await;
    let shown = delivered(&services, &server, approved, &params).await;
    assert_eq!(targets(&shown), [app("")]);
    assert_eq!(labels(&shown), ["Подписка"]);
    let reply = json!({"body": "Проверили, всё работает", "ticket_id": 7});
    for url in ["", "http://vpn.example.com"] {
        address(&services, url).await;
        let shown = delivered(&services, &server, approved, &params).await;
        assert_eq!(shown, [], "{url}");
        let shown = delivered(&services, &server, templates::SUPPORT_REPLY, &reply).await;
        assert_eq!(targets(&shown), [cb("sup:7")], "{url}");
    }
    address(&services, "https://vpn.example.com").await;
    miniapp_off(&services, admin).await;
    let shown = delivered(&services, &server, approved, &params).await;
    assert_eq!(shown, []);
    db.cleanup().await;
}

#[tokio::test]
async fn докупка_трафика_и_меню_в_веб_режиме_не_возвращают_в_чат() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    switch(&services, &[ModuleId::Options], true).await;
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let quota = json!({
        "title": "Германия", "used": "9 ГБ", "limit": "10 ГБ", "left": "1 ГБ",
        "per": "в месяц", "until": "завтра в 00:00", "buy": 5
    });
    let early = sn_modules::catalog::limits::quotas::TEMPLATE_EARLY;
    let ready = templates::SUBSCRIPTION_READY;
    hide(&services, admin, "notify.btn.ready_menu", false).await;
    hide(&services, admin, "notify.btn.connect", false).await;
    let bought = json!({"subscription_id": 5});
    let shown = delivered(&services, &server, early, &quota).await;
    assert_eq!(targets(&shown), [cb("opt:5:t")]);
    let shown = delivered(&services, &server, ready, &bought).await;
    assert_eq!(targets(&shown), [cb("subs"), cb("m")]);

    menu_mode(&services, MenuMode::Web).await;
    let shown = delivered(&services, &server, early, &quota).await;
    assert_eq!(targets(&shown), [app("/addons?kind=traffic")]);
    let shown = delivered(&services, &server, ready, &bought).await;
    assert_eq!(targets(&shown), [app("/connect"), app("")]);
    assert_eq!(labels(&shown), ["Подключить", "Подписка"]);
    hide(&services, admin, "notify.btn.subscription", true).await;
    let shown = delivered(&services, &server, ready, &bought).await;
    assert_eq!(targets(&shown), [app("/connect"), app("")]);
    assert_eq!(labels(&shown), ["Подключить", "Главное меню"]);
    db.cleanup().await;
}

#[tokio::test]
async fn заблокированный_клиент_отвечает_поддержке_в_чате_и_в_веб_режиме() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    menu_mode(&services, MenuMode::Web).await;
    const CHAT: i64 = 9488;
    let (client, _) = services
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id: CHAT,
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
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.clients()
            .set_status(client.id, sn_domain::client::ClientStatus::Blocked, None)
            .await
            .unwrap();
    }
    let reply = json!({"body": "Проверили", "ticket_id": 7});
    let done = notify(
        &services,
        &handler(&server),
        client.id,
        templates::SUPPORT_REPLY,
        reply,
    )
    .await;
    assert_eq!(done, JobResult::Done);
    assert_eq!(targets(&shown_to(&server, CHAT).await), [cb("sup:7")]);
    db.cleanup().await;
}

#[tokio::test]
async fn команда_paysupport_в_веб_режиме_открывает_поддержку_в_мини_приложении() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    const CHAT: i64 = 9484;
    let admin = menu_mode(&services, MenuMode::Classic).await;
    handle_update(&ctx, text_update(1, CHAT, "/paysupport")).await;
    assert_eq!(targets(&shown_to(&server, CHAT).await), [cb("sup")]);
    menu_mode(&services, MenuMode::Web).await;
    handle_update(&ctx, text_update(2, CHAT, "/paysupport")).await;
    assert_eq!(targets(&shown_to(&server, CHAT).await), [app("/support")]);
    support(
        &services,
        admin,
        SupportMode::Both,
        Some("https://t.me/help_chat"),
    )
    .await;
    handle_update(&ctx, text_update(3, CHAT, "/paysupport")).await;
    assert_eq!(
        targets(&shown_to(&server, CHAT).await),
        ["url https://t.me/help_chat".to_string(), app("/support")]
    );
    support(
        &services,
        admin,
        SupportMode::Link,
        Some("https://t.me/help_chat"),
    )
    .await;
    handle_update(&ctx, text_update(4, CHAT, "/paysupport")).await;
    assert_eq!(
        targets(&shown_to(&server, CHAT).await),
        ["url https://t.me/help_chat"]
    );
    support(&services, admin, SupportMode::Tickets, None).await;
    miniapp_off(&services, admin).await;
    handle_update(&ctx, text_update(5, CHAT, "/paysupport")).await;
    assert_eq!(targets(&shown_to(&server, CHAT).await), [cb("sup")]);
    db.cleanup().await;
}

#[tokio::test]
async fn после_оплаты_звёздами_кнопка_подписки_в_веб_режиме_открывает_мини_приложение() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let paid = async |update: i64, chat: i64| {
        let payment = stars_invoice(&db, &services, chat).await;
        let charge = format!("stx-web-{chat}");
        let update: Update =
            serde_json::from_value(paid_update(update, chat, &payment, &charge)).unwrap();
        handle_update(&ctx, update).await;
        assert!(
            last_text(&server)
                .await
                .contains("Оплата звёздами получена")
        );
        targets(&shown_to(&server, chat).await)
    };
    assert_eq!(paid(1, 9485).await, [cb("subs"), cb("m")]);
    menu_mode(&services, MenuMode::Web).await;
    assert_eq!(paid(2, 9486).await, [app(""), cb("m")]);
    miniapp_off(&services, admin).await;
    assert_eq!(paid(3, 9487).await, [cb("subs"), cb("m")]);
    db.cleanup().await;
}

#[test]
fn кнопки_разделов_бота_сопоставлены_кнопкам_главного_меню() {
    let keys: Vec<(&str, Option<&str>)> = [
        "subs",
        "bal",
        "buy",
        "sup",
        "gl",
        "em",
        "x:promo",
        "x:options",
        "x:gifts",
        "x:referral",
        "x:contests",
        "docs",
        "m",
        "sup:7",
        "buy:3",
        "buy:all:3",
        "buy:renew",
        "sub:3",
    ]
    .into_iter()
    .map(|data| (data, crate::ui::section_key(data)))
    .collect();
    assert_eq!(
        keys,
        [
            ("subs", Some("menu.btn.subscription")),
            ("bal", Some("menu.btn.balance")),
            ("buy", Some("menu.btn.extend")),
            ("sup", Some("menu.btn.support")),
            ("gl", Some("menu.btn.gifts")),
            ("em", Some("menu.btn.email")),
            ("x:promo", Some("menu.btn.promo")),
            ("x:options", Some("menu.btn.options")),
            ("x:gifts", Some("menu.btn.gifts")),
            ("x:referral", Some("menu.btn.referral")),
            ("x:contests", None),
            ("docs", None),
            ("m", None),
            ("sup:7", None),
            ("buy:3", None),
            ("buy:all:3", None),
            ("buy:renew", Some("menu.btn.extend")),
            ("sub:3", None),
        ]
    );
    let links = sn_services::bot_layout::Install {
        miniapp: Some(APP.into()),
        web: true,
        balance: true,
        support_app: true,
        ..Default::default()
    };
    let keyboard = crate::telegram::Keyboard::new().row(vec![
        crate::telegram::Button::callback("Баланс", "bal")
            .look(Some("5368324170671202286".into()), Some("success")),
        crate::telegram::Button::callback("Промокод", "x:promo"),
        crate::telegram::Button::callback("В меню", "m"),
    ]);
    let opened = crate::ui::in_app(&links, keyboard);
    let row = &opened.inline_keyboard[0];
    assert_eq!(row[0].web_app.as_ref().unwrap().url, format!("{APP}/topup"));
    assert_eq!(row[0].callback_data, None);
    assert_eq!(row[0].text, "Баланс");
    assert_eq!(row[0].style.as_deref(), Some("success"));
    assert_eq!(
        row[0].icon_custom_emoji_id.as_deref(),
        Some("5368324170671202286")
    );
    assert_eq!(row[1].callback_data.as_deref(), Some("x:promo"));
    assert_eq!(row[2].callback_data.as_deref(), Some("m"));
}

async fn tariff(db: &TestDb) -> sn_domain::tariff::Tariff {
    let mut tx = db.store.begin().await.unwrap();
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
            name: "Стандарт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![sn_domain::ids::SquadId(uuid::Uuid::from_u128(1))],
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

#[tokio::test]
async fn после_оплаты_с_баланса_кнопка_подписки_в_веб_режиме_открывает_мини_приложение() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let tariff = tariff(&db).await;
    let admin = menu_mode(&services, MenuMode::Classic).await;
    let paid = async |chat: i64| {
        services.set_remna(Some(Arc::new(sn_remnawave::fake::FakeRemnawave::new())));
        handle_update(&ctx, text_update(chat * 10, chat, "/start")).await;
        let client = client_of(&services, chat).await.unwrap();
        {
            let mut conn = db.store.conn().await.unwrap();
            conn.ledger()
                .append(&sn_domain::ledger::NewLedgerEntry {
                    client_id: client.id,
                    wallet: sn_domain::ledger::Wallet::Main,
                    amount: sn_domain::money::Money::new(1_000, sn_domain::money::Currency::Usd),
                    kind: sn_domain::ledger::LedgerKind::TopUp,
                    order_id: None,
                    payment_id: None,
                    admin_id: None,
                    comment: None,
                    idempotency_key: Some(format!("test:topup:{chat}")),
                })
                .await
                .unwrap();
        }
        let pick = format!("t:{}", tariff.id);
        handle_update(&ctx, callback_update(chat * 10 + 1, chat, &pick)).await;
        handle_update(&ctx, callback_update(chat * 10 + 2, chat, "pay:balance")).await;
        assert!(last_text(&server).await.contains("Оплачено с баланса"));
        targets(&shown_to(&server, chat).await)
    };
    assert_eq!(paid(9491).await, [cb("subs"), cb("m")]);
    menu_mode(&services, MenuMode::Web).await;
    assert_eq!(paid(9492).await, [app(""), cb("m")]);
    miniapp_off(&services, admin).await;
    assert_eq!(paid(9493).await, [cb("subs"), cb("m")]);
    db.cleanup().await;
}
