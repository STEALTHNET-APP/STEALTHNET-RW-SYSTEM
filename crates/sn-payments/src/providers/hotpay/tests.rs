use super::*;
use crate::test_support::*;
use serde_json::json;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEADER: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";
const ITEM_ID: &str = "4f1c2b9e7d3a5c8e0b6f2d4a9c1e7b3f5d8a2c6e9b0f4d7a1c3e5b8f2a6d9c0e";
const OTHER_ITEM: &str = "9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
const TRX: &str = "8Hk3Qm9TzV2bXcR4yN7pLs5wJd1Fg6Ae2Ku9Mn3Pq7Rt";
const LATER_TRX: &str = "3Zp8Lw2Rt6Yu9Io1Pa4Sd7Fg0Hj5Kl2Zx8Cv3Bn6Mq9W";
const USDC_ID: &str = "nep141:17208628f84f5d6ad33f0da3bbbeb27ffcb398eac501a31bd6ad2011e36133a1";
const USDT_ID: &str = "nep141:usdt.tether-token.near";
const HOOK: &str = "https://panel.example.com/api/webhooks/pay/hotpay";

fn jwt(claims: serde_json::Value) -> String {
    format!(
        "{HEADER}.{}.c2lnbmF0dXJl",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

fn token() -> String {
    jwt(json!({ "domain": "panel.example.com", "key_id": 14, "w3_user_id": 7 }))
}

fn settings() -> ProviderConfig {
    config(&[
        ("api_token", json!(token())),
        ("item_id", json!(ITEM_ID)),
        ("token", json!("usdc")),
    ])
}

fn record(memo: &str, status: &str, trx: &str) -> serde_json::Value {
    json!({
        "memo": memo,
        "item_id": ITEM_ID,
        "timestamp": 1_796_239_548,
        "amount": "12500000",
        "amount_float": 12.5,
        "amount_usd": 12.4999,
        "token_id": USDC_ID,
        "sender_id": "client.near",
        "near_trx": trx,
        "status": status
    })
}

fn notice(status: &str, memo: &str, trx: Option<&str>) -> WebhookRequest {
    let mut body = json!({
        "type": "PAYMENT_STATUS_UPDATE",
        "item_id": ITEM_ID,
        "status": status,
        "memo": memo,
        "amount": "125000000",
        "amount_float": 12.5,
        "amount_usd": 12.4999
    });
    if let Some(trx) = trx {
        body["near_trx"] = json!(trx);
    }
    hook(
        &[("Content-Type", "application/json")],
        body.to_string().into_bytes(),
    )
}

async fn api_with(records: Vec<serde_json::Value>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/partners/processed_payments"))
        .and(header("authorization", token().as_str()))
        .and(query_param("memo", PAYMENT.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payments": records,
            "pagination": { "limit": 100, "offset": 0, "count": 1 }
        })))
        .mount(&server)
        .await;
    server
}

fn listing_hits(requests: &[wiremock::Request]) -> usize {
    requests
        .iter()
        .filter(|r| r.url.path() == "/partners/processed_payments")
        .count()
}

fn query_of(url: &str) -> std::collections::HashMap<String, String> {
    reqwest::Url::parse(url)
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

#[tokio::test]
async fn ссылка_на_оплату_hot_pay_без_запросов_к_api() {
    let api = MockServer::start().await;
    let provider = HotPay::with_api_base(api.uri());
    let link = provider
        .create_invoice(&settings(), &invoice(usd(1250), None))
        .await
        .unwrap();
    let url = reqwest::Url::parse(&link.pay_url).unwrap();
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.host_str(), Some("pay.hot-labs.org"));
    assert_eq!(url.path(), "/payment");
    let query = query_of(&link.pay_url);
    assert_eq!(query["item_id"], ITEM_ID);
    assert_eq!(query["amount"], "12.50");
    assert_eq!(query["memo"], PAYMENT.to_string());
    assert_eq!(
        query["redirect_url"],
        "https://panel.example.com/cabinet/payment-wait"
    );
    assert_eq!(query.len(), 4);
    assert_eq!(link.external_id, None);
    assert_eq!(link.expires_at, None);
    assert_eq!(link.payload["token"], "USDC");
    assert_eq!(link.payload["memo"], PAYMENT.to_string());
    assert!(api.received_requests().await.unwrap().is_empty());

    let mut telegram = invoice(usd(500), None);
    telegram.return_url = Some("https://t.me/stealthnet_test_bot".into());
    let link = provider
        .create_invoice(&settings(), &telegram)
        .await
        .unwrap();
    assert_eq!(
        query_of(&link.pay_url)["redirect_url"],
        "https://panel.example.com/"
    );
    assert_eq!(query_of(&link.pay_url)["amount"], "5.00");

    let mut bare = invoice(usd(500), None);
    bare.return_url = None;
    let link = provider.create_invoice(&settings(), &bare).await.unwrap();
    assert_eq!(
        query_of(&link.pay_url)["redirect_url"],
        "https://panel.example.com/"
    );

    let mut plain = invoice(usd(500), None);
    plain.webhook_url = "http://127.0.0.1:18080/api/webhooks/pay/hotpay".into();
    plain.return_url = Some("http://127.0.0.1:18080/cabinet/pay".into());
    let link = provider.create_invoice(&settings(), &plain).await.unwrap();
    assert!(!query_of(&link.pay_url).contains_key("redirect_url"));
}

fn with_rate(rate: &str) -> ProviderConfig {
    config(&[
        ("api_token", json!(token())),
        ("item_id", json!(ITEM_ID)),
        ("token", json!("usdt")),
        ("rub_rate", json!(rate)),
    ])
}

#[tokio::test]
async fn счёт_hot_pay_в_долларах_и_рублях_по_курсу_оператора() {
    let provider = HotPay::with_api_base(closed_api());
    assert!(matches!(
        provider
            .create_invoice(&settings(), &invoice(rub(49_900), None))
            .await,
        Err(PaymentError::NotConfigured(_))
    ));
    let link = provider
        .create_invoice(&with_rate("95,50"), &invoice(rub(49_900), None))
        .await
        .unwrap();
    assert_eq!(query_of(&link.pay_url)["amount"], "5.23");
    assert_eq!(link.payload["cents"], 523);
    assert_eq!(link.payload["rate_minor"], 9550);
    assert_eq!(link.payload["token"], "USDT");
    let even = provider
        .create_invoice(&with_rate("100"), &invoice(rub(50_000), None))
        .await
        .unwrap();
    assert_eq!(query_of(&even.pay_url)["amount"], "5.00");
    let dollars = provider
        .create_invoice(&with_rate("95.50"), &invoice(usd(1250), None))
        .await
        .unwrap();
    assert_eq!(query_of(&dollars.pay_url)["amount"], "12.50");
    assert_eq!(dollars.payload["rate_minor"], serde_json::Value::Null);
    assert_eq!(
        provider
            .create_invoice(
                &settings(),
                &invoice(Amount::new(350, PayCurrency::Xtr), None)
            )
            .await,
        Err(PaymentError::UnsupportedCurrency("XTR".into()))
    );
    let mut method = invoice(usd(1250), None);
    method.method = Some("usdt".into());
    assert!(matches!(
        provider.create_invoice(&settings(), &method).await,
        Err(PaymentError::Rejected(_))
    ));
    assert!(matches!(
        provider
            .create_invoice(&settings(), &invoice(usd(0), None))
            .await,
        Err(PaymentError::Rejected(_))
    ));
    assert!(matches!(
        provider
            .create_invoice(
                &config(&[("item_id", json!(ITEM_ID))]),
                &invoice(usd(1250), None)
            )
            .await,
        Err(PaymentError::NotConfigured(_))
    ));
}

#[test]
fn полученная_сумма_пересчитывается_по_курсу_счёта() {
    let provider = HotPay::with_api_base(closed_api());
    let invoice = json!({ "cents": 523, "rate_minor": 9550, "token": "USDT" });
    let expected = rub(49_900);
    let convert = |reported: Amount| provider.invoice_amount(&invoice, expected, reported);
    assert_eq!(convert(usd(523)), Some(rub(49_900)));
    assert_eq!(convert(usd(600)), Some(rub(57_300)));
    assert_eq!(convert(usd(524)), Some(rub(50_042)));
    assert_eq!(convert(usd(522)), Some(rub(49_851)));
    assert_eq!(convert(usd(1)), Some(rub(95)));
    assert_eq!(convert(usd(0)), Some(rub(0)));
    let tiny = json!({ "cents": 1, "rate_minor": 1_000_000 });
    assert_eq!(
        provider.invoice_amount(&tiny, rub(9_999), usd(0)),
        Some(rub(0))
    );
    assert_eq!(provider.invoice_amount(&invoice, usd(523), usd(523)), None);
    assert_eq!(
        provider.invoice_amount(&invoice, expected, rub(49_900)),
        None
    );
    for broken in [
        json!({ "cents": 523 }),
        json!({ "cents": 523, "rate_minor": null }),
        json!({ "cents": 523, "rate_minor": 0 }),
        json!({ "rate_minor": 9550 }),
        json!({}),
    ] {
        assert_eq!(
            provider.invoice_amount(&broken, expected, usd(523)),
            None,
            "{broken}"
        );
    }
}

#[test]
fn в_рублях_кнопка_только_с_курсом() {
    let provider = HotPay::with_api_base(closed_api());
    assert_eq!(provider.fixed_amounts(&settings(), Currency::Usd), None);
    assert_eq!(
        provider.fixed_amounts(&settings(), Currency::Rub),
        Some(Vec::new())
    );
    assert_eq!(
        provider.fixed_amounts(&with_rate("95.50"), Currency::Rub),
        None
    );
    assert_eq!(
        provider.fixed_amounts(&with_rate("курс"), Currency::Rub),
        Some(Vec::new())
    );
    assert_eq!(provider.currencies(), &[Currency::Usd, Currency::Rub]);
    assert_eq!(keys(&with_rate(" 95,5 ")).unwrap().rate, Some(9550));
    assert_eq!(rate_text(9550), "95,50\u{a0}₽");
    assert_eq!(rate_text(9505), "95,05\u{a0}₽");
    assert_eq!(rate_text(10_000), "100\u{a0}₽");
    assert_eq!(keys(&with_rate("100000")).unwrap().rate, Some(10_000_000));
    for broken in ["0", "-5", "абв", "100000.01", "95.555", "1e2"] {
        assert!(
            matches!(
                provider.validate_settings(&with_rate(broken)),
                Err(PaymentError::NotConfigured(_))
            ),
            "{broken}"
        );
    }
}

#[tokio::test]
async fn успешная_оплата_засчитывается_после_проверки_через_api() {
    let memo = PAYMENT.to_string();
    let api = api_with(vec![record(&memo, "SUCCESS", TRX)]).await;
    let provider = HotPay::with_api_base(api.uri());
    let outcome = provider
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(
        outcome,
        WebhookOutcome {
            event_key: format!("{TRX}:success"),
            payment: Some(PaymentRef::PublicId(PAYMENT)),
            provider_txid: Some(TRX.into()),
            status: ProviderStatus::Paid,
            amount: Some(usd(1250)),
            saved_method: None,
            reply: WebhookReply::ok(),
            signal: None,
        }
    );
    let requests = api.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let auth = requests[0].headers.get("authorization").unwrap();
    assert_eq!(auth.to_str().unwrap(), token());
    assert!(!auth.to_str().unwrap().starts_with("Bearer"));
    let query: std::collections::HashMap<String, String> = requests[0]
        .url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(query["memo"], memo);
    assert_eq!(query["limit"], "100");
}

#[tokio::test]
async fn токен_со_словом_bearer_уходит_в_заголовке_без_него() {
    let memo = PAYMENT.to_string();
    let api = api_with(vec![record(&memo, "SUCCESS", TRX)]).await;
    let provider = HotPay::with_api_base(api.uri());
    let pasted = config(&[
        ("api_token", json!(format!("  Bearer {}  ", token()))),
        ("item_id", json!(ITEM_ID)),
    ]);
    let outcome = provider
        .parse_webhook(&pasted, &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(listing_hits(&api.received_requests().await.unwrap()), 1);
}

#[tokio::test]
async fn сумма_берётся_из_api_с_шестью_знаками_токена() {
    let memo = PAYMENT.to_string();
    let mut small = record(&memo, "SUCCESS", TRX);
    small["amount"] = json!("5000000");
    small["amount_float"] = json!(5.0);
    let api = api_with(vec![small]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(usd(500)));

    let mut odd = record(&memo, "SUCCESS", TRX);
    odd["amount"] = json!(12_345_678);
    odd["amount_float"] = json!(12.345678);
    let api = api_with(vec![odd]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.amount, Some(usd(1234)));

    let mut without_float = record(&memo, "SUCCESS", TRX);
    without_float
        .as_object_mut()
        .unwrap()
        .remove("amount_float");
    let api = api_with(vec![without_float]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.amount, Some(usd(1250)));
}

#[tokio::test]
async fn неверная_или_непонятная_сумма_уходит_на_ручную_проверку() {
    let memo = PAYMENT.to_string();
    let mut tenfold = record(&memo, "SUCCESS", TRX);
    tenfold["amount"] = json!("125000000");
    tenfold["amount_float"] = json!(12.5);
    let api = api_with(vec![tenfold]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Held);
    assert_eq!(outcome.amount, None);
    assert_eq!(outcome.provider_txid.as_deref(), Some(TRX));
    assert_eq!(outcome.event_key, format!("{TRX}:held"));
    let note = outcome.notice().unwrap();
    assert_eq!(note.kind, NoticeKind::ManualCredit);
    assert!(note.text.contains("125 USDC"), "{}", note.text);
    assert!(note.text.contains("12.5"), "{}", note.text);

    for broken in [json!("12.5"), json!("-1"), json!(null), json!("1e7")] {
        let mut garbled = record(&memo, "SUCCESS", TRX);
        garbled["amount"] = broken.clone();
        let api = api_with(vec![garbled]).await;
        let outcome = HotPay::with_api_base(api.uri())
            .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Held, "{broken}");
        assert!(
            outcome
                .notice()
                .unwrap()
                .text
                .contains("минимальных единицах")
        );
    }
}

#[tokio::test]
async fn оплата_в_другом_токене_не_засчитывается_сама() {
    let memo = PAYMENT.to_string();
    let mut tether = record(&memo, "SUCCESS", TRX);
    tether["token_id"] = json!(USDT_ID);
    let api = api_with(vec![tether.clone()]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Held);
    assert!(
        outcome
            .notice()
            .unwrap()
            .text
            .contains("в USDT вместо USDC")
    );

    let usdt = config(&[
        ("api_token", json!(token())),
        ("item_id", json!(ITEM_ID)),
        ("token", json!("usdt")),
    ]);
    let mut short = tether;
    short["token_id"] = json!("USDT.TETHER-TOKEN.NEAR");
    let api = api_with(vec![short]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&usdt, &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(usd(1250)));

    let mut near = record(&memo, "SUCCESS", TRX);
    near["token_id"] = json!("nep141:wrap.near");
    let api = api_with(vec![near]).await;
    let outcome = HotPay::with_api_base(api.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Held);
    assert!(
        outcome
            .notice()
            .unwrap()
            .text
            .contains("токене nep141:wrap.near")
    );
}

#[tokio::test]
async fn чужой_memo_не_засчитывается() {
    let memo = PAYMENT.to_string();
    let other = Uuid::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888).to_string();
    let api = api_with(vec![record(&other, "SUCCESS", TRX)]).await;
    let provider = HotPay::with_api_base(api.uri());
    let refused = provider
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await;
    assert!(
        matches!(&refused, Err(PaymentError::Rejected(text)) if text.contains("нет этого платежа")),
        "{refused:?}"
    );
    assert!(
        provider
            .fetch_status(&settings(), &memo)
            .await
            .unwrap()
            .is_some_and(|o| o.status == ProviderStatus::Pending && o.provider_txid.is_none())
    );

    let quiet = MockServer::start().await;
    let provider = HotPay::with_api_base(quiet.uri());
    for memo in ["order-42", ""] {
        let outcome = provider
            .parse_webhook(&settings(), &notice("SUCCESS", memo, Some(TRX)))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending);
        assert_eq!(outcome.payment, None);
    }
    assert!(quiet.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn чужой_item_id_не_засчитывается() {
    let memo = PAYMENT.to_string();
    let quiet = MockServer::start().await;
    let mut foreign =
        serde_json::from_slice::<serde_json::Value>(&notice("SUCCESS", &memo, Some(TRX)).body)
            .unwrap();
    foreign["item_id"] = json!(OTHER_ITEM);
    let request = hook(&[], foreign.to_string().into_bytes());
    assert!(matches!(
        HotPay::with_api_base(quiet.uri())
            .parse_webhook(&settings(), &request)
            .await,
        Err(PaymentError::BadPayload(_))
    ));
    assert!(quiet.received_requests().await.unwrap().is_empty());

    let mut moved = record(&memo, "SUCCESS", TRX);
    moved["item_id"] = json!(OTHER_ITEM);
    let api = api_with(vec![moved.clone()]).await;
    let provider = HotPay::with_api_base(api.uri());
    assert!(matches!(
        provider
            .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
            .await,
        Err(PaymentError::BadPayload(_))
    ));
    let polled = provider
        .fetch_status(&settings(), &memo)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(polled.status, ProviderStatus::Pending);

    moved.as_object_mut().unwrap().remove("item_id");
    let api = api_with(vec![moved]).await;
    assert!(matches!(
        HotPay::with_api_base(api.uri())
            .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
            .await,
        Err(PaymentError::BadPayload(_))
    ));
}

#[tokio::test]
async fn уведомление_без_платежа_в_api_не_засчитывается() {
    let memo = PAYMENT.to_string();
    let empty = api_with(Vec::new()).await;
    let refused = HotPay::with_api_base(empty.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await;
    assert!(
        matches!(refused, Err(PaymentError::Rejected(_))),
        "{refused:?}"
    );

    let missing = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/partners/processed_payments"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "detail": "Not Found" })))
        .mount(&missing)
        .await;
    let provider = HotPay::with_api_base(missing.uri());
    assert!(matches!(
        provider
            .parse_webhook(&settings(), &notice("SUCCESS", &memo, None))
            .await,
        Err(PaymentError::Rejected(_))
    ));
    let polled = provider
        .fetch_status(&settings(), &memo)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(polled.status, ProviderStatus::Pending);
    assert_eq!(polled.event_key, format!("{memo}:open"));

    let other_trx = api_with(vec![record(&memo, "SUCCESS", LATER_TRX)]).await;
    assert!(matches!(
        HotPay::with_api_base(other_trx.uri())
            .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
            .await,
        Err(PaymentError::Rejected(_))
    ));
    let without_trx = HotPay::with_api_base(other_trx.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, None))
        .await
        .unwrap();
    assert_eq!(without_trx.provider_txid.as_deref(), Some(LATER_TRX));
}

#[tokio::test]
async fn повтор_уведомления_даёт_тот_же_итог() {
    let memo = PAYMENT.to_string();
    let api = api_with(vec![record(&memo, "SUCCESS", TRX)]).await;
    let provider = HotPay::with_api_base(api.uri());
    let first = provider
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    let second = provider
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(first.event_key, format!("{TRX}:success"));
}

#[tokio::test]
async fn возврат_ищет_платёж_по_near_trx() {
    let memo = PAYMENT.to_string();
    let api = api_with(vec![record(&memo, "REFUNDED", TRX)]).await;
    let provider = HotPay::with_api_base(api.uri());
    let outcome = provider
        .parse_webhook(&settings(), &notice("REFUNDED", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(
        outcome,
        WebhookOutcome {
            event_key: format!("{TRX}:refunded"),
            payment: Some(PaymentRef::ProviderTxid(TRX.into())),
            provider_txid: Some(TRX.into()),
            status: ProviderStatus::Refunded,
            amount: None,
            saved_method: None,
            reply: WebhookReply::ok(),
            signal: None,
        }
    );
    let polled = provider
        .fetch_status(&settings(), &memo)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(polled.status, ProviderStatus::Pending);

    let paid = api_with(vec![record(&memo, "SUCCESS", TRX)]).await;
    let outcome = HotPay::with_api_base(paid.uri())
        .parse_webhook(&settings(), &notice("REFUNDED", &memo, Some(TRX)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
}

#[tokio::test]
async fn промежуточные_статусы_и_чужие_события_без_запросов() {
    let memo = PAYMENT.to_string();
    let quiet = MockServer::start().await;
    let provider = HotPay::with_api_base(quiet.uri());
    for status in [
        "PENDING",
        "PROCESSING",
        "FAILED",
        "INCOMPLETE_DEPOSIT",
        "pending_deposit",
    ] {
        let outcome = provider
            .parse_webhook(&settings(), &notice(status, &memo, Some(TRX)))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{status}");
        assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
        assert_eq!(outcome.provider_txid, None);
    }
    let other = hook(
        &[],
        br#"{"type":"MERCHANT_ITEM_UPDATED","item_id":"x"}"#.to_vec(),
    );
    let outcome = provider.parse_webhook(&settings(), &other).await.unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.payment, None);
    assert!(matches!(
        provider
            .parse_webhook(&settings(), &hook(&[], b"not json".to_vec()))
            .await,
        Err(PaymentError::BadPayload(_))
    ));
    let mut routed = notice("SUCCESS", &memo, Some(TRX));
    routed.route_suffix = Some("refund".into());
    assert!(matches!(
        provider.parse_webhook(&settings(), &routed).await,
        Err(PaymentError::BadPayload(_))
    ));
    assert!(quiet.received_requests().await.unwrap().is_empty());

    let processing = api_with(vec![record(&memo, "PROCESSING", TRX)]).await;
    let refused = HotPay::with_api_base(processing.uri())
        .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
        .await;
    assert!(
        matches!(&refused, Err(PaymentError::Rejected(text)) if text.contains("PROCESSING")),
        "{refused:?}"
    );
}

#[tokio::test]
async fn отказ_api_hot_pay() {
    let memo = PAYMENT.to_string();
    let refused = |status: u16, body: serde_json::Value| async move {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/partners/processed_payments"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let provider = HotPay::with_api_base(server.uri());
        (
            provider
                .parse_webhook(
                    &settings(),
                    &notice("SUCCESS", &PAYMENT.to_string(), Some(TRX)),
                )
                .await,
            provider
                .fetch_status(&settings(), &PAYMENT.to_string())
                .await,
        )
    };
    let keys = PaymentError::Rejected(crate::util::KEYS_REFUSED.into());
    for (status, body) in [
        (401, json!({ "detail": "Unauthorized" })),
        (403, json!({ "detail": "Invalid token" })),
        (500, json!({ "detail": "Incorrect data input" })),
    ] {
        let (hook, poll) = refused(status, body).await;
        assert_eq!(hook, Err(keys.clone()), "{status}");
        assert_eq!(poll, Err(keys.clone()), "{status}");
    }
    let (hook, poll) = refused(502, json!({ "detail": "Bad Gateway" })).await;
    assert_eq!(hook, Err(PaymentError::Http { status: 502 }));
    assert_eq!(poll, Err(PaymentError::Http { status: 502 }));
    let (hook, _) = refused(400, json!({ "detail": [{ "msg": "memo is invalid" }] })).await;
    assert_eq!(hook, Err(PaymentError::Rejected("memo is invalid".into())));
    let (hook, _) = refused(200, json!({ "unexpected": true })).await;
    assert!(matches!(hook, Err(PaymentError::BadPayload(_))));

    let closed = HotPay::with_api_base(closed_api());
    assert!(matches!(
        closed
            .parse_webhook(&settings(), &notice("SUCCESS", &memo, Some(TRX)))
            .await,
        Err(PaymentError::Transport(_))
    ));
}

#[tokio::test]
async fn опрос_статуса_hot_pay_по_номеру_заказа() {
    let memo = PAYMENT.to_string();
    let mut later = record(&memo, "SUCCESS", LATER_TRX);
    later["timestamp"] = json!(1_796_239_900);
    let mut foreign = record(&memo, "SUCCESS", "Foreign1trx");
    foreign["item_id"] = json!(OTHER_ITEM);
    foreign["timestamp"] = json!(1_796_239_000);
    let failed = record(&memo, "FAILED", "Failed1trx");
    let api = api_with(vec![later, failed, foreign, record(&memo, "SUCCESS", TRX)]).await;
    let provider = HotPay::with_api_base(api.uri());
    let outcome = provider
        .fetch_status(&settings(), &memo)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.provider_txid.as_deref(), Some(TRX));
    assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(outcome.amount, Some(usd(1250)));
    assert_eq!(
        provider.fetch_status(&settings(), "не номер").await,
        Ok(None)
    );
    assert!(provider.polls_by_payment_id());
    assert!(provider.status_by_order());
    assert!(provider.verifies_webhooks_by_api());
    assert!(provider.accepts_http_webhooks());
    assert!(!provider.supports_refunds());
    assert_eq!(provider.api_url(&settings()), Some(api.uri()));
}

fn context() -> CheckContext {
    CheckContext {
        webhook_url: Some(HOOK.into()),
    }
}

fn item(overrides: serde_json::Value) -> serde_json::Value {
    let mut base = json!({
        "item_id": ITEM_ID,
        "merchant_id": "shop.near",
        "header": "VPN",
        "token": USDC_ID,
        "amount": null,
        "redirect_url": "panel.example.com",
        "webhook_url": HOOK,
        "memo": "vpn"
    });
    for (key, value) in overrides.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

async fn check_api(listing: ResponseTemplate, item: Option<ResponseTemplate>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/partners/processed_payments"))
        .and(query_param("limit", "1"))
        .respond_with(listing)
        .mount(&server)
        .await;
    if let Some(item) = item {
        Mock::given(method("GET"))
            .and(path("/partners/merchant_item"))
            .and(query_param("item_id", ITEM_ID))
            .respond_with(item)
            .mount(&server)
            .await;
    }
    server
}

fn listed() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(
        json!({ "payments": [], "pagination": { "limit": 1, "offset": 0, "count": 0 } }),
    )
}

#[tokio::test]
async fn проверка_подключения_hot_pay_сверяет_токен_и_ссылку() {
    let server = check_api(
        listed(),
        Some(ResponseTemplate::new(200).set_body_json(item(json!({})))),
    )
    .await;
    let check = HotPay::with_api_base(server.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    assert_eq!(check.summary, "Токен принят HOT Pay");
    assert!(
        check
            .details
            .iter()
            .any(|d| d.starts_with("Курс рубля не задан")),
        "{check:?}"
    );
    assert!(
        check.details.iter().any(|d| d == "Ссылка принимает USDC"),
        "{check:?}"
    );
    assert_eq!(check.hooks.len(), 1);
    assert_eq!(check.hooks[0].state, HookState::Same);
    let requests = server.received_requests().await.unwrap();
    let listing = requests
        .iter()
        .find(|r| r.url.path() == "/partners/processed_payments")
        .unwrap();
    assert_eq!(
        listing
            .headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        token()
    );
    let item_request = requests
        .iter()
        .find(|r| r.url.path() == "/partners/merchant_item")
        .unwrap();
    assert!(item_request.headers.get("authorization").is_none());
    assert!(!serde_json::to_string(&check).unwrap().contains(&token()));

    let missing = check_api(
        ResponseTemplate::new(404).set_body_json(json!({ "detail": "Not Found" })),
        Some(ResponseTemplate::new(200).set_body_json(item(
            json!({ "redirect_url": "www.Panel.Example.com", "webhook_url": "" }),
        ))),
    )
    .await;
    let check = HotPay::with_api_base(missing.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    assert_eq!(check.hooks[0].state, HookState::Off);
}

#[tokio::test]
async fn проверка_подключения_hot_pay_с_неверным_токеном() {
    for (status, body) in [
        (403, json!({ "detail": "Invalid token" })),
        (401, json!({ "detail": "Unauthorized" })),
        (500, json!({ "detail": "Incorrect data input" })),
    ] {
        let server = check_api(ResponseTemplate::new(status).set_body_json(body), None).await;
        let check = HotPay::with_api_base(server.uri())
            .check_connection(&settings(), &context())
            .await;
        assert_eq!(
            check.status,
            CheckStatus::KeysRejected,
            "{status}: {check:?}"
        );
        assert_eq!(check.summary, "HOT Pay не принял токен");
        assert!(
            check
                .details
                .iter()
                .any(|d| d.contains("HOT Pay Partner API JWT"))
        );
        assert!(!serde_json::to_string(&check).unwrap().contains(&token()));
    }

    let server = check_api(
        ResponseTemplate::new(500).set_body_json(json!({ "detail": "Incorrect data input" })),
        None,
    )
    .await;
    let opaque = config(&[
        ("api_token", json!("hot_live_8a7b6c5d4e3f")),
        ("item_id", json!(ITEM_ID)),
    ]);
    let check = HotPay::with_api_base(server.uri())
        .check_connection(&opaque, &context())
        .await;
    assert_eq!(check.status, CheckStatus::KeysRejected);
    assert!(
        check.details.iter().any(|d| d.contains("не похож на JWT")),
        "{check:?}"
    );
    assert!(
        !serde_json::to_string(&check)
            .unwrap()
            .contains("hot_live_8a7b6c5d4e3f")
    );

    let stale = jwt(json!({ "key_id": 14, "exp": 1_700_000_000 }));
    let server = check_api(
        ResponseTemplate::new(403).set_body_json(json!({ "detail": "Invalid token" })),
        None,
    )
    .await;
    let expired = config(&[("api_token", json!(stale)), ("item_id", json!(ITEM_ID))]);
    let check = HotPay::with_api_base(server.uri())
        .check_connection(&expired, &context())
        .await;
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("Срок токена истёк 14.11.2023")),
        "{check:?}"
    );

    let busy = check_api(ResponseTemplate::new(429), None).await;
    let check = HotPay::with_api_base(busy.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::Unreachable);
    let down = check_api(ResponseTemplate::new(502), None).await;
    let check = HotPay::with_api_base(down.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::Unreachable);
    let check = HotPay::with_api_base(closed_api())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::Unreachable);
}

#[tokio::test]
async fn проверка_подключения_hot_pay_находит_ошибки_ссылки() {
    let server = check_api(
        listed(),
        Some(ResponseTemplate::new(200).set_body_json(item(json!({
            "token": USDT_ID,
            "amount": 10,
            "redirect_url": "https://shop.example.org/thanks",
            "webhook_url": "https://old.example.org/hook?key=1"
        })))),
    )
    .await;
    let check = HotPay::with_api_base(server.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::SettingsRejected, "{check:?}");
    assert!(check.details[0].contains("в USDT"), "{check:?}");
    assert!(check.details[1].contains("цена 10"), "{check:?}");
    assert!(check.details[2].contains("shop.example.org"), "{check:?}");
    assert!(check.details[2].contains("panel.example.com"), "{check:?}");
    assert_eq!(check.hooks[0].state, HookState::Other);
    assert_eq!(
        check.hooks[0].address.as_deref(),
        Some("https://old.example.org/hook")
    );

    let gone = check_api(
        listed(),
        Some(ResponseTemplate::new(404).set_body_json(json!({ "detail": "Item not found" }))),
    )
    .await;
    let check = HotPay::with_api_base(gone.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::SettingsRejected);
    assert_eq!(check.summary, "В HOT Pay нет платёжной ссылки с таким ID");

    let silent = check_api(
        listed(),
        Some(ResponseTemplate::new(200).set_body_json(json!({
            "item_id": ITEM_ID,
            "token_id": USDC_ID,
            "price": "0.00"
        }))),
    )
    .await;
    let check = HotPay::with_api_base(silent.uri())
        .check_connection(&settings(), &context())
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    assert!(check.hooks.is_empty());
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("Redirect Domain у ссылки не задан"))
    );
    assert!(check.details.iter().any(|d| d.contains(HOOK)));

    let broken = check_api(listed(), Some(ResponseTemplate::new(502))).await;
    let rated = config(&[
        ("api_token", json!(token())),
        ("item_id", json!(ITEM_ID)),
        ("rub_rate", json!("95.5")),
    ]);
    let check = HotPay::with_api_base(broken.uri())
        .check_connection(&rated, &CheckContext::default())
        .await;
    assert!(
        check
            .details
            .iter()
            .any(|d| d.starts_with("Курс для счетов в рублях: 1 USDC = 95,50\u{a0}₽.")),
        "{check:?}"
    );
    assert_eq!(check.status, CheckStatus::Ok, "{check:?}");
    assert!(check.details.iter().any(|d| d.contains("не прочитаны")));
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("Адрес панели не задан"))
    );

    let fresh = jwt(json!({ "key_id": 14, "exp": 4_102_444_800_i64 }));
    let valid = config(&[("api_token", json!(fresh)), ("item_id", json!(ITEM_ID))]);
    let ok = check_api(
        listed(),
        Some(ResponseTemplate::new(200).set_body_json(item(json!({})))),
    )
    .await;
    let check = HotPay::with_api_base(ok.uri())
        .check_connection(&valid, &context())
        .await;
    assert!(
        check
            .details
            .iter()
            .any(|d| d.contains("Токен действует до 01.01.2100")),
        "{check:?}"
    );
}

#[test]
fn настройки_hot_pay() {
    let provider = HotPay::with_api_base(closed_api());
    assert!(provider.is_configured(&settings()));
    let without_coin = config(&[("api_token", json!(token())), ("item_id", json!(ITEM_ID))]);
    assert!(provider.is_configured(&without_coin));
    assert_eq!(keys(&without_coin).unwrap().coin.symbol, "USDC");
    for broken in [
        config(&[("item_id", json!(ITEM_ID))]),
        config(&[("api_token", json!(token()))]),
        config(&[("api_token", json!("eyJ a.b")), ("item_id", json!(ITEM_ID))]),
        config(&[
            ("api_token", json!("eyJabc\ndef")),
            ("item_id", json!(ITEM_ID)),
        ]),
        config(&[
            ("api_token", json!(token())),
            ("item_id", json!("../items")),
        ]),
        config(&[
            ("api_token", json!(token())),
            ("item_id", json!(ITEM_ID)),
            ("token", json!("near")),
        ]),
    ] {
        assert!(!provider.is_configured(&broken), "{broken:?}");
        assert!(matches!(
            provider.validate_settings(&broken),
            Err(PaymentError::NotConfigured(_))
        ));
    }
    let schema = provider.settings_schema();
    assert!(schema.iter().any(|f| f.key == "api_token" && f.is_secret()));
    let coin = schema.iter().find(|f| f.key == "token").unwrap();
    assert_eq!(coin.default, Some("usdc"));
    let label = provider.client_label(Currency::Usd, &settings());
    assert!(crate::english::text(label.title).is_some());
    assert!(crate::english::text(label.hint).is_some());
}

#[test]
fn суммы_токена_без_плавающей_точки() {
    let usdc = &COINS[0];
    assert_eq!(decimal_units("12.5", 6), Some(12_500_000));
    assert_eq!(decimal_units("12.3456789", 6), Some(12_345_678));
    assert_eq!(decimal_units("0", 6), Some(0));
    assert_eq!(decimal_units("12.", 6), Some(12_000_000));
    for broken in ["", ".5", "-1", "1e7", "12,5", "1.2.3"] {
        assert_eq!(decimal_units(broken, 6), None, "{broken}");
    }
    assert_eq!(token_units(12_500_000, usdc), "12.5");
    assert_eq!(token_units(125_000_000, usdc), "125");
    assert_eq!(token_units(1, usdc), "0.000001");
    assert_eq!(received(12_509_999, usdc), Some(usd(1250)));
    assert_eq!(received(u128::MAX, usdc), None);
    let parsed =
        Json::parse(br#"{"amount":"12500000","amount_float":12.499999999999998}"#).unwrap();
    assert!(float_agrees(&parsed, 12_500_000, usdc));
    assert!(!float_agrees(&parsed, 125_000_000, usdc));
    assert!(usdc.matches("17208628F84F5D6AD33F0DA3BBBEB27FFCB398EAC501A31BD6AD2011E36133A1"));
    assert!(!usdc.matches(USDT_ID));
    assert!(usdc.matches(" usdc "));
    assert!(!usdc.matches("USDT"));
    assert_eq!(
        domain_only("https://www.Panel.example.com:8443/x?y"),
        "panel.example.com"
    );
    assert_eq!(without_bearer(" bearer abc "), "abc");
    assert_eq!(without_bearer("eyJabc"), "eyJabc");
}
