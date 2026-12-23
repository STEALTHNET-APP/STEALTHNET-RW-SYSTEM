mod invitation;

use super::testkit::*;
use super::*;
use crate::FixedClock;
use crate::client_discounts::{DiscountInput, DiscountState, DiscountView, GRANTED, REVOKED};
use crate::inbox::{RefundCommand, saved_method_context};
use crate::promotions::PromotionInput;
use chrono::DateTime;
use sn_domain::ids::AdminId;
use sn_domain::payment::{RefundMethod, RefundSubscriptionAction};
use sn_domain::pricing::promotion_line;
use sn_modules::CoreApi;
use sn_modules::catalog::promo::{self, NewPromo, NewPromoValue, PromoModule};
use sn_modules::client_discount::AGAIN_AUDIT;
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use sn_store::DiscountUseStatus;

async fn admin(kit: &Kit) -> AdminId {
    kit.services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

fn gift(percent: u8, once: bool) -> DiscountInput {
    DiscountInput {
        percent,
        once,
        tariff_ids: Vec::new(),
        ends_at: None,
        reason: None,
        request_id: Uuid::new_v4(),
        notify: false,
    }
}

async fn grant(kit: &Kit, client_id: ClientId, input: &DiscountInput) -> i64 {
    let admin = admin(kit).await;
    kit.services
        .client_discounts()
        .grant(client_id, input, admin)
        .await
        .unwrap()
        .discounts
        .iter()
        .map(|discount| discount.id)
        .max()
        .unwrap()
}

async fn shown(kit: &Kit, client_id: ClientId, id: i64) -> DiscountView {
    kit.services
        .client_discounts()
        .view(client_id)
        .await
        .unwrap()
        .discounts
        .into_iter()
        .find(|discount| discount.id == id)
        .unwrap()
}

async fn counts(kit: &Kit, client_id: ClientId, id: i64) -> (u32, u32) {
    let discount = shown(kit, client_id, id).await;
    (discount.used, discount.held)
}

fn request(cart: CartRequest, provider: &str) -> CheckoutRequest {
    CheckoutRequest {
        cart,
        provider: provider.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    }
}

async fn payment(kit: &Kit, public_id: Uuid) -> Payment {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments().by_public_id(public_id).await.unwrap()
}

async fn invoice(kit: &Kit, client_id: ClientId, cart: &CartRequest) -> Payment {
    let started = kit
        .services
        .checkout()
        .start(client_id, &request(cart.clone(), TEST_PAY))
        .await
        .unwrap();
    let CheckoutResult::Redirect { payment_id, .. } = started else {
        panic!("ожидалась ссылка на оплату: {started:?}");
    };
    payment(kit, payment_id).await
}

async fn report(kit: &Kit, payment: &Payment, status: ProviderStatus) {
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("{status:?}:{}", payment.id),
                payment: Some(PaymentRef::Payment(payment.id)),
                provider_txid: payment.provider_txid.clone(),
                status,
                amount: Some(payment.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
}

async fn priced(kit: &Kit, client_id: ClientId, cart: &CartRequest) -> QuoteView {
    kit.services
        .checkout()
        .quote(client_id, cart)
        .await
        .unwrap()
}

async fn total(kit: &Kit, client_id: ClientId, cart: &CartRequest) -> i64 {
    priced(kit, client_id, cart).await.quote.total.minor
}

async fn failure_reason(kit: &Kit, payment: &Payment) -> Option<String> {
    sqlx::query_scalar("SELECT failure_reason FROM payments WHERE id = $1")
        .bind(payment.id.0)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

async fn journal(kit: &Kit, kind: &str, id: i64, action: &str) -> Vec<serde_json::Value> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity(kind, id, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|record| record.action == action)
        .map(|record| record.details)
        .collect()
}

async fn use_status(kit: &Kit, order: OrderId) -> Option<DiscountUseStatus> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.client_discounts()
        .use_of(order)
        .await
        .unwrap()
        .map(|held| held.status)
}

async fn create_promo(kit: &Kit, code: &str, percent: u8) {
    promo::create(
        &kit.services.module_context(),
        &NewPromo {
            code: code.into(),
            value: NewPromoValue::Percent { percent },
            max_uses: None,
            per_client: 5,
            valid_from: None,
            valid_until: None,
            first_purchase_only: false,
            tariff_ids: Vec::new(),
            note: None,
            first_tariff_id: None,
            scope: Default::default(),
            others_only: false,
        },
        None,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn личная_скидка_видна_в_ценах_только_своему_клиенту() {
    let start = moment(Duration::zero());
    let clock = Arc::new(FixedClock::new(start));
    let Some(kit) = kit_clocked(Vec::new(), clock.clone()).await else {
        return;
    };
    let alice = client(&kit.services, 7_301).await;
    let bob = client(&kit.services, 7_302).await;
    let tariff = standard(&kit.services).await;
    let other = {
        let category_id = category(&kit.services, "Премиум").await;
        self::tariff(
            &kit.services,
            category_id,
            "Премиум",
            sn_domain::traffic::TrafficPolicy::UNLIMITED,
            vec![squad(3)],
        )
        .await
    };
    let ends = start + Duration::days(3);
    let id = grant(
        &kit,
        alice,
        &DiscountInput {
            tariff_ids: vec![tariff.id],
            ends_at: Some(ends),
            ..gift(20, false)
        },
    )
    .await;

    let checkout = kit.services.checkout();
    let mine = checkout
        .client_catalog(alice, ClientChannel::Cabinet)
        .await
        .unwrap();
    let month = |offers: &[ClientOffer], id: TariffId| {
        offers
            .iter()
            .find(|offer| offer.tariff.id == id)
            .unwrap()
            .periods
            .iter()
            .find(|period| period.days == 30)
            .unwrap()
            .clone()
    };
    let offer = month(&mine, tariff.id);
    assert_eq!(offer.price.minor, 239);
    let mark = offer.promotion.expect("скидка видна в карточке тарифа");
    assert!(mark.personal);
    assert_eq!(mark.percent, 20);
    assert_eq!(mark.name, "Личная скидка");
    assert_eq!(mark.full_price.minor, 299);
    assert_eq!(mark.ends_at, Some(ends));
    assert!(mark.until.starts_with("до "), "{}", mark.until);
    assert!(
        month(&mine, other.id).promotion.is_none(),
        "чужой тариф без скидки"
    );
    let theirs = checkout
        .client_catalog(bob, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(month(&theirs, tariff.id).price.minor, 299);
    assert!(month(&theirs, tariff.id).promotion.is_none());
    let public = checkout.public_catalog().await.unwrap();
    assert!(
        public
            .iter()
            .flat_map(|offer| &offer.periods)
            .all(|period| period.promotion.is_none()),
        "на сайте личной скидки нет"
    );

    let cart_month = cart(&tariff, 30, None);
    let view = priced(&kit, alice, &cart_month).await;
    assert_eq!(view.quote.total.minor, 239);
    assert_eq!(personal_line(&view.quote), Some((id, 20)));
    let note = view.promotion.expect("пометка в расчёте");
    assert!(note.personal && note.applied && !note.code_skipped);
    assert_eq!(note.name, "Личная скидка");
    assert_eq!(total(&kit, bob, &cart_month).await, 299);
    assert_eq!(total(&kit, alice, &cart(&other, 30, None)).await, 299);

    let planned = checkout.plan_order(alice, &cart_month).await.unwrap();
    assert_eq!(
        planned.quote.total.minor, 299,
        "счета по цене внешнего сервиса личную скидку не получают"
    );

    clock.set(ends);
    assert_eq!(total(&kit, alice, &cart_month).await, 299);
    assert_eq!(shown(&kit, alice, id).await.state, DiscountState::Expired);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn второй_счёт_забирает_разовую_личную_скидку_и_отменяет_первый() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_303).await;
    let tariff = standard(&kit.services).await;
    let id = grant(&kit, client_id, &gift(50, true)).await;
    let cart = cart(&tariff, 30, None);
    kit.services.alerts().collect().await.unwrap();

    let first = invoice(&kit, client_id, &cart).await;
    assert_eq!(first.amount, Amount::new(149, PayCurrency::Usd));
    assert_eq!(counts(&kit, client_id, id).await, (0, 1));
    assert_eq!(
        total(&kit, client_id, &cart).await,
        149,
        "неоплаченный счёт скидку не прячет"
    );
    assert_eq!(
        payment(&kit, first.public_id).await.status,
        PaymentStatus::Pending,
        "расчёт цены счёт не отменяет"
    );

    let second = invoice(&kit, client_id, &cart).await;
    assert_eq!(second.amount, Amount::new(149, PayCurrency::Usd));
    let replaced = payment(&kit, first.public_id).await;
    assert_eq!(replaced.status, PaymentStatus::Canceled);
    assert_eq!(
        failure_reason(&kit, &replaced).await.as_deref(),
        Some(REPLACED_DISCOUNT_REASON)
    );
    assert_eq!(
        order(&kit.services, first.order_id).await.status,
        OrderStatus::Canceled
    );
    assert_eq!(
        *kit.pay.canceled.lock().unwrap(),
        [format!("tp-{}", first.id)],
        "заменённый счёт отменён и в кассе"
    );
    let record = journal(&kit, "order", first.order_id.0, ORDER_REPLACED).await;
    assert_eq!(record.len(), 1, "{record:?}");
    assert_eq!(record[0]["replaced_by"], serde_json::json!(second.order_id));
    assert_eq!(record[0]["personal_percent"], 50);
    assert_eq!(record[0]["promo"], serde_json::Value::Null);
    assert_eq!(counts(&kit, client_id, id).await, (0, 1));

    report(&kit, &second, ProviderStatus::Paid).await;
    assert_eq!(counts(&kit, client_id, id).await, (1, 0));
    let spent = shown(&kit, client_id, id).await;
    assert_eq!(spent.state, DiscountState::Used);
    assert!(spent.last_used_at.is_some());
    assert_eq!(
        total(&kit, client_id, &cart).await,
        299,
        "второй раз разовая не действует"
    );
    assert!(kit.services.alerts().collect().await.unwrap().is_empty());

    jobs(&kit.services).await;
    report(&kit, &replaced, ProviderStatus::Paid).await;
    assert_eq!(
        payment(&kit, first.public_id).await.status,
        PaymentStatus::Paid,
        "деньги за отменённый счёт приняты"
    );
    assert!(
        jobs(&kit.services)
            .await
            .contains(&JobPayload::FulfillOrder {
                order_id: first.order_id
            }),
        "поздняя оплата выдаётся по цене счёта"
    );
    assert_eq!(counts(&kit, client_id, id).await, (2, 0));
    let again = journal(&kit, "order", first.order_id.0, AGAIN_AUDIT).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0]["percent"], 50);
    assert_eq!(again[0]["used"], 1);
    let alerts = kit.services.alerts().collect().await.unwrap();
    let told: Vec<&str> = alerts
        .iter()
        .filter(|alert| alert.html.contains("Разовая личная скидка"))
        .map(|alert| alert.html.as_str())
        .collect();
    assert_eq!(told.len(), 1, "{alerts:?}");
    assert!(told[0].contains("Скидка 50%"), "{}", told[0]);
    assert!(
        told[0].contains(&format!("заказ №{}", first.order_id.0)),
        "{}",
        told[0]
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn многоразовая_личная_скидка_действует_в_каждом_счёте() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_304).await;
    let tariff = standard(&kit.services).await;
    let id = grant(&kit, client_id, &gift(10, false)).await;
    let cart = cart(&tariff, 30, None);
    let first = invoice(&kit, client_id, &cart).await;
    let second = invoice(&kit, client_id, &cart).await;
    for kept in [&first, &second] {
        assert_eq!(kept.amount, Amount::new(269, PayCurrency::Usd));
        assert_eq!(
            payment(&kit, kept.public_id).await.status,
            PaymentStatus::Pending,
            "счета друг другу не мешают"
        );
    }
    assert_eq!(counts(&kit, client_id, id).await, (0, 2));
    for kept in [&first, &second] {
        report(&kit, kept, ProviderStatus::Paid).await;
    }
    assert_eq!(counts(&kit, client_id, id).await, (2, 0));
    assert_eq!(total(&kit, client_id, &cart).await, 269);
    assert_eq!(
        shown(&kit, client_id, id).await.state,
        DiscountState::Active
    );
    assert!(
        journal(&kit, "order", second.order_id.0, AGAIN_AUDIT)
            .await
            .is_empty()
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отказ_кассы_и_отмена_счёта_возвращают_разовую_скидку() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_305).await;
    let tariff = standard(&kit.services).await;
    let id = grant(&kit, client_id, &gift(50, true)).await;
    let cart = cart(&tariff, 30, None);
    let first = invoice(&kit, client_id, &cart).await;

    *kit.pay.fail_invoice.lock().unwrap() = true;
    let err = kit
        .services
        .checkout()
        .start(client_id, &request(cart.clone(), TEST_PAY))
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::Payment(_)), "{err:?}");
    *kit.pay.fail_invoice.lock().unwrap() = false;
    assert_eq!(
        payment(&kit, first.public_id).await.status,
        PaymentStatus::Pending,
        "касса не выдала новый счёт: прежний остаётся"
    );
    assert_eq!(
        use_status(&kit, first.order_id).await,
        Some(DiscountUseStatus::Reserved),
        "бронь вернулась прежнему счёту"
    );
    assert_eq!(counts(&kit, client_id, id).await, (0, 1));

    kit.services
        .clients()
        .cancel_payment(client_id, first.public_id)
        .await
        .unwrap();
    assert_eq!(
        use_status(&kit, first.order_id).await,
        Some(DiscountUseStatus::Released)
    );
    assert_eq!(counts(&kit, client_id, id).await, (0, 0));

    let failed = invoice(&kit, client_id, &cart).await;
    report(&kit, &failed, ProviderStatus::Failed).await;
    assert_eq!(counts(&kit, client_id, id).await, (0, 0));
    assert_eq!(total(&kit, client_id, &cart).await, 149);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_с_баланса_тратит_скидку_а_полный_возврат_отдаёт_обратно() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_306).await;
    let tariff = standard(&kit.services).await;
    let id = grant(&kit, client_id, &gift(50, true)).await;
    credit(&kit.services, client_id, 1_000).await;
    let cart = cart(&tariff, 30, None);
    let unpaid = invoice(&kit, client_id, &cart).await;
    let bought = buy_with_balance(&kit.services, client_id, cart.clone()).await;
    assert_eq!(bought.quote.total.minor, 149);
    assert_eq!(
        payment(&kit, unpaid.public_id).await.status,
        PaymentStatus::Canceled
    );
    assert_eq!(balance(&kit.services, client_id).await, 851);
    assert_eq!(counts(&kit, client_id, id).await, (1, 0));
    assert_eq!(total(&kit, client_id, &cart).await, 299);

    let paid = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments()
            .for_order(bought.id)
            .await
            .unwrap()
            .remove(0)
    };
    let admin = admin(&kit).await;
    let refund = |minor: Option<i64>| RefundCommand {
        amount: minor.map(|minor| Amount::new(minor, PayCurrency::Usd)),
        method: RefundMethod::Balance,
        subscription_action: RefundSubscriptionAction::Keep,
        reason: None,
        key: None,
        outside: false,
        stop_autorenew: None,
    };
    let inbox = kit.services.inbox();
    inbox
        .refund(paid.id, &refund(Some(100)), admin)
        .await
        .unwrap();
    assert_eq!(
        counts(&kit, client_id, id).await,
        (1, 0),
        "часть денег вернули: скидка потрачена"
    );
    inbox.refund(paid.id, &refund(None), admin).await.unwrap();
    assert_eq!(
        order(&kit.services, bought.id).await.status,
        OrderStatus::Refunded
    );
    assert_eq!(counts(&kit, client_id, id).await, (0, 0));
    assert_eq!(total(&kit, client_id, &cart).await, 149);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отзыв_и_конец_срока_не_меняют_выставленный_счёт() {
    let start = moment(Duration::zero());
    let clock = Arc::new(FixedClock::new(start));
    let Some(kit) = kit_clocked(Vec::new(), clock.clone()).await else {
        return;
    };
    let alice = client(&kit.services, 7_307).await;
    let bob = client(&kit.services, 7_308).await;
    let tariff = standard(&kit.services).await;
    let cart = cart(&tariff, 30, None);
    let revoked = grant(&kit, alice, &gift(50, false)).await;
    let short = grant(
        &kit,
        bob,
        &DiscountInput {
            ends_at: Some(start + Duration::minutes(5)),
            ..gift(50, true)
        },
    )
    .await;
    let for_alice = invoice(&kit, alice, &cart).await;
    let for_bob = invoice(&kit, bob, &cart).await;
    let admin = admin(&kit).await;
    let discounts = kit.services.client_discounts();
    discounts.revoke(alice, revoked, admin).await.unwrap();
    assert!(matches!(
        discounts.revoke(bob, revoked, admin).await,
        Err(ServiceError::Store(StoreError::NotFound(_)))
    ));
    discounts.revoke(alice, revoked, admin).await.unwrap();
    clock.set(start + Duration::minutes(6));
    assert_eq!(total(&kit, alice, &cart).await, 299);
    assert_eq!(total(&kit, bob, &cart).await, 299);
    for unpaid in [&for_alice, &for_bob] {
        report(&kit, unpaid, ProviderStatus::Paid).await;
        let order = order(&kit.services, unpaid.order_id).await;
        assert_eq!(order.status, OrderStatus::Paid);
        assert_eq!(order.quote.total.minor, 149);
    }
    assert_eq!(
        shown(&kit, alice, revoked).await.state,
        DiscountState::Revoked
    );
    assert_eq!(shown(&kit, bob, short).await.state, DiscountState::Used);
    assert_eq!(journal(&kit, "client", alice.0, GRANTED).await.len(), 1);
    assert_eq!(
        journal(&kit, "client", alice.0, REVOKED).await.len(),
        1,
        "повторный отзыв в журнал не пишется"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отозванная_до_оформления_скидка_в_счёт_не_попадает() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_309).await;
    let tariff = standard(&kit.services).await;
    let id = grant(&kit, client_id, &gift(50, true)).await;
    let cart = cart(&tariff, 30, None);
    let planned = priced(&kit, client_id, &cart).await;
    let admin = admin(&kit).await;
    kit.services
        .client_discounts()
        .revoke(client_id, id, admin)
        .await
        .unwrap();
    let mut tx = kit.services.store().begin().await.unwrap();
    let created = tx
        .orders()
        .create(&NewOrder {
            client_id,
            subscription_id: None,
            kind: OrderKind::New,
            intent: PurchaseIntent::Subscription {
                tariff_id: tariff.id,
                period_id: cart.period_id,
                extra_devices: 0,
                target: None,
            },
            quote: planned.quote,
            snapshot: None,
        })
        .await
        .unwrap();
    let refused = client_discount::held(&mut tx, &created, None)
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("уже использована или отменена"),
        "{refused}"
    );
    drop(tx);
    assert_eq!(
        invoice(&kit, client_id, &cart).await.amount,
        Amount::new(299, PayCurrency::Usd)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn берётся_большая_из_акции_личной_скидки_и_промокода() {
    let Some(kit) = kit_with(vec![Arc::new(PromoModule)]).await else {
        return;
    };
    let client_id = client(&kit.services, 7_310).await;
    let tariff = standard(&kit.services).await;
    create_promo(&kit, "SMALL10", 10).await;
    create_promo(&kit, "BIG60", 60).await;
    let admin = admin(&kit).await;
    let now = kit.services.now();
    let sale = kit
        .services
        .promotions()
        .create(
            &PromotionInput {
                name: "Чёрная пятница".into(),
                percent: 25,
                tariff_ids: vec![tariff.id],
                starts_at: now - Duration::hours(1),
                ends_at: now + Duration::days(1),
                enabled: true,
            },
            admin,
        )
        .await
        .unwrap()
        .promotion
        .id;
    let small = grant(&kit, client_id, &gift(20, true)).await;
    let plain = cart(&tariff, 30, None);
    let with = |code: &str| CartRequest {
        promo_code: Some(code.into()),
        ..plain.clone()
    };
    let view = priced(&kit, client_id, &plain).await;
    assert_eq!(view.quote.total.minor, 224, "акция больше личной");
    assert_eq!(promotion_line(&view.quote), Some((sale, 25)));
    assert!(!view.promotion.unwrap().personal);

    let big = grant(&kit, client_id, &gift(40, true)).await;
    let view = priced(&kit, client_id, &plain).await;
    assert_eq!(view.quote.total.minor, 179, "личная больше акции");
    assert_eq!(promotion_line(&view.quote), None);
    assert_eq!(personal_line(&view.quote), Some((big, 40)));
    assert!(view.promotion.unwrap().personal);

    let view = priced(&kit, client_id, &with("SMALL10")).await;
    assert_eq!(view.quote.total.minor, 179);
    let note = view.promotion.unwrap();
    assert!(note.personal && note.applied && note.code_skipped);

    let view = priced(&kit, client_id, &with("BIG60")).await;
    assert_eq!(view.quote.total.minor, 120, "промокод больше всех");
    assert_eq!(personal_line(&view.quote), None);
    let note = view.promotion.unwrap();
    assert!(note.personal && !note.applied && !note.code_skipped);

    credit(&kit.services, client_id, 1_000).await;
    buy_with_balance(&kit.services, client_id, with("BIG60")).await;
    assert_eq!(counts(&kit, client_id, big).await, (0, 0));
    assert_eq!(
        counts(&kit, client_id, small).await,
        (0, 0),
        "проигравшие скидки не тратятся"
    );
    buy_with_balance(&kit.services, client_id, plain.clone()).await;
    assert_eq!(counts(&kit, client_id, big).await, (1, 0));
    assert_eq!(counts(&kit, client_id, small).await, (0, 0));
    assert_eq!(total(&kit, client_id, &plain).await, 224);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn скидка_считается_и_с_доплаты_за_устройства() {
    let Some(kit) = kit_with(vec![Arc::new(sn_modules::catalog::options::OptionsModule)]).await
    else {
        return;
    };
    let client_id = client(&kit.services, 7_311).await;
    let tariff = standard(&kit.services).await;
    let mut cart = cart(&tariff, 30, None);
    cart.extra_devices = 2;
    let full = total(&kit, client_id, &cart).await;
    assert_eq!(full, 299 + 2 * 99);
    grant(&kit, client_id, &gift(50, false)).await;
    assert_eq!(total(&kit, client_id, &cart).await, full / 2);
    kit.db.cleanup().await;
}

async fn renewal_orders(kit: &Kit, client_id: ClientId) -> Vec<Order> {
    let mut conn = kit.services.store().conn().await.unwrap();
    let mut orders: Vec<Order> = conn
        .orders()
        .for_client(client_id, Default::default())
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|order| order.kind == OrderKind::Renewal)
        .collect();
    orders.sort_by_key(|order| order.id.0);
    orders
}

async fn renew(kit: &Kit, at: DateTime<Utc>) -> (u32, u32) {
    let report = kit.services.autorenew().run_due(at).await.unwrap();
    (
        u32::try_from(report.charged).unwrap(),
        u32::try_from(report.failed).unwrap(),
    )
}

#[tokio::test]
async fn автопродление_с_баланса_тратит_разовую_скидку_один_раз() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_312).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let id = grant(&kit, client_id, &gift(50, true)).await;
    let unpaid = invoice(&kit, client_id, &cart(&tariff, 30, None)).await;
    assert_eq!(unpaid.amount, Amount::new(149, PayCurrency::Usd));
    let subscription = expire_in(
        &kit,
        &subscription,
        moment(Duration::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    let before = balance(&kit.services, client_id).await;
    assert_eq!(renew(&kit, kit.services.now()).await, (1, 0));
    assert_eq!(balance(&kit.services, client_id).await, before - 149);
    let mut renewed = renewal_orders(&kit, client_id).await;
    renewed.retain(|order| order.id != unpaid.order_id);
    assert_eq!(renewed.len(), 1);
    assert_eq!(personal_line(&renewed[0].quote), Some((id, 50)));
    assert_eq!(counts(&kit, client_id, id).await, (1, 0));
    assert_eq!(
        payment(&kit, unpaid.public_id).await.status,
        PaymentStatus::Pending,
        "счёт клиента автопродление не отменяет"
    );
    kit.services.fulfillment().run(renewed[0].id).await.unwrap();
    expire_in(
        &kit,
        &subscription,
        moment(Duration::hours(13)),
        SubscriptionStatus::Active,
    )
    .await;
    let before = balance(&kit.services, client_id).await;
    assert_eq!(renew(&kit, kit.services.now()).await, (1, 0));
    assert_eq!(
        balance(&kit.services, client_id).await,
        before - 299,
        "второй раз по полной цене"
    );
    kit.db.cleanup().await;
}

async fn save_card(kit: &Kit, client_id: ClientId) {
    let sealed = kit
        .services
        .secrets()
        .unwrap()
        .seal_str(&saved_method_context(client_id, TEST_PAY), "pm-1")
        .unwrap();
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.saved_methods()
        .save(client_id, TEST_PAY, &sealed, Some("Visa •• 4242"))
        .await
        .unwrap();
}

async fn empty_balance(kit: &Kit, client_id: ClientId) {
    let current = balance(&kit.services, client_id).await;
    kit.services
        .change_balance(sn_modules::BalanceChange {
            client_id,
            wallet: Wallet::Main,
            amount: Money::new(-current, Currency::Usd),
            kind: LedgerKind::Purchase,
            comment: None,
            idempotency_key: format!("drain:{}", Uuid::new_v4()),
            order_id: None,
            payment_id: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn автопродление_с_карты_держит_скидку_до_ответа_кассы() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_313).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    expire_in(
        &kit,
        &subscription,
        moment(Duration::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    empty_balance(&kit, client_id).await;
    save_card(&kit, client_id).await;
    let id = grant(&kit, client_id, &gift(50, true)).await;
    let cart = cart(&tariff, 30, None);

    *kit.pay.charge.lock().unwrap() = Some(ProviderStatus::Pending);
    assert_eq!(renew(&kit, kit.services.now()).await, (1, 0));
    let charged = kit.pay.charges.lock().unwrap()[0].0.clone();
    assert_eq!(charged.amount, Amount::new(149, PayCurrency::Usd));
    assert_eq!(counts(&kit, client_id, id).await, (0, 1));
    assert_eq!(
        total(&kit, client_id, &cart).await,
        299,
        "пока касса отвечает, скидка занята списанием"
    );
    let own = invoice(&kit, client_id, &cart).await;
    assert_eq!(own.amount, Amount::new(299, PayCurrency::Usd));
    let renewed = renewal_orders(&kit, client_id).await.remove(0);
    assert_eq!(
        order(&kit.services, renewed.id).await.status,
        OrderStatus::Pending,
        "новый счёт клиента списание не отменяет"
    );
    let charge = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments()
            .for_order(renewed.id)
            .await
            .unwrap()
            .remove(0)
    };
    report(&kit, &charge, ProviderStatus::Failed).await;
    assert_eq!(
        counts(&kit, client_id, id).await,
        (0, 0),
        "касса отказала: скидка снова свободна"
    );
    assert_eq!(total(&kit, client_id, &cart).await, 149);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выдача_проверяет_поля_и_не_повторяется() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 7_314).await;
    let tariff = standard(&kit.services).await;
    let admin = admin(&kit).await;
    let now = kit.services.now();
    let discounts = kit.services.client_discounts();
    let good = DiscountInput {
        tariff_ids: vec![tariff.id],
        ends_at: Some(now + Duration::days(3)),
        reason: Some("  давно с нами  ".into()),
        notify: true,
        ..gift(15, true)
    };
    for broken in [
        DiscountInput {
            percent: 0,
            ..good.clone()
        },
        DiscountInput {
            percent: 91,
            ..good.clone()
        },
        DiscountInput {
            ends_at: Some(now - Duration::minutes(1)),
            ..good.clone()
        },
        DiscountInput {
            tariff_ids: vec![TariffId(999_999)],
            ..good.clone()
        },
        DiscountInput {
            reason: Some("а".repeat(2_000)),
            ..good.clone()
        },
    ] {
        match discounts.grant(client_id, &broken, admin).await {
            Err(ServiceError::Rejected { code, .. }) => assert_eq!(code, "discount.invalid"),
            other => panic!("{broken:?}: {other:?}"),
        }
    }
    jobs(&kit.services).await;
    let first = discounts.grant(client_id, &good, admin).await.unwrap();
    let again = discounts.grant(client_id, &good, admin).await.unwrap();
    assert_eq!(first.discounts.len(), 1);
    assert_eq!(
        again.discounts, first.discounts,
        "повтор запроса вторую скидку не выдаёт"
    );
    let given = &first.discounts[0];
    assert_eq!(given.reason.as_deref(), Some("давно с нами"));
    assert_eq!(given.admin.as_deref(), Some("owner@example.com"));
    assert_eq!(given.state, DiscountState::Active);
    let sent: Vec<serde_json::Value> = jobs(&kit.services)
        .await
        .into_iter()
        .filter_map(|job| match job {
            JobPayload::Notify {
                client_id: to,
                template,
                params,
            } if template == client_discount::TEMPLATE => {
                assert_eq!(to, client_id);
                Some(params)
            }
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "клиенту пишем один раз");
    assert_eq!(sent[0]["percent"], 15);
    assert_eq!(sent[0]["once"], true);
    assert_eq!(sent[0]["tariffs"], serde_json::json!(["Стандарт"]));
    let record = journal(&kit, "client", client_id.0, GRANTED).await;
    assert_eq!(record.len(), 1);
    assert_eq!(record[0]["percent"], 15);
    assert_eq!(record[0]["tariffs"][0], "Стандарт");
    assert_eq!(record[0]["reason"], "давно с нами");

    for _ in 1..crate::client_discounts::LIVE_MAX {
        discounts
            .grant(client_id, &gift(5, false), admin)
            .await
            .unwrap();
    }
    match discounts.grant(client_id, &gift(5, false), admin).await {
        Err(ServiceError::Rejected { code, .. }) => assert_eq!(code, "discount.too_many"),
        other => panic!("{other:?}"),
    }
    assert!(
        jobs(&kit.services)
            .await
            .iter()
            .all(|job| !matches!(job, JobPayload::Notify { .. })),
        "без галочки клиенту не пишем"
    );
    kit.db.cleanup().await;
}
