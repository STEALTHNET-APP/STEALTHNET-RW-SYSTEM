use super::*;
use crate::test_support::*;
use serde_json::{Value, json};
use wiremock::matchers::{any, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "1p-test-key-7Hc2Qw9Lm4";
const ORDER: &str = "8p3brmb19gfg0sg8gcwhws8kgc748s87";
const OTHER_ORDER: &str = "1k2brmb19gfg0sg8gcwhws8kgc748s87";
const PAGE: &str = "https://merchant.1payment.com/xZ5g7F";
const HOOK: &str = "https://panel.example.com/api/webhooks/pay/onepayment";
const PAID_BODY: &str = r#"{"payment_type":"sbp","order_id":"8p3brmb19gfg0sg8gcwhws8kgc748s87","project_id":5678,"status":3,"status_description":"SUCCESS","init_time":"2026-05-05T18:23:11Z","status_time":"2026-05-05T18:23:42Z","merchant_price":50,"init_price":50,"user_price":48.5,"currency":"RUB","user_data":"6a1c0c8e-3f4b-4d2a-9b7e-51c02d3e4f50","account":"sbp","status_code":"0","sign":"SIGN"}"#;
const PAID_SIGN: &str = "fcaf4c6b9717ba3f77a3e6c82d185334";

fn settings() -> ProviderConfig {
    config(&[
        ("partner_id", json!("1234")),
        ("project_id", json!("5678")),
        ("api_key", json!(KEY)),
        ("shop_url", json!("https://shop.example.com")),
    ])
}

fn transaction_body(changes: Value) -> Value {
    let mut body = json!({
        "payment_type": "sbp", "order_id": ORDER, "project_id": 5678, "status": 3,
        "status_description": "SUCCESS", "init_time": "2026-05-05T18:23:11Z",
        "status_time": "2026-05-05T18:23:42Z", "merchant_price": 1500, "init_price": 1500,
        "user_price": 1455.5, "currency": "RUB", "user_data": PAYMENT.to_string(),
        "account": "sbp", "status_code": "0"
    });
    let target = body.as_object_mut().unwrap();
    for (key, value) in changes.as_object().unwrap() {
        target.insert(key.clone(), value.clone());
    }
    body
}

fn without(mut body: Value, keys: &[&str]) -> Value {
    for key in keys {
        body.as_object_mut().unwrap().remove(*key);
    }
    body
}

fn sign_of(body: &Value, key: &str) -> String {
    let pairs: Vec<(&str, String)> = body
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, value)| *name != "sign" && !value.is_null())
        .map(|(name, value)| {
            let text = match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            (name.as_str(), text)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    signature("", &borrowed, key)
}

fn signed(body: Value) -> WebhookRequest {
    let mut body = body;
    body["sign"] = json!(sign_of(&body, KEY));
    hook(&[], body.to_string())
}

fn notice(changes: Value) -> WebhookRequest {
    signed(transaction_body(changes))
}

async fn parse(request: &WebhookRequest) -> PaymentResult<WebhookOutcome> {
    OnePayment::with_api_base(closed_api())
        .parse_webhook(&settings(), request)
        .await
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

async fn answering(route: &str, reply: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(route))
        .and(header("Content-Type", "application/x-www-form-urlencoded"))
        .respond_with(reply)
        .mount(&server)
        .await;
    server
}

async fn status_api(body: Value) -> MockServer {
    answering(
        "/status_payment",
        ResponseTemplate::new(200).set_body_json(body),
    )
    .await
}

fn refusal(code: i64) -> ResponseTemplate {
    ResponseTemplate::new(400).set_body_json(json!({ "error_code": code }))
}

async fn sent_form(server: &MockServer) -> Vec<(String, String)> {
    let requests = server.received_requests().await.unwrap();
    util::form_pairs(&requests.last().unwrap().body).unwrap()
}

fn form_sign_matches(prefix: &str, form: &[(String, String)]) -> bool {
    let pairs: Vec<(&str, &str)> = form
        .iter()
        .filter(|(key, _)| key != "sign")
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    util::field(form, "sign") == Some(signature(prefix, &pairs, KEY).as_str())
}

async fn create(server: &MockServer, request: &InvoiceRequest) -> PaymentResult<Invoice> {
    OnePayment::with_api_base(server.uri())
        .create_invoice(&settings(), request)
        .await
}

async fn poll(server: &MockServer, id: &str) -> PaymentResult<Option<WebhookOutcome>> {
    OnePayment::with_api_base(server.uri())
        .fetch_status(&settings(), id)
        .await
}

fn bad_with(result: &PaymentResult<impl std::fmt::Debug>, part: &str) -> bool {
    matches!(result, Err(PaymentError::BadPayload(text)) if text.contains(part))
}

fn rejected_with(result: &PaymentResult<impl std::fmt::Debug>, part: &str) -> bool {
    matches!(result, Err(PaymentError::Rejected(text)) if text.contains(part))
}

#[test]
fn подпись_1payment_по_контрольным_векторам() {
    let documented = [
        ("user_id", "payer_42"),
        ("amount", "100.00"),
        ("shop_url", "myshop.ru"),
        ("partner_id", "123"),
        ("user_data", "order_777"),
        ("payment_type", "sbp"),
        ("project_id", "456"),
    ];
    assert_eq!(
        signature("init_form", &documented, "secret_key"),
        "bd788a13603a20ecb94b59f2329cb3cb"
    );
    assert_eq!(
        signature(
            "status_payment",
            &[
                ("project_id", "5678"),
                ("partner_id", "1234"),
                ("order_id", ORDER)
            ],
            "secret_key"
        ),
        "3866f216fff50be54f420ae6d51cabf0"
    );
    assert_ne!(
        signature("", &documented, "secret_key"),
        signature("init_form", &documented, "secret_key")
    );
    assert_ne!(
        signature("init_form", &documented, "secret_key"),
        signature("init_form", &documented, "secret_kez")
    );
}

#[tokio::test]
async fn оплаченное_уведомление_засчитывается() {
    let outcome = parse(&hook(&[], PAID_BODY.replace("SIGN", PAID_SIGN)))
        .await
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(5_000)));
    assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(outcome.provider_txid.as_deref(), Some(ORDER));
    assert_eq!(outcome.event_key, format!("{ORDER}:paid"));
    assert_eq!(outcome.reply, WebhookReply::ok());
    assert!(outcome.signal.is_none());
    assert!(outcome.saved_method.is_none());
}

#[tokio::test]
async fn подпись_уведомления_сходится_при_разной_записи_чисел_и_пустых_полей() {
    let upper = PAID_BODY.replace("SIGN", &PAID_SIGN.to_ascii_uppercase());
    let shape = |price: &str, extra: &str, signed_price: &str, signed_extra: &str| {
        let line = format!(
            "currency=RUB&merchant_price={signed_price}&order_id={ORDER}{signed_extra}&project_id=5678&status=3&user_data={PAYMENT}{KEY}"
        );
        let sign = md5::hex(line.as_bytes());
        format!(
            "{{\"currency\":\"RUB\",\"merchant_price\":{price},\"order_id\":\"{ORDER}\"{extra},\"project_id\":5678,\"status\":3,\"user_data\":\"{PAYMENT}\",\"sign\":\"{sign}\"}}"
        )
    };
    let cases = [
        upper,
        shape("50", "", "50", ""),
        shape("50.00", "", "50.00", ""),
        shape("50.0", "", "50", ""),
        shape("50.50", "", "50.5", ""),
        shape("\"50.00\"", "", "50.00", ""),
        shape("50", ",\"payer_name\":null", "50", ""),
        shape("50", ",\"payer_name\":null", "50", "&payer_name="),
        shape("50.0", ",\"payer_name\":null", "50", "&payer_name="),
        shape("50", ",\"payer_name\":\"\"", "50", "&payer_name="),
        shape(
            "50",
            ",\"payer_name\":\"Иван И.\"",
            "50",
            "&payer_name=Иван И.",
        ),
    ];
    for body in cases {
        let outcome = parse(&hook(&[], body.clone()))
            .await
            .unwrap_or_else(|e| panic!("{body}: {e:?}"));
        assert_eq!(outcome.status, ProviderStatus::Paid, "{body}");
        assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    }
}

#[tokio::test]
async fn без_подписи_или_с_чужой_подписью_уведомление_отклоняется() {
    let body = transaction_body(json!({}));
    let good = sign_of(&body, KEY);
    let with_sign = |sign: Value| {
        let mut body = transaction_body(json!({}));
        body["sign"] = sign;
        body.to_string()
    };
    let changed = |key: &str, value: Value| {
        let mut body = transaction_body(json!({}));
        body["sign"] = json!(good);
        body[key] = value;
        body.to_string()
    };
    let mut test = transaction_body(json!({"test": 1}));
    test["sign"] = json!(sign_of(&test, KEY));
    let cleaned = without(test, &["test"]).to_string();
    let duplicated = with_sign(json!(good)).replacen('{', "{\"status\":3,", 1);
    let cases = [
        String::new(),
        "{}".into(),
        "[]".into(),
        "null".into(),
        "\"3\"".into(),
        "status=3&order_id=1".into(),
        body.to_string(),
        with_sign(Value::Null),
        with_sign(json!("")),
        with_sign(json!(good.get(..31))),
        with_sign(json!(format!("{good}0"))),
        with_sign(json!(sign_of(&body, "other-key"))),
        with_sign(json!(signature("init_form", &[], KEY))),
        with_sign(json!(12_345)),
        changed("merchant_price", json!(1)),
        changed("status", json!(4)),
        changed("user_data", json!(CLIENT.to_string())),
        changed("order_id", json!(OTHER_ORDER)),
        changed("extra", json!("1")),
        changed("payer", json!({"name": "x"})),
        cleaned,
        duplicated,
    ];
    for body in cases {
        assert_eq!(
            parse(&hook(&[], body.clone())).await,
            Err(PaymentError::BadSignature),
            "{body}"
        );
    }
    let unset = config(&[("partner_id", json!("1234")), ("project_id", json!("5678"))]);
    let result = OnePayment::with_api_base(closed_api())
        .parse_webhook(&unset, &notice(json!({})))
        .await;
    assert!(
        matches!(result, Err(PaymentError::NotConfigured(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn поля_нельзя_спрятать_в_соседних() {
    let mut test = transaction_body(json!({"test": 1}));
    let sign = sign_of(&test, KEY);
    test = without(test, &["test"]);
    test["status_time"] = json!("2026-05-05T18:23:42Z&test=1");
    test["sign"] = json!(sign);
    assert_eq!(
        sign_of(&test, KEY),
        sign,
        "подпись та же, а поля уже другие"
    );
    assert_eq!(
        parse(&hook(&[], test.to_string())).await,
        Err(PaymentError::BadSignature)
    );
    let mut renamed = transaction_body(json!({"test": 1}));
    let sign = sign_of(&renamed, KEY);
    renamed = without(renamed, &["test", "status_time"]);
    renamed["status_time=2026-05-05T18:23:42Z&test"] = json!("1");
    renamed["sign"] = json!(sign);
    assert_eq!(sign_of(&renamed, KEY), sign);
    assert_eq!(
        parse(&hook(&[], renamed.to_string())).await,
        Err(PaymentError::BadSignature)
    );
    let outcome = parse(&notice(
        json!({"bank_name": "Банк «А & Б» = x", "payer_name": "a&b=c"}),
    ))
    .await
    .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
}

#[tokio::test]
async fn тестовая_оплата_не_засчитывается() {
    for flag in [
        json!(1),
        json!("1"),
        json!(" 1 "),
        json!(true),
        json!(2),
        json!("yes"),
    ] {
        let outcome = parse(&notice(json!({ "test": flag }))).await.unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{flag}");
        assert_eq!(outcome.amount, None, "{flag}");
        assert_eq!(outcome.provider_txid, None, "{flag}");
        assert_eq!(outcome.reply, WebhookReply::ok(), "{flag}");
        assert!(outcome.signal.is_none(), "{flag}");
    }
    for flag in [json!(0), json!("0"), json!(""), json!(false), json!(null)] {
        let outcome = parse(&notice(json!({ "test": flag }))).await.unwrap();
        assert_eq!(outcome.status, ProviderStatus::Paid, "{flag}");
    }
}

#[tokio::test]
async fn оплата_другого_проекта_не_засчитывается() {
    for project in [
        json!(5679),
        json!("5679"),
        json!("shop"),
        json!("56780"),
        json!(0),
    ] {
        let outcome = parse(&notice(json!({ "project_id": project })))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{project}");
        assert_eq!(outcome.payment, None, "{project}");
        assert_eq!(outcome.amount, None, "{project}");
        assert_eq!(outcome.reply, WebhookReply::ok(), "{project}");
    }
    for project in [
        json!(5678),
        json!("5678"),
        json!(" 5678 "),
        json!("05678"),
        json!(null),
    ] {
        let outcome = parse(&notice(json!({ "project_id": project })))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Paid, "{project}");
    }
    let absent = without(transaction_body(json!({})), &["project_id"]);
    assert_eq!(
        parse(&signed(absent)).await.unwrap().status,
        ProviderStatus::Paid
    );
}

#[tokio::test]
async fn валюта_оплаты_сверяется() {
    for code in [
        json!("RUB"),
        json!("rub"),
        json!("643"),
        json!(643),
        json!(null),
        json!(""),
    ] {
        let outcome = parse(&notice(json!({ "currency": code }))).await.unwrap();
        assert_eq!(outcome.amount, Some(rub(150_000)), "{code}");
    }
    let dollars = parse(&notice(json!({ "currency": "USD" }))).await.unwrap();
    assert_eq!(dollars.status, ProviderStatus::Paid);
    assert_eq!(dollars.amount, Some(usd(150_000)));
    for code in [
        json!("KZT"),
        json!("398"),
        json!(840),
        json!("RUR"),
        json!("0"),
    ] {
        let outcome = parse(&notice(json!({ "currency": code }))).await.unwrap();
        assert_eq!(outcome.status, ProviderStatus::Paid, "{code}");
        assert_eq!(
            outcome.amount, None,
            "{code}: без суммы в рублях платёж не зачтётся"
        );
    }
}

#[tokio::test]
async fn сумма_берётся_из_merchant_price() {
    let amount = async |changes: Value| {
        let outcome = parse(&notice(changes.clone()))
            .await
            .unwrap_or_else(|e| panic!("{changes}: {e:?}"));
        assert_eq!(outcome.status, ProviderStatus::Paid, "{changes}");
        outcome.amount
    };
    assert_eq!(
        amount(json!({"merchant_price": 1499.99, "init_price": 1500})).await,
        Some(rub(149_999))
    );
    assert_eq!(
        amount(json!({"merchant_price": "1 500", "init_price": 1500})).await,
        None
    );
    assert_eq!(
        amount(json!({"merchant_price": "1500,50"})).await,
        Some(rub(150_050))
    );
    assert_eq!(
        amount(json!({"merchant_price": 0, "init_price": 1500})).await,
        Some(rub(0))
    );
    for missing in [json!(null), json!("")] {
        assert_eq!(
            amount(json!({"merchant_price": missing, "init_price": 1500})).await,
            Some(rub(150_000))
        );
    }
    for strange in [json!("abc"), json!(-1500), json!(15.005), json!(true)] {
        assert_eq!(
            amount(json!({"merchant_price": strange, "init_price": strange})).await,
            None,
            "{strange}"
        );
    }
    let nothing = without(
        transaction_body(json!({})),
        &["merchant_price", "init_price"],
    );
    assert_eq!(parse(&signed(nothing)).await.unwrap().amount, None);
}

#[tokio::test]
async fn отказ_и_промежуточные_статусы_деньги_не_зачисляют() {
    let declined = parse(&notice(
        json!({"status": 4, "status_description": "FAILURE", "status_code": "11"}),
    ))
    .await
    .unwrap();
    assert_eq!(declined.status, ProviderStatus::Failed);
    assert_eq!(declined.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(declined.provider_txid, None);
    assert_eq!(declined.event_key, format!("{ORDER}:failed"));
    assert_eq!(declined.reply, WebhookReply::ok());
    for status in [
        json!(1),
        json!(2),
        json!("2"),
        json!(0),
        json!(6),
        json!(33),
        json!("SUCCESS"),
    ] {
        let outcome = parse(&notice(json!({ "status": status }))).await.unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{status}");
        assert_eq!(outcome.reply, WebhookReply::ok(), "{status}");
    }
    let text = parse(&notice(json!({ "status": "3" }))).await.unwrap();
    assert_eq!(text.status, ProviderStatus::Paid);
    let absent = without(transaction_body(json!({})), &["status"]);
    let result = parse(&signed(absent)).await;
    assert!(bad_with(&result, "нет статуса"), "{result:?}");
    let unnamed = without(transaction_body(json!({})), &["order_id"]);
    let result = parse(&signed(unnamed)).await;
    assert!(bad_with(&result, "нет order_id"), "{result:?}");
    let result = parse(&notice(json!({"order_id": "../../x"}))).await;
    assert!(bad_with(&result, "недопустимом формате"), "{result:?}");
}

#[tokio::test]
async fn возврат_не_засчитывается_как_оплата_или_отказ() {
    for status in [1, 2, 3, 4, 9] {
        let outcome = parse(&notice(json!({
            "payment_type": "refund", "status": status, "order_id": format!("crf_{ORDER}"),
            "original_order_id": ORDER, "user_data": "refund-1"
        })))
        .await
        .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{status}");
        assert_eq!(
            outcome.payment,
            Some(PaymentRef::ProviderTxid(ORDER.into())),
            "{status}"
        );
        assert!(outcome.signal.is_none(), "{status}");
    }
    let returned = parse(&notice(json!({
        "payment_type": "refund", "status": 5, "order_id": format!("crf_{ORDER}"),
        "original_order_id": ORDER, "user_data": PAYMENT.to_string()
    })))
    .await
    .unwrap();
    assert_eq!(returned.status, ProviderStatus::Pending);
    assert_eq!(returned.amount, None);
    assert_eq!(
        returned.payment,
        Some(PaymentRef::ProviderTxid(ORDER.into()))
    );
    let notice_of = |outcome: &WebhookOutcome| outcome.notice().cloned().unwrap();
    assert_eq!(notice_of(&returned).kind, NoticeKind::RefundReported);
    assert!(
        notice_of(&returned)
            .text
            .starts_with(&format!("1Payment сообщила о возврате по платежу {ORDER}.")),
        "{}",
        notice_of(&returned).text
    );
    let nameless = parse(&notice(json!({
        "payment_type": "REFUND", "status": 5, "order_id": "crf_1", "user_data": "refund-2"
    })))
    .await
    .unwrap();
    assert_eq!(nameless.payment, None);
    assert!(
        notice_of(&nameless)
            .text
            .starts_with("1Payment сообщила о возврате. ")
    );
    let whole = parse(&notice(json!({"status": 5}))).await.unwrap();
    assert_eq!(whole.status, ProviderStatus::Pending);
    assert_eq!(whole.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(notice_of(&whole).kind, NoticeKind::RefundReported);
    let waiting = parse(&notice(json!({"status": 9}))).await.unwrap();
    assert_eq!(waiting.status, ProviderStatus::Pending);
    assert!(waiting.signal.is_none());
    let test = parse(&notice(json!({"status": 5, "test": 1})))
        .await
        .unwrap();
    assert!(test.signal.is_none());
    let foreign = parse(&notice(json!({"status": 5, "project_id": 1})))
        .await
        .unwrap();
    assert!(foreign.signal.is_none());
}

#[tokio::test]
async fn номер_не_нашего_вида_ищется_по_номеру_1payment() {
    for number in ["cmold1x2y3z", "1psub_42_7", "order_777", ""] {
        let outcome = parse(&notice(json!({ "user_data": number })))
            .await
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Paid, "{number}");
        assert_eq!(
            outcome.payment,
            Some(PaymentRef::ProviderTxid(ORDER.into())),
            "{number}"
        );
        assert_eq!(outcome.provider_txid.as_deref(), Some(ORDER), "{number}");
    }
}

#[tokio::test]
async fn у_1payment_один_адрес_уведомлений() {
    let mut request = notice(json!({}));
    request.route_suffix = Some("sbp".into());
    let result = parse(&request).await;
    assert!(bad_with(&result, "один адрес уведомлений"), "{result:?}");
    request.route_suffix = Some(String::new());
    assert!(parse(&request).await.is_ok());
}

#[tokio::test]
async fn счёт_1payment() {
    let server = answering(
        "/init_form",
        ResponseTemplate::new(200).set_body_json(json!({ "url": PAGE })),
    )
    .await;
    let created = create(&server, &invoice(rub(150_000), Some("client@example.com")))
        .await
        .unwrap();
    assert_eq!(created.pay_url, PAGE);
    assert_eq!(created.external_id, None);
    assert_eq!(created.expires_at, None);
    assert_eq!(
        created.payload,
        json!({"user_data": PAYMENT.to_string(), "payment_type": "sbp"})
    );
    let mut form = sent_form(&server).await;
    form.sort();
    let shown: Vec<(&str, &str)> = form
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("amount", "1500.00"),
            ("description", "Стандарт · 3 месяца"),
            (
                "failure_url",
                "https://panel.example.com/cabinet/payment-wait"
            ),
            ("partner_id", "1234"),
            ("payment_type", "sbp"),
            ("project_id", "5678"),
            ("shop_url", "https://shop.example.com"),
            ("sign", "2c98ebb843e4a0f5ec799fabb5d7a9ee"),
            (
                "success_url",
                "https://panel.example.com/cabinet/payment-wait"
            ),
            ("user_data", "6a1c0c8e-3f4b-4d2a-9b7e-51c02d3e4f50"),
            ("user_id", "0b9d77aa-1c2d-4e3f-8a4b-5c6d7e8f9012"),
        ]
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let raw = format!("{} {:?}", requests[0].url, requests[0].headers);
    assert!(!raw.contains(KEY), "{raw}");
    let raw = String::from_utf8_lossy(&requests[0].body).into_owned();
    assert!(!raw.contains(KEY), "{raw}");
    assert!(!raw.contains("client@example.com"), "{raw}");
}

#[tokio::test]
async fn способ_оплаты_уходит_в_payment_type() {
    for (chosen, wire) in [
        (None, "sbp"),
        (Some("sbp"), "sbp"),
        (Some("card"), "card"),
        (Some("sberpay"), "sberpay"),
    ] {
        let server = answering(
            "/init_form",
            ResponseTemplate::new(200).set_body_json(json!({ "url": PAGE })),
        )
        .await;
        let mut request = invoice(rub(9_900), None);
        request.method = chosen.map(str::to_string);
        let created = create(&server, &request).await.unwrap();
        assert_eq!(created.payload["payment_type"], wire);
        let form = sent_form(&server).await;
        assert_eq!(util::field(&form, "payment_type"), Some(wire));
        assert_eq!(util::field(&form, "amount"), Some("99.00"));
        assert!(form_sign_matches("init_form", &form), "{form:?}");
    }
    let server = silent_api().await;
    let mut request = invoice(rub(9_900), None);
    request.method = Some("crypto".into());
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
async fn описание_и_адрес_возврата_счёта() {
    let server = answering(
        "/init_form",
        ResponseTemplate::new(200).set_body_json(json!({ "url": PAGE })),
    )
    .await;
    let mut request = invoice(rub(9_900), None);
    request.description = format!("  Тариф\n«Плюс» & {}", "д".repeat(300));
    request.return_url = Some("http://panel.example.com/cabinet".into());
    create(&server, &request).await.unwrap();
    let form = sent_form(&server).await;
    let description = util::field(&form, "description").unwrap();
    assert!(
        description.starts_with("Тариф «Плюс» & ддд"),
        "{description}"
    );
    assert_eq!(description.chars().count(), 200);
    assert_eq!(util::field(&form, "success_url"), None);
    assert_eq!(util::field(&form, "failure_url"), None);
    assert!(form_sign_matches("init_form", &form), "{form:?}");
    request.description = " \n ".into();
    request.return_url = None;
    create(&server, &request).await.unwrap();
    let form = sent_form(&server).await;
    assert_eq!(util::field(&form, "description"), None);
    assert_eq!(
        util::field(&form, "success_url"),
        Some("https://panel.example.com")
    );
    assert!(form_sign_matches("init_form", &form), "{form:?}");
}

#[tokio::test]
async fn ответ_на_счёт_проверяется() {
    for body in [
        json!({}),
        json!({"url": ""}),
        json!({"url": null}),
        json!({"url": "http://merchant.1payment.com/x"}),
        json!({"url": "javascript:alert(1)"}),
        json!([]),
    ] {
        let server = answering(
            "/init_form",
            ResponseTemplate::new(200).set_body_json(body.clone()),
        )
        .await;
        let result = create(&server, &invoice(rub(9_900), None)).await;
        assert!(
            bad_with(&result, "не вернула ссылку на оплату"),
            "{body}: {result:?}"
        );
    }
    let server = answering(
        "/init_form",
        ResponseTemplate::new(200).set_body_string("<html>"),
    )
    .await;
    let result = create(&server, &invoice(rub(9_900), None)).await;
    assert!(
        matches!(result, Err(PaymentError::Transport(_))),
        "{result:?}"
    );
    let server = answering(
        "/init_form",
        ResponseTemplate::new(200).set_body_json(json!({"error_code": 2})),
    )
    .await;
    let result = create(&server, &invoice(rub(9_900), None)).await;
    assert!(rejected_with(&result, "не приняла подпись"), "{result:?}");
}

#[tokio::test]
async fn ошибки_1payment_понятны_и_не_выдают_ключ() {
    for (code, part) in [
        (1, "общая ошибка 1Payment"),
        (2, "не приняла подпись запроса"),
        (3, "метод API не подключён"),
        (4, "не нашла партнёра"),
        (5, "не нашла проект"),
        (6, "способ оплаты не подключён к проекту"),
        (8, "не приняла номер платежа"),
        (11, "проверьте адрес сайта"),
        (77, "код ошибки 77"),
        (0, "код ошибки 0"),
    ] {
        let server = answering("/init_form", refusal(code)).await;
        let result = create(&server, &invoice(rub(9_900), None)).await;
        assert!(rejected_with(&result, part), "{code}: {result:?}");
    }
    let mut seen = Vec::new();
    for status in [400, 401, 403, 404, 429, 500, 502] {
        let echo = format!("{{\"message\":\"bad sign for {KEY}\",\"api_key\":\"{KEY}\"}}");
        let server = answering(
            "/init_form",
            ResponseTemplate::new(status).set_body_string(echo),
        )
        .await;
        let err = create(&server, &invoice(rub(9_900), None))
            .await
            .unwrap_err();
        match status {
            401 | 403 => assert_eq!(err, PaymentError::Rejected(util::KEYS_REFUSED.into())),
            _ => assert_eq!(err, PaymentError::Http { status }),
        }
        seen.push(err);
    }
    let busy = answering(
        "/init_form",
        ResponseTemplate::new(503).set_body_json(json!({"error_code": 1})),
    )
    .await;
    assert_eq!(
        create(&busy, &invoice(rub(9_900), None)).await,
        Err(PaymentError::Http { status: 503 })
    );
    let offline = OnePayment::with_api_base(closed_api())
        .create_invoice(&settings(), &invoice(rub(9_900), None))
        .await
        .unwrap_err();
    assert!(matches!(offline, PaymentError::Transport(_)), "{offline:?}");
    seen.push(offline);
    for err in seen {
        let shown = format!("{err} {err:?} {}", err.invoice_failure());
        assert!(!shown.contains(KEY), "{shown}");
    }
}

#[tokio::test]
async fn опрос_статуса_по_нашему_номеру() {
    let mut body = transaction_body(json!({}));
    body["redirect_url"] = json!("https://qr.nspk.ru/x?a=1&status=3");
    let server = status_api(body).await;
    let outcome = poll(&server, &PAYMENT.to_string()).await.unwrap().unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(150_000)));
    assert_eq!(outcome.payment, Some(PaymentRef::PublicId(PAYMENT)));
    assert_eq!(outcome.provider_txid.as_deref(), Some(ORDER));
    let mut form = sent_form(&server).await;
    form.sort();
    let shown: Vec<(&str, &str)> = form
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("partner_id", "1234"),
            ("project_id", "5678"),
            ("sign", "b6adf058ab282ebf19e91248a4405b46"),
            ("user_data", "6a1c0c8e-3f4b-4d2a-9b7e-51c02d3e4f50"),
        ]
    );
    let notified = parse(&notice(json!({}))).await.unwrap();
    assert_eq!(
        notified.provider_txid, outcome.provider_txid,
        "уведомление и опрос дают один и тот же номер, поэтому оплата засчитывается один раз"
    );
    assert_eq!(notified.event_key, outcome.event_key);
}

#[tokio::test]
async fn опрос_статуса_по_номеру_1payment() {
    let server = status_api(transaction_body(json!({}))).await;
    let outcome = poll(&server, ORDER).await.unwrap().unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    let form = sent_form(&server).await;
    assert_eq!(util::field(&form, "order_id"), Some(ORDER));
    assert_eq!(util::field(&form, "user_data"), None);
    assert!(form_sign_matches("status_payment", &form), "{form:?}");
    let result = poll(&server, OTHER_ORDER).await;
    assert!(bad_with(&result, "другой платёж"), "{result:?}");
    let missing = answering("/status_payment", refusal(10)).await;
    let result = poll(&missing, ORDER).await;
    assert!(rejected_with(&result, "платёж не найден"), "{result:?}");
    let silent = silent_api().await;
    let result = poll(&silent, "../x").await;
    assert!(bad_with(&result, "недопустимом формате"), "{result:?}");
}

#[tokio::test]
async fn опрос_не_засчитывает_лишнего() {
    let asked = PAYMENT.to_string();
    for (changes, status) in [
        (json!({"status": 1}), ProviderStatus::Pending),
        (json!({"status": 2}), ProviderStatus::Pending),
        (json!({"status": 4}), ProviderStatus::Failed),
        (json!({"status": 5}), ProviderStatus::Pending),
        (json!({"status": 9}), ProviderStatus::Pending),
        (json!({"test": 1}), ProviderStatus::Pending),
        (json!({"project_id": 1}), ProviderStatus::Pending),
        (json!({"payment_type": "refund"}), ProviderStatus::Pending),
    ] {
        let server = status_api(transaction_body(changes.clone())).await;
        let outcome = poll(&server, &asked).await.unwrap().unwrap();
        assert_eq!(outcome.status, status, "{changes}");
    }
    let server = status_api(transaction_body(json!({"merchant_price": 1}))).await;
    let outcome = poll(&server, &asked).await.unwrap().unwrap();
    assert_eq!(outcome.amount, Some(rub(100)));
    let server = status_api(transaction_body(json!({"currency": "KZT"}))).await;
    let outcome = poll(&server, &asked).await.unwrap().unwrap();
    assert_eq!(outcome.amount, None);
    for other in [
        json!(CLIENT.to_string()),
        json!(""),
        json!(null),
        json!("cmold1"),
    ] {
        let server = status_api(transaction_body(json!({ "user_data": other }))).await;
        let result = poll(&server, &asked).await;
        assert!(bad_with(&result, "другой платёж"), "{other}: {result:?}");
    }
    let server = answering("/status_payment", refusal(10)).await;
    let outcome = poll(&server, &asked).await.unwrap().unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert_eq!(outcome.provider_txid, None);
    let server = answering("/status_payment", refusal(2)).await;
    let result = poll(&server, &asked).await;
    assert!(rejected_with(&result, "не приняла подпись"), "{result:?}");
    let server = failing_api(502).await;
    assert_eq!(
        poll(&server, &asked).await,
        Err(PaymentError::Http { status: 502 })
    );
}

#[tokio::test]
async fn повторная_оплата_подтверждается_через_api() {
    let confirm = async |server: &MockServer, outcome: &WebhookOutcome| {
        OnePayment::with_api_base(server.uri())
            .confirm_repeat(&settings(), outcome)
            .await
    };
    let paid = parse(&notice(json!({}))).await.unwrap();
    let same = status_api(transaction_body(json!({}))).await;
    assert_eq!(confirm(&same, &paid).await, Ok(true));
    let form = sent_form(&same).await;
    assert_eq!(util::field(&form, "order_id"), Some(ORDER));
    for changes in [
        json!({"status": 2}),
        json!({"status": 4}),
        json!({"status": 5}),
        json!({"test": 1}),
        json!({"project_id": 1}),
        json!({"user_data": CLIENT.to_string()}),
        json!({"merchant_price": 1}),
        json!({"currency": "KZT"}),
    ] {
        let server = status_api(transaction_body(changes.clone())).await;
        assert_eq!(confirm(&server, &paid).await, Ok(false), "{changes}");
    }
    let missing = answering("/status_payment", refusal(10)).await;
    assert_eq!(confirm(&missing, &paid).await, Ok(false));
    let busy = failing_api(500).await;
    assert_eq!(
        confirm(&busy, &paid).await,
        Err(PaymentError::Http { status: 500 })
    );
    let silent = silent_api().await;
    let unnamed = WebhookOutcome {
        provider_txid: None,
        ..paid.clone()
    };
    assert_eq!(confirm(&silent, &unnamed).await, Ok(false));
    let unpriced = WebhookOutcome {
        amount: None,
        ..paid
    };
    let server = status_api(transaction_body(json!({"currency": "KZT"}))).await;
    assert_eq!(confirm(&server, &unpriced).await, Ok(false));
}

#[tokio::test]
async fn проверка_подключения_1payment() {
    let check = async |server: &MockServer, hook: Option<&str>| {
        OnePayment::with_api_base(server.uri())
            .check_connection(
                &settings(),
                &CheckContext {
                    webhook_url: hook.map(str::to_string),
                },
            )
            .await
    };
    let server = answering("/status_payment", refusal(10)).await;
    let ok = check(&server, Some(HOOK)).await;
    assert_eq!(ok.status, CheckStatus::Ok);
    assert!(
        ok.details.iter().any(|d| d.contains(HOOK)),
        "{:?}",
        ok.details
    );
    let form = sent_form(&server).await;
    assert_eq!(
        util::field(&form, "user_data"),
        Some("00000000-0000-0000-0000-000000000000")
    );
    assert!(form_sign_matches("status_payment", &form), "{form:?}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    let nowhere = check(&server, None).await;
    assert!(
        nowhere
            .details
            .iter()
            .any(|d| d.contains("Адрес панели не задан")),
        "{:?}",
        nowhere.details
    );
    for (reply, status, part) in [
        (refusal(2), CheckStatus::KeysRejected, "проверьте API-ключ"),
        (
            refusal(3),
            CheckStatus::SettingsRejected,
            "не даёт этому проекту проверять статус",
        ),
        (
            refusal(4),
            CheckStatus::SettingsRejected,
            "не нашла партнёра",
        ),
        (refusal(5), CheckStatus::SettingsRejected, "не нашла проект"),
        (refusal(1), CheckStatus::KeysRejected, "общая ошибка"),
        (
            ResponseTemplate::new(403),
            CheckStatus::KeysRejected,
            "HTTP 403",
        ),
        (
            ResponseTemplate::new(502),
            CheckStatus::Unreachable,
            "HTTP 502",
        ),
        (
            ResponseTemplate::new(200).set_body_string("ok"),
            CheckStatus::Unreachable,
            "не так, как описано",
        ),
    ] {
        let server = answering("/status_payment", reply).await;
        let found = check(&server, Some(HOOK)).await;
        assert_eq!(found.status, status, "{part}: {found:?}");
        assert!(found.summary.contains(part), "{part}: {found:?}");
        let shown = serde_json::to_string(&found).unwrap();
        assert!(!shown.contains(KEY), "{shown}");
    }
    let offline = OnePayment::with_api_base(closed_api())
        .check_connection(&settings(), &CheckContext::default())
        .await;
    assert_eq!(offline.status, CheckStatus::Unreachable);
    let blank = OnePayment::new()
        .check_connection(&ProviderConfig::default(), &CheckContext::default())
        .await;
    assert_eq!(blank.status, CheckStatus::SettingsRejected);
}

#[test]
fn настройки_и_способы_1payment() {
    let provider = OnePayment::new();
    assert_eq!(provider.id(), "onepayment");
    assert_eq!(provider.title(), "1Payment");
    assert_eq!(provider.currencies(), &[Currency::Rub]);
    assert_eq!(
        provider.api_url(&settings()).as_deref(),
        Some("https://api.1payment.com")
    );
    assert!(provider.accepts_http_webhooks());
    assert!(provider.polls_by_payment_id());
    assert!(!provider.enabled_by_default());
    assert!(!provider.supports_recurring());
    assert!(!provider.supports_refunds());
    assert!(!provider.supports_refund_polling());
    let codes: Vec<&str> = provider
        .methods(Currency::Rub)
        .iter()
        .map(|m| m.code)
        .collect();
    assert_eq!(codes, ["sbp", "card", "sberpay"]);
    assert!(provider.methods(Currency::Usd).is_empty());
    let label = provider.client_label(Currency::Rub, &settings());
    assert_eq!(label.title, "СБП");
    let schema = provider.settings_schema();
    let fields: Vec<(&str, bool)> = schema.iter().map(|f| (f.key, f.is_secret())).collect();
    assert_eq!(
        fields,
        [
            ("partner_id", false),
            ("project_id", false),
            ("api_key", true),
            ("shop_url", false)
        ]
    );
    let shown = serde_json::to_string(&settings().public_view(&schema)).unwrap();
    assert!(!shown.contains(KEY), "{shown}");
    assert!(shown.contains("\"api_key\":{\"filled\":true}"), "{shown}");

    assert!(provider.is_configured(&settings()));
    assert_eq!(provider.validate_settings(&settings()), Ok(()));
    for site in ["myshop.ru", "https://myshop.ru/vpn", "магазин.рф"] {
        let mut config = settings();
        config.set("shop_url", json!(site));
        assert!(provider.is_configured(&config), "{site}");
    }
    for (key, value, part) in [
        ("partner_id", "", "не заполнены поля"),
        ("project_id", "", "не заполнены поля"),
        ("api_key", "", "не заполнены поля"),
        ("shop_url", "", "не заполнены поля"),
        ("partner_id", "12a", "ID партнёра"),
        ("partner_id", "0", "ID партнёра"),
        ("project_id", "-5", "ID проекта"),
        ("project_id", "1234567890123456789", "ID проекта"),
        ("api_key", "ключ", "лишними символами"),
        ("api_key", "abc def", "лишними символами"),
        ("shop_url", "my shop.ru", "адрес сайта"),
        ("shop_url", "myshop", "адрес сайта"),
    ] {
        let mut config = settings();
        config.set(key, json!(value));
        assert!(!provider.is_configured(&config), "{key}={value}");
        let result = provider.validate_settings(&config);
        assert!(
            matches!(&result, Err(PaymentError::NotConfigured(text)) if text.contains(part)),
            "{key}={value}: {result:?}"
        );
        assert!(!format!("{result:?}").contains(KEY));
    }
}
