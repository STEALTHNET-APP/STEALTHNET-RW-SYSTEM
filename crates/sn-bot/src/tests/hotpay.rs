use super::*;
use sn_domain::payment::{Payment, providers};
use sn_domain::settings::{keys, secret_keys};
use sn_domain::tariff::Tariff;
use sn_payments::providers::{Balance, HotPay};

const JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJrZXlfaWQiOjE0fQ.c2lnbmF0dXJl";
const ITEM_ID: &str = "4f1c2b9e7d3a5c8e0b6f2d4a9c1e7b3f5d8a2c6e9b0f4d7a1c3e5b8f2a6d9c0e";

async fn hotpay_bot(api: &MockServer) -> Option<(TestDb, Services, MockServer, BotCtx)> {
    let db = test_store().await?;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(HotPay::with_api_base(api.uri())),
            Arc::new(Balance),
        ])),
        modules: Arc::new(ModuleRegistry::new(catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(SystemClock),
        env: EnvFallbacks {
            bot_token: Some(TOKEN.into()),
            ..EnvFallbacks::default()
        },
    });
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                keys::PUBLIC_URL,
                &serde_json::json!("https://panel.example.com"),
                None,
            )
            .await
            .unwrap();
        conn.settings()
            .set(
                &keys::provider(providers::HOTPAY),
                &serde_json::json!({
                    "enabled": true,
                    "config": {"item_id": ITEM_ID, "token": "usdc"}
                }),
                None,
            )
            .await
            .unwrap();
        sn_services::settings::write_secret(
            &mut conn,
            services.secrets(),
            &secret_keys::provider(providers::HOTPAY, "api_token"),
            Some(JWT),
            None,
        )
        .await
        .unwrap();
    }
    services.reload().await.unwrap();
    let remna = Arc::new(sn_remnawave::fake::FakeRemnawave::new());
    remna.set_squads(vec![sn_remnawave::InternalSquad {
        uuid: uuid::Uuid::from_u128(1),
        name: "Германия".into(),
        view_position: 0,
        info: sn_remnawave::SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    services.set_remna(Some(remna));
    let server = telegram().await;
    let ctx = BotCtx {
        services: services.clone(),
        api: Arc::new(TelegramApi::new(&server.uri(), TOKEN, None)),
        username: Some("stealth_test_bot".into()),
    };
    Some((db, services, server, ctx))
}

pub(super) async fn standard(db: &TestDb) -> Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Обычный".into(),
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
            squads: vec![sn_domain::ids::SquadId(uuid::Uuid::from_u128(1))],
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

async fn last_urls(server: &MockServer) -> Vec<String> {
    sent(server)
        .await
        .last()
        .and_then(|b| b["reply_markup"]["inline_keyboard"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .flat_map(|row| row.as_array().cloned().unwrap_or_default())
        .filter_map(|b| b["url"].as_str().map(str::to_string))
        .collect()
}

async fn payments_of(services: &Services, chat: i64) -> Vec<Payment> {
    let client = client_of(services, chat).await.unwrap();
    let mut conn = services.store().conn().await.unwrap();
    let orders = conn
        .orders()
        .for_client(client.id, Default::default())
        .await
        .unwrap();
    let mut found = Vec::new();
    for order in orders.items {
        found.extend(conn.payments().for_order(order.id).await.unwrap());
    }
    found
}

fn link_of(payment: &Payment) -> String {
    let link = payment.pay_url.clone().unwrap();
    assert!(
        link.starts_with(&format!(
            "https://pay.hot-labs.org/payment?item_id={ITEM_ID}&amount="
        )),
        "{link}"
    );
    assert!(
        link.contains(&format!("&memo={}", payment.public_id)),
        "{link}"
    );
    assert!(
        link.ends_with("&redirect_url=https%3A%2F%2Fpanel.example.com%2F"),
        "{link}"
    );
    link
}

#[tokio::test]
async fn бот_продаёт_тариф_через_hot_pay() {
    let api = MockServer::start().await;
    let Some((db, services, server, ctx)) = hotpay_bot(&api).await else {
        return;
    };
    let tariff = standard(&db).await;
    let chat = 7451;
    handle_update(&ctx, text_update(1, chat, "/start")).await;
    handle_update(&ctx, callback_update(2, chat, "buy")).await;
    handle_update(&ctx, callback_update(3, chat, &format!("t:{}", tariff.id))).await;
    handle_update(
        &ctx,
        callback_update(4, chat, &format!("p:{}", tariff.periods[0].id)),
    )
    .await;
    assert!(
        last_buttons(&server)
            .await
            .contains(&"pay:hotpay".to_string()),
        "{:?}",
        last_buttons(&server).await
    );
    assert!(
        last_labels(&server)
            .await
            .iter()
            .any(|label| label.contains("Криптовалюта")),
        "{:?}",
        last_labels(&server).await
    );
    handle_update(&ctx, callback_update(5, chat, "pay:hotpay")).await;
    let urls = last_urls(&server).await;
    assert!(
        urls.iter()
            .any(|url| url.starts_with("https://panel.example.com/api/pay/")),
        "{urls:?}"
    );
    let payments = payments_of(&services, chat).await;
    assert_eq!(payments.len(), 1);
    assert_eq!(payments[0].provider.as_str(), providers::HOTPAY);
    assert!(link_of(&payments[0]).contains("&amount=2.99&"));
    assert!(api.received_requests().await.unwrap().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn бот_пополняет_баланс_через_hot_pay() {
    let api = MockServer::start().await;
    let Some((db, services, server, ctx)) = hotpay_bot(&api).await else {
        return;
    };
    let chat = 7452;
    handle_update(&ctx, text_update(1, chat, "/start")).await;
    handle_update(&ctx, callback_update(2, chat, "top:500")).await;
    assert!(
        last_buttons(&server)
            .await
            .contains(&"tp:hotpay".to_string()),
        "{:?}",
        last_buttons(&server).await
    );
    handle_update(&ctx, callback_update(3, chat, "tp:hotpay")).await;
    let urls = last_urls(&server).await;
    assert!(
        urls.iter()
            .any(|url| url.starts_with("https://panel.example.com/api/pay/")),
        "{urls:?}"
    );
    let payments = payments_of(&services, chat).await;
    assert_eq!(payments.len(), 1);
    assert!(link_of(&payments[0]).contains("&amount=5.00&"));
    assert!(api.received_requests().await.unwrap().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn сумма_в_сообщении_равна_счёту_после_скидки_и_докупки() {
    use super::renewal_devices::{options_on, subscribed, with_extra};
    let api = MockServer::start().await;
    let Some((db, services, server, ctx)) = hotpay_bot(&api).await else {
        return;
    };
    options_on(&services).await;
    let tariff = with_extra(&db, "Пакеты", "Пакет", 4).await;
    let period = tariff.periods[0].id;
    sqlx::query("UPDATE tariff_periods SET traffic_limit_bytes = $1 WHERE id = $2")
        .bind((150 * sn_domain::traffic::GIB) as i64)
        .bind(period.0)
        .execute(db.store.pool())
        .await
        .unwrap();
    db.store
        .conn()
        .await
        .unwrap()
        .tariffs()
        .set_device_discounts(
            tariff.id,
            &[sn_domain::tariff::DeviceDiscount {
                from: 2,
                percent: 10,
            }],
        )
        .await
        .unwrap();
    super::content::put_setting(
        &services,
        sn_services::bot_content::CONTENT_KEY,
        serde_json::json!({
            "texts": {
                "pay.what_tariff": "{tariff} {traffic} · {devices} · {total}",
                "pay.what_devices": "+{count} = {total}",
                "pay.ready": "{what}\nТрафик {traffic}\nУстройства {devices}\nИтого {total}"
            }
        }),
    )
    .await;
    services.set_remna(Some(Arc::new(sn_remnawave::fake::FakeRemnawave::new())));
    for chat in [7460, 7461, 7462] {
        handle_update(&ctx, text_update(1, chat, "/start")).await;
        let client = client_of(&services, chat).await.unwrap();
        if chat == 7462 {
            let sub = subscribed(&db, client.id, &tariff, 0, chat).await;
            handle_update(
                &ctx,
                callback_update(2, chat, &format!("op:{sub}:d:1:hotpay")),
            )
            .await;
            let shown = last_text(&server).await;
            let payment = payments_of(&services, chat).await;
            assert_eq!(payment.len(), 1, "{shown}");
            let total = crate::text::amount(payment[0].amount);
            assert_eq!(shown, format!("+1 = {total}\nУстройства 1\nИтого {total}"));
            continue;
        }
        let devices = if chat == 7461 {
            let sub = subscribed(&db, client.id, &tariff, 2, chat).await;
            db.store
                .conn()
                .await
                .unwrap()
                .subscriptions()
                .set_device_limit(sub, Some(7))
                .await
                .unwrap();
            7
        } else {
            5
        };
        for (i, data) in [
            "buy".to_string(),
            format!("t:{}", tariff.id),
            format!("p:{period}"),
            "d:2".into(),
            "pay:hotpay".into(),
        ]
        .iter()
        .enumerate()
        {
            handle_update(&ctx, callback_update(i as i64 + 2, chat, data)).await;
        }
        let shown = last_text(&server).await.replace('\u{a0}', " ");
        let payments = payments_of(&services, chat).await;
        assert_eq!(payments.len(), 1, "{chat}: {shown}");
        assert_eq!(payments[0].amount.minor, 479);
        assert_eq!(
            shown,
            format!(
                "Пакет 150 ГБ · {devices} · $4.79\nТрафик 150 ГБ\nУстройства {devices}\nИтого $4.79"
            )
        );
        assert!(
            last_urls(&server)
                .await
                .iter()
                .any(|url| url.ends_with(&payments[0].public_id.to_string()))
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn перед_оплатой_подарка_видны_выбранный_пакет_и_итог() {
    let api = MockServer::start().await;
    let Some((db, services, server, ctx)) = hotpay_bot(&api).await else {
        return;
    };
    services
        .modules()
        .set_enabled(
            services.store(),
            sn_domain::module::ModuleId::Gifts,
            true,
            None,
        )
        .await
        .unwrap();
    super::content::put_setting(
        &services,
        sn_services::bot_content::CONTENT_KEY,
        serde_json::json!({
            "texts": {
                "pay.what_gift": "{traffic} за {total}",
                "pay.ready": "{what}\nТрафик {traffic}\nУстройства {devices}\nИтого {total}"
            }
        }),
    )
    .await;
    services.set_remna(Some(Arc::new(sn_remnawave::fake::FakeRemnawave::new())));
    let tariff = super::term_traffic::terms(&db).await;
    let period = tariff.periods[2].id;
    handle_update(&ctx, text_update(1, 7600, "/start")).await;
    handle_update(
        &ctx,
        callback_update(2, 7600, &format!("gy:{}:{period}:hotpay", tariff.id)),
    )
    .await;
    assert_eq!(
        last_text(&server).await.replace('\u{a0}', " "),
        "250 ГБ за $3.49\nТрафик 250 ГБ\nИтого $3.49"
    );
    let payments = payments_of(&services, 7600).await;
    assert_eq!(payments[0].amount.minor, 349);
    assert!(
        last_urls(&server)
            .await
            .iter()
            .any(|url| url.ends_with(&payments[0].public_id.to_string()))
    );
    db.cleanup().await;
}
