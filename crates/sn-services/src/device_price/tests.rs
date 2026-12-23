use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{
    CartRequest, Channel, CheckoutRequest, CheckoutResult, ItemCheckoutRequest, ItemRequest,
    QuoteView,
};
use crate::client_discounts::DiscountInput;
use crate::fulfillment::FulfillmentOutcome;
use crate::subscriptions::{LimitsChange, SubscriptionView};
use chrono::Duration;
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_domain::order::Order;
use sn_domain::payment::providers;
use sn_domain::pricing::{QuoteLine, QuoteLineKind};
use sn_domain::subscription::SubscriptionStatus;
use sn_domain::tariff::Tariff;
use sn_domain::traffic::TrafficPolicy;
use sn_modules::ModuleConfig;
use sn_modules::catalog::options::{
    self, DevicesRequest, ITEM_DEVICES, OptionsModule, REMOVE_DEVICES,
};
use std::sync::Arc;
use uuid::Uuid;

async fn priced_kit() -> Option<Kit> {
    kit_with(vec![Arc::new(OptionsModule)]).await
}

async fn limits(
    kit: &Kit,
    held: &Subscription,
    devices: Option<u32>,
    price: Option<Option<i64>>,
) -> ServiceResult<SubscriptionView> {
    let change = LimitsChange {
        traffic_limit_bytes: None,
        extra_devices: None,
        devices,
        device_price: price,
    };
    kit.services
        .subscriptions()
        .change_limits(held.id, &change, Actor::System)
        .await
}

async fn held_with(kit: &Kit, client: ClientId, tariff: &Tariff, price: i64) -> Subscription {
    let held = provision(kit, client, tariff, 30).await;
    limits(kit, &held, Some(5), Some(Some(price)))
        .await
        .unwrap();
    again(kit, &held).await
}

async fn again(kit: &Kit, held: &Subscription) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(held.id).await.unwrap()
}

fn renewal(tariff: &Tariff, days: u32, held: &Subscription) -> CartRequest {
    CartRequest {
        extra_devices: held.extra_devices,
        ..cart(tariff, days, Some(held))
    }
}

async fn quote(kit: &Kit, client: ClientId, cart: &CartRequest) -> QuoteView {
    kit.services.checkout().quote(client, cart).await.unwrap()
}

async fn shown(kit: &Kit, client: ClientId) -> SubscriptionView {
    kit.services
        .subscriptions()
        .list_for_client(client)
        .await
        .unwrap()
        .remove(0)
}

async fn charged(kit: &Kit, client: ClientId) -> SubscriptionView {
    kit.services
        .subscriptions()
        .list_with_charges(client)
        .await
        .unwrap()
        .remove(0)
}

fn monthly(view: &SubscriptionView) -> Option<i64> {
    view.tariff
        .as_ref()?
        .devices
        .extra
        .as_ref()?
        .monthly
        .get(Currency::Usd)
        .map(|price| price.minor)
}

fn devices_lines(lines: &[QuoteLine]) -> i64 {
    lines
        .iter()
        .filter(|line| matches!(line.kind, QuoteLineKind::ExtraDevices { .. }))
        .map(|line| line.amount.minor)
        .sum()
}

async fn done(kit: &Kit, order: &Order) {
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn счёт_равен_цене_на_экранах_при_каждом_сроке() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_201).await;
    let tariff = standard(&kit.services).await;
    let held = held_with(&kit, client, &tariff, 50).await;
    assert_eq!(held.extra_devices, 2);
    assert_eq!(held.device_price, Some(Money::new(50, Currency::Usd)));

    let view = shown(&kit, client).await;
    assert_eq!(monthly(&view), Some(50));
    let own = view.own_devices.unwrap();
    assert!(own.applies);
    assert_eq!(own.price.minor, 50);
    assert_eq!(own.renewal, Some(Money::new(399, Currency::Usd)));

    for (days, devices, total) in [(30, 100, 399), (90, 300, 999)] {
        let quote = quote(&kit, client, &renewal(&tariff, days, &held)).await;
        assert_eq!(devices_lines(&quote.quote.lines), devices, "{days}");
        assert_eq!(quote.quote.total.minor, total, "{days}");
        assert_eq!(quote.quote.stars, None, "звёзды не предлагаются");
        assert!(
            quote
                .methods
                .iter()
                .all(|method| method.provider != providers::STARS),
        );
    }
    let before = balance(&kit.services, client).await;
    let order = buy_with_balance(&kit.services, client, renewal(&tariff, 30, &held)).await;
    assert_eq!(order.quote.total.minor, 399);
    assert_eq!(balance(&kit.services, client).await, before - 399);
    done(&kit, &order).await;
    let after = again(&kit, &held).await;
    assert_eq!(after.device_price, held.device_price);
    assert_eq!(after.extra_devices, 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_списывает_ровно_показанную_сумму() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_202).await;
    let tariff = standard(&kit.services).await;
    let held = held_with(&kit, client, &tariff, 50).await;
    let held = expire_in(
        &kit,
        &held,
        moment(Duration::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    let promised = shown(&kit, client)
        .await
        .own_devices
        .unwrap()
        .renewal
        .unwrap();
    let before = balance(&kit.services, client).await;
    let report = kit
        .services
        .autorenew()
        .run_due(kit.services.now())
        .await
        .unwrap();
    assert_eq!(report.charged, 1);
    assert_eq!(
        before - balance(&kit.services, client).await,
        promised.minor
    );
    assert_eq!(promised.minor, 399);
    assert_eq!(held.extra_devices, 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_своей_цены_всё_как_раньше() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_203).await;
    let tariff = standard(&kit.services).await;
    let held = provision(&kit, client, &tariff, 30).await;
    limits(&kit, &held, Some(5), None).await.unwrap();
    let held = again(&kit, &held).await;
    assert_eq!(held.device_price, None);
    let view = shown(&kit, client).await;
    assert!(view.own_devices.is_none());
    assert!(view.tariff_blocked.is_none());
    assert_eq!(monthly(&view), Some(99));
    let json = serde_json::to_value(&view).unwrap();
    for key in ["own_devices", "tariff_blocked"] {
        assert!(json.get(key).is_none(), "{key}");
    }
    assert!(json["subscription"].get("device_price").is_none());
    let quote = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quote.quote.total.minor, 299 + 198);
    assert!(quote.quote.stars.is_some());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn докупка_и_отказ_от_устройства_считаются_по_своей_цене() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_204).await;
    let tariff = standard(&kit.services).await;
    let held = provision(&kit, client, &tariff, 30).await;
    limits(&kit, &held, None, Some(Some(30))).await.unwrap();
    let held = expire_in(
        &kit,
        &held,
        moment(Duration::days(30) - Duration::hours(1)),
        SubscriptionStatus::Active,
    )
    .await;
    credit(&kit.services, client, 5_000).await;
    let offer = {
        let mut conn = kit.services.store().conn().await.unwrap();
        options::offer(
            &mut conn,
            client,
            held.id,
            Currency::Usd,
            kit.services.now(),
        )
        .await
        .unwrap()
    };
    assert_eq!(offer.monthly.minor, 30);
    assert_eq!(offer.monthly_stars, None);
    assert_eq!(offer.per_device.minor, 30);
    let item = ItemRequest {
        module: ModuleId::Options,
        kind: ITEM_DEVICES.into(),
        payload: DevicesRequest {
            subscription_id: held.id,
            count: 2,
        }
        .payload(),
        subscription_id: Some(held.id),
        promo_code: None,
    };
    let quoted = kit
        .services
        .checkout()
        .quote_item(client, &item)
        .await
        .unwrap();
    assert_eq!(quoted.quote.total.minor, 60);
    assert_eq!(quoted.quote.stars, None);
    let before = balance(&kit.services, client).await;
    let bought = kit
        .services
        .checkout()
        .start_item(
            client,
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
    let CheckoutResult::Completed { order_id, .. } = bought else {
        panic!("{bought:?}");
    };
    assert_eq!(before - balance(&kit.services, client).await, 60);
    done(&kit, &order_by_public_id(&kit.services, order_id).await).await;
    let held = again(&kit, &held).await;
    assert_eq!(held.extra_devices, 2);
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299 + 60);

    let ctx = kit.services.module_context();
    kit.services
        .modules()
        .set_config(
            kit.services.store(),
            ModuleId::Options,
            ModuleConfig::from_value(&serde_json::json!({ REMOVE_DEVICES: true })),
            None,
        )
        .await
        .unwrap();
    options::remove_device(&ctx, client, held.id, 2)
        .await
        .unwrap();
    let held = again(&kit, &held).await;
    assert_eq!(held.extra_devices, 1);
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299 + 30);
    assert_eq!(
        shown(&kit, client).await.own_devices.unwrap().renewal,
        Some(Money::new(329, Currency::Usd))
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn смена_тарифа_сбрасывает_свою_цену() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_205).await;
    let tariff = standard(&kit.services).await;
    let held = held_with(&kit, client, &tariff, 50).await;
    let other = {
        let mut conn = kit.services.store().conn().await.unwrap();
        let category = conn.tariffs().get(tariff.id).await.unwrap().category_id;
        drop(conn);
        crate::checkout::testkit::tariff(
            &kit.services,
            category,
            "Премиум",
            TrafficPolicy::UNLIMITED,
            vec![squad(3)],
        )
        .await
    };
    let quoted = quote(&kit, client, &renewal(&other, 30, &held)).await;
    assert_eq!(
        devices_lines(&quoted.quote.lines),
        198,
        "на другом тарифе действует его цена"
    );
    let order = buy_with_balance(&kit.services, client, renewal(&other, 30, &held)).await;
    done(&kit, &order).await;
    let after = again(&kit, &held).await;
    assert_eq!(after.tariff_id, Some(other.id));
    assert_eq!(after.device_price, None);
    assert!(shown(&kit, client).await.own_devices.is_none());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn личная_скидка_считается_поверх_своей_цены() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_206).await;
    let tariff = standard(&kit.services).await;
    let held = held_with(&kit, client, &tariff, 50).await;
    let admin = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0;
    kit.services
        .client_discounts()
        .grant(
            client,
            &DiscountInput {
                percent: 50,
                once: false,
                tariff_ids: Vec::new(),
                ends_at: None,
                reason: None,
                request_id: Uuid::new_v4(),
                notify: false,
            },
            admin,
        )
        .await
        .unwrap();
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    let total = quoted.quote.total.minor;
    assert!((199..=200).contains(&total), "{total}");
    assert_eq!(devices_lines(&quoted.quote.lines), 100);
    assert_eq!(
        shown(&kit, client).await.own_devices.unwrap().renewal,
        Some(quoted.quote.total)
    );
    let held = expire_in(
        &kit,
        &held,
        moment(Duration::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    let before = balance(&kit.services, client).await;
    kit.services
        .autorenew()
        .run_due(kit.services.now())
        .await
        .unwrap();
    assert_eq!(before - balance(&kit.services, client).await, total);
    assert!(held.device_price.is_some());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn ноль_бесплатно_а_пусто_возвращает_цену_тарифа() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_207).await;
    let tariff = standard(&kit.services).await;
    let held = held_with(&kit, client, &tariff, 0).await;
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299);
    let calls = kit.remna.calls_of("update_user").len();
    let view = limits(&kit, &held, None, Some(None)).await.unwrap();
    assert!(view.own_devices.is_none());
    assert_eq!(
        kit.remna.calls_of("update_user").len(),
        calls,
        "одна цена Remnawave не касается"
    );
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299 + 198);
    let journal = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.audit()
            .for_entity(audit_entity::SUBSCRIPTION, held.id.0, 20)
            .await
            .unwrap()
            .into_iter()
            .filter(|record| record.action == PRICE_CHANGED)
            .collect::<Vec<_>>()
    };
    assert_eq!(journal.len(), 2);
    assert_eq!(journal[0].details["after"], "как в тарифе");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn больше_устройств_чем_продаёт_тариф_остаются_платными_по_своей_цене() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_208).await;
    let tariff = standard(&kit.services).await;
    let held = provision(&kit, client, &tariff, 30).await;
    limits(&kit, &held, Some(9), None).await.unwrap();
    let manual = again(&kit, &held).await;
    assert_eq!((manual.extra_devices, manual.device_limit), (0, Some(9)));
    limits(&kit, &held, Some(9), Some(Some(50))).await.unwrap();
    let held = again(&kit, &held).await;
    assert_eq!((held.extra_devices, held.device_limit), (6, None));
    assert_eq!(
        remna_user(&kit, &held).await.hwid_device_limit,
        Some(9),
        "лимит у клиента тот же"
    );
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299 + 300);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn неверная_цена_не_сохраняется() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_209).await;
    let tariff = standard(&kit.services).await;
    let held = provision(&kit, client, &tariff, 30).await;
    for minor in [-1, MAX_DEVICE_PRICE_MINOR + 1] {
        let err = limits(&kit, &held, None, Some(Some(minor)))
            .await
            .unwrap_err();
        assert_eq!(err.code(), INVALID);
    }
    sqlx::query("UPDATE subscriptions SET kind = 'trial' WHERE id = $1")
        .bind(held.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let err = limits(&kit, &held, None, Some(Some(50))).await.unwrap_err();
    assert_eq!(err.code(), INVALID);
    assert_eq!(again(&kit, &held).await.device_price, None);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выставленный_раньше_счёт_остаётся_с_прежней_суммой() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_210).await;
    let tariff = standard(&kit.services).await;
    let held = held_with(&kit, client, &tariff, 50).await;
    let started = kit
        .services
        .checkout()
        .start(
            client,
            &CheckoutRequest {
                cart: renewal(&tariff, 30, &held),
                provider: TEST_PAY.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Redirect { payment_id, .. } = started else {
        panic!("{started:?}");
    };
    limits(&kit, &held, None, Some(Some(80))).await.unwrap();
    let payment = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments().by_public_id(payment_id).await.unwrap()
    };
    assert_eq!(payment.amount.minor, 399);
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299 + 160);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сумма_автопродления_включает_докупленные_устройства_без_своей_цены() {
    let Some(kit) = priced_kit().await else {
        return;
    };
    let client = client(&kit.services, 8_231).await;
    let tariff = standard(&kit.services).await;
    let held = provision(&kit, client, &tariff, 30).await;
    assert_eq!(
        charged(&kit, client).await.next_charge,
        Some(Money::new(299, Currency::Usd))
    );
    limits(&kit, &held, Some(5), None).await.unwrap();
    let held = again(&kit, &held).await;
    assert_eq!(held.device_price, None);
    let quoted = quote(&kit, client, &renewal(&tariff, 30, &held)).await;
    assert_eq!(quoted.quote.total.minor, 299 + 198);
    let view = charged(&kit, client).await;
    assert!(view.own_devices.is_none());
    assert_eq!(view.next_charge, Some(quoted.quote.total));
    assert_eq!(shown(&kit, client).await.next_charge, None);
    kit.services
        .subscriptions()
        .set_autorenew(held.id, false, None, crate::Actor::Client(client))
        .await
        .unwrap();
    assert_eq!(charged(&kit, client).await.next_charge, None);
    kit.db.cleanup().await;
}
