use super::*;
use sn_domain::payment::PaymentStatus;
use sn_payments::providers::{Balance, RivaraPay, rivarapay_signature};
use sn_store::InboxOutcome;
use std::sync::Mutex;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

const KEY: &str = "live_5d0c3b2a19f8e7d6c5b4a392_ZTJlLWtleS1yaXZhcmE";
const SECRET: &str = "whsec_e2e_7Hc2Qw9Lm4";
const HOOK: &str = "/api/webhooks/pay/rivarapay";
const FOREIGN: &str = "pi_OTHERSHOP0001";

#[derive(Default)]
struct State {
    intents: Vec<Value>,
    created: Vec<(String, String)>,
    canceled: Vec<Value>,
    refunds: Vec<Value>,
    asked: Vec<String>,
}

#[derive(Clone, Default)]
struct Gate(Arc<Mutex<State>>);

fn money(minor: i64, currency: &str) -> Value {
    json!({
        "amount": minor.to_string(),
        "currency": currency,
        "formatted": format!("{}.{:02} {currency}", minor / 100, minor % 100)
    })
}

fn problem(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({
        "error": {"code": code, "message": code, "details": null, "requestId": "req_e2e"}
    }))
}

fn minor(body: &Value) -> i64 {
    (body["amount"].as_f64().unwrap_or_default() * 100.0).round() as i64
}

impl Gate {
    fn intent(&self, id: &str) -> Value {
        let state = self.0.lock().unwrap();
        state
            .intents
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()
            .clone()
    }

    fn set(&self, id: &str, key: &str, value: Value) {
        let mut state = self.0.lock().unwrap();
        let intent = state.intents.iter_mut().find(|i| i["id"] == id).unwrap();
        intent[key] = value;
    }

    fn add(&self, intent: Value) {
        self.0.lock().unwrap().intents.push(intent);
    }

    fn asked(&self, call: &str) -> usize {
        let state = self.0.lock().unwrap();
        state.asked.iter().filter(|c| *c == call).count()
    }

    fn created(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().created.clone()
    }

    fn canceled(&self) -> Vec<Value> {
        self.0.lock().unwrap().canceled.clone()
    }

    fn refunds(&self) -> Vec<Value> {
        self.0.lock().unwrap().refunds.clone()
    }
}

impl Respond for Gate {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let header = |name: &str| {
            request
                .headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        };
        if header("X-API-Key") != KEY {
            return problem(401, "UNAUTHORIZED");
        }
        let path = request.url.path().to_string();
        let mut state = self.0.lock().unwrap();
        state.asked.push(format!("{} {path}", request.method));
        let Some(tail) = path.strip_prefix("/api/v1/payment-intents") else {
            return problem(404, "NOT_FOUND");
        };
        let parts: Vec<&str> = tail.split('/').filter(|s| !s.is_empty()).collect();
        let raw = String::from_utf8_lossy(&request.body).to_string();
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        match (request.method.as_str(), parts.as_slice()) {
            ("GET", []) => {
                let data: Vec<Value> = state.intents.iter().take(1).cloned().collect();
                ResponseTemplate::new(200).set_body_json(json!({
                    "data": data, "meta": {"limit": 1, "hasMore": false}
                }))
            }
            ("POST", []) => {
                let key = header("Idempotency-Key");
                if key.is_empty() {
                    return problem(400, "VALIDATION_ERROR");
                }
                if state
                    .intents
                    .iter()
                    .any(|i| i["merchantOrderId"] == body["merchantOrderId"])
                {
                    return problem(409, "CONFLICT");
                }
                let number = state.intents.len() + 1;
                let amount = minor(&body);
                let intent = json!({
                    "id": format!("pi_E2E{number:04}"),
                    "merchantOrderId": body["merchantOrderId"],
                    "livemode": true,
                    "status": "CREATED",
                    "amount": money(amount, "RUB"),
                    "total": money(amount, "RUB"),
                    "fee": money(0, "RUB"),
                    "net": money(amount, "RUB"),
                    "refunded": money(0, "RUB"),
                    "expiresAt": "2026-11-16T15:07:00.000Z",
                    "createdAt": "2026-11-16T14:52:00.000Z",
                    "checkoutUrl": format!("https://pay.rivarapay.io/checkout/tok_e2e_{number}")
                });
                state.created.push((key, raw));
                state.intents.push(intent.clone());
                ResponseTemplate::new(201).set_body_json(intent)
            }
            ("GET", [id]) => match state.intents.iter().find(|i| i["id"] == *id) {
                Some(intent) => ResponseTemplate::new(200).set_body_json(intent.clone()),
                None => problem(404, "NOT_FOUND"),
            },
            ("POST", [id, "cancel"]) => {
                let Some(intent) = state.intents.iter_mut().find(|i| i["id"] == *id) else {
                    return problem(404, "NOT_FOUND");
                };
                if !matches!(intent["status"].as_str(), Some("CREATED" | "PENDING")) {
                    return problem(422, "INVALID_STATE_TRANSITION");
                }
                intent["status"] = json!("CANCELED");
                let reply = intent.clone();
                state.canceled.push(json!({"id": id, "body": body}));
                ResponseTemplate::new(200).set_body_json(reply)
            }
            ("POST", [id, "refunds"]) => {
                let key = header("Idempotency-Key");
                if key.is_empty() {
                    return problem(400, "VALIDATION_ERROR");
                }
                let paid = state
                    .intents
                    .iter()
                    .find(|i| i["id"] == *id)
                    .map(|i| i["status"] == "SUCCEEDED");
                match paid {
                    None => return problem(404, "NOT_FOUND"),
                    Some(false) => return problem(422, "INVALID_STATE_TRANSITION"),
                    Some(true) => {}
                }
                let refund = format!("re_E2E{:04}", state.refunds.len() + 1);
                let amount = minor(&body);
                state.refunds.push(json!({
                    "id": refund, "payment": id, "key": key, "raw": raw, "body": body
                }));
                ResponseTemplate::new(201).set_body_json(json!({
                    "id": refund, "status": "PROCESSING",
                    "amount": amount.to_string(), "currency": "RUB"
                }))
            }
            _ => problem(404, "NOT_FOUND"),
        }
    }
}

async fn rivara_http() -> Option<(Http, MockServer, Gate)> {
    let db = test_store().await?;
    let api = MockServer::start().await;
    let gate = Gate::default();
    Mock::given(any())
        .respond_with(gate.clone())
        .mount(&api)
        .await;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::new(vec![
            Arc::new(RivaraPay::with_api_base(api.uri())),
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
    let h = Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    };
    Some((h, api, gate))
}

fn event(kind: &str, id: &str, order: &str, status: &str, amount: &str, test: bool) -> String {
    json!({
        "event_type": kind, "status": status, "amount": amount, "total": amount,
        "currency": "RUB", "test": test, "payment_id": id, "order_id": order,
        "metadata": {}
    })
    .to_string()
}

fn noted(raw: &str, note: &str) -> String {
    let mut body: Value = serde_json::from_str(raw).unwrap();
    body["metadata"] = json!({ "note": note });
    body.to_string()
}

fn refund_event(id: &str, order: Uuid, refund: &str, status: &str) -> String {
    json!({
        "event_type": "payment.refunded", "status": status, "amount": "500.00",
        "currency": "RUB", "test": false, "payment_id": id, "refund_id": refund,
        "order_id": order.to_string(), "metadata": {}
    })
    .to_string()
}

async fn notify(h: &Http, raw: &str, sent: i64, secret: Option<&str>) -> StatusCode {
    let mut request = Request::post(HOOK).header(header::CONTENT_TYPE, "application/json");
    if let Some(secret) = secret {
        let sent = sent.to_string();
        request = request
            .header("X-Timestamp", sent.as_str())
            .header(
                "X-Signature",
                rivarapay_signature(secret, &sent, raw.as_bytes()),
            )
            .header("X-Event-Id", "evt_e2e")
            .header("X-Delivery-Attempt", "1");
    }
    router(h.state.clone())
        .oneshot(request.body(Body::from(raw.to_string())).unwrap())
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
            json!({"amount": amount, "provider": "rivarapay"}),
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
async fn rivarapay_весь_путь_оплаты_на_заглушке() {
    let Some((h, _api, gate)) = rivara_http().await else {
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

    let route = "/api/admin/payments/providers/rivarapay";
    let (status, refused) = h
        .write(
            Method::PUT,
            route,
            &owner,
            json!({"enabled": true, "config": {"api_key": SECRET, "webhook_secret": KEY}}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(refused.to_string().contains("live_"), "{refused}");
    let (status, body) = h
        .write(
            Method::PUT,
            route,
            &owner,
            json!({"enabled": true, "config": {"api_key": KEY, "webhook_secret": SECRET}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for path in ["/api/admin/payments/providers", route] {
        let (_, shown) = h.get(path, &owner).await;
        let shown = shown.to_string();
        assert!(!shown.contains(KEY) && !shown.contains(SECRET), "{shown}");
    }
    let (status, check) = h
        .write(Method::POST, &format!("{route}/check"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{check}");
    assert_eq!(check["status"], "ok", "{check}");
    assert!(
        check
            .to_string()
            .contains("https://panel.example.com/api/webhooks/pay/rivarapay"),
        "{check}"
    );
    assert_eq!(gate.asked("GET /api/v1/payment-intents"), 1);

    let client = h.client(5_093_118_903).await;
    let token = h.client_token(client).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(
        options["methods"],
        json!([{"provider": "rivarapay", "method": null, "title": "Карта или СБП", "hint": "Способ выбирается на странице оплаты"}])
    );
    let first = top_up(&h, &token, "500").await;
    let second = top_up(&h, &token, "700").await;
    let third = top_up(&h, &token, "600").await;
    let silent = top_up(&h, &token, "300").await;
    let expired = top_up(&h, &token, "400").await;
    let dropped = top_up(&h, &token, "200").await;

    let created = gate.created();
    assert_eq!(created.len(), 6);
    let (key, raw) = &created[0];
    assert_eq!(key, &first.to_string());
    assert!(raw.contains("\"amount\":500.00"), "{raw}");
    assert!(!raw.contains("allowedMethods"), "{raw}");
    let sent: Value = serde_json::from_str(raw).unwrap();
    assert_eq!(sent["currency"], "RUB");
    assert_eq!(sent["merchantOrderId"], first.to_string());
    assert_eq!(sent["customerEmail"], "5093118903@telegram.org");
    assert_eq!(
        sent["userIdentity"],
        json!({"type": "telegram_id", "value": "5093118903"})
    );
    assert_eq!(sent["returnUrl"], "https://panel.example.com");
    assert_eq!(sent["description"], "STEALTHNET: Пополнение баланса");
    assert!(
        created[1].1.contains("\"amount\":700.00"),
        "{}",
        created[1].1
    );

    let first_id = {
        let issued = payment(&h, first).await;
        assert_eq!(issued.provider_txid.as_deref(), Some("pi_E2E0001"));
        assert_eq!(
            issued.pay_url.as_deref(),
            Some("https://pay.rivarapay.io/checkout/tok_e2e_1")
        );
        issued.id
    };
    let (status, headers, _) = h
        .send(Method::GET, &format!("/api/pay/{first}"), None, None)
        .await;
    assert!(status.is_redirection(), "{status}");
    assert_eq!(
        headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
        Some("https://pay.rivarapay.io/checkout/tok_e2e_1")
    );

    let now = Utc::now().timestamp();
    let order = first.to_string();
    let paid = event(
        "payment.paid",
        "pi_E2E0001",
        &order,
        "paid",
        "500.00",
        false,
    );
    assert_eq!(
        notify(
            &h,
            &noted(&paid, "чужой секрет"),
            now,
            Some("whsec_guessed")
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        notify(&h, &noted(&paid, "без подписи"), now, None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        notify(&h, &noted(&paid, "старое"), now - 20 * 60, Some(SECRET)).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(gate.asked("GET /api/v1/payment-intents/pi_E2E0001"), 0);
    assert_eq!(
        notify(&h, &paid, now, Some(SECRET)).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "в RivaraPay платёж ещё не оплачен"
    );
    assert_eq!(gate.asked("GET /api/v1/payment-intents/pi_E2E0001"), 1);
    assert_eq!(balance(&h, &token).await, 0);
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Pending);

    gate.set("pi_E2E0001", "status", json!("SUCCEEDED"));
    for _ in 0..2 {
        assert_eq!(notify(&h, &paid, now, Some(SECRET)).await, StatusCode::OK);
        assert_eq!(balance(&h, &token).await, 50_000);
    }
    let resent = noted(&paid, "повтор доставки");
    assert_eq!(notify(&h, &resent, now, Some(SECRET)).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 50_000);
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Paid);

    let before = gate.asked("GET /api/v1/payment-intents/pi_E2E0002");
    let rehearsal = event(
        "payment.paid",
        "pi_E2E0002",
        &second.to_string(),
        "paid",
        "700.00",
        true,
    );
    assert_eq!(
        notify(&h, &rehearsal, now, Some(SECRET)).await,
        StatusCode::OK
    );
    assert_eq!(gate.asked("GET /api/v1/payment-intents/pi_E2E0002"), before);
    assert_eq!(balance(&h, &token).await, 50_000);
    assert_eq!(payment(&h, second).await.status, PaymentStatus::Pending);

    gate.set("pi_E2E0002", "status", json!("SUCCEEDED"));
    gate.set("pi_E2E0002", "amount", money(69_900, "RUB"));
    let cheap = event(
        "payment.paid",
        "pi_E2E0002",
        &second.to_string(),
        "paid",
        "700.00",
        false,
    );
    assert_eq!(notify(&h, &cheap, now, Some(SECRET)).await, StatusCode::OK);
    gate.set("pi_E2E0003", "status", json!("SUCCEEDED"));
    gate.set("pi_E2E0003", "amount", money(60_000, "USD"));
    let dollars = event(
        "payment.paid",
        "pi_E2E0003",
        &third.to_string(),
        "paid",
        "600.00",
        false,
    );
    assert_eq!(
        notify(&h, &dollars, now, Some(SECRET)).await,
        StatusCode::OK
    );
    assert_eq!(balance(&h, &token).await, 50_000);
    assert_eq!(payment(&h, second).await.status, PaymentStatus::Pending);
    assert_eq!(payment(&h, third).await.status, PaymentStatus::Pending);

    let unknown = event(
        "payment.paid",
        "pi_E2E9999",
        &Uuid::from_u128(77).to_string(),
        "paid",
        "500.00",
        false,
    );
    assert_eq!(
        notify(&h, &unknown, now, Some(SECRET)).await,
        StatusCode::BAD_REQUEST
    );
    gate.add(json!({
        "id": FOREIGN, "merchantOrderId": "shop-17-order", "livemode": true,
        "status": "SUCCEEDED", "amount": money(50_000, "RUB"),
        "refunded": money(0, "RUB"),
        "checkoutUrl": "https://pay.rivarapay.io/checkout/tok_other"
    }));
    let foreign = event(
        "payment.paid",
        FOREIGN,
        "shop-17-order",
        "paid",
        "500.00",
        false,
    );
    assert_eq!(
        notify(&h, &foreign, now, Some(SECRET)).await,
        StatusCode::OK
    );
    assert_eq!(balance(&h, &token).await, 50_000);

    let silent_id = payment(&h, silent).await.id;
    h.services().inbox().poll_payment(silent_id).await.unwrap();
    assert_eq!(balance(&h, &token).await, 50_000);
    gate.set("pi_E2E0004", "status", json!("SUCCEEDED"));
    h.services().inbox().poll_payment(silent_id).await.unwrap();
    assert_eq!(balance(&h, &token).await, 80_000);
    assert_eq!(payment(&h, silent).await.status, PaymentStatus::Paid);

    let late = event(
        "payment.expired",
        "pi_E2E0005",
        &expired.to_string(),
        "expired",
        "400.00",
        false,
    );
    let asked = gate.asked("GET /api/v1/payment-intents/pi_E2E0005");
    assert_eq!(notify(&h, &late, now, Some(SECRET)).await, StatusCode::OK);
    assert_eq!(gate.asked("GET /api/v1/payment-intents/pi_E2E0005"), asked);
    assert_eq!(payment(&h, expired).await.status, PaymentStatus::Canceled);

    let (status, _, body) = h
        .send(
            Method::POST,
            &format!("/api/client/payments/{dropped}/cancel"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "canceled", "{body}");
    assert_eq!(
        gate.canceled(),
        vec![json!({"id": "pi_E2E0006", "body": {"reason": "Счёт отменён в панели"}})]
    );
    assert_eq!(gate.intent("pi_E2E0006")["status"], "CANCELED");

    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/payments/{}/refund", first_id.0),
            &owner,
            json!({"method": "provider", "subscription_action": "keep"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["refund"]["pending"], true, "{body}");
    let refunds = gate.refunds();
    assert_eq!(refunds.len(), 1);
    assert_eq!(refunds[0]["payment"], "pi_E2E0001");
    assert!(
        refunds[0]["raw"]
            .as_str()
            .is_some_and(|raw| raw.contains("\"amount\":500.00")),
        "{}",
        refunds[0]
    );
    assert!(Uuid::parse_str(refunds[0]["key"].as_str().unwrap()).is_ok());
    let working = refund_event("pi_E2E0001", first, "re_E2E0001", "processing");
    assert_eq!(
        notify(&h, &working, now, Some(SECRET)).await,
        StatusCode::OK
    );
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Paid);
    let done = refund_event("pi_E2E0001", first, "re_E2E0001", "succeeded");
    for _ in 0..2 {
        assert_eq!(notify(&h, &done, now, Some(SECRET)).await, StatusCode::OK);
    }
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Refunded);
    assert_eq!(balance(&h, &token).await, 30_000);

    let mut conn = h.services().store().conn().await.unwrap();
    let stored = conn.refunds().for_payment(first_id).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].amount.minor, 50_000);
    assert!(
        stored[0]
            .provider_refund_id
            .as_deref()
            .is_some_and(|id| id.contains("re_E2E0001")),
        "{:?}",
        stored[0].provider_refund_id
    );
    let journal: Vec<(InboxOutcome, bool)> = conn
        .webhooks()
        .recent(50)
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
            (InboxOutcome::RejectedSignature, false),
            (InboxOutcome::RejectedPayload, false),
            (InboxOutcome::Error, false),
            (InboxOutcome::Accepted, true),
            (InboxOutcome::Duplicate, true),
            (InboxOutcome::Ignored, true),
            (InboxOutcome::AmountMismatch, true),
            (InboxOutcome::AmountMismatch, true),
            (InboxOutcome::RejectedPayload, false),
            (InboxOutcome::PaymentNotFound, true),
            (InboxOutcome::Accepted, true),
            (InboxOutcome::Ignored, true),
            (InboxOutcome::Accepted, true),
        ]
    );
    let kept: Vec<String> =
        sqlx::query_scalar("SELECT headers::text FROM webhook_inbox WHERE source = 'rivarapay'")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert!(!kept.is_empty());
    for row in &kept {
        let row = row.to_lowercase();
        assert!(!row.contains("x-signature"), "{row}");
    }
    drop(conn);
    let (status, page) = h
        .get("/api/admin/webhooks?provider=rivarapay", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for item in page["items"].as_array().unwrap() {
        assert_eq!(item["provider_title"], "RivaraPay", "{item}");
    }
    h.db.cleanup().await;
}
