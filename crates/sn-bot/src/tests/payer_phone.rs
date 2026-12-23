use super::*;
use sn_domain::payment::providers;
use sn_domain::settings::{keys, secret_keys};
use sn_domain::tariff::Tariff;
use sn_payments::providers::{Balance, PayHot};
use wiremock::matchers::path;
use wiremock::{Request, Respond};

const NATIONAL: &str = "9991234567";

struct Echo;

impl Respond for Echo {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        let order = body["merchant_order_reference"].as_str().unwrap();
        ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "payment": {"id": format!("ph-{order}"), "merchant_order_reference": order},
            "checkout": {"url": format!("https://app.pay.hot/pay/{order}")}
        }))
    }
}

async fn payhot_api() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(Echo)
        .mount(&server)
        .await;
    server
}

async fn customers(payhot: &MockServer) -> Vec<serde_json::Value> {
    payhot
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .map(|body| body["customer"].clone())
        .collect()
}

async fn payhot_bot(payhot: &MockServer) -> Option<(TestDb, Services, MockServer, BotCtx)> {
    let db = test_store().await?;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(PayHot::with_api_base(payhot.uri())),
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
        for (key, value) in [
            (
                keys::PUBLIC_URL.to_string(),
                serde_json::json!("https://panel.example.com"),
            ),
            (keys::CURRENCY.to_string(), serde_json::json!("RUB")),
            (
                keys::provider(providers::PAYHOT),
                serde_json::json!({
                    "enabled": true,
                    "methods": [{"code": "sbp"}, {"code": "sberpay"}]
                }),
            ),
        ] {
            conn.settings().set(&key, &value, None).await.unwrap();
        }
        for (field, value) in [
            ("api_key", "phk_v2_bot_tests_key"),
            ("webhook_secret", "whsec_v2_bot_tests_secret"),
        ] {
            sn_services::settings::write_secret(
                &mut conn,
                services.secrets(),
                &secret_keys::provider(providers::PAYHOT, field),
                Some(value),
                None,
            )
            .await
            .unwrap();
        }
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

async fn deletes(server: &MockServer, works: bool) {
    let reply = if works {
        ok(serde_json::json!(true))
    } else {
        ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false, "error_code": 400, "description": "Bad Request: message can't be deleted"
        }))
    };
    Mock::given(method("POST"))
        .and(path_regex(r"/deleteMessage$"))
        .respond_with(reply)
        .mount(server)
        .await;
}

async fn deleted(server: &MockServer) -> Vec<i64> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with("/deleteMessage"))
        .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .filter_map(|b| b["message_id"].as_i64())
        .collect()
}

async fn to_summary(ctx: &BotCtx, chat: i64, tariff: &Tariff, from: i64) {
    handle_update(ctx, text_update(from, chat, "/start")).await;
    for (step, data) in [
        "buy".to_string(),
        format!("t:{}", tariff.id),
        format!("p:{}", tariff.periods[0].id),
    ]
    .into_iter()
    .enumerate()
    {
        let id = from + 1 + i64::try_from(step).unwrap();
        handle_update(ctx, callback_update(id, chat, &data)).await;
    }
}

async fn waiting(services: &Services, chat: i64) -> Option<Awaiting> {
    Session::load(services, chat).await.unwrap().awaiting
}

async fn traces(services: &Services) -> Vec<String> {
    let mut conn = services.store().conn().await.unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    let mut found = Vec::new();
    for table in tables {
        let rows: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM \"{table}\" t WHERE t::text LIKE $1"
        ))
        .bind(format!("%{NATIONAL}%"))
        .fetch_one(conn.conn())
        .await
        .unwrap();
        if rows > 0 {
            found.push(table);
        }
    }
    found
}

#[tokio::test]
async fn бот_спрашивает_номер_удаляет_сообщение_и_продолжает_ту_же_оплату() {
    let payhot = payhot_api().await;
    let Some((db, services, server, ctx)) = payhot_bot(&payhot).await else {
        return;
    };
    deletes(&server, true).await;
    let tariff = super::receipt_email::standard(&db).await;
    let chat = 7201;
    to_summary(&ctx, chat, &tariff, 1).await;
    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&"pay:payhot:sberpay".to_string()),
        "{buttons:?}"
    );

    handle_update(&ctx, callback_update(5, chat, "pay:payhot:sberpay")).await;
    let ask = last_text(&server).await;
    assert!(
        ask.contains("номер телефона, к которому подключён СберБанк Онлайн"),
        "{ask}"
    );
    assert_eq!(last_buttons(&server).await, ["sum"]);
    assert_eq!(waiting(&services, chat).await, Some(Awaiting::PayerPhone));
    assert!(customers(&payhot).await.is_empty());

    handle_update(&ctx, text_update(6, chat, "+7 999 12")).await;
    assert!(last_text(&server).await.contains("в номере опечатка"));
    assert_eq!(last_buttons(&server).await, ["sum"]);
    assert_eq!(waiting(&services, chat).await, Some(Awaiting::PayerPhone));
    assert_eq!(deleted(&server).await.len(), 1);

    handle_update(&ctx, text_update(7, chat, "8 (999) 123-45-67")).await;
    let sent = customers(&payhot).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["phone"], format!("+7{NATIONAL}"));
    assert_eq!(
        sent[0]["sberpay"],
        serde_json::json!({"front_type": "back2app"})
    );
    let ready = last_text(&server).await;
    assert!(
        !ready.contains(NATIONAL) && !ready.contains("Удалите его"),
        "{ready}"
    );
    assert_eq!(deleted(&server).await.len(), 2);
    assert_eq!(waiting(&services, chat).await, None);
    assert_eq!(traces(&services).await, Vec::<String>::new());

    to_summary(&ctx, chat, &tariff, 10).await;
    handle_update(&ctx, callback_update(15, chat, "pay:payhot:sberpay")).await;
    assert_eq!(
        waiting(&services, chat).await,
        Some(Awaiting::PayerPhone),
        "номер не запоминается: в следующий раз бот спрашивает снова"
    );
    handle_update(&ctx, callback_update(16, chat, "sum")).await;
    assert_eq!(waiting(&services, chat).await, None);
    handle_update(&ctx, callback_update(17, chat, "pay:payhot:sbp")).await;
    let sent = customers(&payhot).await;
    assert_eq!(sent.len(), 2, "СБП номер не спрашивает");
    assert!(sent[1].get("phone").is_none());
    db.cleanup().await;
}

#[tokio::test]
async fn пополнение_по_номеру_и_неудалённое_сообщение() {
    let payhot = payhot_api().await;
    let Some((db, services, server, ctx)) = payhot_bot(&payhot).await else {
        return;
    };
    deletes(&server, false).await;
    let chat = 7202;
    handle_update(&ctx, text_update(1, chat, "/start")).await;
    handle_update(&ctx, callback_update(2, chat, "top:50000")).await;
    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&"tp:payhot:sberpay".to_string()),
        "{buttons:?}"
    );
    handle_update(&ctx, callback_update(3, chat, "tp:payhot:sberpay")).await;
    assert_eq!(waiting(&services, chat).await, Some(Awaiting::PayerPhone));
    handle_update(&ctx, text_update(4, chat, "+79991234567")).await;
    let ready = last_text(&server).await;
    assert!(
        ready.starts_with("Не получилось удалить ваше сообщение с номером."),
        "{ready}"
    );
    assert_eq!(
        customers(&payhot).await[0]["phone"],
        format!("+7{NATIONAL}")
    );
    db.cleanup().await;
}
