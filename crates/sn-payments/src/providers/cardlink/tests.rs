use super::*;
use crate::error::{PaymentError, PaymentResult};
use crate::provider::*;
use crate::test_support::*;
use crate::util;
use serde_json::json;
use sn_domain::ids::PaymentId;
use sn_domain::payment::{AmountCheck, NoticeKind, check_paid_amount};
use uuid::Uuid;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "cardlink-test-token";
const SHOP: &str = "ShopTest1";
const BILL: &str = "BillTest1";
const HOOK: &str = "https://panel.example.com/api/webhooks/pay/cardlink";

fn settings() -> ProviderConfig {
    config(&[("api_token", json!(TOKEN)), ("shop_id", json!(SHOP))])
}

fn bill(status: &str, amount: serde_json::Value, currency: &str) -> serde_json::Value {
    json!({
        "id": BILL, "order_id": PAYMENT.to_string(), "active": true, "status": status,
        "type": "NORMAL", "amount": amount, "currency_in": currency,
        "created_at": "2026-12-22 12:00:00", "ttl": 3600, "success": true
    })
}

async fn answers(body: serde_json::Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/bill/status"))
        .and(query_param("id", BILL))
        .and(header("Authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bill/search"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"success": true, "data": []})),
        )
        .mount(&server)
        .await;
    server
}

async fn api(status: &str, amount: serde_json::Value, currency: &str) -> MockServer {
    answers(bill(status, amount, currency)).await
}

fn postback(status: &str, sum: &str, token: &str) -> WebhookRequest {
    let order = PAYMENT.to_string();
    let sign = signature(&[sum, &order], token);
    hook(
        &[("Content-Type", "application/x-www-form-urlencoded")],
        format!(
            "InvId={order}&OutSum={sum}&Commission=30.55&TrsId={BILL}&Status={status}&CurrencyIn=RUB&AccountType=SBP&BalanceAmount=350.00&BalanceCurrency=RUB&SignatureValue={sign}"
        ),
    )
}

async fn parse(server: &MockServer, request: &WebhookRequest) -> PaymentResult<WebhookOutcome> {
    Cardlink::with_api_base(server.uri())
        .parse_webhook(&settings(), request)
        .await
}

async fn sent(server: &MockServer) -> Vec<(String, String)> {
    let requests = server.received_requests().await.unwrap();
    util::form_pairs(&requests.last().unwrap().body).unwrap()
}

async fn bills_api() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bill/create"))
        .and(header("Authorization", format!("Bearer {TOKEN}").as_str()))
        .and(header("Content-Type", "application/x-www-form-urlencoded"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": "true",
            "link_url": "https://pay.example.com/link/BillTest1",
            "link_page_url": "https://pay.example.com/transfer/BillTest1",
            "bill_id": BILL
        })))
        .mount(&server)
        .await;
    server
}

#[test]
fn подпись_cardlink_по_примеру_из_документации() {
    assert_eq!(
        signature(
            &["380.55", "payment-19238465"],
            "72|oBCB7Z3SmUm1gvkpEdRcSR2q1ERHpG4vD3DNBmuT"
        ),
        "DC32D403CE6BD2E54D4D213278DB286C"
    );
}

#[tokio::test]
async fn счёт_cardlink_в_рублях_и_долларах() {
    let server = bills_api().await;
    let provider = Cardlink::with_api_base(server.uri());
    let mut request = invoice(rub(150_000), Some("client@example.com"));
    request.method = Some("sbp".into());
    let made = provider
        .create_invoice(&settings(), &request)
        .await
        .unwrap();
    assert_eq!(made.pay_url, "https://pay.example.com/transfer/BillTest1");
    assert_eq!(made.external_id.as_deref(), Some(BILL));
    let order = PAYMENT.to_string();
    let fields = sent(&server).await;
    for (key, value) in [
        ("amount", "1500.00"),
        ("shop_id", SHOP),
        ("order_id", order.as_str()),
        ("description", "Стандарт · 3 месяца"),
        ("type", "normal"),
        ("currency_in", "RUB"),
        ("ttl", "3600"),
        ("payment_method", "SBP"),
        ("payer_data[email]", "client@example.com"),
    ] {
        assert_eq!(util::field(&fields, key), Some(value), "{key}");
    }
    assert!(!fields.iter().any(|(key, _)| key.starts_with("items")));

    let mut dollars = invoice(usd(1_999), None);
    provider
        .create_invoice(&settings(), &dollars)
        .await
        .unwrap();
    let fields = sent(&server).await;
    assert_eq!(util::field(&fields, "amount"), Some("19.99"));
    assert_eq!(util::field(&fields, "currency_in"), Some("USD"));
    assert_eq!(util::field(&fields, "payment_method"), None);
    dollars.method = Some("sbp".into());
    assert!(matches!(
        provider.create_invoice(&settings(), &dollars).await,
        Err(PaymentError::Rejected(_))
    ));
}

#[tokio::test]
async fn состав_заказа_уходит_только_с_категорией() {
    let server = bills_api().await;
    let mut with_category = settings();
    with_category.set("items_category", json!("digital/subscription"));
    Cardlink::with_api_base(server.uri())
        .create_invoice(&with_category, &invoice(rub(150_000), None))
        .await
        .unwrap();
    let fields = sent(&server).await;
    let items: Vec<(&str, &str)> = fields
        .iter()
        .filter(|(key, _)| key.starts_with("items"))
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    assert_eq!(
        items,
        [
            ("items[0][name]", "Стандарт · 3 месяца"),
            ("items[0][price]", "1500.00"),
            ("items[0][quantity]", "1"),
            ("items[0][category]", "digital/subscription"),
        ]
    );
}

#[tokio::test]
async fn ошибки_cardlink_понятны_и_без_токена() {
    for (status, message, expected) in [
        (401, "Unauthenticated.", util::KEYS_REFUSED),
        (
            403,
            "api:error.rate-not-found",
            "у Cardlink нет курса для валюты счёта",
        ),
        (
            403,
            "api:error.invalid_amount",
            "Cardlink не приняла сумму счёта",
        ),
        (
            403,
            "api:error.merchant_banned",
            "аккаунт мерчанта заблокирован в Cardlink",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(json!({"success": false, "message": message})),
            )
            .mount(&server)
            .await;
        let failed = Cardlink::with_api_base(server.uri())
            .create_invoice(&settings(), &invoice(rub(150_000), None))
            .await
            .unwrap_err();
        assert_eq!(failed, PaymentError::Rejected(expected.into()));
        assert!(!format!("{failed} {failed:?}").contains(TOKEN));
    }
}

#[tokio::test]
async fn засчитывается_только_подписанная_и_подтверждённая_оплата() {
    let server = api("SUCCESS", json!(1500), "RUB").await;
    let genuine = postback("SUCCESS", "1530.55", TOKEN);
    let first = parse(&server, &genuine).await.unwrap();
    assert_eq!(first.status, ProviderStatus::Paid);
    assert_eq!(first.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(first.provider_txid.as_deref(), Some(BILL));
    assert_eq!(first.amount, Some(rub(150_000)));
    assert_eq!(parse(&server, &genuine).await.unwrap(), first);

    let quiet = MockServer::start().await;
    for forged in [
        postback("SUCCESS", "1500.00", "guessed"),
        hook(
            &[],
            format!("InvId={PAYMENT}&OutSum=1500.00&TrsId={BILL}&Status=SUCCESS"),
        ),
    ] {
        assert_eq!(
            parse(&quiet, &forged).await,
            Err(PaymentError::BadSignature)
        );
    }
    assert!(quiet.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn неуспешные_статусы_cardlink_не_засчитываются() {
    for (status, expected, warned) in [
        ("NEW", ProviderStatus::Pending, false),
        ("PROCESS", ProviderStatus::Pending, false),
        ("UNDERPAID", ProviderStatus::Pending, true),
        ("FAIL", ProviderStatus::Failed, false),
        ("SOMETHING", ProviderStatus::Pending, false),
    ] {
        let server = api(status, json!(1500), "RUB").await;
        let outcome = parse(&server, &postback("SUCCESS", "1500.00", TOKEN))
            .await
            .unwrap();
        assert_eq!(outcome.status, expected, "{status}");
        let notice = outcome.notice();
        assert_eq!(
            notice.map(|n| n.kind),
            warned.then_some(NoticeKind::ManualCredit),
            "{status}"
        );
        if let Some(notice) = notice {
            assert!(notice.text.contains("Cardlink"), "{}", notice.text);
        }
    }
}

#[tokio::test]
async fn чужие_сумма_валюта_и_заказ_cardlink_не_проходят() {
    let hook = postback("SUCCESS", "1500.00", TOKEN);
    let short = api("SUCCESS", json!("1499.99"), "RUB").await;
    assert!(matches!(
        check_paid_amount(rub(150_000), parse(&short, &hook).await.unwrap().amount),
        AmountCheck::Underpaid { .. }
    ));
    let dollars = api("SUCCESS", json!(1500), "USD").await;
    assert!(matches!(
        check_paid_amount(rub(150_000), parse(&dollars, &hook).await.unwrap().amount),
        AmountCheck::CurrencyMismatch { .. }
    ));
    let euros = api("SUCCESS", json!(1500), "EUR").await;
    assert!(matches!(
        parse(&euros, &hook).await,
        Err(PaymentError::BadPayload(_))
    ));
    let mut unnamed = bill("SUCCESS", json!(1500), "RUB");
    unnamed.as_object_mut().unwrap().remove("currency_in");
    assert!(matches!(
        parse(&answers(unnamed).await, &hook).await,
        Err(PaymentError::BadPayload(_))
    ));
    let mut foreign = bill("SUCCESS", json!(1500), "RUB");
    foreign["order_id"] = json!(Uuid::from_u128(7).to_string());
    assert_eq!(
        parse(&answers(foreign).await, &hook).await,
        Err(PaymentError::BadSignature)
    );
}

#[tokio::test]
async fn опрос_счёта_cardlink() {
    let server = api("SUCCESS", json!(19.99), "USD").await;
    let outcome = Cardlink::with_api_base(server.uri())
        .fetch_status(&settings(), BILL)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(usd(1_999)));
}

#[tokio::test]
async fn возврат_cardlink_в_валюте_счёта() {
    let server = api("SUCCESS", json!(19.99), "USD").await;
    for (verb, at, body) in [
        (
            "GET",
            "/bill/payments",
            json!({"success": true, "data": [{"id": "Pay1", "bill_id": BILL, "status": "SUCCESS", "amount": 19.99, "refunded_amount": 0}]}),
        ),
        (
            "GET",
            "/refund/search",
            json!({"success": true, "data": []}),
        ),
        (
            "POST",
            "/refund/partial/create",
            json!({"success": true, "id": "R1", "status": "NEW", "amount": 5, "currency": "USD"}),
        ),
    ] {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/refund/full/create"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"message": "This action is unauthorized."})),
        )
        .mount(&server)
        .await;
    let provider = Cardlink::with_api_base(server.uri());
    let request = |amount| RefundRequest {
        payment_id: PaymentId(41),
        provider_txid: BILL.into(),
        amount,
        reason: None,
        key: Uuid::from_u128(11),
        email: None,
        description: None,
    };
    let part = provider
        .refund(&settings(), &request(usd(500)))
        .await
        .unwrap();
    assert_eq!(part.provider_refund_id.as_deref(), Some("refund:R1"));
    assert!(!part.completed);
    assert_eq!(util::field(&sent(&server).await, "amount"), Some("5.00"));
    let Err(PaymentError::Rejected(reason)) =
        provider.refund(&settings(), &request(usd(1_999))).await
    else {
        panic!("возврат должен быть отклонён");
    };
    assert!(reason.contains("поддержку Cardlink"), "{reason}");
    assert!(matches!(
        provider.refund(&settings(), &request(rub(500))).await,
        Err(PaymentError::Rejected(_))
    ));
}

#[tokio::test]
async fn проверка_подключения_cardlink() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/merchant/balance"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": "true",
            "balances": [{"currency": "RUB", "balance_available": "93988.37000000"}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bill/search"))
        .and(query_param("shop_id", SHOP))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"success": true, "data": []})),
        )
        .mount(&server)
        .await;
    let check = Cardlink::with_api_base(server.uri())
        .check_connection(
            &settings(),
            &CheckContext {
                webhook_url: Some(HOOK.into()),
            },
        )
        .await;
    assert_eq!(check.status, CheckStatus::Ok, "{}", check.summary);
    let shown = format!("{} {}", check.summary, check.details.join(" "));
    assert!(shown.contains(&format!("Result URL {HOOK}")), "{shown}");
    assert!(shown.contains(&format!("{HOOK}/refund")), "{shown}");
    assert!(
        !shown.contains("PayPalych") && !shown.contains(TOKEN),
        "{shown}"
    );
}

#[test]
fn настройки_cardlink() {
    let provider = Cardlink::new();
    assert_eq!(
        provider.api_url(&settings()).as_deref(),
        Some("https://cardlink.link/api/v1")
    );
    assert!(provider.is_configured(&settings()));
    assert!(!provider.supports_recurring());
    let codes = |currency| {
        provider
            .methods(currency)
            .iter()
            .map(|m| m.code)
            .collect::<Vec<_>>()
    };
    assert_eq!(codes(Currency::Rub), ["sbp", "card", "page"]);
    assert!(codes(Currency::Usd).is_empty());
    for currency in Currency::ALL {
        let label = provider.client_label(currency, &settings());
        assert!(crate::english::text(label.title).is_some());
        assert!(crate::english::text(label.hint).is_some());
    }
    let schema = provider.settings_schema();
    let secrets: Vec<&str> = schema
        .iter()
        .filter(|f| f.is_secret())
        .map(|f| f.key)
        .collect();
    assert_eq!(secrets, ["api_token"]);
    for (key, value) in [
        ("api_token", "с пробелом"),
        ("shop_id", "../shop"),
        ("items_category", "цифровые товары"),
    ] {
        let mut broken = settings();
        broken.set(key, json!(value));
        assert!(provider.validate_settings(&broken).is_err(), "{key}");
    }
}
