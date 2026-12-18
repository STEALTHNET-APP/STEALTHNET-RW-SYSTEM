use super::*;
use chrono::{Duration, Utc};
use sn_domain::bot_layout::{ROW_MAX, Rows};
use sn_domain::ids::{AdminId, RemnaUserId, SquadId};
use sn_domain::module::ModuleId;
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_services::bot_content::CONTENT_KEY;
use sn_services::bot_layout::{ClientState, LayoutUpdate};
use sn_store::NewSubscription;
use std::collections::{BTreeMap, BTreeSet};

fn rows(raw: &[&[&str]]) -> Rows {
    raw.iter()
        .map(|row| row.iter().map(|k| k.to_string()).collect())
        .collect()
}

pub(super) async fn owner(services: &Services) -> AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-раскладки")
        .await
        .unwrap()
        .0
}

async fn save(services: &Services, admin: AdminId, screen: &str, layout: Option<Rows>) {
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                layouts: BTreeMap::from([(screen.to_string(), layout)]),
                hidden: BTreeMap::new(),
                menu_mode: None,
                links: None,
                show: BTreeMap::new(),
                connect: None,
                buy_ask: None,
                commands: None,
                withdraw_always: None,
            },
            admin,
        )
        .await
        .unwrap();
}

async fn put_content(services: &Services, value: serde_json::Value) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(CONTENT_KEY, &value, None)
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

pub(super) async fn keyboard(server: &MockServer) -> Vec<Vec<String>> {
    sent(server)
        .await
        .last()
        .and_then(|b| b["reply_markup"]["inline_keyboard"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            row.as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|b| {
                    b["callback_data"]
                        .as_str()
                        .or_else(|| b["url"].as_str())
                        .or_else(|| b["web_app"]["url"].as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .collect()
}

async fn enable(services: &Services, modules: &[ModuleId]) {
    for module in modules {
        services
            .modules()
            .set_enabled(services.store(), *module, true, None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

pub(super) async fn subscribe(db: &TestDb, client_id: ClientId) -> sn_domain::ids::SubscriptionId {
    subscribe_as(db, client_id, 91).await
}

async fn subscribe_as(
    db: &TestDb,
    client_id: ClientId,
    remna: i64,
) -> sn_domain::ids::SubscriptionId {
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
                username: format!("morozov_a_{remna}"),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    conn.subscriptions()
        .apply_mirror(
            subscription.id,
            &RemnaMirror {
                status: Some(SubscriptionStatus::Active),
                expire_at: Some(Utc::now() + Duration::days(20)),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
    subscription.id
}

#[tokio::test]
async fn раскладка_главного_меню_применяется_в_боте() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    enable(&services, &[ModuleId::Gifts, ModuleId::Referral]).await;
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 610, "/start")).await;
    let standard = keyboard(&server).await;
    assert!(standard.iter().all(|row| row.len() == 1), "{standard:?}");
    let flat: Vec<String> = standard.concat();
    assert!(flat.contains(&"x:gifts".to_string()), "{flat:?}");
    save(
        &services,
        admin,
        "menu",
        Some(rows(&[
            &["menu.btn.support", "menu.btn.buy"],
            &[
                "menu.btn.referral",
                "menu.btn.subscription",
                "menu.btn.gifts",
            ],
        ])),
    )
    .await;
    handle_update(&ctx, text_update(2, 610, "/start")).await;
    let arranged = keyboard(&server).await;
    assert_eq!(arranged[0], vec!["sup", "buy"]);
    assert_eq!(arranged[1], vec!["x:referral", "x:gifts"]);
    assert!(
        arranged[2..].iter().all(|row| row.len() == 1),
        "{arranged:?}"
    );
    let rest: Vec<String> = flat
        .iter()
        .filter(|data| !["sup", "buy", "x:referral", "x:gifts"].contains(&data.as_str()))
        .cloned()
        .collect();
    assert_eq!(arranged[2..].concat(), rest);
    db.cleanup().await;
}

#[tokio::test]
async fn новая_кнопка_не_теряется_а_удалённая_пропускается() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 611, "/start")).await;
    let standard: Vec<String> = keyboard(&server).await.concat();
    put_content(
        &services,
        serde_json::json!({
            "layouts": {
                "menu": [["menu.btn.removed_long_ago", "menu.btn.support"], ["menu.btn.buy"]]
            }
        }),
    )
    .await;
    handle_update(&ctx, text_update(2, 611, "/start")).await;
    let arranged = keyboard(&server).await;
    assert_eq!(arranged[0], vec!["sup"]);
    assert_eq!(arranged[1], vec!["buy"]);
    let tail: Vec<String> = standard
        .iter()
        .filter(|data| *data != "sup" && *data != "buy")
        .cloned()
        .collect();
    assert!(!tail.is_empty());
    assert_eq!(arranged[2..].concat(), tail);
    assert!(arranged[2..].iter().all(|row| row.len() == 1));
    let shown: BTreeSet<String> = arranged.concat().into_iter().collect();
    let before: BTreeSet<String> = standard.into_iter().collect();
    assert_eq!(shown, before);
    db.cleanup().await;
}

#[tokio::test]
async fn в_ряду_бота_не_больше_трёх_кнопок() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    enable(&services, &[ModuleId::Gifts, ModuleId::Referral]).await;
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 612, "/start")).await;
    let standard: BTreeSet<String> = keyboard(&server).await.concat().into_iter().collect();
    let all: Vec<&str> = sn_domain::bot_layout::MENU.iter().map(|s| s.key).collect();
    put_content(
        &services,
        serde_json::json!({ "layouts": { "menu": [all] } }),
    )
    .await;
    handle_update(&ctx, text_update(2, 612, "/start")).await;
    let arranged = keyboard(&server).await;
    assert!(
        arranged.iter().all(|row| row.len() <= ROW_MAX),
        "{arranged:?}"
    );
    assert_eq!(arranged[0].len(), ROW_MAX, "{arranged:?}");
    let shown: BTreeSet<String> = arranged.concat().into_iter().collect();
    assert_eq!(shown, standard);
    let crowded = services
        .bot_layout()
        .update(
            &LayoutUpdate {
                layouts: BTreeMap::from([(
                    "menu".to_string(),
                    Some(rows(&[&[
                        "menu.btn.buy",
                        "menu.btn.support",
                        "menu.btn.promo",
                        "menu.btn.gifts",
                    ]])),
                )]),
                hidden: BTreeMap::new(),
                menu_mode: None,
                links: None,
                show: BTreeMap::new(),
                connect: None,
                buy_ask: None,
                commands: None,
                withdraw_always: None,
            },
            admin,
        )
        .await;
    assert!(crowded.is_err());
    db.cleanup().await;
}

#[tokio::test]
async fn вернуть_как_было_возвращает_стандартный_порядок() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 613, "/start")).await;
    let standard = keyboard(&server).await;
    save(
        &services,
        admin,
        "menu",
        Some(rows(&[&[
            "menu.btn.support",
            "menu.btn.buy",
            "menu.btn.promo",
        ]])),
    )
    .await;
    handle_update(&ctx, text_update(2, 613, "/start")).await;
    assert_ne!(keyboard(&server).await, standard);
    save(&services, admin, "menu", None).await;
    handle_update(&ctx, text_update(3, 613, "/start")).await;
    assert_eq!(keyboard(&server).await, standard);
    db.cleanup().await;
}

#[tokio::test]
async fn раскладка_экрана_подписки_применяется_в_боте() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 614, "/start")).await;
    let client = client_of(&services, 614).await.unwrap();
    let id = subscribe(&db, client.id).await;
    handle_update(&ctx, callback_update(2, 614, "subs")).await;
    let standard = keyboard(&server).await;
    assert_eq!(
        standard,
        vec![
            vec![format!("dev:{id}")],
            vec![format!("rei:{id}")],
            vec![format!("buy:{id}")],
            vec!["m".to_string()],
        ]
    );
    save(
        &services,
        admin,
        "subscription",
        Some(rows(&[
            &["common.btn.menu", "sub.btn.extend"],
            &["sub.btn.devices"],
        ])),
    )
    .await;
    handle_update(&ctx, callback_update(3, 614, "subs")).await;
    assert_eq!(
        keyboard(&server).await,
        vec![
            vec!["m".to_string(), format!("buy:{id}")],
            vec![format!("dev:{id}")],
            vec![format!("rei:{id}")],
        ]
    );
    subscribe_as(&db, client.id, 92).await;
    handle_update(&ctx, callback_update(4, 614, &format!("sub:{id}"))).await;
    assert_eq!(
        keyboard(&server).await,
        vec![
            vec!["m".to_string(), format!("buy:{id}")],
            vec![format!("dev:{id}")],
            vec![format!("rei:{id}")],
            vec!["subs".to_string()],
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn продлить_на_экране_подписки_скрывается_а_в_меню_остаётся() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 619, "/start")).await;
    let client = client_of(&services, 619).await.unwrap();
    let id = subscribe(&db, client.id).await;
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                hidden: BTreeMap::from([("sub.btn.extend".to_string(), true)]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, callback_update(2, 619, "subs")).await;
    assert_eq!(
        keyboard(&server).await,
        vec![
            vec![format!("dev:{id}")],
            vec![format!("rei:{id}")],
            vec!["m".to_string()],
        ]
    );
    handle_update(&ctx, text_update(3, 619, "/start")).await;
    let menu = keyboard(&server).await.concat();
    assert!(menu.contains(&"buy".to_string()), "{menu:?}");
    let refused = services
        .bot_layout()
        .update(
            &LayoutUpdate {
                hidden: BTreeMap::from([("menu.btn.extend".to_string(), true)]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await;
    assert!(refused.is_err());
    handle_update(&ctx, text_update(4, 619, "/start")).await;
    assert!(
        keyboard(&server)
            .await
            .concat()
            .contains(&"buy".to_string())
    );
    db.cleanup().await;
}

#[tokio::test]
async fn все_подписки_только_при_двух_живых_подписках_и_скрываются() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    assert!(!services.settings().multi_subscriptions);
    handle_update(&ctx, text_update(1, 617, "/start")).await;
    let client = client_of(&services, 617).await.unwrap();
    let first = subscribe_as(&db, client.id, 171).await;
    handle_update(&ctx, callback_update(2, 617, &format!("sub:{first}"))).await;
    let one = keyboard(&server).await.concat();
    assert!(!one.contains(&"subs".to_string()), "{one:?}");
    assert!(one.contains(&"m".to_string()), "{one:?}");

    let second = subscribe_as(&db, client.id, 172).await;
    handle_update(&ctx, callback_update(3, 617, &format!("sub:{first}"))).await;
    let two = keyboard(&server).await;
    assert_eq!(
        two.last(),
        Some(&vec!["subs".to_string(), "m".to_string()]),
        "{two:?}"
    );

    let mut conn = db.store.conn().await.unwrap();
    sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
        .bind(second.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    handle_update(&ctx, callback_update(4, 617, &format!("sub:{first}"))).await;
    let ended = keyboard(&server).await.concat();
    assert!(!ended.contains(&"subs".to_string()), "{ended:?}");

    subscribe_as(&db, client.id, 173).await;
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                hidden: BTreeMap::from([("sub.btn.all".to_string(), true)]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, callback_update(5, 617, &format!("sub:{first}"))).await;
    let hidden = keyboard(&server).await;
    assert!(!hidden.concat().contains(&"subs".to_string()), "{hidden:?}");
    assert_eq!(hidden.last(), Some(&vec!["m".to_string()]), "{hidden:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn кому_показывать_кнопки_главного_меню() {
    use sn_domain::bot_layout::{Audience, LinkButton, Screen as LayoutScreen};
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    enable(&services, &[ModuleId::Referral]).await;
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 618, "/start")).await;
    let before = keyboard(&server).await.concat();
    for key in ["sup", "x:referral"] {
        assert!(before.contains(&key.to_string()), "{before:?}");
    }
    let link = |key: &str, url: &str, show: Audience| LinkButton {
        key: key.into(),
        screen: LayoutScreen::Menu,
        text: "Ссылка".into(),
        text_en: String::new(),
        url: url.into(),
        style: None,
        hidden: false,
        show,
    };
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                show: BTreeMap::from([
                    ("menu.btn.support".to_string(), Audience::Subscribed),
                    ("menu.btn.referral".to_string(), Audience::Unsubscribed),
                ]),
                links: Some(vec![
                    link(
                        "link.new",
                        "https://new.example.com",
                        Audience::Unsubscribed,
                    ),
                    link("link.own", "https://own.example.com", Audience::Subscribed),
                    link("link.any", "https://any.example.com", Audience::All),
                ]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, callback_update(2, 618, "m")).await;
    let fresh = keyboard(&server).await.concat();
    for key in [
        "x:referral",
        "https://new.example.com",
        "https://any.example.com",
    ] {
        assert!(fresh.contains(&key.to_string()), "{key}: {fresh:?}");
    }
    for key in ["sup", "https://own.example.com"] {
        assert!(!fresh.contains(&key.to_string()), "{key}: {fresh:?}");
    }

    let client = client_of(&services, 618).await.unwrap();
    subscribe(&db, client.id).await;
    handle_update(&ctx, callback_update(3, 618, "m")).await;
    let paid = keyboard(&server).await.concat();
    for key in ["sup", "https://own.example.com", "https://any.example.com"] {
        assert!(paid.contains(&key.to_string()), "{key}: {paid:?}");
    }
    for key in ["x:referral", "https://new.example.com"] {
        assert!(!paid.contains(&key.to_string()), "{key}: {paid:?}");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn предпросмотр_в_админке_совпадает_с_кнопками_бота() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    enable(&services, &[ModuleId::Gifts, ModuleId::Referral]).await;
    let admin = owner(&services).await;
    save(
        &services,
        admin,
        "menu",
        Some(rows(&[&["menu.btn.gifts", "menu.btn.support"]])),
    )
    .await;
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                show: BTreeMap::from([(
                    "menu.btn.referral".to_string(),
                    sn_domain::bot_layout::Audience::Unsubscribed,
                )]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    let view = services.bot_layout().view().await.unwrap();
    let menu = view
        .screens
        .iter()
        .find(|s| s.key == sn_domain::bot_layout::Screen::Menu)
        .unwrap();
    let expect = |state: ClientState| -> BTreeSet<String> {
        menu.slots
            .iter()
            .filter(|s| s.visible(state))
            .map(|s| s.text.clone())
            .collect()
    };
    let referral = &menu
        .slots
        .iter()
        .find(|s| s.key == "menu.btn.referral")
        .unwrap()
        .text;
    assert!(expect(ClientState::New).contains(referral));
    assert!(!expect(ClientState::Active).contains(referral));
    handle_update(&ctx, text_update(1, 615, "/start")).await;
    let fresh: BTreeSet<String> = last_labels(&server).await.into_iter().collect();
    assert_eq!(fresh, expect(ClientState::New));
    let client = client_of(&services, 615).await.unwrap();
    subscribe(&db, client.id).await;
    handle_update(&ctx, callback_update(2, 615, "m")).await;
    let subscribed: BTreeSet<String> = last_labels(&server).await.into_iter().collect();
    assert_eq!(subscribed, expect(ClientState::Active));
    assert_eq!(
        last_labels(&server).await[..2],
        ["Подарить подписку".to_string(), "Поддержка".to_string()]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn свои_кнопки_видны_в_меню_и_на_экране_подписки_и_остаются_ссылками() {
    use sn_domain::bot_content::ButtonStyle;
    use sn_domain::bot_layout::{LinkButton, MenuMode, Screen as LayoutScreen};
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    let link = |key: &str, screen: LayoutScreen, text: &str, url: &str| LinkButton {
        key: key.into(),
        screen,
        text: text.into(),
        text_en: String::new(),
        url: url.into(),
        style: None,
        hidden: false,
        show: sn_domain::bot_layout::Audience::All,
    };
    let proxy_url = "tg://proxy?server=1.2.3.4&port=443&secret=dd00ff";
    let mut site = link(
        "link.site",
        LayoutScreen::Menu,
        "Наш сайт",
        "https://vpn.example.com",
    );
    site.text_en = "Our site".into();
    site.style = Some(ButtonStyle::Success);
    let proxy = link("link.proxy", LayoutScreen::Menu, "Прокси", proxy_url);
    let mut old = link(
        "link.old",
        LayoutScreen::Menu,
        "Старый сайт",
        "https://old.example.com",
    );
    old.hidden = true;
    let help = link(
        "link.help",
        LayoutScreen::Subscription,
        "Инструкция",
        "https://vpn.example.com/help",
    );
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                layouts: BTreeMap::from([(
                    "menu".to_string(),
                    Some(rows(&[&["link.proxy", "menu.btn.support"]])),
                )]),
                links: Some(vec![site, proxy, old, help]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    let buttons = async |server: &MockServer| -> Vec<serde_json::Value> {
        sent(server)
            .await
            .last()
            .and_then(|b| b["reply_markup"]["inline_keyboard"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .flat_map(|row| row.as_array().cloned().unwrap_or_default())
            .collect()
    };
    let by_url = |all: &[serde_json::Value], url: &str| {
        all.iter()
            .find(|b| b["url"] == url)
            .cloned()
            .unwrap_or_else(|| panic!("нет кнопки {url}: {all:?}"))
    };

    handle_update(&ctx, text_update(1, 615, "/start")).await;
    let menu = keyboard(&server).await;
    assert_eq!(menu[0], vec![proxy_url, "sup"]);
    let flat = menu.concat();
    assert!(
        flat.contains(&"https://vpn.example.com".to_string()),
        "{flat:?}"
    );
    assert!(
        !flat.contains(&"https://old.example.com".to_string()),
        "{flat:?}"
    );
    let all = buttons(&server).await;
    let shown = by_url(&all, "https://vpn.example.com");
    assert_eq!(shown["text"], "Наш сайт");
    assert_eq!(shown["style"], "success");
    assert_eq!(by_url(&all, proxy_url)["text"], "Прокси");
    services
        .settings_ops()
        .update_languages(
            &sn_domain::client::Languages {
                english: true,
                default: sn_domain::client::Locale::Ru,
            },
            admin,
        )
        .await
        .unwrap();
    let english = services.bot_content_in(sn_domain::client::Locale::En);
    let labels: Vec<String> = crate::ui::links(&english, LayoutScreen::Menu)
        .into_iter()
        .map(|(_, button)| button.text)
        .collect();
    assert_eq!(labels, ["Our site", "Прокси"]);

    super::notify_web::menu_mode(&services, MenuMode::Web).await;
    handle_update(&ctx, callback_update(2, 615, "m")).await;
    let all = buttons(&server).await;
    for url in ["https://vpn.example.com", proxy_url] {
        let button = by_url(&all, url);
        assert!(button.get("web_app").is_none(), "{button}");
        assert!(button.get("callback_data").is_none(), "{button}");
    }
    assert!(
        all.iter()
            .any(|b| b["web_app"]["url"] == "https://vpn.example.com/app/support"),
        "{all:?}"
    );

    let client = client_of(&services, 615).await.unwrap();
    let id = subscribe(&db, client.id).await;
    handle_update(&ctx, callback_update(3, 615, &format!("sub:{id}"))).await;
    let subscription = keyboard(&server).await;
    assert_eq!(
        subscription.last(),
        Some(&vec!["https://vpn.example.com/help".to_string()])
    );
    assert!(!subscription.concat().contains(&proxy_url.to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn если_telegram_не_принял_свою_кнопку_меню_уходит_без_своих_кнопок() {
    use sn_domain::bot_layout::{LinkButton, Screen as LayoutScreen};
    use wiremock::matchers::body_string_contains;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .and(body_string_contains("tg://broken"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400,
            "description": "Bad Request: inline keyboard button URL 'tg://broken?x=1' is invalid: Wrong HTTP URL"
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    let admin = owner(&services).await;
    let link = |key: &str, text: &str, url: &str| LinkButton {
        key: key.into(),
        screen: LayoutScreen::Menu,
        text: text.into(),
        text_en: String::new(),
        url: url.into(),
        style: None,
        hidden: false,
        show: sn_domain::bot_layout::Audience::All,
    };
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                links: Some(vec![
                    link("link.site", "Сайт", "https://vpn.example.com"),
                    link("link.broken", "Сломанная", "tg://broken?x=1"),
                ]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, text_update(1, 616, "/start")).await;
    let attempts: Vec<String> = server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with("/sendMessage"))
        .map(|r| String::from_utf8_lossy(&r.body).to_string())
        .collect();
    assert_eq!(attempts.len(), 2, "{attempts:?}");
    assert!(attempts[0].contains("tg://broken"));
    let menu = keyboard(&server).await.concat();
    assert!(!menu.contains(&"tg://broken?x=1".to_string()), "{menu:?}");
    assert!(
        !menu.contains(&"https://vpn.example.com".to_string()),
        "{menu:?}"
    );
    assert!(menu.contains(&"sup".to_string()), "{menu:?}");
    db.cleanup().await;
}
