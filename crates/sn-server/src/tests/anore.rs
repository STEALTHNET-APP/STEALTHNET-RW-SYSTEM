use super::*;
use sn_domain::payment::PaymentStatus;
use sn_payments::providers::{Anore, Balance, anore_signature};
use sn_store::InboxOutcome;
use std::sync::Mutex;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

const KEY: &str = "an_live_e2e0example";
const TRIAL: &str = "an_test_e2e0example";
const SECRET: &str = "e2e-webhook-secret";
const ROUTE: &str = "/api/admin/payments/providers/anore";

#[derive(Clone, Default)]
struct Gate(Arc<Mutex<Vec<Value>>>);

impl Gate {
    fn set(&self, number: usize, patch: Value) {
        let mut payments = self.0.lock().unwrap();
        for (key, value) in patch.as_object().unwrap() {
            payments[number - 1][key] = value.clone();
        }
    }
}

fn number_id(number: usize) -> String {
    Uuid::from_u128(0xa0_0000 + number as u128).to_string()
}

impl Respond for Gate {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let key = request
            .headers
            .get("Authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if key != format!("Bearer {KEY}") && key != format!("Bearer {TRIAL}") {
            return ResponseTemplate::new(401).set_body_json(json!({"message": "invalid key"}));
        }
        let mut payments = self.0.lock().unwrap();
        let path = request.url.path();
        if request.method.as_str() == "POST" {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let id = number_id(payments.len() + 1);
            let payment = json!({
                "success": true, "id": id, "orderId": body["orderId"], "amount": body["amount"],
                "currency": body["currency"], "status": "new", "paid": false
            });
            payments.push(payment.clone());
            let mut reply = payment;
            reply["paymentUrl"] = json!(format!("https://checkout.example.com/{id}"));
            reply["expiresIn"] = json!(14_400);
            return ResponseTemplate::new(200).set_body_json(reply);
        }
        if path == "/api/v1/payments" {
            return ResponseTemplate::new(200)
                .set_body_json(json!({"success": true, "shopId": 7, "payments": []}));
        }
        let id = path.trim_start_matches("/api/v1/payments/");
        match payments.iter().find(|p| p["id"] == id) {
            Some(payment) => ResponseTemplate::new(200).set_body_json(payment.clone()),
            None => ResponseTemplate::new(404).set_body_json(json!({"message": "not found"})),
        }
    }
}

async fn stand() -> Option<(Http, MockServer, Gate, String)> {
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
            Arc::new(Anore::with_api_base(api.uri())),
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
    Some((h, api, gate, owner))
}

async fn enable(h: &Http, owner: &str, key: &str) {
    let (status, body) = h
        .write(
            Method::PUT,
            ROUTE,
            owner,
            json!({"enabled": true, "config": {
                "api_key": key, "shop_id": 7, "webhook_secret": SECRET
            }}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn event(name: &str, number: usize, order: Uuid, note: &str) -> String {
    json!({
        "event": name, "id": number_id(number), "orderId": order.to_string(),
        "amount": 500, "currency": "rub", "description": note
    })
    .to_string()
}

async fn notify(h: &Http, raw: &str, secret: &str) -> StatusCode {
    router(h.state.clone())
        .oneshot(
            Request::post("/api/webhooks/pay/anore")
                .header(header::CONTENT_TYPE, "application/json")
                .header("Anore-Signature", anore_signature(secret, raw.as_bytes()))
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
            json!({"amount": amount, "provider": "anore"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["payment_id"].as_str().unwrap().parse().unwrap()
}

async fn balance(h: &Http, token: &str) -> i64 {
    let (_, options) = h.get("/api/client/topup", token).await;
    options["balance"]["minor"].as_i64().unwrap()
}

async fn payment(h: &Http, public: Uuid) -> sn_domain::payment::Payment {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.payments().by_public_id(public).await.unwrap()
}

#[tokio::test]
async fn anore_весь_путь_оплаты_на_заглушке() {
    let Some((h, _api, gate, owner)) = stand().await else {
        return;
    };
    let client = h.client(5_093_118_911).await;
    let token = h.client_token(client).await;
    let (_, before) = h.get("/api/client/topup", &token).await;
    assert_eq!(before["methods"], json!([]), "по умолчанию выключена");
    let early = event("payment.succeeded", 1, Uuid::from_u128(1), "");
    assert_eq!(notify(&h, &early, SECRET).await, StatusCode::NOT_FOUND);

    enable(&h, &owner, KEY).await;
    for path in ["/api/admin/payments/providers", ROUTE] {
        let (_, shown) = h.get(path, &owner).await;
        let shown = shown.to_string();
        assert!(!shown.contains(KEY) && !shown.contains(SECRET), "{shown}");
    }
    let (status, check) = h
        .write(Method::POST, &format!("{ROUTE}/check"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{check}");
    assert_eq!(check["status"], "ok", "{check}");

    let first = top_up(&h, &token, "500").await;
    let cheap = top_up(&h, &token, "700").await;
    let dollars = top_up(&h, &token, "600").await;
    let silent = top_up(&h, &token, "300").await;
    let late = top_up(&h, &token, "400").await;
    let issued = payment(&h, first).await;
    assert_eq!(issued.provider_txid, Some(number_id(1)));

    let paid = event("payment.succeeded", 1, first, "");
    assert_eq!(notify(&h, &paid, "чужой").await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        notify(&h, &paid, SECRET).await,
        StatusCode::SERVICE_UNAVAILABLE,
        "Anore ещё не подтвердила оплату"
    );
    assert_eq!(balance(&h, &token).await, 0);
    gate.set(1, json!({"status": "paid", "paid": true}));
    let resent = event("payment.succeeded", 1, first, "повтор");
    for raw in [&paid, &paid, &resent] {
        assert_eq!(notify(&h, raw, SECRET).await, StatusCode::OK);
        assert_eq!(balance(&h, &token).await, 50_000);
    }
    let expired = event("payment.expired", 1, first, "опоздало");
    assert_eq!(notify(&h, &expired, SECRET).await, StatusCode::OK);
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 50_000);

    gate.set(2, json!({"status": "paid", "paid": true, "amount": 699}));
    gate.set(
        3,
        json!({"status": "paid", "paid": true, "currency": "usd"}),
    );
    for (number, order) in [(2, cheap), (3, dollars)] {
        let raw = event("payment.succeeded", number, order, "");
        assert_eq!(notify(&h, &raw, SECRET).await, StatusCode::OK);
        assert_eq!(payment(&h, order).await.status, PaymentStatus::Pending);
    }
    assert_eq!(balance(&h, &token).await, 50_000);

    let silent_id = payment(&h, silent).await.id;
    h.services().inbox().poll_payment(silent_id).await.unwrap();
    assert_eq!(balance(&h, &token).await, 50_000);
    gate.set(4, json!({"status": "paid", "paid": true}));
    h.services().inbox().poll_payment(silent_id).await.unwrap();
    assert_eq!(balance(&h, &token).await, 80_000);

    let closed = event("payment.expired", 5, late, "");
    assert_eq!(notify(&h, &closed, SECRET).await, StatusCode::OK);
    assert_eq!(payment(&h, late).await.status, PaymentStatus::Canceled);
    gate.set(5, json!({"status": "paid", "paid": true}));
    let after = event("payment.succeeded", 5, late, "");
    assert_eq!(notify(&h, &after, SECRET).await, StatusCode::OK);
    assert_eq!(payment(&h, late).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 120_000);

    let refund = event("refund.succeeded", 1, first, "");
    assert_eq!(notify(&h, &refund, SECRET).await, StatusCode::OK);
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 120_000);
    let mut conn = h.services().store().conn().await.unwrap();
    let notices: Vec<(String, i64)> = sqlx::query_as(
        "SELECT kind, payment_id FROM payment_notices WHERE provider = 'anore' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(notices, vec![("refund_reported".to_string(), issued.id.0)]);
    let journal: Vec<InboxOutcome> = conn
        .webhooks()
        .recent(50)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .map(|entry| entry.outcome)
        .collect();
    assert_eq!(
        journal,
        vec![
            InboxOutcome::NotAccepted,
            InboxOutcome::RejectedSignature,
            InboxOutcome::Accepted,
            InboxOutcome::Duplicate,
            InboxOutcome::Ignored,
            InboxOutcome::AmountMismatch,
            InboxOutcome::AmountMismatch,
            InboxOutcome::Accepted,
            InboxOutcome::Accepted,
            InboxOutcome::Ignored,
        ]
    );
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT w::text FROM webhook_inbox w WHERE source = 'anore'")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    for row in stored {
        assert!(!row.to_lowercase().contains("anore-signature"), "{row}");
        assert!(!row.contains(KEY) && !row.contains(SECRET), "{row}");
    }
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn anore_одновременные_уведомления_и_опрос_зачисляют_один_раз() {
    let Some((h, _api, gate, owner)) = stand().await else {
        return;
    };
    enable(&h, &owner, KEY).await;
    let client = h.client(5_093_118_912).await;
    let token = h.client_token(client).await;
    for round in 1..=4 {
        let order = top_up(&h, &token, "500").await;
        let id = payment(&h, order).await.id;
        gate.set(round, json!({"status": "paid", "paid": true}));
        let raws: Vec<String> = (0..4)
            .map(|n| event("payment.succeeded", round, order, &n.to_string()))
            .collect();
        let inbox = h.services().inbox();
        tokio::join!(
            notify(&h, &raws[0], SECRET),
            notify(&h, &raws[1], SECRET),
            notify(&h, &raws[2], SECRET),
            notify(&h, &raws[3], SECRET),
            async { inbox.poll_payment(id).await.ok() },
            async { inbox.poll_payment(id).await.ok() },
        );
        assert_eq!(balance(&h, &token).await, 50_000 * round as i64);
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn anore_тестовый_счёт_не_засчитывается_с_рабочим_ключом_а_списанный_ждёт_решения() {
    let Some((h, _api, gate, owner)) = stand().await else {
        return;
    };
    enable(&h, &owner, TRIAL).await;
    let client = h.client(5_093_118_913).await;
    let token = h.client_token(client).await;
    let trial = top_up(&h, &token, "500").await;
    gate.set(1, json!({"status": "paid", "paid": true}));
    let raw = event("payment.succeeded", 1, trial, "");
    assert_eq!(notify(&h, &raw, SECRET).await, StatusCode::OK);
    let trial_id = payment(&h, trial).await.id;
    h.services().inbox().poll_payment(trial_id).await.unwrap();
    assert_eq!(balance(&h, &token).await, 0);

    enable(&h, &owner, KEY).await;
    let raw = event("payment.succeeded", 1, trial, "рабочий ключ");
    assert!(notify(&h, &raw, SECRET).await.as_u16() < 600);
    h.services().inbox().poll_payment(trial_id).await.unwrap();
    assert_eq!(balance(&h, &token).await, 0);
    assert_eq!(payment(&h, trial).await.status, PaymentStatus::Pending);

    let odd = top_up(&h, &token, "500").await;
    gate.set(2, json!({"status": "written_off", "paid": true}));
    let raw = event("payment.succeeded", 2, odd, "");
    assert_eq!(notify(&h, &raw, SECRET).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 0);
    let held = payment(&h, odd).await;
    assert_eq!(held.status, PaymentStatus::Pending);
    let mut conn = h.services().store().conn().await.unwrap();
    let order = conn.orders().get(held.order_id).await.unwrap();
    assert_eq!(order.status, sn_domain::order::OrderStatus::Review);
    drop(conn);
    h.db.cleanup().await;
}
