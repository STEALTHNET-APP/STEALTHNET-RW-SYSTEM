use super::*;
use chrono::{Duration, Utc};
use sn_domain::ids::{CategoryId, RemnaUserId, SquadId};
use sn_domain::settings::{MultiSubscriptions, keys};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::Tariff;
use sn_services::bot_content::CONTENT_KEY;
use sn_store::NewSubscription;

async fn make_category(db: &TestDb, name: &str, sort: i32) -> CategoryId {
    let mut tx = db.store.begin().await.unwrap();
    let cat = tx
        .tariffs()
        .create_category(&NewCategory {
            name: name.into(),
            sort,
            visible: true,
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    cat.id
}

async fn make_tariff(db: &TestDb, category_id: CategoryId, name: &str, sort: i32) -> Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let tariff = tx
        .tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id,
            name: name.into(),
            description: None,
            on_sale: true,
            sort,
            devices: DevicePolicy {
                included: 3,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: vec![
                NewPeriod {
                    id: None,
                    traffic_limit_bytes: None,
                    days: 7,
                    prices: CurrencyPrices {
                        usd: Some(99),
                        rub: Some(7_900),
                    },
                    stars: None,
                    sort: 0,
                    active: true,
                },
                NewPeriod {
                    id: None,
                    traffic_limit_bytes: None,
                    days: 30,
                    prices: CurrencyPrices {
                        usd: Some(299),
                        rub: Some(19_900),
                    },
                    stars: None,
                    sort: 1,
                    active: true,
                },
            ],
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    tariff
}

#[tokio::test]
async fn один_тариф_сразу_открывает_выбор_срока_без_зацикленной_кнопки_назад() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let cat = make_category(&db, "Основная", 0).await;
    let only = make_tariff(&db, cat, "Стандарт", 0).await;
    handle_update(&ctx, text_update(1, 811, "/start")).await;
    handle_update(&ctx, callback_update(2, 811, "buy")).await;

    let text = last_text(&server).await;
    assert!(text.contains("<b>Стандарт</b>"), "{text}");
    assert!(text.contains("Выберите срок"), "{text}");
    assert!(!text.contains("Выберите тариф"), "{text}");
    assert!(!text.contains("Основная"), "{text}");

    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&format!("p:{}", only.periods[0].id)),
        "{buttons:?}"
    );
    assert!(
        buttons.contains(&format!("p:{}", only.periods[1].id)),
        "{buttons:?}"
    );
    assert!(buttons.contains(&"m".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"buy".to_string()), "{buttons:?}");

    let client = client_of(&services, 811).await.unwrap();
    let mut tx = db.store.begin().await.unwrap();
    let sub = tx
        .subscriptions()
        .create(&NewSubscription {
            client_id: client.id,
            tariff_id: Some(only.id),
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    tx.subscriptions()
        .link_remna(
            sub.id,
            &RemnaLink {
                user_id: RemnaUserId(811),
                username: "user_811".into(),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    tx.subscriptions()
        .apply_mirror(
            sub.id,
            &RemnaMirror {
                status: Some(SubscriptionStatus::Active),
                expire_at: Some(Utc::now() + Duration::days(15)),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
    tx.settings()
        .set(
            keys::MULTI_SUBSCRIPTIONS,
            &serde_json::to_value(MultiSubscriptions {
                enabled: true,
                ..Default::default()
            })
            .unwrap(),
            None,
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    services.reload().await.unwrap();

    handle_update(&ctx, callback_update(3, 811, "buy")).await;
    assert!(last_buttons(&server).await.contains(&"buy:new".to_string()));
    handle_update(&ctx, callback_update(4, 811, "buy:new")).await;
    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&format!("p:{}", only.periods[0].id)),
        "{buttons:?}"
    );
    assert!(buttons.contains(&"buy".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"buy:new".to_string()), "{buttons:?}");

    db.cleanup().await;
}

#[tokio::test]
async fn заголовок_категории_скрыт_при_одной_категории_и_настраивается_при_нескольких() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let cat1 = make_category(&db, "Базовая", 0).await;
    let t1 = make_tariff(&db, cat1, "Стандарт", 0).await;
    let t2 = make_tariff(&db, cat1, "Про", 1).await;

    handle_update(&ctx, text_update(1, 812, "/start")).await;
    handle_update(&ctx, callback_update(2, 812, "buy")).await;
    let one_cat_text = last_text(&server).await;
    assert!(
        one_cat_text.starts_with("<b>Выберите тариф</b>\n\nСтандарт — от "),
        "{one_cat_text}"
    );
    assert!(!one_cat_text.contains("Базовая"), "{one_cat_text}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&format!("t:{}", t1.id)), "{buttons:?}");
    assert!(buttons.contains(&format!("t:{}", t2.id)), "{buttons:?}");

    let cat2 = make_category(&db, "Игровая", 1).await;
    let _t3 = make_tariff(&db, cat2, "Гейминг", 0).await;
    handle_update(&ctx, callback_update(3, 812, "buy")).await;
    let two_cat_text = last_text(&server).await;
    assert!(
        two_cat_text.starts_with("<b>Выберите тариф</b>\n\n<b>Базовая</b>\nСтандарт — от "),
        "{two_cat_text}"
    );
    assert!(
        two_cat_text.contains("\n\n<b>Игровая</b>\nГейминг — от "),
        "{two_cat_text}"
    );

    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(
            CONTENT_KEY,
            &serde_json::json!({ "texts": { "buy.category": "" } }),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();

    handle_update(&ctx, callback_update(4, 812, "buy")).await;
    let hidden_text = last_text(&server).await;
    assert!(
        hidden_text.starts_with("<b>Выберите тариф</b>\n\nСтандарт — от "),
        "{hidden_text}"
    );
    assert!(hidden_text.contains("Гейминг"), "{hidden_text}");
    assert!(!hidden_text.contains("Базовая"), "{hidden_text}");
    assert!(!hidden_text.contains("Игровая"), "{hidden_text}");

    db.cleanup().await;
}

#[tokio::test]
async fn категории_в_боте_идут_в_порядке_из_админки() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let usual = make_category(&db, "Обычная", 0).await;
    let usual_tariff = make_tariff(&db, usual, "Стандарт", 0).await;
    let fast = make_category(&db, "Скоростная", 0).await;
    let fast_tariff = make_tariff(&db, fast, "Турбо", 0).await;

    handle_update(&ctx, text_update(1, 813, "/start")).await;
    handle_update(&ctx, callback_update(2, 813, "buy")).await;
    let before = last_text(&server).await;
    assert!(
        before.starts_with("<b>Выберите тариф</b>\n\n<b>Обычная</b>\nСтандарт — от "),
        "{before}"
    );

    let mut conn = services.store().conn().await.unwrap();
    conn.tariffs()
        .reorder_categories(&[fast, usual])
        .await
        .unwrap();
    drop(conn);

    handle_update(&ctx, callback_update(3, 813, "buy")).await;
    let after = last_text(&server).await;
    assert!(
        after.starts_with("<b>Выберите тариф</b>\n\n<b>Скоростная</b>\nТурбо — от "),
        "{after}"
    );
    assert!(
        after.contains("\n\n<b>Обычная</b>\nСтандарт — от "),
        "{after}"
    );
    let buttons = last_buttons(&server).await;
    let at = |id| {
        buttons
            .iter()
            .position(|b| *b == format!("t:{id}"))
            .unwrap()
    };
    assert!(at(fast_tariff.id) < at(usual_tariff.id), "{buttons:?}");

    db.cleanup().await;
}

#[tokio::test]
async fn вложенный_выбор_требует_явного_включения_в_каждой_категории() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let first = make_category(&db, "Первая", 0).await;
    let second = make_category(&db, "Вторая", 1).await;
    for (cat, a, b) in [(first, "А", "Б"), (second, "В", "Г")] {
        make_tariff(&db, cat, a, 0).await;
        make_tariff(&db, cat, b, 1).await;
    }
    let custom = serde_json::json!({
        "texts": {"buy.title": "<b>Наши планы</b>", "buy.category": ""},
        "buttons": {"buy.btn.tariff": {"text": "Выбрать {tariff}"}}
    });
    let mut conn = db.store.conn().await.unwrap();
    conn.settings()
        .set(CONTENT_KEY, &custom, None)
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
    handle_update(&ctx, text_update(1, 814, "/start")).await;
    handle_update(&ctx, callback_update(2, 814, "buy")).await;
    let original = sent(&server).await.pop().unwrap();
    assert!(
        last_text(&server)
            .await
            .starts_with("<b>Наши планы</b>\n\n")
    );
    assert_eq!(
        last_labels(&server).await,
        ["Выбрать А", "Выбрать Б", "Выбрать В", "Выбрать Г", "В меню"]
    );

    let key = format!("bot.category_menu.{first}");
    for (update, value) in [
        (3, serde_json::json!({"text":"Подсказка","show_price":true})),
        (4, serde_json::json!({"enabled":true})),
        (
            5,
            serde_json::json!({"enabled":false,"text":"Подсказка","show_price":true}),
        ),
    ] {
        db.store
            .conn()
            .await
            .unwrap()
            .settings()
            .set(&key, &value, None)
            .await
            .unwrap();
        handle_update(&ctx, callback_update(update, 814, "buy")).await;
        if value["enabled"] == true {
            assert_eq!(
                last_labels(&server).await,
                ["Первая", "Выбрать В", "Выбрать Г", "В меню"]
            );
        } else {
            let now = sent(&server).await.pop().unwrap();
            assert_eq!(now["text"], original["text"]);
            assert_eq!(now["reply_markup"], original["reply_markup"]);
        }
    }
    db.cleanup().await;
}
