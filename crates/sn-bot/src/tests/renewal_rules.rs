use super::*;
use chrono::{DateTime, Duration, Utc};
use sn_domain::ids::{CategoryId, RemnaUserId, SquadId, SubscriptionId};
use sn_domain::renewal::{RenewalRules, RenewalTraffic, TrafficAfterEnd};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::{GIB, TrafficReset, TrafficStrategy};
use sn_store::NewSubscription;

async fn make_category(db: &TestDb, name: &str) -> CategoryId {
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

async fn make_tariff(
    db: &TestDb,
    category_id: CategoryId,
    name: &str,
    rules: RenewalRules,
) -> Tariff {
    let mut conn = db.store.conn().await.unwrap();
    let tariff = conn
        .tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id,
            name: name.into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: None,
            },
            traffic: TrafficPolicy {
                limit_bytes: Some(100 * GIB),
                reset: TrafficReset::NoReset,
            },
            squads: vec![SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: [30, 90]
                .into_iter()
                .map(|days| NewPeriod {
                    id: None,
                    traffic_limit_bytes: None,
                    days,
                    prices: CurrencyPrices {
                        usd: Some(299),
                        rub: Some(19_900),
                    },
                    stars: None,
                    sort: days as i32,
                    active: true,
                })
                .collect(),
        })
        .await
        .unwrap();
    conn.tariffs().set_renewal(tariff.id, &rules).await.unwrap();
    conn.tariffs().get(tariff.id).await.unwrap()
}

async fn subscribed(
    db: &TestDb,
    client_id: ClientId,
    tariff: &Tariff,
    expire_at: DateTime<Utc>,
) -> SubscriptionId {
    let mut conn = db.store.conn().await.unwrap();
    let id = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id,
            tariff_id: Some(tariff.id),
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap()
        .id;
    conn.subscriptions()
        .link_remna(
            id,
            &RemnaLink {
                user_id: RemnaUserId(id.0),
                username: format!("user_{id}"),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    set_end(db, id, expire_at).await;
    id
}

async fn set_end(db: &TestDb, id: SubscriptionId, expire_at: DateTime<Utc>) {
    let mut conn = db.store.conn().await.unwrap();
    conn.subscriptions()
        .apply_mirror(
            id,
            &RemnaMirror {
                status: Some(if expire_at > Utc::now() {
                    SubscriptionStatus::Active
                } else {
                    SubscriptionStatus::Expired
                }),
                expire_at: Some(expire_at),
                traffic_limit_bytes: Some(100 * GIB),
                traffic_used_bytes: Some(40 * GIB),
                traffic_strategy: Some(TrafficStrategy::NoReset),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
}

async fn renewed_now(db: &TestDb, client_id: ClientId, id: SubscriptionId) {
    sqlx::query(
        "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, currency, total_minor, paid_at) \
         VALUES ($1, $2, 'renewal', 'fulfilled', '{}', '{}', 'USD', 299, now())",
    )
    .bind(client_id.0)
    .bind(id.0)
    .execute(db.store.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn во_время_паузы_бот_называет_дату_и_не_предлагает_сроки() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let category = make_category(&db, "Обычный").await;
    let pause = RenewalRules {
        min_days: Some(10),
        ..Default::default()
    };
    let standard = make_tariff(&db, category, "Стандарт", pause).await;
    let premium = make_tariff(&db, category, "Премиум", RenewalRules::default()).await;
    sqlx::query("UPDATE tariffs SET devices_included = 5 WHERE id = $1")
        .bind(premium.id.0)
        .execute(db.store.pool())
        .await
        .unwrap();
    handle_update(&ctx, text_update(1, 831, "/start")).await;
    let client = client_of(&services, 831).await.unwrap();
    let id = subscribed(&db, client.id, &standard, Utc::now() + Duration::days(20)).await;

    handle_update(&ctx, callback_update(2, 831, "buy")).await;
    let open = last_text(&server).await;
    assert!(!open.contains("Продлить снова"), "{open}");
    assert!(
        last_buttons(&server)
            .await
            .iter()
            .any(|data| data.starts_with("p:"))
    );

    renewed_now(&db, client.id, id).await;
    for (update, data) in [
        (3, "buy".to_string()),
        (4, format!("buy:{id}")),
        (5, format!("t:{}", standard.id)),
        (6, format!("t:{}", premium.id)),
    ] {
        handle_update(&ctx, callback_update(update, 831, &data)).await;
        let text = last_text(&server).await;
        assert!(text.contains("Продлить снова можно с"), "{data}: {text}");
        let buttons = last_buttons(&server).await;
        assert!(
            !buttons
                .iter()
                .any(|data| ["p:", "t:", "buy:all:"].iter().any(|p| data.starts_with(p))),
            "{data}: {buttons:?}"
        );
    }

    handle_update(
        &ctx,
        callback_update(9, 831, &format!("p:{}", standard.periods[0].id)),
    )
    .await;
    let text = last_text(&server).await;
    assert!(text.contains("Продлить снова можно с"), "{text}");

    let other = make_category(&db, "Быстрый").await;
    make_tariff(&db, other, "Быстрый", RenewalRules::default()).await;
    handle_update(&ctx, callback_update(10, 831, "buy")).await;
    assert!(
        last_labels(&server)
            .await
            .contains(&"Сменить тариф".to_string())
    );
    db.cleanup().await;
}

#[tokio::test]
async fn бот_предупреждает_что_остаток_сгорит() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let category = make_category(&db, "Обычный").await;
    let burn = RenewalRules {
        after_end: TrafficAfterEnd::Burn,
        ..Default::default()
    };
    let standard = make_tariff(&db, category, "Стандарт", burn).await;
    handle_update(&ctx, text_update(1, 832, "/start")).await;
    let client = client_of(&services, 832).await.unwrap();
    let id = subscribed(&db, client.id, &standard, Utc::now() + Duration::days(20)).await;
    let period = format!("p:{}", standard.periods[0].id);
    for (update, left, wanted) in [
        (2, Duration::days(20), None),
        (4, Duration::hours(5), Some("иначе остаток трафика")),
        (6, -Duration::hours(5), Some("не перенесётся")),
    ] {
        set_end(&db, id, Utc::now() + left).await;
        handle_update(&ctx, callback_update(update, 832, "buy")).await;
        handle_update(&ctx, callback_update(update + 1, 832, &period)).await;
        let text = last_text(&server).await;
        assert!(text.contains("К оплате"), "{text}");
        match wanted {
            Some(wanted) => {
                assert!(text.contains(wanted), "{text}");
                assert!(text.contains("60\u{a0}ГБ"), "{text}");
            }
            None => assert!(!text.contains("остаток"), "{text}"),
        }
    }
    db.cleanup().await;
}

#[tokio::test]
async fn бот_называет_остаток_который_перейдёт_на_другой_тариф() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let category = make_category(&db, "Обычный").await;
    let other = make_category(&db, "Быстрый").await;
    let standard = make_tariff(&db, category, "Стандарт", RenewalRules::default()).await;
    let on = RenewalRules {
        traffic: RenewalTraffic::Transfer,
        from_other: true,
        ..Default::default()
    };
    let premium = make_tariff(&db, other, "Премиум", on).await;
    handle_update(&ctx, text_update(1, 833, "/start")).await;
    let client = client_of(&services, 833).await.unwrap();
    let id = subscribed(&db, client.id, &standard, Utc::now() + Duration::hours(5)).await;
    let period = format!("p:{}", premium.periods[0].id);
    for (update, rules, wanted) in [
        (10, on, Some("на новый тариф: всего будет 160\u{a0}ГБ")),
        (
            20,
            RenewalRules {
                after_end: TrafficAfterEnd::Burn,
                ..on
            },
            Some("если оплатить до"),
        ),
        (
            30,
            RenewalRules {
                from_other: false,
                ..on
            },
            None,
        ),
    ] {
        {
            let mut conn = db.store.conn().await.unwrap();
            conn.tariffs()
                .set_renewal(premium.id, &rules)
                .await
                .unwrap();
        }
        for (step, data) in [
            "buy".to_string(),
            format!("buy:all:{id}"),
            format!("t:{}", premium.id),
            period.clone(),
        ]
        .into_iter()
        .enumerate()
        {
            handle_update(&ctx, callback_update(update + step as i64, 833, &data)).await;
        }
        let text = last_text(&server).await;
        assert!(text.contains("Будет переход на тариф «Премиум»"), "{text}");
        match wanted {
            Some(wanted) => {
                assert!(
                    text.contains("Остаток трафика 60\u{a0}ГБ перейдёт"),
                    "{text}"
                );
                assert!(text.contains(wanted), "{text}");
            }
            None => assert!(!text.contains("Остаток"), "{text}"),
        }
    }
    db.cleanup().await;
}

#[tokio::test]
async fn у_варианта_своя_подпись_кнопки_а_подписка_зовётся_тарифом() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let category = make_category(&db, "Обычный").await;
    let small = make_tariff(&db, category, "Стандарт — 100 ГБ", RenewalRules::default()).await;
    let large = make_tariff(&db, category, "Стандарт — 300 ГБ", RenewalRules::default()).await;
    let menu = serde_json::json!({
        "enabled": true, "show_price": true,
        "notes": {
            small.id.to_string(): {"text": "на месяц", "label": "100 ГБ", "label_en": "100 GB"},
            large.id.to_string(): {"text": "надолго"}
        }
    });
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.settings()
            .set(&format!("bot.category_menu.{category}"), &menu, None)
            .await
            .unwrap();
    }
    handle_update(&ctx, text_update(1, 833, "/start")).await;
    handle_update(&ctx, callback_update(2, 833, "buy")).await;
    handle_update(&ctx, callback_update(3, 833, &format!("bc:{category}"))).await;
    let labels = last_labels(&server).await;
    assert_eq!(labels[0], "100 ГБ · от $2.99");
    assert_eq!(labels[1], "Стандарт — 300 ГБ · от $2.99");
    let text = last_text(&server).await;
    assert!(text.contains("100 ГБ — на месяц"), "{text}");
    assert!(!text.contains("Стандарт — 100 ГБ"), "{text}");
    assert!(text.contains("Стандарт — 300 ГБ — надолго"), "{text}");

    handle_update(&ctx, callback_update(4, 833, &format!("t:{}", small.id))).await;
    let text = last_text(&server).await;
    assert!(text.contains("Стандарт — 100 ГБ"), "{text}");
    let client = client_of(&services, 833).await.unwrap();
    let id = subscribed(&db, client.id, &small, Utc::now() + Duration::days(20)).await;
    handle_update(&ctx, callback_update(5, 833, &format!("buy:{id}"))).await;
    let text = last_text(&server).await;
    assert!(text.contains("Стандарт — 100 ГБ"), "{text}");
    db.cleanup().await;
}
