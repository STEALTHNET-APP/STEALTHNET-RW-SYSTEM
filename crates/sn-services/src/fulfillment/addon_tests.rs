use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{Channel, CheckoutResult, ItemCheckoutRequest, ItemRequest};
use chrono::{Duration as Days, Utc};
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_domain::money::Stars;
use sn_domain::payment::providers;
use sn_domain::subscription::SubscriptionStatus;
use sn_domain::tariff::{
    CurrencyPrices, DevicePolicy, ExtraDevices, Tariff, TrafficAddon, TrafficLeftover, TrafficPack,
};
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_modules::Module;
use sn_modules::catalog::options::{
    self, DevicesRequest, ITEM_DEVICES, ITEM_TRAFFIC, OptionsError, OptionsModule,
    OptionsRejection, REMOVE_DEVICES, TrafficRequest,
};
use sn_modules::{DevicesLeft, ModuleConfig};
use sn_remnawave::UserStatus;
use sn_remnawave::fake::sample_device;
use sn_store::{NewPeriod, NewTariff};
use std::sync::Arc;

pub(super) async fn options_kit() -> Option<Kit> {
    kit_with(vec![Arc::new(OptionsModule) as Arc<dyn Module>]).await
}

async fn limited(kit: &Kit, reset: TrafficReset, leftover: TrafficLeftover) -> Tariff {
    let category = category(&kit.services, "Лимит").await;
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            category_id: category,
            name: "Сто гигабайт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: Some(ExtraDevices {
                    max: 2,
                    monthly: CurrencyPrices {
                        usd: Some(99),
                        rub: Some(4_900),
                    },
                    monthly_stars: Some(Stars(50)),
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy {
                limit_bytes: Some(100 * GIB),
                reset,
            },
            traffic_addon: Some(TrafficAddon {
                packs: vec![TrafficPack {
                    gb: 10,
                    prices: CurrencyPrices {
                        usd: Some(150),
                        rub: Some(10_000),
                    },
                    stars: Some(Stars(75)),
                }],
                leftover,
            }),
            squads: vec![squad(1)],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: CurrencyPrices {
                    usd: Some(299),
                    rub: Some(19_900),
                },
                stars: Some(Stars(150)),
                sort: 0,
                active: true,
            }],
        })
        .await
        .unwrap()
}

fn devices_item(subscription: &Subscription, count: u32) -> ItemRequest {
    ItemRequest {
        module: ModuleId::Options,
        kind: ITEM_DEVICES.into(),
        payload: DevicesRequest {
            subscription_id: subscription.id,
            count,
        }
        .payload(),
        subscription_id: Some(subscription.id),
        promo_code: None,
    }
}

pub(super) fn traffic_item(subscription: &Subscription, gb: u32) -> ItemRequest {
    ItemRequest {
        module: ModuleId::Options,
        kind: ITEM_TRAFFIC.into(),
        payload: TrafficRequest {
            subscription_id: subscription.id,
            gb,
        }
        .payload(),
        subscription_id: Some(subscription.id),
        promo_code: None,
    }
}

async fn buy_item(kit: &Kit, client_id: ClientId, item: ItemRequest) -> Order {
    let result = kit
        .services
        .checkout()
        .start_item(
            client_id,
            &ItemCheckoutRequest {
                item,
                provider: providers::BALANCE.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Completed { order_id, .. } = result else {
        panic!("оплата с баланса должна проходить сразу: {result:?}");
    };
    let order = order_by_public_id(&kit.services, order_id).await;
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    self::order(&kit.services, order.id).await
}

pub(super) async fn bought(kit: &Kit, subscription: &Subscription) -> Option<ExtraTraffic> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions()
        .extra_traffic(subscription.id)
        .await
        .unwrap()
}

async fn renew_with_balance(kit: &Kit, client_id: ClientId, tariff: &Tariff, sub: &Subscription) {
    let renewal = buy_with_balance(&kit.services, client_id, cart(tariff, 30, Some(sub))).await;
    let done = kit.services.fulfillment().run(renewal.id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
}

#[tokio::test]
async fn устройства_до_конца_подписки_стоят_по_дням_и_сразу_работают() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 801).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let subscription = expire_in(
        &kit,
        &subscription,
        Utc::now() + Days::days(14) + Days::hours(12),
        SubscriptionStatus::Active,
    )
    .await;
    let order = buy_item(&kit, client_id, devices_item(&subscription, 2)).await;
    assert_eq!(order.quote.total.minor, 99);
    assert_eq!(order.status, OrderStatus::Fulfilled);
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.hwid_device_limit, Some(5));
    let mut conn = kit.services.store().conn().await.unwrap();
    let stored = conn.subscriptions().get(subscription.id).await.unwrap();
    drop(conn);
    assert_eq!(stored.extra_devices, 2);
    let calls = kit.remna.calls_of("update_user").len();
    let again = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(again, FulfillmentOutcome::Done { .. }),
        "{again:?}"
    );
    assert_eq!(kit.remna.calls_of("update_user").len(), calls);
    let audit = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.audit()
            .for_entity("subscription", subscription.id.0, 20)
            .await
            .unwrap()
    };
    assert_eq!(audit[0].action, crate::subscriptions::actions::DEVICE_ADDON);
    kit.db.cleanup().await;
}

async fn paid_payloads(kit: &Kit, client_id: ClientId) -> Vec<(i64, serde_json::Value)> {
    let mut conn = kit.services.store().conn().await.unwrap();
    let rows: Vec<(serde_json::Value,)> = sqlx::query_as(
        "SELECT payload FROM domain_events WHERE kind = 'payment_paid' AND client_id = $1 \
         ORDER BY id",
    )
    .bind(client_id.0)
    .fetch_all(conn.conn())
    .await
    .unwrap();
    rows.into_iter()
        .map(|(payload,)| (payload["order_id"].as_i64().unwrap(), payload))
        .collect()
}

#[tokio::test]
async fn оплата_докупки_называет_товар_модуля_а_оплата_подписки_нет() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 831).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let devices = buy_item(&kit, client_id, devices_item(&subscription, 2)).await;
    let paid = paid_payloads(&kit, client_id).await;
    assert_eq!(paid.len(), 2);
    let (_, plain) = &paid[0];
    assert_eq!(plain["order_kind"], "new");
    assert!(plain.get("item").is_none(), "{plain}");
    let (order_id, payload) = &paid[1];
    assert_eq!(*order_id, devices.id.0);
    assert_eq!(payload["order_kind"], "module");
    assert_eq!(
        payload["item"],
        serde_json::json!({"module": "options", "kind": "devices"})
    );
    let events = events(&kit.services, client_id).await;
    assert!(events.iter().any(|e| matches!(
        e,
        DomainEvent::PaymentPaid { order_id, item: Some(item), .. }
            if *order_id == devices.id && item.module == ModuleId::Options && item.kind == ITEM_DEVICES
    )));

    let other = client(&kit.services, 832).await;
    let tariff = limited(&kit, TrafficReset::OnPayment, TrafficLeftover::Carry).await;
    let subscription = provision(&kit, other, &tariff, 30).await;
    let traffic = buy_item(&kit, other, traffic_item(&subscription, 10)).await;
    let paid = paid_payloads(&kit, other).await;
    let (order_id, payload) = paid.last().unwrap();
    assert_eq!(*order_id, traffic.id.0);
    assert_eq!(
        payload["item"],
        serde_json::json!({"module": "options", "kind": "traffic"})
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пакет_трафика_включает_подписку_а_остаток_переносится_при_продлении() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 802).await;
    let tariff = limited(&kit, TrafficReset::OnPayment, TrafficLeftover::Carry).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let subscription = set_user(&kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = (100 * GIB) as i64;
        user.status = UserStatus::Limited;
    })
    .await;
    let order = buy_item(&kit, client_id, traffic_item(&subscription, 10)).await;
    assert_eq!(order.quote.total.minor, 150);
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.traffic_limit_bytes, (110 * GIB) as i64);
    assert_eq!(user.status, UserStatus::Active);
    let state = bought(&kit, &subscription).await.unwrap();
    assert_eq!(state.bytes, 10 * GIB);
    assert_eq!(state.window_ends_at, None);
    let again = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(again, FulfillmentOutcome::Done { .. }),
        "{again:?}"
    );
    assert_eq!(
        remna_user(&kit, &subscription).await.traffic_limit_bytes,
        (110 * GIB) as i64
    );
    let subscription = set_user(&kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = (105 * GIB) as i64;
    })
    .await;
    renew_with_balance(&kit, client_id, &tariff, &subscription).await;
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.traffic_limit_bytes, (105 * GIB) as i64);
    assert_eq!(user.user_traffic.used_traffic_bytes, 0);
    assert_eq!(bought(&kit, &subscription).await.unwrap().bytes, 5 * GIB);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn при_сгорании_продление_возвращает_лимит_тарифа() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 803).await;
    let tariff = limited(&kit, TrafficReset::OnPayment, TrafficLeftover::Burn).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    buy_item(&kit, client_id, traffic_item(&subscription, 10)).await;
    let subscription = set_user(&kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = (40 * GIB) as i64;
    })
    .await;
    renew_with_balance(&kit, client_id, &tariff, &subscription).await;
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.traffic_limit_bytes, (100 * GIB) as i64);
    assert!(bought(&kit, &subscription).await.is_none());
    kit.db.cleanup().await;
}

async fn bought_before_reset(
    kit: &Kit,
    telegram_id: i64,
    leftover: TrafficLeftover,
) -> Subscription {
    let client_id = client(&kit.services, telegram_id).await;
    let tariff = limited(kit, TrafficReset::Month, leftover).await;
    let subscription = provision(kit, client_id, &tariff, 30).await;
    let subscription = set_user(kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = (100 * GIB) as i64;
        user.user_traffic.lifetime_used_traffic_bytes = (100 * GIB) as i64;
        user.last_traffic_reset_at = Some(Utc::now() - Days::days(10) + Days::nanoseconds(789));
        user.status = UserStatus::Limited;
    })
    .await;
    buy_item(kit, client_id, traffic_item(&subscription, 10)).await;
    set_user(kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = (105 * GIB) as i64;
        user.user_traffic.lifetime_used_traffic_bytes = (105 * GIB) as i64;
    })
    .await
}

async fn reset_by_panel(kit: &Kit, subscription: &Subscription) {
    set_user(kit, subscription, |user| {
        user.user_traffic.used_traffic_bytes = (3 * GIB) as i64;
        user.user_traffic.lifetime_used_traffic_bytes = (108 * GIB) as i64;
        user.last_traffic_reset_at = Some(Utc::now());
    })
    .await;
}

#[tokio::test]
async fn после_сброса_панели_докупленное_сгорает() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let subscription = bought_before_reset(&kit, 804, TrafficLeftover::Burn).await;
    let state = bought(&kit, &subscription).await.unwrap();
    let ends = state
        .window_ends_at
        .expect("у месячного сброса есть конец окна");
    assert_eq!(state.window_lifetime, Some(0));
    let ops = kit.services.subscriptions();
    assert_eq!(
        ops.settle_extra_traffic(ends - Days::minutes(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        ops.settle_extra_traffic(ends + Days::minutes(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        remna_user(&kit, &subscription).await.traffic_limit_bytes,
        (110 * GIB) as i64
    );
    reset_by_panel(&kit, &subscription).await;
    assert_eq!(
        ops.settle_extra_traffic(ends + Days::minutes(2))
            .await
            .unwrap(),
        1
    );
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.traffic_limit_bytes, (100 * GIB) as i64);
    assert!(bought(&kit, &subscription).await.is_none());
    kit.db.cleanup().await;
}

async fn retraffic(kit: &Kit, tariff: Tariff, gb: u64) -> Tariff {
    let after = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE tariffs SET traffic_limit_bytes = $2 WHERE id = $1")
            .bind(tariff.id.0)
            .bind((gb * GIB) as i64)
            .execute(conn.conn())
            .await
            .unwrap();
        conn.tariffs().get(tariff.id).await.unwrap()
    };
    let report = kit
        .services
        .tariffs()
        .apply_to_subscribers(&tariff, &after)
        .await
        .unwrap();
    assert!(report.traffic && report.failed == 0, "{report:?}");
    after
}

#[tokio::test]
async fn свой_объём_переживает_докупку_сброс_и_правки_тарифа() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 807).await;
    let tariff = limited(&kit, TrafficReset::Month, TrafficLeftover::Burn).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let ops = kit.services.subscriptions();
    ops.change_limits(
        subscription.id,
        &crate::subscriptions::LimitsChange {
            traffic_limit_bytes: Some(Some(250 * GIB)),
            ..Default::default()
        },
        crate::Actor::Admin(sn_domain::ids::AdminId(1)),
    )
    .await
    .unwrap();
    let subscription = set_user(&kit, &subscription, |user| {
        user.user_traffic.used_traffic_bytes = (100 * GIB) as i64;
        user.user_traffic.lifetime_used_traffic_bytes = (100 * GIB) as i64;
        user.last_traffic_reset_at = Some(Utc::now() - Days::days(10) + Days::nanoseconds(789));
    })
    .await;
    buy_item(&kit, client_id, traffic_item(&subscription, 10)).await;
    let ends = bought(&kit, &subscription)
        .await
        .unwrap()
        .window_ends_at
        .unwrap();
    let limit = async || remna_user(&kit, &subscription).await.traffic_limit_bytes;
    assert_eq!(limit().await, (260 * GIB) as i64);

    let tariff = retraffic(&kit, tariff, 200).await;
    assert_eq!(limit().await, (260 * GIB) as i64);

    reset_by_panel(&kit, &subscription).await;
    assert_eq!(
        ops.settle_extra_traffic(ends + Days::minutes(2))
            .await
            .unwrap(),
        1
    );
    assert_eq!(limit().await, (250 * GIB) as i64);

    retraffic(&kit, tariff, 300).await;
    assert_eq!(limit().await, (250 * GIB) as i64);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn после_сброса_панели_остаток_переносится_в_новый_период() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let subscription = bought_before_reset(&kit, 805, TrafficLeftover::Carry).await;
    let ends = bought(&kit, &subscription)
        .await
        .unwrap()
        .window_ends_at
        .unwrap();
    reset_by_panel(&kit, &subscription).await;
    let ops = kit.services.subscriptions();
    assert_eq!(
        ops.settle_extra_traffic(ends + Days::minutes(1))
            .await
            .unwrap(),
        1
    );
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.traffic_limit_bytes, (105 * GIB) as i64);
    let state = bought(&kit, &subscription).await.unwrap();
    assert_eq!(state.bytes, 5 * GIB);
    assert_eq!(state.window_lifetime, Some(105 * GIB));
    assert!(state.window_ends_at.unwrap() > ends);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn ручной_лимит_админа_снимает_докупленный_остаток() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 806).await;
    let tariff = limited(&kit, TrafficReset::OnPayment, TrafficLeftover::Carry).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    buy_item(&kit, client_id, traffic_item(&subscription, 10)).await;
    assert!(bought(&kit, &subscription).await.is_some());
    kit.services
        .subscriptions()
        .change_limits(
            subscription.id,
            &crate::subscriptions::LimitsChange {
                device_price: None,
                traffic_limit_bytes: Some(Some(200 * GIB)),
                extra_devices: None,
                devices: None,
            },
            crate::Actor::Admin(sn_domain::ids::AdminId(1)),
        )
        .await
        .unwrap();
    assert!(bought(&kit, &subscription).await.is_none());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn докупка_прибавляет_устройства_к_ручному_лимиту() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 805).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let subscription = expire_in(
        &kit,
        &subscription,
        Utc::now() + Days::days(14) + Days::hours(12),
        SubscriptionStatus::Active,
    )
    .await;
    kit.services
        .subscriptions()
        .change_limits(
            subscription.id,
            &crate::subscriptions::LimitsChange {
                device_price: None,
                devices: Some(10),
                ..Default::default()
            },
            crate::Actor::Admin(sn_domain::ids::AdminId(1)),
        )
        .await
        .unwrap();
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(10)
    );
    buy_item(&kit, client_id, devices_item(&subscription, 1)).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(11)
    );
    let mut conn = kit.services.store().conn().await.unwrap();
    let stored = conn.subscriptions().get(subscription.id).await.unwrap();
    assert_eq!(stored.extra_devices, 1);
    assert_eq!(stored.device_limit, Some(11));
    drop(conn);
    kit.db.cleanup().await;
}

async fn allow_removal(kit: &Kit, on: bool) {
    kit.services
        .modules()
        .set_config(
            kit.services.store(),
            ModuleId::Options,
            ModuleConfig::from_value(&serde_json::json!({ REMOVE_DEVICES: on })),
            None,
        )
        .await
        .unwrap();
}

async fn remove(
    kit: &Kit,
    client_id: ClientId,
    subscription: &Subscription,
    extra_now: u32,
) -> Result<DevicesLeft, OptionsRejection> {
    let ctx = kit.services.module_context();
    match options::remove_device(&ctx, client_id, subscription.id, extra_now).await {
        Ok(left) => Ok(left),
        Err(OptionsError::Rejected(rejection)) => Err(rejection),
        Err(OptionsError::Module(err)) => panic!("{err:?}"),
    }
}

async fn stored(kit: &Kit, subscription: &Subscription) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(subscription.id).await.unwrap()
}

async fn with_extra(kit: &Kit, telegram: i64, extra: u32) -> (ClientId, Tariff, Subscription) {
    let client_id = client(&kit.services, telegram).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(kit, client_id, &tariff, 30).await;
    let subscription = expire_in(
        kit,
        &subscription,
        Utc::now() + Days::hours(12),
        SubscriptionStatus::Active,
    )
    .await;
    buy_item(kit, client_id, devices_item(&subscription, extra)).await;
    credit(&kit.services, client_id, 10_000).await;
    let subscription = stored(kit, &subscription).await;
    assert_eq!(subscription.extra_devices, extra);
    (client_id, tariff, subscription)
}

#[tokio::test]
async fn без_настройки_докупленное_устройство_не_убирается() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let (client_id, _, subscription) = with_extra(&kit, 811, 1).await;
    let ctx = kit.services.module_context();
    let mut conn = kit.services.store().conn().await.unwrap();
    let now = kit.services.now();
    let hidden = options::removal(&ctx, &mut conn, client_id, subscription.id, now)
        .await
        .unwrap();
    assert_eq!(hidden, None);
    assert_eq!(
        remove(&kit, client_id, &subscription, 1).await,
        Err(OptionsRejection::RemovalOff)
    );
    allow_removal(&kit, true).await;
    let shown = options::removal(&ctx, &mut conn, client_id, subscription.id, now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((shown.extra_now, shown.limit_after), (1, 3));
    allow_removal(&kit, false).await;
    assert_eq!(
        remove(&kit, client_id, &subscription, 1).await,
        Err(OptionsRejection::RemovalOff)
    );
    drop(conn);
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(4)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn после_отказа_от_устройства_продление_считается_без_него() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let (client_id, tariff, subscription) = with_extra(&kit, 812, 2).await;
    allow_removal(&kit, true).await;
    let money = balance(&kit.services, client_id).await;
    assert_eq!(
        remove(&kit, client_id, &subscription, 2).await,
        Ok(DevicesLeft {
            extra_now: 1,
            limit: 4,
            held: None,
        })
    );
    assert_eq!(
        remove(&kit, client_id, &subscription, 2).await,
        Err(OptionsRejection::DevicesChanged)
    );
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    assert_eq!(
        remove(&kit, client_id, &subscription, 1).await,
        Ok(DevicesLeft {
            extra_now: 0,
            limit: 3,
            held: None,
        })
    );
    assert_eq!(
        remove(&kit, client_id, &subscription, 0).await,
        Err(OptionsRejection::NothingToRemove)
    );
    assert_eq!(balance(&kit.services, client_id).await, money);
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.hwid_device_limit, Some(3));
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        let audit = conn
            .audit()
            .for_entity("subscription", subscription.id.0, 20)
            .await
            .unwrap();
        assert_eq!(
            audit[0].action,
            crate::subscriptions::actions::DEVICE_REMOVED
        );
        assert_eq!(audit[0].actor_id, Some(client_id.0));
    }
    let current = stored(&kit, &subscription).await;
    let price = tariff
        .periods
        .iter()
        .find(|p| p.days == 30)
        .and_then(|p| p.prices.usd)
        .unwrap();
    renew_with_balance(&kit, client_id, &tariff, &current).await;
    assert_eq!(balance(&kit.services, client_id).await, money - price);
    let renewed = stored(&kit, &subscription).await;
    assert_eq!(renewed.extra_devices, 0);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(3)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_после_отказа_списывает_цену_без_устройства() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let (client_id, _, subscription) = with_extra(&kit, 813, 1).await;
    let ops = kit.services.subscriptions();
    ops.set_autorenew(subscription.id, true, None, crate::Actor::Client(client_id))
        .await
        .unwrap();
    allow_removal(&kit, true).await;
    remove(&kit, client_id, &subscription, 1).await.unwrap();
    let before = balance(&kit.services, client_id).await;
    let now = kit.services.now();
    let report = kit.services.autorenew().run_due(now).await.unwrap();
    assert_eq!(report.charged, 1);
    let order = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.orders()
            .for_client(
                client_id,
                sn_domain::paging::PageRequest::new(Some(1), None),
            )
            .await
            .unwrap()
            .items
            .remove(0)
    };
    assert_eq!(
        order.quote.total.minor,
        before - balance(&kit.services, client_id).await
    );
    assert!(
        !order.quote.lines.iter().any(|line| matches!(
            line.kind,
            sn_domain::pricing::QuoteLineKind::ExtraDevices { .. }
        )),
        "{:?}",
        order.quote.lines
    );
    let done = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 0);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(3)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn занятое_место_и_чужая_подписка_не_дают_убрать_устройство() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let (client_id, _, subscription) = with_extra(&kit, 814, 1).await;
    allow_removal(&kit, true).await;
    let user = subscription.remna.as_ref().unwrap().user_id;
    for n in 0..4 {
        kit.remna
            .add_device(sample_device(user, &format!("hwid-{n}"), Utc::now()));
    }
    assert_eq!(
        remove(&kit, client_id, &subscription, 1).await,
        Err(OptionsRejection::DevicesConnected {
            connected: 4,
            limit: 3
        })
    );
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    assert_eq!(kit.remna.devices(user).len(), 4);
    let stranger = client(&kit.services, 815).await;
    assert!(remove(&kit, stranger, &subscription, 1).await.is_err());
    sn_remnawave::RemnawaveApi::delete_user_device(&*kit.remna, user, "hwid-0")
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        remove(&kit, client_id, &subscription, 1),
        remove(&kit, client_id, &subscription, 1)
    );
    assert_eq!(
        [first.is_ok(), second.is_ok()]
            .iter()
            .filter(|ok| **ok)
            .count(),
        1,
        "{first:?} {second:?}"
    );
    let left = stored(&kit, &subscription).await;
    assert_eq!(left.extra_devices, 0);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(3)
    );
    kit.db.cleanup().await;
}

#[test]
fn лимит_после_отказа_не_опускается_ниже_тарифа() {
    use options::limit_without_one;
    assert_eq!(limit_without_one(3, 2, None), Some(4));
    assert_eq!(limit_without_one(3, 1, None), Some(3));
    assert_eq!(limit_without_one(3, 0, None), None);
    assert_eq!(limit_without_one(3, 1, Some(11)), Some(10));
    assert_eq!(limit_without_one(3, 1, Some(3)), Some(3));
    assert_eq!(limit_without_one(3, 1, Some(2)), Some(2));
    assert_eq!(limit_without_one(0, 1, None), None);
}

async fn owner(kit: &Kit) -> sn_domain::ids::AdminId {
    kit.services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

async fn stuck_purchase(kit: &Kit, client_id: ClientId, item: ItemRequest) -> Order {
    let started = kit
        .services
        .checkout()
        .start_item(
            client_id,
            &ItemCheckoutRequest {
                item,
                provider: providers::BALANCE.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Completed { order_id, .. } = started else {
        panic!("{started:?}");
    };
    let stuck = order_by_public_id(&kit.services, order_id).await;
    kit.remna
        .fail_on("update_user", sn_remnawave::fake::Fault::Unavailable);
    let outcome = kit.services.fulfillment().run(stuck.id).await;
    assert!(
        !matches!(outcome, Ok(FulfillmentOutcome::Done { .. })),
        "{outcome:?}"
    );
    stuck
}

async fn give_money_back(kit: &Kit, order: &Order) {
    let payment = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments().for_order(order.id).await.unwrap().remove(0)
    };
    kit.services
        .inbox()
        .refund(
            payment.id,
            &crate::inbox::RefundCommand {
                amount: None,
                method: sn_domain::payment::RefundMethod::Balance,
                subscription_action: sn_domain::payment::RefundSubscriptionAction::Keep,
                reason: Some("Не выдано".into()),
                key: None,
                outside: false,
                stop_autorenew: None,
            },
            owner(kit).await,
        )
        .await
        .unwrap();
}

async fn devices_offer(kit: &Kit, client_id: ClientId, sub: &Subscription) -> (u32, u32) {
    let mut conn = kit.services.store().conn().await.unwrap();
    let offer = options::offer(
        &mut conn,
        client_id,
        sub.id,
        kit.services.settings().currency,
        kit.services.now(),
    )
    .await
    .unwrap();
    (offer.extra_now, offer.can_add)
}

#[tokio::test]
async fn возвращённое_невыданное_устройство_не_мешает_следующей_докупке() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 821).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let max = tariff.devices.max_extra();
    let included = i64::from(tariff.devices.included);
    let stuck = stuck_purchase(&kit, client_id, devices_item(&subscription, max)).await;
    assert_eq!(
        devices_offer(&kit, client_id, &subscription).await,
        (max, 0)
    );
    give_money_back(&kit, &stuck).await;
    assert_eq!(
        devices_offer(&kit, client_id, &subscription).await,
        (0, max)
    );
    buy_item(&kit, client_id, devices_item(&subscription, 1)).await;
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(included + 1)
    );
    assert_eq!(
        devices_offer(&kit, client_id, &subscription).await,
        (1, max - 1)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn каждая_докупка_даёт_ровно_оплаченное_число_устройств() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let client_id = client(&kit.services, 822).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let included = i64::from(tariff.devices.included);
    let first = stuck_purchase(&kit, client_id, devices_item(&subscription, 1)).await;
    let second = buy_item(&kit, client_id, devices_item(&subscription, 1)).await;
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    give_money_back(&kit, &first).await;
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(included + 1)
    );
    let late = stuck_purchase(&kit, client_id, devices_item(&subscription, 1)).await;
    kit.services
        .subscriptions()
        .apply_device_addon(second.id, subscription.id, 1)
        .await
        .unwrap();
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    for _ in 0..2 {
        kit.services.fulfillment().run(late.id).await.unwrap();
        assert_eq!(stored(&kit, &subscription).await.extra_devices, 2);
    }
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(included + 2)
    );
    kit.db.cleanup().await;
}

async fn sell_up_to(kit: &Kit, tariff: &Tariff, max: u32) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query("UPDATE tariffs SET extra_devices_max = $2 WHERE id = $1")
        .bind(tariff.id.0)
        .bind(i32::try_from(max).unwrap())
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn offered_removal(
    kit: &Kit,
    client_id: ClientId,
    subscription: &Subscription,
) -> Option<serde_json::Value> {
    let ctx = kit.services.module_context();
    let mut conn = kit.services.store().conn().await.unwrap();
    options::removal(
        &ctx,
        &mut conn,
        client_id,
        subscription.id,
        kit.services.now(),
    )
    .await
    .unwrap()
    .map(|shown| serde_json::to_value(shown).unwrap())
}

#[tokio::test]
async fn от_устройства_которое_продлевается_бесплатно_не_отказаться() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let (client_id, tariff, subscription) = with_extra(&kit, 823, 2).await;
    allow_removal(&kit, true).await;
    sell_up_to(&kit, &tariff, 1).await;
    assert_eq!(offered_removal(&kit, client_id, &subscription).await, None);
    let refused = remove(&kit, client_id, &subscription, 2).await.unwrap_err();
    assert_eq!(refused.code(), "options.device_free");
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 2);
    sell_up_to(&kit, &tariff, 2).await;
    let shown = offered_removal(&kit, client_id, &subscription)
        .await
        .unwrap();
    assert_eq!(shown["limit_after"], tariff.devices.included + 1);
    assert!(shown.get("held").is_none());
    remove(&kit, client_id, &subscription, 2).await.unwrap();
    assert_eq!(stored(&kit, &subscription).await.extra_devices, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn при_отказе_показан_лимит_который_держится_до_конца_старого_срока() {
    let Some(kit) = options_kit().await else {
        return;
    };
    let (client_id, tariff, subscription) = with_extra(&kit, 824, 1).await;
    allow_removal(&kit, true).await;
    let included = tariff.devices.included;
    let until = kit.services.now() + Days::days(10);
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO subscription_device_holds \
             (subscription_id, order_id, held_limit, held_until, limit_after) \
             SELECT $1, max(id), $2, $3, $4 FROM orders",
        )
        .bind(subscription.id.0)
        .bind(i32::try_from(included + 2).unwrap())
        .bind(until)
        .bind(i32::try_from(included + 1).unwrap())
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let shown = offered_removal(&kit, client_id, &subscription)
        .await
        .unwrap();
    assert_eq!(shown["limit_after"], included + 2, "{shown}");
    assert_eq!(shown["held"]["limit_later"], included, "{shown}");
    let left = remove(&kit, client_id, &subscription, 1).await.unwrap();
    assert_eq!(left.limit, included + 2);
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(i64::from(included + 2))
    );
    kit.services
        .subscriptions()
        .release_held_devices(until + Days::seconds(1))
        .await
        .unwrap();
    assert_eq!(
        remna_user(&kit, &subscription).await.hwid_device_limit,
        Some(i64::from(included))
    );
    kit.db.cleanup().await;
}
