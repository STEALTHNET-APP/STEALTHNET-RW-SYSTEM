use super::*;
use chrono::{Duration, Utc};
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, RemnaUserId, SquadId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_domain::order::{OrderKind, PurchaseIntent};
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::{ExtraDevices, TrafficAddon, TrafficLeftover, TrafficPack};
use sn_domain::traffic::{GIB, TrafficReset};
use sn_store::NewSubscription;

async fn subscription(
    db: &TestDb,
    client_id: ClientId,
    limit_bytes: Option<u64>,
) -> SubscriptionId {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Лимит".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap();
    let tariff = tx
        .tariffs()
        .create(&NewTariff {
            category_id: category.id,
            name: "Сто гигабайт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: Some(ExtraDevices {
                    max: 2,
                    monthly: CurrencyPrices {
                        usd: Some(100),
                        rub: Some(5_000),
                    },
                    monthly_stars: Some(Stars(40)),
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy {
                limit_bytes,
                reset: limit_bytes
                    .map_or(TrafficPolicy::UNLIMITED.reset, |_| TrafficReset::OnPayment),
            },
            traffic_addon: Some(TrafficAddon {
                packs: vec![TrafficPack {
                    gb: 10,
                    prices: CurrencyPrices {
                        usd: Some(150),
                        rub: Some(10_000),
                    },
                    stars: Some(Stars(75)),
                }],
                leftover: TrafficLeftover::Burn,
            }),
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
    let sub = tx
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
    tx.subscriptions()
        .link_remna(
            sub.id,
            &RemnaLink {
                user_id: RemnaUserId(91),
                username: "addons_91".into(),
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
                expire_at: Some(Utc::now() + Duration::days(14) + Duration::hours(12)),
                traffic_limit_bytes: limit_bytes,
                traffic_used_bytes: Some(98 * GIB),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sub.id
}

#[tokio::test]
async fn докупка_в_боте_по_дням_для_устройств_и_пакетами_для_трафика() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 711, "/start")).await;
    let client = client_of(&services, 711).await.unwrap();
    let sub = subscription(&db, client.id, Some(100 * GIB)).await;
    handle_update(&ctx, callback_update(2, 711, "x:options")).await;
    let menu = last_buttons(&server).await;
    assert!(menu.contains(&format!("opt:{sub}:d")), "{menu:?}");
    assert!(menu.contains(&format!("opt:{sub}:t")), "{menu:?}");
    handle_update(&ctx, callback_update(3, 711, &format!("opt:{sub}:d"))).await;
    let devices = last_text(&server).await;
    assert!(
        devices.contains("До конца подписки 15\u{a0}дней"),
        "{devices}"
    );
    assert!(devices.contains("$0.50 или 20\u{a0}звёзд"), "{devices}");
    let counts = last_buttons(&server).await;
    assert!(counts.contains(&format!("opt:{sub}:d:2")), "{counts:?}");
    handle_update(&ctx, callback_update(4, 711, &format!("opt:{sub}:d:2"))).await;
    let summary = last_text(&server).await;
    assert!(
        summary.contains("Доп. устройства: +2 на 15\u{a0}дней — $1.00"),
        "{summary}"
    );
    handle_update(&ctx, callback_update(5, 711, &format!("opt:{sub}:t"))).await;
    let traffic = last_text(&server).await;
    assert!(traffic.contains("Израсходовано 98"), "{traffic}");
    assert!(
        traffic.contains("Что не израсходуете до продления, сгорит."),
        "{traffic}"
    );
    let packs = last_buttons(&server).await;
    assert!(packs.contains(&format!("opt:{sub}:t:10")), "{packs:?}");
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
                idempotency_key: Some("test:topup:711".into()),
            })
            .await
            .unwrap();
    }
    handle_update(&ctx, callback_update(6, 711, &format!("opt:{sub}:t:10"))).await;
    let quote = last_text(&server).await;
    assert!(quote.contains("Трафик: +10\u{a0}ГБ — $1.50"), "{quote}");
    let methods = last_buttons(&server).await;
    let balance = format!("op:{sub}:t:10:balance");
    assert!(methods.contains(&balance), "{methods:?}");
    handle_update(&ctx, callback_update(7, 711, &balance)).await;
    let paid = last_text(&server).await;
    assert!(paid.contains("Оплачено с баланса"), "{paid}");
    let mut conn = db.store.conn().await.unwrap();
    let orders = conn
        .orders()
        .for_client(
            client.id,
            sn_domain::paging::PageRequest::new(Some(10), None),
        )
        .await
        .unwrap();
    let order = orders
        .items
        .iter()
        .find(|o| o.kind == OrderKind::Module)
        .expect("заказ докупки");
    assert!(matches!(
        &order.intent,
        PurchaseIntent::Module { kind, .. } if kind == "traffic"
    ));
    assert_eq!(order.quote.total.minor, 150);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn отказ_от_докупленного_устройства_в_боте_только_по_настройке() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = std::sync::Arc::new(sn_remnawave::fake::FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    handle_update(&ctx, text_update(1, 712, "/start")).await;
    let client = client_of(&services, 712).await.unwrap();
    let user = sn_remnawave::fake::sample_user(92, "addons_92");
    fake.insert_user(user.clone());
    let sub = {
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
                category_id: category.id,
                name: "Стандарт".into(),
                description: None,
                on_sale: true,
                sort: 0,
                devices: DevicePolicy {
                    included: 3,
                    extra: Some(ExtraDevices {
                        max: 2,
                        monthly: CurrencyPrices {
                            usd: Some(100),
                            rub: Some(5_000),
                        },
                        monthly_stars: None,
                        offer_new: true,
                    }),
                },
                traffic: TrafficPolicy::UNLIMITED,
                traffic_addon: None,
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
        let sub = tx
            .subscriptions()
            .create(&NewSubscription {
                client_id: client.id,
                tariff_id: Some(tariff.id),
                kind: SubscriptionKind::Paid,
                extra_devices: 1,
                autorenew: AutoRenewState::default(),
            })
            .await
            .unwrap();
        tx.subscriptions()
            .link_remna(
                sub.id,
                &RemnaLink {
                    user_id: user.id,
                    username: user.username.clone(),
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
                    expire_at: Some(Utc::now() + Duration::days(14)),
                    ..RemnaMirror::default()
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        sub.id
    };
    let ask = format!("opt:{sub}:r");
    let yes = format!("opt:{sub}:r:1");
    handle_update(&ctx, callback_update(2, 712, "x:options")).await;
    let plain = last_buttons(&server).await;
    assert!(!plain.contains(&ask), "{plain:?}");
    handle_update(&ctx, callback_update(3, 712, &yes)).await;
    let refused = last_text(&server).await;
    assert!(refused.contains("здесь нельзя"), "{refused}");
    services
        .modules()
        .set_config(
            services.store(),
            ModuleId::Options,
            sn_modules::ModuleConfig::from_value(&serde_json::json!({ "remove_devices": true })),
            None,
        )
        .await
        .unwrap();
    handle_update(&ctx, callback_update(4, 712, "x:options")).await;
    let offered = last_buttons(&server).await;
    assert!(offered.contains(&ask), "{offered:?}");
    handle_update(&ctx, callback_update(5, 712, &ask)).await;
    let warning = last_text(&server).await;
    assert!(
        warning.contains("Деньги за оставшиеся дни не возвращаются"),
        "{warning}"
    );
    let confirm = last_buttons(&server).await;
    assert!(confirm.contains(&yes), "{confirm:?}");
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "WITH paid AS (INSERT INTO orders (client_id, kind, status, quote, intent, currency, total_minor) \
             SELECT client_id, 'renewal', 'fulfilled', '{}', '{}', 'USD', 0 FROM subscriptions WHERE id = $1 \
             RETURNING id) INSERT INTO subscription_device_holds \
             (subscription_id, order_id, held_limit, held_until, limit_after) \
             SELECT $1, id, 5, now() + interval '14 days', 4 FROM paid",
        )
        .bind(sub.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    handle_update(&ctx, callback_update(6, 712, &ask)).await;
    let held = last_text(&server).await;
    assert!(held.contains("останется 5\u{a0}устройств"), "{held}");
    assert!(held.contains("Потом — 3\u{a0}устройства"), "{held}");
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("DELETE FROM subscription_device_holds WHERE subscription_id = $1")
            .bind(sub.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    handle_update(&ctx, callback_update(7, 712, &yes)).await;
    let done = last_text(&server).await;
    assert!(done.contains("теперь лимит — 3"), "{done}");
    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(
        conn.subscriptions().get(sub).await.unwrap().extra_devices,
        0
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn квота_в_карточке_подписки_докупка_к_ней_и_предупреждение_заранее() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 712, "/start")).await;
    let client = client_of(&services, 712).await.unwrap();
    let sub = subscription(&db, client.id, None).await;
    handle_update(&ctx, callback_update(2, 712, &format!("sub:{sub}"))).await;
    assert!(!last_text(&server).await.contains("Игровые"));
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Limits, true, None)
        .await
        .unwrap();
    let rule: i64 = sqlx::query_scalar(
        "INSERT INTO node_quota_rules (title, title_en, nodes, period, limit_bytes, cut_squad, sell, show_client, scanned_at) \
         VALUES ('Игровые', 'Gaming', ARRAY[$1], 'month', $2, $3, true, true, now()) RETURNING id",
    )
    .bind(uuid::Uuid::from_u128(5))
    .bind(i64::try_from(35 * GIB).unwrap())
    .bind(uuid::Uuid::from_u128(1))
    .fetch_one(services.store().pool())
    .await
    .unwrap();
    assert!(rule > 0);
    handle_update(&ctx, callback_update(3, 712, &format!("sub:{sub}"))).await;
    let card = last_text(&server).await;
    assert!(card.contains("Игровые: 0"), "{card}");
    assert!(card.contains("из 35\u{a0}ГБ"), "{card}");
    assert!(card.contains("обновится"), "{card}");
    handle_update(&ctx, callback_update(4, 712, &format!("opt:{sub}:t"))).await;
    let offer = last_text(&server).await;
    assert!(
        offer.contains("Игровые") && offer.contains("к этой квоте"),
        "{offer}"
    );
    handle_update(&ctx, callback_update(5, 712, &format!("opt:{sub}:t:10"))).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("«Игровые»"), "{summary}");
    languages::english_on(&services, Locale::Ru).await;
    let params = serde_json::json!({
        "title": "Игровые", "title_en": "Gaming", "used_bytes": 28 * GIB, "limit_bytes": 35 * GIB,
        "left_bytes": 7 * GIB, "period": "month", "per": "в месяц", "until": "01.01 в 00:00", "until_at": "2030-01-01T00:00:00Z", "buy": sub.0,
    });
    let offset = chrono::FixedOffset::east_opt(0).unwrap();
    for (locale, part, button) in [
        (Locale::Ru, "осталось 7\u{a0}ГБ", "Докупить трафик"),
        (Locale::En, "7\u{a0}GB left", "Buy more traffic"),
    ] {
        let content = services.bot_content_in(locale);
        let shown = sn_domain::lang::scope(locale, async {
            crate::notify::render(
                &content.content,
                sn_modules::catalog::limits::quotas::TEMPLATE_EARLY,
                &params,
                offset,
            )
        })
        .await
        .unwrap();
        assert!(shown.text.contains(part), "{}", shown.text);
        let keys = serde_json::to_string(&shown.keyboard).unwrap();
        assert!(
            keys.contains(button) && keys.contains(&format!("opt:{sub}:t")),
            "{keys}"
        );
    }
    db.cleanup().await;
}
