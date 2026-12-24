use super::tests::{attempts, drain_to, notices, notifications, renewals};
use super::{AutoRenewReport, LedgerKind, Wallet};
use crate::checkout::testkit::*;
use crate::fulfillment::FulfillmentOutcome;
use chrono::{DateTime, Duration as Days, Utc};
use sn_domain::ids::ClientId;
use sn_domain::jobs::JobPayload;
use sn_domain::money::{Currency, Money};
use sn_domain::order::{Order, OrderStatus};
use sn_domain::renewal::{RenewalRules, RenewalTraffic, TrafficAfterEnd};
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_modules::{BalanceChange, CoreApi};
use sn_store::Db;
use uuid::Uuid;

const TRANSFER_BURN: RenewalRules = RenewalRules {
    traffic: RenewalTraffic::Transfer,
    after_end: TrafficAfterEnd::Burn,
    min_days: None,
    from_other: false,
    when_hidden: false,
};

async fn burning(kit: &Kit) -> Tariff {
    let category = category(&kit.services, "Без сброса").await;
    let tariff = tariff(
        &kit.services,
        category,
        "Без сброса",
        TrafficPolicy {
            limit_bytes: Some(100 * GIB),
            reset: TrafficReset::NoReset,
        },
        vec![squad(1)],
    )
    .await;
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .set_renewal(tariff.id, &TRANSFER_BURN)
        .await
        .unwrap();
    conn.tariffs().get(tariff.id).await.unwrap()
}

async fn counter(kit: &Kit, subscription: &Subscription) -> (u64, u64) {
    let user = remna_user(kit, subscription).await;
    (
        u64::try_from(user.traffic_limit_bytes).unwrap() / GIB,
        u64::try_from(user.user_traffic.used_traffic_bytes).unwrap() / GIB,
    )
}

async fn top_up_jobs(kit: &Kit) -> Vec<ClientId> {
    kit.services.events().dispatch_pending(500).await.unwrap();
    jobs(&kit.services)
        .await
        .into_iter()
        .filter_map(|job| match job {
            JobPayload::AutoRenewTopUp { client_id } => Some(client_id),
            _ => None,
        })
        .collect()
}

async fn charged(kit: &Kit, subscription: &Subscription) -> Vec<Order> {
    renewals(kit, subscription)
        .await
        .into_iter()
        .map(|(order, _)| order)
        .filter(|order| order.status == OrderStatus::Paid)
        .collect()
}

async fn holder(
    kit: &Kit,
    tariff: &Tariff,
    telegram_id: i64,
    expire_at: DateTime<Utc>,
) -> (ClientId, Subscription) {
    let client_id = client(&kit.services, telegram_id).await;
    let subscription = provision(kit, client_id, tariff, 30).await;
    set_user(kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = i64::try_from(40 * GIB).unwrap();
    })
    .await;
    let status = if expire_at > kit.services.now() {
        SubscriptionStatus::Active
    } else {
        SubscriptionStatus::Expired
    };
    let subscription = expire_in(kit, &subscription, expire_at, status).await;
    drain_to(kit, client_id, 100).await;
    (client_id, subscription)
}

#[tokio::test]
async fn пополнение_сразу_продлевает_до_конца_с_остатком_а_после_часа_заново() {
    let Some(kit) = kit().await else { return };
    let tariff = burning(&kit).await;
    let now = kit.services.now();
    let auto = kit.services.autorenew();
    let cases = [
        (9301, Days::hours(12), Some(0), (160, 0)),
        (9302, Days::minutes(-30), Some(60), (160, 0)),
        (9303, Days::hours(-2), None, (100, 0)),
    ];
    for (telegram_id, offset, warned, expected) in cases {
        let (client_id, subscription) = holder(&kit, &tariff, telegram_id, moment(offset)).await;
        let end = subscription.mirror.expire_at.unwrap();
        top_up_jobs(&kit).await;
        assert_eq!(auto.run_due(now).await.unwrap().reminded, 1, "{offset}");
        let sent = notices(&jobs(&kit.services).await, "autorenew.reminder");
        assert_eq!(sent.len(), 1);
        let params = &sent[0].1;
        assert_eq!(params["missing"]["minor"], 199);
        match warned {
            Some(minutes) => {
                assert_eq!(
                    params["burn_at"],
                    serde_json::json!(end + Days::minutes(minutes)),
                    "{offset}"
                );
                assert_eq!(params["leftover_bytes"], 60 * GIB);
            }
            None => {
                assert!(params["burn_at"].is_null(), "{offset}");
                assert!(params["leftover_bytes"].is_null());
            }
        }

        credit(&kit.services, client_id, 1_000).await;
        assert_eq!(top_up_jobs(&kit).await, vec![client_id]);
        let report = auto.after_top_up(client_id, now).await.unwrap();
        assert_eq!((report.due, report.charged), (1, 1), "{offset}");
        assert_eq!(balance(&kit.services, client_id).await, 1_100 - 299);
        let orders = charged(&kit, &subscription).await;
        assert_eq!(orders.len(), 1);
        let paid_at = orders[0].paid_at.unwrap();
        let again = auto.after_top_up(client_id, now).await.unwrap();
        assert_eq!(again.charged, 0);
        assert_eq!(auto.run_due(now).await.unwrap().charged, 0);

        let outcome = kit.services.fulfillment().run(orders[0].id).await.unwrap();
        assert!(
            matches!(outcome, FulfillmentOutcome::Done { .. }),
            "{outcome:?}"
        );
        assert_eq!(counter(&kit, &subscription).await, expected, "{offset}");
        let renewed = remna_user(&kit, &subscription).await.expire_at;
        let shift = renewed - (end.max(paid_at) + Days::days(30));
        assert!(shift.num_seconds().abs() <= 1, "{offset}: {shift}");
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пополнения_мало_ничего_не_записывает_и_не_напоминает_снова() {
    let Some(kit) = kit().await else { return };
    let tariff = burning(&kit).await;
    let now = kit.services.now();
    let auto = kit.services.autorenew();
    let (client_id, subscription) = holder(&kit, &tariff, 9304, moment(Days::hours(12))).await;
    auto.run_due(now).await.unwrap();
    assert_eq!(attempts(&kit, &subscription).await, 1);
    jobs(&kit.services).await;

    credit(&kit.services, client_id, 100).await;
    assert_eq!(top_up_jobs(&kit).await, vec![client_id]);
    assert_eq!(
        auto.after_top_up(client_id, now).await.unwrap(),
        AutoRenewReport {
            due: 1,
            ..AutoRenewReport::default()
        }
    );
    assert_eq!(attempts(&kit, &subscription).await, 1);
    assert_eq!(
        notifications(&jobs(&kit.services).await, "autorenew.reminder"),
        0
    );
    assert_eq!(balance(&kit.services, client_id).await, 200);
    assert!(charged(&kit, &subscription).await.is_empty());

    let next_day = auto.run_due(now + Days::days(1)).await.unwrap();
    assert_eq!((next_day.charged, next_day.reminded), (0, 0));
    assert_eq!(attempts(&kit, &subscription).await, 2);

    credit(&kit.services, client_id, 100).await;
    let report = auto
        .after_top_up(client_id, now + Days::days(1))
        .await
        .unwrap();
    assert_eq!(report.charged, 1);
    assert_eq!(attempts(&kit, &subscription).await, 3);
    assert_eq!(auto.run_due(now + Days::days(2)).await.unwrap().charged, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_не_списывает_раньше_окна_и_до_первой_попытки() {
    let Some(kit) = kit().await else { return };
    let tariff = burning(&kit).await;
    let now = kit.services.now();
    let auto = kit.services.autorenew();
    for (telegram_id, offset) in [(9305, Days::days(5)), (9306, Days::hours(12))] {
        let (client_id, subscription) = holder(&kit, &tariff, telegram_id, moment(offset)).await;
        credit(&kit.services, client_id, 1_000).await;
        let report = auto.after_top_up(client_id, now).await.unwrap();
        assert_eq!((report.due, report.charged), (1, 0), "{offset}");
        assert_eq!(attempts(&kit, &subscription).await, 0);
        assert_eq!(balance(&kit.services, client_id).await, 1_100);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn подписку_платёжки_пополнение_не_продлевает_с_баланса() {
    let Some(kit) = kit().await else { return };
    let tariff = burning(&kit).await;
    let now = kit.services.now();
    let auto = kit.services.autorenew();
    let (client_id, subscription) = holder(&kit, &tariff, 9308, moment(Days::hours(12))).await;
    auto.run_due(now).await.unwrap();
    assert_eq!(attempts(&kit, &subscription).await, 1);
    sqlx::query(
        "INSERT INTO provider_subscriptions (provider, external_id, client_id, subscription_id, days, \
         offer_id, periodicity, every_text, name, amount_minor, currency, email, status) \
         VALUES ('lava', 'c-9308', $1, $2, 30, '', 'MONTHLY', 'каждый месяц', 'Без сброса', 299, 'USD', \
         'buyer@example.com', 'active')",
    )
    .bind(client_id.0)
    .bind(subscription.id.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    credit(&kit.services, client_id, 1_000).await;
    let report = auto.after_top_up(client_id, now).await.unwrap();
    assert_eq!((report.due, report.charged), (1, 0));
    assert_eq!(attempts(&kit, &subscription).await, 1);
    assert_eq!(balance(&kit.services, client_id).await, 1_100);
    assert!(charged(&kit, &subscription).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn событие_задачи_только_на_зачисление_в_основной_кошелёк() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 9307).await;
    credit(&kit.services, client_id, 500).await;
    assert_eq!(top_up_jobs(&kit).await, vec![client_id]);
    let change = |wallet, kind, minor| BalanceChange {
        client_id,
        wallet,
        amount: Money::new(minor, Currency::Usd),
        kind,
        comment: None,
        idempotency_key: format!("test:{}", Uuid::new_v4()),
        order_id: None,
        payment_id: None,
    };
    kit.services
        .change_balance(change(Wallet::Main, LedgerKind::Purchase, -200))
        .await
        .unwrap();
    kit.services
        .change_balance(change(Wallet::Referral, LedgerKind::ReferralCredit, 300))
        .await
        .unwrap();
    assert!(top_up_jobs(&kit).await.is_empty());
    credit(&kit.services, client_id, 100).await;
    credit(&kit.services, client_id, 100).await;
    assert_eq!(top_up_jobs(&kit).await, vec![client_id]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn плановое_списание_до_конца_прибавляет_остаток_а_позже_часа_выдаёт_заново() {
    let Some(kit) = kit().await else { return };
    let tariff = burning(&kit).await;
    let now = kit.services.now();
    let auto = kit.services.autorenew();
    let cases = [
        (9311, Days::hours(12), (160, 0)),
        (9312, Days::minutes(-50), (160, 0)),
        (9313, Days::minutes(-70), (100, 0)),
        (9314, Days::hours(-30), (100, 0)),
    ];
    for (telegram_id, offset, expected) in cases {
        let (client_id, subscription) = holder(&kit, &tariff, telegram_id, moment(offset)).await;
        let end = subscription.mirror.expire_at.unwrap();
        credit(&kit.services, client_id, 1_000).await;
        assert_eq!(auto.run_due(now).await.unwrap().charged, 1, "{offset}");
        let orders = charged(&kit, &subscription).await;
        assert_eq!(orders.len(), 1);
        let paid_at = orders[0].paid_at.unwrap();
        let outcome = kit.services.fulfillment().run(orders[0].id).await.unwrap();
        assert!(
            matches!(outcome, FulfillmentOutcome::Done { .. }),
            "{outcome:?}"
        );
        assert_eq!(counter(&kit, &subscription).await, expected, "{offset}");
        let renewed = remna_user(&kit, &subscription).await.expire_at;
        let shift = renewed - (end.max(paid_at) + Days::days(30));
        assert!(shift.num_seconds().abs() <= 1, "{offset}: {shift}");
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_работает_на_скрытом_тарифе_в_обоих_состояниях() {
    for when_hidden in [true, false] {
        let Some(kit) = kit().await else { return };
        let tariff = burning(&kit).await;
        let admin = kit
            .services
            .auth()
            .upsert_owner("owner@example.com", "очень-надёжный-пароль")
            .await
            .unwrap()
            .0;
        let (client_id, subscription) = holder(&kit, &tariff, 9_311, moment(Days::hours(12))).await;
        kit.services
            .tariffs()
            .set_on_sale(tariff.id, false, Some(when_hidden), admin)
            .await
            .unwrap();
        credit(&kit.services, client_id, 1_000).await;
        let now = kit.services.now();
        let report = kit.services.autorenew().run_due(now).await.unwrap();
        assert_eq!((report.due, report.charged), (1, 1), "{when_hidden}");
        let orders = charged(&kit, &subscription).await;
        assert_eq!(orders.len(), 1);
        let outcome = kit.services.fulfillment().run(orders[0].id).await.unwrap();
        assert!(
            matches!(outcome, FulfillmentOutcome::Done { .. }),
            "{outcome:?}"
        );
        kit.db.cleanup().await;
    }
}
