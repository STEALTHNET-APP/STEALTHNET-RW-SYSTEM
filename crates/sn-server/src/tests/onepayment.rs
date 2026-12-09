use super::*;
use sn_domain::money::Money;
use sn_domain::payment::PaymentStatus;
use sn_payments::providers::{Balance, OnePayment, onepayment_signature};
use sn_services::inbox::PollResult;
use sn_store::InboxOutcome;
use std::sync::Mutex;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

const KEY: &str = "1p-e2e-key-5d0c3b2a19f8e7d6";
const HOOK: &str = "/api/webhooks/pay/onepayment";
const OLD_HOOK: &str = "/api/webhooks/onepayment";
const ROUTE: &str = "/api/admin/payments/providers/onepayment";

type Form = Vec<(String, String)>;

#[derive(Default)]
struct State {
    orders: Vec<Value>,
    forms: Vec<Form>,
    asked: usize,
}

#[derive(Clone, Default)]
struct Gate(Arc<Mutex<State>>);

fn field<'a>(form: &'a Form, key: &str) -> &'a str {
    form.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or_default()
}

fn refusal(code: u8) -> ResponseTemplate {
    ResponseTemplate::new(400).set_body_json(json!({ "error_code": code }))
}

impl Gate {
    fn change(&self, public: Uuid, changes: &Value) {
        let mut state = self.0.lock().unwrap();
        let order = state
            .orders
            .iter_mut()
            .find(|o| o["user_data"] == public.to_string())
            .unwrap();
        for (key, value) in changes.as_object().unwrap() {
            order[key] = value.clone();
        }
    }

    fn notice(&self, public: Uuid, status: u8) -> Value {
        let state = self.0.lock().unwrap();
        let mut order = state
            .orders
            .iter()
            .find(|o| o["user_data"] == public.to_string())
            .unwrap()
            .clone();
        order["status"] = json!(status);
        order
    }

    fn forms(&self) -> Vec<Form> {
        self.0.lock().unwrap().forms.clone()
    }

    fn asked(&self) -> usize {
        self.0.lock().unwrap().asked
    }
}

impl Respond for Gate {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        let form: Form = wiremock::http::Url::parse(&format!("http://form.test/?{body}"))
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        let method = request.url.path().trim_start_matches('/').to_string();
        let signed: Vec<(&str, &str)> = form
            .iter()
            .filter(|(k, _)| k != "sign")
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        if request.method.as_str() != "POST"
            || field(&form, "sign") != onepayment_signature(&method, &signed, KEY)
        {
            return refusal(2);
        }
        if field(&form, "partner_id") != "1234" {
            return refusal(4);
        }
        if field(&form, "project_id") != "5678" {
            return refusal(5);
        }
        let mut state = self.0.lock().unwrap();
        match method.as_str() {
            "init_form" => {
                let number = state.orders.len() + 1;
                let amount: f64 = field(&form, "amount").parse().unwrap();
                state.orders.push(json!({
                    "payment_type": field(&form, "payment_type"),
                    "order_id": format!("e2e{number:029}"),
                    "project_id": 5678,
                    "status": 1,
                    "status_description": "INIT",
                    "init_time": "2026-11-16T14:52:00Z",
                    "status_time": "2026-11-16T14:52:30Z",
                    "merchant_price": amount,
                    "init_price": amount,
                    "user_price": amount,
                    "currency": "RUB",
                    "user_data": field(&form, "user_data"),
                    "account": "sbp",
                    "status_code": "0"
                }));
                state.forms.push(form);
                ResponseTemplate::new(200).set_body_json(
                    json!({ "url": format!("https://merchant.1payment.com/e2e{number}") }),
                )
            }
            "status_payment" => {
                state.asked += 1;
                let found = state.orders.iter().find(|o| {
                    o["status"] != 1
                        && (o["user_data"] == field(&form, "user_data")
                            || o["order_id"] == field(&form, "order_id"))
                });
                match found {
                    Some(order) => ResponseTemplate::new(200).set_body_json(order.clone()),
                    None => refusal(10),
                }
            }
            _ => refusal(3),
        }
    }
}

async fn stand() -> Option<(Http, MockServer, Gate)> {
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
            Arc::new(OnePayment::with_api_base(api.uri())),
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

async fn rubles(h: &Http, owner: &str) {
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            owner,
            json!({ "currency": "RUB" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn switch_on(h: &Http, owner: &str) {
    let (status, body) = h
        .write(
            Method::PUT,
            ROUTE,
            owner,
            json!({"enabled": true, "config": {
                "partner_id": "1234", "project_id": "5678", "api_key": KEY,
                "shop_url": "https://shop.example.com"
            }}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(KEY), "{body}");
}

fn with(mut notice: Value, changes: Value) -> Value {
    let target = notice.as_object_mut().unwrap();
    for (key, value) in changes.as_object().unwrap() {
        target.insert(key.clone(), value.clone());
    }
    notice
}

fn signed(mut notice: Value, key: &str) -> Value {
    let pairs: Vec<(String, String)> = notice
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, _)| *name != "sign")
        .map(|(name, value)| {
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Number(number) if number.as_f64().is_some_and(|n| n.fract() == 0.0) => {
                    format!("{}", number.as_f64().unwrap_or_default())
                }
                other => other.to_string(),
            };
            (name.clone(), text)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    notice["sign"] = json!(onepayment_signature("", &borrowed, key));
    notice
}

async fn deliver(state: &AppState, path: &str, notice: &Value) -> StatusCode {
    router(state.clone())
        .oneshot(
            Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(notice.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

async fn notify(h: &Http, notice: Value) -> StatusCode {
    deliver(&h.state, HOOK, &signed(notice, KEY)).await
}

async fn top_up(h: &Http, token: &str, amount: &str) -> Uuid {
    let (status, body) = h
        .write(
            Method::POST,
            "/api/client/topup",
            token,
            json!({"amount": amount, "provider": "onepayment"}),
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

async fn last_outcome(h: &Http) -> InboxOutcome {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.webhooks().recent(1).await.unwrap()[0].outcome
}

#[tokio::test]
async fn onepayment_по_умолчанию_выключена() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    rubles(&h, &owner).await;
    let (_, list) = h.get("/api/admin/payments/providers", &owner).await;
    let shown = list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "onepayment")
        .unwrap_or_else(|| panic!("{list}"));
    assert_eq!(shown["title"], "1Payment", "{shown}");
    assert_eq!(shown["enabled"], false, "{shown}");
    assert_eq!(shown["configured"], false, "{shown}");
    let client = h.client(5_093_118_903).await;
    let token = h.client_token(client).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(options["methods"], json!([]));
    let (status, refused) = h
        .write(
            Method::POST,
            "/api/client/topup",
            &token,
            json!({"amount": "500", "provider": "onepayment"}),
        )
        .await;
    assert!(status.is_client_error(), "{status} {refused}");
    let body = signed(
        json!({"order_id": "x1", "status": 3, "project_id": 5678, "merchant_price": 500,
               "currency": "RUB", "user_data": Uuid::from_u128(7).to_string()}),
        KEY,
    );
    for path in [HOOK, OLD_HOOK] {
        assert_eq!(
            deliver(&h.state, path, &body).await,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let (status, refused) = h
        .write(Method::PUT, ROUTE, &owner, json!({"enabled": true}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn onepayment_весь_путь_оплаты_на_заглушке() {
    let Some((h, _api, gate)) = stand().await else {
        return;
    };
    let owner = h.owner().await;
    rubles(&h, &owner).await;
    let (status, refused) = h
        .write(
            Method::PUT,
            ROUTE,
            &owner,
            json!({"enabled": true, "config": {
                "partner_id": "shop", "project_id": "5678", "api_key": KEY,
                "shop_url": "https://shop.example.com"
            }}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(refused.to_string().contains("ID партнёра"), "{refused}");
    assert!(!refused.to_string().contains(KEY), "{refused}");
    switch_on(&h, &owner).await;
    for path in ["/api/admin/payments/providers", ROUTE] {
        let (_, shown) = h.get(path, &owner).await;
        assert!(!shown.to_string().contains(KEY), "{shown}");
    }
    let (status, check) = h
        .write(Method::POST, &format!("{ROUTE}/check"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{check}");
    assert_eq!(check["status"], "ok", "{check}");
    assert!(
        check
            .to_string()
            .contains("https://panel.example.com/api/webhooks/pay/onepayment"),
        "{check}"
    );
    assert!(!check.to_string().contains(KEY), "{check}");
    assert_eq!(gate.asked(), 1);
    assert!(gate.forms().is_empty(), "проверка не создаёт счетов");

    let client = h.client(5_093_118_903).await;
    let token = h.client_token(client).await;
    let (_, options) = h.get("/api/client/topup", &token).await;
    assert_eq!(
        options["methods"],
        json!([{"provider": "onepayment", "method": null, "title": "СБП", "hint": "Через приложение банка"}])
    );
    let first = top_up(&h, &token, "500").await;
    let second = top_up(&h, &token, "700").await;
    let silent = top_up(&h, &token, "300").await;
    let declined = top_up(&h, &token, "400").await;

    let forms = gate.forms();
    assert_eq!(forms.len(), 4);
    for (key, value) in [
        ("amount", "500.00"),
        ("payment_type", "sbp"),
        ("shop_url", "https://shop.example.com"),
        ("user_data", first.to_string().as_str()),
        ("description", "STEALTHNET: Пополнение баланса"),
        ("success_url", "https://panel.example.com"),
        ("failure_url", "https://panel.example.com"),
    ] {
        assert_eq!(field(&forms[0], key), value, "{key}");
    }
    assert!(Uuid::parse_str(field(&forms[0], "user_id")).is_ok());
    assert_ne!(field(&forms[0], "user_id"), first.to_string());
    assert_eq!(
        field(&forms[0], "user_id"),
        field(&forms[1], "user_id"),
        "у одного клиента один номер"
    );
    let issued = payment(&h, first).await;
    assert_eq!(issued.provider_txid, None);
    assert_eq!(
        issued.pay_url.as_deref(),
        Some("https://merchant.1payment.com/e2e1")
    );
    let (status, headers, _) = h
        .send(Method::GET, &format!("/api/pay/{first}"), None, None)
        .await;
    assert!(status.is_redirection(), "{status}");
    assert_eq!(
        headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
        Some("https://merchant.1payment.com/e2e1")
    );

    let paid = gate.notice(first, 3);
    let forged = signed(paid.clone(), "guessed-key");
    assert_eq!(
        deliver(&h.state, HOOK, &forged).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        deliver(&h.state, HOOK, &paid).await,
        StatusCode::UNAUTHORIZED
    );
    let cheaper = with(
        signed(with(paid.clone(), json!({"merchant_price": 1})), KEY),
        json!({"merchant_price": 500}),
    );
    assert_eq!(
        deliver(&h.state, HOOK, &cheaper).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        deliver(&h.state, &format!("{HOOK}/sbp"), &signed(paid.clone(), KEY)).await,
        StatusCode::BAD_REQUEST
    );
    for (changes, outcome) in [
        (json!({"test": 1}), InboxOutcome::Ignored),
        (json!({"project_id": 5679}), InboxOutcome::Ignored),
        (json!({"status": 2}), InboxOutcome::Ignored),
        (json!({"payment_type": "refund"}), InboxOutcome::Ignored),
        (json!({"currency": "USD"}), InboxOutcome::AmountMismatch),
        (json!({"currency": "KZT"}), InboxOutcome::AmountMismatch),
        (
            json!({"merchant_price": 499.99}),
            InboxOutcome::AmountMismatch,
        ),
        (json!({"merchant_price": 0}), InboxOutcome::AmountMismatch),
        (
            json!({"user_data": Uuid::from_u128(77).to_string(), "order_id": "nobody1"}),
            InboxOutcome::PaymentNotFound,
        ),
        (
            json!({"user_data": "1psub_77_3", "order_id": "nobody2"}),
            InboxOutcome::PaymentNotFound,
        ),
    ] {
        assert_eq!(
            notify(&h, with(paid.clone(), changes.clone())).await,
            StatusCode::OK,
            "{changes}"
        );
        assert_eq!(last_outcome(&h).await, outcome, "{changes}");
        assert_eq!(balance(&h, &token).await, 0, "{changes}");
        assert_eq!(
            payment(&h, first).await.status,
            PaymentStatus::Pending,
            "{changes}"
        );
    }

    for _ in 0..3 {
        assert_eq!(notify(&h, paid.clone()).await, StatusCode::OK);
        assert_eq!(balance(&h, &token).await, 50_000);
    }
    let resent = with(paid.clone(), json!({"status_time": "2026-11-16T15:10:00Z"}));
    assert_eq!(notify(&h, resent).await, StatusCode::OK);
    assert_eq!(last_outcome(&h).await, InboxOutcome::Duplicate);
    assert_eq!(balance(&h, &token).await, 50_000);
    let done = payment(&h, first).await;
    assert_eq!(done.status, PaymentStatus::Paid);
    assert_eq!(
        done.provider_txid.as_deref(),
        paid["order_id"].as_str(),
        "номер 1Payment сохраняется вместе с оплатой"
    );
    let late = with(paid.clone(), json!({"status": 4}));
    assert_eq!(notify(&h, late).await, StatusCode::OK);
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 50_000);

    let mut bare = with(
        gate.notice(second, 3),
        json!({"currency": "643", "init_price": "700.00"}),
    );
    bare.as_object_mut().unwrap().remove("merchant_price");
    assert_eq!(notify(&h, bare).await, StatusCode::OK);
    assert_eq!(balance(&h, &token).await, 120_000);

    let refused = with(
        gate.notice(declined, 4),
        json!({"status_description": "FAILURE"}),
    );
    assert_eq!(notify(&h, refused).await, StatusCode::OK);
    assert_eq!(payment(&h, declined).await.status, PaymentStatus::Failed);
    assert_eq!(balance(&h, &token).await, 120_000);
    assert_eq!(notify(&h, gate.notice(declined, 3)).await, StatusCode::OK);
    assert_eq!(payment(&h, declined).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 160_000);

    let silent_id = payment(&h, silent).await.id;
    let inbox = h.services().inbox();
    let asked = gate.asked();
    assert_eq!(
        inbox.poll_payment(silent_id).await.unwrap(),
        PollResult::Pending
    );
    assert_eq!(gate.asked(), asked + 1);
    let whole = json!({"status": 3, "test": 0, "project_id": 5678, "merchant_price": 300,
        "currency": "RUB", "payment_type": "sbp"});
    for changes in [
        json!({"status": 2}),
        json!({"test": 1}),
        json!({"project_id": 5679}),
        json!({"merchant_price": 299.99}),
        json!({"currency": "USD"}),
        json!({"payment_type": "refund"}),
    ] {
        gate.change(silent, &whole);
        gate.change(silent, &changes);
        let _ = inbox.poll_payment(silent_id).await;
        assert_eq!(balance(&h, &token).await, 160_000, "{changes}");
        assert_eq!(
            payment(&h, silent).await.status,
            PaymentStatus::Pending,
            "{changes}"
        );
    }
    gate.change(silent, &whole);
    inbox.poll_payment(silent_id).await.unwrap();
    assert_eq!(payment(&h, silent).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 190_000);
    assert_eq!(notify(&h, gate.notice(silent, 3)).await, StatusCode::OK);
    assert_eq!(last_outcome(&h).await, InboxOutcome::Duplicate);
    assert_eq!(balance(&h, &token).await, 190_000);

    let (status, _) = h
        .write(
            Method::POST,
            &format!("/api/admin/payments/{}/refund", done.id.0),
            &owner,
            json!({"method": "provider", "subscription_action": "keep"}),
        )
        .await;
    assert!(status.is_client_error(), "{status}");
    let refund = with(
        paid.clone(),
        json!({"payment_type": "refund", "status": 5, "order_id": "crf_e2e",
               "original_order_id": paid["order_id"], "user_data": "refund-1"}),
    );
    assert_eq!(notify(&h, refund).await, StatusCode::OK);
    assert_eq!(payment(&h, first).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 190_000);

    let mut conn = h.services().store().conn().await.unwrap();
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT headers::text || ' ' || COALESCE(convert_from(body, 'UTF8'), '') || ' ' \
         || COALESCE(parsed::text, '') || ' ' || COALESCE(error, '') \
         FROM webhook_inbox WHERE source = 'onepayment'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert!(rows.len() > 10, "{}", rows.len());
    let sign = signed(paid.clone(), KEY)["sign"].clone();
    for row in &rows {
        assert!(!row.contains(KEY), "{row}");
        assert!(!row.contains(sign.as_str().unwrap()), "{row}");
    }
    let notices: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, text FROM payment_notices WHERE provider = 'onepayment'")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].1.contains("1Payment сообщила о возврате"));
    let kept: Vec<String> = sqlx::query_scalar(
        "SELECT COALESCE(provider_payload::text, '') FROM payments WHERE provider = 'onepayment'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert!(kept.iter().all(|row| !row.contains(KEY)), "{kept:?}");
    let plain: Vec<String> =
        sqlx::query_scalar("SELECT value::text FROM settings WHERE value::text LIKE $1")
            .bind(format!("%{KEY}%"))
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert!(plain.is_empty(), "{plain:?}");
    drop(conn);
    let (status, page) = h
        .get("/api/admin/webhooks?provider=onepayment", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(!page.to_string().contains(KEY), "{page}");
    for item in page["items"].as_array().unwrap() {
        assert_eq!(item["provider_title"], "1Payment", "{item}");
    }
    h.db.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn уведомление_и_опрос_onepayment_вместе_зачисляют_оплату_один_раз() {
    let Some((h, _api, gate)) = stand().await else {
        return;
    };
    let owner = h.owner().await;
    rubles(&h, &owner).await;
    switch_on(&h, &owner).await;
    let client = h.client(5_093_118_904).await;
    let token = h.client_token(client).await;
    let mut expected = 0;
    for round in 0..6 {
        let public = top_up(&h, &token, "500").await;
        let id = payment(&h, public).await.id;
        let paid = gate.notice(public, 3);
        gate.change(public, &json!({"status": 3}));
        let mut work = Vec::new();
        for n in 0..4 {
            let notice = signed(
                with(
                    paid.clone(),
                    json!({"status_time": format!("2026-11-16T15:0{}:00Z", n / 2)}),
                ),
                KEY,
            );
            let path = if n % 2 == 0 { HOOK } else { OLD_HOOK };
            let state = h.state.clone();
            work.push(tokio::spawn(async move {
                deliver(&state, path, &notice).await.as_u16()
            }));
        }
        for _ in 0..3 {
            let state = h.state.clone();
            work.push(tokio::spawn(async move {
                state
                    .services
                    .inbox()
                    .poll_payment(id)
                    .await
                    .map_or(500, |_| 200)
            }));
        }
        let mut codes = Vec::new();
        for task in work {
            codes.push(task.await.unwrap());
        }
        assert!(
            codes.iter().all(|code| matches!(code, 200 | 503)),
            "{codes:?}"
        );
        assert_eq!(notify(&h, paid).await, StatusCode::OK);
        expected += 50_000;
        assert_eq!(
            balance(&h, &token).await,
            expected,
            "круг {round}: {codes:?}"
        );
        assert_eq!(payment(&h, public).await.status, PaymentStatus::Paid);
    }
    let mut conn = h.services().store().conn().await.unwrap();
    let (entries, total): (i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint, COALESCE(sum(delta_minor), 0)::bigint FROM balance_entries \
         WHERE client_id = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!((entries, total), (6, expected));
    let payments: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM payments WHERE provider = 'onepayment' AND status = 'paid'",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(payments, 6);
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn старый_адрес_onepayment_и_платежи_старой_панели() {
    let Some((h, _api, gate)) = stand().await else {
        return;
    };
    let owner = h.owner().await;
    rubles(&h, &owner).await;
    switch_on(&h, &owner).await;
    let client = h.client(5_093_118_905).await;
    let token = h.client_token(client).await;
    let intent = serde_json::to_value(PurchaseIntent::TopUp {
        amount: Money::new(50_000, Currency::Rub),
    })
    .unwrap();
    let (moved, before) = {
        let mut conn = h.services().store().conn().await.unwrap();
        for old_id in ["cmold1", "cmold2"] {
            sqlx::query(
                "INSERT INTO legacy_invoices (source, old_id, provider, old_provider, order_ref, client_id, intent, \
                 label, amount_minor, currency, pay_url, created_at) \
                 VALUES ('stealthnet', $1, 'onepayment', 'onepayment', $2, $3, $4, 'Пополнение баланса', \
                 50000, 'RUB', NULL, now())",
            )
            .bind(old_id)
            .bind(format!("ord-{old_id}"))
            .bind(client.0)
            .bind(&intent)
            .execute(conn.conn())
            .await
            .unwrap();
        }
        let imported = serde_json::to_value(PurchaseIntent::Imported {
            source: "stealthnet".into(),
            old_id: "cmpaid1".into(),
            label: Some("Пополнение баланса".into()),
        })
        .unwrap();
        let sum = Money::new(70_000, Currency::Rub);
        let quote = sn_domain::pricing::Quote {
            currency: Currency::Rub,
            lines: Vec::new(),
            subtotal: sum,
            discount: Money::zero(Currency::Rub),
            total: sum,
            stars: None,
            days: 0,
            extra_devices: 0,
        };
        let order: i64 = sqlx::query_scalar(
            "INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor, created_at, paid_at, fulfilled_at) \
             VALUES ($1, 'topup', 'fulfilled', $2, $3, 'RUB', 70000, now() - interval '40 days', \
             now() - interval '40 days', now() - interval '40 days') RETURNING id",
        )
        .bind(client.0)
        .bind(&imported)
        .bind(serde_json::to_value(&quote).unwrap())
        .fetch_one(conn.conn())
        .await
        .unwrap();
        let moved: i64 = sqlx::query_scalar(
            "INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, provider_payload, \
             refunded_minor, paid_at, created_at) \
             VALUES ($1, $2, 'onepayment', 70000, 'RUB', 'paid', $3, 0, now() - interval '40 days', \
             now() - interval '40 days') RETURNING id",
        )
        .bind(order)
        .bind(client.0)
        .bind(json!({"imported": {"source": "stealthnet", "old_id": "cmpaid1", "external_id": "old1p", "provider": "onepayment"}}))
        .fetch_one(conn.conn())
        .await
        .unwrap();
        let before: Value = sqlx::query_scalar("SELECT to_jsonb(p) FROM payments p WHERE id = $1")
            .bind(moved)
            .fetch_one(conn.conn())
            .await
            .unwrap();
        (moved, before)
    };

    let sold = |number: &str, order: &str| {
        json!({
            "payment_type": "sbp", "order_id": order, "project_id": 5678, "status": 3,
            "status_description": "SUCCESS", "merchant_price": 500, "init_price": 500,
            "user_price": 500, "currency": "RUB", "user_data": number, "account": "sbp",
            "status_code": "0"
        })
    };
    let first = sold("cmold1", "old1p0001");
    assert_eq!(
        deliver(&h.state, OLD_HOOK, &signed(first.clone(), "guessed-key")).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(balance(&h, &token).await, 0);
    assert_eq!(
        deliver(&h.state, OLD_HOOK, &signed(first.clone(), KEY)).await,
        StatusCode::OK
    );
    assert_eq!(last_outcome(&h).await, InboxOutcome::Accepted);
    assert_eq!(balance(&h, &token).await, 50_000);
    let again = with(
        first.clone(),
        json!({"status_time": "2026-11-16T15:30:00Z"}),
    );
    for path in [OLD_HOOK, HOOK] {
        for notice in [&first, &again] {
            assert_eq!(
                deliver(&h.state, path, &signed(notice.clone(), KEY)).await,
                StatusCode::OK,
                "{path}"
            );
            assert_eq!(balance(&h, &token).await, 50_000, "{path}");
        }
    }

    let cheap = with(sold("cmold2", "old1p0002"), json!({"merchant_price": 499}));
    assert_eq!(
        deliver(&h.state, OLD_HOOK, &signed(cheap, KEY)).await,
        StatusCode::OK
    );
    assert_eq!(last_outcome(&h).await, InboxOutcome::AmountMismatch);
    for number in ["cmnobody", "1psub_42_7", "cmpaid1"] {
        let unknown = sold(number, &format!("old-{number}"));
        assert_eq!(
            deliver(&h.state, OLD_HOOK, &signed(unknown, KEY)).await,
            StatusCode::OK,
            "{number}"
        );
        assert_eq!(
            last_outcome(&h).await,
            InboxOutcome::PaymentNotFound,
            "{number}"
        );
    }
    let test = with(sold("cmold2", "old1p0003"), json!({"test": 1}));
    assert_eq!(
        deliver(&h.state, OLD_HOOK, &signed(test, KEY)).await,
        StatusCode::OK
    );
    assert_eq!(last_outcome(&h).await, InboxOutcome::Ignored);
    assert_eq!(balance(&h, &token).await, 50_000);

    let fresh = top_up(&h, &token, "300").await;
    assert_eq!(
        deliver(&h.state, OLD_HOOK, &signed(gate.notice(fresh, 3), KEY)).await,
        StatusCode::OK
    );
    assert_eq!(payment(&h, fresh).await.status, PaymentStatus::Paid);
    assert_eq!(balance(&h, &token).await, 80_000);

    let (status, refund) = h
        .get(&format!("/api/admin/payments/{moved}/refund"), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{refund}");
    assert_eq!(refund["provider"], "onepayment", "{refund}");
    assert_eq!(refund["provider_title"], "1Payment", "{refund}");
    let (status, list) = h
        .get(&format!("/api/admin/payments?id={moved}"), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list.to_string().contains("\"onepayment\""), "{list}");
    let mut conn = h.services().store().conn().await.unwrap();
    let after: Value = sqlx::query_scalar("SELECT to_jsonb(p) FROM payments p WHERE id = $1")
        .bind(moved)
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(after, before, "перенесённый платёж не меняется");
    let marked: Vec<(String, bool)> = sqlx::query_as(
        "SELECT outcome, legacy_invoice_id IS NOT NULL FROM webhook_inbox \
         WHERE legacy_path AND outcome = 'accepted' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        marked,
        [
            ("accepted".to_string(), true),
            ("accepted".to_string(), false)
        ]
    );
    drop(conn);
    h.db.cleanup().await;
}
