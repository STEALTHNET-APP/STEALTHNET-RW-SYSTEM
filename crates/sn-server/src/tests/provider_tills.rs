use super::*;
use sn_payments::providers::{Balance, CryptoPay, TelegramStars, cryptopay_signature};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SECOND: &str = "/api/admin/payments/providers/cryptopay/second";
const FIRST_TOKEN: &str = "1111:FIRST";
const SECOND_TOKEN: &str = "2222:SECOND";

async fn http(api: &MockServer) -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(CryptoPay::with_api_base(api.uri())),
            Arc::new(TelegramStars::with_api_base(api.uri())),
            Arc::new(Balance),
        ])),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    {
        let mut conn = db.store.conn().await.unwrap();
        conn.settings()
            .set(keys::PUBLIC_URL, &json!("https://panel.example.com"), None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let remna = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(remna.clone()));
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    })
}

async fn api() -> MockServer {
    let server = MockServer::start().await;
    for (token, name) in [(FIRST_TOKEN, "Сайт"), (SECOND_TOKEN, "Бот")] {
        Mock::given(method("GET"))
            .and(path("/api/getMe"))
            .and(header("Crypto-Pay-API-Token", token))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ok": true,
                "result": {"app_id": 7, "name": name, "payment_processing_bot_username": "CryptoBot"}
            })))
            .mount(&server)
            .await;
    }
    server
}

async fn hook(h: &Http, tail: &str, token: &str, n: u32) -> StatusCode {
    let body = json!({
        "update_id": n, "update_type": "invoice_paid", "request_date": "2026-12-25T10:00:00Z",
        "payload": {"invoice_id": n, "status": "paid", "hash": "h", "asset": "USDT", "amount": "1",
                    "currency_type": "fiat", "fiat": "USD", "payload": "нет такого"}
    })
    .to_string();
    router(h.state.clone())
        .oneshot(
            Request::post(format!("/api/webhooks/pay/cryptopay{tail}"))
                .header(
                    "crypto-pay-api-signature",
                    cryptopay_signature(token, body.as_bytes()),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn вторая_касса_настраивается_проверяется_и_принимает_уведомления() {
    let api = api().await;
    let Some(h) = http(&api).await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    for (verb, tail) in [
        (Method::PATCH, ""),
        (Method::DELETE, ""),
        (Method::POST, "/check"),
    ] {
        let (status, _) = h
            .write(verb, &format!("{SECOND}{tail}"), &support, json!({}))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    assert_eq!(h.get(SECOND, &support).await.0, StatusCode::FORBIDDEN);
    assert_eq!(hook(&h, "/2", SECOND_TOKEN, 1).await, StatusCode::NOT_FOUND);

    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/cryptopay",
            &owner,
            json!({"enabled": true, "config": {"api_token": FIRST_TOKEN}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["provider"]["supports_tills"], true);
    assert_eq!(body["provider"]["second"], Value::Null);

    let (status, body) = h
        .write(
            Method::PATCH,
            SECOND,
            &owner,
            json!({"places": {"bot": true, "miniapp": true, "cabinet": false}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["provider"]["second"]["number"], 2);
    assert_eq!(body["provider"]["second"]["enabled"], false);
    assert_eq!(body["provider"]["second"]["configured"], false);
    let (status, body) = h
        .write(Method::PATCH, SECOND, &owner, json!({"enabled": true}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "settings.till_incomplete");

    let (status, body) = h
        .write(
            Method::PATCH,
            SECOND,
            &owner,
            json!({"enabled": true, "config": {"api_token": SECOND_TOKEN}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(Method::POST, &format!("{SECOND}/check"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["summary"].as_str().unwrap().contains("Бот"), "{body}");
    h.services().reload().await.unwrap();
    let (_, list) = h.get("/api/admin/payments/providers", &owner).await;
    let text = list.to_string();
    assert!(!text.contains(FIRST_TOKEN) && !text.contains(SECOND_TOKEN));
    let crypto = &list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "cryptopay")
        .unwrap()
        .clone();
    assert_eq!(crypto["second"]["check"]["status"], "ok");
    assert_eq!(crypto["check"], Value::Null);

    for tail in ["", "/2", "/2/check"] {
        assert_eq!(
            hook(&h, tail, SECOND_TOKEN, 2).await,
            StatusCode::OK,
            "{tail}"
        );
        assert_eq!(
            hook(&h, tail, "3333:OTHER", 3).await,
            StatusCode::UNAUTHORIZED,
            "{tail}"
        );
    }
    assert_eq!(
        hook(&h, "/x/check", SECOND_TOKEN, 4).await,
        StatusCode::NOT_FOUND
    );

    let (status, usage) = h.get(SECOND, &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        usage,
        json!({"invoices": 0, "refunds": 0, "renewals": 0, "cards": 0})
    );
    let (status, body) = h.write(Method::DELETE, SECOND, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["provider"]["second"], Value::Null);
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/payments/providers/stars/second",
            &owner,
            json!({}),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "{body}");
    h.db.cleanup().await;
}
