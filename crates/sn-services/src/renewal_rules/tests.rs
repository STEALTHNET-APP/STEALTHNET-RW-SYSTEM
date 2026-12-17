use super::*;
use crate::checkout::testkit::moment;
use crate::checkout::testkit::*;
use crate::checkout::{CartRequest, Channel, CheckoutRequest, CheckoutResult};
use crate::fulfillment::FulfillmentOutcome;
use crate::grace::tests::set_grace;
use chrono::Duration as Days;
use sn_domain::ids::ClientId;
use sn_domain::order::Order;
use sn_domain::payment::providers;
use sn_domain::renewal::{RenewalRules, RenewalTraffic, TrafficAfterEnd};
use sn_domain::subscription::SubscriptionStatus;
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_remnawave::fake::Fault;

const TRANSFER: RenewalRules = RenewalRules {
    traffic: RenewalTraffic::Transfer,
    after_end: TrafficAfterEnd::Keep,
    min_days: None,
};
const BURN: RenewalRules = RenewalRules {
    traffic: RenewalTraffic::Grow,
    after_end: TrafficAfterEnd::Burn,
    min_days: None,
};
const PAUSE: RenewalRules = RenewalRules {
    traffic: RenewalTraffic::Grow,
    after_end: TrafficAfterEnd::Keep,
    min_days: Some(10),
};

async fn metered(kit: &Kit, rules: RenewalRules) -> Tariff {
    let category = category(&kit.services, "Стандарт").await;
    let tariff = tariff(
        &kit.services,
        category,
        "Стандарт",
        TrafficPolicy {
            limit_bytes: Some(100 * GIB),
            reset: TrafficReset::NoReset,
        },
        vec![squad(1)],
    )
    .await;
    set_rules(kit, &tariff, rules).await
}

async fn set_rules(kit: &Kit, tariff: &Tariff, rules: RenewalRules) -> Tariff {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs().set_renewal(tariff.id, &rules).await.unwrap();
    conn.tariffs().get(tariff.id).await.unwrap()
}

async fn holder(kit: &Kit, tariff: &Tariff, telegram: i64, used: u64) -> (ClientId, Subscription) {
    let client_id = client(&kit.services, telegram).await;
    let subscription = provision(kit, client_id, tariff, 30).await;
    credit(&kit.services, client_id, 100_000).await;
    let subscription = set_user(kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = i64::try_from(used * GIB).unwrap();
    })
    .await;
    (client_id, subscription)
}

async fn ended(kit: &Kit, subscription: &Subscription, ago: Duration) -> Subscription {
    let at = moment(-ago);
    expire_in(kit, subscription, at, SubscriptionStatus::Expired).await
}

async fn renew(
    kit: &Kit,
    client_id: ClientId,
    tariff: &Tariff,
    subscription: &Subscription,
) -> Order {
    let order = buy_with_balance(
        &kit.services,
        client_id,
        cart(tariff, 30, Some(subscription)),
    )
    .await;
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    self::order(&kit.services, order.id).await
}

async fn counter(kit: &Kit, subscription: &Subscription) -> (i64, i64) {
    let user = remna_user(kit, subscription).await;
    let gib = i64::try_from(GIB).unwrap();
    (
        user.traffic_limit_bytes / gib,
        user.user_traffic.used_traffic_bytes / gib,
    )
}

fn resets(kit: &Kit) -> usize {
    kit.remna.calls_of("reset_user_traffic").len()
}

fn pay(cart: CartRequest, provider: &str) -> CheckoutRequest {
    CheckoutRequest {
        cart,
        provider: provider.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    }
}

async fn shift_paid(kit: &Kit, subscription: &Subscription, days: i32) {
    sqlx::query(
        "UPDATE orders SET paid_at = paid_at - make_interval(days => $2) WHERE subscription_id = $1",
    )
    .bind(subscription.id.0)
    .bind(days)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
}

async fn opens(kit: &Kit, subscription: &Subscription) -> Option<DateTime<Utc>> {
    let mut conn = kit.services.store().conn().await.unwrap();
    renewal_from(&mut conn, subscription.id, kit.services.now())
        .await
        .unwrap()
}

#[tokio::test]
async fn до_конца_срока_лимит_растёт_а_с_переносом_счётчик_идёт_с_нуля() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, RenewalRules::default()).await;
    let (client_id, plain) = holder(&kit, &tariff, 101, 40).await;
    let order = renew(&kit, client_id, &tariff, &plain).await;
    assert_eq!(counter(&kit, &plain).await, (200, 40));
    assert_eq!(resets(&kit), 0);
    let plan = serde_json::to_value(order.plan.unwrap()).unwrap();
    assert!(plan.get("counter_seen").is_none());
    let snapshot = serde_json::to_value(order.snapshot.unwrap()).unwrap();
    assert!(snapshot.get("renewal").is_none());

    let tariff = set_rules(&kit, &tariff, TRANSFER).await;
    let (client_id, moved) = holder(&kit, &tariff, 102, 40).await;
    renew(&kit, client_id, &tariff, &moved).await;
    assert_eq!(counter(&kit, &moved).await, (160, 0));
    assert_eq!(resets(&kit), 1);
    set_user(&kit, &moved, |user| {
        user.user_traffic.used_traffic_bytes = (30 * GIB) as i64;
    })
    .await;
    renew(&kit, client_id, &tariff, &moved).await;
    assert_eq!(counter(&kit, &moved).await, (230, 0));
    assert_eq!(resets(&kit), 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn остаток_сгорает_через_час_после_конца_а_не_раньше() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, BURN).await;
    let cases = [
        (201, 59, BURN, (200, 40)),
        (202, 120, BURN, (100, 0)),
        (
            203,
            59,
            RenewalRules {
                after_end: TrafficAfterEnd::Burn,
                ..TRANSFER
            },
            (160, 0),
        ),
        (
            204,
            120,
            RenewalRules {
                after_end: TrafficAfterEnd::Burn,
                ..TRANSFER
            },
            (100, 0),
        ),
        (205, 120, RenewalRules::default(), (200, 40)),
        (206, 120, TRANSFER, (160, 0)),
    ];
    for (telegram, minutes, rules, expected) in cases {
        let tariff = set_rules(&kit, &tariff, rules).await;
        let (client_id, subscription) = holder(&kit, &tariff, telegram, 40).await;
        let subscription = ended(&kit, &subscription, Duration::minutes(minutes)).await;
        renew(&kit, client_id, &tariff, &subscription).await;
        assert_eq!(
            counter(&kit, &subscription).await,
            expected,
            "{minutes} мин, {rules:?}"
        );
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn в_отсрочке_остаток_цел_а_после_неё_сгорает() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 2).await;
    let tariff = metered(&kit, BURN).await;
    for (telegram, passed, expected, burned) in [
        (301, Days::zero(), (200, 40), false),
        (302, Days::hours(50), (100, 0), true),
    ] {
        let (client_id, subscription) = holder(&kit, &tariff, telegram, 40).await;
        let subscription = ended(&kit, &subscription, Duration::minutes(5)).await;
        let granted = kit
            .services
            .autorenew()
            .grant_grace(kit.services.now())
            .await
            .unwrap();
        assert_eq!(granted, 1);
        sqlx::query(
            "UPDATE subscription_grace SET expired_at = expired_at - $2, \
             grace_until = grace_until - $2 WHERE subscription_id = $1",
        )
        .bind(subscription.id.0)
        .bind(passed)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
        let until = remna_user(&kit, &subscription).await.expire_at - passed;
        let status = if burned {
            SubscriptionStatus::Expired
        } else {
            SubscriptionStatus::Active
        };
        let subscription = expire_in(&kit, &subscription, until, status).await;
        renew(&kit, client_id, &tariff, &subscription).await;
        assert_eq!(counter(&kit, &subscription).await, expected);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn повтор_выдачи_после_сбоя_не_сбрасывает_счётчик_дважды() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, TRANSFER).await;
    let fulfillment = kit.services.fulfillment();
    for (telegram, fault, spent_after, left, calls) in [
        (401, Fault::TimeoutAfterApply, 5, 5, 1),
        (402, Fault::Timeout, 45, 0, 2),
    ] {
        let before = resets(&kit);
        let (client_id, subscription) = holder(&kit, &tariff, telegram, 40).await;
        let order = buy_with_balance(
            &kit.services,
            client_id,
            cart(&tariff, 30, Some(&subscription)),
        )
        .await;
        kit.remna.fail_on("reset_user_traffic", fault);
        let first = fulfillment.run(order.id).await.unwrap();
        assert!(
            matches!(first, FulfillmentOutcome::Retry { .. }),
            "{first:?}"
        );
        set_user(&kit, &subscription, |user| {
            user.user_traffic.used_traffic_bytes = (spent_after * GIB) as i64;
        })
        .await;
        let second = fulfillment.run(order.id).await.unwrap();
        assert!(
            matches!(second, FulfillmentOutcome::Done { .. }),
            "{second:?}"
        );
        assert_eq!(counter(&kit, &subscription).await, (160, left));
        assert_eq!(resets(&kit) - before, calls);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сброс_незадолго_до_оплаты_не_отменяет_сброс_при_продлении() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, TRANSFER).await;
    let (client_id, subscription) = holder(&kit, &tariff, 451, 40).await;
    set_user(&kit, &subscription, |user| {
        user.last_traffic_reset_at = Some(Utc::now() + Duration::minutes(1));
    })
    .await;
    renew(&kit, client_id, &tariff, &subscription).await;
    assert_eq!(counter(&kit, &subscription).await, (160, 0));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пауза_считается_от_последнего_продления_и_не_от_первой_покупки() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, PAUSE).await;
    let (client_id, subscription) = holder(&kit, &tariff, 501, 40).await;
    assert_eq!(opens(&kit, &subscription).await, None);
    let order = renew(&kit, client_id, &tariff, &subscription).await;
    let from = order.paid_at.unwrap() + Days::days(10);
    assert_eq!(opens(&kit, &subscription).await, Some(from));
    let request = cart(&tariff, 30, Some(&subscription));
    let checkout = kit.services.checkout();
    let err = checkout.quote(client_id, &request).await.unwrap_err();
    assert_eq!(err.code(), TOO_SOON);
    let shown = super::moment(from, kit.services.settings().remna_offset(), Locale::Ru);
    assert!(err.to_string().contains(&shown), "{err}");
    for provider in [providers::BALANCE, TEST_PAY] {
        let err = checkout
            .start(client_id, &pay(request.clone(), provider))
            .await
            .unwrap_err();
        assert_eq!(err.code(), TOO_SOON, "{provider}");
    }
    let views = kit
        .services
        .subscriptions()
        .list_for_client(client_id)
        .await
        .unwrap();
    assert_eq!(views[0].renewal_from, Some(from));
    assert!(
        checkout.plan_order(client_id, &request).await.is_ok(),
        "автопродление паузу не видит"
    );

    shift_paid(&kit, &subscription, 11).await;
    assert_eq!(opens(&kit, &subscription).await, None);
    assert!(checkout.quote(client_id, &request).await.is_ok());
    shift_paid(&kit, &subscription, -11).await;
    let subscription = ended(&kit, &subscription, Duration::minutes(1)).await;
    assert_eq!(opens(&kit, &subscription).await, None);
    assert!(
        checkout.quote(client_id, &request).await.is_ok(),
        "закончившуюся подписку можно продлить всегда"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn в_отсрочке_пауза_не_действует() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 2).await;
    let tariff = metered(&kit, PAUSE).await;
    let (client_id, subscription) = holder(&kit, &tariff, 551, 40).await;
    renew(&kit, client_id, &tariff, &subscription).await;
    let subscription = ended(&kit, &subscription, Duration::minutes(5)).await;
    kit.services
        .autorenew()
        .grant_grace(kit.services.now())
        .await
        .unwrap();
    assert!(remna_user(&kit, &subscription).await.expire_at > Utc::now());
    assert_eq!(opens(&kit, &subscription).await, None);
    renew(&kit, client_id, &tariff, &subscription).await;
    kit.db.cleanup().await;
}

#[tokio::test]
async fn двойное_нажатие_списывает_один_раз() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, PAUSE).await;
    let (client_id, subscription) = holder(&kit, &tariff, 601, 40).await;
    let before = balance(&kit.services, client_id).await;
    let request = pay(cart(&tariff, 30, Some(&subscription)), providers::BALANCE);
    let checkout = kit.services.checkout();
    let (one, two) = tokio::join!(
        checkout.start(client_id, &request),
        checkout.start(client_id, &request)
    );
    let refused: Vec<_> = [&one, &two]
        .into_iter()
        .filter_map(|result| result.as_ref().err())
        .map(ServiceError::code)
        .collect();
    assert_eq!(refused, vec![TOO_SOON]);
    assert_eq!(before - balance(&kit.services, client_id).await, 299);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn счёт_выставленный_до_паузы_выдаётся() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, PAUSE).await;
    let (client_id, subscription) = holder(&kit, &tariff, 651, 40).await;
    let request = cart(&tariff, 30, Some(&subscription));
    let opened = kit
        .services
        .checkout()
        .start(client_id, &pay(request.clone(), TEST_PAY))
        .await
        .unwrap();
    let CheckoutResult::Redirect { order_id, .. } = opened else {
        panic!("{opened:?}");
    };
    let order = order_by_public_id(&kit.services, order_id).await;
    sqlx::query(
        "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, currency, total_minor, paid_at) \
         SELECT client_id, subscription_id, kind, 'fulfilled', intent, quote, currency, total_minor, now() \
         FROM orders WHERE id = $1",
    )
    .bind(order.id.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    assert!(opens(&kit, &subscription).await.is_some());
    sqlx::query("UPDATE orders SET status = 'paid', paid_at = now() WHERE id = $1")
        .bind(order.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    assert_eq!(counter(&kit, &subscription).await, (200, 40));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn до_оплаты_видно_сколько_сгорит_и_до_какого_срока_успеть() {
    let Some(kit) = kit().await else { return };
    let tariff = metered(&kit, BURN).await;
    let (client_id, subscription) = holder(&kit, &tariff, 701, 40).await;
    let request = cart(&tariff, 30, Some(&subscription));
    let checkout = kit.services.checkout();
    let note = || async {
        checkout
            .quote(client_id, &request)
            .await
            .unwrap()
            .leftover
            .map(|note| (note.bytes / GIB, note.burned, note.until))
    };
    assert_eq!(note().await, None, "до конца больше суток");
    let soon = soon(&kit, &subscription, Duration::hours(5)).await;
    let end = soon.mirror.expire_at.unwrap();
    assert_eq!(note().await, Some((60, false, end)));
    let late = ended(&kit, &soon, Duration::minutes(20)).await;
    let end = late.mirror.expire_at.unwrap();
    assert_eq!(note().await, Some((60, false, end + Duration::hours(1))));
    let late = ended(&kit, &late, Duration::hours(3)).await;
    let end = late.mirror.expire_at.unwrap();
    assert_eq!(note().await, Some((60, true, end)));
    set_rules(&kit, &tariff, TRANSFER).await;
    let view = checkout.quote(client_id, &request).await.unwrap();
    assert_eq!(view.leftover, None);
    assert!(
        serde_json::to_value(view)
            .unwrap()
            .get("leftover")
            .is_none()
    );
    kit.db.cleanup().await;
}

async fn soon(kit: &Kit, subscription: &Subscription, left: Duration) -> Subscription {
    expire_in(kit, subscription, moment(left), SubscriptionStatus::Active).await
}
