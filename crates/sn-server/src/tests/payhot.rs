use super::*;
use sn_domain::payment::PaymentStatus;
use sn_payments::providers::{Balance, PayHot, payhot_signature};
use sn_store::InboxOutcome;
use wiremock::matchers::{header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

pub(super) const KEY: &str = "phk_v2_e2e_panel_tests_key";
pub(super) const SECRET: &str = "whsec_v2_e2e_panel_tests_secret";
const HOOK: &str = "https://panel.example.com/api/webhooks/pay/payhot";

pub(super) struct Echo;

impl Respond for Echo {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let order = body["merchant_order_reference"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        ResponseTemplate::new(201).set_body_json(json!({
            "payment": {
                "id": format!("ph-{order}"),
                "merchant_order_reference": order,
                "amount_minor": body["amount_minor"],
                "currency": body["currency"],
                "payment_method": body["payment_method"],
                "status": "requires_action",
                "expires_at": "2026-11-16T15:22:00Z"
            },
            "checkout": {"url": format!("https://app.pay.hot/pay/{order}#token=e2e-token")}
        }))
    }
}

pub(super) async fn payhot_http(api: &MockServer) -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(PayHot::with_api_base(api.uri())),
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

pub(super) async fn notify(h: &Http, raw: &str, sent: i64, secret: &str) -> StatusCode {
    let sent = sent.to_string();
    let signature = format!(
        "t={sent},v2={}",
        payhot_signature(secret, &sent, raw.as_bytes())
    );
    let request = Request::post("/api/webhooks/pay/payhot")
        .header(header::CONTENT_TYPE, "application/json")
        .header("PayHot-Signature", signature.as_str())
        .body(Body::from(raw.to_string()))
        .unwrap();
    router(h.state.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

fn event(id: &str, kind: &str, public: Uuid, status: &str, amount: &str) -> String {
    json!({
        "api_version": "v2",
        "event_id": id,
        "event_type": kind,
        "occurred_at": "2026-11-16T15:00:00Z",
        "data": {
            "id": format!("ph-{public}"),
            "object": "payment",
            "origin": "payin",
            "status": status,
            "merchant_order_reference": public.to_string(),
            "amount_minor": amount,
            "captured_amount_minor": amount,
            "currency": "RUB",
            "payment_method": "sbp"
        }
    })
    .to_string()
}

async fn top_up(h: &Http, token: &str, amount: &str, choice: Option<&str>) -> Uuid {
    let (status, body) = h
        .write(
            Method::POST,
            "/api/client/topup",
            token,
            json!({"amount": amount, "provider": "payhot", "method": choice}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["type"], "redirect");
    let public: Uuid = body["payment_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        body["pay_url"],
        format!("https://panel.example.com/api/pay/{public}")
    );
    public
}

pub(super) async fn balance(h: &Http, token: &str) -> Value {
    let (status, options) = h.get("/api/client/topup", token).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    options["balance"].clone()
}

#[tokio::test]
async fn payhot_счёт_способы_уведомления_и_возврат() {
    let api = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/exchange-rates"))
        .and(query_param("purpose", "presentment"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"rates": []})))
        .mount(&api)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/payments"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .and(header_exists("idempotency-key"))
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
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/payhot",
            &owner,
            json!({"enabled": true, "config": {"api_key": KEY, "webhook_secret": SECRET}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = h.get("/api/admin/payments/providers", &owner).await;
    let listed = list.to_string();
    assert!(
        !listed.contains(KEY) && !listed.contains(SECRET),
        "{listed}"
    );
    let (status, check) = h
        .write(
            Method::POST,
            "/api/admin/payments/providers/payhot/check",
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{check}");
    assert_eq!(check["status"], "ok", "{check}");
    assert!(check.to_string().contains(HOOK), "{check}");

    let client = h.client(5_093_118_645).await;
    let token = h.client_token(client).await;
    let (status, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(
        options["methods"],
        json!([{"provider": "payhot", "method": null, "title": "СБП", "hint": "Через приложение банка"}])
    );
    let first = top_up(&h, &token, "500", None).await;
    let second = top_up(&h, &token, "700", None).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let payment = conn.payments().by_public_id(first).await.unwrap();
        assert_eq!(
            payment.provider_txid.as_deref(),
            Some(format!("ph-{first}").as_str())
        );
        assert_eq!(
            payment.pay_url.as_deref(),
            Some(format!("https://app.pay.hot/pay/{first}#token=e2e-token").as_str())
        );
    }

    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/payhot",
            &owner,
            json!({"methods": [{"code": "card"}, {"code": "crypto"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, options) = h.get("/api/client/topup", &token).await;
    let offered: Vec<&str> = options["methods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["method"].as_str().unwrap())
        .collect();
    assert_eq!(offered, ["card", "crypto"], "{options}");
    let third = top_up(&h, &token, "300", Some("card")).await;

    let created: Vec<(Value, String)> = api
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/v2/payments")
        .map(|r| {
            (
                serde_json::from_slice(&r.body).unwrap(),
                r.headers
                    .get("idempotency-key")
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_string(),
            )
        })
        .collect();
    assert_eq!(created.len(), 3);
    assert_eq!(created[0].0["amount_minor"], "50000");
    assert_eq!(created[0].0["currency"], "RUB");
    assert_eq!(created[0].0["payment_method"], "sbp");
    assert_eq!(created[0].0["merchant_order_reference"], first.to_string());
    assert!(created[0].0["customer"]["id"].is_string());
    let back = created[0].0["success_return_url"]
        .as_str()
        .unwrap_or_default();
    assert!(
        back.starts_with("https://panel.example.com"),
        "{}",
        created[0].0
    );
    assert_eq!(created[0].0["failure_return_url"], back);
    assert_eq!(created[0].1, format!("stealthnet-{first}"));
    assert_eq!(created[1].0["amount_minor"], "70000");
    assert_eq!(created[2].0["payment_method"], "card");
    assert_eq!(created[2].0["merchant_order_reference"], third.to_string());

    let now = Utc::now().timestamp();
    let paid = event("ev-1", "payment.succeeded", first, "succeeded", "50000");
    assert_eq!(
        notify(&h, &format!("{paid}\n"), now, "whsec_v2_guessed").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        notify(&h, &paid, now - 10 * 60, SECRET).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(balance(&h, &token).await["minor"], 0);
    for _ in 0..2 {
        assert_eq!(notify(&h, &paid, now, SECRET).await, StatusCode::OK);
    }
    assert_eq!(
        balance(&h, &token).await,
        json!({"minor": 50_000, "currency": "RUB"})
    );
    let wrong = event("ev-2", "payment.succeeded", second, "succeeded", "69900");
    assert_eq!(notify(&h, &wrong, now, SECRET).await, StatusCode::OK);
    let sandboxed = event(
        "ev-3",
        "sandbox.payment.succeeded",
        second,
        "succeeded",
        "70000",
    );
    assert_eq!(notify(&h, &sandboxed, now, SECRET).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await["minor"], 50_000);
    for id in ["ev-4", "ev-5"] {
        let refunded = event(id, "payment.refunded", first, "refunded", "50000");
        assert_eq!(notify(&h, &refunded, now, SECRET).await, StatusCode::OK);
    }
    assert_eq!(balance(&h, &token).await["minor"], 0);

    let mut conn = h.services().store().conn().await.unwrap();
    let refunded = conn.payments().by_public_id(first).await.unwrap();
    assert_eq!(refunded.status, PaymentStatus::Refunded);
    let refunds = conn.refunds().for_payment(refunded.id).await.unwrap();
    assert_eq!(refunds.len(), 1);
    assert_eq!(refunds[0].amount.minor, 50_000);
    assert_eq!(
        refunds[0].provider_refund_id.as_deref(),
        Some(format!("ph-{first}:refunded").as_str())
    );
    assert_eq!(
        conn.payments().by_public_id(second).await.unwrap().status,
        PaymentStatus::Pending
    );
    let journal: Vec<(InboxOutcome, bool)> = conn
        .webhooks()
        .recent(20)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .map(|entry| (entry.outcome, entry.has_body))
        .collect();
    assert_eq!(
        journal,
        vec![
            (InboxOutcome::RejectedSignature, false),
            (InboxOutcome::RejectedPayload, false),
            (InboxOutcome::Accepted, true),
            (InboxOutcome::AmountMismatch, true),
            (InboxOutcome::Ignored, true),
            (InboxOutcome::Accepted, true),
            (InboxOutcome::Duplicate, true),
        ]
    );
    drop(conn);
    h.db.cleanup().await;
}
