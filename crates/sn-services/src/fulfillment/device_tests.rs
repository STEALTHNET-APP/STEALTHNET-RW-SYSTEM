use super::*;
use crate::checkout::testkit::*;
use crate::subscriptions::LimitsChange;
use chrono::{Duration as Days, Utc};
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::subscription::SubscriptionStatus;
use sn_domain::tariff::{CurrencyPrices, DevicePolicy, ExtraDevices, Tariff};
use sn_domain::traffic::TrafficPolicy;
use sn_modules::{GrantSpec, GrantTarget, SubscriptionGrant};
use sn_store::{NewPeriod, NewTariff};

const ADMIN: Actor = Actor::Admin(AdminId(1));

async fn options(kit: &Kit, on: bool) {
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Options, on, None)
        .await
        .unwrap();
}

async fn held(kit: &Kit, telegram_id: i64, extra: u32) -> (ClientId, Tariff, Subscription) {
    let client_id = client(&kit.services, telegram_id).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(kit, client_id, &tariff, 30).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_extra_devices(subscription.id, extra)
            .await
            .unwrap();
    }
    let subscription = set_user(kit, &subscription, |user| {
        user.hwid_device_limit = Some(3 + i64::from(extra));
    })
    .await;
    let subscription = expire_in(
        kit,
        &subscription,
        moment(Days::days(20)),
        SubscriptionStatus::Active,
    )
    .await;
    (client_id, tariff, subscription)
}

async fn renew_with(
    kit: &Kit,
    client_id: ClientId,
    tariff: &Tariff,
    subscription: &Subscription,
    extra: u32,
) -> Order {
    let mut request = cart(tariff, 30, Some(subscription));
    request.extra_devices = extra;
    let order = buy_with_balance(&kit.services, client_id, request).await;
    let done = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    order
}

async fn stored(kit: &Kit, id: SubscriptionId) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(id).await.unwrap()
}

async fn hold(kit: &Kit, id: SubscriptionId) -> Option<(i32, i32)> {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT held_limit, limit_after FROM subscription_device_holds WHERE subscription_id = $1",
    )
    .bind(id.0)
    .fetch_optional(conn.conn())
    .await
    .unwrap()
}

async fn hwid(kit: &Kit, subscription: &Subscription) -> Option<i64> {
    remna_user(kit, subscription).await.hwid_device_limit
}

#[tokio::test]
async fn без_продажи_доп_устройств_продление_их_сохраняет() {
    let Some(kit) = kit().await else { return };
    let (client_id, tariff, subscription) = held(&kit, 251, 2).await;
    options(&kit, false).await;
    let renewal = renew_with(&kit, client_id, &tariff, &subscription, 0).await;
    assert_eq!(
        order(&kit.services, renewal.id).await.quote.total.minor,
        299
    );
    assert_eq!(hwid(&kit, &subscription).await, Some(5));
    assert_eq!(hold(&kit, subscription.id).await, None);
    let renewed = stored(&kit, subscription.id).await;
    assert_eq!(renewed.extra_devices, 2);
    assert_eq!(renewed.device_limit, None);
    kit.services
        .subscriptions()
        .release_held_devices(Utc::now() + Days::days(60))
        .await
        .unwrap();
    assert_eq!(hwid(&kit, &subscription).await, Some(5));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn доп_устройства_сверх_предела_тарифа_остаются_без_доплаты() {
    let Some(kit) = kit().await else { return };
    let (client_id, tariff, subscription) = held(&kit, 252, 4).await;
    let renewal = renew_with(&kit, client_id, &tariff, &subscription, 2).await;
    assert_eq!(
        order(&kit.services, renewal.id).await.quote.total.minor,
        299 + 2 * 99
    );
    assert_eq!(hwid(&kit, &subscription).await, Some(7));
    assert_eq!(stored(&kit, subscription.id).await.extra_devices, 4);
    let fewer = renew_with(&kit, client_id, &tariff, &subscription, 1).await;
    assert_eq!(
        order(&kit.services, fewer.id).await.quote.total.minor,
        299 + 99
    );
    assert_eq!(stored(&kit, subscription.id).await.extra_devices, 3);
    assert_eq!(hold(&kit, subscription.id).await, Some((7, 6)));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn ручной_лимит_при_продлении_того_же_тарифа_растёт_на_докупленные() {
    let Some(kit) = kit().await else { return };
    let (client_id, tariff, subscription) = held(&kit, 253, 0).await;
    kit.services
        .subscriptions()
        .change_limits(
            subscription.id,
            &LimitsChange {
                devices: Some(9),
                ..Default::default()
            },
            ADMIN,
        )
        .await
        .unwrap();
    renew_with(&kit, client_id, &tariff, &subscription, 2).await;
    assert_eq!(hwid(&kit, &subscription).await, Some(11));
    let renewed = stored(&kit, subscription.id).await;
    assert_eq!(renewed.device_limit, Some(11));
    assert_eq!(renewed.extra_devices, 2);
    renew_with(&kit, client_id, &tariff, &subscription, 2).await;
    assert_eq!(hwid(&kit, &subscription).await, Some(11));
    assert_eq!(stored(&kit, subscription.id).await.device_limit, Some(11));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn ручной_лимит_не_переходит_на_другой_тариф_той_же_категории() {
    let Some(kit) = kit().await else { return };
    let (client_id, standard, subscription) = held(&kit, 254, 0).await;
    let family = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.tariffs()
            .create(&NewTariff {
                traffic_addon: None,
                category_id: standard.category_id,
                name: "Семейный".into(),
                description: None,
                on_sale: true,
                sort: 1,
                devices: DevicePolicy {
                    included: 5,
                    extra: Some(ExtraDevices {
                        max: 5,
                        monthly: CurrencyPrices {
                            usd: Some(99),
                            rub: Some(4_900),
                        },
                        monthly_stars: None,
                        offer_new: true,
                    }),
                },
                traffic: TrafficPolicy::UNLIMITED,
                squads: standard.squads.clone(),
                external_squad: None,
                periods: vec![NewPeriod {
                    id: None,
                    traffic_limit_bytes: None,
                    days: 30,
                    prices: CurrencyPrices {
                        usd: Some(399),
                        rub: Some(29_900),
                    },
                    stars: None,
                    sort: 0,
                    active: true,
                }],
            })
            .await
            .unwrap()
    };
    kit.services
        .subscriptions()
        .change_limits(
            subscription.id,
            &LimitsChange {
                devices: Some(9),
                ..Default::default()
            },
            ADMIN,
        )
        .await
        .unwrap();
    renew_with(&kit, client_id, &family, &subscription, 4).await;
    let renewed = stored(&kit, subscription.id).await;
    assert_eq!(renewed.tariff_id, Some(family.id));
    assert_eq!(renewed.device_limit, None);
    assert_eq!(renewed.extra_devices, 4);
    assert_eq!(hwid(&kit, &subscription).await, Some(9));
    assert_eq!(hold(&kit, subscription.id).await, None);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выдача_того_же_тарифа_сохраняет_доп_устройства() {
    let Some(kit) = kit().await else { return };
    let (client_id, tariff, subscription) = held(&kit, 255, 2).await;
    let period = tariff.periods.iter().find(|p| p.days == 30).unwrap();
    let request = SubscriptionGrant {
        client_id,
        module: ModuleId::Gifts,
        reference: format!("gift:devices:{}", client_id.0),
        label: format!("Подарок: «{}»", tariff.name),
        spec: GrantSpec::Tariff {
            tariff_id: tariff.id,
            period_id: period.id,
            days: 30,
        },
        target: GrantTarget::Subscription(subscription.id),
    };
    let granted = {
        let mut tx = kit.services.store().begin().await.unwrap();
        let granted = kit
            .services
            .grants()
            .grant(&mut tx, &request)
            .await
            .unwrap()
            .unwrap();
        tx.commit().await.unwrap();
        granted
    };
    assert_eq!(granted.plan, PlanKind::Renewal);
    let done = kit
        .services
        .fulfillment()
        .run(granted.order_id)
        .await
        .unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    assert_eq!(hwid(&kit, &subscription).await, Some(5));
    assert_eq!(hold(&kit, subscription.id).await, None);
    assert_eq!(stored(&kit, subscription.id).await.extra_devices, 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_берёт_доп_устройства_в_пределах_тарифа_и_сохраняет_остальные() {
    let Some(kit) = kit().await else { return };
    let (client_id, _, subscription) = held(&kit, 256, 4).await;
    let subscription = expire_in(
        &kit,
        &subscription,
        moment(Days::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    assert!(subscription.autorenew.enabled);
    let report = kit
        .services
        .autorenew()
        .run_due(kit.services.now())
        .await
        .unwrap();
    assert_eq!(report.charged, 1, "{report:?}");
    let renewal = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.orders()
            .for_client(client_id, Default::default())
            .await
            .unwrap()
            .items
            .into_iter()
            .find(|o| o.kind == OrderKind::Renewal)
            .unwrap()
    };
    assert!(matches!(
        renewal.intent,
        PurchaseIntent::Subscription {
            extra_devices: 2,
            ..
        }
    ));
    kit.services.fulfillment().run(renewal.id).await.unwrap();
    assert_eq!(hwid(&kit, &subscription).await, Some(7));
    assert_eq!(stored(&kit, subscription.id).await.extra_devices, 4);
    kit.db.cleanup().await;
}

async fn not_offered(kit: &Kit, tariff: &Tariff) {
    sqlx::query("UPDATE tariffs SET extra_devices_offer_new = false WHERE id = $1")
        .bind(tariff.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn продление_берёт_доп_устройства_и_без_предложения_новым_подпискам() {
    let Some(kit) = kit().await else { return };
    let (client_id, tariff, subscription) = held(&kit, 257, 4).await;
    not_offered(&kit, &tariff).await;
    let renewal = renew_with(&kit, client_id, &tariff, &subscription, 2).await;
    assert_eq!(
        order(&kit.services, renewal.id).await.quote.total.minor,
        299 + 2 * 99
    );
    assert_eq!(hwid(&kit, &subscription).await, Some(7));
    assert_eq!(stored(&kit, subscription.id).await.extra_devices, 4);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_берёт_доп_устройства_и_без_предложения_новым_подпискам() {
    let Some(kit) = kit().await else { return };
    let (client_id, tariff, subscription) = held(&kit, 258, 4).await;
    not_offered(&kit, &tariff).await;
    let subscription = expire_in(
        &kit,
        &subscription,
        moment(Days::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    let report = kit
        .services
        .autorenew()
        .run_due(kit.services.now())
        .await
        .unwrap();
    assert_eq!(report.charged, 1, "{report:?}");
    let renewal = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.orders()
            .for_client(client_id, Default::default())
            .await
            .unwrap()
            .items
            .into_iter()
            .find(|o| o.kind == OrderKind::Renewal)
            .unwrap()
    };
    assert!(matches!(
        renewal.intent,
        PurchaseIntent::Subscription {
            extra_devices: 2,
            ..
        }
    ));
    kit.services.fulfillment().run(renewal.id).await.unwrap();
    assert_eq!(hwid(&kit, &subscription).await, Some(7));
    assert_eq!(stored(&kit, subscription.id).await.extra_devices, 4);
    kit.db.cleanup().await;
}
