use super::*;
use crate::{EnvFallbacks, ServiceDeps, SystemClock};
use sn_modules::ModuleRegistry;
use sn_payments::ProviderRegistry;
use sn_store::SecretBox;
use sn_store::testing::{TestDb, test_store};
use std::sync::Arc;

async fn setup() -> Option<(TestDb, Services, AdminId)> {
    let db = test_store().await?;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(SystemClock),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-раскладки")
        .await
        .unwrap()
        .0;
    Some((db, services, admin))
}

fn rows(raw: &[&[&str]]) -> Rows {
    raw.iter()
        .map(|row| row.iter().map(|k| k.to_string()).collect())
        .collect()
}

fn screen(view: &LayoutView, key: Screen) -> &ScreenView {
    view.screens.iter().find(|s| s.key == key).unwrap()
}

fn update(screen: &str, layout: Option<Rows>) -> LayoutUpdate {
    LayoutUpdate {
        layouts: BTreeMap::from([(screen.to_string(), layout)]),
        ..Default::default()
    }
}

async fn last_audit(services: &Services) -> (String, serde_json::Value) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as("SELECT action, details FROM audit_log ORDER BY id DESC LIMIT 1")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn без_своей_раскладки_меню_идёт_стандартно_и_по_колонкам() {
    let Some((db, services, _)) = setup().await else {
        return;
    };
    let view = services.bot_layout().view().await.unwrap();
    let menu = screen(&view, Screen::Menu);
    assert!(!menu.custom);
    assert_eq!(menu.packed, Some(1));
    assert_eq!(menu.rows, Screen::Menu.standard(1));
    assert_eq!(menu.slots.len(), layout::MENU.len());
    let support = menu
        .slots
        .iter()
        .find(|s| s.key == "menu.btn.support")
        .unwrap();
    assert_eq!(support.text, "Поддержка");
    assert_eq!(support.text_en, "Support");
    assert_eq!(
        support.shown,
        vec![ClientState::New, ClientState::Active, ClientState::Ended]
    );
    let buy = menu.slots.iter().find(|s| s.key == "menu.btn.buy").unwrap();
    assert_eq!(buy.shown, vec![ClientState::New]);
    let extend = menu
        .slots
        .iter()
        .find(|s| s.key == "menu.btn.extend")
        .unwrap();
    assert_eq!(extend.shown, vec![ClientState::Active, ClientState::Ended]);
    let app = menu.slots.iter().find(|s| s.key == "menu.btn.app").unwrap();
    assert!(app.off.is_some());
    assert!(app.shown.is_empty());
    assert_eq!(app.kind, Kind::WebApp);
    let sub = screen(&view, Screen::Subscription);
    assert_eq!(sub.packed, None);
    assert_eq!(sub.states, vec![ClientState::Active, ClientState::Ended]);
    assert!(view.texts["menu.title"].contains("{brand}"));
    assert_eq!(
        view.texts_en["menu.no_subscription"],
        "No subscription yet."
    );
    db.cleanup().await;
}

#[tokio::test]
async fn кнопка_другого_устройства_включается_отдельно_и_только_при_адресе_с_https() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let slot = |view: &LayoutView| {
        screen(view, Screen::Subscription)
            .slots
            .iter()
            .find(|s| s.key == "sub.btn.other_device")
            .unwrap()
            .clone()
    };
    let wanted = |on: bool| LayoutUpdate {
        connect: Some(BotConnect {
            other_device: on,
            ..BotConnect::default()
        }),
        ..LayoutUpdate::default()
    };
    let refused = ops.update(&wanted(true), admin).await.unwrap_err();
    assert!(refused.to_string().contains("Не задан адрес сервиса"));
    public_url(&services, "https://vpn.example.com").await;
    let standard = slot(&ops.view().await.unwrap());
    assert!(standard.off.is_some());
    assert!(standard.shown.is_empty());

    let view = ops.update(&wanted(true), admin).await.unwrap();
    assert!(view.connect.other_device);
    assert!(!view.connect.on);
    assert_eq!(slot(&view).off, None);
    assert_eq!(slot(&view).shown, vec![ClientState::Active]);
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["bot_connect_other_device"], serde_json::json!(true));
    assert!(crate::audit_journal::labels::field_label("bot_connect_other_device").is_some());

    let view = ops.update(&wanted(false), admin).await.unwrap();
    assert!(slot(&view).shown.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn кнопка_подключения_в_меню_включается_отдельно() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    public_url(&services, "https://vpn.example.com").await;
    let ops = services.bot_layout();
    let slot = |view: &LayoutView| {
        screen(view, Screen::Menu)
            .slots
            .iter()
            .find(|s| s.key == "menu.btn.connect")
            .unwrap()
            .clone()
    };
    let wanted = |on: bool, menu: bool| LayoutUpdate {
        connect: Some(BotConnect {
            on,
            menu,
            ..BotConnect::default()
        }),
        ..LayoutUpdate::default()
    };
    let standard = slot(&ops.view().await.unwrap());
    assert!(standard.off.unwrap().contains("Кнопка в главном меню"));
    assert!(standard.shown.is_empty());
    assert_eq!(standard.audience, Audience::All);

    for (on, menu) in [(true, false), (false, true)] {
        let view = ops.update(&wanted(on, menu), admin).await.unwrap();
        assert_eq!((view.connect.on, view.connect.menu), (on, menu));
        assert!(slot(&view).off.is_some());
        assert!(slot(&view).shown.is_empty());
    }
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["bot_connect_menu"], serde_json::json!(true));
    assert!(crate::audit_journal::labels::field_label("bot_connect_menu").is_some());

    let shown = slot(&ops.update(&wanted(true, true), admin).await.unwrap());
    assert_eq!(shown.off, None);
    assert_eq!(
        shown.shown,
        vec![ClientState::New, ClientState::Active, ClientState::Ended]
    );
    assert_eq!(shown.kind, Kind::Callback);
    db.cleanup().await;
}

#[tokio::test]
async fn своя_раскладка_сохраняется_и_пишется_в_журнал() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let wanted = rows(&[
        &["menu.btn.support", "menu.btn.buy"],
        &[
            "menu.btn.extend",
            "menu.btn.subscription",
            "menu.btn.balance",
        ],
    ]);
    let view = services
        .bot_layout()
        .update(&update("menu", Some(wanted.clone())), admin)
        .await
        .unwrap();
    let menu = screen(&view, Screen::Menu);
    assert!(menu.custom);
    assert_eq!(menu.packed, None);
    assert_eq!(menu.rows[..2], wanted[..]);
    assert_eq!(menu.rows.concat().len(), layout::MENU.len());
    assert!(menu.rows[2..].iter().all(|row| row.len() == 1));
    let saved = services.bot_content().content.layout(Screen::Menu);
    assert_eq!(saved, menu.rows);
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(details["screens"], serde_json::json!(["menu"]));
    assert!(crate::audit_journal::labels::label("settings.bot_layout").is_some());
    db.cleanup().await;
}

#[tokio::test]
async fn в_ряду_не_больше_трёх_кнопок_и_чужие_кнопки_не_принимаются() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let crowded = rows(&[&[
        "sub.btn.extend",
        "sub.btn.all",
        "common.btn.menu",
        "sub.btn.devices",
    ]]);
    let err = services
        .bot_layout()
        .update(&update("subscription", Some(crowded)), admin)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bot_layout.invalid");
    assert!(err.to_string().contains("не больше 3"), "{err}");
    let foreign = rows(&[&["menu.btn.buy"]]);
    let err = services
        .bot_layout()
        .update(&update("subscription", Some(foreign)), admin)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("menu.btn.buy"), "{err}");
    let err = services
        .bot_layout()
        .update(&update("payment", Some(Vec::new())), admin)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bot_layout.invalid");
    assert!(
        !services
            .bot_content()
            .content
            .has_own_layout(Screen::Subscription)
    );
    db.cleanup().await;
}

#[tokio::test]
async fn вернуть_как_было_убирает_свою_раскладку() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    ops.update(
        &update(
            "subscription",
            Some(rows(&[&["common.btn.menu", "sub.btn.extend"]])),
        ),
        admin,
    )
    .await
    .unwrap();
    assert!(
        services
            .bot_content()
            .content
            .has_own_layout(Screen::Subscription)
    );
    let view = ops
        .update(&update("subscription", None), admin)
        .await
        .unwrap();
    let sub = screen(&view, Screen::Subscription);
    assert!(!sub.custom);
    assert_eq!(sub.rows, Screen::Subscription.standard(1));
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["reset"], serde_json::json!(["subscription"]));
    db.cleanup().await;
}

#[tokio::test]
async fn кнопку_можно_скрыть_и_вернуть_из_раскладки() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let hide = LayoutUpdate {
        hidden: BTreeMap::from([("menu.btn.support".to_string(), true)]),
        ..Default::default()
    };
    let view = ops.update(&hide, admin).await.unwrap();
    let support = screen(&view, Screen::Menu)
        .slots
        .iter()
        .find(|s| s.key == "menu.btn.support")
        .unwrap();
    assert!(support.hidden);
    assert_eq!(support.text, "Поддержка");
    assert!(
        services
            .bot_content()
            .content
            .button("menu.btn.support", &[])
            .is_none()
    );
    let show = LayoutUpdate {
        hidden: BTreeMap::from([("menu.btn.support".to_string(), false)]),
        ..Default::default()
    };
    ops.update(&show, admin).await.unwrap();
    assert!(
        !services
            .bot_content()
            .content
            .config()
            .buttons
            .contains_key("menu.btn.support")
    );
    let fixed = LayoutUpdate {
        hidden: BTreeMap::from([("common.btn.menu".to_string(), true)]),
        ..Default::default()
    };
    assert_eq!(
        ops.update(&fixed, admin).await.unwrap_err().code(),
        "bot_layout.invalid"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn продлить_на_экране_подписки_скрывается_но_не_вместе_с_кнопкой_меню() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let before = ops.view().await.unwrap();
    let slot = |view: &LayoutView, screen_key: Screen, key: &str| {
        screen(view, screen_key)
            .slots
            .iter()
            .find(|s| s.key == key)
            .cloned()
            .unwrap()
    };
    let extend = slot(&before, Screen::Subscription, "sub.btn.extend");
    assert!(extend.hideable);
    assert!(!extend.hidden);
    assert_eq!(extend.twin, Some("menu.btn.extend"));
    assert_eq!(
        slot(&before, Screen::Menu, "menu.btn.extend").twin,
        Some("sub.btn.extend")
    );
    assert_eq!(slot(&before, Screen::Menu, "menu.btn.buy").twin, None);
    let hide = |key: &str, value: bool| LayoutUpdate {
        hidden: BTreeMap::from([(key.to_string(), value)]),
        ..LayoutUpdate::default()
    };
    let view = ops
        .update(&hide("sub.btn.extend", true), admin)
        .await
        .unwrap();
    assert!(slot(&view, Screen::Subscription, "sub.btn.extend").hidden);
    let content = &services.bot_content().content;
    assert!(content.button("sub.btn.extend", &[]).is_none());
    assert!(content.button("menu.btn.extend", &[]).is_some());
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(details["hidden"], serde_json::json!(["sub.btn.extend"]));
    let err = ops
        .update(&hide("menu.btn.extend", true), admin)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bot_layout.invalid");
    assert_eq!(err.to_string(), catalog::TWINS_HIDDEN);
    let both = LayoutUpdate {
        hidden: BTreeMap::from([
            ("menu.btn.extend".to_string(), true),
            ("sub.btn.extend".to_string(), false),
        ]),
        ..LayoutUpdate::default()
    };
    ops.update(&both, admin).await.unwrap();
    let content = &services.bot_content().content;
    assert!(content.button("sub.btn.extend", &[]).is_some());
    assert!(content.button("menu.btn.extend", &[]).is_none());
    assert_eq!(
        ops.update(&hide("sub.btn.extend", true), admin)
            .await
            .unwrap_err()
            .code(),
        "bot_layout.invalid"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn купить_и_продлить_скрываются_для_режима_только_кабинет() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let before = ops.view().await.unwrap();
    for key in ["menu.btn.buy", "menu.btn.extend"] {
        let slot = screen(&before, Screen::Menu)
            .slots
            .iter()
            .find(|s| s.key == key)
            .unwrap();
        assert!(slot.hideable, "{key}");
        assert!(!slot.hidden, "{key}");
    }
    let hide = LayoutUpdate {
        hidden: BTreeMap::from([
            ("menu.btn.buy".to_string(), true),
            ("menu.btn.extend".to_string(), true),
        ]),
        ..LayoutUpdate::default()
    };
    let view = ops.update(&hide, admin).await.unwrap();
    let content = &services.bot_content().content;
    for key in ["menu.btn.buy", "menu.btn.extend"] {
        let slot = screen(&view, Screen::Menu)
            .slots
            .iter()
            .find(|s| s.key == key)
            .unwrap();
        assert!(slot.hidden, "{key}");
        assert!(!slot.text.is_empty(), "{key}");
        assert!(content.button(key, &[]).is_none(), "{key}");
    }
    assert!(content.button("sub.btn.extend", &[]).is_some());
    assert!(content.button("sub.btn.buy", &[]).is_some());
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(
        details["hidden"],
        serde_json::json!(["menu.btn.buy", "menu.btn.extend"])
    );
    let show = LayoutUpdate {
        hidden: BTreeMap::from([("menu.btn.buy".to_string(), false)]),
        ..LayoutUpdate::default()
    };
    ops.update(&show, admin).await.unwrap();
    let content = &services.bot_content().content;
    assert!(content.button("menu.btn.buy", &[]).is_some());
    assert!(content.button("menu.btn.extend", &[]).is_none());
    db.cleanup().await;
}

async fn public_url(services: &Services, url: &str) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(
            sn_domain::settings::keys::PUBLIC_URL,
            &serde_json::json!(url),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

fn mode(menu_mode: MenuMode) -> LayoutUpdate {
    LayoutUpdate {
        menu_mode: Some(menu_mode),
        ..LayoutUpdate::default()
    }
}

#[tokio::test]
async fn веб_режим_нужен_работающему_мини_приложению() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let view = ops.view().await.unwrap();
    assert_eq!(view.menu_mode, MenuMode::Classic);
    assert!(view.web_off.is_some());
    let refused = ops.update(&mode(MenuMode::Web), admin).await.unwrap_err();
    assert_eq!(refused.code(), "bot_layout.invalid");
    assert!(
        refused.to_string().contains("Веб-режим недоступен"),
        "{refused}"
    );
    public_url(&services, "http://vpn.example.com").await;
    let refused = ops.update(&mode(MenuMode::Web), admin).await.unwrap_err();
    assert!(refused.to_string().contains("https"), "{refused}");
    public_url(&services, "https://vpn.example.com").await;
    let view = ops.view().await.unwrap();
    assert_eq!(view.web_off, None);
    let saved = ops.update(&mode(MenuMode::Web), admin).await.unwrap();
    assert_eq!(saved.menu_mode, MenuMode::Web);
    assert_eq!(
        services.bot_content().content.config().menu_mode,
        MenuMode::Web
    );
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(details["menu_mode"], "web");
    let menu = screen(&saved, Screen::Menu);
    let web = |key: &str| menu.slots.iter().find(|s| s.key == key).unwrap();
    assert_eq!(web("menu.btn.buy").web, Some("Тарифы"));
    assert_eq!(web("menu.btn.extend").web, Some("Тарифы"));
    assert_eq!(web("menu.btn.subscription").web, Some("Главная"));
    assert_eq!(web("menu.btn.language").web, Some("Язык"));
    assert_eq!(
        web("menu.btn.balance").web,
        Some(if saved.balance {
            "Пополнение"
        } else {
            "Профиль"
        })
    );
    assert_eq!(web("menu.btn.buy").kind, Kind::Callback);
    assert_eq!(web("menu.btn.documents").web, None);
    assert!(web("menu.btn.documents").web_note.is_some());
    assert_eq!(web("menu.btn.support").web, Some("Поддержка"));
    assert_eq!(web("menu.btn.support").web_note, None);
    assert!(
        screen(&saved, Screen::Subscription)
            .slots
            .iter()
            .all(|s| s.web.is_none() && s.web_note.is_none())
    );
    let mut access = services.settings().client_access;
    access.miniapp = false;
    services
        .settings_ops()
        .update_client_access(&access, admin)
        .await
        .unwrap();
    let view = ops.view().await.unwrap();
    assert_eq!(view.menu_mode, MenuMode::Web);
    assert_eq!(view.web_off, Some("Мини-приложение выключено"));
    let again = ops.update(&mode(MenuMode::Web), admin).await.unwrap();
    assert_eq!(again.menu_mode, MenuMode::Web);
    let back = ops.update(&mode(MenuMode::Classic), admin).await.unwrap();
    assert_eq!(back.menu_mode, MenuMode::Classic);
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["menu_mode"], "classic");
    let stored: serde_json::Value = {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings().get(CONTENT_KEY).await.unwrap().unwrap()
    };
    assert!(stored.get("menu_mode").is_none(), "{stored}");
    db.cleanup().await;
}

#[test]
fn в_веб_режиме_кнопки_ведут_в_свои_разделы_мини_приложения() {
    let app = "https://vpn.example.com/app";
    let install = Install {
        miniapp: Some(app.to_string()),
        web: true,
        balance: true,
        support_app: true,
        ..Install::default()
    };
    let url = |key: &str| install.app_url(key);
    assert_eq!(url("menu.btn.app").as_deref(), Some(app));
    assert_eq!(url("menu.btn.subscription").as_deref(), Some(app));
    for (key, path) in [
        ("menu.btn.trial", "/trial"),
        ("menu.btn.buy", "/plans"),
        ("menu.btn.extend", "/plans"),
        ("menu.btn.balance", "/topup"),
        ("menu.btn.promo", "/promo"),
        ("menu.btn.options", "/addons"),
        ("menu.btn.gifts", "/gifts"),
        ("menu.btn.referral", "/profile"),
        ("menu.btn.roulette", "/roulette"),
        ("menu.btn.support", "/support"),
        ("menu.btn.email", "/profile/email"),
        ("menu.btn.language", "/profile/language"),
    ] {
        assert_eq!(url(key), Some(format!("{app}{path}")), "{key}");
    }
    for key in [
        "menu.btn.contests",
        "menu.btn.documents",
        "sub.btn.devices",
        "sub.btn.extend",
        "common.btn.menu",
    ] {
        assert_eq!(url(key), None, "{key}");
    }
    let no_topup = Install {
        balance: false,
        ..install.clone()
    };
    assert_eq!(
        no_topup.app_url("menu.btn.balance"),
        Some(format!("{app}/profile"))
    );
    let friends_screen = Install {
        friends_screen: true,
        ..install.clone()
    };
    assert_eq!(
        friends_screen.app_url("menu.btn.referral"),
        Some(format!("{app}/friends"))
    );
    let not_taken = Install {
        support_app: false,
        ..install.clone()
    };
    assert_eq!(not_taken.app_url("menu.btn.support"), None);
    assert_eq!(not_taken.web_note("menu.btn.support"), None);
    let own_link = Install {
        support: Some("https://t.me/help".into()),
        ..install.clone()
    };
    assert_eq!(own_link.app_url("menu.btn.support"), None);
    assert_eq!(own_link.web_note("menu.btn.support"), None);
    assert_eq!(own_link.kind("menu.btn.support"), Kind::Link);
    let classic = Install {
        web: false,
        ..install.clone()
    };
    assert_eq!(classic.app_url("menu.btn.app").as_deref(), Some(app));
    assert_eq!(
        classic.app_url("menu.btn.roulette"),
        Some(format!("{app}/roulette"))
    );
    assert_eq!(classic.app_url("menu.btn.buy"), None);
    let without_app = Install {
        miniapp: None,
        ..install
    };
    for key in ["menu.btn.app", "menu.btn.buy", "menu.btn.support"] {
        assert_eq!(without_app.app_url(key), None, "{key}");
    }
}

async fn links_match_menu(services: &Services) -> Install {
    let full = Install::load(services).await;
    let links = Install::app_links(services);
    for slot in layout::MENU.iter() {
        assert_eq!(
            links.app_url(slot.key),
            full.app_url(slot.key),
            "{}",
            slot.key
        );
        assert_eq!(
            links.section_url(slot.key),
            full.section_url(slot.key),
            "{}",
            slot.key
        );
    }
    links
}

#[test]
fn кнопка_раздела_вне_меню_ведёт_в_мини_приложение_только_когда_раздел_работает() {
    let app = "https://vpn.example.com/app";
    let install = Install {
        miniapp: Some(app.to_string()),
        web: true,
        balance: true,
        support_app: true,
        promo: true,
        options: true,
        gifts: true,
        referral: true,
        mail: true,
        site_login: true,
        site: true,
        ..Install::default()
    };
    for (key, path) in [
        ("menu.btn.subscription", ""),
        ("menu.btn.extend", "/plans"),
        ("menu.btn.balance", "/topup"),
        ("menu.btn.support", "/support"),
        ("menu.btn.promo", "/promo"),
        ("menu.btn.options", "/addons"),
        ("menu.btn.gifts", "/gifts"),
        ("menu.btn.referral", "/profile"),
        ("menu.btn.email", "/profile/email"),
    ] {
        assert_eq!(
            install.section_url(key),
            Some(format!("{app}{path}")),
            "{key}"
        );
    }
    let off = Install {
        promo: false,
        options: false,
        gifts: false,
        referral: false,
        site_login: false,
        ..install.clone()
    };
    for key in [
        "menu.btn.promo",
        "menu.btn.options",
        "menu.btn.gifts",
        "menu.btn.referral",
        "menu.btn.email",
    ] {
        assert_eq!(off.section_url(key), None, "{key}");
    }
    assert_eq!(
        off.section_url("menu.btn.extend"),
        Some(format!("{app}/plans"))
    );
    assert_eq!(install.section_url("menu.btn.contests"), None);
    assert_eq!(install.section_url("menu.btn.documents"), None);
    let classic = Install {
        web: false,
        ..install.clone()
    };
    assert_eq!(classic.section_url("menu.btn.extend"), None);
    let without_app = Install {
        miniapp: None,
        ..install
    };
    assert_eq!(without_app.section_url("menu.btn.subscription"), None);
}

#[tokio::test]
async fn адреса_для_рассылок_совпадают_с_главным_меню() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let app = "https://vpn.example.com/app";
    assert_eq!(
        links_match_menu(&services).await.app_url("menu.btn.buy"),
        None
    );
    public_url(&services, "https://vpn.example.com").await;
    assert_eq!(
        links_match_menu(&services).await.app_url("menu.btn.buy"),
        None
    );
    services
        .bot_layout()
        .update(&mode(MenuMode::Web), admin)
        .await
        .unwrap();
    let web = links_match_menu(&services).await;
    assert_eq!(web.app_url("menu.btn.buy"), Some(format!("{app}/plans")));
    assert_eq!(
        web.app_url("menu.btn.support"),
        Some(format!("{app}/support"))
    );
    services
        .settings_ops()
        .update_core(
            &crate::settings::CoreUpdate {
                support_url: Some("https://t.me/help".into()),
                support_mode: Some(sn_domain::settings::SupportMode::Link),
                ..crate::settings::CoreUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    let own_support = links_match_menu(&services).await;
    assert_eq!(own_support.app_url("menu.btn.support"), None);
    assert_eq!(own_support.support.as_deref(), Some("https://t.me/help"));
    let mut access = services.settings().client_access;
    access.miniapp = false;
    services
        .settings_ops()
        .update_client_access(&access, admin)
        .await
        .unwrap();
    assert_eq!(
        links_match_menu(&services).await.app_url("menu.btn.buy"),
        None
    );
    db.cleanup().await;
}

#[tokio::test]
async fn тексты_и_кнопки_не_стирают_раскладку() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let wanted = rows(&[&["menu.btn.language", "menu.btn.support"]]);
    services
        .bot_layout()
        .update(&update("menu", Some(wanted.clone())), admin)
        .await
        .unwrap();
    let texts = crate::bot_content::ContentUpdate {
        texts: BTreeMap::from([(
            "menu.no_subscription".to_string(),
            Some("Пока пусто.".to_string()),
        )]),
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(&texts, admin)
        .await
        .unwrap();
    assert_eq!(
        services.bot_content().content.layout(Screen::Menu)[0],
        wanted[0]
    );
    db.cleanup().await;
}

fn own(key: &str, screen: Screen, text: &str, url: &str) -> LinkButton {
    LinkButton {
        open_screen: None,
        key: key.into(),
        screen,
        text: text.into(),
        text_en: String::new(),
        url: url.into(),
        style: None,
        hidden: false,
        show: sn_domain::bot_layout::Audience::All,
    }
}

fn with_links(links: Vec<LinkButton>, layouts: &[(&str, Rows)]) -> LayoutUpdate {
    LayoutUpdate {
        layouts: layouts
            .iter()
            .map(|(screen, rows)| (screen.to_string(), Some(rows.clone())))
            .collect(),
        links: Some(links),
        ..LayoutUpdate::default()
    }
}

#[tokio::test]
async fn свои_кнопки_добавляются_правятся_и_удаляются_с_записью_в_журнал() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let fresh = ops.view().await.unwrap();
    assert_eq!(fresh.links_max, 8);
    assert_eq!(fresh.link_text_max, 64);
    assert!(fresh.screens.iter().all(|s| s.links.is_empty()));

    let mut site = own(
        "link.site",
        Screen::Menu,
        " Наш  сайт ",
        "t.me/stealth_news",
    );
    site.text_en = "Our site".into();
    let proxy = own(
        "link.proxy",
        Screen::Menu,
        "Прокси Telegram",
        "tg://proxy?server=1.2.3.4&port=443&secret=dd00ff",
    );
    let help = own(
        "link.help",
        Screen::Subscription,
        "Инструкция",
        "https://vpn.example.com/help",
    );
    let menu = rows(&[&["link.site", "menu.btn.support"], &["menu.btn.app"]]);
    let view = ops
        .update(
            &with_links(vec![site, proxy.clone(), help.clone()], &[("menu", menu)]),
            admin,
        )
        .await
        .unwrap();
    let main = screen(&view, Screen::Menu);
    assert!(main.custom);
    assert_eq!(main.rows[0], vec!["link.site", "menu.btn.support"]);
    assert_eq!(main.rows.last(), Some(&vec!["link.proxy".to_string()]));
    assert_eq!(main.links.len(), 2);
    assert_eq!(main.links[0].text, "Наш сайт");
    assert_eq!(main.links[0].url, "https://t.me/stealth_news");
    let sub = screen(&view, Screen::Subscription);
    assert!(!sub.custom);
    assert_eq!(sub.links, vec![help.clone()]);
    assert_eq!(sub.rows.last(), Some(&vec!["link.help".to_string()]));
    assert_eq!(sub.standard.last(), Some(&vec!["link.help".to_string()]));
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(
        details["links_added"],
        json!(["Наш сайт", "Прокси Telegram", "Инструкция"])
    );
    assert!(details.get("links_removed").is_none(), "{details}");
    assert_eq!(details["screens"], json!(["menu"]));

    let mut renamed = screen(&view, Screen::Menu).links[0].clone();
    renamed.text = "Сайт".into();
    let mut hidden = proxy.clone();
    hidden.hidden = true;
    ops.update(&with_links(vec![renamed, hidden, help.clone()], &[]), admin)
        .await
        .unwrap();
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["links_changed"], json!(["Сайт", "Прокси Telegram"]));
    assert!(details.get("links_added").is_none(), "{details}");

    let view = ops
        .update(&with_links(vec![help.clone()], &[]), admin)
        .await
        .unwrap();
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["links_removed"], json!(["Сайт", "Прокси Telegram"]));
    let main = screen(&view, Screen::Menu);
    assert!(main.links.is_empty());
    assert!(
        !main
            .rows
            .concat()
            .iter()
            .any(|key| key.starts_with("link."))
    );
    let stored = services.bot_content().content.layout(Screen::Menu);
    assert_eq!(stored[0], vec!["menu.btn.support"]);
    assert!(!stored.concat().iter().any(|key| key.starts_with("link.")));

    let refused = |link: LinkButton| with_links(vec![link], &[]);
    for (wrong, why) in [
        (
            refused(own("link.x", Screen::Menu, "Сайт", "http://example.com")),
            "Кнопка «Сайт»: нужна ссылка https://",
        ),
        (
            refused(own("link.x", Screen::Menu, "", "https://example.com")),
            "нет надписи",
        ),
        (
            refused(own(
                "menu.btn.buy",
                Screen::Menu,
                "Сайт",
                "https://example.com",
            )),
            "неверный ключ",
        ),
        (
            with_links(
                (0..9)
                    .map(|n| {
                        own(
                            &format!("link.n{n}"),
                            Screen::Menu,
                            "Ссылка",
                            "https://example.com",
                        )
                    })
                    .collect(),
                &[],
            ),
            "не больше 8 своих кнопок",
        ),
        (
            with_links(
                vec![help.clone()],
                &[("menu", rows(&[&["link.help", "menu.btn.support"]]))],
            ),
            "нет кнопки link.help",
        ),
    ] {
        let err = ops.update(&wrong, admin).await.unwrap_err();
        assert_eq!(err.code(), "bot_layout.invalid");
        assert!(err.to_string().contains(why), "{err}");
    }
    assert_eq!(services.bot_content().content.config().links, vec![help]);
    db.cleanup().await;
}

#[tokio::test]
async fn тексты_и_кнопки_не_стирают_свои_кнопки() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let site = own("link.site", Screen::Menu, "Сайт", "https://vpn.example.com");
    services
        .bot_layout()
        .update(&with_links(vec![site.clone()], &[]), admin)
        .await
        .unwrap();
    let texts = crate::bot_content::ContentUpdate {
        texts: BTreeMap::from([(
            "menu.no_subscription".to_string(),
            Some("Пока пусто.".to_string()),
        )]),
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(&texts, admin)
        .await
        .unwrap();
    assert_eq!(services.bot_content().content.config().links, vec![site]);
    db.cleanup().await;
}

fn show(pairs: &[(&str, Audience)]) -> LayoutUpdate {
    LayoutUpdate {
        show: pairs
            .iter()
            .map(|(key, audience)| (key.to_string(), *audience))
            .collect(),
        ..LayoutUpdate::default()
    }
}

fn slot<'v>(view: &'v LayoutView, key: Screen, slot: &str) -> &'v SlotView {
    screen(view, key)
        .slots
        .iter()
        .find(|s| s.key == slot)
        .unwrap()
}

#[tokio::test]
async fn кому_показывать_кнопку_меню_сохраняется_и_пишется_в_журнал() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let fresh = ops.view().await.unwrap();
    assert!(
        fresh
            .screens
            .iter()
            .flat_map(|s| &s.slots)
            .all(|s| s.show == Audience::All)
    );
    let support = slot(&fresh, Screen::Menu, "menu.btn.support");
    for state in [ClientState::New, ClientState::Active, ClientState::Ended] {
        assert!(support.visible(state), "{state:?}");
    }

    let view = ops
        .update(
            &show(&[
                ("menu.btn.support", Audience::Unsubscribed),
                ("menu.btn.balance", Audience::Subscribed),
            ]),
            admin,
        )
        .await
        .unwrap();
    let support = slot(&view, Screen::Menu, "menu.btn.support");
    assert_eq!(support.show, Audience::Unsubscribed);
    assert!(support.visible(ClientState::New));
    assert!(!support.visible(ClientState::Active));
    assert!(!support.visible(ClientState::Ended));
    assert_eq!(
        slot(&view, Screen::Menu, "menu.btn.balance").show,
        Audience::Subscribed
    );
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(details["show_unsubscribed"], json!(["menu.btn.support"]));
    assert_eq!(details["show_subscribed"], json!(["menu.btn.balance"]));
    assert!(details.get("show_all").is_none(), "{details}");

    let texts = crate::bot_content::ContentUpdate {
        buttons: BTreeMap::from([(
            "menu.btn.support".to_string(),
            Some(sn_domain::bot_content::ButtonOverride {
                text: Some("Помощь".into()),
                ..Default::default()
            }),
        )]),
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(&texts, admin)
        .await
        .unwrap();
    let content = &services.bot_content().content;
    assert_eq!(content.label("menu.btn.support", &[]), "Помощь");
    assert_eq!(
        content.audience(Screen::Menu, "menu.btn.support"),
        Audience::Unsubscribed
    );

    let view = ops
        .update(&show(&[("menu.btn.support", Audience::All)]), admin)
        .await
        .unwrap();
    assert_eq!(
        slot(&view, Screen::Menu, "menu.btn.support").show,
        Audience::All
    );
    assert_eq!(
        services.bot_content().content.config().show,
        BTreeMap::from([("menu.btn.balance".to_string(), Audience::Subscribed)])
    );
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["show_all"], json!(["menu.btn.support"]));

    ops.update(&show(&[("menu.btn.balance", Audience::Subscribed)]), admin)
        .await
        .unwrap();
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["show_all"], json!(["menu.btn.support"]));

    for key in [
        "menu.btn.buy",
        "menu.btn.subscription",
        "menu.btn.trial",
        "menu.btn.extend",
        "sub.btn.all",
        "sub.btn.extend",
        "link.site",
        "menu.btn.nope",
    ] {
        let err = ops
            .update(&show(&[(key, Audience::Subscribed)]), admin)
            .await
            .unwrap_err();
        assert_eq!(err.code(), "bot_layout.invalid", "{key}");
        assert!(
            err.to_string()
                .contains("нельзя выбрать, кому её показывать"),
            "{err}"
        );
    }

    let mut site = own("link.site", Screen::Menu, "Сайт", "https://vpn.example.com");
    site.show = Audience::Unsubscribed;
    let view = ops
        .update(&with_links(vec![site], &[]), admin)
        .await
        .unwrap();
    assert_eq!(
        screen(&view, Screen::Menu).links[0].show,
        Audience::Unsubscribed
    );
    assert_eq!(
        services
            .bot_content()
            .content
            .audience(Screen::Menu, "link.site"),
        Audience::Unsubscribed
    );
    let mut help = own(
        "link.help",
        Screen::Subscription,
        "Инструкция",
        "https://vpn.example.com/help",
    );
    help.show = Audience::Subscribed;
    let err = ops
        .update(&with_links(vec![help], &[]), admin)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("кому показывать, можно только в главном меню"),
        "{err}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn все_подписки_видны_при_двух_подписках_и_скрываются() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let view = ops.view().await.unwrap();
    let all = slot(&view, Screen::Subscription, "sub.btn.all");
    assert!(all.hideable);
    assert!(!all.hidden);
    assert_eq!(all.when, "Если у клиента две подписки или больше");
    assert!(
        all.off
            .as_deref()
            .is_some_and(|off| off.contains("Несколько подписок у клиента")),
        "{:?}",
        all.off
    );

    services
        .settings_ops()
        .update_multi_subscriptions(
            &sn_domain::settings::MultiSubscriptions {
                enabled: true,
                ..Default::default()
            },
            admin,
        )
        .await
        .unwrap();
    let view = ops.view().await.unwrap();
    let all = slot(&view, Screen::Subscription, "sub.btn.all");
    assert_eq!(all.off, None);
    assert!(all.visible(ClientState::Active));

    let hide = LayoutUpdate {
        hidden: BTreeMap::from([("sub.btn.all".to_string(), true)]),
        ..LayoutUpdate::default()
    };
    let view = ops.update(&hide, admin).await.unwrap();
    let all = slot(&view, Screen::Subscription, "sub.btn.all");
    assert!(all.hidden);
    assert!(!all.visible(ClientState::Active));
    assert!(
        services
            .bot_content()
            .content
            .button("sub.btn.all", &[])
            .is_none()
    );
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["hidden"], json!(["sub.btn.all"]));
    db.cleanup().await;
}

#[tokio::test]
async fn команды_включаются_отдельно_и_не_стираются() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let before = serde_json::to_value(services.bot_content().content.config()).unwrap();
    assert!(before.get("commands").is_none());
    let view = ops.view().await.unwrap();
    assert!(!view.commands.on);
    assert_eq!(view.commands.off, None);
    services
        .settings_ops()
        .toggle_module(ModuleId::Referral, false, admin)
        .await
        .unwrap();
    let view = ops.view().await.unwrap();
    assert!(view.commands.off.unwrap().contains("«Рефералы» выключен"));
    let set = |on: bool| LayoutUpdate {
        commands: Some(on),
        ..LayoutUpdate::default()
    };

    let view = ops.update(&set(true), admin).await.unwrap();
    assert!(view.commands.on);
    assert!(services.bot_content().content.commands());
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(details["bot_commands"], json!(true));
    ops.update(&mode(MenuMode::Classic), admin).await.unwrap();
    assert!(services.bot_content().content.commands());

    let view = ops.update(&set(false), admin).await.unwrap();
    assert!(!view.commands.on);
    let after = serde_json::to_value(services.bot_content().content.config()).unwrap();
    assert!(after.get("commands").is_none());
    db.cleanup().await;
}

#[tokio::test]
async fn вопрос_продлить_или_новая_включается_отдельно_и_не_стирается() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let before = serde_json::to_value(services.bot_content().content.config()).unwrap();
    assert!(before.get("buy_ask").is_none());
    let view = ops.view().await.unwrap();
    assert!(!view.buy.ask);
    assert!(view.buy.off.unwrap().contains("только одна подписка"));
    let ask = |on: bool| LayoutUpdate {
        buy_ask: Some(on),
        ..LayoutUpdate::default()
    };

    let view = ops.update(&ask(true), admin).await.unwrap();
    assert!(view.buy.ask);
    assert!(services.bot_content().content.buy_ask());
    let (action, details) = last_audit(&services).await;
    assert_eq!(action, "settings.bot_layout");
    assert_eq!(details["bot_buy_ask"], json!(true));

    let texts = crate::bot_content::ContentUpdate {
        texts: BTreeMap::from([("buy.ask".to_string(), Some("Что оформляем?".to_string()))]),
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(&texts, admin)
        .await
        .unwrap();
    ops.update(&mode(MenuMode::Classic), admin).await.unwrap();
    assert!(services.bot_content().content.buy_ask());

    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                sn_domain::settings::keys::MULTI_SUBSCRIPTIONS,
                &json!({ "enabled": true }),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    assert_eq!(ops.view().await.unwrap().buy.off, None);

    let view = ops.update(&ask(false), admin).await.unwrap();
    assert!(!view.buy.ask);
    let after = serde_json::to_value(services.bot_content().content.config()).unwrap();
    assert!(after.get("buy_ask").is_none());
    db.cleanup().await;
}

async fn referral_terms(services: &Services, draft: serde_json::Value) {
    use sn_modules::catalog::referral::terms;
    let draft: terms::TermsDraft = serde_json::from_value(draft).unwrap();
    let mut tx = services.store().begin().await.unwrap();
    terms::save(&mut tx, &draft, None).await.unwrap();
    tx.commit().await.unwrap();
}

async fn referral_config(services: &Services, config: serde_json::Value) {
    let mut conn = services.store().conn().await.unwrap();
    conn.modules()
        .set_config(ModuleId::Referral.as_str(), &config, None)
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

#[tokio::test]
async fn реферальный_экран_в_раскладке_и_кнопка_которую_включают_отдельно() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    let view = ops.view().await.unwrap();
    let standard = screen(&view, Screen::Referral);
    assert_eq!(standard.rows, Screen::Referral.standard(1));
    assert!(!standard.custom);
    let buy = slot(&view, Screen::Referral, "ref.btn.buy");
    assert!(buy.hidden && buy.hideable);
    assert_eq!(buy.text, "Купить или продлить");
    assert!(!buy.visible(ClientState::Active));
    let share = slot(&view, Screen::Referral, "ref.btn.share");
    assert!(share.hideable && !share.hidden);
    assert_eq!(share.kind, Kind::Link);
    let cancel = slot(&view, Screen::Referral, "ref.btn.cancel_withdrawal");
    assert_eq!(cancel.text, "Отменить заявку №12");
    assert!(!cancel.hideable);
    assert_eq!(view.referral.levels, [30, 10, 10]);
    assert_eq!(view.referral.off, None);
    assert!(!view.referral.withdraw_always);

    let help = own(
        "link.help",
        Screen::Referral,
        "Инструкции",
        "https://example.com/help",
    );
    let change = LayoutUpdate {
        layouts: BTreeMap::from([(
            "referral".to_string(),
            Some(rows(&[
                &["ref.btn.share", "link.help"],
                &["ref.btn.buy"],
                &["ref.btn.withdraw"],
            ])),
        )]),
        hidden: BTreeMap::from([("ref.btn.buy".to_string(), false)]),
        links: Some(vec![help.clone()]),
        withdraw_always: Some(true),
        ..LayoutUpdate::default()
    };
    let view = ops.update(&change, admin).await.unwrap();
    let saved = screen(&view, Screen::Referral);
    assert_eq!(
        saved.rows,
        rows(&[
            &["ref.btn.share", "link.help"],
            &["ref.btn.buy"],
            &["ref.btn.withdraw"],
            &["ref.btn.cancel_withdrawal"],
            &["ref.btn.transfer"],
            &["common.btn.menu"],
        ])
    );
    assert_eq!(saved.links, vec![help]);
    assert!(slot(&view, Screen::Referral, "ref.btn.buy").visible(ClientState::Active));
    assert!(view.referral.withdraw_always);
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["shown"], json!(["ref.btn.buy"]));
    assert_eq!(details["screens"], json!(["referral"]));
    assert_eq!(details["links_added"], json!(["Инструкции"]));
    assert_eq!(details["bot_withdraw_always"], json!(true));
    let stored = serde_json::to_value(services.bot_content().content.config()).unwrap();
    assert!(stored.get("links").is_none_or(|l| l == &json!([])));
    assert_eq!(stored["screen_links"][0]["key"], "link.help");

    let texts = crate::bot_content::ContentUpdate {
        texts: BTreeMap::from([(
            "ref.screen".to_string(),
            Some("Доход: {income1}".to_string()),
        )]),
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(&texts, admin)
        .await
        .unwrap();
    let view = ops.view().await.unwrap();
    assert_eq!(view.texts["ref.screen"], "Доход: {income1}");
    assert_eq!(screen(&view, Screen::Referral).links.len(), 1);
    assert!(!slot(&view, Screen::Referral, "ref.btn.buy").hidden);

    let back = LayoutUpdate {
        layouts: BTreeMap::from([("referral".to_string(), None)]),
        hidden: BTreeMap::from([("ref.btn.buy".to_string(), true)]),
        links: Some(Vec::new()),
        withdraw_always: Some(false),
        ..LayoutUpdate::default()
    };
    let view = ops.update(&back, admin).await.unwrap();
    assert_eq!(
        screen(&view, Screen::Referral).rows,
        Screen::Referral.standard(1)
    );
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["hidden"], json!(["ref.btn.buy"]));
    assert_eq!(details["links_removed"], json!(["Инструкции"]));
    let stored = serde_json::to_value(services.bot_content().content.config()).unwrap();
    for field in ["added", "screen_links", "withdraw_always", "layouts"] {
        assert!(stored.get(field).is_none(), "{field}: {stored}");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn реферальный_экран_объясняет_почему_кнопок_не_видно() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_layout();
    referral_terms(
        &services,
        json!({ "model": "gift", "gift": { "kind": "days", "days": 14 } }),
    )
    .await;
    let view = ops.view().await.unwrap();
    assert_eq!(
        view.referral.gift.as_deref(),
        Some("14\u{a0}дней к подписке")
    );
    assert!(view.referral.skip_promo);
    assert!(view.referral.off.unwrap().contains("даётся подарок"));
    referral_terms(&services, json!({ "model": "percent" })).await;

    referral_config(&services, json!({ "withdraw_min": "3" })).await;
    let label = crate::bot_content::ContentUpdate {
        buttons: BTreeMap::from([(
            "ref.btn.withdraw".to_string(),
            Some(catalog::ButtonOverride {
                text: Some("Заявка на вывод (от {min_withdrawal})".into()),
                ..Default::default()
            }),
        )]),
        ..Default::default()
    };
    services
        .bot_content_ops()
        .update_content(&label, admin)
        .await
        .unwrap();
    let view = ops.view().await.unwrap();
    assert_eq!(view.referral.minimum.as_deref(), Some("$3.00"));
    assert_eq!(
        slot(&view, Screen::Referral, "ref.btn.withdraw").text,
        "Заявка на вывод (от $3.00)"
    );

    referral_config(&services, json!({ "withdrawals": "false" })).await;
    let view = ops.view().await.unwrap();
    let withdraw = slot(&view, Screen::Referral, "ref.btn.withdraw");
    assert!(withdraw.shown.is_empty());
    assert!(withdraw.off.as_deref().unwrap().contains("Вывод выключен"));
    assert_eq!(
        slot(&view, Screen::Referral, "ref.btn.share").shown,
        vec![ClientState::Active]
    );

    services
        .settings_ops()
        .toggle_module(ModuleId::Referral, false, admin)
        .await
        .unwrap();
    let view = ops.view().await.unwrap();
    assert!(
        view.referral
            .off
            .unwrap()
            .contains("Модуль «Рефералы» выключен")
    );
    assert!(
        slot(&view, Screen::Referral, "ref.btn.share")
            .shown
            .is_empty()
    );
    db.cleanup().await;
}

#[tokio::test]
async fn тексты_и_кнопки_показывают_образец_и_включают_дополнительную_кнопку() {
    let Some((db, services, admin)) = setup().await else {
        return;
    };
    let ops = services.bot_content_ops();
    let button = |view: &crate::bot_content::ContentView| {
        view.entries
            .iter()
            .find(|e| e.key == "ref.btn.buy")
            .cloned()
            .unwrap()
    };
    let view = ops.content().await.unwrap();
    let samples = BTreeMap::from([
        ("ref.screen", "{income2}"),
        ("bal.screen", "{referral_balance}"),
        ("sub.list_item", "{validity}"),
    ]);
    for (key, placeholder) in &samples {
        let entry = view.entries.iter().find(|e| e.key == *key).unwrap();
        for sample in [entry.sample, entry.sample_en] {
            assert!(sample.unwrap().contains(*placeholder), "{key}");
        }
    }
    assert!(
        view.entries.iter().all(|e| {
            samples.contains_key(e.key) || (e.sample.is_none() && e.sample_en.is_none())
        })
    );
    let buy = button(&view);
    assert!(buy.extra && buy.optional);
    assert!(buy.button.unwrap().hidden);

    let change = |value: Option<serde_json::Value>| crate::bot_content::ContentUpdate {
        buttons: BTreeMap::from([(
            "ref.btn.buy".to_string(),
            value.map(|v| serde_json::from_value(v).unwrap()),
        )]),
        ..Default::default()
    };
    let view = ops
        .update_content(
            &change(Some(json!({ "text": "Продлить доступ", "hidden": true }))),
            admin,
        )
        .await
        .unwrap();
    let buy = button(&view).button.unwrap();
    assert_eq!(
        (buy.text.as_deref(), buy.hidden),
        (Some("Продлить доступ"), true)
    );
    let view = ops
        .update_content(&change(Some(json!({ "text": "Продлить доступ" }))), admin)
        .await
        .unwrap();
    assert!(!button(&view).button.unwrap().hidden);
    assert_eq!(
        services.bot_content().content.label("ref.btn.buy", &[]),
        "Продлить доступ"
    );
    let (_, details) = last_audit(&services).await;
    assert_eq!(details["buttons"], json!(["ref.btn.buy"]));
    let view = ops.update_content(&change(None), admin).await.unwrap();
    assert!(button(&view).button.unwrap().hidden);
    assert_eq!(
        services.bot_content().content.config(),
        &catalog::ContentConfig::default()
    );
    db.cleanup().await;
}
