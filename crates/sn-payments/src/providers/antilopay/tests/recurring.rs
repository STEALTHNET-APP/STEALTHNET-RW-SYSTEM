use super::*;
use sn_domain::payment::RECURRING_METHOD;

const RP: &str = "RP26112400001";
const CHARGE: &str = "APAY26110002";
const URL: &str = "https://gate.antilopay.com/payment/APAY26110001";

fn on() -> ProviderConfig {
    let mut config = settings();
    config.set("recurring", json!(true));
    config
}

fn monthly(days: u32) -> InvoiceRequest {
    let mut request = invoice(rub(29_900), Some("client@example.com"));
    request.method = Some(RECURRING_METHOD.into());
    request.term_days = Some(days);
    request
}

fn first(status: &str) -> Value {
    let mut body = checked(status, 299.0);
    body["recurrent_id"] = json!(RP);
    body
}

fn charge(id: &str, status: &str, ctime: &str) -> Value {
    json!({
        "payment_id": id, "ctime": ctime, "amount": 290.0, "original_amount": 299.0,
        "fee": 9.0, "status": status, "currency": "RUB", "recurrent_id": RP
    })
}

fn series(status: &str, payments: Value) -> Value {
    let next = (chrono::Utc::now() + chrono::Duration::days(30)).format("%Y-%m-%d");
    json!({
        "code": 0, "recurrent_id": RP, "status": status, "type": "MONTH",
        "start_date": "2026-11-24", "next_payment_date": next.to_string(), "payments": payments
    })
}

fn told(payment: &Value) -> WebhookRequest {
    let mut body = payment.clone();
    body["type"] = json!("payment");
    signed(serde_json::to_vec(&body).unwrap())
}

async fn known(first_payment: Value, recurrent: Value) -> (MockServer, Antilopay) {
    let server = api("/payment/check", first_payment).await;
    answers(&server, "/payment/recurrent/check", 200, recurrent).await;
    let provider = Antilopay::with_api_base(server.uri());
    (server, provider)
}

#[test]
fn сроки_которые_antilopay_умеет_списывать() {
    let provider = Antilopay::new();
    let every = |days: u32, price: Money| {
        provider
            .renewal_term(&on(), days, price)
            .map(|t| (t.periodicity, t.every))
    };
    let price = Money::new(29_900, Currency::Rub);
    for (days, code, text) in [
        (7, "week", "раз в неделю"),
        (30, "month", "раз в месяц"),
        (31, "month", "раз в месяц"),
        (90, "quarter", "раз в 3 месяца"),
        (92, "quarter", "раз в 3 месяца"),
        (365, "year", "раз в год"),
    ] {
        assert_eq!(every(days, price), Some((code.into(), text.into())));
        assert!(provider.renewal_cycle(code).is_some());
    }
    for days in [1, 14, 29, 45, 60, 180, 730] {
        assert_eq!(every(days, price), None, "{days}");
    }
    assert_eq!(every(30, Money::new(500, Currency::Usd)), None);
    assert_eq!(every(30, Money::new(0, Currency::Rub)), None);
    assert!(!provider.renewals_enabled(&settings()));
    assert!(provider.renewals_enabled(&on()));
}

#[tokio::test]
async fn счёт_с_автопродлением_просит_подписку_по_сбп() {
    let server = api(
        "/payment/create",
        json!({"code": 0, "payment_id": TX, "payment_url": URL}),
    )
    .await;
    let provider = Antilopay::with_api_base(server.uri());
    let created = provider.create_invoice(&on(), &monthly(30)).await.unwrap();
    let recurring = &created.payload["recurring"];
    assert_eq!(recurring["series"], PAYMENT.to_string());
    assert_eq!(recurring["periodicity"], "month");
    assert_eq!(recurring["amount"], 29_900);
    let mut plain = monthly(30);
    plain.method = Some("sbp".into());
    let single = provider.create_invoice(&on(), &plain).await.unwrap();
    assert!(single.payload.get("recurring").is_none());
    let bodies = sent(
        &server.received_requests().await.unwrap(),
        "/payment/create",
    );
    assert_eq!(
        bodies[0]["recurrent"],
        json!({"type": "MONTH", "category": "SUBSCRIPTION", "delay": 0, "delay_type": "DAY"})
    );
    assert_eq!(bodies[0]["prefer_methods"], json!(["SBP"]));
    assert!(bodies[1].get("recurrent").is_none());
}

#[tokio::test]
async fn без_переключателя_и_на_чужом_сроке_подписка_не_создаётся() {
    let server = api("/payment/create", json!({"code": 0})).await;
    let provider = Antilopay::with_api_base(server.uri());
    for (config, days) in [(settings(), 30), (on(), 45)] {
        assert!(
            provider
                .create_invoice(&config, &monthly(days))
                .await
                .is_err()
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn оформление_подтверждает_подписку_но_не_засчитывает_деньги() {
    let start = first("SUCCESS");
    let (_server, provider) = known(start.clone(), series("ACTIVE", json!([start]))).await;
    let outcome = provider.parse_webhook(&on(), &told(&start)).await.unwrap();
    assert_ne!(outcome.status, ProviderStatus::Paid);
    let Some(OutcomeSignal::Renewal {
        event: RenewalEvent::Activated { series, alias },
    }) = outcome.signal
    else {
        panic!("ожидалось подтверждение подписки: {outcome:?}");
    };
    assert_eq!(series, PAYMENT.to_string());
    assert_eq!(alias.as_deref(), Some(RP));
}

#[tokio::test]
async fn списание_приходит_продлением_с_номером_подписки() {
    let start = first("SUCCESS");
    let next = charge(CHARGE, "SUCCESS", "2026-11-24 16:06:10.000000");
    let (_server, provider) = known(
        start.clone(),
        series("ACTIVE", json!([next.clone(), start])),
    )
    .await;
    let outcome = provider.parse_webhook(&on(), &told(&next)).await.unwrap();
    assert_eq!(outcome.status, ProviderStatus::Paid);
    assert_eq!(outcome.amount, Some(rub(29_900)));
    let Some(PaymentRef::Renewal(renewal)) = &outcome.payment else {
        panic!("ожидалось продление: {outcome:?}");
    };
    assert_eq!(renewal.series, PAYMENT.to_string());
    assert_eq!(renewal.alias.as_deref(), Some(RP));
    assert_eq!(renewal.txid, CHARGE);
    assert!(renewal.next_charge_at.is_some());

    let state = provider
        .fetch_renewal(&on(), &PAYMENT.to_string())
        .await
        .unwrap();
    assert_eq!(state.status, RenewalStatus::Active);
    assert_eq!(state.alias.as_deref(), Some(RP));
    let ids: Vec<&str> = state.charges.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [CHARGE], "оформление не считается списанием");
    let confirm = |id: &'static str| {
        let provider = &provider;
        async move {
            provider
                .confirm_renewal(&on(), &PAYMENT.to_string(), id)
                .await
                .unwrap()
        }
    };
    assert!(confirm(TX).await.is_none());
    assert!(confirm("APAY999").await.is_none());
    assert_eq!(
        confirm(CHARGE).await.map(|o| o.status),
        Some(ProviderStatus::Paid)
    );
}

#[tokio::test]
async fn неудачное_списание_сообщает_о_просрочке() {
    let start = first("SUCCESS");
    let failed = charge(CHARGE, "FAIL", "2026-12-24 16:06:10.000000");
    for (status, over) in [("ACTIVE_FAILED", false), ("ERROR", true)] {
        let (_server, provider) = known(
            start.clone(),
            series(status, json!([start.clone(), failed.clone()])),
        )
        .await;
        let outcome = provider.parse_webhook(&on(), &told(&failed)).await.unwrap();
        let Some(OutcomeSignal::Renewal { event }) = outcome.signal else {
            panic!("ожидалось событие подписки");
        };
        assert_eq!(matches!(event, RenewalEvent::Failed { .. }), over);
        assert_eq!(matches!(event, RenewalEvent::PastDue { .. }), !over);
    }
}

#[tokio::test]
async fn поддельное_уведомление_о_списании_не_проходит() {
    let start = first("SUCCESS");
    let (_server, provider) = known(start.clone(), series("ACTIVE", json!([start]))).await;
    let made_up = charge("APAY26119999", "SUCCESS", "2026-12-24 16:06:10.000000");
    assert!(
        provider
            .parse_webhook(&on(), &told(&made_up))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn отмена_идёт_по_номеру_подписки_или_первого_платежа() {
    for (payment, key, id) in [
        (first("SUCCESS"), "recurrent_id", RP),
        (checked("PENDING", 299.0), "transaction_id", TX),
    ] {
        let server = api("/payment/check", payment).await;
        answers(
            &server,
            "/payment/recurrent/cancel",
            200,
            json!({"code": 0}),
        )
        .await;
        let provider = Antilopay::with_api_base(server.uri());
        let done = provider
            .cancel_renewal(&on(), &PAYMENT.to_string(), "")
            .await
            .unwrap();
        assert_eq!(done, RenewalCancel::Cancelled);
        let bodies = sent(
            &server.received_requests().await.unwrap(),
            "/payment/recurrent/cancel",
        );
        assert_eq!(bodies, [json!({"project_identificator": SHOP, key: id})]);
    }
}

#[tokio::test]
async fn отказ_в_отмене_живой_подписки_остаётся_ошибкой() {
    for (status, fine) in [("ACTIVE", false), ("CANCEL", true)] {
        let start = first("SUCCESS");
        let (server, provider) = known(start.clone(), series(status, json!([start]))).await;
        answers(
            &server,
            "/payment/recurrent/cancel",
            200,
            json!({"code": 28, "error": "not active"}),
        )
        .await;
        let done = provider
            .cancel_renewal(&on(), &PAYMENT.to_string(), "")
            .await;
        assert_eq!(done.is_ok(), fine, "{status}: {done:?}");
    }
}
