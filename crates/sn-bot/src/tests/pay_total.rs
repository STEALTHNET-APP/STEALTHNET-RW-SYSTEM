use super::*;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Currency, Money, PayCurrency};
use sn_domain::payment::providers;
use sn_domain::settings::{keys, secret_keys};
use sn_remnawave::fake::FakeRemnawave;
use sn_services::bot_content::CONTENT_KEY;

async fn rubles(services: &Services) {
    {
        let mut conn = services.store().conn().await.unwrap();
        let settings = [
            (keys::CURRENCY.to_string(), serde_json::json!("RUB")),
            (
                keys::PUBLIC_URL.to_string(),
                serde_json::json!("https://panel.example.com"),
            ),
            (
                keys::provider(providers::YOOMONEY),
                serde_json::json!({"enabled": true, "config": {"wallet": "410011111111111"}}),
            ),
            (
                CONTENT_KEY.to_string(),
                serde_json::json!({
                    "texts": {
                        "pay.what_tariff": "{tariff} · {total}",
                        "pay.ready": "{what}\nИтого {total}",
                        "pay.balance_done": "Списано {total}"
                    }
                }),
            ),
        ];
        for (key, value) in settings {
            conn.settings().set(&key, &value, None).await.unwrap();
        }
        sn_services::settings::write_secret(
            &mut conn,
            services.secrets(),
            &secret_keys::provider(providers::YOOMONEY, "notification_secret"),
            Some("ym-test-secret"),
            None,
        )
        .await
        .unwrap();
    }
    services.reload().await.unwrap();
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
                included: 2,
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
                    usd: Some(300),
                    rub: Some(30_000),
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

async fn with_code(ctx: &BotCtx, server: &MockServer, chat: i64, tariff: &str) {
    for (i, data) in ["buy", tariff, "promo"].into_iter().enumerate() {
        handle_update(ctx, callback_update(i as i64 + 2, chat, data)).await;
    }
    handle_update(ctx, text_update(5, chat, "rubl10")).await;
    let summary = last_text(server).await;
    assert!(summary.contains("RUBL10, −10%"), "{summary}");
}

#[tokio::test]
async fn итог_в_рублях_с_промокодом_равен_счёту_и_списанию_с_баланса() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    rubles(&services).await;
    services.set_remna(Some(Arc::new(FakeRemnawave::new())));
    let tariff = tariff(&db).await;
    let pick = format!("t:{}", tariff.id);
    sn_modules::catalog::promo::create(
        &services.module_context(),
        &NewPromo {
            code: "RUBL10".into(),
            value: NewPromoValue::Percent { percent: 10 },
            max_uses: None,
            per_client: 1,
            valid_from: None,
            valid_until: None,
            first_purchase_only: false,
            tariff_ids: Vec::new(),
            note: None,
            first_tariff_id: None,
            scope: Default::default(),
            others_only: false,
        },
        None,
    )
    .await
    .unwrap();
    let total = crate::text::amount(sn_domain::money::Amount {
        minor: 27_000,
        currency: PayCurrency::Rub,
    });

    handle_update(&ctx, text_update(1, 921, "/start")).await;
    with_code(&ctx, &server, 921, &pick).await;
    handle_update(&ctx, callback_update(6, 921, "pay:yoomoney")).await;
    let client = client_of(&services, 921).await.unwrap();
    let mut conn = services.store().conn().await.unwrap();
    let orders = conn
        .orders()
        .for_client(client.id, Default::default())
        .await
        .unwrap()
        .items;
    assert_eq!(orders.len(), 1);
    let payments = conn.payments().for_order(orders[0].id).await.unwrap();
    drop(conn);
    assert_eq!(payments.len(), 1);
    assert_eq!(payments[0].amount.minor, 27_000);
    assert_eq!(payments[0].amount.currency, PayCurrency::Rub);
    assert_eq!(
        last_text(&server).await,
        format!("Стандарт · {total}\nИтого {total}")
    );

    handle_update(&ctx, text_update(1, 922, "/start")).await;
    let payer = client_of(&services, 922).await.unwrap();
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.ledger()
            .append(&NewLedgerEntry {
                client_id: payer.id,
                wallet: Wallet::Main,
                amount: Money::new(50_000, Currency::Rub),
                kind: LedgerKind::TopUp,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: None,
                idempotency_key: Some(format!("test:pay-total:{}", payer.id.0)),
            })
            .await
            .unwrap();
    }
    with_code(&ctx, &server, 922, &pick).await;
    handle_update(&ctx, callback_update(6, 922, "pay:balance")).await;
    assert_eq!(last_text(&server).await, format!("Списано {total}"));
    let left = services
        .store()
        .conn()
        .await
        .unwrap()
        .ledger()
        .balance(payer.id, Wallet::Main, Currency::Rub)
        .await
        .unwrap();
    assert_eq!(left, Money::new(23_000, Currency::Rub));
    db.cleanup().await;
}
