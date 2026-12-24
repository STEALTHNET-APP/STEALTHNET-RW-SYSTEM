use super::*;
use crate::session::{Cart, Session};
use chrono::{DateTime, Duration, Utc};
use sn_domain::client::{Languages, Locale};
use sn_domain::ids::{AdminId, CategoryId, RemnaUserId, SquadId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_domain::promotion::PromotionDraft;
use sn_domain::settings::{MultiSubscriptions, RenewalScope, keys};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::{ExtraDevices, Tariff, TariffChannels};
use sn_domain::traffic::GIB;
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

struct Plan {
    included: u32,
    extra: u32,
    limit: Option<u64>,
    squad: u128,
    description: Option<&'static str>,
}

const PLAIN: Plan = Plan {
    included: 3,
    extra: 2,
    limit: None,
    squad: 1,
    description: None,
};

async fn plan(
    db: &TestDb,
    category_id: CategoryId,
    name: &str,
    periods: &[(u32, i64)],
    plan: Plan,
) -> Tariff {
    let mut conn = db.store.conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id,
            name: name.into(),
            description: plan.description.map(str::to_string),
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: plan.included,
                extra: (plan.extra > 0).then_some(ExtraDevices {
                    max: plan.extra,
                    monthly: CurrencyPrices {
                        usd: Some(50),
                        rub: Some(5_000),
                    },
                    monthly_stars: None,
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy {
                limit_bytes: plan.limit,
                ..TrafficPolicy::UNLIMITED
            },
            squads: vec![SquadId(uuid::Uuid::from_u128(plan.squad))],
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

async fn held(
    db: &TestDb,
    client_id: ClientId,
    tariff: Option<&Tariff>,
    kind: SubscriptionKind,
    extra: u32,
    expire_at: DateTime<Utc>,
) -> SubscriptionId {
    let mut conn = db.store.conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id,
            tariff_id: tariff.map(|t| t.id),
            kind,
            extra_devices: extra,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &RemnaLink {
                user_id: RemnaUserId(subscription.id.0),
                username: format!("user_{}", subscription.id),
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
                expire_at: Some(expire_at),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
    subscription.id
}

async fn paid(db: &TestDb, client_id: ClientId, tariff: &Tariff) -> SubscriptionId {
    let until = Utc::now() + Duration::days(20);
    held(
        db,
        client_id,
        Some(tariff),
        SubscriptionKind::Paid,
        0,
        until,
    )
    .await
}

async fn multi(services: &Services, enabled: bool) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions {
                    enabled,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

async fn options(services: &Services, enabled: bool) {
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Options, enabled, None)
        .await
        .unwrap();
}

async fn started(ctx: &BotCtx, services: &Services, chat: i64) -> ClientId {
    handle_update(ctx, text_update(1, chat, "/start")).await;
    client_of(services, chat).await.unwrap().id
}

async fn press(ctx: &BotCtx, server: &MockServer, chat: i64, data: &str) -> (String, Vec<String>) {
    assert!(data.len() <= 64, "{data}");
    let before = sent(server).await.len();
    let update = i64::try_from(before).unwrap() + 100;
    handle_update(ctx, callback_update(update, chat, data)).await;
    assert!(sent(server).await.len() > before, "нет ответа на {data}");
    (last_text(server).await, last_buttons(server).await)
}

async fn rows(server: &MockServer) -> Vec<Vec<String>> {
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
                .iter()
                .filter_map(|b| b["callback_data"].as_str().map(str::to_string))
                .collect()
        })
        .collect()
}

async fn cart(services: &Services, chat: i64) -> Cart {
    Session::load(services, chat).await.unwrap().cart.unwrap()
}

fn all(sub: SubscriptionId) -> String {
    format!("buy:all:{sub}")
}

fn has_change(buttons: &[String]) -> bool {
    buttons.iter().any(|b| b.starts_with("buy:all:"))
}

fn is_list(text: &str) -> bool {
    text.starts_with("<b>Выберите тариф</b>")
}

#[tokio::test]
async fn выбранная_из_нескольких_подписка_сразу_открывает_сроки_своего_тарифа() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    multi(&services, true).await;
    let base = category(&db, "Базовые").await;
    let fast = category(&db, "Быстрые").await;
    let standard = plan(&db, base, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let premium = plan(&db, fast, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    let client = started(&ctx, &services, 1_001).await;
    let first = paid(&db, client, &standard).await;
    let second = paid(&db, client, &premium).await;

    let (text, buttons) = press(&ctx, &server, 1_001, "buy").await;
    assert_eq!(text, "Какую подписку продлить?");
    assert_eq!(
        buttons,
        [
            format!("buy:{first}"),
            format!("buy:{second}"),
            "buy:new".into(),
            "m".into()
        ]
    );

    let (text, _) = press(&ctx, &server, 1_001, &format!("buy:{second}")).await;
    let until = crate::text::date(
        Utc::now() + Duration::days(20),
        services.settings().remna_offset(),
    );
    assert_eq!(
        text,
        format!(
            "<b>Продление: Премиум · 2</b>\nДействует до {until}\nУстройств в тарифе: 3\nТрафик: без лимита\n\nВыберите срок:"
        )
    );
    assert_eq!(
        rows(&server).await,
        [
            vec![format!("p:{}", premium.periods[0].id)],
            vec![format!("p:{}", premium.periods[1].id)],
            vec![all(second)],
            vec!["buy".to_string(), "m".to_string()],
        ]
    );
    assert!(
        last_labels(&server)
            .await
            .contains(&"Сменить тариф".to_string())
    );

    let (text, buttons) = press(
        &ctx,
        &server,
        1_001,
        &format!("p:{}", premium.periods[1].id),
    )
    .await;
    assert!(text.contains("Продление: подписка будет"), "{text}");
    assert!(!has_change(&buttons), "{buttons:?}");
    let back = format!("t:{}", premium.id);
    assert!(buttons.contains(&back), "{buttons:?}");
    let (text, buttons) = press(&ctx, &server, 1_001, &back).await;
    assert!(text.starts_with("<b>Продление: Премиум · 2</b>"), "{text}");
    assert!(buttons.contains(&all(second)), "{buttons:?}");
    assert!(buttons.contains(&"buy".to_string()), "{buttons:?}");

    let (text, _) = press(&ctx, &server, 1_001, &all(second)).await;
    assert!(is_list(&text), "{text}");
    assert!(text.contains("Стандарт — от"), "{text}");
    assert!(text.contains("Премиум — от"), "{text}");
    assert_eq!(
        rows(&server).await,
        [
            vec![format!("t:{}", standard.id)],
            vec![format!("t:{}", premium.id)],
            vec![format!("buy:{second}"), "m".to_string()],
        ]
    );

    let (text, buttons) = press(&ctx, &server, 1_001, &format!("t:{}", standard.id)).await;
    assert!(text.starts_with("<b>Стандарт</b>\n"), "{text}");
    assert!(buttons.contains(&all(second)), "{buttons:?}");
    assert!(
        !last_labels(&server)
            .await
            .contains(&"Сменить тариф".to_string())
    );
    let (text, buttons) = press(
        &ctx,
        &server,
        1_001,
        &format!("p:{}", standard.periods[0].id),
    )
    .await;
    assert!(
        text.contains("<b>Будет переход на тариф «Стандарт».</b>"),
        "{text}"
    );
    assert!(
        buttons.contains(&format!("t:{}", standard.id)),
        "{buttons:?}"
    );
    press(&ctx, &server, 1_001, &format!("t:{}", standard.id)).await;
    let (text, _) = press(&ctx, &server, 1_001, &all(second)).await;
    assert!(is_list(&text), "{text}");
    let (text, buttons) = press(&ctx, &server, 1_001, &format!("buy:{second}")).await;
    assert!(text.starts_with("<b>Продление: Премиум · 2</b>"), "{text}");
    assert!(buttons.contains(&"buy".to_string()), "{buttons:?}");
    let (text, _) = press(&ctx, &server, 1_001, "buy").await;
    assert_eq!(text, "Какую подписку продлить?");
    db.cleanup().await;
}

#[tokio::test]
async fn единственная_подписка_открывает_продление_без_кнопки_назад() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(
        &db,
        cat,
        "Стандарт",
        &[(30, 300), (90, 800)],
        Plan {
            description: Some("Для дома"),
            ..PLAIN
        },
    )
    .await;
    plan(&db, cat, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    let client = started(&ctx, &services, 1_002).await;
    let sub = paid(&db, client, &standard).await;
    for data in ["buy", "buy:new", &format!("buy:{sub}")] {
        let (text, _) = press(&ctx, &server, 1_002, data).await;
        assert!(
            text.starts_with("<b>Продление: Стандарт</b>\nДействует до "),
            "{data}: {text}"
        );
        assert!(text.contains("\nДля дома\n"), "{data}: {text}");
        assert_eq!(
            rows(&server).await,
            [
                vec![format!("p:{}", standard.periods[0].id)],
                vec![format!("p:{}", standard.periods[1].id)],
                vec![all(sub)],
                vec!["m".to_string()],
            ],
            "{data}"
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn тариф_с_одним_сроком_при_продлении_открывает_доп_устройства() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300)], PLAIN).await;
    let family = plan(
        &db,
        cat,
        "Семейный",
        &[(30, 700)],
        Plan {
            included: 9,
            ..PLAIN
        },
    )
    .await;
    let client = started(&ctx, &services, 1_003).await;
    let sub = paid(&db, client, &standard).await;
    let (text, _) = press(&ctx, &server, 1_003, "buy").await;
    assert!(
        text.starts_with("<b>Продление: Стандарт</b>\nДействует до "),
        "{text}"
    );
    assert!(text.contains("Срок: 30\u{a0}дней — <b>$3.00</b>"), "{text}");
    assert!(text.contains("Добавить ещё?"), "{text}");
    assert_eq!(
        rows(&server).await,
        [
            vec!["d:0".to_string()],
            vec!["d:1".to_string(), "d:2".to_string()],
            vec![all(sub)],
            vec!["m".to_string()],
        ]
    );
    let (text, buttons) = press(&ctx, &server, 1_003, "d:1").await;
    assert!(text.starts_with("<b>Оплата</b>"), "{text}");
    assert!(!has_change(&buttons), "{buttons:?}");
    let back = format!("t:{}", standard.id);
    assert!(buttons.contains(&back), "{buttons:?}");
    let (text, buttons) = press(&ctx, &server, 1_003, &back).await;
    assert!(text.starts_with("<b>Продление: Стандарт</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");

    press(&ctx, &server, 1_003, &all(sub)).await;
    let (text, buttons) = press(&ctx, &server, 1_003, &format!("t:{}", family.id)).await;
    assert!(text.starts_with("<b>Семейный</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    press(&ctx, &server, 1_003, &all(sub)).await;
    let (text, buttons) = press(&ctx, &server, 1_003, &back).await;
    assert!(text.starts_with("<b>Стандарт</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn тариф_с_одним_сроком_без_выбора_устройств_сразу_ведёт_к_оплате() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300)], PLAIN).await;
    let family = plan(
        &db,
        cat,
        "Семейный",
        &[(30, 700)],
        Plan {
            included: 9,
            ..PLAIN
        },
    )
    .await;
    let client = started(&ctx, &services, 1_004).await;
    let until = Utc::now() + Duration::days(20);
    let sub = held(
        &db,
        client,
        Some(&standard),
        SubscriptionKind::Paid,
        2,
        until,
    )
    .await;
    let (text, buttons) = press(&ctx, &server, 1_004, "buy").await;
    assert!(
        text.starts_with("<b>Продление: Стандарт</b>\nДействует до "),
        "{text}"
    );
    assert!(
        text.contains("\nТрафик: без лимита\n\n<b>Оплата</b>\n"),
        "{text}"
    );
    assert!(text.contains("Устройств: 5"), "{text}");
    assert!(text.contains("Продление: подписка будет"), "{text}");
    assert!(buttons.contains(&"dv".to_string()), "{buttons:?}");
    assert_eq!(cart(&services, 1_004).await.extra_devices, 2);
    let keyboard = rows(&server).await;
    assert_eq!(
        keyboard[keyboard.len() - 2..],
        [vec![all(sub)], vec!["m".to_string()]]
    );
    let (text, buttons) = press(&ctx, &server, 1_004, "sum").await;
    assert!(text.starts_with("<b>Продление: Стандарт</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");

    press(&ctx, &server, 1_004, &all(sub)).await;
    let (text, buttons) = press(&ctx, &server, 1_004, &format!("t:{}", standard.id)).await;
    assert!(text.starts_with("<b>Стандарт</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    assert!(
        !last_labels(&server)
            .await
            .contains(&"Сменить тариф".to_string())
    );

    options(&services, false).await;
    press(&ctx, &server, 1_004, &all(sub)).await;
    let (text, buttons) = press(&ctx, &server, 1_004, &format!("t:{}", family.id)).await;
    assert!(
        text.starts_with("<b>Семейный</b>\nТрафик: без лимита\n\n<b>Оплата</b>"),
        "{text}"
    );
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn тарифы_сроки_продлеваются_с_выбором_всех_сроков() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Подписка").await;
    let other = category(&db, "Другая").await;
    let week = plan(&db, cat, "7 дней", &[(7, 100)], PLAIN).await;
    let month = plan(&db, cat, "1 месяц", &[(30, 300)], PLAIN).await;
    let year = plan(&db, cat, "12 месяцев", &[(365, 2_400)], PLAIN).await;
    plan(&db, cat, "1 месяц ещё раз", &[(30, 310)], PLAIN).await;
    plan(
        &db,
        cat,
        "Семья",
        &[(90, 900)],
        Plan {
            included: 9,
            ..PLAIN
        },
    )
    .await;
    plan(
        &db,
        cat,
        "С лимитом",
        &[(60, 400)],
        Plan {
            limit: Some(100 * GIB),
            ..PLAIN
        },
    )
    .await;
    plan(
        &db,
        cat,
        "Другие серверы",
        &[(120, 900)],
        Plan { squad: 2, ..PLAIN },
    )
    .await;
    plan(&db, cat, "Гибкий", &[(30, 500), (180, 1_500)], PLAIN).await;
    plan(&db, other, "Полгода", &[(180, 1_500)], PLAIN).await;
    let client = started(&ctx, &services, 1_005).await;
    let sub = paid(&db, client, &month).await;

    let (text, _) = press(&ctx, &server, 1_005, "buy").await;
    assert!(
        text.starts_with("<b>Продление: 1 месяц</b>\nДействует до "),
        "{text}"
    );
    assert!(
        text.ends_with("\nУстройств в тарифе: 3\nТрафик: без лимита\n\nВыберите срок:"),
        "{text}"
    );
    assert_eq!(
        rows(&server).await,
        [
            vec![format!("t:{}", week.id)],
            vec![format!("t:{}", month.id)],
            vec![format!("t:{}", year.id)],
            vec![all(sub)],
            vec!["m".to_string()],
        ]
    );
    let labels = last_labels(&server).await;
    assert_eq!(
        labels[..4],
        [
            "7\u{a0}дней — $1.00",
            "30\u{a0}дней — $3.00",
            "365\u{a0}дней — $24.00, $2.00 в месяц",
            "Сменить тариф",
        ]
    );

    let (text, buttons) = press(&ctx, &server, 1_005, &format!("t:{}", year.id)).await;
    assert!(text.starts_with("<b>12 месяцев</b>\n"), "{text}");
    assert!(text.contains("Продление: подписка будет"), "{text}");
    assert!(!text.contains("переход"), "{text}");
    assert!(!has_change(&buttons), "{buttons:?}");
    assert!(buttons.contains(&format!("buy:{sub}")), "{buttons:?}");
    let (text, buttons) = press(&ctx, &server, 1_005, &format!("buy:{sub}")).await;
    assert!(text.starts_with("<b>Продление: 1 месяц</b>"), "{text}");
    assert!(
        !buttons.contains(&format!("buy:{sub}")),
        "кнопка ведёт на этот же экран: {buttons:?}"
    );
    let (_, buttons) = press(&ctx, &server, 1_005, &format!("t:{}", month.id)).await;
    assert!(buttons.contains(&format!("buy:{sub}")), "{buttons:?}");

    let (text, _) = press(&ctx, &server, 1_005, "sum").await;
    assert!(text.contains("<b>Оплата</b>"), "{text}");
    press(&ctx, &server, 1_005, &format!("buy:{sub}")).await;
    let (text, _) = press(&ctx, &server, 1_005, "sum").await;
    assert!(text.starts_with("<b>Продление: 1 месяц</b>"), "{text}");
    db.cleanup().await;
}

#[tokio::test]
async fn тарифам_срокам_без_других_тарифов_кнопка_смены_не_нужна() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Подписка").await;
    let about = Plan {
        description: Some("До трёх устройств"),
        ..PLAIN
    };
    let week = plan(&db, cat, "7 дней", &[(7, 100)], about).await;
    let month = plan(
        &db,
        cat,
        "1 месяц",
        &[(30, 300)],
        Plan {
            description: Some("До трёх устройств"),
            ..PLAIN
        },
    )
    .await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.promotions()
            .create(&PromotionDraft {
                name: "Зимняя акция".into(),
                percent: 50,
                tariff_ids: vec![month.id],
                starts_at: Utc::now() - Duration::hours(1),
                ends_at: Utc::now() + Duration::days(3),
                enabled: true,
            })
            .await
            .unwrap();
    }
    let client = started(&ctx, &services, 1_006).await;
    let sub = paid(&db, client, &week).await;
    let (text, _) = press(&ctx, &server, 1_006, "buy").await;
    assert!(text.contains("\nДо трёх устройств\n"), "{text}");
    assert!(
        text.contains("<b>Зимняя акция</b>") && text.contains("<s>$3.00</s> <b>$1.50</b>"),
        "{text}"
    );
    assert_eq!(
        rows(&server).await,
        [
            vec![format!("t:{}", week.id)],
            vec![format!("t:{}", month.id)],
            vec!["m".to_string()],
        ]
    );
    let (text, buttons) = press(&ctx, &server, 1_006, &format!("t:{}", month.id)).await;
    assert!(text.contains("Добавить ещё?"), "{text}");
    assert!(buttons.contains(&format!("buy:{sub}")), "{buttons:?}");
    let (_, buttons) = press(&ctx, &server, 1_006, "d:0").await;
    assert!(buttons.contains(&format!("t:{}", month.id)), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn докупка_устройств_различает_тарифы_сроки_только_когда_продаётся() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let cat = category(&db, "Подписка").await;
    let month = plan(&db, cat, "1 месяц", &[(30, 300)], PLAIN).await;
    let year = plan(
        &db,
        cat,
        "12 месяцев",
        &[(365, 2_400)],
        Plan { extra: 5, ..PLAIN },
    )
    .await;
    let client = started(&ctx, &services, 1_007).await;
    let sub = paid(&db, client, &month).await;
    options(&services, false).await;
    let (_, buttons) = press(&ctx, &server, 1_007, "buy").await;
    assert!(buttons.contains(&format!("t:{}", year.id)), "{buttons:?}");
    assert!(!has_change(&buttons), "{buttons:?}");
    options(&services, true).await;
    let (_, buttons) = press(&ctx, &server, 1_007, "buy").await;
    assert!(!buttons.contains(&format!("t:{}", year.id)), "{buttons:?}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn снятый_скрытый_и_не_для_бота_тариф_пробная_и_без_тарифа_открывают_список() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    multi(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let hidden = category(&db, "Скрытые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300)], PLAIN).await;
    plan(&db, cat, "Премиум", &[(30, 500), (90, 1_200)], PLAIN).await;
    let removed = plan(&db, cat, "Архивный", &[(30, 200)], PLAIN).await;
    let cabinet = plan(&db, cat, "Только сайт", &[(30, 200)], PLAIN).await;
    let secret = plan(&db, hidden, "Закрытый", &[(30, 200)], PLAIN).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.tariffs().set_on_sale(removed.id, false).await.unwrap();
        conn.tariffs()
            .set_channels(
                cabinet.id,
                TariffChannels {
                    bot: false,
                    ..TariffChannels::default()
                },
            )
            .await
            .unwrap();
    }
    sqlx::query("UPDATE tariff_categories SET visible = false WHERE id = $1")
        .bind(hidden.0)
        .execute(db.store.pool())
        .await
        .unwrap();
    let client = started(&ctx, &services, 1_008).await;
    let until = Utc::now() + Duration::days(5);
    let mut subs = Vec::new();
    for (tariff, kind) in [
        (Some(&removed), SubscriptionKind::Paid),
        (Some(&cabinet), SubscriptionKind::Paid),
        (Some(&secret), SubscriptionKind::Paid),
        (Some(&standard), SubscriptionKind::Trial),
        (None, SubscriptionKind::Paid),
    ] {
        subs.push(held(&db, client, tariff, kind, 0, until).await);
    }
    for sub in subs {
        let (text, buttons) = press(&ctx, &server, 1_008, &format!("buy:{sub}")).await;
        assert!(is_list(&text), "{sub}: {text}");
        assert_eq!(buttons.last().map(String::as_str), Some("m"));
        assert!(
            buttons.iter().all(|b| !b.starts_with("buy")),
            "{sub}: {buttons:?}"
        );
        assert_eq!(cart(&services, 1_008).await.subscription_id, Some(sub));
        let (_, buttons) = press(&ctx, &server, 1_008, &format!("t:{}", standard.id)).await;
        assert!(buttons.contains(&all(sub)), "{sub}: {buttons:?}");
        assert!(
            !last_labels(&server)
                .await
                .contains(&"Сменить тариф".to_string())
        );
        let (text, _) = press(&ctx, &server, 1_008, &all(sub)).await;
        assert!(is_list(&text), "{sub}: {text}");
    }
    let (text, _) = press(&ctx, &server, 1_008, "buy:new").await;
    assert!(is_list(&text), "{text}");
    assert_eq!(cart(&services, 1_008).await.subscription_id, None);
    let (_, buttons) = press(&ctx, &server, 1_008, &format!("t:{}", standard.id)).await;
    assert!(buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn единственный_тариф_в_продаже_продлевается_без_кнопки_смены() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Базовые").await;
    let only = plan(&db, cat, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let client = started(&ctx, &services, 1_009).await;
    let sub = paid(&db, client, &only).await;
    let (text, _) = press(&ctx, &server, 1_009, "buy").await;
    assert!(text.starts_with("<b>Продление: Стандарт</b>"), "{text}");
    let expected = [
        vec![format!("p:{}", only.periods[0].id)],
        vec![format!("p:{}", only.periods[1].id)],
        vec!["m".to_string()],
    ];
    assert_eq!(rows(&server).await, expected);
    press(&ctx, &server, 1_009, &all(sub)).await;
    assert_eq!(rows(&server).await, expected);
    db.cleanup().await;
}

#[tokio::test]
async fn закончившаяся_подписка_и_отсрочка_подписаны_на_экране_продления() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let client = started(&ctx, &services, 1_010).await;
    let ended = Utc::now() - Duration::days(4);
    let sub = held(
        &db,
        client,
        Some(&standard),
        SubscriptionKind::Paid,
        0,
        ended,
    )
    .await;
    let offset = services.settings().remna_offset();
    let line = format!("\nЗакончилась {}\n", crate::text::date(ended, offset));
    let (text, _) = press(&ctx, &server, 1_010, "buy").await;
    assert!(text.contains(&line), "{text}");
    assert!(!text.contains("Действует"), "{text}");

    let until = Utc::now() + Duration::days(2);
    let mut conn = db.store.conn().await.unwrap();
    conn.subscriptions()
        .apply_mirror(
            sub,
            &RemnaMirror {
                status: Some(SubscriptionStatus::Active),
                expire_at: Some(until),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
    drop(conn);
    sqlx::query(
        "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days, status, granted_at) \
         VALUES ($1, $2, $3, 6, 'granted', now())",
    )
    .bind(sub.0)
    .bind(ended)
    .bind(until)
    .execute(db.store.pool())
    .await
    .unwrap();
    let (text, _) = press(&ctx, &server, 1_010, "buy").await;
    assert!(text.contains(&line), "{text}");
    assert!(!text.contains("Действует"), "{text}");
    db.cleanup().await;
}

#[tokio::test]
async fn чужой_номер_подписки_не_открывает_её_продление() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let secret = plan(&db, cat, "Премиум", &[(30, 500), (90, 1_200)], PLAIN).await;
    let stranger = started(&ctx, &services, 1_011).await;
    let foreign = paid(&db, stranger, &secret).await;
    let client = started(&ctx, &services, 1_012).await;
    let own = paid(&db, client, &standard).await;
    for data in [format!("buy:{foreign}"), all(foreign), "buy:all:x".into()] {
        let (text, _) = press(&ctx, &server, 1_012, &data).await;
        assert!(!text.contains("Продление: Премиум"), "{data}: {text}");
        assert_eq!(
            cart(&services, 1_012).await.subscription_id,
            Some(own),
            "{data}"
        );
    }
    multi(&services, true).await;
    for data in [format!("buy:{foreign}"), all(foreign)] {
        let (text, _) = press(&ctx, &server, 1_012, &data).await;
        assert!(is_list(&text), "{data}: {text}");
        assert_eq!(cart(&services, 1_012).await.subscription_id, None, "{data}");
    }
    let (text, _) = press(&ctx, &server, 1_012, &format!("tb:{}:{foreign}", secret.id)).await;
    assert_eq!(text, "Какую подписку продлить?");
    db.cleanup().await;
}

#[tokio::test]
async fn кнопки_старых_сообщений_работают_без_корзины() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300)], PLAIN).await;
    let premium = plan(&db, cat, "Премиум", &[(30, 500), (90, 1_200)], PLAIN).await;
    let client = started(&ctx, &services, 1_013).await;
    let sub = paid(&db, client, &standard).await;
    let forget = async || {
        sqlx::query("DELETE FROM bot_dialogs")
            .execute(db.store.pool())
            .await
            .unwrap();
    };
    for data in [
        "sum".to_string(),
        "dv".into(),
        format!("p:{}", premium.periods[0].id),
        format!("t:{}", standard.id),
    ] {
        forget().await;
        let (text, buttons) = press(&ctx, &server, 1_013, &data).await;
        assert!(
            text.starts_with("<b>Продление: Стандарт</b>"),
            "{data}: {text}"
        );
        assert!(buttons.contains(&all(sub)), "{data}: {buttons:?}");
    }
    forget().await;
    let (text, buttons) = press(&ctx, &server, 1_013, &format!("t:{}", premium.id)).await;
    assert!(text.starts_with("<b>Премиум</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");

    forget().await;
    let (text, buttons) = press(&ctx, &server, 1_013, &format!("tb:{}:{sub}", premium.id)).await;
    assert!(text.starts_with("<b>Премиум</b>"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    db.cleanup().await;
}

#[test]
fn корзина_прежней_версии_читается() {
    let cart: Cart = serde_json::from_value(serde_json::json!({
        "subscription_id": 5, "tariff_id": 2, "period_id": 3, "extra_devices": 1
    }))
    .unwrap();
    assert!(!cart.from_list);
    assert_eq!(cart.subscription_id, Some(SubscriptionId(5)));
}

#[tokio::test]
async fn лимит_подписок_категории_не_мешает_продлению_и_не_зацикливает_назад() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    multi(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let other = category(&db, "Быстрые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    plan(&db, other, "Премиум", &[(30, 500)], PLAIN).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.tariffs()
            .set_subscription_limit(cat, Some(1))
            .await
            .unwrap();
    }
    let client = started(&ctx, &services, 1_014).await;
    let sub = paid(&db, client, &standard).await;
    let (text, buttons) = press(&ctx, &server, 1_014, &format!("buy:{sub}")).await;
    assert!(text.starts_with("<b>Продление: Стандарт</b>"), "{text}");
    assert!(!text.contains("у вас уже есть подписка"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");

    press(&ctx, &server, 1_014, "buy:new").await;
    let (text, buttons) = press(&ctx, &server, 1_014, &format!("t:{}", standard.id)).await;
    assert!(text.contains("у вас уже есть подписка"), "{text}");
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    assert!(
        !last_labels(&server)
            .await
            .contains(&"Сменить тариф".to_string())
    );
    let (text, buttons) = press(&ctx, &server, 1_014, &all(sub)).await;
    assert!(is_list(&text), "{text}");
    assert!(buttons.contains(&format!("buy:{sub}")), "{buttons:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn экран_продления_есть_на_английском() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Standard", &[(30, 300), (90, 800)], PLAIN).await;
    plan(&db, cat, "Premium", &[(30, 500)], PLAIN).await;
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0;
    services
        .settings_ops()
        .update_languages(
            &Languages {
                english: true,
                default: Locale::En,
            },
            admin,
        )
        .await
        .unwrap();
    let client = started(&ctx, &services, 1_015).await;
    sqlx::query("UPDATE clients SET locale = 'en' WHERE id = $1")
        .bind(client.0)
        .execute(db.store.pool())
        .await
        .unwrap();
    paid(&db, client, &standard).await;
    let (text, _) = press(&ctx, &server, 1_015, "buy").await;
    assert!(
        text.starts_with("<b>Renewal: Standard</b>\nActive until "),
        "{text}"
    );
    assert!(text.ends_with("Choose a period:"), "{text}");
    assert!(
        last_labels(&server)
            .await
            .contains(&"Change plan".to_string())
    );
    db.cleanup().await;
}

#[tokio::test]
async fn отказ_в_оплате_на_первом_экране_продления_оставляет_смену_тарифа() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300)], PLAIN).await;
    let family = plan(
        &db,
        cat,
        "Семейный",
        &[(30, 700)],
        Plan {
            included: 9,
            ..PLAIN
        },
    )
    .await;
    let client = started(&ctx, &services, 1_016).await;
    let until = Utc::now() + Duration::days(20);
    let sub = held(
        &db,
        client,
        Some(&standard),
        SubscriptionKind::Paid,
        2,
        until,
    )
    .await;
    sqlx::query("ALTER TABLE provider_subscriptions ALTER COLUMN first_payment_id DROP NOT NULL")
        .execute(db.store.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO provider_subscriptions (provider, external_id, client_id, subscription_id, \
         days, offer_id, periodicity, amount_minor, currency, email, status) \
         VALUES ('lava', 'contract-1', $1, $2, 30, 'offer', 'MONTHLY', 300, 'USD', '', 'active')",
    )
    .bind(client.0)
    .bind(sub.0)
    .execute(db.store.pool())
    .await
    .unwrap();
    let (text, _) = press(&ctx, &server, 1_016, "buy").await;
    assert!(
        text.contains("выберите тариф с нужным числом устройств"),
        "{text}"
    );
    assert_eq!(rows(&server).await, [vec![all(sub)], vec!["m".to_string()]]);
    let (text, buttons) = press(&ctx, &server, 1_016, &all(sub)).await;
    assert!(is_list(&text), "{text}");
    assert!(buttons.contains(&format!("t:{}", family.id)), "{buttons:?}");
    let (_, buttons) = press(&ctx, &server, 1_016, &format!("t:{}", family.id)).await;
    assert!(buttons.contains(&all(sub)), "{buttons:?}");
    db.cleanup().await;
}

async fn ask_first(services: &Services, on: bool) -> AdminId {
    let (admin, _) = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-первого-шага")
        .await
        .unwrap();
    services
        .bot_layout()
        .update(
            &sn_services::bot_layout::LayoutUpdate {
                buy_ask: Some(on),
                ..Default::default()
            },
            admin,
        )
        .await
        .unwrap();
    admin
}

#[tokio::test]
async fn из_покупки_через_баланс_к_суммам_и_обратно() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    multi(&services, true).await;
    let admin = ask_first(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let tariff = plan(&db, cat, "Стандарт", &[(30, 300)], PLAIN).await;
    let chat = 1_055;
    let client = started(&ctx, &services, chat).await;
    paid(&db, client, &tariff).await;
    let (_, before) = press(&ctx, &server, chat, "buy").await;
    assert_eq!(before, ["buy:renew", "buy:new", "m"]);

    let update = serde_json::from_value(serde_json::json!({
        "buttons": {
            "buy.btn.balance": {"text": "💼 Мой баланс"},
            "bal.btn.topup": {},
            "menu.btn.balance": {"hidden": true}
        },
        "texts": {"bal.choose_amount": "Выберите сумму"}
    }))
    .unwrap();
    services
        .bot_content_ops()
        .update_content(&update, admin)
        .await
        .unwrap();
    let (_, menu) = press(&ctx, &server, chat, "m").await;
    assert!(!menu.iter().any(|b| b == "bal"));
    let (_, buttons) = press(&ctx, &server, chat, "buy").await;
    assert_eq!(buttons, ["buy:renew", "buy:new", "bal:buy", "m"]);
    assert_eq!(rows(&server).await[2], ["bal:buy"]);
    assert_eq!(last_labels(&server).await[2], "💼 Мой баланс");

    let (text, balance) = press(&ctx, &server, chat, &buttons[2]).await;
    assert!(text.contains("На балансе"), "{text}");
    assert_eq!(balance, ["amounts", "buy", "m"]);
    let (text, amounts) = press(&ctx, &server, chat, &balance[0]).await;
    assert_eq!(text, "Выберите сумму");
    assert!(amounts.iter().any(|b| b.starts_with("top:")));
    assert!(amounts.iter().any(|b| b == "topx"));
    assert!(amounts.iter().any(|b| b == "bal:buy"));
    let (_, cancel) = press(&ctx, &server, chat, "topx").await;
    assert_eq!(cancel, ["amounts"]);
    assert_eq!(press(&ctx, &server, chat, &cancel[0]).await.1, amounts);
    assert_eq!(press(&ctx, &server, chat, "bal:buy").await.1, balance);
    assert_eq!(press(&ctx, &server, chat, "buy").await.1, buttons);
    assert_eq!(press(&ctx, &server, chat, "bal").await.1, ["amounts", "m"]);
    assert!(
        press(&ctx, &server, chat, "amounts")
            .await
            .1
            .iter()
            .any(|b| b == "bal")
    );

    super::reference::put_setting(
        &services,
        &keys::provider(sn_domain::payment::providers::BALANCE),
        serde_json::json!({"enabled": false}),
    )
    .await;
    let (_, disabled) = press(&ctx, &server, chat, "buy").await;
    assert_eq!(disabled, before);
    let (off, buttons) = press(&ctx, &server, chat, "amounts").await;
    assert!(off.contains("Пополнить баланс сейчас нельзя"), "{off}");
    assert_eq!(buttons, ["m"]);
    db.cleanup().await;
}

#[tokio::test]
async fn сначала_продлить_или_новая_и_только_потом_какую_подписку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    multi(&services, true).await;
    let base = category(&db, "Базовые").await;
    let fast = category(&db, "Быстрые").await;
    let standard = plan(&db, base, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let premium = plan(&db, fast, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    let client = started(&ctx, &services, 1_051).await;
    let first = paid(&db, client, &standard).await;
    let second = paid(&db, client, &premium).await;
    ask_first(&services, true).await;

    let (text, _) = press(&ctx, &server, 1_051, "buy").await;
    assert_eq!(text, "Продлить подписку или оформить новую?");
    assert_eq!(
        rows(&server).await,
        [
            vec!["buy:renew".to_string()],
            vec!["buy:new".to_string()],
            vec!["m".to_string()],
        ]
    );
    assert_eq!(
        last_labels(&server).await[..2],
        ["Продлить".to_string(), "Новая подписка".to_string()]
    );

    let list = [
        vec![format!("buy:{first}")],
        vec![format!("buy:{second}")],
        vec!["buy".to_string(), "m".to_string()],
    ];
    let (text, _) = press(&ctx, &server, 1_051, "buy:renew").await;
    assert_eq!(text, "Какую подписку продлить?");
    assert_eq!(rows(&server).await, list);

    let (text, _) = press(&ctx, &server, 1_051, &format!("buy:{second}")).await;
    assert!(text.starts_with("<b>Продление: Премиум · 2</b>"), "{text}");
    assert_eq!(
        rows(&server).await.last().unwrap(),
        &vec!["buy:renew".to_string(), "m".to_string()]
    );
    let (text, _) = press(&ctx, &server, 1_051, &all(second)).await;
    assert!(is_list(&text), "{text}");
    assert_eq!(
        rows(&server).await.last().unwrap(),
        &vec![format!("buy:{second}"), "m".to_string()]
    );

    let (text, _) = press(&ctx, &server, 1_051, "buy:new").await;
    assert!(is_list(&text), "{text}");
    assert_eq!(cart(&services, 1_051).await.subscription_id, None);
    assert_eq!(
        rows(&server).await.last().unwrap(),
        &vec!["buy".to_string(), "m".to_string()]
    );

    ask_first(&services, false).await;
    for data in ["buy", "buy:renew"] {
        let (text, _) = press(&ctx, &server, 1_051, data).await;
        assert_eq!(text, "Какую подписку продлить?", "{data}");
        assert_eq!(
            rows(&server).await,
            [
                vec![format!("buy:{first}")],
                vec![format!("buy:{second}")],
                vec!["buy:new".to_string()],
                vec!["m".to_string()],
            ],
            "{data}"
        );
    }
    let (text, _) = press(&ctx, &server, 1_051, "buy:new").await;
    assert!(is_list(&text), "{text}");
    assert_eq!(rows(&server).await.last().unwrap(), &vec!["m".to_string()]);
    db.cleanup().await;
}

#[tokio::test]
async fn с_одной_подпиской_продлить_сразу_открывает_её() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    multi(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    ask_first(&services, true).await;

    let client = started(&ctx, &services, 1_052).await;
    let (text, _) = press(&ctx, &server, 1_052, "buy").await;
    assert!(text.starts_with("<b>Стандарт</b>"), "{text}");
    assert_eq!(rows(&server).await.last().unwrap(), &vec!["m".to_string()]);

    let sub = paid(&db, client, &standard).await;
    let (text, _) = press(&ctx, &server, 1_052, "buy").await;
    assert_eq!(text, "Продлить подписку или оформить новую?");
    let (text, _) = press(&ctx, &server, 1_052, "buy:renew").await;
    assert!(text.starts_with("<b>Продление: Стандарт</b>"), "{text}");
    assert_eq!(cart(&services, 1_052).await.subscription_id, Some(sub));
    assert_eq!(
        rows(&server).await.last().unwrap(),
        &vec!["buy".to_string(), "m".to_string()]
    );
    let (text, _) = press(&ctx, &server, 1_052, "buy:new").await;
    assert!(text.starts_with("<b>Стандарт</b>"), "{text}");
    assert_eq!(
        rows(&server).await.last().unwrap(),
        &vec!["buy".to_string(), "m".to_string()]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn когда_подписка_одна_на_клиента_бот_не_спрашивает() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    let cat = category(&db, "Базовые").await;
    let standard = plan(&db, cat, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let client = started(&ctx, &services, 1_053).await;
    let first = paid(&db, client, &standard).await;
    ask_first(&services, true).await;
    for data in ["buy", "buy:renew"] {
        let (text, _) = press(&ctx, &server, 1_053, data).await;
        assert!(
            text.starts_with("<b>Продление: Стандарт</b>"),
            "{data}: {text}"
        );
        assert_eq!(
            rows(&server).await.last().unwrap(),
            &vec!["m".to_string()],
            "{data}"
        );
    }
    let second = paid(&db, client, &standard).await;
    for data in ["buy", "buy:renew"] {
        let (text, _) = press(&ctx, &server, 1_053, data).await;
        assert_eq!(text, "Какую подписку продлить?", "{data}");
        assert_eq!(
            rows(&server).await,
            [
                vec![format!("buy:{first}")],
                vec![format!("buy:{second}")],
                vec!["m".to_string()],
            ],
            "{data}"
        );
    }
    db.cleanup().await;
}

async fn scoped(services: &Services, scope: RenewalScope) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions::new(true, scope),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
}

#[tokio::test]
async fn правило_своего_тарифа_не_предлагает_сменить_его() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    scoped(&services, RenewalScope::Own).await;
    let base = category(&db, "Базовые").await;
    let fast = category(&db, "Быстрые").await;
    let standard = plan(&db, base, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let large = plan(&db, base, "Большой", &[(30, 400), (90, 900)], PLAIN).await;
    let premium = plan(&db, fast, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    let client = started(&ctx, &services, 1_101).await;
    let sub = paid(&db, client, &standard).await;

    let (renewing, buttons) = press(&ctx, &server, 1_101, &format!("buy:{sub}")).await;
    assert!(
        renewing.starts_with("<b>Продление: Стандарт</b>"),
        "{renewing}"
    );
    assert!(!has_change(&buttons), "{buttons:?}");
    for old in [
        all(sub),
        format!("t:{}", large.id),
        format!("t:{}", premium.id),
        format!("p:{}", premium.periods[0].id),
    ] {
        let (text, buttons) = press(&ctx, &server, 1_101, &old).await;
        assert_eq!(text, renewing, "{old}");
        assert!(!has_change(&buttons), "{old} {buttons:?}");
    }
    press(
        &ctx,
        &server,
        1_101,
        &format!("p:{}", standard.periods[1].id),
    )
    .await;
    let (text, _) = press(&ctx, &server, 1_101, "sum").await;
    assert!(text.contains("<b>Оплата</b>"), "{text}");

    press(&ctx, &server, 1_101, "buy:new").await;
    let (text, buttons) = (last_text(&server).await, last_buttons(&server).await);
    assert!(is_list(&text), "{text}");
    for tariff in [&standard, &large, &premium] {
        assert!(buttons.contains(&format!("t:{}", tariff.id)), "{buttons:?}");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn правило_категории_показывает_при_смене_только_её_тарифы() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    scoped(&services, RenewalScope::Category).await;
    let base = category(&db, "Базовые").await;
    let fast = category(&db, "Быстрые").await;
    let standard = plan(&db, base, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let large = plan(&db, base, "Большой", &[(30, 400), (90, 900)], PLAIN).await;
    let premium = plan(&db, fast, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    let client = started(&ctx, &services, 1_102).await;
    let first = paid(&db, client, &standard).await;
    let second = paid(&db, client, &premium).await;

    let (_, buttons) = press(&ctx, &server, 1_102, &format!("buy:{second}")).await;
    assert!(!has_change(&buttons), "в категории один тариф: {buttons:?}");
    let (_, buttons) = press(&ctx, &server, 1_102, &format!("buy:{first}")).await;
    assert!(buttons.contains(&all(first)), "{buttons:?}");
    let (text, _) = press(&ctx, &server, 1_102, &all(first)).await;
    assert!(is_list(&text), "{text}");
    assert_eq!(
        rows(&server).await,
        [
            vec![format!("t:{}", standard.id)],
            vec![format!("t:{}", large.id)],
            vec![format!("buy:{first}"), "m".to_string()],
        ]
    );
    press(&ctx, &server, 1_102, &format!("t:{}", large.id)).await;
    press(&ctx, &server, 1_102, &format!("p:{}", large.periods[0].id)).await;
    let (text, _) = press(&ctx, &server, 1_102, "sum").await;
    assert!(text.contains("<b>Оплата</b>\nБольшой · 30"), "{text}");
    assert!(text.contains("Продление: подписка будет"), "{text}");
    db.cleanup().await;
}

#[tokio::test]
async fn после_снятия_своего_тарифа_бот_предлагает_его_категорию_а_пустую_заменяет_всеми() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    scoped(&services, RenewalScope::Own).await;
    let base = category(&db, "Базовые").await;
    let fast = category(&db, "Быстрые").await;
    let standard = plan(&db, base, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let large = plan(&db, base, "Большой", &[(30, 400), (90, 900)], PLAIN).await;
    let small = plan(&db, base, "Малый", &[(30, 200), (90, 500)], PLAIN).await;
    let premium = plan(&db, fast, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    let client = started(&ctx, &services, 1_103).await;
    let sub = paid(&db, client, &standard).await;
    let off = async |tariff: &Tariff| {
        let mut conn = db.store.conn().await.unwrap();
        conn.tariffs().set_on_sale(tariff.id, false).await.unwrap();
    };
    off(&standard).await;
    let (text, buttons) = press(&ctx, &server, 1_103, &format!("buy:{sub}")).await;
    assert!(is_list(&text), "{text}");
    for tariff in [&large, &small] {
        assert!(buttons.contains(&format!("t:{}", tariff.id)), "{buttons:?}");
    }
    assert!(
        !buttons.contains(&format!("t:{}", premium.id)),
        "{buttons:?}"
    );
    off(&large).await;
    off(&small).await;
    press(&ctx, &server, 1_103, &format!("buy:{sub}")).await;
    let (_, buttons) = press(
        &ctx,
        &server,
        1_103,
        &format!("p:{}", premium.periods[0].id),
    )
    .await;
    assert!(!buttons.is_empty());
    let (text, _) = press(&ctx, &server, 1_103, "sum").await;
    assert!(text.contains("<b>Оплата</b>"), "{text}");
    db.cleanup().await;
}

#[tokio::test]
async fn в_полной_категории_неподходящий_тариф_ведёт_к_продлению_своей_подписки() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    scoped(&services, RenewalScope::Own).await;
    let base = category(&db, "Базовые").await;
    let fast = category(&db, "Быстрые").await;
    let standard = plan(&db, base, "Стандарт", &[(30, 300), (90, 800)], PLAIN).await;
    let large = plan(&db, base, "Большой", &[(30, 400), (90, 900)], PLAIN).await;
    let premium = plan(&db, fast, "Премиум", &[(30, 500), (90, 1_400)], PLAIN).await;
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.tariffs()
            .set_subscription_limit(base, Some(1))
            .await
            .unwrap();
    }
    let client = started(&ctx, &services, 1_104).await;
    paid(&db, client, &standard).await;
    let (_, buttons) = press(&ctx, &server, 1_104, "buy:new").await;
    for (tariff, shown) in [(&standard, true), (&large, false), (&premium, true)] {
        assert_eq!(
            buttons.contains(&format!("t:{}", tariff.id)),
            shown,
            "{} {buttons:?}",
            tariff.name
        );
    }
    let (text, _) = press(&ctx, &server, 1_104, &format!("t:{}", large.id)).await;
    assert!(text.starts_with("<b>Продление: Стандарт</b>"), "{text}");
    press(&ctx, &server, 1_104, "buy:new").await;
    let (text, buttons) = press(&ctx, &server, 1_104, &format!("t:{}", standard.id)).await;
    assert!(text.contains("у вас уже есть подписка"), "{text}");
    assert!(buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    db.cleanup().await;
}

async fn renewal_only(services: &Services, tariff: &Tariff) {
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0;
    services
        .tariffs()
        .set_on_sale(tariff.id, false, Some(true), admin)
        .await
        .unwrap();
}

const STAYS: &str = "Тариф снят с продажи, но для вас продление открыто";
const LEAVES: &str = "Тариф «Старт» снят с продажи: если перейти с него, вернуться не получится.";

#[tokio::test]
async fn тариф_только_для_продления_продлевается_в_боте_и_не_виден_остальным() {
    for several in [true, false] {
        let Some((db, services, server, ctx)) = setup().await else {
            return;
        };
        options(&services, false).await;
        multi(&services, several).await;
        let cat = category(&db, "Базовые").await;
        let old = plan(&db, cat, "Старт", &[(30, 200), (90, 500)], PLAIN).await;
        let new = plan(&db, cat, "Базовый", &[(30, 300), (90, 800)], PLAIN).await;
        plan(&db, cat, "Семейный", &[(30, 500), (90, 1_200)], PLAIN).await;
        let client = started(&ctx, &services, 1_061).await;
        let sub = paid(&db, client, &old).await;
        renewal_only(&services, &old).await;

        let (text, buttons) = press(&ctx, &server, 1_061, &format!("buy:{sub}")).await;
        assert!(!is_list(&text), "{text}");
        assert!(text.contains("Старт") && text.contains(STAYS), "{text}");
        assert!(!text.contains("\n\n\n"), "{text}");
        assert!(!text.contains("вернуться не получится"), "{text}");
        assert!(has_change(&buttons), "{buttons:?}");
        let (text, _) = press(&ctx, &server, 1_061, &all(sub)).await;
        assert!(is_list(&text), "{text}");
        assert!(
            last_labels(&server)
                .await
                .iter()
                .any(|l| l.contains("Старт"))
        );
        let (text, _) = press(&ctx, &server, 1_061, &format!("t:{}", new.id)).await;
        assert!(text.contains(LEAVES), "{text}");
        assert!(!text.contains(STAYS), "{text}");
        assert!(!text.contains("\n\n\n"), "{text}");

        started(&ctx, &services, 1_062).await;
        let (text, _) = press(&ctx, &server, 1_062, "buy").await;
        assert!(is_list(&text), "{text}");
        assert!(
            !last_labels(&server)
                .await
                .iter()
                .any(|l| l.contains("Старт"))
        );
        let (text, _) = press(&ctx, &server, 1_062, &format!("t:{}", old.id)).await;
        assert!(!text.contains(STAYS), "{text}");
        assert_ne!(cart(&services, 1_062).await.tariff_id, Some(old.id));

        if several {
            let (text, _) = press(&ctx, &server, 1_061, "buy:new").await;
            assert!(is_list(&text), "{text}");
            assert!(
                !last_labels(&server)
                    .await
                    .iter()
                    .any(|l| l.contains("Старт"))
            );
        }
        db.cleanup().await;
    }
}

#[tokio::test]
async fn перед_оплатой_без_экрана_тарифа_бот_тоже_предупреждает_о_переходе() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options(&services, false).await;
    multi(&services, true).await;
    let cat = category(&db, "Базовые").await;
    let single = Plan { extra: 0, ..PLAIN };
    let old = plan(&db, cat, "Старт", &[(30, 200)], single).await;
    let single = Plan { extra: 0, ..PLAIN };
    let new = plan(&db, cat, "Базовый", &[(30, 300)], single).await;
    let client = started(&ctx, &services, 1_063).await;
    let sub = paid(&db, client, &old).await;
    renewal_only(&services, &old).await;
    let (text, _) = press(&ctx, &server, 1_063, &format!("buy:{sub}")).await;
    assert!(text.contains(STAYS), "{text}");
    press(&ctx, &server, 1_063, &all(sub)).await;
    let (text, _) = press(&ctx, &server, 1_063, &format!("t:{}", new.id)).await;
    assert!(text.contains(LEAVES), "{text}");
    assert_eq!(text.matches("вернуться не получится").count(), 1, "{text}");
    assert!(!text.contains("\n\n\n"), "{text}");
    db.cleanup().await;
}
