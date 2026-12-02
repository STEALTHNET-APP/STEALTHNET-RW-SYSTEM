use super::*;
use sn_domain::order::OrderStatus;
use sn_domain::payment::PaymentStatus;
use sn_payments::providers::{Balance, HotPay};
use sn_services::inbox::PollResult;
use sn_store::{InboxOutcome, SessionChannel};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJkb21haW4iOiJwYW5lbC5leGFtcGxlLmNvbSIsImtleV9pZCI6MTR9.c2lnbmF0dXJl";
const ITEM_ID: &str = "4f1c2b9e7d3a5c8e0b6f2d4a9c1e7b3f5d8a2c6e9b0f4d7a1c3e5b8f2a6d9c0e";
const OTHER_ITEM: &str = "9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
const USDC_ID: &str = "nep141:17208628f84f5d6ad33f0da3bbbeb27ffcb398eac501a31bd6ad2011e36133a1";
const TRX: &str = "8Hk3Qm9TzV2bXcR4yN7pLs5wJd1Fg6Ae2Ku9Mn3Pq7Rt";
const SHORT_TRX: &str = "5Vb2Nm8Qw4Er7Ty1Ui3Op6As9Df2Gh5Jk8Lz1Xc4Vb7N";
const POLL_TRX: &str = "2Qw5Er8Ty1Ui4Op7As0Df3Gh6Jk9Lz2Xc5Vb8Nm1Qw4E";

async fn hotpay_http(api: &MockServer) -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(HotPay::with_api_base(api.uri())),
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

async fn connect(h: &Http) -> String {
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({ "currency": "USD" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/hotpay",
            &owner,
            json!({"enabled": true, "config": {"api_token": TOKEN, "item_id": ITEM_ID, "token": "usdc"}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = h.get("/api/admin/payments/providers", &owner).await;
    assert!(!list.to_string().contains(TOKEN));
    owner
}

fn record(memo: Uuid, status: &str, trx: &str, units: u64) -> Value {
    json!({
        "memo": memo.to_string(),
        "item_id": ITEM_ID,
        "timestamp": 1_796_239_548,
        "amount": units.to_string(),
        "amount_float": units as f64 / 1_000_000.0,
        "amount_usd": units as f64 / 1_000_000.0,
        "token_id": USDC_ID,
        "sender_id": "client.near",
        "near_trx": trx,
        "status": status
    })
}

async fn answer(api: &MockServer, memo: Uuid, records: Vec<Value>, priority: u8) {
    Mock::given(method("GET"))
        .and(path("/partners/processed_payments"))
        .and(header("authorization", TOKEN))
        .and(query_param("memo", memo.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payments": records,
            "pagination": { "limit": 100, "offset": 0, "count": 1 }
        })))
        .with_priority(priority)
        .mount(api)
        .await;
}

fn event(status: &str, memo: Uuid, trx: &str, item: &str, usd: f64) -> String {
    json!({
        "type": "PAYMENT_STATUS_UPDATE",
        "item_id": item,
        "status": status,
        "memo": memo.to_string(),
        "amount": "1",
        "amount_float": 999.0,
        "amount_usd": usd,
        "near_trx": trx
    })
    .to_string()
}

async fn notify(h: &Http, raw: &str) -> StatusCode {
    router(h.state.clone())
        .oneshot(
            Request::post("/api/webhooks/pay/hotpay")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(raw.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

async fn top_up(h: &Http, token: &str, amount: &str) -> Uuid {
    let (status, body) = h
        .write(
            Method::POST,
            "/api/client/topup",
            token,
            json!({"amount": amount, "provider": "hotpay"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["payment_id"].as_str().unwrap().parse().unwrap()
}

async fn balance(h: &Http, token: &str) -> i64 {
    let (status, options) = h.get("/api/client/topup", token).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    options["balance"]["minor"].as_i64().unwrap()
}

async fn payment(h: &Http, public: Uuid) -> sn_domain::payment::Payment {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.payments().by_public_id(public).await.unwrap()
}

#[tokio::test]
async fn hot_pay_пополнение_повтор_чужие_данные_и_возврат() {
    let api = MockServer::start().await;
    let Some(h) = hotpay_http(&api).await else {
        return;
    };
    connect(&h).await;
    let client = h.client(5_093_118_845).await;
    let token = h.client_token(client).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(
        options["methods"],
        json!([{"provider": "hotpay", "method": null, "title": "Криптовалюта", "hint": "USDT и другие монеты"}])
    );

    let first = top_up(&h, &token, "12.50").await;
    let opened = payment(&h, first).await;
    let link = opened.pay_url.clone().unwrap();
    assert!(
        link.starts_with(&format!(
            "https://pay.hot-labs.org/payment?item_id={ITEM_ID}&amount=12.50&memo={first}"
        )),
        "{link}"
    );
    assert_eq!(opened.provider_txid, None);
    assert!(api.received_requests().await.unwrap().is_empty());

    let paid = event("SUCCESS", first, TRX, ITEM_ID, 12.4999);
    assert_eq!(notify(&h, &paid).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(balance(&h, &token).await, 0);

    answer(
        &api,
        first,
        vec![record(first, "SUCCESS", TRX, 12_500_000)],
        5,
    )
    .await;
    assert_eq!(notify(&h, &paid).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 1250);
    assert_eq!(notify(&h, &paid).await, StatusCode::OK);
    let reworded = event("SUCCESS", first, TRX, ITEM_ID, 12.5);
    assert_eq!(notify(&h, &reworded).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 1250);
    let settled = payment(&h, first).await;
    assert_eq!(settled.status, PaymentStatus::Paid);
    assert_eq!(settled.provider_txid.as_deref(), Some(TRX));

    let foreign = event("SUCCESS", first, TRX, OTHER_ITEM, 12.5);
    assert_eq!(notify(&h, &foreign).await, StatusCode::BAD_REQUEST);

    let second = top_up(&h, &token, "20.00").await;
    answer(
        &api,
        second,
        vec![record(second, "SUCCESS", SHORT_TRX, 5_000_000)],
        5,
    )
    .await;
    assert_eq!(
        notify(&h, &event("SUCCESS", second, SHORT_TRX, ITEM_ID, 20.0)).await,
        StatusCode::OK
    );
    assert_eq!(balance(&h, &token).await, 1250);
    assert_eq!(payment(&h, second).await.status, PaymentStatus::Pending);

    let third = top_up(&h, &token, "12.50").await;
    answer(
        &api,
        third,
        vec![record(third, "SUCCESS", TRX, 12_500_000)],
        5,
    )
    .await;
    assert_eq!(
        notify(&h, &event("SUCCESS", third, TRX, ITEM_ID, 12.5)).await,
        StatusCode::OK
    );
    assert_eq!(balance(&h, &token).await, 1250);
    let third_payment = payment(&h, third).await;
    assert_eq!(third_payment.status, PaymentStatus::Pending);
    assert_eq!(third_payment.provider_txid, None);

    answer(
        &api,
        first,
        vec![record(first, "REFUNDED", TRX, 12_500_000)],
        1,
    )
    .await;
    let refunded = event("REFUNDED", first, TRX, ITEM_ID, 12.5);
    assert_eq!(notify(&h, &refunded).await, StatusCode::OK);
    assert_eq!(notify(&h, &refunded).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 0);
    let mut conn = h.services().store().conn().await.unwrap();
    let reversed = conn.payments().by_public_id(first).await.unwrap();
    assert_eq!(reversed.status, PaymentStatus::Refunded);
    let refunds = conn.refunds().for_payment(reversed.id).await.unwrap();
    assert_eq!(refunds.len(), 1);
    assert_eq!(refunds[0].amount.minor, 1250);

    let journal: Vec<InboxOutcome> = conn
        .webhooks()
        .recent(20)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .map(|entry| entry.outcome)
        .collect();
    assert_eq!(
        journal,
        vec![
            InboxOutcome::Error,
            InboxOutcome::Accepted,
            InboxOutcome::Duplicate,
            InboxOutcome::RejectedPayload,
            InboxOutcome::AmountMismatch,
            InboxOutcome::RejectedBusiness,
            InboxOutcome::Accepted,
        ]
    );
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn hot_pay_оплата_тарифа_засчитывается_опросом_без_уведомления() {
    let api = MockServer::start().await;
    let Some(h) = hotpay_http(&api).await else {
        return;
    };
    let owner = connect(&h).await;
    h.services().set_remna(Some(h.remna.clone()));
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    let tariff = h.tariff().await;
    let client = h.client(5_093_118_846).await;
    let token = h.client_token(client).await;
    let cart = json!({
        "tariff_id": tariff.id.0,
        "period_id": tariff.periods[0].id.0,
        "extra_devices": 0
    });
    let (status, checkout) = h
        .write(
            Method::POST,
            "/api/client/checkout",
            &token,
            json!({"cart": cart, "provider": "hotpay", "return_url": "https://panel.example.com/cabinet/pay"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{checkout}");
    let public: Uuid = checkout["payment_id"].as_str().unwrap().parse().unwrap();
    let opened = payment(&h, public).await;
    let link = wiremock::http::Url::parse(opened.pay_url.as_deref().unwrap()).unwrap();
    let query: std::collections::HashMap<String, String> = link
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(query["amount"], "6.99");
    assert_eq!(query["memo"], public.to_string());
    assert_eq!(
        query["redirect_url"],
        "https://panel.example.com/cabinet/pay"
    );

    assert_eq!(
        h.services().inbox().poll_payment(opened.id).await.unwrap(),
        PollResult::Pending
    );
    answer(
        &api,
        public,
        vec![
            record(public, "FAILED", SHORT_TRX, 6_990_000),
            record(public, "SUCCESS", POLL_TRX, 6_990_000),
        ],
        5,
    )
    .await;
    assert_eq!(
        h.services().inbox().poll_payment(opened.id).await.unwrap(),
        PollResult::Settled
    );
    assert_eq!(
        h.services().inbox().poll_payment(opened.id).await.unwrap(),
        PollResult::Settled
    );
    let paid = payment(&h, public).await;
    assert_eq!(paid.status, PaymentStatus::Paid);
    assert_eq!(paid.provider_txid.as_deref(), Some(POLL_TRX));
    let order = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.orders().get(paid.order_id).await.unwrap()
    };
    assert_eq!(order.status, OrderStatus::Paid);
    h.services().fulfillment().run(order.id).await.unwrap();
    let (_, card) = h
        .get(&format!("/api/admin/clients/{}", client.0), &owner)
        .await;
    assert_eq!(card["subscriptions"].as_array().unwrap().len(), 1, "{card}");
    assert_eq!(balance(&h, &token).await, 0);

    let mini = h
        .services()
        .auth()
        .client_session_for(client, SessionChannel::Miniapp, &Default::default(), false)
        .await
        .unwrap()
        .token;
    let (_, options) = h.get("/api/client/topup", &mini).await;
    assert!(
        options["methods"].to_string().contains("hotpay"),
        "{options}"
    );
    let from_mini = top_up(&h, &mini, "3.00").await;
    let link = payment(&h, from_mini).await.pay_url.unwrap();
    assert!(link.contains("&amount=3.00&"), "{link}");
    h.db.cleanup().await;
}

async fn rate(h: &Http, owner: &str, value: &str) {
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/hotpay",
            owner,
            json!({"config": {"rub_rate": value}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn rub_event(memo: Uuid, trx: &str) -> String {
    event("SUCCESS", memo, trx, ITEM_ID, 5.24)
}

#[tokio::test]
async fn hot_pay_в_рублях_по_курсу_оператора() {
    let api = MockServer::start().await;
    let Some(h) = hotpay_http(&api).await else {
        return;
    };
    let owner = connect(&h).await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({ "currency": "RUB" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let client = h.client(5_093_118_847).await;
    let token = h.client_token(client).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert!(
        !options["methods"].to_string().contains("hotpay"),
        "{options}"
    );
    let (status, refused) = h
        .write(
            Method::POST,
            "/api/client/topup",
            &token,
            json!({"amount": "500", "provider": "hotpay"}),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "{refused}");

    rate(&h, &owner, "95,50").await;
    let (_, list) = h.get("/api/admin/payments/providers", &owner).await;
    assert!(!list.to_string().contains(TOKEN));
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert!(
        options["methods"].to_string().contains("hotpay"),
        "{options}"
    );

    let first = top_up(&h, &token, "500").await;
    let link = payment(&h, first).await.pay_url.unwrap();
    assert!(link.contains("&amount=5.24&"), "{link}");
    let second = top_up(&h, &token, "500").await;
    rate(&h, &owner, "80").await;
    let third = top_up(&h, &token, "400").await;
    let link = payment(&h, third).await.pay_url.unwrap();
    assert!(link.contains("&amount=5.00&"), "{link}");

    answer(
        &api,
        first,
        vec![record(first, "SUCCESS", TRX, 5_240_000)],
        5,
    )
    .await;
    assert_eq!(notify(&h, &rub_event(first, TRX)).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 50_000);

    answer(
        &api,
        second,
        vec![record(second, "SUCCESS", POLL_TRX, 5_240_000)],
        5,
    )
    .await;
    assert_eq!(
        notify(&h, &rub_event(second, POLL_TRX)).await,
        StatusCode::OK
    );
    assert_eq!(balance(&h, &token).await, 100_000);

    answer(
        &api,
        third,
        vec![record(third, "SUCCESS", SHORT_TRX, 4_990_000)],
        5,
    )
    .await;
    assert_eq!(
        notify(&h, &rub_event(third, SHORT_TRX)).await,
        StatusCode::OK
    );
    assert_eq!(balance(&h, &token).await, 100_000);
    assert_eq!(payment(&h, third).await.status, PaymentStatus::Pending);
    let mut conn = h.services().store().conn().await.unwrap();
    let journal: Vec<InboxOutcome> = conn
        .webhooks()
        .recent(10)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .map(|entry| entry.outcome)
        .collect();
    assert_eq!(
        journal,
        vec![
            InboxOutcome::Accepted,
            InboxOutcome::Accepted,
            InboxOutcome::AmountMismatch,
        ]
    );
    drop(conn);
    h.db.cleanup().await;
}
