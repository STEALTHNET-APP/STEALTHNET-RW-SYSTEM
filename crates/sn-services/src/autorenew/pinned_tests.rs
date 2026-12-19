use super::tests::renewals;
use crate::Actor;
use crate::checkout::testkit::*;
use crate::fulfillment::FulfillmentOutcome;
use crate::subscriptions::tests::ADMIN;
use crate::subscriptions::{
    AUTORENEW_PERIOD_UNKNOWN, AutoRenewChange, AutoRenewPeriod, actions, period_title,
};
use chrono::Duration as Days;
use sn_domain::ids::{ClientId, PeriodId, SubscriptionId};
use sn_domain::order::{OrderStatus, PurchaseIntent};
use sn_domain::subscription::{AutoRenewState, Subscription, SubscriptionStatus};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::TrafficPolicy;
use sn_remnawave::fake::Fault;
use sn_store::Db;

fn period(tariff: &Tariff, days: u32) -> PeriodId {
    tariff.periods.iter().find(|p| p.days == days).unwrap().id
}

fn pin(period_id: PeriodId) -> AutoRenewChange {
    AutoRenewChange {
        enabled: true,
        period_id: Some(period_id),
        pinned: Some(true),
    }
}

async fn current(kit: &Kit, id: SubscriptionId) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(id).await.unwrap()
}

async fn buy(
    kit: &Kit,
    client_id: ClientId,
    tariff: &Tariff,
    days: u32,
    subscription: &Subscription,
) -> Subscription {
    credit(&kit.services, client_id, 10_000).await;
    let order = buy_with_balance(
        &kit.services,
        client_id,
        cart(tariff, days, Some(subscription)),
    )
    .await;
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    current(kit, subscription.id).await
}

async fn audit(kit: &Kit, id: SubscriptionId) -> Vec<sn_store::AuditRecord> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity("subscription", id.0, 20)
        .await
        .unwrap()
        .into_iter()
        .filter(|record| record.action == actions::AUTORENEW_PERIOD)
        .collect()
}

#[tokio::test]
async fn закреплённый_срок_не_меняет_ручная_покупка_и_автопродление_берёт_его() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 9101).await;
    let tariff = standard(&kit.services).await;
    let base = period(&tariff, 30);
    let bigger = period(&tariff, 90);
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    assert_eq!(
        subscription.autorenew,
        AutoRenewState {
            enabled: true,
            period_id: Some(base),
            pinned: false
        }
    );
    let ops = kit.services.subscriptions();
    let pinned = ops
        .change_autorenew(subscription.id, pin(base), ADMIN)
        .await
        .unwrap();
    assert_eq!(
        pinned,
        AutoRenewState {
            enabled: true,
            period_id: Some(base),
            pinned: true
        }
    );
    let after = buy(&kit, client_id, &tariff, 90, &subscription).await;
    assert_eq!(after.autorenew, pinned);

    let due = expire_in(
        &kit,
        &after,
        moment(Days::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    let before = balance(&kit.services, client_id).await;
    let report = kit
        .services
        .autorenew()
        .run_due(kit.services.now())
        .await
        .unwrap();
    assert_eq!(report.charged, 1);
    assert_eq!(balance(&kit.services, client_id).await, before - 299);
    let charged: Vec<_> = renewals(&kit, &due)
        .await
        .into_iter()
        .filter(|(order, _)| order.status == OrderStatus::Paid)
        .collect();
    assert_eq!(charged.len(), 1);
    assert!(matches!(
        charged[0].0.intent,
        PurchaseIntent::Subscription { period_id, .. } if period_id == base
    ));
    kit.services
        .fulfillment()
        .run(charged[0].0.id)
        .await
        .unwrap();
    assert_eq!(current(&kit, subscription.id).await.autorenew, pinned);

    ops.change_autorenew(
        subscription.id,
        AutoRenewChange {
            enabled: true,
            period_id: None,
            pinned: Some(false),
        },
        ADMIN,
    )
    .await
    .unwrap();
    let unpinned = buy(&kit, client_id, &tariff, 90, &subscription).await;
    assert_eq!(
        unpinned.autorenew,
        AutoRenewState {
            enabled: true,
            period_id: Some(bigger),
            pinned: false
        }
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn переход_на_другой_тариф_снимает_закрепление_срока() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 9102).await;
    let tariff = standard(&kit.services).await;
    let other_category = category(&kit.services, "Другие").await;
    let other = self::tariff(
        &kit.services,
        other_category,
        "Другой",
        TrafficPolicy::UNLIMITED,
        vec![squad(1), squad(2)],
    )
    .await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    kit.services
        .subscriptions()
        .change_autorenew(subscription.id, pin(period(&tariff, 30)), ADMIN)
        .await
        .unwrap();
    let moved = buy(&kit, client_id, &other, 90, &subscription).await;
    assert_eq!(
        moved.autorenew,
        AutoRenewState {
            enabled: true,
            period_id: Some(period(&other, 90)),
            pinned: false
        }
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отметить_выданным_не_трогает_закреплённый_срок() {
    let Some(kit) = kit().await else { return };
    for (telegram_id, pinned) in [(9103, true), (9104, false)] {
        let client_id = client(&kit.services, telegram_id).await;
        let tariff = standard(&kit.services).await;
        let base = period(&tariff, 30);
        let subscription = provision(&kit, client_id, &tariff, 30).await;
        let subscription = expire_in(
            &kit,
            &subscription,
            moment(Days::days(10)),
            SubscriptionStatus::Active,
        )
        .await;
        if pinned {
            kit.services
                .subscriptions()
                .change_autorenew(subscription.id, pin(base), ADMIN)
                .await
                .unwrap();
        }
        credit(&kit.services, client_id, 10_000).await;
        let stuck = buy_with_balance(
            &kit.services,
            client_id,
            cart(&tariff, 90, Some(&subscription)),
        )
        .await;
        let fulfillment = kit.services.fulfillment();
        kit.remna.fail_on("update_user", Fault::Timeout);
        let first = fulfillment.run(stuck.id).await.unwrap();
        assert!(
            matches!(first, FulfillmentOutcome::Retry { .. }),
            "{first:?}"
        );
        kit.services
            .subscriptions()
            .add_days(subscription.id, 7, ADMIN)
            .await
            .unwrap();
        let second = fulfillment.run(stuck.id).await.unwrap();
        assert!(
            matches!(second, FulfillmentOutcome::Review { .. }),
            "{second:?}"
        );
        fulfillment
            .mark_fulfilled(stuck.id, "Продлили вручную в панели", ADMIN)
            .await
            .unwrap();
        let expected = if pinned {
            AutoRenewState {
                enabled: true,
                period_id: Some(base),
                pinned: true,
            }
        } else {
            AutoRenewState {
                enabled: true,
                period_id: Some(period(&tariff, 90)),
                pinned: false,
            }
        };
        assert_eq!(current(&kit, subscription.id).await.autorenew, expected);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оператор_выбирает_только_продаваемый_срок_и_это_попадает_в_журнал() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 9105).await;
    let tariff = standard(&kit.services).await;
    let other_category = category(&kit.services, "Другие").await;
    let other = self::tariff(
        &kit.services,
        other_category,
        "Другой",
        TrafficPolicy::UNLIMITED,
        vec![squad(1)],
    )
    .await;
    let base = period(&tariff, 30);
    let bigger = period(&tariff, 90);
    let subscription = provision(&kit, client_id, &tariff, 90).await;
    let ops = kit.services.subscriptions();
    let foreign = ops
        .change_autorenew(subscription.id, pin(period(&other, 30)), ADMIN)
        .await
        .unwrap_err();
    assert_eq!(foreign.code(), AUTORENEW_PERIOD_UNKNOWN);
    assert_eq!(
        current(&kit, subscription.id).await.autorenew.period_id,
        Some(bigger)
    );
    assert!(audit(&kit, subscription.id).await.is_empty());

    ops.change_autorenew(subscription.id, pin(base), ADMIN)
        .await
        .unwrap();
    let records = audit(&kit, subscription.id).await;
    assert_eq!(records.len(), 1);
    let currency = kit.services.settings().currency;
    let details = &records[0].details;
    assert_eq!(records[0].actor_kind, "admin");
    assert_eq!(details["client_id"], client_id.0);
    assert_eq!(details["from_id"], bigger.0);
    assert_eq!(details["to_id"], base.0);
    assert_eq!(
        details["from"],
        period_title(&tariff, bigger, currency).unwrap()
    );
    assert_eq!(
        details["to"],
        period_title(&tariff, base, currency).unwrap()
    );
    assert_eq!(details["pinned"], true);
    assert_eq!(details["was_pinned"], false);
    assert_eq!(details["enabled"], true);

    ops.change_autorenew(subscription.id, pin(base), ADMIN)
        .await
        .unwrap();
    assert_eq!(audit(&kit, subscription.id).await.len(), 1);
    let view = ops.admin_view(subscription.id, ADMIN).await.unwrap();
    assert_eq!(
        view.autorenew_periods,
        vec![
            AutoRenewPeriod {
                id: base,
                title: period_title(&tariff, base, currency).unwrap(),
                offered: true,
            },
            AutoRenewPeriod {
                id: bigger,
                title: period_title(&tariff, bigger, currency).unwrap(),
                offered: true,
            },
        ]
    );

    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET autorenew_period_id = NULL, autorenew_period_pinned = false WHERE id = $1")
            .bind(subscription.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let empty = ops
        .change_autorenew(
            subscription.id,
            AutoRenewChange {
                enabled: true,
                period_id: None,
                pinned: Some(true),
            },
            ADMIN,
        )
        .await
        .unwrap_err();
    assert_eq!(empty.code(), AUTORENEW_PERIOD_UNKNOWN);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn клиент_не_меняет_закреплённый_срок_и_не_снимает_закрепление() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 9106).await;
    let tariff = standard(&kit.services).await;
    let base = period(&tariff, 30);
    let bigger = period(&tariff, 90);
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let ops = kit.services.subscriptions();
    let me = Actor::Client(client_id);

    let other_category = category(&kit.services, "Другие").await;
    let other = self::tariff(
        &kit.services,
        other_category,
        "Другой",
        TrafficPolicy::UNLIMITED,
        vec![squad(1)],
    )
    .await;
    let foreign = ops
        .set_autorenew(subscription.id, true, Some(period(&other, 30)), me)
        .await
        .unwrap_err();
    assert_eq!(foreign.code(), AUTORENEW_PERIOD_UNKNOWN);

    ops.change_autorenew(subscription.id, pin(base), ADMIN)
        .await
        .unwrap();
    ops.set_autorenew(subscription.id, false, Some(bigger), me)
        .await
        .unwrap();
    let off = current(&kit, subscription.id).await.autorenew;
    assert_eq!(
        off,
        AutoRenewState {
            enabled: false,
            period_id: Some(base),
            pinned: true
        }
    );
    let state = ops
        .change_autorenew(
            subscription.id,
            AutoRenewChange {
                enabled: true,
                period_id: Some(bigger),
                pinned: Some(false),
            },
            me,
        )
        .await
        .unwrap();
    assert_eq!(
        state,
        AutoRenewState {
            enabled: true,
            period_id: Some(base),
            pinned: true
        }
    );
    assert_eq!(audit(&kit, subscription.id).await.len(), 1);
    kit.db.cleanup().await;
}
