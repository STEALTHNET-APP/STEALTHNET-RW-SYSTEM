use super::*;
use crate::Actor;
use sn_store::PaymentNotice;

const TELEGRAM: i64 = 8_200;

fn usd(minor: i64) -> Amount {
    Amount::new(minor, PayCurrency::Usd)
}

fn event(payment: &Payment, status: ProviderStatus, key: &str) -> WebhookOutcome {
    WebhookOutcome {
        event_key: key.into(),
        ..outcome(payment, status)
    }
}

async fn setup() -> Option<(Kit, Arc<Kassa>, AdminId, ClientId, Tariff)> {
    let kassa = Arc::new(Kassa::default());
    *kassa.refund_completed.lock().unwrap() = true;
    let kit = kassa_kit(kassa.clone()).await?;
    let admin = admin(&kit).await;
    let client_id = client(&kit.services, TELEGRAM).await;
    let tariff = standard(&kit.services).await;
    Some((kit, kassa, admin, client_id, tariff))
}

async fn remove(kit: &Kit, client_id: ClientId, admin: AdminId) {
    kit.services
        .clients()
        .delete(client_id, Actor::Admin(admin))
        .await
        .unwrap();
    jobs(&kit.services).await;
}

async fn notices(kit: &Kit) -> Vec<PaymentNotice> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payment_notices()
        .between(0, i64::MAX, 100)
        .await
        .unwrap()
}

async fn cards(kit: &Kit) -> i64 {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM saved_payment_methods")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn returned(kit: &Kit, payment: &Payment, admin: AdminId) {
    let command = refund_command(None, RefundSubscriptionAction::Keep, None);
    let done = kit
        .services
        .inbox()
        .refund(payment.id, &command, admin)
        .await
        .unwrap();
    assert_eq!(done.status, PaymentStatus::Refunded);
}

async fn reason_of(kit: &Kit, payment: &Payment) -> String {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.orders()
        .review_reason(payment.order_id)
        .await
        .unwrap()
        .unwrap()
}

const BUTTON: &str = "кнопкой «Вернуть»";
const CABINET: &str = "в кабинете платёжной системы";

fn left(found: &PaymentNotice, payment: &Payment, amount: Amount, shown: &str, how: &str) {
    assert_eq!(found.kind, NoticeKind::ManualCredit);
    assert_eq!(found.payment_id, Some(payment.id));
    assert_eq!(found.client_id, Some(payment.client_id));
    assert_eq!(found.amount, Some(amount));
    assert!(
        found.text.contains("уже удалён") && found.text.contains(shown) && found.text.contains(how),
        "{}",
        found.text
    );
}

#[tokio::test]
async fn пополнение_после_удаления_клиента_видно_оператору_и_возвращается_через_кассу() {
    let Some((kit, kassa, admin, client_id, _)) = setup().await else {
        return;
    };
    let paid = kassa_topup(&kit, client_id, 1_000).await;
    remove(&kit, client_id, admin).await;
    assert_eq!(payment(&kit, paid.id).await.status, PaymentStatus::Canceled);
    let inbox = kit.services.inbox();
    for _ in 0..2 {
        inbox
            .apply_outcome(KASSA, &outcome(&paid, ProviderStatus::Paid))
            .await
            .unwrap();
    }
    assert_eq!(payment(&kit, paid.id).await.status, PaymentStatus::Paid);
    assert_eq!(
        order(&kit.services, paid.order_id).await.status,
        OrderStatus::Fulfilled
    );
    assert_eq!(balance(&kit.services, client_id).await, 1_000);
    let found = notices(&kit).await;
    assert_eq!(found.len(), 1, "{found:?}");
    left(&found[0], &paid, usd(1_000), "$10.00", BUTTON);
    assert!(jobs(&kit.services).await.is_empty());

    returned(&kit, &paid, admin).await;
    assert_eq!(balance(&kit.services, client_id).await, 0);
    assert_eq!(kassa.refunds.lock().unwrap().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn подписка_оплаченная_после_удаления_клиента_не_выдаётся_и_ждёт_возврата() {
    let Some((kit, kassa, admin, client_id, tariff)) = setup().await else {
        return;
    };
    let bought = pending(&kit, client_id, &tariff, KASSA, usd(699), None).await;
    remove(&kit, client_id, admin).await;
    let card = WebhookOutcome {
        saved_method: Some(SavedMethod {
            token: "pm-1".into(),
            title: Some("Visa •• 4242".into()),
        }),
        ..outcome(&bought, ProviderStatus::Paid)
    };
    let inbox = kit.services.inbox();
    for _ in 0..2 {
        inbox.apply_outcome(KASSA, &card).await.unwrap();
        assert_eq!(cards(&kit).await, 0, "карту удалённого клиента не храним");
    }
    let held = order(&kit.services, bought.order_id).await;
    assert_eq!(held.status, OrderStatus::Review);
    assert_eq!(reason_of(&kit, &bought).await, CLIENT_GONE_REASON);
    assert!(jobs(&kit.services).await.is_empty());
    assert_eq!(balance(&kit.services, client_id).await, 0);
    assert!(notices(&kit).await.is_empty(), "заказ уже ждёт решения");

    let again = kit
        .services
        .fulfillment()
        .run(bought.order_id)
        .await
        .unwrap();
    assert!(
        matches!(&again, FulfillmentOutcome::Review { reason } if reason == CLIENT_GONE_REASON),
        "{again:?}"
    );
    assert!(kit.remna.users().is_empty());
    let ways = inbox.refund_options(bought.id).await.unwrap();
    assert!(!ways.to_balance.available && ways.via_provider.available && ways.outside.available);
    assert_eq!(ways.to_balance.note.as_deref(), Some(CLIENT_GONE_BALANCE));
    let to_balance = RefundCommand {
        method: RefundMethod::Balance,
        ..refund_command(None, RefundSubscriptionAction::Keep, None)
    };
    let refusal = inbox.refund(bought.id, &to_balance, admin).await;
    assert_eq!(refusal.unwrap_err().code(), "refund.client_deleted");
    assert_eq!(balance(&kit.services, client_id).await, 0);
    returned(&kit, &bought, admin).await;
    assert_eq!(
        order(&kit.services, bought.order_id).await.status,
        OrderStatus::Refunded
    );
    assert_eq!(kassa.refunds.lock().unwrap().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn причина_заказа_удалённого_клиента_напоминает_о_полученном_и_возвращённом_раньше() {
    let Some((kit, _, admin, client_id, tariff)) = setup().await else {
        return;
    };
    let short = pending(&kit, client_id, &tariff, KASSA, usd(1_000), None).await;
    let reversed = pending(&kit, client_id, &tariff, KASSA, usd(1_000), None).await;
    remove(&kit, client_id, admin).await;
    let inbox = kit.services.inbox();
    let received = usd(649);
    let under = event(&short, ProviderStatus::Underpaid { received }, "u-1");
    inbox.apply_outcome(KASSA, &under).await.unwrap();
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payment_notices()
            .record(&NewPaymentNotice {
                provider: KASSA.into(),
                event_key: "r-1".into(),
                kind: NoticeKind::RefundReported,
                payment_id: Some(reversed.id),
                client_id: Some(client_id),
                amount: Some(reversed.amount),
                text: "касса сообщила о возврате".into(),
            })
            .await
            .unwrap();
    }
    for (payment, key, expected) in [
        (&short, "u-2", "входят $6.49"),
        (&reversed, "r-2", "сверьте его в её кабинете"),
    ] {
        inbox
            .apply_outcome(KASSA, &event(payment, ProviderStatus::Paid, key))
            .await
            .unwrap();
        let first = reason_of(&kit, payment).await;
        assert!(
            first.starts_with(CLIENT_GONE_REASON) && first.contains(expected),
            "{first}"
        );
        assert!(!first.contains("выдайте"), "{first}");
        let again = kit
            .services
            .fulfillment()
            .run(payment.order_id)
            .await
            .unwrap();
        assert!(
            matches!(&again, FulfillmentOutcome::Review { reason } if *reason == first),
            "{again:?}"
        );
        assert_eq!(reason_of(&kit, payment).await, first);
    }
    assert_eq!(balance(&kit.services, client_id).await, 649);
    assert!(jobs(&kit.services).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn повторная_оплата_удалённого_клиента_в_другой_валюте_видна_оператору() {
    let Some((kit, _, admin, client_id, tariff)) = setup().await else {
        return;
    };
    let rubles = Amount::new(52_000, PayCurrency::Rub);
    let bought = pending(&kit, client_id, &tariff, KASSA, rubles, None).await;
    let inbox = kit.services.inbox();
    inbox
        .apply_outcome(KASSA, &outcome(&bought, ProviderStatus::Paid))
        .await
        .unwrap();
    remove(&kit, client_id, admin).await;
    for _ in 0..2 {
        inbox
            .apply_outcome(KASSA, &paid_by(&bought, "op-2"))
            .await
            .unwrap();
    }
    let repeat = by_txid(&kit, KASSA, "op-2").await.unwrap();
    let found = notices(&kit).await;
    assert_eq!(found.len(), 1, "{found:?}");
    left(&found[0], &repeat, rubles, "520", BUTTON);
    assert!(found[0].text.contains("не зачислены"), "{}", found[0].text);
    assert_eq!(balance(&kit.services, client_id).await, 0);
    assert!(jobs(&kit.services).await.is_empty());
    returned(&kit, &repeat, admin).await;
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплату_с_баланса_удалённого_клиента_можно_вернуть_на_баланс() {
    let Some((kit, _, admin, client_id, tariff)) = setup().await else {
        return;
    };
    credit(&kit.services, client_id, 1_000).await;
    let bought = buy_with_balance(&kit.services, client_id, cart(&tariff, 90, None)).await;
    remove(&kit, client_id, admin).await;
    let payment = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments()
            .for_order(bought.id)
            .await
            .unwrap()
            .remove(0)
    };
    let inbox = kit.services.inbox();
    assert!(
        inbox
            .refund_options(payment.id)
            .await
            .unwrap()
            .to_balance
            .available
    );
    let to_balance = RefundCommand {
        method: RefundMethod::Balance,
        ..refund_command(None, RefundSubscriptionAction::Keep, None)
    };
    let done = inbox.refund(payment.id, &to_balance, admin).await.unwrap();
    assert_eq!(done.status, PaymentStatus::Refunded);
    assert_eq!(balance(&kit.services, client_id).await, 1_000);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn недоплата_и_повторная_оплата_удалённого_клиента_остаются_на_виду() {
    let Some((kit, _, admin, client_id, tariff)) = setup().await else {
        return;
    };
    let short = pending(&kit, client_id, &tariff, KASSA, usd(1_000), None).await;
    let foreign = pending(&kit, client_id, &tariff, KASSA, usd(1_000), None).await;
    let twice = kassa_topup(&kit, client_id, 500).await;
    let inbox = kit.services.inbox();
    inbox
        .apply_outcome(KASSA, &outcome(&twice, ProviderStatus::Paid))
        .await
        .unwrap();
    remove(&kit, client_id, admin).await;
    assert!(notices(&kit).await.is_empty());

    let received = usd(649);
    let under = event(&short, ProviderStatus::Underpaid { received }, "u-1");
    inbox.apply_outcome(KASSA, &under).await.unwrap();
    inbox
        .apply_outcome(KASSA, &paid_by(&twice, "op-2"))
        .await
        .unwrap();
    assert_eq!(balance(&kit.services, client_id).await, 500 + 649 + 500);
    let repeat = by_txid(&kit, KASSA, "op-2").await.unwrap();
    let mut found = notices(&kit).await;
    found.sort_by_key(|notice| notice.id);
    assert_eq!(found.len(), 2, "{found:?}");
    left(&found[0], &short, received, "$6.49", CABINET);
    left(&found[1], &repeat, usd(500), "$5.00", BUTTON);

    let received = Amount::new(52_000, PayCurrency::Rub);
    let under = event(&foreign, ProviderStatus::Underpaid { received }, "u-2");
    inbox.apply_outcome(KASSA, &under).await.unwrap();
    assert_eq!(
        notices(&kit).await.len(),
        3,
        "в другой валюте — как и раньше"
    );
    assert!(jobs(&kit.services).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn полная_оплата_после_недоплаты_удалённого_клиента_не_зачисляется_дважды() {
    let Some((kit, _, admin, client_id, _)) = setup().await else {
        return;
    };
    let paid = kassa_topup(&kit, client_id, 1_000).await;
    let extra = kassa_topup(&kit, client_id, 1_000).await;
    remove(&kit, client_id, admin).await;
    let inbox = kit.services.inbox();
    let received = usd(649);
    let under = event(&paid, ProviderStatus::Underpaid { received }, "u-1");
    inbox.apply_outcome(KASSA, &under).await.unwrap();
    inbox
        .apply_outcome(KASSA, &event(&paid, ProviderStatus::Paid, "u-2"))
        .await
        .unwrap();
    assert_eq!(balance(&kit.services, client_id).await, 649);
    assert_eq!(payment(&kit, paid.id).await.status, PaymentStatus::Paid);
    let held = order(&kit.services, paid.order_id).await;
    assert_eq!(held.status, OrderStatus::Review);
    let reason = reason_of(&kit, &paid).await;
    assert!(
        reason.starts_with(CLIENT_GONE_REASON) && reason.contains("входят $6.49"),
        "{reason}"
    );
    assert!(jobs(&kit.services).await.is_empty());
    let received = usd(2_000);
    inbox
        .apply_outcome(
            KASSA,
            &event(&extra, ProviderStatus::Overpaid { received }, "u-3"),
        )
        .await
        .unwrap();
    assert_eq!(balance(&kit.services, client_id).await, 649 + 2_000);
    let mut found = notices(&kit).await;
    found.sort_by_key(|notice| notice.id);
    assert_eq!(found.len(), 3, "{found:?}");
    left(&found[0], &paid, usd(649), "$6.49", CABINET);
    let (whole, surplus) = if found[1].text.contains(BUTTON) {
        (&found[1], &found[2])
    } else {
        (&found[2], &found[1])
    };
    left(whole, &extra, usd(1_000), "$10.00", BUTTON);
    left(surplus, &extra, usd(1_000), "$10.00", CABINET);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn невыданный_заказ_удалённого_клиента_не_остаётся_ошибкой_в_очереди() {
    let Some((kit, _, admin, client_id, tariff)) = setup().await else {
        return;
    };
    set_trial_variants(&kit, vec![trial_variant(1, "Пробный", true, 3, 1, &[9])]).await;
    let gift = kit
        .services
        .checkout()
        .start_trial(client_id, None)
        .await
        .unwrap();
    let bought = pending(&kit, client_id, &tariff, KASSA, usd(699), None).await;
    kit.services
        .inbox()
        .apply_outcome(KASSA, &outcome(&bought, ProviderStatus::Paid))
        .await
        .unwrap();
    remove(&kit, client_id, admin).await;
    let fulfillment = kit.services.fulfillment();
    let free = fulfillment.run(gift).await.unwrap();
    assert!(
        matches!(
            free,
            FulfillmentOutcome::Done {
                subscription_id: None
            }
        ),
        "{free:?}"
    );
    assert_eq!(
        order(&kit.services, gift).await.status,
        OrderStatus::Canceled
    );
    let paid = fulfillment.run(bought.order_id).await.unwrap();
    assert!(
        matches!(&paid, FulfillmentOutcome::Review { reason } if reason == CLIENT_GONE_REASON),
        "{paid:?}"
    );
    assert_eq!(
        order(&kit.services, bought.order_id).await.status,
        OrderStatus::Review
    );
    assert!(kit.remna.users().is_empty());
    let created: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM subscriptions")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(created, 0);
    kit.db.cleanup().await;
}
