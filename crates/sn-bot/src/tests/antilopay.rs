use super::*;
use sn_domain::payment::providers;
use sn_domain::settings::{keys, secret_keys};
use sn_payments::providers::{Antilopay, Balance};
use wiremock::matchers::path;

const MERCHANT: &str =
    include_str!("../../../sn-payments/src/providers/antilopay/testdata/merchant.pem");
const PROJECT_PUBLIC: &str =
    include_str!("../../../sn-payments/src/providers/antilopay/testdata/project.pub.pem");
const SUBSCRIBE: &str = "pay:antilopay:subscription";

async fn antilopay_bot(api: &MockServer) -> Option<(TestDb, Services, MockServer, BotCtx)> {
    let db = test_store().await?;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(Antilopay::with_api_base(api.uri())),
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
            .set(keys::CURRENCY, &serde_json::json!("RUB"), None)
            .await
            .unwrap();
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
                &keys::provider(providers::ANTILOPAY),
                &serde_json::json!({
                    "enabled": true,
                    "config": {
                        "project_id": "P7C10F3A29D54E68", "secret_id": "sid_5f1c0a7be2d94433",
                        "recurring": true
                    },
                    "methods": [{"code": "sbp"}, {"code": "card"}]
                }),
                None,
            )
            .await
            .unwrap();
        for (name, value) in [("secret_key", MERCHANT), ("callback_key", PROJECT_PUBLIC)] {
            sn_services::settings::write_secret(
                &mut conn,
                services.secrets(),
                &secret_keys::provider(providers::ANTILOPAY, name),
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

async fn created(api: &MockServer) -> Vec<serde_json::Value> {
    api.received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/payment/create")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn кнопка_галочка_включает_автопродление_antilopay_только_по_нажатию() {
    let api = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/payment/create"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "payment_id": "APAY26120001",
            "payment_url": "https://pay.example.com/APAY26120001"
        })))
        .mount(&api)
        .await;
    let Some((db, _, server, ctx)) = antilopay_bot(&api).await else {
        return;
    };
    let tariff = super::hotpay::standard(&db).await;
    let chat = 7452;
    handle_update(&ctx, text_update(1, chat, "/start")).await;
    handle_update(&ctx, callback_update(2, chat, "buy")).await;
    handle_update(&ctx, callback_update(3, chat, &format!("t:{}", tariff.id))).await;
    let period = format!("p:{}", tariff.periods[0].id);
    handle_update(&ctx, callback_update(4, chat, &period)).await;
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"autopay:on".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&SUBSCRIBE.to_string()), "{buttons:?}");

    handle_update(&ctx, callback_update(5, chat, SUBSCRIBE)).await;
    assert!(created(&api).await.is_empty(), "без галочки подписки нет");

    handle_update(&ctx, callback_update(6, chat, "autopay:on")).await;
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"autopay:off".to_string()), "{buttons:?}");
    assert!(buttons.contains(&SUBSCRIBE.to_string()), "{buttons:?}");
    let shown = last_text(&server).await;
    assert!(shown.contains("раз в месяц, пока не отключите"), "{shown}");

    handle_update(&ctx, callback_update(7, chat, &period)).await;
    let buttons = last_buttons(&server).await;
    assert!(
        buttons.contains(&"autopay:on".to_string()),
        "выбор срока снимает галочку: {buttons:?}"
    );
    handle_update(&ctx, callback_update(8, chat, "autopay:on")).await;
    handle_update(&ctx, callback_update(9, chat, SUBSCRIBE)).await;
    let bodies = created(&api).await;
    assert_eq!(bodies.len(), 1, "{}", last_text(&server).await);
    assert_eq!(bodies[0]["recurrent"]["type"], "MONTH");
    db.cleanup().await;
}
