use super::*;
use crate::session::Session;
use chrono::{Duration, Utc};
use sn_domain::ids::{CategoryId, RemnaUserId, SquadId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_domain::promotion::PromotionDraft;
use sn_domain::settings::{MultiSubscriptions, keys};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::{ExtraDevices, Tariff};
use sn_store::NewSubscription;

async fn category(db: &TestDb, name: &str) -> CategoryId {
    let mut conn = db.store.conn().await.unwrap();
    conn.tariffs()
        .create_category(&NewCategory {
            name: name.into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap()
        .id
}

async fn tariff(
    db: &TestDb,
    category_id: CategoryId,
    name: &str,
    periods: &[(u32, i64)],
    description: Option<&str>,
) -> Tariff {
    let mut conn = db.store.conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id,
            name: name.into(),
            description: description.map(str::to_string),
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 7,
                extra: Some(ExtraDevices {
                    max: 5,
                    monthly: CurrencyPrices {
                        usd: Some(49),
                        rub: Some(4_900),
                    },
                    monthly_stars: None,
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: periods
                .iter()
                .zip(0..)
                .map(|(&(days, usd), sort)| NewPeriod {
                    id: None,
                    traffic_limit_bytes: None,
                    days,
                    prices: CurrencyPrices {
                        usd: Some(usd),
                        rub: Some(usd * 100),
                    },
                    stars: None,
                    sort,
                    active: true,
                })
                .collect(),
        })
        .await
        .unwrap()
}

async fn options(services: &Services, enabled: bool) {
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Options, enabled, None)
        .await
        .unwrap();
}

async fn subscribed(
    db: &TestDb,
    client_id: ClientId,
    tariff: &Tariff,
    extra: u32,
) -> SubscriptionId {
    let mut conn = db.store.conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id,
            tariff_id: Some(tariff.id),
            kind: SubscriptionKind::Paid,
            extra_devices: extra,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: RemnaUserId(client_id.0),
                username: format!("morozov_a_{}", subscription.id),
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

async fn multi_on(services: &Services) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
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
    drop(conn);
    services.reload().await.unwrap();
}

async fn cart(services: &Services, chat: i64) -> crate::session::Cart {
    Session::load(services, chat).await.unwrap().cart.unwrap()
}

fn has_prefix(buttons: &[String], prefix: &str) -> bool {
    buttons.iter().any(|b| b.starts_with(prefix))
}

#[tokio::test]
async fn тариф_с_одним_сроком_сразу_открывает_доп_устройства_а_назад_ведёт_к_списку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Подписка").await;
    let week = tariff(&db, cat, "7 Дней", &[(7, 225)], None).await;
    let month = tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    let quarter = tariff(&db, cat, "3 Месяца", &[(90, 1_440)], None).await;
    handle_update(&ctx, text_update(1, 901, "/start")).await;
    handle_update(&ctx, callback_update(2, 901, "buy")).await;
    let list = last_text(&server).await;
    assert_eq!(
        list,
        "<b>Выберите тариф</b>\n\n7 Дней — $2.25\n1 Месяц — $5.40\n3 Месяца — $14.40, $4.80 в месяц",
    );
    let buttons = last_buttons(&server).await;
    for offer in [&week, &month, &quarter] {
        assert!(buttons.contains(&format!("t:{}", offer.id)), "{buttons:?}");
    }

    handle_update(&ctx, callback_update(3, 901, &format!("t:{}", week.id))).await;
    let screen = last_text(&server).await;
    assert_eq!(
        screen,
        "<b>7 Дней</b>\nТрафик: без лимита\nСрок: 7\u{a0}дней — <b>$2.25</b>\n\nВ тарифе 7\u{a0}устройств. Добавить ещё? Каждое — $0.49 в месяц.",
    );
    let buttons = last_buttons(&server).await;
    for data in ["d:0", "d:1", "d:5", "buy:new", "m"] {
        assert!(buttons.contains(&data.to_string()), "{data}: {buttons:?}");
    }
    assert!(!has_prefix(&buttons, "p:"), "{buttons:?}");
    assert!(!has_prefix(&buttons, "t:"), "{buttons:?}");
    let picked = cart(&services, 901).await;
    assert_eq!(picked.tariff_id, Some(week.id));
    assert_eq!(picked.period_id, Some(week.periods[0].id));

    handle_update(&ctx, callback_update(4, 901, "d:2")).await;
    let summary = last_text(&server).await;
    assert!(summary.starts_with("<b>Оплата</b>\n"), "{summary}");
    assert!(summary.contains("Устройств: 9"), "{summary}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&format!("t:{}", week.id)), "{buttons:?}");

    handle_update(&ctx, callback_update(5, 901, &format!("t:{}", week.id))).await;
    assert!(last_text(&server).await.contains("Добавить ещё?"));
    assert_eq!(cart(&services, 901).await.extra_devices, 0);
    handle_update(&ctx, callback_update(6, 901, "buy:new")).await;
    assert!(
        last_text(&server)
            .await
            .starts_with("<b>Выберите тариф</b>")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn без_продажи_устройств_тариф_с_одним_сроком_ведёт_прямо_к_оплате_со_сведениями() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Подписка").await;
    let week = tariff(
        &db,
        cat,
        "7 Дней",
        &[(7, 225)],
        Some("Для коротких поездок"),
    )
    .await;
    tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    handle_update(&ctx, text_update(1, 902, "/start")).await;
    handle_update(&ctx, callback_update(2, 902, "buy")).await;
    handle_update(&ctx, callback_update(3, 902, &format!("t:{}", week.id))).await;
    let summary = last_text(&server).await;
    assert!(
        summary.starts_with(
            "<b>7 Дней</b>\nДля коротких поездок\nТрафик: без лимита\n\n<b>Оплата</b>\n7 Дней · 7\u{a0}дней — $2.25\n"
        ),
        "{summary}"
    );
    assert!(summary.contains("Устройств: 7"), "{summary}");
    assert!(summary.contains("К оплате: <b>$2.25</b>"), "{summary}");
    assert!(!summary.contains("Срок:"), "{summary}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    assert!(buttons.contains(&"m".to_string()), "{buttons:?}");
    assert!(!has_prefix(&buttons, "t:"), "{buttons:?}");
    assert!(!buttons.contains(&"dv".to_string()), "{buttons:?}");

    handle_update(&ctx, callback_update(4, 902, "buy:new")).await;
    assert!(
        last_text(&server)
            .await
            .starts_with("<b>Выберите тариф</b>")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn единственный_тариф_с_одним_сроком_открывается_из_меню_без_петли_назад() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Подписка").await;
    let only = tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    handle_update(&ctx, text_update(1, 903, "/start")).await;
    handle_update(&ctx, callback_update(2, 903, "buy")).await;
    let screen = last_text(&server).await;
    assert!(screen.starts_with("<b>1 Месяц</b>\n"), "{screen}");
    assert!(
        screen.contains("Срок: 30\u{a0}дней — <b>$5.40</b>"),
        "{screen}"
    );
    assert!(screen.contains("Добавить ещё?"), "{screen}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"m".to_string()), "{buttons:?}");
    assert!(!has_prefix(&buttons, "buy"), "{buttons:?}");
    assert!(!has_prefix(&buttons, "t:"), "{buttons:?}");

    handle_update(&ctx, callback_update(3, 903, "d:0")).await;
    assert!(
        last_buttons(&server)
            .await
            .contains(&format!("t:{}", only.id))
    );

    let client = client_of(&services, 903).await.unwrap();
    subscribed(&db, client.id, &only, 0).await;
    multi_on(&services).await;
    handle_update(&ctx, callback_update(4, 903, "buy")).await;
    assert!(last_buttons(&server).await.contains(&"buy:new".to_string()));
    handle_update(&ctx, callback_update(5, 903, "buy:new")).await;
    assert!(last_text(&server).await.contains("Добавить ещё?"));
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"buy".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"buy:new".to_string()), "{buttons:?}");

    options(&services, false).await;
    handle_update(&ctx, callback_update(6, 903, "buy:new")).await;
    let summary = last_text(&server).await;
    assert!(
        summary.starts_with("<b>1 Месяц</b>\nТрафик: без лимита\n\n<b>Оплата</b>\n"),
        "{summary}"
    );
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"buy".to_string()), "{buttons:?}");
    assert!(!has_prefix(&buttons, "t:"), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn продление_тарифа_с_одним_сроком_подставляет_устройства_и_сразу_ведёт_к_оплате() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Подписка").await;
    let week = tariff(&db, cat, "7 Дней", &[(7, 225)], None).await;
    tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    let games = category(&db, "Игры").await;
    let gaming = tariff(&db, games, "Гейминг", &[(30, 990)], None).await;
    handle_update(&ctx, text_update(1, 904, "/start")).await;
    let client = client_of(&services, 904).await.unwrap();
    let sub = subscribed(&db, client.id, &week, 2).await;
    handle_update(&ctx, callback_update(2, 904, "buy")).await;
    assert!(
        last_text(&server)
            .await
            .starts_with("<b>Продление: 7 Дней</b>\n")
    );
    let terms = last_buttons(&server).await;
    assert!(terms.contains(&format!("t:{}", week.id)), "{terms:?}");
    assert!(terms.contains(&format!("buy:all:{sub}")), "{terms:?}");
    handle_update(&ctx, callback_update(3, 904, &format!("t:{}", week.id))).await;
    let summary = last_text(&server).await;
    assert!(
        summary.starts_with("<b>7 Дней</b>\nТрафик: без лимита\n\n<b>Оплата</b>\n"),
        "{summary}"
    );
    assert!(summary.contains("Продление"), "{summary}");
    assert!(summary.contains("Устройств: 9"), "{summary}");
    assert_eq!(cart(&services, 904).await.extra_devices, 2);
    let back = format!("buy:{sub}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&back), "{buttons:?}");
    assert!(buttons.contains(&"dv".to_string()), "{buttons:?}");
    assert!(!has_prefix(&buttons, "t:"), "{buttons:?}");

    handle_update(&ctx, callback_update(4, 904, "dv")).await;
    assert!(last_buttons(&server).await.contains(&"sum".to_string()));
    handle_update(&ctx, callback_update(5, 904, "d:0")).await;
    let summary = last_text(&server).await;
    assert!(summary.starts_with("<b>7 Дней</b>\n"), "{summary}");
    assert!(
        summary.contains("Устройств станет меньше: 7 вместо 9"),
        "{summary}"
    );
    assert!(last_buttons(&server).await.contains(&back));

    handle_update(&ctx, callback_update(6, 904, &back)).await;
    assert!(
        last_text(&server)
            .await
            .starts_with("<b>Продление: 7 Дней</b>\n")
    );
    let list = format!("buy:all:{sub}");
    handle_update(&ctx, callback_update(8, 904, &list)).await;
    assert!(
        last_text(&server)
            .await
            .starts_with("<b>Выберите тариф</b>")
    );

    handle_update(&ctx, callback_update(7, 904, &format!("t:{}", gaming.id))).await;
    let summary = last_text(&server).await;
    assert!(
        summary.starts_with(
            "<b>Гейминг</b>\nТрафик: без лимита\n\n<b>Оплата</b>\n<b>Будет переход на тариф «Гейминг».</b>"
        ),
        "{summary}"
    );
    assert!(summary.contains("Устройств: 9"), "{summary}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&list), "{buttons:?}");
    assert!(!has_prefix(&buttons, "t:"), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn заполненная_категория_предупреждает_о_продлении_до_оплаты() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Подписка").await;
    let month = tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    let other = category(&db, "Игры").await;
    tariff(&db, other, "Гейминг", &[(30, 990)], None).await;
    multi_on(&services).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.tariffs()
            .set_subscription_limit(cat, Some(1))
            .await
            .unwrap();
    }
    handle_update(&ctx, text_update(1, 905, "/start")).await;
    let client = client_of(&services, 905).await.unwrap();
    let held = subscribed(&db, client.id, &month, 0).await;
    handle_update(&ctx, callback_update(2, 905, "buy:new")).await;
    handle_update(&ctx, callback_update(3, 905, &format!("t:{}", month.id))).await;
    let summary = last_text(&server).await;
    assert!(
        summary.starts_with(
            "<b>1 Месяц</b>\nВ категории «Подписка» у вас уже есть подписка: оплата продлит её.\nТрафик: без лимита\n\n<b>Оплата</b>\n"
        ),
        "{summary}"
    );
    assert!(summary.contains("Продление"), "{summary}");
    assert_eq!(cart(&services, 905).await.subscription_id, Some(held));
    assert!(
        last_buttons(&server)
            .await
            .contains(&format!("buy:all:{held}"))
    );
    handle_update(&ctx, callback_update(4, 905, "nopromo")).await;
    assert!(
        last_text(&server)
            .await
            .contains("у вас уже есть подписка: оплата продлит её")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn акция_на_тарифе_с_одним_сроком_видна_в_списке_и_до_оплаты() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Подписка").await;
    let month = tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    let year = tariff(&db, cat, "12 Месяцев", &[(365, 4_320)], None).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.promotions()
            .create(&PromotionDraft {
                name: "Чёрная пятница".into(),
                percent: 25,
                tariff_ids: vec![month.id],
                starts_at: Utc::now() - Duration::hours(1),
                ends_at: Utc::now() + Duration::days(3),
                enabled: true,
            })
            .await
            .unwrap();
    }
    handle_update(&ctx, text_update(1, 906, "/start")).await;
    handle_update(&ctx, callback_update(2, 906, "buy")).await;
    let list = last_text(&server).await;
    assert!(
        list.contains("1 Месяц — <s>$5.40</s> <b>$4.05</b>, −25% · Чёрная пятница до "),
        "{list}"
    );
    assert!(
        list.contains("12 Месяцев — $43.20, $3.60 в месяц"),
        "{list}"
    );

    handle_update(&ctx, callback_update(3, 906, &format!("t:{}", month.id))).await;
    let summary = last_text(&server).await;
    assert!(
        summary.starts_with("<b>1 Месяц</b>\nТрафик: без лимита\n\n<b>Чёрная пятница</b> до "),
        "{summary}"
    );
    assert!(
        summary.contains(": −25%\n30\u{a0}дней — <s>$5.40</s> <b>$4.05</b>\n\n<b>Оплата</b>\n"),
        "{summary}"
    );
    assert!(summary.contains("Чёрная пятница, −25%"), "{summary}");
    assert!(summary.contains("К оплате: <b>$4.05</b>"), "{summary}");

    options(&services, true).await;
    handle_update(&ctx, callback_update(4, 906, &format!("t:{}", month.id))).await;
    let screen = last_text(&server).await;
    assert!(
        screen.contains("30\u{a0}дней — <s>$5.40</s> <b>$4.05</b>\n\nВ тарифе 7\u{a0}устройств."),
        "{screen}"
    );
    assert!(!screen.contains("Срок:"), "{screen}");

    handle_update(&ctx, callback_update(5, 906, &format!("t:{}", year.id))).await;
    let screen = last_text(&server).await;
    assert!(
        screen.contains("Срок: 365\u{a0}дней — <b>$43.20</b>, $3.60 в месяц\n\n"),
        "{screen}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn тариф_с_несколькими_сроками_покупается_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Подписка").await;
    let standard = tariff(&db, cat, "Стандарт", &[(30, 299), (90, 799)], None).await;
    tariff(&db, cat, "1 Месяц", &[(30, 540)], None).await;
    handle_update(&ctx, text_update(1, 907, "/start")).await;
    handle_update(&ctx, callback_update(2, 907, "buy")).await;
    let list = last_text(&server).await;
    assert!(list.contains("Стандарт — от $2.66 в месяц"), "{list}");
    assert!(list.contains("1 Месяц — $5.40"), "{list}");

    handle_update(&ctx, callback_update(3, 907, &format!("t:{}", standard.id))).await;
    let screen = last_text(&server).await;
    assert!(screen.contains("Устройств в тарифе: 7"), "{screen}");
    assert!(screen.contains("Выберите срок:"), "{screen}");
    assert!(!screen.contains("Срок:"), "{screen}");
    let buttons = last_buttons(&server).await;
    for period in &standard.periods {
        assert!(buttons.contains(&format!("p:{}", period.id)), "{buttons:?}");
    }
    assert!(buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    assert_eq!(cart(&services, 907).await.period_id, None);

    handle_update(
        &ctx,
        callback_update(4, 907, &format!("p:{}", standard.periods[1].id)),
    )
    .await;
    let screen = last_text(&server).await;
    assert!(screen.starts_with("В тарифе 7\u{a0}устройств."), "{screen}");
    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&format!("t:{}", standard.id)),
        "{buttons:?}"
    );
    assert!(!buttons.contains(&"m".to_string()), "{buttons:?}");

    handle_update(&ctx, callback_update(5, 907, "d:1")).await;
    let summary = last_text(&server).await;
    assert!(summary.starts_with("<b>Оплата</b>\n"), "{summary}");
    assert!(
        last_buttons(&server)
            .await
            .contains(&format!("t:{}", standard.id))
    );
    db.cleanup().await;
}

async fn menu(db: &TestDb, id: CategoryId, prices: bool) {
    let mut conn = db.store.conn().await.unwrap();
    conn.settings()
        .set(
            &format!("bot.category_menu.{id}"),
            &serde_json::json!({"enabled": true, "show_price": prices, "text": "Объём < 100 & срок"}),
            None,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn вложенная_категория_показывает_только_тарифы_бота_и_возвращает_к_выбору() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let plain = category(&db, "Обычные").await;
    let direct = tariff(&db, plain, "Базовый", &[(30, 199)], None).await;
    let cat = category(&db, "Пакеты").await;
    let small = tariff(&db, cat, "Малый", &[(30, 540)], None).await;
    let large = tariff(&db, cat, "Большой", &[(90, 1440), (30, 790)], None).await;
    let group = format!("bc:{cat}");
    let pick = format!("t:{}", small.id);
    let other = format!("t:{}", large.id);
    handle_update(&ctx, text_update(1, 910, "/start")).await;
    handle_update(&ctx, callback_update(2, 910, "buy")).await;
    let flat = last_buttons(&server).await;
    assert!(flat.contains(&pick) && flat.contains(&other) && !flat.contains(&group));

    menu(&db, cat, true).await;
    handle_update(&ctx, callback_update(3, 910, "buy")).await;
    let root = last_buttons(&server).await;
    assert_eq!(
        root,
        [format!("t:{}", direct.id), group.clone(), "m".into()]
    );
    assert!(!last_text(&server).await.contains("Малый"));
    handle_update(&ctx, callback_update(4, 910, &group)).await;
    assert!(
        last_text(&server)
            .await
            .contains("Объём &lt; 100 &amp; срок")
    );
    let labels = last_labels(&server).await;
    assert_eq!(labels[0], "Малый · $5.40");
    assert_eq!(labels[1], "Большой · от $7.90");
    handle_update(&ctx, callback_update(5, 910, &pick)).await;
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&group) && buttons.contains(&"d:0".into()));
    handle_update(&ctx, callback_update(6, 910, &group)).await;
    assert_eq!(last_labels(&server).await, labels);
    assert!(last_buttons(&server).await.contains(&"buy:new".into()));
    handle_update(&ctx, callback_update(7, 910, "buy:new")).await;
    assert_eq!(last_buttons(&server).await, root);

    menu(&db, cat, false).await;
    handle_update(&ctx, callback_update(8, 910, &group)).await;
    assert_eq!(last_labels(&server).await[0], "Малый");
    db.store
        .conn()
        .await
        .unwrap()
        .tariffs()
        .set_channels(
            large.id,
            sn_domain::tariff::TariffChannels {
                bot: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    handle_update(&ctx, callback_update(9, 910, "buy")).await;
    let one = last_buttons(&server).await;
    assert!(one.contains(&pick) && !one.contains(&group) && !one.contains(&other));
    handle_update(&ctx, callback_update(10, 910, &pick)).await;
    assert!(last_buttons(&server).await.contains(&"buy:new".into()));
    db.cleanup().await;
}

#[tokio::test]
async fn пояснения_в_категории_отделены_от_описания_тарифа_и_сохраняют_оформление() {
    use sn_services::bot_content::ContentUpdate;
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let cat = category(&db, "Группа").await;
    let small = tariff(&db, cat, "A & B", &[(30, 100)], Some("Общее")).await;
    tariff(&db, cat, "C", &[(30, 200)], Some("<b>Из тарифа</b>")).await;
    let (admin, _) = services
        .auth()
        .upsert_owner("owner@example.com", "тестовый-пароль-123")
        .await
        .unwrap();
    let template = "{description}\n\n<b>{category}</b>\n\n{options}";
    services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: [("buy.menu_title".to_owned(), Some(template.to_owned()))].into(),
                ..ContentUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();

    handle_update(&ctx, text_update(1, 912, "/start")).await;
    let group = format!("bc:{cat}");
    for (update, use_descriptions) in [(2, false), (4, true)] {
        db.store
            .conn()
            .await
            .unwrap()
            .settings()
            .set(
                &format!("bot.category_menu.{cat}"),
                &serde_json::json!({
                    "enabled":true, "text":"<i>Выберите</i>",
                    "use_tariff_descriptions":use_descriptions,
                    "notes":{(small.id.to_string()):{"text":"<b>Отдельно</b>"}}
                }),
                None,
            )
            .await
            .unwrap();
        handle_update(&ctx, callback_update(update, 912, "buy")).await;
        handle_update(&ctx, callback_update(update + 1, 912, &group)).await;
        let expected = "<i>Выберите</i>\n\n<b>Группа</b>\n\nA &amp; B — <b>Отдельно</b>";
        let fallback = if use_descriptions {
            "\nC — <b>Из тарифа</b>"
        } else {
            ""
        };
        assert_eq!(last_text(&server).await, format!("{expected}{fallback}"));
    }
    db.cleanup().await;
}

#[tokio::test]
async fn продление_открывает_свой_тариф_а_при_смене_вложенное_меню_помнит_подписку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    multi_on(&services).await;
    let cat = category(&db, "Пакеты").await;
    let own = tariff(&db, cat, "Своя", &[(30, 990), (90, 1990)], None).await;
    let other = tariff(&db, cat, "Другая", &[(30, 790)], None).await;
    menu(&db, cat, true).await;
    handle_update(&ctx, text_update(1, 911, "/start")).await;
    let client = client_of(&services, 911).await.unwrap();
    let sub = subscribed(&db, client.id, &own, 0).await;
    let group = format!("bc:{cat}");
    let change = format!("buy:all:{sub}");
    handle_update(&ctx, callback_update(2, 911, &format!("buy:{sub}"))).await;
    assert_eq!(cart(&services, 911).await.tariff_id, Some(own.id));
    assert!(last_buttons(&server).await.contains(&change));
    handle_update(&ctx, callback_update(3, 911, &change)).await;
    assert!(last_buttons(&server).await.contains(&group));
    handle_update(&ctx, callback_update(4, 911, &group)).await;
    assert!(last_buttons(&server).await.contains(&change));
    handle_update(&ctx, callback_update(5, 911, &format!("t:{}", other.id))).await;
    let selected = cart(&services, 911).await;
    assert_eq!(selected.subscription_id, Some(sub));
    assert_eq!(selected.tariff_id, Some(other.id));
    db.cleanup().await;
}

#[tokio::test]
async fn вложенная_категория_по_английски_без_английского_текста_показывает_русский() {
    use super::languages::{english_callback, english_text};
    use sn_domain::client::{Languages, Locale};
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let (admin, _) = services
        .auth()
        .upsert_owner("owner@example.com", "тестовый-пароль-123")
        .await
        .unwrap();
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
    let cat = category(&db, "Packs").await;
    let small = tariff(&db, cat, "Small", &[(30, 100)], None).await;
    let large = tariff(&db, cat, "Large", &[(30, 200)], None).await;
    db.store
        .conn()
        .await
        .unwrap()
        .settings()
        .set(
            &format!("bot.category_menu.{cat}"),
            &serde_json::json!({
                "enabled": true,
                "text": "Общий трафик",
                "notes": {
                    (small.id.to_string()): {"text": "для переписки", "text_en": "for chats"},
                    (large.id.to_string()): {"text": "для видео"}
                }
            }),
            None,
        )
        .await
        .unwrap();
    handle_update(&ctx, english_text(1, 913, "/start")).await;
    handle_update(&ctx, english_callback(2, 913, "buy")).await;
    handle_update(&ctx, english_callback(3, 913, &format!("bc:{cat}"))).await;
    assert_eq!(
        last_text(&server).await,
        "<b>Packs</b>\n\nОбщий трафик\n\nSmall — for chats\nLarge — для видео"
    );
    db.cleanup().await;
}
