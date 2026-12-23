use super::*;
use chrono::{Duration, Utc};
use sn_domain::ids::{RemnaUserId, SquadId, SubscriptionId};
use sn_domain::settings::{MultiSubscriptions, keys};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::GIB;
use sn_store::NewSubscription;

pub(super) async fn tariff_in(db: &TestDb, category: &str, name: &str) -> Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: category.into(),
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
            name: name.into(),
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

pub(super) async fn give(
    db: &TestDb,
    client_id: ClientId,
    tariff: &Tariff,
    user: i64,
) -> SubscriptionId {
    give_mirror(
        db,
        client_id,
        tariff,
        user,
        RemnaMirror {
            status: Some(SubscriptionStatus::Active),
            expire_at: Some(Utc::now() + Duration::days(20)),
            ..RemnaMirror::default()
        },
    )
    .await
}

async fn give_mirror(
    db: &TestDb,
    client_id: ClientId,
    tariff: &Tariff,
    user: i64,
    mirror: RemnaMirror,
) -> SubscriptionId {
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
                user_id: RemnaUserId(user),
                username: format!("morozov_a_{user}"),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    conn.subscriptions()
        .apply_mirror(subscription.id, &mirror)
        .await
        .unwrap();
    subscription.id
}

pub(super) async fn set_multi(services: &Services, enabled: bool) {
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

#[tokio::test]
async fn переход_на_другую_категорию_предупреждает_перед_оплатой() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    let premium = tariff_in(&db, "Быстрый", "Премиум").await;
    handle_update(&ctx, text_update(1, 701, "/start")).await;
    let client = client_of(&services, 701).await.unwrap();
    let only = give(&db, client.id, &standard, 77).await;
    handle_update(&ctx, callback_update(2, 701, "buy")).await;
    let renewal = last_text(&server).await;
    assert!(
        renewal.starts_with("<b>Продление: Стандарт</b>\n"),
        "{renewal}"
    );
    let list = format!("buy:all:{only}");
    assert!(last_buttons(&server).await.contains(&list));
    handle_update(&ctx, callback_update(7, 701, &list)).await;
    let catalog = last_buttons(&server).await;
    assert!(
        catalog.contains(&format!("t:{}", premium.id)),
        "{catalog:?}"
    );
    let cart = Session::load(&services, 701).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id, Some(only));
    handle_update(&ctx, callback_update(3, 701, &format!("t:{}", premium.id))).await;
    handle_update(
        &ctx,
        callback_update(4, 701, &format!("p:{}", premium.periods[0].id)),
    )
    .await;
    let summary = last_text(&server).await;
    assert!(
        summary.contains("<b>Будет переход на тариф «Премиум».</b>"),
        "{summary}"
    );
    assert!(
        summary.contains(
            "Текущая подписка (Стандарт) будет удалена, новая станет доступна сразу после оплаты"
        ),
        "{summary}"
    );
    let warning = summary.find("Будет переход").unwrap();
    let total = summary.find("К оплате").unwrap();
    assert!(warning < total, "{summary}");
    handle_update(&ctx, callback_update(5, 701, &format!("t:{}", standard.id))).await;
    handle_update(
        &ctx,
        callback_update(6, 701, &format!("p:{}", standard.periods[0].id)),
    )
    .await;
    let summary = last_text(&server).await;
    assert!(
        summary.contains("Продление: подписка будет действовать до"),
        "{summary}"
    );
    assert!(!summary.contains("переход"), "{summary}");
    db.cleanup().await;
}

#[tokio::test]
async fn новая_подписка_в_боте_только_с_мультиподписками() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    handle_update(&ctx, text_update(1, 702, "/start")).await;
    let client = client_of(&services, 702).await.unwrap();
    let only = give(&db, client.id, &standard, 78).await;
    handle_update(&ctx, callback_update(2, 702, "buy:new")).await;
    let cart = Session::load(&services, 702).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id, Some(only));
    set_multi(&services, true).await;
    handle_update(&ctx, callback_update(3, 702, "buy")).await;
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&format!("buy:{only}")), "{buttons:?}");
    assert!(buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    handle_update(&ctx, callback_update(4, 702, "buy:new")).await;
    let cart = Session::load(&services, 702).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id, None);
    let second = give(&db, client.id, &standard, 79).await;
    set_multi(&services, false).await;
    handle_update(&ctx, callback_update(5, 702, "buy")).await;
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&format!("buy:{only}")), "{buttons:?}");
    assert!(buttons.contains(&format!("buy:{second}")), "{buttons:?}");
    assert!(!buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    db.cleanup().await;
}

fn detailed(expire_at: chrono::DateTime<Utc>) -> RemnaMirror {
    RemnaMirror {
        status: Some(SubscriptionStatus::Active),
        expire_at: Some(expire_at),
        traffic_used_bytes: Some(12 * GIB),
        traffic_limit_bytes: Some(300 * GIB),
        hwid_limit: Some(3),
        devices_count: Some(1),
        ..RemnaMirror::default()
    }
}

#[tokio::test]
async fn меню_с_одной_подпиской_показывает_подробности() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Базовый").await;
    handle_update(&ctx, text_update(1, 704, "/start")).await;
    let client = client_of(&services, 704).await.unwrap();
    let expire_at = Utc::now() + Duration::days(30) - Duration::minutes(5);
    give_mirror(&db, client.id, &standard, 80, detailed(expire_at)).await;
    handle_update(&ctx, callback_update(2, 704, "m")).await;
    let menu = last_text(&server).await;
    let offset = services.settings().remna_offset();
    let expected = [
        "<b>Базовый</b> · активна".to_string(),
        format!(
            "До {}, осталось 30\u{a0}дней",
            crate::text::date(expire_at, offset)
        ),
        "Трафик: 12\u{a0}ГБ из 300\u{a0}ГБ".to_string(),
        "Устройства: 1 из 3".to_string(),
        "Баланс: $0.00".to_string(),
    ];
    for line in &expected {
        assert!(menu.contains(line.as_str()), "{line:?} нет в меню:\n{menu}");
    }
    assert_eq!(menu.matches("Базовый").count(), 1, "{menu}");
    assert!(!menu.contains("Базовый: активна"), "{menu}");

    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider(sn_domain::payment::providers::BALANCE),
                &serde_json::json!({"enabled": false}),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    handle_update(&ctx, callback_update(3, 704, "m")).await;
    let menu = last_text(&server).await;
    assert!(menu.contains("Устройства: 1 из 3"), "{menu}");
    assert!(!menu.contains("Баланс"), "{menu}");
    db.cleanup().await;
}

#[tokio::test]
async fn меню_без_лимитов_и_с_истёкшей_подпиской() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Базовый").await;
    handle_update(&ctx, text_update(1, 705, "/start")).await;
    let client = client_of(&services, 705).await.unwrap();
    let ended = Utc::now() - Duration::days(2);
    give_mirror(
        &db,
        client.id,
        &standard,
        81,
        RemnaMirror {
            status: Some(SubscriptionStatus::Expired),
            expire_at: Some(ended),
            traffic_limit_bytes: Some(0),
            hwid_limit: Some(0),
            devices_count: Some(2),
            ..RemnaMirror::default()
        },
    )
    .await;
    handle_update(&ctx, callback_update(2, 705, "m")).await;
    let menu = last_text(&server).await;
    let offset = services.settings().remna_offset();
    assert!(menu.contains("<b>Базовый</b> · истекла"), "{menu}");
    assert!(
        menu.contains(&format!("Закончилась {}", crate::text::date(ended, offset))),
        "{menu}"
    );
    assert!(menu.contains("Трафик: без лимита"), "{menu}");
    assert!(!menu.contains("Устройства"), "{menu}");
    handle_update(&ctx, callback_update(3, 705, "subs")).await;
    let screen = last_text(&server).await;
    assert!(screen.contains("Базовый"), "{screen}");
    assert!(!screen.contains("из 0"), "{screen}");
    db.cleanup().await;
}

#[tokio::test]
async fn меню_с_двумя_подписками_короткими_строками() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Базовый").await;
    let premium = tariff_in(&db, "Быстрый", "Премиум").await;
    handle_update(&ctx, text_update(1, 706, "/start")).await;
    let client = client_of(&services, 706).await.unwrap();
    let expire_at = Utc::now() + Duration::days(30);
    give_mirror(&db, client.id, &standard, 82, detailed(expire_at)).await;
    give_mirror(&db, client.id, &premium, 83, detailed(expire_at)).await;
    let ended_at = Utc::now() - Duration::days(3);
    let ended = RemnaMirror {
        status: Some(SubscriptionStatus::Expired),
        ..detailed(ended_at)
    };
    let old = tariff_in(&db, "Старый", "Прошлый").await;
    give_mirror(&db, client.id, &old, 84, ended).await;
    handle_update(&ctx, callback_update(2, 706, "m")).await;
    let menu = last_text(&server).await;
    let offset = services.settings().remna_offset();
    let date = crate::text::date(expire_at, offset);
    for (n, tariff) in [(1, "Базовый"), (2, "Премиум")] {
        let line = format!("🟢 {n}. {tariff}: активна, до {date}");
        assert_eq!(menu.matches(line.as_str()).count(), 1, "{line:?}:\n{menu}");
    }
    let line = format!(
        "🔴 3. Прошлый: истекла, до {}",
        crate::text::date(ended_at, offset)
    );
    assert_eq!(menu.matches(line.as_str()).count(), 1, "{line:?}:\n{menu}");
    assert!(!menu.contains("Трафик"), "{menu}");
    assert!(!menu.contains("Баланс"), "{menu}");
    db.cleanup().await;
}

#[tokio::test]
async fn при_лимите_категории_бот_продлевает_её_подписку_или_просит_выбрать() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "С обходом", "Стандарт").await;
    set_multi(&services, true).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.tariffs()
            .set_subscription_limit(standard.category_id, Some(1))
            .await
            .unwrap();
    }
    handle_update(&ctx, text_update(1, 705, "/start")).await;
    let client = client_of(&services, 705).await.unwrap();
    let first = give(&db, client.id, &standard, 83).await;
    handle_update(&ctx, callback_update(2, 705, "buy:new")).await;
    let screen = last_text(&server).await;
    assert!(
        screen.contains("В категории «С обходом» у вас уже есть подписка: оплата продлит её."),
        "{screen}"
    );
    let cart = Session::load(&services, 705).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id, Some(first));
    let second = give(&db, client.id, &standard, 84).await;
    super::content::put_setting(
        &services,
        sn_services::bot_content::CONTENT_KEY,
        serde_json::json!({
            "buttons": {"buy.btn.extend_item": {"text": "{status_emoji} #{sub_index} {plan}"}}
        }),
    )
    .await;
    handle_update(&ctx, callback_update(4, 705, "buy:new")).await;
    let screen = last_text(&server).await;
    assert!(
        screen.contains("В категории «С обходом» новую подписку оформить нельзя."),
        "{screen}"
    );
    assert_eq!(
        &last_labels(&server).await[..2],
        ["✅ #1 Стандарт", "✅ #2 Стандарт"]
    );
    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&format!("tb:{}:{first}", standard.id)),
        "{buttons:?}"
    );
    assert!(
        buttons.contains(&format!("tb:{}:{second}", standard.id)),
        "{buttons:?}"
    );
    assert!(buttons.contains(&"buy".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"buy:new".to_string()), "{buttons:?}");
    handle_update(
        &ctx,
        callback_update(6, 705, &format!("tb:{}:{second}", standard.id)),
    )
    .await;
    let cart = Session::load(&services, 705).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id, Some(second));
    handle_update(
        &ctx,
        callback_update(7, 705, &format!("p:{}", standard.periods[0].id)),
    )
    .await;
    let summary = last_text(&server).await;
    assert!(
        summary.contains("Продление: подписка будет действовать до"),
        "{summary}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn список_подписок_в_боте_подписан_номерами_по_порядку_покупки() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Стандарт").await;
    let premium = tariff_in(&db, "Быстрый", "Премиум").await;
    set_multi(&services, true).await;
    handle_update(&ctx, text_update(1, 703, "/start")).await;
    let client = client_of(&services, 703).await.unwrap();
    let first = give(&db, client.id, &standard, 81).await;
    let second = give(&db, client.id, &standard, 82).await;
    let third = give(&db, client.id, &premium, 83).await;
    handle_update(&ctx, callback_update(2, 703, "subs")).await;
    let labels = last_labels(&server).await;
    assert!(labels[0].starts_with("Стандарт · 1 · до "), "{labels:?}");
    assert!(labels[1].starts_with("Стандарт · 2 · до "), "{labels:?}");
    assert!(labels[2].starts_with("Премиум · 3 · до "), "{labels:?}");
    assert!(labels.iter().all(|l| !l.contains("morozov")), "{labels:?}");
    assert_eq!(
        last_buttons(&server).await[..3],
        [
            format!("sub:{first}"),
            format!("sub:{second}"),
            format!("sub:{third}")
        ]
    );
    handle_update(&ctx, callback_update(3, 703, "buy")).await;
    let labels = last_labels(&server).await;
    assert!(
        labels.iter().any(|l| l.contains("Стандарт · 2 · до ")),
        "{labels:?}"
    );
    assert!(labels.iter().all(|l| !l.contains("morozov")), "{labels:?}");
    db.cleanup().await;
}

#[tokio::test]
async fn строки_и_кнопки_подписок_показывают_срок_статус_и_трафик() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "🌐 Базовый").await;
    let limited = tariff_in(&db, "Пакеты", "🔓 Премиум").await;
    set_multi(&services, true).await;
    super::content::put_setting(&services, sn_services::bot_content::CONTENT_KEY, serde_json::json!({
        "texts": {"sub.choose": "Мои подписки", "sub.list_item": "{icon} #{sub_index} — {validity}{usage}"},
        "buttons": {"sub.btn.item": {"text": "{status_emoji} #{sub_index} {plan} ({remaining})"}}
    })).await;
    handle_update(&ctx, text_update(1, 776, "/start")).await;
    let client = client_of(&services, 776).await.unwrap();
    let now = services.now();
    let date = |n| {
        (now + Duration::days(n))
            .with_timezone(&services.settings().remna_offset())
            .format("%d.%m.%Y")
            .to_string()
    };
    for (id, tariff, days, limit) in [
        (1, &standard, 211, None),
        (2, &limited, 4, Some(90 * GIB)),
        (3, &standard, -1, None),
    ] {
        give_mirror(
            &db,
            client.id,
            tariff,
            id,
            RemnaMirror {
                status: Some(SubscriptionStatus::Active),
                expire_at: Some(now + Duration::days(days)),
                traffic_used_bytes: Some(20 * GIB),
                traffic_limit_bytes: limit,
                ..Default::default()
            },
        )
        .await;
    }
    handle_update(&ctx, callback_update(2, 776, "subs")).await;
    assert_eq!(
        last_text(&server).await.replace('\u{a0}', " "),
        format!(
            "Мои подписки\n🌐 #1 — 211 дн. до {}\n🔓 #2 — 4 дн. до {} | 20/90 ГБ\n🌐 #3 — ❌ истекла",
            date(211),
            date(4)
        )
    );
    assert_eq!(
        &last_labels(&server).await[..3],
        [
            "✅ #1 🌐 Базовый (211 дн.)",
            "✅ #2 🔓 Премиум (4 дн.)",
            "❌ #3 🌐 Базовый (истекла)"
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn выбор_продления_показывает_статус_и_дату_по_своему_шаблону() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let plan = tariff_in(&db, "Пакеты", "Базовый").await;
    set_multi(&services, true).await;
    super::content::put_setting(&services, sn_services::bot_content::CONTENT_KEY, serde_json::json!({
        "texts": {"sub.list_item": "Не показывать при продлении"},
        "buttons": {
            "buy.btn.extend_item": {"text": "{status_emoji} #{sub_index} {plan} · {remaining} · {date_full}"},
            "buy.btn.extend_item_open": {"text": "{mark} {tariff}"},
            "sub.btn.item": {"text": "Карточка {sub_index}"}
        }
    })).await;
    handle_update(&ctx, text_update(1, 777, "/start")).await;
    let client = client_of(&services, 777).await.unwrap();
    let now = services.now();
    let mut actions = Vec::new();
    for (user, days) in [(1, Some(4)), (2, Some(-1)), (3, None)] {
        let id = give_mirror(
            &db,
            client.id,
            &plan,
            user,
            RemnaMirror {
                status: Some(SubscriptionStatus::Active),
                expire_at: days.map(|n| now + Duration::days(n)),
                ..Default::default()
            },
        )
        .await;
        actions.push(format!("buy:{id}"));
    }
    handle_update(&ctx, callback_update(2, 777, "buy:renew")).await;
    let date = |days| {
        (now + Duration::days(days))
            .with_timezone(&services.settings().remna_offset())
            .format("%d.%m.%Y")
            .to_string()
    };
    assert_eq!(
        &last_labels(&server).await[..3],
        [
            format!("✅ #1 Базовый · 4 дн. · {}", date(4)),
            format!("❌ #2 Базовый · истекла · {}", date(-1)),
            "🟢 Базовый · 3".to_string(),
        ]
    );
    assert_eq!(&last_buttons(&server).await[..3], actions);
    assert!(!last_text(&server).await.contains("Не показывать"));
    handle_update(&ctx, callback_update(3, 777, "subs")).await;
    assert_eq!(last_labels(&server).await[0], "Карточка 1");
    db.cleanup().await;
}

async fn renewal_before(
    services: &Services,
    c: &sn_services::bot_content::BotContent,
    subscriptions: &[sn_domain::subscription::Subscription],
    open: &str,
) -> crate::telegram::Keyboard {
    use crate::ui::Text;
    let offset = services.settings().remna_offset();
    let names = crate::handler::subscription_names(services, subscriptions).await;
    let mut keyboard = crate::telegram::Keyboard::new();
    for (sub, name) in subscriptions.iter().zip(names) {
        let data = format!("{open}:{}", sub.id);
        keyboard = keyboard.push(match sub.mirror.expire_at {
            Some(at) => crate::ui::button(
                c,
                "buy.btn.extend_item",
                &[
                    ("tariff", Text(&name)),
                    ("date", Text(&crate::text::day_month(at, offset))),
                ],
                data,
            ),
            None => crate::ui::button(
                c,
                "buy.btn.extend_item_open",
                &[("tariff", Text(&name))],
                data,
            ),
        });
    }
    keyboard
}

#[tokio::test]
async fn кнопки_продления_с_прежними_шаблонами_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let plan = tariff_in(&db, "Пакеты", "Базовый").await;
    let other = tariff_in(&db, "Обычный", "Премиум").await;
    set_multi(&services, true).await;
    handle_update(&ctx, text_update(1, 779, "/start")).await;
    let client = client_of(&services, 779).await.unwrap();
    let now = services.now();
    let mut actions = Vec::new();
    for (user, tariff, days) in [
        (21, &plan, Some(4)),
        (22, &other, Some(-2)),
        (23, &plan, None),
        (24, &other, Some(40)),
    ] {
        let id = give_mirror(
            &db,
            client.id,
            tariff,
            user,
            RemnaMirror {
                status: Some(if days.is_some_and(|n| n < 0) {
                    SubscriptionStatus::Expired
                } else {
                    SubscriptionStatus::Active
                }),
                expire_at: days.map(|n| now + Duration::days(n)),
                ..Default::default()
            },
        )
        .await;
        actions.push(format!("buy:{id}"));
    }
    let held = crate::handler::live(
        services
            .subscriptions()
            .list_for_client(client.id)
            .await
            .unwrap(),
    );
    assert_eq!(held.len(), 4);
    let day = |days| {
        crate::text::day_month(
            now + Duration::days(days),
            services.settings().remna_offset(),
        )
    };
    for (content, labels) in [
        (
            serde_json::json!({}),
            [
                format!("Продлить Базовый · 1 · до {}", day(4)),
                format!("Продлить Премиум · 2 · до {}", day(-2)),
                "Продлить Базовый · 3".to_string(),
                format!("Продлить Премиум · 4 · до {}", day(40)),
            ],
        ),
        (
            serde_json::json!({
                "texts": {"sub.list_item": "{sub_index}. {plan}"},
                "buttons": {
                    "buy.btn.extend_item": {"text": "{tariff} до {date}", "style": "success"},
                    "buy.btn.extend_item_open": {"text": "Ещё {tariff}"},
                }
            }),
            [
                format!("Базовый · 1 до {}", day(4)),
                format!("Премиум · 2 до {}", day(-2)),
                "Ещё Базовый · 3".to_string(),
                format!("Премиум · 4 до {}", day(40)),
            ],
        ),
    ] {
        super::content::put_setting(&services, sn_services::bot_content::CONTENT_KEY, content)
            .await;
        let c = services.bot_content_in(sn_domain::client::Locale::Ru);
        for open in ["buy".to_string(), format!("tb:{}", plan.id)] {
            assert_eq!(
                crate::sub_list::renewal(&services, &c, &held, &open).await,
                renewal_before(&services, &c, &held, &open).await,
                "{open}"
            );
        }
        handle_update(&ctx, callback_update(2, 779, "buy:renew")).await;
        assert_eq!(&last_labels(&server).await[..4], labels);
        assert_eq!(&last_buttons(&server).await[..4], actions);
        assert_eq!(last_buttons(&server).await[4], "buy:new");
        let text = last_text(&server).await;
        assert!(!text.contains("1. Базовый"), "{text}");
    }
    db.cleanup().await;
}

#[test]
fn подписки_подписаны_номером_покупки_вместо_имени_в_remnawave() {
    let sub = |id: i64, username: Option<&str>| sn_domain::subscription::Subscription {
        id: SubscriptionId(id),
        public_id: uuid::Uuid::nil(),
        client_id: ClientId(1),
        tariff_id: None,
        kind: SubscriptionKind::Paid,
        remna: username.map(|name| RemnaLink {
            user_id: RemnaUserId(1),
            username: name.into(),
            short_uuid: None,
        }),
        extra_devices: 0,
        period_started_at: None,
        period_days: None,
        autorenew: AutoRenewState::default(),
        mirror: RemnaMirror::default(),
        created_at: Utc::now(),
        ended_at: None,
        device_limit: None,
        device_price: None,
        client_name: None,
        archived_at: None,
        deleted_by_client_at: None,
    };
    let bases = vec![
        "Стандарт".to_string(),
        "Стандарт".to_string(),
        "Премиум".to_string(),
    ];
    let subs = vec![
        sub(3, Some("sn_1a2b3c4d-old")),
        sub(7, None),
        sub(9, Some("anna")),
    ];
    let held = [3, 5, 7, 9].map(SubscriptionId);
    assert_eq!(
        crate::handler::numbered_names(&bases, &subs, &held),
        ["Стандарт · 1", "Стандарт · 3", "Премиум · 4"]
    );
    assert_eq!(
        crate::handler::numbered_names(&bases[..2], &subs[..2], &[]),
        ["Стандарт · 1", "Стандарт · 2"]
    );
    assert_eq!(
        crate::handler::numbered_names(&bases[2..], &subs[2..], &[SubscriptionId(9)]),
        ["Премиум"]
    );
}

#[tokio::test]
async fn меню_и_экран_подписки_показывают_отсрочку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let standard = tariff_in(&db, "Обычный", "Базовый").await;
    handle_update(&ctx, text_update(1, 706, "/start")).await;
    let client = client_of(&services, 706).await.unwrap();
    let ended = Utc::now() - Duration::hours(20);
    let until = ended + Duration::days(3);
    let id = give_mirror(&db, client.id, &standard, 82, detailed(until)).await;
    sqlx::query(
        "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days, status, granted_at) \
         VALUES ($1, $2, $3, 3, 'granted', now())",
    )
    .bind(id.0)
    .bind(ended)
    .bind(until)
    .execute(db.store.pool())
    .await
    .unwrap();
    let offset = services.settings().remna_offset();
    let line = format!(
        "Отсрочка: срок закончился {}. Продлите подписку, дни отсрочки войдут в новый срок",
        crate::text::date(ended, offset)
    );
    handle_update(&ctx, callback_update(2, 706, "m")).await;
    let menu = last_text(&server).await;
    assert!(menu.contains(&line), "{line:?} нет в меню:\n{menu}");
    handle_update(&ctx, callback_update(3, 706, &format!("sub:{}", id.0))).await;
    let screen = last_text(&server).await;
    assert!(
        screen.contains(&line),
        "{line:?} нет на экране подписки:\n{screen}"
    );

    sqlx::query("UPDATE subscription_grace SET status = 'settled' WHERE subscription_id = $1")
        .bind(id.0)
        .execute(db.store.pool())
        .await
        .unwrap();
    handle_update(&ctx, callback_update(4, 706, "m")).await;
    let menu = last_text(&server).await;
    assert!(!menu.contains("Отсрочка"), "{menu}");
    db.cleanup().await;
}
