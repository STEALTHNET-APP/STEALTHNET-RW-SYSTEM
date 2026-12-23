use super::payhot::{Echo, KEY, SECRET, balance, notify, payhot_http};
use super::*;
use sn_domain::payment::PaymentStatus;
use sn_store::InboxOutcome;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NATIONAL: &str = "9991234567";

fn event(id: &str, public: Uuid, amount: &str, currency: &str) -> String {
    json!({
        "api_version": "v3",
        "event_id": id,
        "event_type": "payment.succeeded",
        "occurred_at": "2026-11-16T15:00:00Z",
        "data": {
            "id": format!("ph-{public}"),
            "object": "payment",
            "origin": "payin",
            "status": "succeeded",
            "merchant_order_reference": public.to_string(),
            "amount_minor": amount,
            "captured_amount_minor": amount,
            "currency": currency,
            "payment_method": "sberpay",
            "payer": {"phone": format!("+7{NATIONAL}"), "full_name": "Иван Петров"}
        }
    })
    .to_string()
}

async fn enable(h: &Http, owner: &str, methods: Value) {
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/payhot",
            owner,
            json!({
                "enabled": true,
                "config": {"api_key": KEY, "webhook_secret": SECRET},
                "methods": methods
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn top_up(h: &Http, token: &str, phone: Option<&str>) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        "/api/client/topup",
        token,
        json!({"amount": "500", "provider": "payhot", "method": "sberpay", "phone": phone}),
    )
    .await
}

async fn traces(h: &Http) -> Vec<String> {
    let mut conn = h.services().store().conn().await.unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    let hex: String = NATIONAL.bytes().map(|byte| format!("{byte:02x}")).collect();
    let mut found = Vec::new();
    for table in tables {
        let rows: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM \"{table}\" t WHERE t::text LIKE $1 OR t::text LIKE $2"
        ))
        .bind(format!("%{NATIONAL}%"))
        .bind(format!("%{hex}%"))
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
async fn sberpay_от_номера_до_зачисления() {
    let api = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .respond_with(Echo)
        .mount(&api)
        .await;
    let Some(h) = payhot_http(&api).await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({ "currency": "RUB" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let client = h.client(5_093_118_646).await;
    let token = h.client_token(client).await;

    enable(&h, &owner, json!([])).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(
        options["methods"],
        json!([{"provider": "payhot", "method": null, "title": "СБП", "hint": "Через приложение банка"}]),
        "у настроенной панели список прежний"
    );
    let (status, refused) = top_up(&h, &token, Some("+79991234567")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "checkout.method_unavailable");

    enable(&h, &owner, json!([{"code": "sbp"}, {"code": "sberpay"}])).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(
        options["methods"],
        json!([
            {"provider": "payhot", "method": "sbp", "title": "СБП", "hint": "Через приложение банка"},
            {"provider": "payhot", "method": "sberpay", "title": "SberPay", "hint": "Через СберБанк Онлайн", "needs_phone": true}
        ])
    );
    for (phone, code) in [
        (None, "payment.phone_required"),
        (Some(""), "payment.phone_required"),
        (Some("+7 999 12"), "payment.phone_invalid"),
        (Some("+12025550123"), "payment.phone_invalid"),
    ] {
        let (status, refused) = top_up(&h, &token, phone).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["error"]["code"], code);
    }
    assert!(api.received_requests().await.unwrap().is_empty());

    let mut orders = Vec::new();
    for phone in ["8 (999) 123-45-67", "+79991234567", "9991234567"] {
        let (status, body) = top_up(&h, &token, Some(phone)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body.to_string().contains(NATIONAL));
        orders.push(
            body["payment_id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        );
    }
    for request in api.received_requests().await.unwrap() {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["payment_method"], "sberpay");
        assert_eq!(body["customer"]["phone"], "+79991234567");
        assert_eq!(
            body["customer"]["sberpay"],
            json!({"front_type": "back2app"})
        );
        assert!(body["customer"].get("return_url").is_none());
    }

    let now = Utc::now().timestamp();
    let paid = event("ev-1", orders[0], "50000", "RUB");
    assert_eq!(
        notify(&h, &paid, now, "whsec_v2_guessed").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(balance(&h, &token).await["minor"], 0);
    for _ in 0..2 {
        assert_eq!(notify(&h, &paid, now, SECRET).await, StatusCode::OK);
    }
    assert_eq!(balance(&h, &token).await["minor"], 50_000);
    let short = event("ev-2", orders[1], "49900", "RUB");
    assert_eq!(notify(&h, &short, now, SECRET).await, StatusCode::OK);
    let dollars = event("ev-3", orders[2], "50000", "USD");
    assert_eq!(notify(&h, &dollars, now, SECRET).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await["minor"], 50_000);

    {
        let mut conn = h.services().store().conn().await.unwrap();
        for (order, expected) in [
            (orders[0], PaymentStatus::Paid),
            (orders[1], PaymentStatus::Pending),
            (orders[2], PaymentStatus::Pending),
        ] {
            let payment = conn.payments().by_public_id(order).await.unwrap();
            assert_eq!(payment.status, expected);
        }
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
            [
                InboxOutcome::RejectedSignature,
                InboxOutcome::Accepted,
                InboxOutcome::AmountMismatch,
                InboxOutcome::AmountMismatch,
            ]
        );
    }

    api.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(422).set_body_json(json!({"error": {
            "code": "customer_phone_invalid",
            "message": "Phone +79991234567 is not valid",
            "details": {},
            "request_id": "req-1"
        }})))
        .mount(&api)
        .await;
    let (status, body) = top_up(&h, &token, Some("+79991234567")).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(!body.to_string().contains(NATIONAL), "{body}");
    assert_eq!(traces(&h).await, Vec::<String>::new());
    h.db.cleanup().await;
}
