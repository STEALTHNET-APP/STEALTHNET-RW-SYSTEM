use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{CartRequest, Channel, CheckoutRequest, CheckoutResult, QuoteView};
use crate::client_tariff_blocks::{BLOCKED, BlockInput};
use crate::fulfillment::FulfillmentOutcome;
use sn_domain::client::Locale;
use sn_domain::ids::AdminId;
use sn_domain::plan::PlanKind;
use sn_domain::settings::{MultiSubscriptions, keys};
use sn_domain::subscription::AutoRenewState;
use sn_domain::tariff::{CurrencyPrices, DevicePolicy, TariffChannels};
use sn_domain::traffic::GIB;
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use sn_store::{NewPeriod, NewSubscription, NewTariff};
use uuid::Uuid;

async fn admin(kit: &Kit) -> AdminId {
    kit.services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

async fn mark_paid(kit: &Kit, payment: Uuid) {
    let found = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments().by_public_id(payment).await.unwrap()
    };
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("paid:{}", found.id),
                payment: Some(PaymentRef::Payment(found.id)),
                provider_txid: found.provider_txid.clone(),
                status: ProviderStatus::Paid,
                amount: Some(found.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
}

async fn rule(kit: &Kit, enabled: bool, scope: RenewalScope) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions::new(enabled, scope),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn plan(kit: &Kit, category_id: CategoryId, name: &str, gb: u64, days: &[u32]) -> Tariff {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id,
            name: name.into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: Some(ExtraDevices {
                    max: 2,
                    monthly: CurrencyPrices {
                        usd: Some(100),
                        rub: Some(10_000),
                    },
                    monthly_stars: None,
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy {
                limit_bytes: Some(gb * GIB),
                ..TrafficPolicy::UNLIMITED
            },
            squads: vec![squad(1)],
            external_squad: None,
            periods: days
                .iter()
                .zip(0..)
                .map(|(&days, sort)| NewPeriod {
                    id: None,
                    traffic_limit_bytes: None,
                    days,
                    prices: CurrencyPrices {
                        usd: Some(i64::from(days) * 10),
                        rub: Some(i64::from(days) * 1_000),
                    },
                    stars: None,
                    sort,
                    active: true,
                })
                .collect(),
        })
        .await
        .unwrap()
}

struct Shop {
    fast: CategoryId,
    month: Tariff,
    quarter: Tariff,
    large: Tariff,
    simple: Tariff,
}

async fn shop(kit: &Kit) -> Shop {
    let fast = category(&kit.services, "Быстрые").await;
    let plain = category(&kit.services, "Простые").await;
    Shop {
        fast,
        month: plan(kit, fast, "Сто на месяц", 100, &[30]).await,
        quarter: plan(kit, fast, "Сто на квартал", 100, &[90]).await,
        large: plan(kit, fast, "Двести", 200, &[30]).await,
        simple: plan(kit, plain, "Простой", 50, &[30]).await,
    }
}

async fn limit(kit: &Kit, category: CategoryId, limit: u32) {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .set_subscription_limit(category, Some(limit))
        .await
        .unwrap();
}

async fn bare(
    kit: &Kit,
    client_id: ClientId,
    tariff: Option<&Tariff>,
    kind: SubscriptionKind,
) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions()
        .create(&NewSubscription {
            client_id,
            tariff_id: tariff.map(|t| t.id),
            kind,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap()
}

async fn try_quote(
    kit: &Kit,
    client_id: ClientId,
    tariff: &Tariff,
    current: Option<&Subscription>,
) -> ServiceResult<QuoteView> {
    let cart = cart(tariff, tariff.periods[0].days, current);
    kit.services
        .checkout()
        .quote_in(client_id, &cart, Channel::Cabinet)
        .await
}

fn text(result: ServiceResult<QuoteView>) -> String {
    match result.unwrap_err() {
        ServiceError::Rejected {
            code: OTHER_TARIFF,
            message,
        } => message,
        other => panic!("{other:?}"),
    }
}

async fn listed(kit: &Kit, client_id: ClientId, channel: ClientChannel) -> Option<RenewalPlans> {
    let offers = kit
        .services
        .checkout()
        .catalog_in(Some(channel), Some(client_id))
        .await
        .unwrap();
    plans(&kit.services, client_id, &offers).await.unwrap()
}

fn ids(tariffs: &[&Tariff]) -> Vec<TariffId> {
    let mut ids: Vec<_> = tariffs.iter().map(|t| t.id).collect();
    ids.sort();
    ids
}

fn own_list(plans: &RenewalPlans, subscription: &Subscription) -> Option<Vec<TariffId>> {
    plans.subscriptions.get(&subscription.id).map(|tariffs| {
        let mut tariffs = tariffs.clone();
        tariffs.sort();
        tariffs
    })
}

#[tokio::test]
async fn правило_решает_по_каким_тарифам_продлить_подписку() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_101).await;
    rule(&kit, true, RenewalScope::Any).await;
    let held = provision(&kit, client_id, &shop.month, 30).await;
    let every = [&shop.month, &shop.quarter, &shop.large, &shop.simple];
    assert_eq!(listed(&kit, client_id, ClientChannel::Cabinet).await, None);
    for tariff in every {
        try_quote(&kit, client_id, tariff, Some(&held))
            .await
            .unwrap();
    }
    for (scope, allowed, refusal) in [
        (
            RenewalScope::Own,
            vec![&shop.month, &shop.quarter],
            "Эту подписку можно продлить только по её тарифу. Другой тариф можно оформить новой подпиской.",
        ),
        (
            RenewalScope::Category,
            vec![&shop.month, &shop.quarter, &shop.large],
            "Эту подписку можно продлить только по тарифам её категории. Другой тариф можно оформить новой подпиской.",
        ),
    ] {
        rule(&kit, true, scope).await;
        let plans = listed(&kit, client_id, ClientChannel::Cabinet)
            .await
            .unwrap();
        assert_eq!(own_list(&plans, &held), Some(ids(&allowed)), "{scope:?}");
        assert_eq!(plans.fresh.len(), every.len(), "{scope:?}");
        for tariff in every {
            let renewed = try_quote(&kit, client_id, tariff, Some(&held)).await;
            if allowed.iter().any(|t| t.id == tariff.id) {
                assert_eq!(renewed.unwrap().kind, PlanKind::Renewal);
            } else {
                assert_eq!(text(renewed), refusal, "{scope:?} {}", tariff.name);
            }
            let fresh = try_quote(&kit, client_id, tariff, None).await.unwrap();
            assert_eq!(fresh.kind, PlanKind::New);
        }
        let english = lang::scope(
            Locale::En,
            try_quote(&kit, client_id, &shop.simple, Some(&held)),
        );
        assert!(text(english.await).ends_with("You can get another plan as a new subscription."));
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn у_пробной_и_подписки_без_тарифа_выбор_прежний() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_102).await;
    rule(&kit, true, RenewalScope::Own).await;
    let trial = bare(&kit, client_id, None, SubscriptionKind::Trial).await;
    let foreign = bare(&kit, client_id, None, SubscriptionKind::Manual).await;
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert!(plans.subscriptions.is_empty());
    for subscription in [&trial, &foreign] {
        for tariff in [&shop.month, &shop.large, &shop.simple] {
            try_quote(&kit, client_id, tariff, Some(subscription))
                .await
                .unwrap();
        }
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_своего_тарифа_в_продаже_клиент_не_остаётся_без_оплаты() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_103).await;
    rule(&kit, true, RenewalScope::Own).await;
    let held = provision(&kit, client_id, &shop.large, 30).await;
    let rest = Some(ids(&[&shop.month, &shop.quarter]));

    let bot_only = TariffChannels {
        bot: true,
        cabinet: false,
        miniapp: false,
    };
    let everywhere = TariffChannels {
        bot: true,
        cabinet: true,
        miniapp: true,
    };
    let channels = async |tariff: &Tariff, channels| {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.tariffs()
            .set_channels(tariff.id, channels)
            .await
            .unwrap();
    };
    channels(&shop.large, bot_only).await;
    let site = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(own_list(&site, &held), rest);
    let bot = listed(&kit, client_id, ClientChannel::Bot).await.unwrap();
    assert_eq!(own_list(&bot, &held), Some(ids(&[&shop.large])));
    let refused = text(try_quote(&kit, client_id, &shop.simple, Some(&held)).await);
    assert!(refused.contains("по тарифам её категории"), "{refused}");
    channels(&shop.large, everywhere).await;

    let admin = admin(&kit).await;
    kit.services.set_remna(Some(kit.remna.clone()));
    kit.services
        .client_tariff_blocks()
        .put(
            client_id,
            &BlockInput {
                tariff_ids: vec![shop.large.id],
                reason: None,
            },
            admin,
        )
        .await
        .unwrap();
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(own_list(&plans, &held), rest);
    let blocked = try_quote(&kit, client_id, &shop.large, Some(&held)).await;
    assert_eq!(blocked.unwrap_err().code(), BLOCKED);
    kit.services
        .client_tariff_blocks()
        .remove(client_id, shop.large.id, admin)
        .await
        .unwrap();

    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE tariffs SET deleted_at = now(), on_sale = false WHERE id = $1")
            .bind(shop.large.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(own_list(&plans, &held), rest);
    try_quote(&kit, client_id, &shop.month, Some(&held))
        .await
        .unwrap();

    let other = provision(&kit, client_id, &shop.month, 30).await;
    limit(&kit, shop.fast, 1).await;
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(own_list(&plans, &held), None, "в категории нет места");
    assert_eq!(
        own_list(&plans, &other),
        Some(ids(&[&shop.month, &shop.quarter]))
    );
    try_quote(&kit, client_id, &shop.simple, Some(&held))
        .await
        .unwrap();

    let mut conn = kit.services.store().conn().await.unwrap();
    for tariff in [&shop.month, &shop.quarter] {
        conn.tariffs().set_on_sale(tariff.id, false).await.unwrap();
    }
    drop(conn);
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert!(plans.subscriptions.is_empty(), "в категории пусто");
    try_quote(&kit, client_id, &shop.simple, Some(&other))
        .await
        .unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn в_полной_категории_новая_подписка_подчиняется_правилу() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_104).await;
    rule(&kit, true, RenewalScope::Own).await;
    let first = provision(&kit, client_id, &shop.month, 30).await;
    limit(&kit, shop.fast, 1).await;

    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(plans.fresh, [shop.simple.id]);
    let offers = kit.services.checkout().catalog().await.unwrap();
    let mut shown: Vec<_> = plans
        .keep(None, offers)
        .iter()
        .map(|o| o.tariff.id)
        .collect();
    shown.sort();
    assert_eq!(shown, ids(&[&shop.month, &shop.quarter, &shop.simple]));
    let view = try_quote(&kit, client_id, &shop.month, None).await.unwrap();
    assert_eq!(view.current.map(|c| c.subscription_id), Some(first.id));
    let refused = "Эту подписку можно продлить только по её тарифу.";
    for target in [None, Some(&first)] {
        assert_eq!(
            text(try_quote(&kit, client_id, &shop.large, target).await),
            refused
        );
    }

    limit(&kit, shop.fast, 2).await;
    let second = provision(&kit, client_id, &shop.large, 30).await;
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(plans.fresh, [shop.simple.id]);
    assert!(plans.allows(second.id, shop.large.id));
    assert!(!plans.allows(first.id, shop.large.id));
    assert_eq!(
        text(try_quote(&kit, client_id, &shop.month, Some(&second)).await),
        refused
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn личная_цена_устройств_не_прячет_другие_сроки_тарифа() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_105).await;
    rule(&kit, true, RenewalScope::Own).await;
    let held = provision(&kit, client_id, &shop.month, 30).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE subscriptions SET device_price_minor = 5, device_price_currency = 'USD' WHERE id = $1",
        )
        .bind(held.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let plans = listed(&kit, client_id, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert_eq!(
        own_list(&plans, &held),
        Some(ids(&[&shop.month, &shop.quarter]))
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn счёт_выставленный_до_правила_выполняется() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_106).await;
    rule(&kit, true, RenewalScope::Any).await;
    let held = provision(&kit, client_id, &shop.month, 30).await;
    let request = CheckoutRequest {
        cart: CartRequest {
            extra_devices: 0,
            ..cart(&shop.large, 30, Some(&held))
        },
        provider: TEST_PAY.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    };
    let started = kit
        .services
        .checkout()
        .start(client_id, &request)
        .await
        .unwrap();
    let CheckoutResult::Redirect {
        order_id,
        payment_id,
        ..
    } = started
    else {
        panic!("{started:?}");
    };
    rule(&kit, true, RenewalScope::Own).await;
    let again = kit.services.checkout().start(client_id, &request).await;
    assert_eq!(again.unwrap_err().code(), OTHER_TARIFF);
    mark_paid(&kit, payment_id).await;
    let order = order_by_public_id(&kit.services, order_id).await;
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    let order = self::order(&kit.services, order.id).await;
    let renewed = subscription(&kit.services, &order).await;
    assert_eq!(renewed.id, held.id);
    assert_eq!(renewed.tariff_id, Some(shop.large.id));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn заказ_не_от_клиента_правилом_не_ограничен() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_107).await;
    rule(&kit, true, RenewalScope::Own).await;
    let held = provision(&kit, client_id, &shop.month, 30).await;
    let order = kit
        .services
        .checkout()
        .plan_order(client_id, &cart(&shop.simple, 30, Some(&held)))
        .await
        .unwrap();
    assert_eq!(order.subscription_id, Some(held.id));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn одна_подписка_у_клиента_правила_не_знает() {
    let Some(kit) = kit().await else { return };
    let shop = shop(&kit).await;
    let client_id = client(&kit.services, 8_108).await;
    rule(&kit, false, RenewalScope::Own).await;
    provision(&kit, client_id, &shop.month, 30).await;
    assert!(kit.services.settings().renewal_rule().is_any());
    assert_eq!(listed(&kit, client_id, ClientChannel::Cabinet).await, None);
    for tariff in [&shop.large, &shop.simple] {
        try_quote(&kit, client_id, tariff, None).await.unwrap();
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn запрос_без_правила_его_не_сбрасывает_а_журнал_называет_словами() {
    let Some(kit) = kit().await else { return };
    let admin = admin(&kit).await;
    let ops = kit.services.settings_ops();
    let save = async |body: serde_json::Value| {
        let value: MultiSubscriptions = serde_json::from_value(body).unwrap();
        let saved = ops.update_multi_subscriptions(&value, admin).await.unwrap();
        serde_json::to_value(saved).unwrap()
    };
    let old = serde_json::json!({ "enabled": true });
    assert_eq!(save(old.clone()).await, old);
    let chosen = serde_json::json!({ "enabled": true, "renewal": "own" });
    assert_eq!(save(chosen.clone()).await, chosen);
    assert_eq!(save(old.clone()).await, chosen);
    assert_eq!(
        save(serde_json::json!({ "enabled": false })).await,
        serde_json::json!({ "enabled": false, "renewal": "own" })
    );
    assert!(kit.services.settings().renewal_rule().is_any());
    assert_eq!(
        save(serde_json::json!({ "enabled": true, "renewal": "any" })).await,
        old
    );
    let details: Vec<serde_json::Value> = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action = 'settings.multi_subscriptions' ORDER BY id",
        )
        .fetch_all(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(
        details,
        [
            old.clone(),
            serde_json::json!({ "enabled": true, "renewal_scope_before": "any", "renewal_scope": "own" }),
            old,
            serde_json::json!({ "enabled": false }),
            serde_json::json!({ "enabled": true, "renewal_scope_before": "own", "renewal_scope": "any" }),
        ]
    );
    kit.db.cleanup().await;
}
