use super::layout::{keyboard, owner, subscribe};
use super::reference::{english, modules};
use super::*;
use crate::media::picture;
use sn_domain::bot_content::{ImageSlot, Section};
use sn_domain::bot_layout::Screen as LayoutScreen;
use sn_domain::ids::{SubscriptionId, TariffId};
use sn_domain::module::ModuleId;
use sn_domain::tariff_texts::{TariffText, TariffTexts};
use sn_services::bot_layout::LayoutUpdate;

fn text(ru: &str, en: &str) -> TariffText {
    TariffText {
        ru: ru.into(),
        en: en.into(),
    }
}

async fn tariff_of(db: &TestDb, id: SubscriptionId) -> TariffId {
    let mut conn = db.store.conn().await.unwrap();
    conn.subscriptions()
        .get(id)
        .await
        .unwrap()
        .tariff_id
        .unwrap()
}

async fn put(db: &TestDb, id: TariffId, texts: &TariffTexts) {
    let mut conn = db.store.conn().await.unwrap();
    conn.settings()
        .set_tariff_texts(id, texts, None)
        .await
        .unwrap();
}

async fn commands(services: &Services, on: bool) {
    let admin = owner(services).await;
    let update = LayoutUpdate {
        commands: Some(on),
        ..LayoutUpdate::default()
    };
    services.bot_layout().update(&update, admin).await.unwrap();
}

async fn listed(server: &MockServer, services: &Services) -> Vec<Vec<String>> {
    let before = server.received_requests().await.unwrap().len();
    let api = TelegramApi::new(&server.uri(), TOKEN, None);
    crate::sync_commands(&api, services, &mut None, &mut None).await;
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .skip(before)
        .filter(|r| r.url.path().ends_with("/setMyCommands"))
        .map(|r| {
            let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
            body["commands"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    format!(
                        "{} {}",
                        c["command"].as_str().unwrap(),
                        c["description"].as_str().unwrap()
                    )
                })
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn кнопка_локаций_видна_только_с_текстом_и_открывает_его() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 9_301, "/start")).await;
    let client = client_of(&services, 9_301).await.unwrap();
    let sub = subscribe(&db, client.id).await;
    let tariff = tariff_of(&db, sub).await;
    let card = format!("sub:{sub}");
    let open = format!("loc:{sub}");

    handle_update(&ctx, callback_update(2, 9_301, &card)).await;
    let plain = (last_text(&server).await, keyboard(&server).await);
    assert!(!plain.1.concat().contains(&open), "{:?}", plain.1);
    put(
        &db,
        tariff,
        &TariffTexts {
            bot: text("Описание для бота", ""),
            site: text("Описание для сайта", ""),
            ..TariffTexts::default()
        },
    )
    .await;
    handle_update(&ctx, callback_update(3, 9_301, &card)).await;
    assert_eq!(
        (last_text(&server).await, keyboard(&server).await),
        plain,
        "без текста «Локации» карточка прежняя"
    );
    handle_update(&ctx, callback_update(4, 9_301, &open)).await;
    assert_eq!(
        (last_text(&server).await, keyboard(&server).await),
        plain,
        "нажатие в старом сообщении возвращает карточку"
    );

    put(
        &db,
        tariff,
        &TariffTexts {
            locations: text("<b>Европа</b>\nХельсинки и Вена", "<b>Europe</b>"),
            ..TariffTexts::default()
        },
    )
    .await;
    handle_update(&ctx, callback_update(5, 9_301, &card)).await;
    assert_eq!(last_text(&server).await, plain.0);
    let rows = keyboard(&server).await;
    let mut expected = plain.1.clone();
    expected.insert(1, vec![open.clone()]);
    assert_eq!(rows, expected);
    assert!(last_labels(&server).await.contains(&"Локации".to_string()));
    handle_update(&ctx, callback_update(6, 9_301, &open)).await;
    assert_eq!(
        last_text(&server).await,
        "<b>Локации</b>\n\n<b>Европа</b>\nХельсинки и Вена"
    );
    assert_eq!(
        keyboard(&server).await,
        vec![vec![card.clone(), "m".into()]]
    );

    english(&services, owner(&services).await).await;
    services
        .clients()
        .set_locale(client.id, sn_domain::client::Locale::En)
        .await
        .unwrap();
    handle_update(&ctx, callback_update(7, 9_301, &open)).await;
    assert_eq!(
        last_text(&server).await,
        "<b>Locations</b>\n\n<b>Europe</b>"
    );

    handle_update(&ctx, text_update(8, 9_302, "/start")).await;
    handle_update(&ctx, callback_update(9, 9_302, &open)).await;
    let stranger = last_text(&server).await;
    assert!(!stranger.contains("Европа"), "{stranger}");
    assert!(!stranger.contains("Europe"), "{stranger}");
    db.cleanup().await;
}

#[tokio::test]
async fn место_кнопки_локаций_меняется_а_сохранённый_порядок_остаётся() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 9_303, "/start")).await;
    let client = client_of(&services, 9_303).await.unwrap();
    let sub = subscribe(&db, client.id).await;
    let tariff = tariff_of(&db, sub).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.settings()
            .set(
                sn_services::bot_content::CONTENT_KEY,
                &serde_json::json!({ "layouts": { "subscription": [
                    ["sub.btn.extend", "sub.btn.devices"], ["common.btn.menu"], ["sub.btn.reissue"]
                ] } }),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let card = format!("sub:{sub}");
    handle_update(&ctx, callback_update(2, 9_303, &card)).await;
    let saved = keyboard(&server).await;
    assert_eq!(
        saved,
        vec![
            vec![format!("buy:{sub}"), format!("dev:{sub}")],
            vec!["m".to_string()],
            vec![format!("rei:{sub}")],
        ]
    );
    let locations = TariffTexts {
        locations: text("Хельсинки", ""),
        ..TariffTexts::default()
    };
    put(&db, tariff, &locations).await;
    let view = services.bot_layout().view().await.unwrap();
    let screen = view
        .screens
        .iter()
        .find(|s| s.key == LayoutScreen::Subscription)
        .unwrap();
    let slot = screen
        .slots
        .iter()
        .find(|s| s.key == "sub.btn.locations")
        .unwrap();
    assert_eq!(slot.off, None);
    let update = LayoutUpdate {
        layouts: std::collections::BTreeMap::from([(
            "subscription".to_string(),
            Some(vec![
                vec!["sub.btn.locations".to_string(), "sub.btn.extend".into()],
                vec!["common.btn.menu".into()],
            ]),
        )]),
        ..LayoutUpdate::default()
    };
    services.bot_layout().update(&update, admin).await.unwrap();
    handle_update(&ctx, callback_update(3, 9_303, &card)).await;
    assert_eq!(
        keyboard(&server).await[0],
        [format!("loc:{sub}"), format!("buy:{sub}")]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn описание_для_бота_заменяет_общее_только_у_своего_тарифа() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 9_304, "/start")).await;
    let client = client_of(&services, 9_304).await.unwrap();
    let sub = subscribe(&db, client.id).await;
    let tariff = tariff_of(&db, sub).await;
    let buy = format!("t:{tariff}");
    let site = TariffTexts {
        site: text("Текст сайта", ""),
        locations: text("Хельсинки", ""),
        ..TariffTexts::default()
    };
    handle_update(&ctx, callback_update(2, 9_304, "buy")).await;
    handle_update(&ctx, callback_update(3, 9_304, &buy)).await;
    let before = last_text(&server).await;
    put(&db, tariff, &site).await;
    handle_update(&ctx, callback_update(4, 9_304, &buy)).await;
    assert_eq!(last_text(&server).await, before);
    let bot = TariffTexts {
        bot: text("Текст <b>бота</b>", ""),
        ..site
    };
    put(&db, tariff, &bot).await;
    handle_update(&ctx, callback_update(5, 9_304, &buy)).await;
    let after = last_text(&server).await;
    assert!(after.contains("Текст <b>бота</b>"), "{after}");
    assert!(!after.contains("Текст сайта"), "{after}");
    assert_eq!(after.replace("\nТекст <b>бота</b>", ""), before);
    db.cleanup().await;
}

#[tokio::test]
async fn длинный_текст_локаций_уходит_без_картинки_раздела() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 9_305, "/start")).await;
    let client = client_of(&services, 9_305).await.unwrap();
    let sub = subscribe(&db, client.id).await;
    let tariff = tariff_of(&db, sub).await;
    let locations = TariffTexts {
        locations: text(&"я".repeat(sn_domain::tariff_texts::LOCATIONS_MAX), ""),
        ..TariffTexts::default()
    };
    put(&db, tariff, &locations).await;
    handle_update(&ctx, callback_update(2, 9_305, &format!("loc:{sub}"))).await;
    let long = last_text(&server).await;
    assert!(long.ends_with(&locations.locations.ru), "{long}");
    let mut content = (*services.bot_content()).clone();
    content
        .versions
        .insert(ImageSlot::Common, "картинка".to_string());
    let of = |text: &str| crate::handler::Screen::new(text).section(Section::Subscription);
    assert!(picture(&content, &of("Коротко")).is_some());
    assert!(picture(&content, &of(&long)).is_none());
    db.cleanup().await;
}

#[tokio::test]
async fn выключенные_команды_ведут_в_главное_меню_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    modules(&services, &[ModuleId::Referral], true).await;
    handle_update(&ctx, text_update(1, 9_306, "/start")).await;
    let client = client_of(&services, 9_306).await.unwrap();
    subscribe(&db, client.id).await;
    handle_update(&ctx, text_update(2, 9_306, "/unknown")).await;
    let menu = (last_text(&server).await, keyboard(&server).await);
    for (update, command) in [(3, "/subscriptions"), (4, "/referral")] {
        handle_update(&ctx, text_update(update, 9_306, command)).await;
        assert_eq!(
            (last_text(&server).await, keyboard(&server).await),
            menu,
            "{command}"
        );
    }
    assert_eq!(
        listed(&server, &services).await,
        vec![vec![
            "start Главное меню".to_string(),
            "paysupport Вопросы по оплате звёздами".into()
        ]]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn включённые_команды_открывают_свои_разделы() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    commands(&services, true).await;
    modules(&services, &[ModuleId::Referral], false).await;
    handle_update(&ctx, text_update(1, 9_307, "/start")).await;
    let menu = (last_text(&server).await, keyboard(&server).await);
    let client = client_of(&services, 9_307).await.unwrap();

    handle_update(&ctx, text_update(2, 9_307, "/referral")).await;
    assert_eq!(
        (last_text(&server).await, keyboard(&server).await),
        menu,
        "модуль «Рефералы» выключен"
    );
    assert_eq!(
        listed(&server, &services).await,
        vec![vec![
            "start Главное меню".to_string(),
            "subscriptions Мои подписки".into(),
            "paysupport Вопросы по оплате звёздами".into()
        ]]
    );

    handle_update(&ctx, text_update(3, 9_307, "/subscriptions")).await;
    let typed = (last_text(&server).await, keyboard(&server).await);
    handle_update(&ctx, callback_update(4, 9_307, "subs")).await;
    assert_eq!(typed, (last_text(&server).await, keyboard(&server).await));
    assert_ne!(typed, menu);
    let sub = subscribe(&db, client.id).await;
    handle_update(
        &ctx,
        text_update(5, 9_307, "/subscriptions@stealth_test_bot"),
    )
    .await;
    assert!(
        keyboard(&server)
            .await
            .concat()
            .contains(&format!("buy:{sub}"))
    );

    modules(&services, &[ModuleId::Referral], true).await;
    handle_update(&ctx, text_update(6, 9_307, "/referral")).await;
    let typed = (last_text(&server).await, keyboard(&server).await);
    handle_update(&ctx, callback_update(7, 9_307, "x:referral")).await;
    assert_eq!(typed, (last_text(&server).await, keyboard(&server).await));
    english(&services, owner(&services).await).await;
    let lists = listed(&server, &services).await;
    assert_eq!(
        lists[0],
        [
            "start Main menu",
            "subscriptions My subscriptions",
            "referral Invite a friend",
            "language Language",
            "paysupport Questions about paying with Stars"
        ]
    );
    assert_eq!(
        lists[1],
        [
            "start Главное меню",
            "subscriptions Мои подписки",
            "referral Пригласить друга",
            "language Язык",
            "paysupport Вопросы по оплате звёздами"
        ]
    );
    db.cleanup().await;
}
