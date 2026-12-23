use super::*;
use crate::test_support::{
    CLIENT, PAYMENT, closed_api, config, failing_api, hook, invoice, rub, usd,
};
use serde_json::{Value, json};
use wiremock::matchers::{any, body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "an_live_example0key";
const TRIAL: &str = "an_test_example0key";
const SHOP_KEY: &str = "shopkey_example0key";
const SECRET: &str = "example-webhook-secret";
const SIGNER: &str = "example-request-secret";
const ID: &str = "a18d14bb-e387-414d-8dd5-78948087c1c5";
const OTHER: &str = "b2f0a6c1-0f3f-4a55-9a37-0d3b7cf1a001";

fn settings(key: &str) -> ProviderConfig {
    config(&[
        (SHOP_ID, json!(123)),
        (API_KEY, json!(key)),
        (WEBHOOK_SECRET, json!(SECRET)),
    ])
}

fn signed(body: &Value) -> WebhookRequest {
    let raw = body.to_string();
    let sign = signature(SECRET, raw.as_bytes());
    hook(&[("Anore-Signature", &sign)], raw)
}

fn merged(mut base: Value, patch: Value) -> Value {
    for (key, value) in patch.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

fn known(patch: Value) -> Value {
    merged(
        json!({
            "success": true, "id": ID, "orderId": PAYMENT, "amount": 500, "baseAmount": 500,
            "rubAmount": 500, "currency": "rub", "status": "paid", "paid": true
        }),
        patch,
    )
}

fn event(name: &str, patch: Value) -> Value {
    merged(
        json!({
            "event": name, "id": ID, "orderId": PAYMENT, "amount": 500, "currency": "rub",
            "status": "paid", "shop": "Магазин"
        }),
        patch,
    )
}

fn created(patch: Value) -> Value {
    merged(
        json!({
            "success": true, "id": ID, "orderId": PAYMENT, "amount": 500.00, "currency": "rub",
            "status": "new", "paymentUrl": "https://checkout.example.com/pay", "expiresIn": 14400
        }),
        patch,
    )
}

async fn api(reply: ResponseTemplate) -> (MockServer, Anore) {
    let server = MockServer::start().await;
    Mock::given(any()).respond_with(reply).mount(&server).await;
    let provider = Anore::with_api_base(server.uri());
    (server, provider)
}

async fn answering(body: Value) -> (MockServer, Anore) {
    api(ResponseTemplate::new(200).set_body_json(body)).await
}

async fn calls(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

async fn sent(server: &MockServer) -> wiremock::Request {
    server.received_requests().await.unwrap().remove(0)
}

#[test]
fn подпись_совпадает_с_известным_hmac_sha256() {
    assert_eq!(
        signature("key", b"The quick brown fox jumps over the lazy dog"),
        "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
    );
}

#[tokio::test]
async fn счёт_в_долларах_уходит_с_исходной_суммой_и_выбранным_способом() {
    let server = MockServer::start().await;
    let provider = Anore::with_api_base(format!("{}/", server.uri()));
    let mut request = invoice(usd(525), Some("client@example.com"));
    request.method = Some("sbp".into());
    Mock::given(method("POST"))
        .and(path("/api/v1/payments"))
        .and(header("Authorization", "Bearer an_live_example0key"))
        .and(header("Idempotency-Key", PAYMENT.to_string().as_str()))
        .and(body_json(json!({
            "amount": 5.25,
            "currency": "usd",
            "description": "Стандарт · 3 месяца",
            "orderId": PAYMENT,
            "user_identity": {"type": "telegram_id", "value": "5093118422"},
            "shopId": 123,
            "methods": ["sbp"],
            "getbackurl": "https://panel.example.com/cabinet/payment-wait",
            "callbackUrl": "https://panel.example.com/api/webhooks/pay/test"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(created(json!({
            "amount": 5.25, "baseAmount": 438.09, "rubAmount": 438.09, "currency": "usd"
        }))))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider
        .create_invoice(&settings(KEY), &request)
        .await
        .unwrap();
    assert_eq!(result.external_id.as_deref(), Some(ID));
    assert_eq!(result.pay_url, "https://checkout.example.com/pay");
    assert_eq!(result.payload["test"], false);
    let ttl = result.expires_at.unwrap() - Utc::now();
    assert!((14_390..=14_400).contains(&ttl.num_seconds()), "{ttl}");
    let request = sent(&server).await;
    assert!(request.headers.get("X-ZPay-Signature").is_none());
    assert!(!String::from_utf8_lossy(&request.body).contains("client@example.com"));
}

#[tokio::test]
async fn ключ_магазина_работает_без_id_а_секрет_ключа_подписывает_запрос() {
    let (server, provider) = answering(created(json!({}))).await;
    let config = config(&[
        (SHOP_ID, json!("")),
        (API_KEY, json!(SHOP_KEY)),
        (API_SECRET, json!(SIGNER)),
        (WEBHOOK_SECRET, json!(SECRET)),
    ]);
    provider.validate_settings(&config).unwrap();
    let mut request = invoice(rub(50_000), None);
    request.client.telegram_id = None;
    request.method = Some("page".into());
    request.webhook_url = "http://127.0.0.1:8080/api/webhooks/pay/anore".into();
    provider.create_invoice(&config, &request).await.unwrap();
    let request = sent(&server).await;
    assert_eq!(
        request
            .headers
            .get("X-ZPay-Signature")
            .unwrap()
            .to_str()
            .unwrap(),
        signature(SIGNER, &request.body)
    );
    let raw = String::from_utf8_lossy(&request.body).to_string();
    assert!(raw.contains("\"amount\":500.00"), "{raw}");
    let body: Value = serde_json::from_str(&raw).unwrap();
    for absent in ["shopId", "methods", "callbackUrl", "email"] {
        assert!(body.get(absent).is_none(), "{absent}: {raw}");
    }
    assert_eq!(
        body["user_identity"],
        json!({"type": "external_id", "value": CLIENT.to_string()})
    );
}

#[tokio::test]
async fn чужой_или_неверный_ответ_на_счёт_отклоняется() {
    for (patch, part) in [
        (json!({"amount": 499}), "вместо"),
        (json!({"currency": "usd"}), "вместо"),
        (json!({"currency": "eur"}), "валюта"),
        (json!({"amount": null}), "нет суммы"),
        (json!({"orderId": OTHER}), "другого заказа"),
        (json!({"shopId": 777}), "другого магазина"),
        (
            json!({"paymentUrl": "http://checkout.example.com"}),
            "ссылку",
        ),
        (json!({"paymentUrl": null}), "ссылку"),
        (json!({"id": "../balance"}), "недопустимом"),
        (
            json!({"success": false, "message": "Касса отключена"}),
            "Касса отключена",
        ),
    ] {
        let (_server, provider) = answering(created(patch)).await;
        let err = provider
            .create_invoice(&settings(KEY), &invoice(rub(50_000), None))
            .await
            .unwrap_err();
        assert!(err.to_string().contains(part), "{part}: {err}");
    }
    let (server, provider) = answering(created(json!({}))).await;
    let mut request = invoice(rub(50_000), None);
    request.method = Some("applepay".into());
    assert!(matches!(
        provider.create_invoice(&settings(KEY), &request).await,
        Err(PaymentError::Rejected(_))
    ));
    assert_eq!(calls(&server).await, 0);
}

#[tokio::test]
async fn ошибки_api_понятны_и_не_выдают_ключ() {
    for (status, body, expected) in [
        (
            400,
            json!({"message": "amount too small"}),
            "amount too small",
        ),
        (401, json!({"message": "bad key"}), "ключи"),
        (403, json!({"error": "Shop blocked"}), "Shop blocked"),
        (503, json!({"message": "x"}), "HTTP 503"),
        (302, json!({}), "HTTP 302"),
    ] {
        let (_server, provider) = api(ResponseTemplate::new(status).set_body_json(body)).await;
        let err = provider
            .create_invoice(&settings(KEY), &invoice(rub(50_000), None))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains(expected), "{status}: {err}");
        assert!(!err.contains(KEY) && !err.contains(SECRET), "{err}");
    }
    let server = failing_api(502).await;
    assert_eq!(
        Anore::with_api_base(server.uri())
            .fetch_status(&settings(KEY), ID)
            .await,
        Err(PaymentError::Http { status: 502 })
    );
    let closed = Anore::with_api_base(closed_api())
        .fetch_status(&settings(KEY), ID)
        .await
        .unwrap_err();
    assert!(matches!(closed, PaymentError::Transport(_)));
    assert!(!closed.to_string().contains(KEY));
}

#[tokio::test]
async fn неверная_подпись_отклоняется_до_запроса_к_api() {
    let (server, provider) = answering(known(json!({}))).await;
    let body = event("payment.succeeded", json!({}));
    let good = signed(&body);
    let raw = body.to_string();
    let sign = signature(SECRET, raw.as_bytes());
    let mut tampered = good.clone();
    tampered.body = format!("{raw} ").into();
    let foreign = signature("another-secret", raw.as_bytes());
    for request in [
        tampered,
        hook(&[], raw.clone()),
        hook(&[("Anore-Signature", "")], raw.clone()),
        hook(&[("Anore-Signature", &sign[..32])], raw.clone()),
        hook(&[("Anore-Signature", &format!("{sign}00"))], raw.clone()),
        hook(&[("Anore-Signature", &foreign)], raw.clone()),
        hook(&[("Anore-Signature", "не hex")], raw.clone()),
    ] {
        assert_eq!(
            provider.parse_webhook(&settings(KEY), &request).await,
            Err(PaymentError::BadSignature)
        );
    }
    assert_eq!(calls(&server).await, 0);
    let upper = hook(
        &[("anore-signature", &format!(" {} ", sign.to_uppercase()))],
        raw,
    );
    assert!(provider.parse_webhook(&settings(KEY), &upper).await.is_ok());
    let mut suffixed = good;
    suffixed.route_suffix = Some("refund".into());
    assert!(matches!(
        provider.parse_webhook(&settings(KEY), &suffixed).await,
        Err(PaymentError::BadPayload(_))
    ));
}

#[tokio::test]
async fn оплата_берёт_сумму_и_валюту_из_api_и_совпадает_с_опросом() {
    let (server, provider) = answering(known(json!({
        "amount": 5.25, "rubAmount": 438.09, "currency": "usd"
    })))
    .await;
    let told = event(
        "payment.succeeded",
        json!({"amount": 99999, "currency": "rub"}),
    );
    let paid = provider
        .parse_webhook(&settings(KEY), &signed(&told))
        .await
        .unwrap();
    let polled = provider.fetch_status(&settings(KEY), ID).await.unwrap();
    assert_eq!(polled.as_ref(), Some(&paid));
    assert_eq!(paid.status, ProviderStatus::Paid);
    assert_eq!(paid.amount, Some(usd(525)));
    assert_eq!(paid.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(paid.provider_txid.as_deref(), Some(ID));
    assert_eq!(paid.event_key, format!("{ID}:paid"));
    assert_eq!(
        sent(&server).await.url.path(),
        format!("/api/v1/payments/{ID}")
    );

    let (_server, provider) = answering(known(json!({"orderId": null}))).await;
    let unnamed = provider
        .parse_webhook(
            &settings(KEY),
            &signed(&event("payment.succeeded", json!({"orderId": null}))),
        )
        .await
        .unwrap();
    assert_eq!(unnamed.payment, Some(PaymentRef::ProviderTxid(ID.into())));
}

#[tokio::test]
async fn неподтверждённая_оплата_ждёт_повтора() {
    for patch in [
        json!({"status": "new", "paid": false}),
        json!({"status": "paid", "paid": false}),
        json!({"status": "expired", "paid": false}),
        json!({"status": "что-то новое"}),
    ] {
        let (_server, provider) = answering(known(patch.clone())).await;
        let err = provider
            .parse_webhook(
                &settings(KEY),
                &signed(&event("payment.succeeded", json!({}))),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PaymentError::Rejected(_)), "{patch}: {err}");
    }
    let (_server, provider) = api(ResponseTemplate::new(404)).await;
    let missing = provider.fetch_status(&settings(KEY), ID).await.unwrap_err();
    assert!(missing.to_string().contains("не найден"), "{missing}");
}

#[tokio::test]
async fn чужой_платёж_заказ_и_магазин_не_засчитываются() {
    for patch in [
        json!({"id": OTHER}),
        json!({"orderId": OTHER}),
        json!({"shopId": 777}),
        json!({"currency": "eur"}),
        json!({"amount": 0}),
        json!({"amount": -5}),
        json!({"amount": 5.001}),
        json!({"status": null}),
    ] {
        let (_server, provider) = answering(known(patch.clone())).await;
        let result = provider
            .parse_webhook(
                &settings(KEY),
                &signed(&event("payment.succeeded", json!({}))),
            )
            .await;
        assert!(
            matches!(result, Err(PaymentError::BadPayload(_))),
            "{patch}: {result:?}"
        );
    }
    let (server, provider) = answering(known(json!({}))).await;
    let foreign = provider
        .parse_webhook(
            &settings(KEY),
            &signed(&event("payment.succeeded", json!({"shopId": 777}))),
        )
        .await
        .unwrap();
    assert!(foreign.payment.is_none());
    assert_eq!(calls(&server).await, 0);
    assert!(
        provider
            .fetch_status(&settings(KEY), "../balance")
            .await
            .is_err()
    );
    assert_eq!(calls(&server).await, 0);
}

#[tokio::test]
async fn тестовые_оплаты_не_засчитываются_и_после_смены_ключа() {
    for (key, patch) in [(TRIAL, json!({})), (SHOP_KEY, json!({"test": true}))] {
        let (_server, provider) = answering(created(patch)).await;
        let made = provider
            .create_invoice(&settings(key), &invoice(rub(50_000), None))
            .await
            .unwrap();
        assert_eq!(made.external_id, Some(format!("test:{ID}")));
        assert_eq!(made.payload["test"], true);
    }
    let (server, provider) = answering(known(json!({}))).await;
    let trial_id = format!("test:{ID}");
    assert_eq!(
        provider.fetch_status(&settings(KEY), &trial_id).await,
        Ok(None)
    );
    assert_eq!(provider.fetch_status(&settings(TRIAL), ID).await, Ok(None));
    for (key, patch) in [
        (KEY, json!({"test": true})),
        (KEY, json!({"test": "true"})),
        (KEY, json!({"test": 1})),
        (KEY, json!({"test": {}})),
        (TRIAL, json!({})),
    ] {
        let seen = provider
            .parse_webhook(
                &settings(key),
                &signed(&event("payment.succeeded", patch.clone())),
            )
            .await
            .unwrap();
        assert!(seen.payment.is_none(), "{key} {patch}");
        assert_eq!(seen.status, ProviderStatus::Pending);
    }
    assert_eq!(calls(&server).await, 0);

    let (_server, provider) = answering(known(json!({"test": true}))).await;
    let quiet = provider
        .parse_webhook(
            &settings(KEY),
            &signed(&event("payment.succeeded", json!({"test": false}))),
        )
        .await
        .unwrap();
    assert!(quiet.payment.is_none());
}

#[tokio::test]
async fn закрытие_счёта_отказ_и_посторонние_события() {
    let (server, provider) = answering(known(json!({}))).await;
    let parse = async |body: Value| provider.parse_webhook(&settings(KEY), &signed(&body)).await;
    for (name, status) in [
        ("payment.expired", ProviderStatus::Canceled),
        ("payment.canceled", ProviderStatus::Canceled),
        ("payment.failed", ProviderStatus::Failed),
    ] {
        let closed = parse(event(name, json!({}))).await.unwrap();
        assert_eq!(closed.status, status, "{name}");
        assert_eq!(closed.payment, Some(PaymentRef::PublicId(PAYMENT)));
        assert_eq!(closed.amount, None);
    }
    for name in ["payment.test", "payment.created", "payout.succeeded"] {
        let skipped = parse(event(name, json!({}))).await.unwrap();
        assert!(
            skipped.payment.is_none() && skipped.signal.is_none(),
            "{name}"
        );
    }
    assert!(parse(json!({"id": ID})).await.is_err());
    assert!(parse(json!([1])).await.is_err());
    assert!(parse(json!({"event": "payment.succeeded"})).await.is_err());
    assert_eq!(calls(&server).await, 0);
}

#[tokio::test]
async fn возврат_только_предупреждает_а_списанный_платёж_ждёт_решения() {
    let (server, provider) = answering(known(json!({"status": "written_off"}))).await;
    for (patch, target) in [
        (json!({}), PaymentRef::PublicId(PAYMENT)),
        (
            json!({"orderId": null, "paymentId": OTHER}),
            PaymentRef::ProviderTxid(OTHER.into()),
        ),
        (
            json!({"orderId": null}),
            PaymentRef::ProviderTxid(ID.into()),
        ),
    ] {
        let refund = provider
            .parse_webhook(&settings(KEY), &signed(&event("refund.succeeded", patch)))
            .await
            .unwrap();
        assert_eq!(refund.status, ProviderStatus::Pending);
        assert_eq!(refund.payment, Some(target));
        let notice = refund.notice().unwrap();
        assert_eq!(notice.kind, NoticeKind::RefundReported);
        assert!(notice.text.contains("500"), "{}", notice.text);
    }
    assert_eq!(calls(&server).await, 0);
    let held = provider
        .parse_webhook(
            &settings(KEY),
            &signed(&event("payment.succeeded", json!({}))),
        )
        .await
        .unwrap();
    assert_eq!(held.status, ProviderStatus::Held);
    assert_eq!(held.notice().unwrap().kind, NoticeKind::ManualCredit);
    let (_server, provider) =
        answering(known(json!({"status": "written_off", "paid": false}))).await;
    let unpaid = provider
        .fetch_status(&settings(KEY), ID)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unpaid.status, ProviderStatus::Canceled);
    assert!(unpaid.signal.is_none());
}

#[tokio::test]
async fn проверка_подключения_читает_платежи_и_ничего_не_создаёт() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/payments"))
        .and(query_param("shopId", "123"))
        .and(query_param("limit", "1"))
        .and(header("Authorization", "Bearer an_live_example0key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": true, "shopId": 123, "total": 0, "payments": []
        })))
        .expect(1)
        .mount(&server)
        .await;
    let context = CheckContext {
        webhook_url: Some("https://panel.example.com/api/webhooks/pay/anore".into()),
    };
    let check = Anore::with_api_base(server.uri())
        .check_connection(&settings(KEY), &context)
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{}", check.summary);
    assert!(check.details.iter().any(|d| d.contains("/pay/anore")));

    let list = json!({"success": true, "payments": []});
    let (_server, provider) = answering(list.clone()).await;
    let plain = CheckContext {
        webhook_url: Some("http://panel.example.com/api/webhooks/pay/anore".into()),
    };
    let check = provider.check_connection(&settings(KEY), &plain).await;
    assert!(check.details.iter().any(|d| d.contains("не с https://")));
    assert!(!check.details.iter().any(|d| d.contains("с каждым счётом")));

    for (key, reply, status, part) in [
        (
            TRIAL,
            ResponseTemplate::new(200).set_body_json(&list),
            CheckStatus::Ok,
            "Тестовый",
        ),
        (
            KEY,
            ResponseTemplate::new(401),
            CheckStatus::KeysRejected,
            "API-ключ",
        ),
        (
            KEY,
            ResponseTemplate::new(404),
            CheckStatus::SettingsRejected,
            "магазин",
        ),
        (
            KEY,
            ResponseTemplate::new(500),
            CheckStatus::Unreachable,
            "HTTP 500",
        ),
        (
            KEY,
            ResponseTemplate::new(200).set_body_json(json!({"success": true})),
            CheckStatus::Unreachable,
            "списка платежей",
        ),
        (
            KEY,
            ResponseTemplate::new(200).set_body_json(merged(list.clone(), json!({"shopId": 9}))),
            CheckStatus::SettingsRejected,
            "другому магазину",
        ),
    ] {
        let (_server, provider) = api(reply).await;
        let check = provider.check_connection(&settings(key), &context).await;
        assert_eq!(check.status, status, "{part}: {}", check.summary);
        assert!(check.summary.contains(part), "{}", check.summary);
    }
}

#[test]
fn настройки_и_способы_anore() {
    let provider = Anore::new();
    assert_eq!(provider.id(), "anore");
    assert_eq!(provider.title(), "Anore");
    assert_eq!(provider.currencies(), &[Currency::Rub, Currency::Usd]);
    assert_eq!(
        provider.api_url(&settings(KEY)).as_deref(),
        Some("https://api.anore.cc")
    );
    assert!(provider.accepts_http_webhooks());
    assert!(!provider.enabled_by_default());
    assert!(!provider.supports_refunds());
    assert!(!provider.supports_recurring());
    assert!(!provider.polls_status());
    let codes: Vec<&str> = provider
        .methods(Currency::Rub)
        .iter()
        .map(|m| m.code)
        .collect();
    assert_eq!(codes, ["sbp", "card", "yoomoney", "crypto", "page"]);
    for shown in provider
        .methods(Currency::Rub)
        .iter()
        .flat_map(|m| [m.title, m.hint])
        .chain([LABEL.title, LABEL.hint])
    {
        assert!(crate::english::text(shown).is_some(), "{shown}");
    }
    let schema = provider.settings_schema();
    let full = merged(
        serde_json::to_value(settings(KEY)).unwrap(),
        json!({"api_secret": SIGNER}),
    );
    let full = ProviderConfig::new(full.as_object().unwrap().clone());
    let shown = serde_json::to_string(&full.public_view(&schema)).unwrap();
    for secret in [KEY, SECRET, SIGNER] {
        assert!(!shown.contains(secret), "{shown}");
    }
    assert!(provider.is_configured(&full));
    for (patch, part) in [
        (json!({"api_key": ""}), "api_key"),
        (json!({"webhook_secret": ""}), "webhook_secret"),
        (json!({"shop_id": null}), "ID магазина"),
        (json!({"shop_id": 0}), "больше 0"),
        (json!({"shop_id": "касса"}), "больше 0"),
        (json!({"api_key": "an_live_a b"}), "лишними символами"),
        (json!({"webhook_secret": KEY}), "вставлен API-ключ"),
    ] {
        let raw = merged(serde_json::to_value(settings(KEY)).unwrap(), patch);
        let config = ProviderConfig::new(raw.as_object().unwrap().clone());
        let err = provider.validate_settings(&config).unwrap_err().to_string();
        assert!(err.contains(part), "{part}: {err}");
        assert!(!err.contains(KEY), "{err}");
        assert!(!provider.is_configured(&config));
    }
}
