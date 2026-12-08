use super::*;
use crate::test_support::*;
use chrono::Duration;
use serde_json::json;
use sn_domain::ids::PaymentId;
use uuid::Uuid;
use wiremock::matchers::{any, body_json, body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "live_0f1e2d3c4b5a69788796a5b4_c2VjcmV0LWtleQ";
const TEST_KEY: &str = "test_0f1e2d3c4b5a69788796a5b4_c2VjcmV0LWtleQ";
const SECRET: &str = "whsec_rv_5Kq9Lm2Xp7Td";
const PI: &str = "pi_01M4PPHS2W9AFAFY7XQ7F1QJDA";
const REFUND: &str = "re_01M4PQ0V7ZK3N8B2C5D6E7F8G9";
const VECTOR_TIME: &str = "1765180800";
const PAID_BODY: &str = r#"{"event_type":"payment.paid","status":"paid","amount":"100.00","total":"100.00","currency":"RUB","test":true,"payment_id":"pi_01M4PPHS2W9AFAFY7XQ7F1QJDA","order_id":"wh-shape-fbe9fd"}"#;
const PAID_SIGNATURE: &str = "977ce1c994ac9582eeed7f9484e25bcd588f55bb720c56519a353d3baf66df25";
const REFUND_BODY: &str = "{\n  \"event_type\": \"payment.refunded\",\n  \"status\": \"succeeded\",\n  \"amount\": \"500.00\",\n  \"currency\": \"RUB\",\n  \"test\": false,\n  \"refund_id\": \"re_01M4PQ0V7ZK3N8B2C5D6E7F8G9\",\n  \"order_id\": \"6a1c0c8e-3f4b-4d2a-9b7e-51c02d3e4f50\"\n}";
const REFUND_SIGNATURE: &str = "734ee98ab0eb1e3c4cd11ac2f55e14db7ff8066f398a3af9b77ef349fc6d1aa3";
const CHECKOUT: &str = "https://pay.rivarapay.io/checkout/dG9rXzlmOGU3ZDZjNWI0YTNF";
const PANEL_HOOK: &str = "https://panel.example.com/api/webhooks/pay/rivarapay";

fn settings() -> ProviderConfig {
    config(&[("api_key", json!(KEY)), ("webhook_secret", json!(SECRET))])
}

fn now() -> String {
    Utc::now().timestamp().to_string()
}

fn event(kind: &str, status: &str, amount: &str, test: bool) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "event_type": kind, "status": status, "amount": amount, "total": amount,
        "currency": "RUB", "test": test, "payment_id": PI, "order_id": PAYMENT.to_string()
    }))
    .unwrap()
}

fn refund_event(status: &str, amount: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "event_type": "payment.refunded", "status": status, "amount": amount,
        "currency": "RUB", "test": false, "refund_id": REFUND, "order_id": PAYMENT.to_string()
    }))
    .unwrap()
}

fn signed(body: impl Into<Vec<u8>>, sent: &str) -> WebhookRequest {
    let body = body.into();
    let sign = signature(SECRET, sent, &body);
    hook(
        &[
            ("X-Timestamp", sent),
            ("X-Signature", sign.as_str()),
            ("X-Event-Id", "evt_01M4PPJ0"),
            ("X-Delivery-Attempt", "1"),
        ],
        body,
    )
}

fn intent(status: &str, amount: &str, currency: &str) -> serde_json::Value {
    json!({
        "id": PI, "merchantOrderId": PAYMENT.to_string(), "livemode": true,
        "status": status, "statusLabel": "Создан",
        "amount": {"amount": amount, "currency": currency, "formatted": "1 500,00 ₽"},
        "surcharge": null,
        "total": {"amount": amount, "currency": currency, "formatted": "1 500,00 ₽"},
        "fee": {"amount": "7500", "currency": currency, "formatted": "75,00 ₽"},
        "net": {"amount": "142500", "currency": currency, "formatted": "1 425,00 ₽"},
        "refunded": {"amount": "0", "currency": currency, "formatted": "0,00 ₽"},
        "expiresAt": "2026-12-08T12:15:00Z", "createdAt": "2026-12-08T12:00:00Z",
        "checkoutUrl": CHECKOUT
    })
}

async fn intent_api(reply: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/payment-intents/{PI}")))
        .and(header("X-API-Key", KEY))
        .respond_with(reply)
        .mount(&server)
        .await;
    server
}

async fn api_with(object: serde_json::Value) -> MockServer {
    intent_api(ResponseTemplate::new(200).set_body_json(object)).await
}

async fn silent_api() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    server
}

async fn parse_on(server: &MockServer, request: &WebhookRequest) -> PaymentResult<WebhookOutcome> {
    RivaraPay::with_api_base(server.uri())
        .parse_webhook(&settings(), request)
        .await
}

fn problem_reply(status: u16, code: &str, details: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({
        "error": {
            "code": code, "message": "Request validation failed",
            "details": details, "requestId": "5f6e7a8b"
        }
    }))
}

fn rejected_with(result: &PaymentResult<impl std::fmt::Debug>, part: &str) -> bool {
    matches!(result, Err(PaymentError::Rejected(text)) if text.contains(part))
}

fn bad_with(result: &PaymentResult<impl std::fmt::Debug>, part: &str) -> bool {
    matches!(result, Err(PaymentError::BadPayload(text)) if text.contains(part))
}

#[test]
fn подпись_rivarapay_по_контрольным_векторам() {
    assert_eq!(PAID_BODY.len(), 183);
    assert_eq!(
        signature(SECRET, VECTOR_TIME, PAID_BODY.as_bytes()),
        PAID_SIGNATURE
    );
    assert_eq!(
        signature(SECRET, VECTOR_TIME, REFUND_BODY.as_bytes()),
        REFUND_SIGNATURE
    );
    assert!(verify(
        SECRET,
        VECTOR_TIME,
        PAID_BODY.as_bytes(),
        PAID_SIGNATURE
    ));
    assert!(verify(
        SECRET,
        VECTOR_TIME,
        PAID_BODY.as_bytes(),
        &format!(" {} ", PAID_SIGNATURE.to_ascii_uppercase())
    ));
    let changed = PAID_BODY.replace("100.00", "100.01");
    assert!(!verify(
        SECRET,
        VECTOR_TIME,
        changed.as_bytes(),
        PAID_SIGNATURE
    ));
    assert!(!verify(
        SECRET,
        "1765180801",
        PAID_BODY.as_bytes(),
        PAID_SIGNATURE
    ));
    assert!(!verify(
        "whsec_other",
        VECTOR_TIME,
        PAID_BODY.as_bytes(),
        PAID_SIGNATURE
    ));
    for bad in [
        "",
        "zz",
        &PAID_SIGNATURE[..62],
        "sha256=977ce1c9",
        "t=1765180800,v1=977ce1c9",
    ] {
        assert!(
            !verify(SECRET, VECTOR_TIME, PAID_BODY.as_bytes(), bad),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn подпись_считается_по_сырому_телу_а_не_по_разобранному() {
    let server = silent_api().await;
    let pretty = signed(REFUND_BODY, &now());
    let outcome = parse_on(&server, &pretty).await.unwrap();
    assert_eq!(
        outcome.status,
        ProviderStatus::PartiallyRefunded {
            refunded: rub(50_000)
        }
    );
    let compact =
        serde_json::to_vec(&serde_json::from_str::<serde_json::Value>(REFUND_BODY).unwrap())
            .unwrap();
    let mut reserialized = pretty.clone();
    reserialized.body = compact.into();
    assert_eq!(
        parse_on(&server, &reserialized).await,
        Err(PaymentError::BadSignature)
    );
}

#[tokio::test]
async fn оплата_засчитывается_после_сверки_с_api() {
    let server = api_with(intent("SUCCEEDED", "150000", "RUB")).await;
    let outcome = parse_on(
        &server,
        &signed(event("payment.paid", "paid", "1500.00", false), &now()),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(150_000)));
    assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(outcome.provider_txid.as_deref(), Some(PI));
    assert_eq!(outcome.event_key, format!("{PI}:paid"));
    assert_eq!(outcome.reply, WebhookReply::ok());
    assert!(outcome.signal.is_none());
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn сумма_и_валюта_оплаты_берутся_из_api() {
    let paid = || signed(event("payment.paid", "paid", "1500.00", false), &now());
    let server = api_with(intent("SUCCEEDED", "100", "RUB")).await;
    let outcome = parse_on(&server, &paid()).await.unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(100)));
    let server = api_with(intent("SUCCEEDED", "150000", "USD")).await;
    let outcome = parse_on(&server, &paid()).await.unwrap();
    assert_eq!(outcome.amount, Some(usd(150_000)));
    for (amount, currency) in [("1500.00", "RUB"), ("-100", "RUB"), ("150000", "EUR")] {
        let server = api_with(intent("SUCCEEDED", amount, currency)).await;
        let result = parse_on(&server, &paid()).await;
        assert!(
            matches!(result, Err(PaymentError::BadPayload(_))),
            "{amount} {currency}: {result:?}"
        );
    }
}

#[tokio::test]
async fn без_подписи_или_с_чужой_подписью_уведомление_отклоняется() {
    let server = silent_api().await;
    let body = event("payment.paid", "paid", "1500.00", false);
    let sent = now();
    let sign = signature(SECRET, &sent, &body);
    let cases: [Vec<(&str, &str)>; 3] = [
        vec![],
        vec![("X-Timestamp", sent.as_str())],
        vec![("X-Signature", sign.as_str())],
    ];
    for headers in cases {
        assert_eq!(
            parse_on(&server, &hook(&headers, body.clone())).await,
            Err(PaymentError::BadSignature),
            "{headers:?}"
        );
    }
    let forged = signature("whsec_other", &sent, &body);
    assert_eq!(
        parse_on(
            &server,
            &hook(
                &[
                    ("X-Timestamp", sent.as_str()),
                    ("X-Signature", forged.as_str())
                ],
                body.clone()
            )
        )
        .await,
        Err(PaymentError::BadSignature)
    );
    let moved = (sent.parse::<i64>().unwrap() + 1).to_string();
    assert_eq!(
        parse_on(
            &server,
            &hook(
                &[
                    ("X-Timestamp", moved.as_str()),
                    ("X-Signature", sign.as_str())
                ],
                body.clone()
            )
        )
        .await,
        Err(PaymentError::BadSignature)
    );
    let tampered = String::from_utf8(body.clone())
        .unwrap()
        .replace("1500.00", "15.00");
    assert_eq!(
        parse_on(
            &server,
            &hook(
                &[
                    ("X-Timestamp", sent.as_str()),
                    ("X-Signature", sign.as_str())
                ],
                tampered
            )
        )
        .await,
        Err(PaymentError::BadSignature)
    );
    let unset = config(&[("api_key", json!(KEY))]);
    let result = RivaraPay::with_api_base(server.uri())
        .parse_webhook(&unset, &signed(body, &sent))
        .await;
    assert!(
        matches!(result, Err(PaymentError::NotConfigured(_))),
        "{result:?}"
    );
}

#[test]
fn окно_времени_уведомления() {
    let now = DateTime::from_timestamp(1_765_180_800, 0).unwrap();
    for raw in ["1765180800", "1765180500", "1765181100"] {
        assert!(fresh(raw, now).is_ok(), "{raw}");
    }
    let stale = fresh("1765180499", now);
    assert!(
        bad_with(
            &stale,
            "отправлено 6 мин назад, а принимаются уведомления не старше 5 мин"
        ),
        "{stale:?}"
    );
    let ahead = fresh("1765181101", now);
    assert!(
        bad_with(&ahead, "впереди часов сервера панели"),
        "{ahead:?}"
    );
    for raw in [
        "",
        "abc",
        "1765180800000",
        "-5",
        "1765180800.5",
        " 1765180800",
    ] {
        assert!(bad_with(&fresh(raw, now), "X-Timestamp"), "{raw}");
    }
}

#[tokio::test]
async fn старое_подлинное_уведомление_не_принимается() {
    let server = silent_api().await;
    for shift in [-330, 330] {
        let sent = (Utc::now().timestamp() + shift).to_string();
        let result = parse_on(
            &server,
            &signed(event("payment.paid", "paid", "1500.00", false), &sent),
        )
        .await;
        assert!(
            matches!(result, Err(PaymentError::BadPayload(_))),
            "{shift}: {result:?}"
        );
    }
}

#[tokio::test]
async fn повтор_уведомления_даёт_то_же_событие() {
    let server = api_with(intent("SUCCEEDED", "150000", "RUB")).await;
    let body = event("payment.paid", "paid", "1500.00", false);
    let first = parse_on(&server, &signed(body.clone(), &now()))
        .await
        .unwrap();
    let later = (Utc::now().timestamp() + 20).to_string();
    let again = parse_on(&server, &signed(body, &later)).await.unwrap();
    assert_eq!(first, again);
    assert_eq!(again.event_key, format!("{PI}:paid"));
}

#[tokio::test]
async fn тестовые_события_не_засчитываются_и_не_идут_в_api() {
    let server = silent_api().await;
    for kind in [
        "payment.paid",
        "payment.canceled",
        "payment.expired",
        "payment.refunded",
    ] {
        let outcome = parse_on(
            &server,
            &signed(event(kind, "paid", "1500.00", true), &now()),
        )
        .await
        .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{kind}");
        assert_eq!(outcome.amount, None, "{kind}");
        assert_eq!(outcome.event_key, format!("{kind}:{PI}:test"));
        assert_eq!(outcome.payment, None);
        assert_eq!(outcome.provider_txid, None);
        assert!(outcome.signal.is_none());
    }
    let mut flagged_text: serde_json::Value =
        serde_json::from_slice(&event("payment.paid", "paid", "1500.00", false)).unwrap();
    flagged_text["test"] = json!("true");
    let outcome = parse_on(
        &server,
        &signed(serde_json::to_vec(&flagged_text).unwrap(), &now()),
    )
    .await
    .unwrap();
    assert!(outcome.event_key.ends_with(":test"));
    let documented = parse_on(&server, &signed(PAID_BODY, &now())).await.unwrap();
    assert_eq!(documented.status, ProviderStatus::Pending);
    assert_eq!(documented.event_key, format!("payment.paid:{PI}:test"));
    assert_eq!(documented.payment, None);
    assert_eq!(documented.provider_txid, None);
    let payout = serde_json::to_vec(&json!({
        "event_type": "payout.completed", "status": "completed", "amount": "50.000000",
        "currency": "USDT", "test": true, "payout_id": "po_01M4"
    }))
    .unwrap();
    let outcome = parse_on(&server, &signed(payout, &now())).await.unwrap();
    assert_eq!(outcome.event_key, "payout.completed:po_01M4:test");
    assert_eq!(outcome.payment, None);
    assert_eq!(outcome.provider_txid, None);
}

#[tokio::test]
async fn платёж_тестового_режима_по_данным_api_не_засчитывается() {
    let mut object = intent("SUCCEEDED", "150000", "RUB");
    object["livemode"] = json!(false);
    let server = api_with(object).await;
    let outcome = parse_on(
        &server,
        &signed(event("payment.paid", "paid", "1500.00", false), &now()),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.event_key, format!("{PI}:succeeded:test"));
    assert_eq!(outcome.amount, None);
}

#[tokio::test]
async fn неподтверждённая_оплата_просит_прислать_уведомление_ещё_раз() {
    for status in [
        "CREATED",
        "PENDING",
        "PROCESSING",
        "FAILED",
        "EXPIRED",
        "CANCELED",
    ] {
        let server = api_with(intent(status, "150000", "RUB")).await;
        let result = parse_on(
            &server,
            &signed(event("payment.paid", "paid", "1500.00", false), &now()),
        )
        .await;
        assert_eq!(
            result,
            Err(PaymentError::Rejected(format!(
                "RivaraPay ещё не подтвердила оплату: статус «{status}»"
            ))),
            "{status}"
        );
    }
}

#[tokio::test]
async fn оплата_с_возвратом_до_зачисления_не_засчитывается_сама() {
    let mut partial = intent("PARTIALLY_REFUNDED", "150000", "RUB");
    partial["refunded"] = json!({"amount": "50000", "currency": "RUB", "formatted": "500,00 ₽"});
    let server = api_with(partial).await;
    let outcome = parse_on(
        &server,
        &signed(event("payment.paid", "paid", "1500.00", false), &now()),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.amount, Some(rub(50_000)));
    assert_eq!(outcome.event_key, format!("{PI}:returned:50000"));
    let notice = outcome.notice().unwrap();
    assert_eq!(notice.kind, NoticeKind::RefundReported);
    assert!(
        notice.text.contains("RivaraPay уже вернула"),
        "{}",
        notice.text
    );
    let mut full = intent("REFUNDED", "150000", "RUB");
    full["refunded"] = json!({"amount": "150000", "currency": "RUB", "formatted": "1 500,00 ₽"});
    let server = api_with(full).await;
    let outcome = parse_on(
        &server,
        &signed(event("payment.paid", "paid", "1500.00", false), &now()),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.event_key, format!("{PI}:returned:150000"));
    assert_eq!(
        outcome.notice().map(|n| n.kind),
        Some(NoticeKind::RefundReported)
    );
}

#[tokio::test]
async fn уведомление_об_оплате_сверяется_с_платежом_в_api() {
    let paid = || signed(event("payment.paid", "paid", "1500.00", false), &now());
    let mut other_order = intent("SUCCEEDED", "150000", "RUB");
    other_order["merchantOrderId"] = json!("4b1d9f0e-0000-4000-8000-000000000001");
    let server = api_with(other_order).await;
    let result = parse_on(&server, &paid()).await;
    assert!(
        bad_with(
            &result,
            "номер заказа в уведомлении и в RivaraPay не совпал"
        ),
        "{result:?}"
    );
    let mut other_id = intent("SUCCEEDED", "150000", "RUB");
    other_id["id"] = json!("pi_other");
    let server = api_with(other_id).await;
    let result = parse_on(&server, &paid()).await;
    assert!(
        bad_with(&result, "RivaraPay вернула другой платёж"),
        "{result:?}"
    );
    let server = intent_api(problem_reply(404, "NOT_FOUND", json!({}))).await;
    let result = parse_on(&server, &paid()).await;
    assert!(
        bad_with(&result, "RivaraPay не знает платёж из уведомления"),
        "{result:?}"
    );
    let server = intent_api(problem_reply(500, "INTERNAL_ERROR", json!({}))).await;
    assert_eq!(
        parse_on(&server, &paid()).await,
        Err(PaymentError::Http { status: 500 })
    );
    let server = intent_api(ResponseTemplate::new(200).set_body_string("<html>")).await;
    let result = parse_on(&server, &paid()).await;
    assert!(
        matches!(result, Err(PaymentError::Transport(_))),
        "{result:?}"
    );
    let silent = silent_api().await;
    let mut no_id: serde_json::Value =
        serde_json::from_slice(&event("payment.paid", "paid", "1500.00", false)).unwrap();
    no_id.as_object_mut().unwrap().remove("payment_id");
    let result = parse_on(
        &silent,
        &signed(serde_json::to_vec(&no_id).unwrap(), &now()),
    )
    .await;
    assert!(bad_with(&result, "нет payment_id"), "{result:?}");
    no_id["payment_id"] = json!("../pi");
    let result = parse_on(
        &silent,
        &signed(serde_json::to_vec(&no_id).unwrap(), &now()),
    )
    .await;
    assert!(
        matches!(result, Err(PaymentError::BadPayload(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn отмена_и_истечение_закрывают_счёт_без_запроса_к_api() {
    let server = silent_api().await;
    for (kind, status) in [
        ("payment.canceled", "canceled"),
        ("payment.expired", "expired"),
    ] {
        let outcome = parse_on(
            &server,
            &signed(event(kind, status, "1500.00", false), &now()),
        )
        .await
        .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Canceled, "{kind}");
        assert_eq!(outcome.event_key, format!("{PI}:{status}"));
        assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
        assert_eq!(outcome.provider_txid.as_deref(), Some(PI));
        assert_eq!(outcome.amount, Some(rub(150_000)));
    }
}

#[tokio::test]
async fn прочие_события_пропускаются_без_запроса_к_api() {
    let server = silent_api().await;
    for (kind, key, id) in [
        ("payment.created", "payment_id", PI),
        ("payout.completed", "payout_id", "po_01M4"),
        ("conversion.succeeded", "payment_id", PI),
        ("refund.succeeded", "refund_id", REFUND),
        ("merchant.updated", "payment_id", PI),
    ] {
        let mut body = json!({
            "event_type": kind, "status": "succeeded", "amount": "1500.00",
            "currency": "RUB", "test": false, "order_id": PAYMENT.to_string()
        });
        body[key] = json!(id);
        let outcome = parse_on(&server, &signed(serde_json::to_vec(&body).unwrap(), &now()))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{kind}");
        assert_eq!(outcome.event_key, format!("{kind}:{id}"));
        assert_eq!(outcome.payment, None, "{kind}");
        assert_eq!(outcome.amount, None, "{kind}");
    }
    let body = serde_json::to_vec(&json!({"status": "created", "payment_id": PI})).unwrap();
    let sent = now();
    let sign = signature(SECRET, &sent, &body);
    let outcome = parse_on(
        &server,
        &hook(
            &[
                ("X-Timestamp", sent.as_str()),
                ("X-Signature", sign.as_str()),
                ("X-Event-Type", "payment.created"),
            ],
            body.clone(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(outcome.event_key, format!("payment.created:{PI}"));
    let result = parse_on(&server, &signed(body, &now())).await;
    assert!(bad_with(&result, "нет event_type"), "{result:?}");
    let result = parse_on(&server, &signed("not json", &now())).await;
    assert!(bad_with(&result, "тело не JSON"), "{result:?}");
}

#[tokio::test]
async fn возврат_по_уведомлению() {
    let server = silent_api().await;
    let done = parse_on(
        &server,
        &signed(refund_event("succeeded", "500.00"), &now()),
    )
    .await
    .unwrap();
    assert_eq!(
        done.status,
        ProviderStatus::PartiallyRefunded {
            refunded: rub(50_000)
        }
    );
    assert_eq!(done.event_key, format!("refund:{REFUND}"));
    assert_eq!(done.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(done.amount, Some(rub(50_000)));
    let declined = parse_on(&server, &signed(refund_event("failed", "500.00"), &now()))
        .await
        .unwrap();
    assert_eq!(declined.status, ProviderStatus::RefundDeclined);
    assert_eq!(declined.event_key, format!("refund:{REFUND}"));
    let waiting = parse_on(
        &server,
        &signed(refund_event("processing", "500.00"), &now()),
    )
    .await
    .unwrap();
    assert_eq!(waiting.status, ProviderStatus::Pending);
    assert_eq!(waiting.event_key, format!("refund:{REFUND}:processing"));
    let mut by_payment: serde_json::Value =
        serde_json::from_slice(&refund_event("succeeded", "1500.00")).unwrap();
    by_payment["order_id"] = json!("order_12345");
    by_payment["payment_id"] = json!(PI);
    let outcome = parse_on(
        &server,
        &signed(serde_json::to_vec(&by_payment).unwrap(), &now()),
    )
    .await
    .unwrap();
    assert_eq!(outcome.payment, Some(PaymentRef::ProviderTxid(PI.into())));
    assert_eq!(outcome.provider_txid.as_deref(), Some(PI));
    by_payment.as_object_mut().unwrap().remove("payment_id");
    let outcome = parse_on(
        &server,
        &signed(serde_json::to_vec(&by_payment).unwrap(), &now()),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.payment, None);
    by_payment.as_object_mut().unwrap().remove("order_id");
    let result = parse_on(
        &server,
        &signed(serde_json::to_vec(&by_payment).unwrap(), &now()),
    )
    .await;
    assert!(bad_with(&result, "нет order_id"), "{result:?}");
    let mut no_amount: serde_json::Value =
        serde_json::from_slice(&refund_event("succeeded", "500.00")).unwrap();
    no_amount.as_object_mut().unwrap().remove("amount");
    let result = parse_on(
        &server,
        &signed(serde_json::to_vec(&no_amount).unwrap(), &now()),
    )
    .await;
    assert!(bad_with(&result, "нет суммы"), "{result:?}");
}

#[tokio::test]
async fn у_rivarapay_один_адрес_уведомлений() {
    let server = silent_api().await;
    let mut request = signed(event("payment.paid", "paid", "1500.00", false), &now());
    request.route_suffix = Some("pay".into());
    let result = parse_on(&server, &request).await;
    assert!(bad_with(&result, "один адрес уведомлений"), "{result:?}");
}

fn created(amount: &str) -> ResponseTemplate {
    ResponseTemplate::new(201).set_body_json(intent("CREATED", amount, "RUB"))
}

async fn create(server: &MockServer, request: &InvoiceRequest) -> PaymentResult<Invoice> {
    RivaraPay::with_api_base(server.uri())
        .create_invoice(&settings(), request)
        .await
}

async fn sent_body(server: &MockServer) -> serde_json::Value {
    let requests = server.received_requests().await.unwrap();
    serde_json::from_slice(&requests.last().unwrap().body).unwrap()
}

#[tokio::test]
async fn счёт_rivarapay() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/payment-intents"))
        .and(header("X-API-Key", KEY))
        .and(header("Idempotency-Key", PAYMENT.to_string().as_str()))
        .and(header("Content-Type", "application/json"))
        .and(body_json(json!({
            "amount": 1500.00, "currency": "RUB",
            "customerEmail": "client@example.com",
            "userIdentity": {"type": "telegram_id", "value": "5093118422"},
            "merchantOrderId": PAYMENT.to_string(),
            "description": "Стандарт · 3 месяца",
            "returnUrl": "https://panel.example.com/cabinet/payment-wait"
        })))
        .respond_with(created("150000"))
        .expect(1)
        .mount(&server)
        .await;
    let invoice = create(&server, &invoice(rub(150_000), Some("client@example.com")))
        .await
        .unwrap();
    assert_eq!(invoice.pay_url, CHECKOUT);
    assert_eq!(invoice.external_id.as_deref(), Some(PI));
    assert_eq!(invoice.expires_at, None);
    assert_eq!(invoice.payload["id"], PI);
    assert_eq!(invoice.payload["status"], "CREATED");
    assert_eq!(invoice.payload["livemode"], true);
    let raw = String::from_utf8(server.received_requests().await.unwrap()[0].body.clone()).unwrap();
    assert!(raw.contains("\"amount\":1500.00"), "{raw}");
    assert!(!raw.contains("allowedMethods"), "{raw}");
}

#[tokio::test]
async fn почта_и_данные_плательщика_для_банка() {
    let telegram = json!({"type": "telegram_id", "value": "5093118422"});
    let by_mail = |mail: &str| json!({"type": "email", "value": mail});
    let ip_panel = "https://203.0.113.10/api/webhooks/pay/rivarapay";
    for (email, tg, hook_url, buyer, identity) in [
        (
            Some("client@example.com"),
            Some(5_093_118_422),
            PANEL_HOOK,
            "client@example.com",
            telegram.clone(),
        ),
        (
            None,
            Some(5_093_118_422),
            PANEL_HOOK,
            "5093118422@telegram.org",
            telegram.clone(),
        ),
        (
            Some(" Client@Example.com "),
            None,
            PANEL_HOOK,
            "Client@Example.com",
            by_mail("Client@Example.com"),
        ),
        (
            None,
            None,
            PANEL_HOOK,
            "client7@panel.example.com",
            by_mail("client7@panel.example.com"),
        ),
        (
            Some("иван@пример.рф"),
            None,
            "https://Panel.Example.com/api/webhooks/pay/rivarapay",
            "client7@panel.example.com",
            by_mail("client7@panel.example.com"),
        ),
        (
            None,
            None,
            ip_panel,
            "client7@telegram.org",
            by_mail("client7@telegram.org"),
        ),
        (
            None,
            Some(0),
            PANEL_HOOK,
            "client7@panel.example.com",
            by_mail("client7@panel.example.com"),
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/payment-intents"))
            .and(body_partial_json(json!({
                "customerEmail": buyer,
                "userIdentity": identity.clone()
            })))
            .respond_with(created("150000"))
            .expect(1)
            .mount(&server)
            .await;
        let mut request = invoice(rub(150_000), email);
        request.client.telegram_id = tg;
        request.webhook_url = hook_url.into();
        create(&server, &request)
            .await
            .unwrap_or_else(|e| panic!("{buyer}: {e:?}"));
        let sent = sent_body(&server).await;
        assert_eq!(sent["userIdentity"], identity, "{buyer}");
    }
}

#[tokio::test]
async fn выбранный_способ_уходит_в_allowed_methods() {
    for (code, wire) in [
        ("sbp", Some("SBP")),
        ("card", Some("CARD_RU")),
        ("intl_card", Some("CARD_INTERNATIONAL")),
        ("crypto", Some("CRYPTO")),
        ("page", None),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/payment-intents"))
            .respond_with(created("150000"))
            .expect(1)
            .mount(&server)
            .await;
        let mut request = invoice(rub(150_000), None);
        request.method = Some(code.into());
        let invoice = create(&server, &request).await.unwrap();
        let sent = sent_body(&server).await;
        match wire {
            Some(wire) => assert_eq!(sent["allowedMethods"], json!([wire]), "{code}"),
            None => assert!(sent.get("allowedMethods").is_none(), "{code}"),
        }
        assert_eq!(invoice.payload["method"], json!(wire), "{code}");
    }
    let server = silent_api().await;
    let mut request = invoice(rub(150_000), None);
    request.method = Some("sberpay".into());
    assert_eq!(
        create(&server, &request).await,
        Err(PaymentError::Rejected(
            "этот способ оплаты недоступен".into()
        ))
    );
    assert_eq!(
        create(&server, &invoice(usd(1_500), None)).await,
        Err(PaymentError::UnsupportedCurrency("USD".into()))
    );
}

#[tokio::test]
async fn адрес_возврата_и_описание_ограничены_как_у_rivarapay() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/payment-intents"))
        .respond_with(created("150000"))
        .mount(&server)
        .await;
    let mut request = invoice(rub(150_000), None);
    request.description = "д".repeat(600);
    request.return_url = Some("http://panel.example.com/cabinet".into());
    request.webhook_url = "http://panel.example.com/api/webhooks/pay/rivarapay".into();
    create(&server, &request).await.unwrap();
    let sent = sent_body(&server).await;
    assert_eq!(sent["description"].as_str().unwrap().chars().count(), 500);
    assert!(sent.get("returnUrl").is_none(), "{sent}");
    request.return_url = Some(format!("https://panel.example.com/{}", "a".repeat(520)));
    request.webhook_url = PANEL_HOOK.into();
    create(&server, &request).await.unwrap();
    assert!(sent_body(&server).await.get("returnUrl").is_none());
    request.return_url = None;
    create(&server, &request).await.unwrap();
    assert_eq!(
        sent_body(&server).await["returnUrl"],
        "https://panel.example.com"
    );
}

#[tokio::test]
async fn ответ_на_счёт_проверяется() {
    let cases: [(&str, serde_json::Value, &str); 6] = [
        (
            "amount",
            json!({"amount": "100", "currency": "RUB"}),
            "выставила счёт на",
        ),
        (
            "amount",
            json!({"amount": "150000", "currency": "USD"}),
            "выставила счёт на",
        ),
        ("amount", json!(null), "нет суммы"),
        (
            "checkoutUrl",
            json!("http://pay.rivarapay.io/checkout/x"),
            "не вернула ссылку на оплату",
        ),
        ("id", json!(null), "не вернула номер платежа"),
        (
            "merchantOrderId",
            json!("4b1d9f0e-0000-4000-8000-000000000001"),
            "другого заказа",
        ),
    ];
    for (field, value, part) in cases {
        let mut reply = intent("CREATED", "150000", "RUB");
        reply[field] = value;
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/payment-intents"))
            .respond_with(ResponseTemplate::new(201).set_body_json(reply))
            .mount(&server)
            .await;
        let result = create(&server, &invoice(rub(150_000), None)).await;
        assert!(bad_with(&result, part), "{field}: {result:?}");
    }
}

#[tokio::test]
async fn ошибки_rivarapay_понятны_оператору() {
    let cases = [
        (
            problem_reply(401, "UNAUTHENTICATED", json!({})),
            util::KEYS_REFUSED,
        ),
        (
            problem_reply(403, "FORBIDDEN", json!({})),
            "нет нужного права: выпустите ключ с правами payments:read и payments:write",
        ),
        (
            problem_reply(
                422,
                "AMOUNT_OUT_OF_RANGE",
                json!({"bound": "min", "limit": "10000", "requested": "5000"}),
            ),
            "сумма меньше минимальной для магазина RivaraPay: 100",
        ),
        (
            problem_reply(
                422,
                "AMOUNT_OUT_OF_RANGE",
                json!({"bound": "max", "limit": 10_000_000, "requested": "15000000"}),
            ),
            "сумма больше максимальной для магазина RivaraPay: 100",
        ),
        (
            problem_reply(
                422,
                "AMOUNT_OUT_OF_RANGE",
                json!({"method": "SBP", "bound": "min", "limit": "20000", "requested": "5000"}),
            ),
            "этот способ оплаты RivaraPay принимает от 200",
        ),
        (
            problem_reply(
                422,
                "AMOUNT_OUT_OF_RANGE",
                json!({"bound": "maxDailyCount", "limit": "100", "used": "100"}),
            ),
            "исчерпан дневной лимит числа платежей магазина RivaraPay",
        ),
        (
            problem_reply(422, "MERCHANT_NOT_ACTIVE", json!({})),
            "магазин RivaraPay не активен",
        ),
        (
            problem_reply(422, "PAYMENT_METHOD_UNAVAILABLE", json!({})),
            "не подключён этот способ оплаты",
        ),
        (
            problem_reply(409, "CONFLICT", json!({})),
            "в RivaraPay уже есть счёт с этим номером заказа",
        ),
        (
            problem_reply(409, "IDEMPOTENCY_IN_PROGRESS", json!({})),
            "ещё обрабатывает такой же запрос",
        ),
        (
            problem_reply(
                400,
                "VALIDATION_FAILED",
                json!({"issues": ["amount: must be a positive number"]}),
            ),
            "Request validation failed",
        ),
    ];
    for (reply, part) in cases {
        let server = MockServer::start().await;
        Mock::given(any()).respond_with(reply).mount(&server).await;
        let result = create(&server, &invoice(rub(150_000), None)).await;
        assert!(rejected_with(&result, part), "{part}: {result:?}");
    }
    for (reply, status) in [
        (problem_reply(429, "RATE_LIMITED", json!({})), 429),
        (problem_reply(500, "INTERNAL_ERROR", json!({})), 500),
        (problem_reply(502, "PROVIDER_ERROR", json!({})), 502),
        (
            ResponseTemplate::new(503).set_body_string("Service Unavailable"),
            503,
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(any()).respond_with(reply).mount(&server).await;
        assert_eq!(
            create(&server, &invoice(rub(150_000), None)).await,
            Err(PaymentError::Http { status })
        );
    }
    let result = RivaraPay::with_api_base(closed_api())
        .create_invoice(&settings(), &invoice(rub(150_000), None))
        .await;
    assert!(
        matches!(result, Err(PaymentError::Transport(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn опрос_статуса_rivarapay() {
    for (status, expected, key) in [
        ("SUCCEEDED", ProviderStatus::Paid, "paid"),
        ("FAILED", ProviderStatus::Failed, "failed"),
        ("CANCELED", ProviderStatus::Canceled, "canceled"),
        ("EXPIRED", ProviderStatus::Canceled, "expired"),
        ("CREATED", ProviderStatus::Pending, "created"),
        ("PENDING", ProviderStatus::Pending, "pending"),
        ("PROCESSING", ProviderStatus::Pending, "processing"),
    ] {
        let server = api_with(intent(status, "150000", "RUB")).await;
        let outcome = RivaraPay::with_api_base(server.uri())
            .fetch_status(&settings(), PI)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.status, expected, "{status}");
        assert_eq!(outcome.event_key, format!("{PI}:{key}"));
        assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
        assert_eq!(outcome.provider_txid.as_deref(), Some(PI));
    }
    let server = api_with(intent("REFUNDED", "150000", "RUB")).await;
    let outcome = RivaraPay::with_api_base(server.uri())
        .fetch_status(&settings(), PI)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(
        outcome.notice().map(|n| n.kind),
        Some(NoticeKind::RefundReported)
    );
    let server = intent_api(problem_reply(404, "NOT_FOUND", json!({}))).await;
    assert_eq!(
        RivaraPay::with_api_base(server.uri())
            .fetch_status(&settings(), PI)
            .await,
        Err(PaymentError::Rejected(
            "платёж не найден в RivaraPay".into()
        ))
    );
    let silent = silent_api().await;
    let result = RivaraPay::with_api_base(silent.uri())
        .fetch_status(&settings(), "../pi")
        .await;
    assert!(
        matches!(result, Err(PaymentError::BadPayload(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn отмена_счёта_в_rivarapay() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v1/payment-intents/{PI}/cancel")))
        .and(header("X-API-Key", KEY))
        .and(body_json(json!({"reason": "Счёт отменён в панели"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(intent("CANCELED", "150000", "RUB")))
        .expect(1)
        .mount(&server)
        .await;
    let provider = RivaraPay::with_api_base(server.uri());
    let payload = serde_json::Value::Null;
    provider
        .cancel_invoice(
            &settings(),
            &IssuedInvoice {
                external_id: Some(PI),
                payload: &payload,
            },
        )
        .await
        .unwrap();
    let missing = provider
        .cancel_invoice(
            &settings(),
            &IssuedInvoice {
                external_id: None,
                payload: &payload,
            },
        )
        .await;
    assert!(
        bad_with(&missing, "нет номера платежа RivaraPay"),
        "{missing:?}"
    );
    let refused = MockServer::start().await;
    Mock::given(any())
        .respond_with(problem_reply(409, "INVALID_STATE_TRANSITION", json!({})))
        .mount(&refused)
        .await;
    let result = RivaraPay::with_api_base(refused.uri())
        .cancel_invoice(
            &settings(),
            &IssuedInvoice {
                external_id: Some(PI),
                payload: &payload,
            },
        )
        .await;
    assert!(
        rejected_with(&result, "в текущем статусе платежа"),
        "{result:?}"
    );
}

const REFUND_KEY: Uuid = Uuid::from_u128(0x7c2e_51a0_9d3b_4f6e_8a1c_2b3d_4e5f_6a7b);

fn refund_request(amount: Amount) -> RefundRequest {
    RefundRequest {
        payment_id: PaymentId(41),
        provider_txid: PI.into(),
        amount,
        reason: Some("Возврат по заявке клиента".into()),
        key: REFUND_KEY,
        email: None,
        description: None,
    }
}

async fn refund_with(
    reply: ResponseTemplate,
    request: &RefundRequest,
) -> PaymentResult<RefundOutcome> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v1/payment-intents/{PI}/refunds")))
        .respond_with(reply)
        .mount(&server)
        .await;
    RivaraPay::with_api_base(server.uri())
        .refund(&settings(), request)
        .await
}

fn refund_reply(status: &str) -> ResponseTemplate {
    ResponseTemplate::new(201).set_body_json(json!({
        "id": REFUND, "status": status, "amount": "50000", "currency": "RUB"
    }))
}

#[tokio::test]
async fn возврат_через_rivarapay() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v1/payment-intents/{PI}/refunds")))
        .and(header("X-API-Key", KEY))
        .and(header("Idempotency-Key", REFUND_KEY.to_string().as_str()))
        .and(body_json(
            json!({"amount": 500.00, "reason": "Возврат по заявке клиента"}),
        ))
        .respond_with(refund_reply("PROCESSING"))
        .expect(1)
        .mount(&server)
        .await;
    let outcome = RivaraPay::with_api_base(server.uri())
        .refund(&settings(), &refund_request(rub(50_000)))
        .await
        .unwrap();
    assert_eq!(
        outcome,
        RefundOutcome {
            provider_refund_id: Some(REFUND.into()),
            completed: false,
        }
    );
    let raw = String::from_utf8(server.received_requests().await.unwrap()[0].body.clone()).unwrap();
    assert!(raw.contains("\"amount\":500.00"), "{raw}");
    let done = refund_with(refund_reply("SUCCEEDED"), &refund_request(rub(50_000)))
        .await
        .unwrap();
    assert!(done.completed);
    assert_eq!(done.provider_refund_id.as_deref(), Some(REFUND));
    assert_eq!(
        refund_with(refund_reply("FAILED"), &refund_request(rub(50_000))).await,
        Err(PaymentError::Rejected("RivaraPay отклонила возврат".into()))
    );
    let mut quiet = refund_request(rub(50_000));
    quiet.reason = Some("  ".into());
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_json(json!({"amount": 500.00})))
        .respond_with(refund_reply("PROCESSING"))
        .expect(1)
        .mount(&server)
        .await;
    RivaraPay::with_api_base(server.uri())
        .refund(&settings(), &quiet)
        .await
        .unwrap();
}

#[tokio::test]
async fn отказы_в_возврате_понятны_оператору() {
    let request = refund_request(rub(200_000));
    for (reply, part) in [
        (
            problem_reply(
                422,
                "AMOUNT_OUT_OF_RANGE",
                json!({"remaining": "100000", "requested": "200000"}),
            ),
            "можно вернуть не больше 1",
        ),
        (
            problem_reply(
                422,
                "INSUFFICIENT_BALANCE",
                json!({"currency": "RUB", "available": "1000", "requested": "200000"}),
            ),
            "не хватает денег на возврат: доступно 10",
        ),
        (
            problem_reply(409, "INVALID_STATE_TRANSITION", json!({})),
            "только по оплаченному платежу",
        ),
        (
            problem_reply(404, "NOT_FOUND", json!({})),
            "платёж не найден в RivaraPay",
        ),
        (
            problem_reply(401, "UNAUTHENTICATED", json!({})),
            util::KEYS_REFUSED,
        ),
    ] {
        let result = refund_with(reply, &request).await;
        assert!(rejected_with(&result, part), "{part}: {result:?}");
    }
    let silent = silent_api().await;
    let provider = RivaraPay::with_api_base(silent.uri());
    assert_eq!(
        provider
            .refund(&settings(), &refund_request(usd(500)))
            .await,
        Err(PaymentError::UnsupportedCurrency("USD".into()))
    );
    let mut nameless = refund_request(rub(500));
    nameless.provider_txid = " ".into();
    assert_eq!(
        provider.refund(&settings(), &nameless).await,
        Err(PaymentError::Rejected(
            "у платежа нет номера в RivaraPay".into()
        ))
    );
}

fn listed() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "data": [], "meta": {"nextCursor": null, "hasMore": false, "count": 0}
    }))
}

async fn list_api(reply: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/payment-intents"))
        .and(query_param("limit", "1"))
        .respond_with(reply)
        .mount(&server)
        .await;
    server
}

async fn check_with(
    server: &MockServer,
    config: &ProviderConfig,
    hook_url: Option<&str>,
) -> ConnectionCheck {
    RivaraPay::with_api_base(server.uri())
        .check_connection(
            config,
            &CheckContext {
                webhook_url: hook_url.map(str::to_string),
            },
        )
        .await
}

#[tokio::test]
async fn проверка_подключения_rivarapay() {
    let server = list_api(listed()).await;
    let check = check_with(&server, &settings(), Some(PANEL_HOOK)).await;
    assert_eq!(check.status, CheckStatus::Ok);
    assert_eq!(check.summary, "API-ключ принят RivaraPay");
    assert!(
        check.details.iter().any(|d| d.contains(PANEL_HOOK)
            && d.contains("payment.paid")
            && d.contains("«Секрет вебхука»")),
        "{:?}",
        check.details
    );
    assert!(check.details.iter().any(|d| d.contains("payments:write")));
    assert!(!check.details.iter().any(|d| d.contains("test_")));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests[0]
            .headers
            .get("x-api-key")
            .unwrap()
            .to_str()
            .unwrap(),
        KEY
    );
    let test = config(&[
        ("api_key", json!(TEST_KEY)),
        ("webhook_secret", json!(SECRET)),
    ]);
    let check = check_with(&server, &test, None).await;
    assert_eq!(check.status, CheckStatus::Ok);
    assert_eq!(check.summary, "Тестовый API-ключ принят RivaraPay");
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("панель такие оплаты не засчитывает"))
    );
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("Адрес панели не задан"))
    );
    for (reply, status, part) in [
        (
            problem_reply(401, "UNAUTHENTICATED", json!({})),
            CheckStatus::KeysRejected,
            "RivaraPay не приняла API-ключ",
        ),
        (
            problem_reply(403, "FORBIDDEN", json!({})),
            CheckStatus::SettingsRejected,
            "payments:read",
        ),
        (
            problem_reply(500, "INTERNAL_ERROR", json!({})),
            CheckStatus::Unreachable,
            "HTTP 500",
        ),
        (
            ResponseTemplate::new(200).set_body_json(json!({"ok": true})),
            CheckStatus::Unreachable,
            "нет списка платежей",
        ),
    ] {
        let server = list_api(reply).await;
        let check = check_with(&server, &settings(), Some(PANEL_HOOK)).await;
        assert_eq!(check.status, status, "{part}");
        assert!(check.summary.contains(part), "{}", check.summary);
    }
    let closed = RivaraPay::with_api_base(closed_api())
        .check_connection(&settings(), &CheckContext::default())
        .await;
    assert_eq!(closed.status, CheckStatus::Unreachable);
    let unset = RivaraPay::with_api_base(closed_api())
        .check_connection(&ProviderConfig::default(), &CheckContext::default())
        .await;
    assert_eq!(unset.status, CheckStatus::SettingsRejected);
}

#[tokio::test]
async fn проверка_подключения_замечает_расхождение_часов() {
    let behind = (Utc::now() - Duration::minutes(4))
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    let server = list_api(listed().insert_header("Date", behind.as_str())).await;
    let check = check_with(&server, &settings(), Some(PANEL_HOOK)).await;
    assert_eq!(check.status, CheckStatus::Ok);
    let drift = check
        .details
        .iter()
        .find(|d| d.contains("Часы сервера панели"))
        .unwrap();
    assert!(drift.contains("больше чем на 5 минут"), "{drift}");
    let close = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    let server = list_api(listed().insert_header("Date", close.as_str())).await;
    let check = check_with(&server, &settings(), Some(PANEL_HOOK)).await;
    assert!(
        !check
            .details
            .iter()
            .any(|d| d.contains("Часы сервера панели"))
    );
}

#[test]
fn настройки_и_способы_rivarapay() {
    let provider = RivaraPay::new();
    assert_eq!(provider.id(), "rivarapay");
    assert_eq!(provider.title(), "RivaraPay");
    assert_eq!(provider.currencies(), &[Currency::Rub]);
    assert_eq!(
        provider.api_url(&settings()).as_deref(),
        Some("https://api.rivarapay.io")
    );
    assert!(provider.accepts_http_webhooks());
    assert!(provider.supports_refunds());
    assert!(!provider.supports_refund_polling());
    assert!(!provider.supports_recurring());
    assert!(!provider.verifies_webhooks_by_api());
    assert!(!provider.polls_status());
    assert!(!provider.status_by_order());
    assert!(!provider.needs_email(&settings(), None));
    assert!(!provider.enabled_by_default());
    let schema = provider.settings_schema();
    let keys: Vec<&str> = schema.iter().map(|f| f.key).collect();
    assert_eq!(keys, ["api_key", "webhook_secret"]);
    assert!(schema.iter().all(|f| f.is_secret()));
    let shown = serde_json::to_string(&settings().public_view(&schema)).unwrap();
    assert!(!shown.contains(KEY) && !shown.contains(SECRET), "{shown}");
    assert!(provider.is_configured(&settings()));
    assert!(
        provider
            .validate_settings(&config(&[
                ("api_key", json!(TEST_KEY)),
                ("webhook_secret", json!(SECRET))
            ]))
            .is_ok()
    );
    for (key, secret, part) in [
        (KEY, "", "webhook_secret"),
        ("", SECRET, "api_key"),
        (
            "live_abc def",
            SECRET,
            "API-ключ RivaraPay вставлен с лишними символами",
        ),
        (
            KEY,
            "whsec abc",
            "Секрет вебхука RivaraPay вставлен с лишними символами",
        ),
        (
            "whsec_rv_5Kq9Lm2Xp7Td",
            SECRET,
            "начинается с live_ или test_",
        ),
    ] {
        let broken = config(&[("api_key", json!(key)), ("webhook_secret", json!(secret))]);
        let result = provider.validate_settings(&broken);
        assert!(
            matches!(&result, Err(PaymentError::NotConfigured(text)) if text.contains(part)),
            "{part}: {result:?}"
        );
        assert!(!provider.is_configured(&broken));
    }
    let codes: Vec<&str> = provider
        .methods(Currency::Rub)
        .iter()
        .map(|m| m.code)
        .collect();
    assert_eq!(codes, ["sbp", "card", "intl_card", "crypto", "page"]);
    assert!(provider.methods(Currency::Usd).is_empty());
    let label = provider.client_label(Currency::Rub, &settings());
    assert_eq!(label.title, "Карта или СБП");
    assert_eq!(label.hint, "Способ выбирается на странице оплаты");
    for method in provider.methods(Currency::Rub) {
        assert!(
            crate::english::text(method.title).is_some(),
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
