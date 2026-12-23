use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{
    CartRequest, Channel, CheckoutRequest, CheckoutResult, ItemCheckoutRequest, ItemRequest,
    QuoteView,
};
use crate::clients::GrantRequest;
use crate::fulfillment::FulfillmentOutcome;
use chrono::Duration;
use sn_domain::access::ClientChannel;
use sn_domain::order::Order;
use sn_domain::payment::{Payment, providers};
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_domain::tariff::Tariff;
use sn_domain::traffic::TrafficPolicy;
use sn_modules::catalog::gifts::{self, GiftRequest, GiftsModule, ITEM_GIFT};
use sn_modules::catalog::promo::{self, PromoError};
use sn_modules::{GrantSpec, GrantTarget, SubscriptionGrant};
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use std::sync::Arc;

async fn admin(kit: &Kit) -> AdminId {
    kit.services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

async fn block(kit: &Kit, client: ClientId, tariff: &Tariff, reason: Option<&str>) -> BlocksView {
    let admin = admin(kit).await;
    kit.services
        .client_tariff_blocks()
        .put(
            client,
            &BlockInput {
                tariff_ids: vec![tariff.id],
                reason: reason.map(Into::into),
            },
            admin,
        )
        .await
        .unwrap()
}

async fn premium(kit: &Kit) -> Tariff {
    let category = category(&kit.services, "Премиум").await;
    tariff(
        &kit.services,
        category,
        "Премиум",
        TrafficPolicy::UNLIMITED,
        vec![squad(3)],
    )
    .await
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

async fn refused(kit: &Kit, client: ClientId, cart: &CartRequest) -> (String, String) {
    let quoted: ServiceResult<QuoteView> = kit.services.checkout().quote(client, cart).await;
    let quoted = quoted.unwrap_err();
    for provider in [providers::BALANCE, TEST_PAY] {
        let started = kit
            .services
            .checkout()
            .start(client, &request(cart.clone(), provider))
            .await
            .unwrap_err();
        assert_eq!(started.code(), quoted.code(), "{provider}");
        assert_eq!(started.to_string(), quoted.to_string(), "{provider}");
    }
    (quoted.code().to_string(), quoted.to_string())
}

async fn journal(kit: &Kit, client: ClientId, action: &str) -> Vec<serde_json::Value> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity(audit_entity::CLIENT, client.0, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|record| record.action == action)
        .map(|record| record.details)
        .collect()
}

async fn count(kit: &Kit, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

async fn invoice(kit: &Kit, client: ClientId, cart: CartRequest) -> Payment {
    let started = kit
        .services
        .checkout()
        .start(client, &request(cart, TEST_PAY))
        .await
        .unwrap();
    let CheckoutResult::Redirect { payment_id, .. } = started else {
        panic!("ожидалась ссылка на оплату: {started:?}");
    };
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments().by_public_id(payment_id).await.unwrap()
}

async fn pay(kit: &Kit, payment: &Payment) {
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("paid:{}", payment.id),
                payment: Some(PaymentRef::Payment(payment.id)),
                provider_txid: payment.provider_txid.clone(),
                status: ProviderStatus::Paid,
                amount: Some(payment.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
}

async fn deliver(kit: &Kit, order: &Order) -> Subscription {
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    let order = order_again(kit, order).await;
    subscription(&kit.services, &order).await
}

async fn order_again(kit: &Kit, order: &Order) -> Order {
    crate::checkout::testkit::order(&kit.services, order.id).await
}

#[tokio::test]
async fn запрет_ставит_админ_видно_кто_и_когда_и_его_можно_снять() {
    let Some(kit) = kit().await else { return };
    let alice = client(&kit.services, 8_101).await;
    let bob = client(&kit.services, 8_102).await;
    let standard = standard(&kit.services).await;
    let premium = premium(&kit).await;
    let blocks = kit.services.client_tariff_blocks();

    let empty = blocks.view(alice).await.unwrap();
    assert!(empty.blocks.is_empty());
    assert_eq!(empty.tariffs.len(), 2);

    let view = block(&kit, alice, &standard, Some("  Только для новых клиентов ")).await;
    assert_eq!(view.blocks.len(), 1);
    let found = &view.blocks[0];
    assert_eq!(found.tariff, "Стандарт");
    assert_eq!(found.reason.as_deref(), Some("Только для новых клиентов"));
    assert_eq!(found.admin.as_deref(), Some("owner@example.com"));
    assert!(found.subscriptions.is_empty());
    assert_eq!(found.invoices, 0);

    block(&kit, alice, &standard, Some("Только для новых клиентов")).await;
    let put = journal(&kit, alice, PUT).await;
    assert_eq!(put.len(), 1, "повтор ничего не меняет");
    assert_eq!(put[0]["tariff"], "Стандарт");
    assert_eq!(put[0]["reason"], "Только для новых клиентов");

    let (code, text) = refused(&kit, alice, &cart(&standard, 30, None)).await;
    assert_eq!(code, BLOCKED);
    assert!(
        text.contains("Причина: Только для новых клиентов"),
        "{text}"
    );
    assert_eq!(count(&kit, "SELECT count(*) FROM orders").await, 0);
    let checkout = kit.services.checkout();
    checkout
        .quote(alice, &cart(&premium, 30, None))
        .await
        .unwrap();
    checkout
        .quote(bob, &cart(&standard, 30, None))
        .await
        .unwrap();

    let shown = checkout
        .client_catalog(alice, ClientChannel::Cabinet)
        .await
        .unwrap();
    assert!(
        shown.iter().any(|offer| offer.tariff.id == standard.id),
        "тариф остаётся в списке"
    );

    let admin = admin(&kit).await;
    let view = blocks.remove(alice, standard.id, admin).await.unwrap();
    assert!(view.blocks.is_empty());
    assert_eq!(journal(&kit, alice, REMOVED).await.len(), 1);
    blocks.remove(alice, standard.id, admin).await.unwrap();
    assert_eq!(journal(&kit, alice, REMOVED).await.len(), 1);
    checkout
        .quote(alice, &cart(&standard, 30, None))
        .await
        .unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn неверный_запрет_не_сохраняется() {
    let Some(kit) = kit().await else { return };
    let client = client(&kit.services, 8_103).await;
    let standard = standard(&kit.services).await;
    let admin = admin(&kit).await;
    let long = "я".repeat(BLOCK_REASON_MAX + 1);
    for (ids, reason) in [
        (vec![], None),
        (vec![standard.id, TariffId(9_999)], None),
        (vec![standard.id], Some(long.as_str())),
        (vec![standard.id], Some("<b>нет</b>")),
    ] {
        let err = kit
            .services
            .client_tariff_blocks()
            .put(
                client,
                &BlockInput {
                    tariff_ids: ids,
                    reason: reason.map(Into::into),
                },
                admin,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), INVALID);
    }
    assert_eq!(
        count(&kit, "SELECT count(*) FROM client_tariff_blocks").await,
        0
    );
    let view = block(&kit, client, &standard, Some("   ")).await;
    assert_eq!(view.blocks[0].reason, None);
    let (_, text) = refused(&kit, client, &cart(&standard, 30, None)).await;
    assert!(text.contains("напишите в поддержку"), "{text}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn причину_на_английском_клиент_видит_в_английской_фразе() {
    let Some(kit) = kit().await else { return };
    let client = client(&kit.services, 8_104).await;
    let standard = standard(&kit.services).await;
    block(&kit, client, &standard, Some("New customers only")).await;
    let err = lang::scope(
        sn_domain::client::Locale::En,
        kit.services
            .checkout()
            .quote(client, &cart(&standard, 30, None)),
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("plan isn't available to you. Reason: New customers only"),
        "{err}"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_запрещённого_тарифа_не_списывает_и_закрывается_с_причиной() {
    let Some(kit) = kit().await else { return };
    let client = client(&kit.services, 8_105).await;
    let standard = standard(&kit.services).await;
    let held = provision(&kit, client, &standard, 30).await;
    let held = expire_in(
        &kit,
        &held,
        moment(Duration::hours(12)),
        SubscriptionStatus::Active,
    )
    .await;
    assert!(held.autorenew.enabled);
    let view = block(&kit, client, &standard, Some("Тариф закрыт")).await;
    assert_eq!(view.blocks[0].subscriptions.len(), 1);
    assert!(view.blocks[0].subscriptions[0].autorenew);
    assert_eq!(view.blocks[0].subscriptions[0].contract, None);
    let before = balance(&kit.services, client).await;
    let report = kit
        .services
        .autorenew()
        .run_due(kit.services.now())
        .await
        .unwrap();
    assert_eq!((report.due, report.charged, report.failed), (1, 0, 0));
    assert_eq!(balance(&kit.services, client).await, before);
    let reason: Option<String> = sqlx::query_scalar("SELECT details FROM autorenew_attempts")
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap();
    let reason = reason.unwrap();
    assert!(
        reason.contains("запрещён клиенту") && reason.contains("Тариф закрыт"),
        "{reason}"
    );
    let cabinet = kit
        .services
        .subscriptions()
        .list_for_client(client)
        .await
        .unwrap();
    assert!(
        cabinet[0]
            .tariff_blocked
            .as_deref()
            .is_some_and(|text| text.contains("Тариф закрыт"))
    );
    let (code, _) = refused(&kit, client, &cart(&standard, 30, Some(&held))).await;
    assert_eq!(code, BLOCKED);

    let ops = kit.services.subscriptions();
    ops.set_autorenew(held.id, false, None, Actor::Client(client))
        .await
        .unwrap();
    let err = ops
        .set_autorenew(held.id, true, None, Actor::Client(client))
        .await
        .unwrap_err();
    assert_eq!(err.code(), BLOCKED);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выставленный_раньше_счёт_оплачивается_и_выдаёт_подписку() {
    let Some(kit) = kit().await else { return };
    let client = client(&kit.services, 8_106).await;
    let standard = standard(&kit.services).await;
    let payment = invoice(&kit, client, cart(&standard, 30, None)).await;
    let view = block(&kit, client, &standard, None).await;
    assert_eq!(view.blocks[0].invoices, 1);
    pay(&kit, &payment).await;
    let order = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.orders().get(payment.order_id).await.unwrap()
    };
    let held = deliver(&kit, &order).await;
    assert_eq!(held.tariff_id, Some(standard.id));
    let view = kit
        .services
        .client_tariff_blocks()
        .view(client)
        .await
        .unwrap();
    assert_eq!(view.blocks[0].invoices, 0);
    assert_eq!(view.blocks[0].subscriptions[0].id, held.id);
    kit.db.cleanup().await;
}

fn gift_item(tariff: &Tariff) -> ItemCheckoutRequest {
    let period = tariff.periods.iter().find(|p| p.days == 30).unwrap();
    ItemCheckoutRequest {
        item: ItemRequest {
            module: sn_domain::module::ModuleId::Gifts,
            kind: ITEM_GIFT.into(),
            payload: GiftRequest {
                tariff_id: tariff.id,
                period_id: period.id,
            }
            .payload(),
            subscription_id: None,
            promo_code: None,
        },
        provider: providers::BALANCE.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    }
}

#[tokio::test]
async fn запрещённый_тариф_нельзя_купить_в_подарок_и_активировать() {
    let Some(kit) = kit_with(vec![Arc::new(GiftsModule)]).await else {
        return;
    };
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.modules()
            .set_enabled(sn_domain::module::ModuleId::Gifts.as_str(), true, None)
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    let giver = client(&kit.services, 8_107).await;
    let taker = client(&kit.services, 8_108).await;
    let standard = standard(&kit.services).await;
    credit(&kit.services, giver, 10_000).await;
    let bought = kit
        .services
        .checkout()
        .start_item(giver, &gift_item(&standard))
        .await
        .unwrap();
    let CheckoutResult::Completed { order_id, .. } = bought else {
        panic!("{bought:?}");
    };
    let order = order_by_public_id(&kit.services, order_id).await;
    let done = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    let ctx = kit.services.module_context();
    let code = gifts::mine(&ctx, giver).await.unwrap()[0].gift.code.clone();

    block(&kit, taker, &standard, Some("Тариф закрыт")).await;
    let err = gifts::redeem(&ctx, taker, &code, GrantTarget::Auto)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Тариф закрыт"), "{err}");
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM gifts WHERE redeemed_at IS NOT NULL"
        )
        .await,
        0,
        "подарок остаётся неиспользованным"
    );

    block(&kit, giver, &standard, None).await;
    let before = balance(&kit.services, giver).await;
    for err in [
        kit.services
            .checkout()
            .quote_item(giver, &gift_item(&standard).item)
            .await
            .unwrap_err(),
        kit.services
            .checkout()
            .start_item(giver, &gift_item(&standard))
            .await
            .unwrap_err(),
    ] {
        assert_eq!(err.code(), BLOCKED);
    }
    assert_eq!(balance(&kit.services, giver).await, before);

    let admin = admin(&kit).await;
    kit.services
        .client_tariff_blocks()
        .remove(taker, standard.id, admin)
        .await
        .unwrap();
    gifts::redeem(&ctx, taker, &code, GrantTarget::Auto)
        .await
        .unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn промокод_на_дни_не_выдаёт_запрещённый_тариф_и_не_тратится() {
    let Some(kit) = kit_with(vec![Arc::new(promo::PromoModule)]).await else {
        return;
    };
    let client = client(&kit.services, 8_109).await;
    let standard = standard(&kit.services).await;
    let ctx = kit.services.module_context();
    let new = serde_json::from_value(serde_json::json!({
        "code": "START7",
        "kind": "days",
        "days": 7,
        "first_tariff_id": standard.id,
    }))
    .unwrap();
    promo::create(&ctx, &new, None).await.unwrap();
    block(&kit, client, &standard, Some("Тариф закрыт")).await;
    let err = promo::activate_first(&ctx, client, "START7")
        .await
        .unwrap_err();
    let PromoError::Grant(refusal) = err else {
        panic!("{err:?}");
    };
    assert_eq!(refusal.code, crate::grants::TARIFF_BLOCKED);
    assert!(refusal.message.contains("Тариф закрыт"));
    assert_eq!(
        count(&kit, "SELECT count(*) FROM promo_redemptions").await,
        0
    );
    assert_eq!(count(&kit, "SELECT count(*) FROM orders").await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn админ_выдаёт_запрещённый_тариф_сам() {
    let Some(kit) = kit().await else { return };
    let client = client(&kit.services, 8_110).await;
    let standard = standard(&kit.services).await;
    block(&kit, client, &standard, None).await;
    let admin = admin(&kit).await;
    let period = standard.periods[0].id;
    kit.services
        .clients()
        .grant(
            client,
            &GrantRequest {
                custom_traffic: None,
                tariff_id: standard.id,
                period_id: Some(period),
                days: None,
                subscription_id: None,
                note: None,
            },
            Actor::Admin(admin),
        )
        .await
        .unwrap();
    assert_eq!(count(&kit, "SELECT count(*) FROM orders").await, 1);

    let refused = {
        let mut tx = kit.services.store().begin().await.unwrap();
        let result = kit
            .services
            .grants()
            .grant(
                &mut tx,
                &SubscriptionGrant {
                    client_id: client,
                    module: sn_domain::module::ModuleId::Gifts,
                    reference: "gift:test:1".into(),
                    label: "Подарок".into(),
                    spec: GrantSpec::Tariff {
                        tariff_id: standard.id,
                        period_id: period,
                        days: 30,
                    },
                    target: GrantTarget::Auto,
                },
            )
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        result.unwrap_err()
    };
    assert_eq!(refused.code, crate::grants::TARIFF_BLOCKED);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn запрет_переезжает_при_объединении_и_уходит_с_тарифом() {
    let Some(kit) = kit().await else { return };
    let empty = client(&kit.services, 8_111).await;
    let into = client(&kit.services, 8_112).await;
    let standard = standard(&kit.services).await;
    let premium = premium(&kit).await;
    block(&kit, empty, &standard, Some("Старая")).await;
    block(&kit, empty, &premium, None).await;
    block(&kit, into, &standard, Some("Своя")).await;
    let mut tx = kit.services.store().begin().await.unwrap();
    crate::telegram_link::close_empty(&mut tx, empty, into, Actor::System)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut found: Vec<(String, Option<String>)> = kit
        .services
        .client_tariff_blocks()
        .view(into)
        .await
        .unwrap()
        .blocks
        .into_iter()
        .map(|block| (block.tariff, block.reason))
        .collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            ("Премиум".to_string(), None),
            ("Стандарт".to_string(), Some("Своя".to_string())),
        ]
    );
    sqlx::query("DELETE FROM tariffs WHERE id = $1")
        .bind(premium.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    assert_eq!(
        count(&kit, "SELECT count(*) FROM client_tariff_blocks").await,
        1
    );
    kit.db.cleanup().await;
}
