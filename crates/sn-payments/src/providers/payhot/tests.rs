use super::*;
use crate::test_support::*;
use chrono::Duration;
use serde_json::json;
use wiremock::matchers::{
    any, body_json, body_partial_json, header, header_exists, method, path, query_param,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "phk_v2_panel_tests_live_key_0001";
const SANDBOX_KEY: &str = "phk_test_v2_panel_tests_sandbox_key_0001";
const SECRET: &str = "whsec_v2_test_signing_secret_for_panel_tests";
const OLD_SECRET: &str = "whsec_v2_previous_secret_for_panel_tests";
const PAY: &str = "0d7e9a52-3c4b-4f61-8a2d-6e5f4c3b2a19";
const VECTOR_TIME: &str = "1767225600";
const VECTOR_BODY: &str = r#"{"api_version":"v2","event_id":"5f0c2a8e-1b7d-4e3a-9c6f-0a1b2c3d4e5f","event_type":"payment.succeeded","occurred_at":"2027-01-01T00:00:00Z","data":{"id":"0d7e9a52-3c4b-4f61-8a2d-6e5f4c3b2a19","object":"payment","origin":"payin","status":"succeeded","merchant_order_reference":"order-1001","amount_minor":"10000","captured_amount_minor":"10000","currency":"RUB","payment_method":"sbp"}}"#;
const VECTOR_SIGNATURE: &str = "ab506dc58f3b676e9f830382329e8f1e67693e98935a1ad3c2507e3b269494d4";
const NEWLINE_BODY: &str = "{\"event_type\":\"payment.refunded\"}\n";
const NEWLINE_SIGNATURE: &str = "d3665e6f4e21cd6bb59617d775e5144f426e47cfce6c3ebb67c9f2e928950356";
const RETURN: &str = "https://panel.example.com/cabinet/payment-wait";
const HOOK: &str = "https://panel.example.com/api/webhooks/pay/payhot";
const CHECKOUT: &str =
    "https://app.pay.hot/pay/7a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d#token=checkout-token-for-tests";
const SANDBOX_CHECKOUT: &str = "https://app.pay.hot/sandbox/pay/7a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d#token=sandbox-token-for-tests";
const FRESH_CHECKOUT: &str =
    "https://app.pay.hot/pay/9c8b7a6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d#token=fresh-token-for-tests";

fn settings() -> ProviderConfig {
    config(&[("api_key", json!(KEY)), ("webhook_secret", json!(SECRET))])
}

fn sandbox() -> ProviderConfig {
    config(&[
        ("api_key", json!(SANDBOX_KEY)),
        ("webhook_secret", json!(SECRET)),
    ])
}

fn now() -> String {
    Utc::now().timestamp().to_string()
}

fn order() -> String {
    PAYMENT.to_string()
}

fn data(
    status: &str,
    method: &str,
    amount: &str,
    captured: Option<&str>,
    currency: &str,
) -> serde_json::Value {
    let mut data = json!({
        "id": PAY, "object": "payment", "origin": "payin", "status": status,
        "merchant_order_reference": order(), "amount_minor": amount,
        "currency": currency, "payment_method": method
    });
    if let Some(captured) = captured {
        data["captured_amount_minor"] = json!(captured);
    }
    data
}

fn event(kind: &str, data: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "api_version": "v2", "event_id": "5f0c2a8e-1b7d-4e3a-9c6f-0a1b2c3d4e5f",
        "event_type": kind, "occurred_at": "2026-12-03T10:00:00Z", "data": data
    }))
    .unwrap()
}

fn signed_with(secret: &str, body: impl Into<Vec<u8>>, sent: &str) -> WebhookRequest {
    let body = body.into();
    let header = format!("t={sent},v2={}", signature(secret, sent, &body));
    hook(&[("PayHot-Signature", header.as_str())], body)
}

fn signed(body: impl Into<Vec<u8>>, sent: &str) -> WebhookRequest {
    signed_with(SECRET, body, sent)
}

async fn parse(config: &ProviderConfig, request: &WebhookRequest) -> PaymentResult<WebhookOutcome> {
    PayHot::new().parse_webhook(config, request).await
}

async fn delivered(kind: &str, data: serde_json::Value) -> WebhookOutcome {
    parse(&settings(), &signed(event(kind, data), &now()))
        .await
        .unwrap()
}

fn payment_json(order: &str, amount: &str, currency: &str, method: &str) -> serde_json::Value {
    json!({
        "id": PAY, "merchant_order_reference": order, "amount_minor": amount,
        "currency": currency, "payment_method": method, "status": "requires_action",
        "created_at": "2026-12-03T10:00:00Z", "expires_at": "2026-12-03T10:30:00Z"
    })
}

fn created(order: &str, amount: &str, currency: &str, method: &str, url: &str) -> ResponseTemplate {
    ResponseTemplate::new(201).set_body_json(json!({
        "payment": payment_json(order, amount, currency, method),
        "checkout": {
            "public_id": "7a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
            "path": "/pay/7a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
            "expires_at": "2026-12-03T10:30:00Z", "url": url,
            "one_time": true, "origin": "https://app.pay.hot"
        }
    }))
}

fn replayed() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "replayed": true,
        "payment": payment_json(&order(), "150000", "RUB", "sbp"),
        "checkout": {"access_token_available": false, "reissue_required": true}
    }))
}

fn reissued() -> ResponseTemplate {
    ResponseTemplate::new(201).set_body_json(json!({
        "payment": payment_json(&order(), "150000", "RUB", "sbp"),
        "checkout": {"url": FRESH_CHECKOUT, "expires_at": "2026-12-03T10:30:00Z"}
    }))
}

fn problem(status: u16, code: &str, details: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"error": {
        "code": code, "message": "Request was rejected", "details": details,
        "request_id": "req_panel_tests_1", "retryable": false
    }}))
}

async fn create(
    server: &MockServer,
    config: &ProviderConfig,
    amount: Amount,
    choice: Option<&str>,
) -> PaymentResult<Invoice> {
    let mut request = invoice(amount, Some("client@example.com"));
    request.method = choice.map(str::to_string);
    PayHot::with_api_base(server.uri())
        .create_invoice(config, &request)
        .await
}

fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

#[test]
fn подпись_payhot_совпадает_с_независимым_расчётом() {
    assert_eq!(
        signature(SECRET, VECTOR_TIME, VECTOR_BODY.as_bytes()),
        VECTOR_SIGNATURE
    );
    assert_eq!(
        signature(SECRET, VECTOR_TIME, NEWLINE_BODY.as_bytes()),
        NEWLINE_SIGNATURE
    );
    let body = VECTOR_BODY.as_bytes();
    let exact = signed_header(&format!("t={VECTOR_TIME},v2={VECTOR_SIGNATURE}")).unwrap();
    assert_eq!(exact.sent, VECTOR_TIME);
    assert!(verified(&[SECRET], &exact, body));
    assert!(!verified(&["whsec_v2_someone_else"], &exact, body));
    assert!(!verified(
        &[SECRET],
        &exact,
        format!("{VECTOR_BODY}\n").as_bytes()
    ));
    assert!(verified(&["whsec_v2_someone_else", SECRET], &exact, body));
    let spaced = format!(
        "t={VECTOR_TIME}, v2={}",
        VECTOR_SIGNATURE.to_ascii_uppercase()
    );
    assert!(verified(&[SECRET], &signed_header(&spaced).unwrap(), body));
    let rotated = format!(
        "t={VECTOR_TIME},v2={},v2={VECTOR_SIGNATURE},",
        "0".repeat(64)
    );
    assert!(verified(&[SECRET], &signed_header(&rotated).unwrap(), body));
    for broken in [
        String::new(),
        "garbage".to_string(),
        "t=,v2=".to_string(),
        format!("v2={VECTOR_SIGNATURE}"),
        format!("t={VECTOR_TIME}"),
        format!("t=abc,v2={VECTOR_SIGNATURE}"),
        format!("t=-1,v2={VECTOR_SIGNATURE}"),
        format!("t=1234567890123,v2={VECTOR_SIGNATURE}"),
        format!("t={VECTOR_TIME},v2=abc"),
        format!("t={VECTOR_TIME},v2={}", "z".repeat(64)),
        format!("t={VECTOR_TIME},t={VECTOR_TIME},v2={VECTOR_SIGNATURE}"),
    ] {
        assert!(signed_header(&broken).is_none(), "{broken}");
    }
}

#[test]
fn настройки_payhot_проверяются_до_запросов() {
    let provider = PayHot::new();
    assert!(!provider.is_configured(&ProviderConfig::default()));
    assert!(!provider.is_configured(&config(&[("api_key", json!(KEY))])));
    assert!(!provider.is_configured(&config(&[("webhook_secret", json!(SECRET))])));
    assert!(provider.is_configured(&settings()));
    assert!(provider.is_configured(&sandbox()));
    for (key, secret) in [
        (SECRET, SECRET),
        (KEY, KEY),
        ("phk_v2_two words", SECRET),
        (KEY, "whsec_v2_line\nbreak"),
    ] {
        let broken = config(&[("api_key", json!(key)), ("webhook_secret", json!(secret))]);
        assert!(
            matches!(
                provider.validate_settings(&broken),
                Err(PaymentError::NotConfigured(_))
            ),
            "{key:?} {secret:?}"
        );
    }
    let old_is_key = config(&[
        ("api_key", json!(KEY)),
        ("webhook_secret", json!(SECRET)),
        ("previous_webhook_secret", json!(KEY)),
    ]);
    assert!(provider.validate_settings(&old_is_key).is_err());
    let pasted = config(&[
        ("api_key", json!(format!("Bearer {KEY} "))),
        ("webhook_secret", json!(format!(" {SECRET}"))),
    ]);
    assert!(provider.validate_settings(&pasted).is_ok());
    assert_eq!(keys(&pasted).unwrap().key, KEY);
    assert_eq!(keys(&settings()).unwrap().mode, Mode::Live);
    assert_eq!(keys(&sandbox()).unwrap().mode, Mode::Sandbox);
    let reserve = config(&[
        ("api_key", json!(KEY)),
        ("webhook_secret", json!(SECRET)),
        (API_URL, json!("https://gapi.pay.hot")),
    ]);
    assert!(provider.validate_settings(&reserve).is_ok());
    assert_eq!(
        provider.api_url(&reserve).as_deref(),
        Some("https://gapi.pay.hot")
    );
    assert_eq!(
        provider.own_api_url(&reserve).as_deref(),
        Some("https://gapi.pay.hot")
    );
    assert_eq!(
        provider.api_url(&settings()).as_deref(),
        Some("https://app.pay.hot")
    );
    assert_eq!(provider.own_api_url(&settings()), None);
    let plain = config(&[
        ("api_key", json!(KEY)),
        ("webhook_secret", json!(SECRET)),
        (API_URL, json!("http://gapi.pay.hot")),
    ]);
    assert!(provider.validate_settings(&plain).is_err());
}

#[test]
fn способы_оплаты_payhot_зависят_от_валюты() {
    let provider = PayHot::new();
    let codes = |currency| {
        provider
            .methods(currency)
            .iter()
            .map(|m| m.code)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        codes(Currency::Rub),
        ["sbp", "card", "crypto", "applepay", "googlepay", "sberpay"]
    );
    assert_eq!(codes(Currency::Usd), ["card", "applepay", "googlepay"]);
    assert_eq!(provider.currencies(), [Currency::Rub, Currency::Usd]);
    assert_eq!(
        provider.client_label(Currency::Rub, &settings()).title,
        "СБП"
    );
    assert_eq!(
        provider.client_label(Currency::Usd, &settings()).title,
        "Карта"
    );
    for currency in [Currency::Rub, Currency::Usd] {
        let label = provider.client_label(currency, &settings());
        assert!(
            crate::english::text(label.title).is_some(),
            "{}",
            label.title
        );
        assert!(crate::english::text(label.hint).is_some(), "{}", label.hint);
        for method in provider.methods(currency) {
            assert!(
                crate::english::text(method.title).is_some() || method.title.ends_with("Pay"),
                "{}",
                method.title
            );
            assert!(
                crate::english::text(method.hint).is_some(),
                "{}",
                method.hint
            );
        }
    }
    assert!(provider.accepts_http_webhooks());
    assert!(!provider.supports_refunds());
    assert!(!provider.supports_recurring());
    let schema = provider.settings_schema();
    for secret in [API_KEY, WEBHOOK_SECRET, PREVIOUS_SECRET] {
        assert!(
            schema.iter().any(|f| f.key == secret && f.is_secret()),
            "{secret}"
        );
    }
}

#[tokio::test]
async fn счёт_в_рублях_по_умолчанию_через_сбп() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .and(header("authorization", bearer(KEY).as_str()))
        .and(header(
            "idempotency-key",
            format!("stealthnet-{PAYMENT}").as_str(),
        ))
        .and(body_json(json!({
            "merchant_order_reference": order(),
            "amount_minor": "150000",
            "currency": "RUB",
            "payment_method": "sbp",
            "customer": {"id": CLIENT.to_string(), "email": "client@example.com"},
            "success_return_url": RETURN,
            "failure_return_url": RETURN
        })))
        .respond_with(created(&order(), "150000", "RUB", "sbp", CHECKOUT))
        .expect(1)
        .mount(&server)
        .await;
    let invoice = create(&server, &settings(), rub(150_000), None)
        .await
        .unwrap();
    assert_eq!(invoice.pay_url, CHECKOUT);
    assert_eq!(invoice.external_id.as_deref(), Some(PAY));
    assert_eq!(
        invoice.expires_at,
        Some("2026-12-03T10:30:00Z".parse().unwrap())
    );
    assert_eq!(
        invoice.payload,
        json!({"payment_id": PAY, "method": "sbp", "sandbox": false})
    );
}

#[tokio::test]
async fn выбранный_способ_уходит_в_payment_method() {
    for (amount, choice, code, currency) in [
        (rub(150_000), Some("card"), "card", "RUB"),
        (rub(150_000), Some("crypto"), "crypto", "RUB"),
        (rub(150_000), Some("applepay"), "applepay", "RUB"),
        (usd(1_500), None, "card", "USD"),
        (usd(1_500), Some("googlepay"), "googlepay", "USD"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/payments"))
            .and(body_partial_json(json!({
                "payment_method": code,
                "currency": currency,
                "amount_minor": amount.minor.to_string()
            })))
            .respond_with(created(
                &order(),
                &amount.minor.to_string(),
                currency,
                code,
                CHECKOUT,
            ))
            .expect(1)
            .mount(&server)
            .await;
        let invoice = create(&server, &settings(), amount, choice).await.unwrap();
        assert_eq!(invoice.payload["method"], code);
    }
}

#[tokio::test]
async fn способ_не_из_списка_отклоняется_без_запроса() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    for (amount, choice) in [
        (rub(150_000), "erip"),
        (usd(1_500), "sberpay"),
        (usd(1_500), "sbp"),
        (usd(1_500), "crypto"),
    ] {
        let err = create(&server, &settings(), amount, Some(choice))
            .await
            .unwrap_err();
        assert!(
            matches!(err, PaymentError::Rejected(_)),
            "{choice}: {err:?}"
        );
    }
    let stars = create(
        &server,
        &settings(),
        Amount::new(100, PayCurrency::Xtr),
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(stars, PaymentError::UnsupportedCurrency(_)));
}

#[tokio::test]
async fn адрес_возврата_без_https_и_почта_без_адреса_не_передаются() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .and(body_json(json!({
            "merchant_order_reference": order(),
            "amount_minor": "150000",
            "currency": "RUB",
            "payment_method": "sbp",
            "customer": {"id": CLIENT.to_string()}
        })))
        .respond_with(created(&order(), "150000", "RUB", "sbp", CHECKOUT))
        .expect(1)
        .mount(&server)
        .await;
    let mut request = invoice(rub(150_000), Some("not-an-email"));
    request.return_url = Some("http://panel.example.com/cabinet".into());
    PayHot::with_api_base(server.uri())
        .create_invoice(&settings(), &request)
        .await
        .unwrap();
}

#[tokio::test]
async fn тестовый_ключ_выставляет_счёт_в_песочнице() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/sandbox/payments"))
        .and(header("authorization", bearer(SANDBOX_KEY).as_str()))
        .and(header(
            "idempotency-key",
            format!("stealthnet-{PAYMENT}").as_str(),
        ))
        .and(body_partial_json(
            json!({"payment_method": "card", "currency": "USD"}),
        ))
        .respond_with(created(&order(), "1500", "USD", "card", SANDBOX_CHECKOUT))
        .expect(1)
        .mount(&server)
        .await;
    let invoice = create(&server, &sandbox(), usd(1_500), None).await.unwrap();
    assert_eq!(invoice.pay_url, SANDBOX_CHECKOUT);
    assert_eq!(invoice.payload["sandbox"], true);
}

#[tokio::test]
async fn повтор_создания_получает_новую_ссылку() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(replayed())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v2/payments/{PAY}/checkout-sessions")))
        .and(header("authorization", bearer(KEY).as_str()))
        .respond_with(reissued())
        .expect(1)
        .mount(&server)
        .await;
    let invoice = create(&server, &settings(), rub(150_000), None)
        .await
        .unwrap();
    assert_eq!(invoice.pay_url, FRESH_CHECKOUT);
    let requests = server.received_requests().await.unwrap();
    let reissue = requests
        .iter()
        .find(|r| r.url.path().ends_with("/checkout-sessions"))
        .unwrap();
    assert!(reissue.headers.get("idempotency-key").is_none());
    assert!(reissue.body.is_empty());
}

#[tokio::test]
async fn повтор_в_песочнице_перевыпускает_ссылку_со_своим_ключом_идемпотентности() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/sandbox/payments"))
        .respond_with(replayed())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/api/v2/sandbox/payments/{PAY}/checkout-sessions"
        )))
        .and(header_exists("idempotency-key"))
        .respond_with(reissued())
        .expect(1)
        .mount(&server)
        .await;
    let invoice = create(&server, &sandbox(), rub(150_000), None)
        .await
        .unwrap();
    assert_eq!(invoice.pay_url, FRESH_CHECKOUT);
    let requests = server.received_requests().await.unwrap();
    let keys: Vec<&str> = requests
        .iter()
        .map(|r| r.headers.get("idempotency-key").unwrap().to_str().unwrap())
        .collect();
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], keys[1]);
    assert!(keys[1].len() >= 16 && keys[1].len() <= 128, "{}", keys[1]);
}

#[tokio::test]
async fn сумма_вне_пределов_способа_объясняется_в_валюте_счёта() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(problem(
            422,
            "payment_amount_out_of_range",
            json!({"minimum_amount_minor": "10000", "maximum_amount_minor": "30000000"}),
        ))
        .mount(&server)
        .await;
    let err = create(&server, &settings(), rub(5_000), None)
        .await
        .unwrap_err();
    let PaymentError::Rejected(text) = err else {
        panic!("{err:?}")
    };
    let min = util::amount_text(rub(10_000));
    let max = util::amount_text(rub(30_000_000));
    assert!(text.contains(&format!("от {min} до {max}")), "{text}");
    assert!(text.contains("req_panel_tests_1"), "{text}");
}

#[tokio::test]
async fn отказы_payhot_при_создании_счёта_понятны() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(problem(401, "authentication_failed", json!({})))
        .mount(&server)
        .await;
    assert_eq!(
        create(&server, &settings(), rub(150_000), None)
            .await
            .unwrap_err(),
        PaymentError::Rejected(util::KEYS_REFUSED.into())
    );
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(problem(403, "permission_denied", json!({})))
        .mount(&server)
        .await;
    let PaymentError::Rejected(text) = create(&server, &settings(), rub(150_000), None)
        .await
        .unwrap_err()
    else {
        panic!("ожидался отказ")
    };
    assert!(text.contains("«Платежи»"), "{text}");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(problem(409, "idempotency_conflict", json!({})))
        .mount(&server)
        .await;
    let PaymentError::Rejected(text) = create(&server, &settings(), rub(150_000), None)
        .await
        .unwrap_err()
    else {
        panic!("ожидался отказ")
    };
    assert!(text.contains("Request was rejected"), "{text}");
    let failing = failing_api(502).await;
    assert_eq!(
        create(&failing, &settings(), rub(150_000), None)
            .await
            .unwrap_err(),
        PaymentError::Http { status: 502 }
    );
}

#[tokio::test]
async fn подозрительный_ответ_на_создание_счёта_отклоняется() {
    for response in [
        created("someone-elses-order", "150000", "RUB", "sbp", CHECKOUT),
        created(&order(), "149999", "RUB", "sbp", CHECKOUT),
        created(&order(), "150000", "USD", "sbp", CHECKOUT),
        created(
            &order(),
            "150000",
            "RUB",
            "sbp",
            "http://app.pay.hot/pay/1#token=t",
        ),
        ResponseTemplate::new(201).set_body_json(json!({
            "payment": payment_json(&order(), "150000", "RUB", "sbp"),
            "checkout": {}
        })),
        ResponseTemplate::new(201).set_body_json(json!({
            "payment": {"id": "../../admin", "merchant_order_reference": order()},
            "checkout": {"url": CHECKOUT}
        })),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/payments"))
            .respond_with(response)
            .mount(&server)
            .await;
        let err = create(&server, &settings(), rub(150_000), None)
            .await
            .unwrap_err();
        assert!(matches!(err, PaymentError::BadPayload(_)), "{err:?}");
    }
}

#[tokio::test]
async fn оплата_засчитывается_по_подписанному_уведомлению() {
    let outcome = delivered(
        "payment.succeeded",
        data("succeeded", "sbp", "150000", Some("150000"), "RUB"),
    )
    .await;
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(150_000)));
    assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(outcome.provider_txid.as_deref(), Some(PAY));
    assert_eq!(outcome.event_key, format!("{PAY}:succeeded"));
    assert!(outcome.notice().is_none());
    let card = delivered(
        "payment.captured",
        data("succeeded", "card", "1500", None, "USD"),
    )
    .await;
    assert_eq!(card.status, ProviderStatus::Paid);
    assert_eq!(card.amount, Some(usd(1_500)));
    assert_eq!(card.event_key, format!("{PAY}:succeeded"));
    let mut v3 = data("succeeded", "sbp", "150000", Some("150000"), "RUB");
    v3["payer"] = json!({"phone": "+70000000000", "card_mask": "****0000"});
    let body = serde_json::to_vec(&json!({
        "api_version": "v3", "event_id": "e2", "event_type": "payment.succeeded",
        "occurred_at": "2026-12-03T10:00:00Z", "data": v3
    }))
    .unwrap();
    let outcome = parse(&settings(), &signed(body, &now())).await.unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
}

#[tokio::test]
async fn подпись_уведомления_проверяется_до_разбора() {
    let body = event(
        "payment.succeeded",
        data("succeeded", "sbp", "150000", Some("150000"), "RUB"),
    );
    for request in [
        signed_with("whsec_v2_someone_else", body.clone(), &now()),
        hook(&[], body.clone()),
        hook(&[("PayHot-Signature", "garbage")], body.clone()),
        hook(
            &[(
                "PayHot-Signature",
                format!("t={},v2={}", now(), signature(KEY, &now(), &body)).as_str(),
            )],
            body.clone(),
        ),
    ] {
        assert_eq!(
            parse(&settings(), &request).await.unwrap_err(),
            PaymentError::BadSignature
        );
    }
    let mut tampered = signed(body.clone(), &now());
    let changed = String::from_utf8(body.clone())
        .unwrap()
        .replace("150000", "1500000");
    tampered.body = changed.into_bytes().into();
    assert_eq!(
        parse(&settings(), &tampered).await.unwrap_err(),
        PaymentError::BadSignature
    );
    assert!(matches!(
        parse(&settings(), &signed(b"not json".to_vec(), &now())).await,
        Err(PaymentError::BadPayload(_))
    ));
}

#[tokio::test]
async fn при_смене_секрета_принимается_и_предыдущий() {
    let body = event(
        "payment.succeeded",
        data("succeeded", "sbp", "150000", Some("150000"), "RUB"),
    );
    let request = signed_with(OLD_SECRET, body, &now());
    assert_eq!(
        parse(&settings(), &request).await.unwrap_err(),
        PaymentError::BadSignature
    );
    let rotating = config(&[
        ("api_key", json!(KEY)),
        ("webhook_secret", json!(SECRET)),
        ("previous_webhook_secret", json!(OLD_SECRET)),
    ]);
    assert_eq!(
        parse(&rotating, &request).await.unwrap().status,
        ProviderStatus::Paid
    );
}

#[tokio::test]
async fn старые_и_будущие_уведомления_отклоняются() {
    let body = event(
        "payment.succeeded",
        data("succeeded", "sbp", "150000", Some("150000"), "RUB"),
    );
    let stale = (Utc::now() - Duration::minutes(7)).timestamp().to_string();
    let err = parse(&settings(), &signed(body.clone(), &stale))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PaymentError::BadPayload(text) if text.contains("мин назад")),
        "{err:?}"
    );
    let ahead = (Utc::now() + Duration::minutes(7)).timestamp().to_string();
    let err = parse(&settings(), &signed(body.clone(), &ahead))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PaymentError::BadPayload(text) if text.contains("впереди")),
        "{err:?}"
    );
    let recent = (Utc::now() - Duration::minutes(3)).timestamp().to_string();
    assert!(parse(&settings(), &signed(body, &recent)).await.is_ok());
}

#[tokio::test]
async fn тестовые_уведомления_засчитываются_только_с_тестовым_ключом() {
    let sandboxed = serde_json::to_vec(&json!({
        "api_version": "v2", "event_id": "e3", "event_type": "sandbox.payment.succeeded",
        "environment": "sandbox", "occurred_at": "2026-12-03T10:00:00Z",
        "data": data("succeeded", "card", "150000", Some("150000"), "RUB")
    }))
    .unwrap();
    let live = parse(&settings(), &signed(sandboxed.clone(), &now()))
        .await
        .unwrap();
    assert_eq!(live.status, ProviderStatus::Pending);
    assert_eq!(live.payment, None);
    let test = parse(&sandbox(), &signed(sandboxed, &now())).await.unwrap();
    assert_eq!(test.status, ProviderStatus::Paid);
    assert_eq!(test.amount, Some(rub(150_000)));
    let mut marked = data("succeeded", "card", "150000", Some("150000"), "RUB");
    marked["environment"] = json!("sandbox");
    let live = parse(
        &settings(),
        &signed(event("payment.succeeded", marked), &now()),
    )
    .await
    .unwrap();
    assert_eq!(live.status, ProviderStatus::Pending);
    assert_eq!(live.payment, None);
}

#[tokio::test]
async fn криптооплата_засчитывается_по_фактической_сумме() {
    let exact = delivered(
        "payment.succeeded",
        data("succeeded", "crypto", "150000", Some("150000"), "RUB"),
    )
    .await;
    assert_eq!(exact.status, ProviderStatus::Paid);
    assert_eq!(exact.amount, Some(rub(150_000)));
    let less = delivered(
        "payment.succeeded",
        data("succeeded", "crypto", "150000", Some("120000"), "RUB"),
    )
    .await;
    assert_eq!(
        less.status,
        ProviderStatus::Underpaid {
            received: rub(120_000)
        }
    );
    assert_eq!(less.amount, Some(rub(120_000)));
    let more = delivered(
        "payment.succeeded",
        data("succeeded", "crypto", "150000", Some("170000"), "RUB"),
    )
    .await;
    assert_eq!(
        more.status,
        ProviderStatus::Overpaid {
            received: rub(170_000)
        }
    );
    assert_eq!(more.amount, Some(rub(150_000)));
    let unknown = delivered(
        "payment.succeeded",
        data("succeeded", "crypto", "150000", None, "RUB"),
    )
    .await;
    assert_eq!(unknown.status, ProviderStatus::Held);
    assert_eq!(unknown.amount, None);
    assert_eq!(unknown.event_key, format!("{PAY}:held"));
    let notice = unknown.notice().unwrap();
    assert_eq!(notice.kind, NoticeKind::ManualCredit);
    assert!(notice.text.contains(PAY), "{}", notice.text);
}

#[tokio::test]
async fn отказ_отмена_и_возвраты_payhot() {
    let failed = delivered(
        "payment.failed",
        data("failed", "card", "150000", None, "RUB"),
    )
    .await;
    assert_eq!(failed.status, ProviderStatus::Failed);
    assert_eq!(failed.event_key, format!("{PAY}:failed"));
    for spelled in ["cancelled", "canceled"] {
        let canceled = delivered(
            "payment.cancelled",
            data(spelled, "card", "150000", None, "RUB"),
        )
        .await;
        assert_eq!(canceled.status, ProviderStatus::Canceled);
        assert_eq!(canceled.event_key, format!("{PAY}:cancelled"));
    }
    let refunded = delivered(
        "payment.refunded",
        data("refunded", "sbp", "150000", Some("150000"), "RUB"),
    )
    .await;
    assert_eq!(refunded.status, ProviderStatus::Refunded);
    assert_eq!(refunded.amount, Some(rub(150_000)));
    assert_eq!(refunded.event_key, format!("{PAY}:refunded"));
    let mut partly = data("partially_refunded", "sbp", "150000", Some("150000"), "RUB");
    partly["external_refund"] = json!({
        "state": "completed", "confirmed_at": "2026-12-03T11:00:00Z", "amount_minor": "50000"
    });
    let partly = delivered("payment.refunded", partly).await;
    assert_eq!(partly.status, ProviderStatus::Pending);
    assert_eq!(partly.amount, Some(rub(50_000)));
    assert_eq!(partly.event_key, format!("{PAY}:partially_refunded:50000"));
    let notice = partly.notice().unwrap();
    assert_eq!(notice.kind, NoticeKind::RefundReported);
    assert!(
        notice.text.contains(&util::amount_text(rub(50_000))),
        "{}",
        notice.text
    );
}

#[tokio::test]
async fn промежуточные_статусы_только_запоминают_платёж() {
    for status in [
        "requires_payment_method",
        "requires_action",
        "processing",
        "authorized",
        "partially_captured",
        "manual_reconciliation",
    ] {
        let outcome = delivered(
            &format!("payment.{status}"),
            data(status, "card", "150000", None, "RUB"),
        )
        .await;
        assert_eq!(outcome.status, ProviderStatus::Pending, "{status}");
        assert!(outcome.notice().is_none(), "{status}");
        assert_eq!(outcome.provider_txid.as_deref(), Some(PAY));
        assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    }
}

#[tokio::test]
async fn выплаты_и_повторные_списания_не_трогают_платежи_панели() {
    let mut payout = data("succeeded", "sbp", "150000", None, "RUB");
    payout["object"] = json!("payout");
    let outcome = delivered("payout.succeeded", payout).await;
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.payment, None);
    let mut recurring = data("succeeded", "card", "150000", Some("150000"), "RUB");
    recurring["origin"] = json!("recurring");
    let outcome = delivered("payment.succeeded", recurring).await;
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.payment, None);
}

#[tokio::test]
async fn уведомление_с_чужим_номером_заказа_ищется_по_номеру_payhot() {
    let mut foreign = data("succeeded", "sbp", "150000", Some("150000"), "RUB");
    foreign["merchant_order_reference"] = json!("order-1001");
    let outcome = delivered("payment.succeeded", foreign).await;
    assert_eq!(
        outcome.payment,
        Some(PaymentRef::ProviderTxid(PAY.to_string()))
    );
}

#[tokio::test]
async fn неполное_уведомление_отклоняется() {
    let mut no_id = data("succeeded", "sbp", "150000", Some("150000"), "RUB");
    no_id.as_object_mut().unwrap().remove("id");
    let mut euro = data("succeeded", "card", "150000", Some("150000"), "EUR");
    euro["currency"] = json!("EUR");
    for body in [
        serde_json::to_vec(&json!({"event_type": "payment.succeeded"})).unwrap(),
        serde_json::to_vec(&json!({"data": data("succeeded", "sbp", "1", None, "RUB")})).unwrap(),
        event("payment.succeeded", json!("text")),
        event("payment.succeeded", no_id),
        event("payment.succeeded", euro),
        event(
            "payment.succeeded",
            data("succeeded", "sbp", "abc", None, "RUB"),
        ),
    ] {
        let err = parse(&settings(), &signed(body, &now())).await.unwrap_err();
        assert!(matches!(err, PaymentError::BadPayload(_)), "{err:?}");
    }
    let mut extra = signed(
        event(
            "payment.succeeded",
            data("succeeded", "sbp", "150000", Some("150000"), "RUB"),
        ),
        &now(),
    );
    extra.route_suffix = Some("extra".into());
    assert!(matches!(
        parse(&settings(), &extra).await,
        Err(PaymentError::BadPayload(_))
    ));
}

#[tokio::test]
async fn опрос_статуса_читает_платёж_payhot() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/payments/{PAY}")))
        .and(header("authorization", bearer(KEY).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payment": data("succeeded", "sbp", "150000", None, "RUB")
        })))
        .expect(1)
        .mount(&server)
        .await;
    let outcome = PayHot::with_api_base(server.uri())
        .fetch_status(&settings(), PAY)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(150_000)));
    assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(outcome.event_key, format!("{PAY}:succeeded"));
}

#[tokio::test]
async fn опрос_тестового_платежа_идёт_в_песочницу() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/sandbox/payments/{PAY}")))
        .and(header("authorization", bearer(SANDBOX_KEY).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payment": data("failed", "card", "150000", None, "RUB")
        })))
        .expect(1)
        .mount(&server)
        .await;
    let outcome = PayHot::with_api_base(server.uri())
        .fetch_status(&sandbox(), PAY)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Failed);
}

#[tokio::test]
async fn опрос_неизвестного_и_чужого_платежа() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/payments/{PAY}")))
        .respond_with(problem(404, "payment_not_found", json!({})))
        .mount(&server)
        .await;
    let provider = PayHot::with_api_base(server.uri());
    assert_eq!(provider.fetch_status(&settings(), PAY).await, Ok(None));
    let server = MockServer::start().await;
    let mut other = data("succeeded", "sbp", "150000", None, "RUB");
    other["id"] = json!("11111111-2222-4333-8444-555555555555");
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/payments/{PAY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"payment": other})))
        .mount(&server)
        .await;
    assert!(matches!(
        PayHot::with_api_base(server.uri())
            .fetch_status(&settings(), PAY)
            .await,
        Err(PaymentError::BadPayload(_))
    ));
    let quiet = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&quiet)
        .await;
    assert!(matches!(
        PayHot::with_api_base(quiet.uri())
            .fetch_status(&settings(), "../admin")
            .await,
        Err(PaymentError::BadPayload(_))
    ));
}

#[tokio::test]
async fn опрос_криптооплаты_ждёт_уведомления_с_суммой() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v2/payments/{PAY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payment": data("succeeded", "crypto", "150000", None, "RUB")
        })))
        .mount(&server)
        .await;
    let outcome = PayHot::with_api_base(server.uri())
        .fetch_status(&settings(), PAY)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.event_key, format!("{PAY}:awaiting_notice"));
    assert!(outcome.notice().is_none());
}

#[tokio::test]
async fn проверка_рабочего_ключа_идёт_через_курсы_без_платежей() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/exchange-rates"))
        .and(query_param("purpose", "presentment"))
        .and(header("authorization", bearer(KEY).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rates": [{"base": "USDT", "quote": "RUB", "rate": "80.50"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let context = CheckContext {
        webhook_url: Some(HOOK.into()),
    };
    let check = PayHot::with_api_base(server.uri())
        .check_connection(&settings(), &context)
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    let all = check.details.join("\n");
    assert!(all.contains(HOOK), "{all}");
    assert!(all.contains("Ключ рабочий"), "{all}");
    assert!(!all.contains("sandbox.payment"), "{all}");
    assert!(!all.contains(KEY) && !all.contains(SECRET), "{all}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn проверка_тестового_ключа_идёт_через_песочницу() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/sandbox/payments"))
        .and(header("authorization", bearer(SANDBOX_KEY).as_str()))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": [], "has_more": false})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let context = CheckContext {
        webhook_url: Some(HOOK.into()),
    };
    let check = PayHot::with_api_base(server.uri())
        .check_connection(&sandbox(), &context)
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    let all = check.details.join("\n");
    assert!(all.contains("Ключ тестовый"), "{all}");
    assert!(all.contains("sandbox.payment.*"), "{all}");
}

#[tokio::test]
async fn проверка_объясняет_отказ_ключа() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(problem(401, "authentication_failed", json!({})))
        .mount(&server)
        .await;
    let provider = PayHot::with_api_base(server.uri());
    let check = provider
        .check_connection(&settings(), &CheckContext::default())
        .await;
    assert_eq!(check.status, CheckStatus::KeysRejected);
    assert!(check.details.iter().any(|d| d.contains("phk_v2_")));
    assert!(!check.details.iter().any(|d| d.contains("Sandbox")));
    let check = provider
        .check_connection(&sandbox(), &CheckContext::default())
        .await;
    assert_eq!(check.status, CheckStatus::KeysRejected);
    assert!(check.details.iter().any(|d| d.contains("Sandbox")));
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(problem(403, "permission_denied", json!({})))
        .mount(&server)
        .await;
    let check = PayHot::with_api_base(server.uri())
        .check_connection(&settings(), &CheckContext::default())
        .await;
    assert_eq!(check.status, CheckStatus::KeysRejected);
    assert!(check.summary.contains("нет прав"), "{}", check.summary);
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("req_panel_tests_1"))
    );
}

#[tokio::test]
async fn проверка_замечает_чужой_ответ_и_недоступный_адрес() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .mount(&server)
        .await;
    let check = PayHot::with_api_base(server.uri())
        .check_connection(&settings(), &CheckContext::default())
        .await;
    assert_ne!(check.status, CheckStatus::Ok);
    assert!(
        check.summary.contains("не похож на PayHot"),
        "{}",
        check.summary
    );
    let check = PayHot::with_api_base(closed_api())
        .check_connection(&settings(), &CheckContext::default())
        .await;
    assert_eq!(check.status, CheckStatus::Unreachable);
    assert!(
        check.details.iter().any(|d| d.contains(RESERVE)),
        "{check:?}"
    );
}

#[tokio::test]
async fn проверка_напоминает_про_секрет_часы_и_адрес_уведомлений() {
    let server = MockServer::start().await;
    let behind = (Utc::now() - Duration::minutes(30) - Duration::seconds(20))
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"rates": []}))
                .insert_header("Date", behind.as_str()),
        )
        .mount(&server)
        .await;
    let odd = config(&[
        ("api_key", json!(KEY)),
        ("webhook_secret", json!("signing-secret-without-prefix")),
        ("previous_webhook_secret", json!(OLD_SECRET)),
    ]);
    let check = PayHot::with_api_base(server.uri())
        .check_connection(&odd, &CheckContext::default())
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    let all = check.details.join("\n");
    assert!(all.contains("начинается с whsec_"), "{all}");
    assert!(all.contains("предыдущий секрет"), "{all}");
    assert!(all.contains("Адрес панели не задан"), "{all}");
    assert!(all.contains("31 мин"), "{all}");
    assert!(!all.contains("signing-secret-without-prefix"), "{all}");
}

const PHONE: &str = "+79991234567";

async fn by_phone(
    server: &MockServer,
    config: &ProviderConfig,
    choice: &str,
    phone: Option<&str>,
) -> PaymentResult<Invoice> {
    let mut request = invoice(rub(150_000), None);
    request.method = Some(choice.into());
    request.payer_phone = phone.and_then(PayerPhone::parse);
    PayHot::with_api_base(server.uri())
        .create_invoice(config, &request)
        .await
}

#[tokio::test]
async fn sberpay_передаёт_номер_и_подтверждение_через_банк() {
    for (config, target, url, sandboxed) in [
        (settings(), "/api/v2/payments", CHECKOUT, false),
        (
            sandbox(),
            "/api/v2/sandbox/payments",
            SANDBOX_CHECKOUT,
            true,
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(target))
            .and(body_json(json!({
                "merchant_order_reference": order(),
                "amount_minor": "150000",
                "currency": "RUB",
                "payment_method": "sberpay",
                "customer": {
                    "id": CLIENT.to_string(),
                    "phone": PHONE,
                    "sberpay": {"front_type": "back2app"}
                },
                "success_return_url": RETURN,
                "failure_return_url": RETURN
            })))
            .respond_with(created(&order(), "150000", "RUB", "sberpay", url))
            .expect(1)
            .mount(&server)
            .await;
        let invoice = by_phone(&server, &config, "sberpay", Some("8 999 123-45-67"))
            .await
            .unwrap();
        assert_eq!(invoice.pay_url, url);
        assert_eq!(
            invoice.payload,
            json!({"payment_id": PAY, "method": "sberpay", "sandbox": sandboxed})
        );
    }
}

#[tokio::test]
async fn sberpay_без_номера_не_доходит_до_payhot() {
    let server = MockServer::start().await;
    let err = by_phone(&server, &settings(), "sberpay", None)
        .await
        .unwrap_err();
    assert_eq!(err, PaymentError::PhoneRequired);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn другие_способы_номер_не_получают() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(created(&order(), "150000", "RUB", "sbp", CHECKOUT))
        .mount(&server)
        .await;
    by_phone(&server, &settings(), "sbp", Some(PHONE))
        .await
        .unwrap();
    let sent = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert_eq!(body["customer"], json!({"id": CLIENT.to_string()}));
}

#[test]
fn номер_нужен_только_sberpay_и_он_не_первый_в_списке() {
    let payhot = PayHot::new();
    let codes = |currency| -> Vec<&str> {
        payhot
            .methods(currency)
            .iter()
            .map(|method| method.code)
            .collect()
    };
    assert_eq!(
        codes(Currency::Rub),
        ["sbp", "card", "crypto", "applepay", "googlepay", "sberpay"]
    );
    assert!(!codes(Currency::Usd).contains(&"sberpay"));
    assert!(payhot.needs_phone(Some("sberpay")));
    for method in [None, Some("sbp"), Some("card"), Some("crypto")] {
        assert!(!payhot.needs_phone(method), "{method:?}");
    }
}

#[tokio::test]
async fn отказ_payhot_не_уносит_номер_в_журнал() {
    for (code, message, shown) in [
        (
            "customer_phone_invalid",
            format!("Phone {PHONE} is not valid"),
            "PayHot отклонил номер телефона клиента (customer_phone_invalid)",
        ),
        (
            "invalid_79991234567",
            "Phone 8 (999) 123-45-67 is not valid".to_string(),
            "PayHot отклонил номер телефона клиента",
        ),
        (
            "payment_method_unavailable",
            "SberPay is off".to_string(),
            "SberPay is off (request_id req-1)",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(422).set_body_json(json!({"error": {
                "code": code, "message": message, "details": {}, "request_id": "req-1"
            }})))
            .mount(&server)
            .await;
        let err = by_phone(&server, &settings(), "sberpay", Some(PHONE))
            .await
            .unwrap_err();
        assert_eq!(err, PaymentError::Rejected(shown.into()));
        assert!(!err.invoice_failure().contains("999"));
    }
}

#[tokio::test]
async fn оплата_sberpay_засчитывается_по_сумме_а_номер_из_уведомления_не_берётся() {
    let mut paid = data("succeeded", "sberpay", "150000", Some("150000"), "RUB");
    paid["payer"] = json!({"phone": PHONE, "full_name": "Иван Петров"});
    let outcome = delivered("payment.succeeded", paid).await;
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(150_000)));
    let debug = format!("{outcome:?}");
    assert!(!debug.contains("999") && !debug.contains("Иван"), "{debug}");

    let short = data("succeeded", "sberpay", "150000", Some("100"), "RUB");
    assert_eq!(
        delivered("payment.succeeded", short).await.status,
        ProviderStatus::Underpaid { received: rub(100) }
    );
}
