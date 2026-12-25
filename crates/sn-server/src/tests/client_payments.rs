use super::*;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Amount, Money, PayCurrency};
use sn_domain::payment::{Payment, PaymentStatus, RefundMethod, RefundSubscriptionAction};
use sn_domain::pricing::{TopUpLimits, topup_quote};
use sn_store::{InvoiceUpdate, NewRefund, SessionChannel};

async fn topup_payment(h: &Http, client_id: ClientId, minor: i64, method: Option<&str>) -> Payment {
    let amount = Amount::new(minor, PayCurrency::Usd);
    topup_by(h, client_id, providers::CRYPTOPAY, method, amount).await
}

async fn topup_by(
    h: &Http,
    client_id: ClientId,
    provider: &str,
    method: Option<&str>,
    paying: Amount,
) -> Payment {
    let amount = paying
        .as_money()
        .filter(|money| money.currency == Currency::Usd)
        .unwrap_or(Money::new(1_000, Currency::Usd));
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
            client_id,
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
            client_id,
            provider: ProviderId::from(provider),
            till: Default::default(),
            method: method.map(str::to_string),
            amount: paying,
            expires_at: None,
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    payment
}

async fn move_to(h: &Http, payment: &Payment, to: PaymentStatus) {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.payments()
        .transition(payment.id, to, None, None)
        .await
        .unwrap();
}

async fn invoice(h: &Http, payment: &Payment, tag: &str, expires_at: DateTime<Utc>) {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.payments()
        .attach_invoice(
            payment.id,
            &InvoiceUpdate {
                pay_url: Some(format!("https://pay.crypt.bot/raw-{tag}")),
                provider_txid: Some(format!("txid-{tag}")),
                expires_at: Some(expires_at),
                payload: json!({ "token": format!("payload-{tag}") }),
            },
        )
        .await
        .unwrap();
}

async fn miniapp_token(h: &Http, client: ClientId) -> String {
    h.services()
        .auth()
        .client_session_for(client, SessionChannel::Miniapp, &Default::default(), false)
        .await
        .unwrap()
        .token
}

fn ids(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn история_оплат_только_свои_постранично_и_без_данных_провайдера() {
    let Some(h) = http().await else { return };
    let tariff = h.tariff().await;
    let alice = h.client(5_093_118_501).await;
    let bob = h.client(5_093_118_502).await;

    let bought = h.pending_payment(alice, &tariff).await;
    move_to(&h, &bought, PaymentStatus::Paid).await;
    let topped = topup_payment(&h, alice, 1_000, Some("usdt")).await;
    move_to(&h, &topped, PaymentStatus::Paid).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.refunds()
            .create(&NewRefund {
                bonus_minor: 0,
                payment_id: topped.id,
                amount: Amount::new(300, PayCurrency::Usd),
                method: RefundMethod::Balance,
                subscription_action: RefundSubscriptionAction::Keep,
                reason: Some("ошибка оператора".into()),
                admin_id: None,
                provider_refund_id: Some("refund-secret".into()),
            })
            .await
            .unwrap();
    }
    move_to(&h, &topped, PaymentStatus::PartiallyRefunded).await;
    let dropped = h.pending_payment(alice, &tariff).await;
    move_to(&h, &dropped, PaymentStatus::Canceled).await;
    let late = topup_payment(&h, alice, 2_000, Some("repeat")).await;
    invoice(&h, &late, "late", start() - Duration::minutes(5)).await;
    let open = h.pending_payment(alice, &tariff).await;
    invoice(&h, &open, "open", start() + Duration::minutes(30)).await;
    let foreign = h.pending_payment(bob, &tariff).await;
    invoice(&h, &foreign, "foreign", start() + Duration::minutes(30)).await;

    let token = h.client_token(alice).await;
    let (status, page) = h.get("/api/client/payments", &token).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let expected: Vec<String> = [&open, &late, &dropped, &topped, &bought]
        .iter()
        .map(|p| p.public_id.to_string())
        .collect();
    assert_eq!(ids(&page), expected);
    assert!(page["next"].is_null());
    let raw = page.to_string();
    for secret in [
        "raw-open",
        "raw-late",
        "txid-open",
        "payload-open",
        "refund-secret",
        "ошибка оператора",
        foreign.public_id.to_string().as_str(),
    ] {
        assert!(!raw.contains(secret), "в ответе есть {secret}: {raw}");
    }
    for field in ["provider_txid", "provider_payload", "order_id", "client_id"] {
        assert!(!raw.contains(field), "в ответе есть поле {field}");
    }

    let items = page["items"].as_array().unwrap();
    assert_eq!(items[0]["status"], "pending");
    assert_eq!(items[0]["pay_url"], format!("/api/pay/{}", open.public_id));
    assert_eq!(items[0]["method"], "Криптовалюта");
    assert_eq!(items[0]["purchase"]["kind"], "new");
    assert_eq!(items[0]["purchase"]["tariff"], "Стандарт");
    assert_eq!(items[0]["purchase"]["days"], 90);
    assert_eq!(items[0]["purchase"]["months"], 3);
    assert_eq!(items[1]["status"], "pending");
    assert!(items[1]["pay_url"].is_null(), "время оплаты вышло");
    assert_eq!(items[1]["purchase"]["kind"], "top_up");
    assert_eq!(items[1]["method"], "Криптовалюта");
    assert_eq!(items[2]["status"], "canceled");
    assert!(items[2]["pay_url"].is_null());
    assert_eq!(items[3]["status"], "partially_refunded");
    assert_eq!(
        items[3]["amount"],
        json!({"minor": 1000, "currency": "USD"})
    );
    assert_eq!(
        items[3]["refunded"],
        json!({"minor": 300, "currency": "USD"})
    );
    assert_eq!(items[3]["purchase"]["label"], "Пополнение баланса");
    assert_eq!(items[3]["method"], "Криптовалюта, USDT");
    assert_eq!(items[4]["status"], "paid");
    assert!(items[4]["refunded"].is_null());
    assert!(items[4]["paid_at"].is_string());

    let mut walked = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            Some(before) => format!("/api/client/payments?limit=2&before={before}"),
            None => "/api/client/payments?limit=2".to_string(),
        };
        let (status, page) = h.get(&path, &token).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let chunk = ids(&page);
        assert!(chunk.len() <= 2);
        walked.extend(chunk);
        match page["next"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert_eq!(walked, expected);

    let (status, refused) = h
        .get(
            &format!("/api/client/payments?before={}", foreign.public_id),
            &token,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");

    let other = h.client_token(bob).await;
    let (status, page) = h.get("/api/client/payments", &other).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page), [foreign.public_id.to_string()]);
    let (status, _) = h
        .get(&format!("/api/client/payments/{}", open.public_id), &other)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["payments_count"], 2);
    h.db.cleanup().await;
}

#[tokio::test]
async fn число_у_истории_оплат_считает_баланс_и_звёзды_а_карточка_в_панели_прежняя() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let tariff = h.tariff().await;
    let alice = h.client(5_093_118_521).await;
    let bob = h.client(5_093_118_522).await;
    let token = h.client_token(alice).await;

    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["payments_count"], 0, "{me}");

    let card = h.pending_payment(alice, &tariff).await;
    let mut done = vec![card];
    for (provider, amount) in [
        (providers::BALANCE, Amount::new(299, PayCurrency::Usd)),
        (providers::STARS, Amount::new(150, PayCurrency::Xtr)),
        (providers::YOOKASSA, Amount::new(49_900, PayCurrency::Rub)),
    ] {
        done.push(topup_by(&h, alice, provider, None, amount).await);
    }
    for payment in &done {
        move_to(&h, payment, PaymentStatus::Paid).await;
    }
    move_to(&h, &done[0], PaymentStatus::PartiallyRefunded).await;
    let dropped = h.pending_payment(alice, &tariff).await;
    move_to(&h, &dropped, PaymentStatus::Canceled).await;
    topup_payment(&h, alice, 500, None).await;
    let foreign = h.pending_payment(bob, &tariff).await;
    move_to(&h, &foreign, PaymentStatus::Paid).await;

    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["payments_count"], 4, "{me}");
    let mini = miniapp_token(&h, alice).await;
    let (status, me) = h.get("/api/client/me", &mini).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["payments_count"], 4, "{me}");

    let path = format!("/api/admin/clients/{}", alice.0);
    let (status, full) = h.get(&path, &owner).await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert_eq!(full["stats"]["payments_count"], 1, "{full}");
    assert!(full["stats"].get("all_payments_count").is_none(), "{full}");
    let (status, seen) = h.get(&path, &support).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert!(seen["stats"].get("payments_count").is_none(), "{seen}");
    assert!(seen["stats"].get("all_payments_count").is_none(), "{seen}");
    h.db.cleanup().await;
}

async fn credit(h: &Http, client_id: ClientId, kind: LedgerKind, minor: i64, key: &str) {
    let mut tx = h.services().store().begin().await.unwrap();
    tx.ledger()
        .append(&NewLedgerEntry {
            client_id,
            wallet: Wallet::Main,
            amount: Money::new(minor, Currency::Usd),
            kind,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: Some("служебная пометка".into()),
            idempotency_key: Some(key.into()),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

fn bonuses(page: &Value) -> Vec<(String, i64)> {
    page["bonuses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bonus| {
            (
                bonus["kind"].as_str().unwrap().to_string(),
                bonus["amount"]["minor"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn бонусы_за_почту_и_канал_видны_в_истории_оплат_только_владельцу() {
    let Some(h) = http().await else { return };
    let tariff = h.tariff().await;
    let alice = h.client(5_093_118_511).await;
    let bob = h.client(5_093_118_512).await;
    let carol = h.client(5_093_118_513).await;
    let first = h.pending_payment(alice, &tariff).await;
    move_to(&h, &first, PaymentStatus::Paid).await;
    credit(
        &h,
        alice,
        LedgerKind::EmailBonus,
        5_000,
        "t:bonus:email:alice",
    )
    .await;
    credit(
        &h,
        alice,
        LedgerKind::Contest,
        7_000,
        "t:bonus:contest:alice",
    )
    .await;
    credit(
        &h,
        alice,
        LedgerKind::ChannelBonus,
        3_000,
        "t:bonus:channel:alice",
    )
    .await;
    credit(&h, bob, LedgerKind::EmailBonus, 4_000, "t:bonus:email:bob").await;
    let second = h.pending_payment(alice, &tariff).await;
    move_to(&h, &second, PaymentStatus::Paid).await;

    let token = h.client_token(alice).await;
    let (status, page) = h.get("/api/client/payments?limit=1", &token).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(ids(&page), [second.public_id.to_string()]);
    assert_eq!(
        bonuses(&page),
        [
            ("channel_bonus".to_string(), 3_000),
            ("email_bonus".to_string(), 5_000)
        ]
    );
    let bonus = &page["bonuses"][0];
    assert_eq!(bonus["amount"]["currency"], "USD");
    assert!(bonus["created_at"].is_string());
    let raw = page.to_string();
    for secret in ["t:bonus", "служебная пометка", "contest"] {
        assert!(!raw.contains(secret), "в ответе есть {secret}: {raw}");
    }

    let next = page["next"].as_str().unwrap();
    let (status, later) = h
        .get(
            &format!("/api/client/payments?limit=1&before={next}"),
            &token,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{later}");
    assert_eq!(ids(&later), [first.public_id.to_string()]);
    assert!(later.get("bonuses").is_none(), "{later}");

    let other = h.client_token(bob).await;
    let (status, page) = h.get("/api/client/payments", &other).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(ids(&page).is_empty());
    assert_eq!(bonuses(&page), [("email_bonus".to_string(), 4_000)]);

    let empty = h.client_token(carol).await;
    let (status, page) = h.get("/api/client/payments", &empty).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"], json!([]));
    assert_eq!(page["bonuses"], json!([]));
    h.db.cleanup().await;
}

async fn shown_presets(h: &Http, token: &str) -> Vec<i64> {
    let (status, options) = h.get("/api/client/topup", token).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    options["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["minor"].as_i64().unwrap())
        .collect()
}

async fn put_core(h: &Http, owner: &str, body: Value) -> (StatusCode, Value) {
    h.write(Method::PUT, "/api/admin/settings/core", owner, body)
        .await
}

#[tokio::test]
async fn свои_суммы_пополнения_видны_клиенту_и_вне_пределов_не_сохраняются() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(5_093_118_504).await;
    let cabinet = h.client_token(client).await;
    let mini = miniapp_token(&h, client).await;

    let (status, core) = h.get("/api/admin/settings/core", &owner).await;
    assert_eq!(status, StatusCode::OK, "{core}");
    assert_eq!(core["topup_steps"], json!([500, 1000, 2000, 5000]));
    assert_eq!(core["settings"]["topup_amounts"], json!({}));
    assert_eq!(
        shown_presets(&h, &cabinet).await,
        [500, 1_000, 2_000, 5_000]
    );

    let (status, body) = put_core(&h, &owner, json!({"topup_amounts": [5_000, 300, 1_500]})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["settings"]["topup_amounts"],
        json!({"USD": [5000, 300, 1500]})
    );
    for token in [&cabinet, &mini] {
        assert_eq!(shown_presets(&h, token).await, [5_000, 300, 1_500]);
    }

    for (amounts, message) in [
        (json!([50, 300]), "$0.50 меньше минимума $1.00"),
        (
            json!([300, 200_000]),
            "$2\u{a0}000.00 больше максимума $1\u{a0}000.00",
        ),
        (json!([300, 300]), "$3.00 указана дважды"),
        (json!([0]), "Сумма должна быть больше нуля"),
        (
            json!([200, 300, 400, 500, 600, 700, 800]),
            "Сумм не может быть больше 6",
        ),
    ] {
        let (status, refused) = put_core(&h, &owner, json!({"topup_amounts": amounts})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["error"]["code"], "settings.topup_amounts");
        assert_eq!(refused["error"]["message"], message);
    }
    let (status, refused) = put_core(
        &h,
        &owner,
        json!({"topup": {"min_minor": 1_000, "max_minor": 3_000}}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "$50.00 больше максимума $30.00"
    );
    assert_eq!(shown_presets(&h, &cabinet).await, [5_000, 300, 1_500]);

    let (status, body) = put_core(
        &h,
        &owner,
        json!({"topup": {"min_minor": 1_000, "max_minor": 3_000}, "topup_amounts": [1_500, 3_000]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(shown_presets(&h, &cabinet).await, [1_500, 3_000]);
    let (status, body) = put_core(
        &h,
        &owner,
        json!({"topup": {"min_minor": 100, "max_minor": 100_000}, "topup_amounts": [700, 1_500]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = put_core(&h, &owner, json!({"currency": "RUB"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["topup_steps"], json!([30000, 50000, 100000, 200000]));
    let (status, body) = put_core(
        &h,
        &owner,
        json!({"topup": {"min_minor": 10_000, "max_minor": 10_000_000}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        shown_presets(&h, &cabinet).await,
        [30_000, 50_000, 100_000, 200_000]
    );
    let (status, refused) = put_core(&h, &owner, json!({"topup_amounts": [15_050]})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "Суммы в рублях — целые, без копеек"
    );
    let (status, refused) = put_core(&h, &owner, json!({"topup_amounts": [5_000]})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "50\u{a0}₽ меньше минимума 100\u{a0}₽"
    );
    let (status, body) = put_core(&h, &owner, json!({"topup_amounts": [15_000, 30_000]})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["settings"]["topup_amounts"],
        json!({"USD": [700, 1500], "RUB": [15000, 30000]})
    );
    assert_eq!(shown_presets(&h, &mini).await, [15_000, 30_000]);

    let (status, body) = put_core(&h, &owner, json!({"currency": "USD"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(shown_presets(&h, &cabinet).await, Vec::<i64>::new());
    let (status, body) = put_core(
        &h,
        &owner,
        json!({"topup": {"min_minor": 100, "max_minor": 100_000}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(shown_presets(&h, &cabinet).await, [700, 1_500]);
    let (status, body) = put_core(&h, &owner, json!({"topup_amounts": []})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["settings"]["topup_amounts"],
        json!({"RUB": [15000, 30000]})
    );
    assert_eq!(
        shown_presets(&h, &cabinet).await,
        [500, 1_000, 2_000, 5_000]
    );

    let (status, journal) = h.get("/api/admin/audit?action=settings.core", &owner).await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    let latest = journal["items"][0].to_string();
    assert!(
        latest.contains("Кнопки сумм пополнения") && latest.contains("автоматически"),
        "{latest}"
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_отдаёт_суммы_и_способы_своего_канала_и_прячется_с_выключенным_балансом() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/cryptopay",
            &owner,
            json!({
                "enabled": true,
                "config": {"api_token": "1234:AAA"},
                "channels": {"cabinet": true, "bot": true, "miniapp": false}
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/core",
            &owner,
            json!({"topup": {"min_minor": 1_000, "max_minor": 3_000}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let client = h.client(5_093_118_503).await;
    let cabinet = h.client_token(client).await;
    let mini = miniapp_token(&h, client).await;
    let (status, options) = h.get("/api/client/topup", &cabinet).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(options["currency"], "USD");
    assert_eq!(options["balance"], json!({"minor": 0, "currency": "USD"}));
    assert_eq!(options["min"], json!({"minor": 1000, "currency": "USD"}));
    assert_eq!(options["max"], json!({"minor": 3000, "currency": "USD"}));
    let presets: Vec<i64> = options["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["minor"].as_i64().unwrap())
        .collect();
    assert_eq!(presets, [1_000, 2_000]);
    assert_eq!(
        options["methods"],
        json!([{"provider": "cryptopay", "method": null, "title": "Криптовалюта", "hint": "USDT, TON, BTC"}])
    );

    let (status, options) = h.get("/api/client/topup", &mini).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(options["methods"], json!([]));
    let (status, refused) = h
        .write(
            Method::POST,
            "/api/client/topup",
            &mini,
            json!({"amount": "15", "provider": "cryptopay"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "checkout.method_unavailable");
    let (status, refused) = h
        .write(
            Method::POST,
            "/api/client/topup",
            &cabinet,
            json!({"amount": "5", "provider": "cryptopay", "return_url": "https://evil.example/"}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["error"]["code"], "balance.topup_out_of_range");

    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/payments/providers/balance",
            &owner,
            json!({"enabled": false}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for token in [&cabinet, &mini] {
        let (status, refused) = h.get("/api/client/topup", token).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["error"]["code"], "balance.disabled");
        let (_, me) = h.get("/api/client/me", token).await;
        assert_eq!(me["balance_enabled"], false);
    }
    let (status, history) = h.get("/api/client/payments", &cabinet).await;
    assert_eq!(status, StatusCode::OK, "{history}");
    assert_eq!(history["items"], json!([]));
    h.db.cleanup().await;
}

#[tokio::test]
async fn клиент_отменяет_только_свой_неоплаченный_счёт() {
    let Some(h) = http().await else { return };
    let tariff = h.tariff().await;
    let mine = h.client(8_106_001).await;
    let other = h.client(8_106_002).await;
    let token = h.client_token(mine).await;
    let open = h.pending_payment(mine, &tariff).await;
    let foreign = h.pending_payment(other, &tariff).await;
    let paid = topup_payment(&h, mine, 700, None).await;
    move_to(&h, &paid, PaymentStatus::Paid).await;
    let cancel = |payment: &Payment| format!("/api/client/payments/{}/cancel", payment.public_id);

    let (status, _, body) = h
        .send(Method::POST, &cancel(&foreign), Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _, body) = h.send(Method::POST, &cancel(&open), None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let (status, _, body) = h
        .send(Method::POST, &cancel(&open), Some(&token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["payment_id"], open.public_id.to_string());
    assert_eq!(body["status"], "canceled");
    assert_eq!(body["order_status"], "canceled");
    assert!(body["pay_url"].is_null(), "{body}");
    let (status, view) = h
        .get(&format!("/api/client/payments/{}", open.public_id), &token)
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["status"], "canceled");
    for payment in [&open, &paid] {
        let (status, _, body) = h
            .send(Method::POST, &cancel(payment), Some(&token), None)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "payment.cancel_status");
    }
    let (status, _, body) = h
        .send(
            Method::POST,
            "/api/client/payments/not-a-uuid/cancel",
            Some(&token),
            None,
        )
        .await;
    assert!(status.is_client_error(), "{status} {body}");
    let still: String = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_scalar("SELECT status FROM payments WHERE id = $1")
            .bind(foreign.id.0)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(still, "pending");
    h.db.cleanup().await;
}

async fn card_shop(h: &Http) {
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
            "/api/admin/payments/providers/yookassa",
            &owner,
            json!({ "enabled": true, "config": { "shop_id": "100500", "secret_key": "test_key" } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn sealed(token: &str) -> sn_store::SealedSecret {
    sn_store::SecretBox::from_base64(&sn_store::SecretBox::generate_key_base64())
        .unwrap()
        .seal_str("test", token)
        .unwrap()
}

#[tokio::test]
async fn сохранённый_способ_оплаты_виден_только_владельцу_и_без_секретов() {
    let Some(h) = http().await else {
        panic!("SN_TEST_DATABASE_URL required")
    };
    card_shop(&h).await;
    let alice = h.client(8_119_001).await;
    let bob = h.client(8_119_002).await;
    let token = h.client_token(alice).await;
    let bob_token = h.client_token(bob).await;
    let (status, empty) = h.get("/api/client/payment-methods", &token).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty, json!({ "items": [] }));
    let id = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.saved_methods()
            .save(bob, "yookassa", &sealed("pm_bob"), Some("Visa •• 1111"))
            .await
            .unwrap();
        conn.saved_methods()
            .save(alice, "other", &sealed("pm_other"), None)
            .await
            .unwrap();
        let old = conn
            .saved_methods()
            .save(alice, "yookassa", &sealed("pm_old"), None)
            .await
            .unwrap();
        conn.saved_methods().revoke(old).await.unwrap();
        conn.saved_methods()
            .save(
                alice,
                "yookassa",
                &sealed("pm_never_expose"),
                Some("Visa •• 4242"),
            )
            .await
            .unwrap()
    };
    let (status, page) = h.get("/api/client/payment-methods", &token).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        page,
        json!({ "items": [{ "id": id, "provider": "yookassa", "title": "ЮKassa" }] })
    );
    assert!(!page.to_string().contains("4242"));
    let (_, other) = h.get("/api/client/payment-methods", &bob_token).await;
    assert_eq!(other["items"].as_array().unwrap().len(), 1);
    assert_ne!(other["items"][0]["id"], json!(id));
    let (status, _, _) = h
        .send(Method::GET, "/api/client/payment-methods", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    h.db.cleanup().await;
}

#[tokio::test]
async fn клиент_отвязывает_только_свой_способ_оплаты_и_не_трогает_новый() {
    let Some(h) = http().await else {
        panic!("SN_TEST_DATABASE_URL required")
    };
    card_shop(&h).await;
    let alice = h.client(8_119_011).await;
    let bob = h.client(8_119_012).await;
    let token = h.client_token(alice).await;
    let foreign = h.client_token(bob).await;
    let id = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.saved_methods()
            .save(
                alice,
                "yookassa",
                &sealed("pm_unlink"),
                Some("Visa •• 4242"),
            )
            .await
            .unwrap()
    };
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["autorenew_card"], json!(true));
    let path = format!("/api/client/payment-methods/{id}");
    let (status, _, _) = h.send(Method::DELETE, &path, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = h.write(Method::DELETE, &path, &foreign, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, still) = h.get("/api/client/payment-methods", &token).await;
    assert_eq!(still["items"][0]["id"], json!(id));
    let (status, body) = h.write(Method::DELETE, &path, &token, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "ok": true }));
    let (_, page) = h.get("/api/client/payment-methods", &token).await;
    assert_eq!(page, json!({ "items": [] }));
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["autorenew_card"], json!(false));
    let mut conn = h.services().store().conn().await.unwrap();
    let journal: Vec<(String, String, Option<i64>, Value)> = sqlx::query_as(
        "SELECT actor_kind, entity_kind, entity_id, details FROM audit_log \
         WHERE action = 'payment.saved_method_unlinked'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(journal.len(), 1, "{journal:?}");
    assert_eq!(
        (journal[0].0.as_str(), journal[0].1.as_str(), journal[0].2),
        ("client", "client", Some(alice.0))
    );
    assert_eq!(journal[0].3["provider"], json!("yookassa"));
    let (status, _) = h.write(Method::DELETE, &path, &token, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let replacement = conn
        .saved_methods()
        .save(alice, "yookassa", &sealed("pm_new"), None)
        .await
        .unwrap();
    drop(conn);
    let (status, _) = h.write(Method::DELETE, &path, &token, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, page) = h.get("/api/client/payment-methods", &token).await;
    assert_eq!(page["items"][0]["id"], json!(replacement));
    h.db.cleanup().await;
}
