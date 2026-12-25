use super::*;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Money, PayCurrency};
use sn_domain::payment::{Payment, PaymentStatus, RefundSubscriptionAction};
use sn_domain::pricing::{TopUpLimits, topup_quote};
use sn_store::NewProviderRefund;

const BALANCE: [&str; 3] = ["balance", "balance_held", "referral_balance"];

async fn admin_id(h: &Http, token: &str) -> i64 {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["admin"]["admin_id"].as_i64().unwrap()
}

async fn custom(h: &Http, owner: &str, email: &str, permissions: Value) -> String {
    let token = h.admin(email, AdminRole::Custom).await;
    let id = admin_id(h, &token).await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            owner,
            json!({ "permissions": permissions }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    token
}

async fn key(h: &Http, owner: &str, permissions: Value) -> String {
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            owner,
            json!({ "name": "Интеграция", "permissions": permissions, "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    created["token"].as_str().unwrap().to_string()
}

async fn add_balance(h: &Http, owner: &str, client: ClientId, minor: i64, key: &str) {
    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/balance", client.0),
            owner,
            json!({ "delta": { "minor": minor, "currency": "USD" }, "comment": "подарок", "idempotency_key": key }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn paid_topup(h: &Http, client: ClientId, minor: i64) -> Payment {
    let amount = Money::new(minor, Currency::Usd);
    let quote = topup_quote(
        amount,
        TopUpLimits {
            min: Money::new(100, Currency::Usd),
            max: Money::new(100_000, Currency::Usd),
        },
    )
    .unwrap();
    let mut tx = h.services().store().begin().await.unwrap();
    let order = tx
        .orders()
        .create(&NewOrder {
            client_id: client,
            subscription_id: None,
            kind: OrderKind::TopUp,
            intent: PurchaseIntent::TopUp { amount },
            quote,
            snapshot: None,
        })
        .await
        .unwrap();
    let payment = tx
        .payments()
        .create(&NewPayment {
            order_id: order.id,
            client_id: client,
            provider: ProviderId::from(providers::CRYPTOPAY),
            till: Default::default(),
            method: None,
            amount: amount.into(),
            expires_at: None,
        })
        .await
        .unwrap();
    tx.payments()
        .transition(payment.id, PaymentStatus::Paid, Some("txid-support"), None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut conn = h.services().store().conn().await.unwrap();
    conn.ledger()
        .append(&NewLedgerEntry {
            client_id: client,
            wallet: Wallet::Main,
            amount,
            kind: LedgerKind::TopUp,
            order_id: Some(order.id),
            payment_id: Some(payment.id),
            admin_id: None,
            comment: None,
            idempotency_key: Some(format!("topup-{}", payment.id.0)),
        })
        .await
        .unwrap();
    payment
}

async fn pending_refund(h: &Http, payment: &Payment, minor: i64) {
    let mut conn = h.services().store().conn().await.unwrap();
    let hold = conn
        .ledger()
        .append(&NewLedgerEntry {
            client_id: payment.client_id,
            wallet: Wallet::Main,
            amount: Money::new(-minor, Currency::Usd),
            kind: LedgerKind::RefundHold,
            order_id: Some(payment.order_id),
            payment_id: Some(payment.id),
            admin_id: None,
            comment: None,
            idempotency_key: Some(format!("hold-{}", payment.id.0)),
        })
        .await
        .unwrap();
    conn.payments()
        .create_provider_refund(&NewProviderRefund {
            payment_id: payment.id,
            amount: sn_domain::money::Amount::new(minor, PayCurrency::Usd),
            subscription_action: RefundSubscriptionAction::Keep,
            reason: Some("клиент передумал".into()),
            admin_id: None,
            provider_refund_id: Some(format!("rf-{}", payment.id.0)),
            hold_entry_id: Some(hold.entry_id),
            bonus_minor: 0,
            requested_at: h.services().now(),
            stop_autorenew: None,
        })
        .await
        .unwrap();
}

async fn referral_credit(h: &Http, client: ClientId, minor: i64) {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.ledger()
        .append(&NewLedgerEntry {
            client_id: client,
            wallet: Wallet::Referral,
            amount: Money::new(minor, Currency::Usd),
            kind: LedgerKind::ReferralCredit,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: None,
            idempotency_key: Some(format!("ref-{}", client.0)),
        })
        .await
        .unwrap();
}

pub(super) async fn rich_client(h: &Http, owner: &str, telegram_id: i64) -> ClientId {
    let client = h.client(telegram_id).await;
    add_balance(h, owner, client, 420, &format!("gift-{telegram_id}")).await;
    let payment = paid_topup(h, client, 300).await;
    pending_refund(h, &payment, 100).await;
    referral_credit(h, client, 250).await;
    client
}

fn minor(body: &Value, field: &str) -> i64 {
    body[field]["minor"]
        .as_i64()
        .unwrap_or_else(|| panic!("нет {field}: {body}"))
}

pub(super) fn assert_balances(body: &Value) {
    assert_eq!(minor(body, "balance"), 620, "{body}");
    assert_eq!(minor(body, "balance_held"), 100, "{body}");
    assert_eq!(minor(body, "referral_balance"), 250, "{body}");
}

fn assert_no_balances(body: &Value) {
    for field in BALANCE {
        assert!(body.get(field).is_none(), "{field}: {body}");
    }
}

pub(super) fn assert_no_payments(body: &Value) {
    assert!(body["stats"].get("paid_total").is_none(), "{body}");
    assert!(body["stats"].get("payments_count").is_none(), "{body}");
    assert!(body["stats"].get("all_payments_count").is_none(), "{body}");
}

pub(super) async fn row(h: &Http, token: &str, client: ClientId) -> Value {
    let (status, page) = h.get("/api/admin/clients?limit=100", token).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["client"]["id"].as_i64() == Some(client.0))
        .cloned()
        .unwrap_or_else(|| panic!("нет клиента {} в списке: {page}", client.0))
}

#[tokio::test]
async fn поддержка_видит_три_баланса_в_карточке_и_списке_но_не_оплаты_и_не_меняет_баланс() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let client = rich_client(&h, &owner, 5_093_118_640).await;
    let card = format!("/api/admin/clients/{}", client.0);

    let (status, full) = h.get(&card, &owner).await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert_balances(&full);
    assert_eq!(full["stats"]["paid_total"]["minor"], 300, "{full}");
    assert_eq!(full["stats"]["payments_count"], 1, "{full}");

    let (status, body) = h.get(&card, &support).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_balances(&body);
    assert_no_payments(&body);
    assert_eq!(body["stats"]["referrals_count"], 0);

    let line = row(&h, &support, client).await;
    assert_eq!(line["balance"]["minor"], 620, "{line}");
    assert!(line["paid_total"].is_null(), "{line}");
    let line = row(&h, &owner, client).await;
    assert_eq!(line["balance"]["minor"], 620, "{line}");
    assert_eq!(line["paid_total"]["minor"], 300, "{line}");

    for query in ["balance=yes", "paid=yes", "paid_from=10", "paid_to=500"] {
        for path in ["/api/admin/clients", "/api/admin/clients/segments"] {
            let (status, body) = h.get(&format!("{path}?{query}"), &support).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}?{query}: {body}");
        }
    }

    let (status, history) = h.get(&format!("{card}/history?limit=50"), &support).await;
    assert_eq!(status, StatusCode::OK, "{history}");
    let items = history["items"].as_array().unwrap();
    assert!(items.iter().all(|e| e["type"] != "payment"), "{history}");
    assert!(
        items.iter().all(|e| e["kind"] != "balance_changed"),
        "{history}"
    );
    let (status, history) = h.get(&format!("{card}/history?limit=50"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{history}");
    assert!(
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "payment"),
        "{history}"
    );

    let (status, section) = h.get(&format!("{card}/referrals"), &support).await;
    assert_eq!(status, StatusCode::OK, "{section}");
    assert!(section.get("money").is_none(), "{section}");

    let (status, body) = h
        .write(
            Method::POST,
            &format!("{card}/balance"),
            &support,
            json!({ "delta": { "minor": 100, "currency": "USD" }, "comment": "x", "idempotency_key": "support-try" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{card}/balance"),
            &support,
            json!({ "delta": { "minor": -100, "currency": "USD" }, "comment": "x", "idempotency_key": "support-take" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (_, after) = h.get(&card, &owner).await;
    assert_balances(&after);
    h.db.cleanup().await;
}

#[tokio::test]
async fn баланс_видят_выборочный_доступ_и_ключи_с_поддержкой_а_наблюдатель_и_прочие_нет() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = rich_client(&h, &owner, 5_093_118_641).await;
    let card = format!("/api/admin/clients/{}", client.0);
    let readonly = h.admin("readonly@example.com", AdminRole::ReadOnly).await;
    let clients_only = custom(
        &h,
        &owner,
        "clients@example.com",
        json!(["clients_read", "clients_write", "clients_login"]),
    )
    .await;
    let refunds = custom(
        &h,
        &owner,
        "refunds@example.com",
        json!(["clients_read", "refunds", "marketing", "settings"]),
    )
    .await;
    let helper = custom(
        &h,
        &owner,
        "helper@example.com",
        json!(["clients_read", "support"]),
    )
    .await;
    let cashier = custom(
        &h,
        &owner,
        "cashier@example.com",
        json!(["clients_read", "money"]),
    )
    .await;
    let plain_key = key(&h, &owner, json!(["clients_read", "clients_write"])).await;
    let support_key = key(&h, &owner, json!(["clients_read", "support"])).await;
    let money_key = key(&h, &owner, json!(["clients_read", "money"])).await;

    for (who, token) in [
        ("наблюдатель", &readonly),
        ("выборочный без поддержки", &clients_only),
        ("выборочный с возвратами", &refunds),
        ("ключ без поддержки", &plain_key),
    ] {
        let (status, body) = h.get(&card, token).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        assert_no_balances(&body);
        assert_no_payments(&body);
        let line = row(&h, token, client).await;
        assert!(line["balance"].is_null(), "{who}: {line}");
        assert!(line["paid_total"].is_null(), "{who}: {line}");
    }

    for (who, token) in [
        ("выборочный с поддержкой", &helper),
        ("ключ с поддержкой", &support_key),
    ] {
        let (status, body) = h.get(&card, token).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        assert_balances(&body);
        assert_no_payments(&body);
        let line = row(&h, token, client).await;
        assert_eq!(line["balance"]["minor"], 620, "{who}: {line}");
        assert!(line["paid_total"].is_null(), "{who}: {line}");
        let (status, body) = h
            .write(
                Method::POST,
                &format!("{card}/balance"),
                token,
                json!({ "delta": { "minor": 100, "currency": "USD" }, "comment": "x", "idempotency_key": format!("try-{who}") }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
    }

    for (who, token) in [
        ("выборочный с деньгами", &cashier),
        ("ключ с деньгами", &money_key),
    ] {
        let (status, body) = h.get(&card, token).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        assert_balances(&body);
        assert_eq!(body["stats"]["paid_total"]["minor"], 300, "{who}: {body}");
        assert_eq!(body["stats"]["payments_count"], 1, "{who}: {body}");
        let line = row(&h, token, client).await;
        assert_eq!(line["paid_total"]["minor"], 300, "{who}: {line}");
    }
    h.db.cleanup().await;
}

async fn taken_owner(h: &Http, token: &str, path: &str, body: Value, code: &str) -> Value {
    let (status, answer) = h.write(Method::PUT, path, token, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"]["code"], code, "{answer}");
    answer["error"]["owner"].clone()
}

#[tokio::test]
async fn окно_переноса_входа_показывает_баланс_поддержке_а_оплаты_только_с_деньгами() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let target = h.client(5_093_118_642).await;
    let busy = rich_client(&h, &owner, 5_093_118_643).await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/clients/{}/email", busy.0),
            &owner,
            json!({ "email": "busy@example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let helper = custom(
        &h,
        &owner,
        "helper@example.com",
        json!(["clients_read", "clients_write", "clients_login", "support"]),
    )
    .await;
    let plain = custom(
        &h,
        &owner,
        "plain@example.com",
        json!(["clients_read", "clients_write", "clients_login"]),
    )
    .await;
    let telegram = format!("/api/admin/clients/{}/telegram", target.0);
    let email = format!("/api/admin/clients/{}/email", target.0);
    let by_telegram = json!({ "telegram_id": 5_093_118_643_i64 });
    let by_email = json!({ "email": "busy@example.com" });

    let full = taken_owner(
        &h,
        &owner,
        &telegram,
        by_telegram.clone(),
        "client.telegram_taken",
    )
    .await;
    assert_eq!(full["balance"]["minor"], 620, "{full}");
    assert_eq!(full["paid_total"]["minor"], 300, "{full}");
    assert_eq!(full["payments_count"], 1, "{full}");

    for (path, body, code) in [
        (&telegram, by_telegram.clone(), "client.telegram_taken"),
        (&email, by_email.clone(), "client.email_taken"),
    ] {
        let seen = taken_owner(&h, &helper, path, body.clone(), code).await;
        assert_eq!(seen["client_id"], busy.0, "{seen}");
        assert_eq!(seen["balance"]["minor"], 620, "{seen}");
        assert!(seen.get("paid_total").is_none(), "{seen}");
        assert!(seen.get("payments_count").is_none(), "{seen}");

        let hidden = taken_owner(&h, &plain, path, body, code).await;
        assert_eq!(hidden["client_id"], busy.0, "{hidden}");
        for field in ["balance", "paid_total", "payments_count"] {
            assert!(hidden.get(field).is_none(), "{field}: {hidden}");
        }
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn подарки_только_участников_без_кода_и_чужой_суммы() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let token = custom(
        &h,
        &owner,
        "gifts@example.com",
        json!(["clients_read", "clients_finance"]),
    )
    .await;
    let reader = custom(
        &h,
        &owner,
        "view@example.com",
        json!(["clients_read", "clients_disconnect"]),
    )
    .await;
    let giver = h.client(777001).await;
    let recipient = h.client(777002).await;
    let other = h.client(777003).await;
    let tariff = h.tariff().await;
    let payment = paid_topup(&h, giver, 900).await;
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query("INSERT INTO gifts (order_id,giver_id,tariff_id,period_id,days,tariff_name,code,status,redeemed_by,redeemed_at,grant_order_id) VALUES ($1,$2,$3,1,30,'Test','ABCD-EFGH-IJKL','redeemed',$4,now(),$1)")
        .bind(payment.order_id.0).bind(giver.0).bind(tariff.id.0).bind(recipient.0).execute(conn.conn()).await.unwrap();
    drop(conn);
    let path = |id: ClientId| format!("/api/admin/clients/{}/gifts?limit=5", id.0);
    assert_eq!(h.get(&path(giver), &reader).await.0, StatusCode::FORBIDDEN);
    for id in [giver, recipient, other] {
        let (status, body) = h.get(&path(id), &token).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body.to_string().contains("ABCD"));
        let items = body["items"].as_array().unwrap();
        if id == other {
            assert!(items.is_empty());
            continue;
        }
        assert_eq!(items.len(), 1);
        let gift = &items[0];
        assert_eq!(gift["status"], "redeemed");
        assert_eq!(gift["redeemed_by"], recipient.0);
        assert!(gift["redeemed_at"].is_string());
        assert_eq!(gift["giver_id"], giver.0);
        assert!(gift.get("code").is_none() && gift.get("public_id").is_none());
        if id == recipient {
            assert!(gift["paid"].is_null());
        } else {
            assert_eq!(gift["paid"]["minor"], 900);
        }
    }
    h.db.cleanup().await;
}
