use super::*;
use crate::checkout::{ItemCheckoutRequest, ItemRequest};
use crate::inbox::refunded_minor;
use sn_domain::module::ModuleId;
use sn_modules::GrantTarget;
use sn_modules::catalog::gifts::{
    self, CancelOrder, GiftError, GiftRejection, GiftRequest, GiftStatus, GiftsModule, ITEM_GIFT,
    ListFilter, MyGift, SettingsUpdate,
};
use sn_modules::catalog::referral::{self, ReferralModule};

const PRICE: i64 = 299;

async fn gift_kit(client_cancel: bool) -> Option<Kit> {
    let kit = kit_with(vec![Arc::new(GiftsModule), Arc::new(ReferralModule)]).await?;
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Gifts, true, None)
        .await
        .unwrap();
    if client_cancel {
        allow(&kit, Some(true)).await;
    }
    Some(kit)
}

async fn allow(kit: &Kit, client_cancel: Option<bool>) {
    let admin = admin(kit).await;
    gifts::save_settings(
        &kit.services.module_context(),
        &SettingsUpdate {
            tariffs: Vec::new(),
            code_days: 90,
            client_cancel,
            show_subscription_details: None,
            separate_redeem: None,
        },
        Some(admin),
    )
    .await
    .unwrap();
}

async fn bought(kit: &Kit, giver: ClientId, tariff: &Tariff, provider: &str) -> MyGift {
    let period = tariff.periods.iter().find(|p| p.days == 30).unwrap();
    let result = kit
        .services
        .checkout()
        .start_item(
            giver,
            &ItemCheckoutRequest {
                item: ItemRequest {
                    module: ModuleId::Gifts,
                    kind: ITEM_GIFT.into(),
                    payload: GiftRequest {
                        tariff_id: tariff.id,
                        period_id: period.id,
                    }
                    .payload(),
                    subscription_id: None,
                    promo_code: None,
                },
                provider: provider.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let order_id = match result {
        CheckoutResult::Completed { order_id, .. } => {
            order_by_public_id(&kit.services, order_id).await.id
        }
        CheckoutResult::Redirect { payment_id, .. } => {
            let payment = {
                let mut conn = kit.services.store().conn().await.unwrap();
                conn.payments().by_public_id(payment_id).await.unwrap()
            };
            kit.services
                .inbox()
                .apply_outcome(provider, &outcome(&payment, ProviderStatus::Paid))
                .await
                .unwrap();
            payment.order_id
        }
    };
    let done = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    mine(kit, giver)
        .await
        .into_iter()
        .find(|g| g.gift.order_id == order_id)
        .unwrap()
}

async fn with_balance(kit: &Kit, telegram_id: i64) -> (ClientId, Tariff, MyGift) {
    let giver = client(&kit.services, telegram_id).await;
    let tariff = standard(&kit.services).await;
    credit(&kit.services, giver, 1_000).await;
    let gift = bought(kit, giver, &tariff, providers::BALANCE).await;
    assert_eq!(balance(&kit.services, giver).await, 1_000 - PRICE);
    (giver, tariff, gift)
}

async fn mine(kit: &Kit, giver: ClientId) -> Vec<MyGift> {
    gifts::mine(&kit.services.module_context(), giver)
        .await
        .unwrap()
}

async fn one(kit: &Kit, giver: ClientId) -> MyGift {
    let mut all = mine(kit, giver).await;
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn usd(minor: i64) -> Amount {
    Amount::new(minor, PayCurrency::Usd)
}

async fn cancel(
    kit: &Kit,
    client_id: ClientId,
    code: &str,
    minor: i64,
) -> Result<gifts::GiftCanceled, GiftError> {
    gifts::cancel_own(&kit.services.module_context(), client_id, code, usd(minor)).await
}

async fn by_admin(
    kit: &Kit,
    gift: &MyGift,
    method: Option<RefundMethod>,
) -> Result<gifts::GiftCanceled, GiftError> {
    let admin = admin(kit).await;
    gifts::cancel_by_admin(
        &kit.services.module_context(),
        admin,
        gift.gift.id,
        &CancelOrder {
            method,
            ..CancelOrder::default()
        },
    )
    .await
}

fn refusal<T: std::fmt::Debug>(result: Result<T, GiftError>) -> GiftRejection {
    match result {
        Err(GiftError::Rejected(rejection)) => rejection,
        other => panic!("ожидался отказ: {other:?}"),
    }
}

async fn run(kit: &Kit, sql: &str, id: i64) {
    sqlx::query(sql)
        .bind(id)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
}

async fn count(kit: &Kit, sql: &str, id: i64) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

async fn payment_of(kit: &Kit, gift: &MyGift) -> Payment {
    let id: i64 = sqlx::query_scalar("SELECT id FROM payments WHERE order_id = $1")
        .bind(gift.gift.order_id.0)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap();
    payment(kit, PaymentId(id)).await
}

async fn returned(kit: &Kit, gift: &MyGift) -> i64 {
    let payment = payment_of(kit, gift).await;
    let mut tx = kit.services.store().begin().await.unwrap();
    refunded_minor(&mut tx, payment.id).await.unwrap()
}

#[tokio::test]
async fn выключенная_настройка_не_показывает_и_не_отменяет() {
    let Some(kit) = gift_kit(false).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 811).await;
    assert_eq!(gift.refund, None);
    let code = &gift.gift.code;
    assert_eq!(
        refusal(cancel(&kit, giver, code, PRICE).await),
        GiftRejection::NotCancelable
    );
    assert_eq!(one(&kit, giver).await.gift.status, GiftStatus::Active);
    assert_eq!(balance(&kit.services, giver).await, 1_000 - PRICE);
    allow(&kit, Some(true)).await;
    assert_eq!(one(&kit, giver).await.refund, Some(usd(PRICE)));
    allow(&kit, None).await;
    assert_eq!(one(&kit, giver).await.refund, Some(usd(PRICE)));
    allow(&kit, Some(false)).await;
    assert_eq!(one(&kit, giver).await.refund, None);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмена_возвращает_оплату_с_баланса_один_раз() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 812).await;
    let friend = client(&kit.services, 813).await;
    let code = &gift.gift.code;
    assert_eq!(gift.refund, Some(usd(PRICE)));
    assert_eq!(
        refusal(cancel(&kit, friend, code, PRICE).await),
        GiftRejection::NotFound
    );
    assert_eq!(
        refusal(cancel(&kit, giver, code, PRICE + 1).await),
        GiftRejection::AmountChanged
    );
    let done = cancel(&kit, giver, &code.to_lowercase(), PRICE)
        .await
        .unwrap();
    assert_eq!(done.amount, Some(usd(PRICE)));
    assert!(!done.pending);
    assert_eq!(balance(&kit.services, giver).await, 1_000);
    assert_eq!(
        refusal(cancel(&kit, giver, code, PRICE).await),
        GiftRejection::AlreadyCanceled
    );
    assert_eq!(balance(&kit.services, giver).await, 1_000);
    let after = one(&kit, giver).await;
    assert_eq!(after.gift.status, GiftStatus::Canceled);
    assert_eq!(after.refund, None);
    assert_eq!(
        order(&kit.services, gift.gift.order_id).await.status,
        sn_domain::order::OrderStatus::Refunded
    );
    let ctx = kit.services.module_context();
    assert!(
        gifts::redeem(&ctx, friend, code, GrantTarget::Auto)
            .await
            .is_err()
    );
    assert_eq!(refunded_events(&kit, giver).await, 1);
    let journal = count(
        &kit,
        "SELECT count(*) FROM audit_log WHERE action = 'gifts.canceled' \
         AND actor_kind = 'client' AND actor_id = $1 AND entity_id = $1",
        giver.0,
    )
    .await;
    assert_eq!(journal, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмена_и_активация_в_один_момент_дают_один_исход() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let giver = client(&kit.services, 821).await;
    let tariff = standard(&kit.services).await;
    credit(&kit.services, giver, 100_000).await;
    let ctx = kit.services.module_context();
    for round in 0..12_i64 {
        let friend = client(&kit.services, 8_300 + round).await;
        let gift = bought(&kit, giver, &tariff, providers::BALANCE).await;
        let before = balance(&kit.services, giver).await;
        let code = gift.gift.code.clone();
        let late = std::time::Duration::from_millis(u64::try_from(round).unwrap() * 2);
        let (canceled, redeemed) = tokio::join!(
            async {
                if round % 2 == 0 {
                    tokio::time::sleep(late).await;
                }
                cancel(&kit, giver, &code, PRICE).await
            },
            async {
                if round % 2 == 1 {
                    tokio::time::sleep(late).await;
                }
                gifts::redeem(&ctx, friend, &code, GrantTarget::Auto).await
            },
        );
        assert_ne!(
            canceled.is_ok(),
            redeemed.is_ok(),
            "{canceled:?} {redeemed:?}"
        );
        let back = balance(&kit.services, giver).await - before;
        let granted = count(
            &kit,
            "SELECT count(*) FROM orders WHERE client_id = $1",
            friend.0,
        )
        .await;
        if canceled.is_ok() {
            assert_eq!((back, granted), (PRICE, 0));
        } else {
            assert_eq!(refusal(canceled), GiftRejection::Redeemed);
            assert_eq!((back, granted), (0, 1));
        }
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn две_отмены_в_один_момент_возвращают_деньги_один_раз() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 831).await;
    let code = &gift.gift.code;
    let (first, second, third) = tokio::join!(
        cancel(&kit, giver, code, PRICE),
        cancel(&kit, giver, code, PRICE),
        by_admin(&kit, &gift, Some(RefundMethod::Balance)),
    );
    let done = [first.is_ok(), second.is_ok(), third.is_ok()];
    assert_eq!(done.iter().filter(|ok| **ok).count(), 1, "{done:?}");
    assert_eq!(balance(&kit.services, giver).await, 1_000);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмена_и_возврат_в_платежах_не_мешают_друг_другу() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let giver = client(&kit.services, 832).await;
    let tariff = standard(&kit.services).await;
    credit(&kit.services, giver, 100_000).await;
    let admin = admin(&kit).await;
    for _ in 0..8 {
        let gift = bought(&kit, giver, &tariff, providers::BALANCE).await;
        let payment = payment_of(&kit, &gift).await;
        let inbox = kit.services.inbox();
        let command = RefundCommand {
            method: RefundMethod::Balance,
            ..refund_command(None, RefundSubscriptionAction::Keep, None)
        };
        let (own, refund) = tokio::join!(
            cancel(&kit, giver, &gift.gift.code, PRICE),
            inbox.refund(payment.id, &command, admin),
        );
        assert_ne!(own.is_ok(), refund.is_ok(), "{own:?} {refund:?}");
        assert_eq!(balance(&kit.services, giver).await, 100_000);
        while kit.services.events().dispatch_pending(100).await.unwrap() > 0 {}
        assert!(
            mine(&kit, giver)
                .await
                .iter()
                .all(|g| g.gift.status == GiftStatus::Canceled)
        );
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn истёкший_код_отменяет_только_администратор() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 841).await;
    run(
        &kit,
        "UPDATE gifts SET expires_at = now() - interval '1 minute' WHERE id = $1",
        gift.gift.id,
    )
    .await;
    let expired = one(&kit, giver).await;
    assert_eq!(expired.gift.status, GiftStatus::Expired);
    assert_eq!(expired.refund, None);
    assert_eq!(
        refusal(cancel(&kit, giver, &gift.gift.code, PRICE).await),
        GiftRejection::Expired
    );
    assert_eq!(balance(&kit.services, giver).await, 1_000 - PRICE);
    let done = by_admin(&kit, &gift, Some(RefundMethod::Balance))
        .await
        .unwrap();
    assert_eq!(done.amount, Some(usd(PRICE)));
    assert_eq!(balance(&kit.services, giver).await, 1_000);
    assert_eq!(one(&kit, giver).await.gift.status, GiftStatus::Canceled);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_картой_возвращается_на_баланс() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let giver = client(&kit.services, 851).await;
    let tariff = standard(&kit.services).await;
    let gift = bought(&kit, giver, &tariff, TEST_PAY).await;
    assert_eq!(gift.refund, Some(usd(PRICE)));
    cancel(&kit, giver, &gift.gift.code, PRICE).await.unwrap();
    assert_eq!(balance(&kit.services, giver).await, PRICE);
    assert!(kit.pay.refunds.lock().unwrap().is_empty());
    assert_eq!(returned(&kit, &gift).await, PRICE);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплату_звёздами_клиент_не_отменяет() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let giver = client(&kit.services, 861).await;
    let tariff = standard(&kit.services).await;
    let gift = bought(&kit, giver, &tariff, TEST_PAY).await;
    run(
        &kit,
        "UPDATE payments SET provider = 'stars', currency = 'XTR', amount_minor = 150 WHERE order_id = $1",
        gift.gift.order_id.0,
    )
    .await;
    assert_eq!(one(&kit, giver).await.refund, None);
    for amount in [usd(PRICE), Amount::new(150, PayCurrency::Xtr)] {
        let ctx = kit.services.module_context();
        assert_eq!(
            refusal(gifts::cancel_own(&ctx, giver, &gift.gift.code, amount).await),
            GiftRejection::NotCancelable
        );
    }
    assert!(matches!(
        refusal(by_admin(&kit, &gift, Some(RefundMethod::Balance)).await),
        GiftRejection::Refund(refusal) if refusal.code == "refund.balance_currency"
    ));
    assert_eq!(one(&kit, giver).await.gift.status, GiftStatus::Active);
    assert_eq!(balance(&kit.services, giver).await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn возвращается_остаток_после_частичного_возврата() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 871).await;
    let admin = admin(&kit).await;
    let payment = payment_of(&kit, &gift).await;
    kit.services
        .inbox()
        .refund(
            payment.id,
            &RefundCommand {
                method: RefundMethod::Balance,
                ..refund_command(Some(99), RefundSubscriptionAction::Keep, None)
            },
            admin,
        )
        .await
        .unwrap();
    assert_eq!(one(&kit, giver).await.refund, Some(usd(200)));
    assert_eq!(
        refusal(cancel(&kit, giver, &gift.gift.code, PRICE).await),
        GiftRejection::AmountChanged
    );
    cancel(&kit, giver, &gift.gift.code, 200).await.unwrap();
    assert_eq!(balance(&kit.services, giver).await, 1_000);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn заблокированный_клиент_и_выключенный_баланс_не_дают_отмены() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 881).await;
    run(
        &kit,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        giver.0,
    )
    .await;
    assert_eq!(one(&kit, giver).await.refund, None);
    assert_eq!(
        refusal(cancel(&kit, giver, &gift.gift.code, PRICE).await),
        GiftRejection::NotCancelable
    );
    run(
        &kit,
        "UPDATE clients SET status = 'active' WHERE id = $1",
        giver.0,
    )
    .await;
    assert_eq!(one(&kit, giver).await.refund, Some(usd(PRICE)));
    switch_provider(&kit, providers::BALANCE, false).await;
    assert_eq!(one(&kit, giver).await.refund, None);
    assert_eq!(
        refusal(cancel(&kit, giver, &gift.gift.code, PRICE).await),
        GiftRejection::NotCancelable
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn возврат_через_кассу_гасит_код_сразу_или_после_подтверждения() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let giver = client(&kit.services, 891).await;
    let friend = client(&kit.services, 892).await;
    let tariff = standard(&kit.services).await;
    let quick = bought(&kit, giver, &tariff, TEST_PAY).await;
    let done = by_admin(&kit, &quick, Some(RefundMethod::Provider))
        .await
        .unwrap();
    assert_eq!((done.amount, done.pending), (Some(usd(PRICE)), false));
    assert_eq!(kit.pay.refunds.lock().unwrap().len(), 1);
    assert_eq!(balance(&kit.services, giver).await, 0);

    *kit.pay.refund_waits.lock().unwrap() = true;
    let slow = bought(&kit, giver, &tariff, TEST_PAY).await;
    let done = by_admin(&kit, &slow, Some(RefundMethod::Provider))
        .await
        .unwrap();
    assert!(done.pending);
    let shown = mine(&kit, giver).await;
    let waiting = shown.iter().find(|g| g.gift.id == slow.gift.id).unwrap();
    assert_eq!(waiting.gift.status, GiftStatus::Active);
    assert_eq!(waiting.refund, None);
    assert_eq!(
        refusal(cancel(&kit, giver, &slow.gift.code, PRICE).await),
        GiftRejection::CancelPending
    );
    assert_eq!(
        refusal(by_admin(&kit, &slow, Some(RefundMethod::Balance)).await),
        GiftRejection::CancelPending
    );
    let ctx = kit.services.module_context();
    assert_eq!(
        refusal(gifts::redeem(&ctx, friend, &slow.gift.code, GrantTarget::Auto).await),
        GiftRejection::RefundPending
    );
    let payment = payment_of(&kit, &slow).await;
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("refunded:{}", payment.id),
                ..outcome(&payment, ProviderStatus::Refunded)
            },
        )
        .await
        .unwrap();
    while kit.services.events().dispatch_pending(100).await.unwrap() > 0 {}
    assert!(
        mine(&kit, giver)
            .await
            .iter()
            .all(|g| g.gift.status == GiftStatus::Canceled)
    );
    assert_eq!(returned(&kit, &slow).await, PRICE);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn код_без_оплаты_администратор_отменяет_без_денег() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    let (giver, _, gift) = with_balance(&kit, 901).await;
    let ctx = kit.services.module_context();
    let list = gifts::admin_list(&ctx, ListFilter::All, None, Default::default())
        .await
        .unwrap();
    let paid = list.items[0].cancel.unwrap();
    assert_eq!(paid.payment_id, Some(payment_of(&kit, &gift).await.id));
    assert_eq!(
        refusal(by_admin(&kit, &gift, None).await),
        GiftRejection::AmountChanged
    );
    run(
        &kit,
        "UPDATE payments SET amount_minor = 0 WHERE order_id = $1",
        gift.gift.order_id.0,
    )
    .await;
    assert_eq!(one(&kit, giver).await.refund, None);
    assert_eq!(
        refusal(cancel(&kit, giver, &gift.gift.code, PRICE).await),
        GiftRejection::NotCancelable
    );
    let list = gifts::admin_list(&ctx, ListFilter::All, None, Default::default())
        .await
        .unwrap();
    assert_eq!(list.items[0].cancel.unwrap().payment_id, None);
    let done = by_admin(&kit, &gift, None).await.unwrap();
    assert_eq!((done.amount, done.pending), (None, false));
    assert_eq!(one(&kit, giver).await.gift.status, GiftStatus::Canceled);
    assert_eq!(balance(&kit.services, giver).await, 1_000 - PRICE);
    let friend = client(&kit.services, 902).await;
    assert_eq!(
        refusal(gifts::redeem(&ctx, friend, &gift.gift.code, GrantTarget::Auto).await),
        GiftRejection::Withdrawn
    );
    assert_eq!(
        refusal(by_admin(&kit, &gift, None).await),
        GiftRejection::AlreadyCanceled
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмена_снимает_начисление_пригласившему() {
    let Some(kit) = gift_kit(true).await else {
        return;
    };
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Referral, true, None)
        .await
        .unwrap();
    let ctx = kit.services.module_context();
    let inviter = client(&kit.services, 911).await;
    let giver = client(&kit.services, 912).await;
    let code = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, inviter).await.unwrap()
    };
    assert!(
        referral::link_by_start_param(&ctx, giver, &format!("ref_{code}"))
            .await
            .unwrap()
    );
    let tariff = standard(&kit.services).await;
    let gift = bought(&kit, giver, &tariff, TEST_PAY).await;
    while kit.services.events().dispatch_pending(100).await.unwrap() > 0 {}
    let credited = "SELECT COALESCE(sum(amount_minor - reversed_minor), 0)::bigint \
                    FROM referral_credits WHERE payment_id = $1";
    let payment = payment_of(&kit, &gift).await;
    assert!(count(&kit, credited, payment.id.0).await > 0);
    cancel(&kit, giver, &gift.gift.code, PRICE).await.unwrap();
    while kit.services.events().dispatch_pending(100).await.unwrap() > 0 {}
    assert_eq!(count(&kit, credited, payment.id.0).await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn номера_подписок_только_с_настройкой_а_дни_идут_в_выбранную() {
    let Some(kit) = gift_kit(false).await else {
        return;
    };
    crate::fulfillment::naming_tests::set_multi(&kit, true).await;
    let (_, tariff, gift) = with_balance(&kit, 931).await;
    let code = &gift.gift.code;
    let friend = client(&kit.services, 932).await;
    let first = provision(&kit, friend, &tariff, 30).await;
    let second = provision(&kit, friend, &tariff, 30).await;
    let ctx = kit.services.module_context();
    let numbers = |preview: &gifts::RedeemPreview| {
        preview
            .choices
            .iter()
            .map(|c| (c.subscription_id, c.number))
            .collect::<Vec<_>>()
    };
    let hidden = gifts::preview(&ctx, friend, code, GrantTarget::Auto)
        .await
        .unwrap();
    assert_eq!(numbers(&hidden), vec![(first.id, None), (second.id, None)]);
    assert!(
        !serde_json::to_string(&hidden)
            .unwrap()
            .contains("\"number\"")
    );
    let admin = admin(&kit).await;
    gifts::save_settings(
        &ctx,
        &SettingsUpdate {
            tariffs: Vec::new(),
            code_days: 90,
            client_cancel: None,
            show_subscription_details: Some(true),
            separate_redeem: None,
        },
        Some(admin),
    )
    .await
    .unwrap();
    let shown = gifts::preview(&ctx, friend, code, GrantTarget::Auto)
        .await
        .unwrap();
    assert_eq!(
        numbers(&shown),
        vec![(first.id, Some(1)), (second.id, Some(2))]
    );
    let redeemed = gifts::redeem(&ctx, friend, code, GrantTarget::Subscription(second.id))
        .await
        .unwrap();
    assert_eq!(redeemed.subscription_id, Some(second.id));
    let order_id = order_by_public_id(&kit.services, redeemed.order_id)
        .await
        .id;
    let done = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
    let mut conn = kit.services.store().conn().await.unwrap();
    let after = conn.subscriptions().by_client(friend).await.unwrap();
    drop(conn);
    let expire = |id| {
        after
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.mirror.expire_at)
    };
    assert_eq!(expire(first.id), first.mirror.expire_at);
    assert_eq!(
        expire(second.id),
        second
            .mirror
            .expire_at
            .map(|at| at + chrono::Duration::days(30))
    );
    assert_eq!(
        refusal(gifts::redeem(&ctx, friend, code, GrantTarget::Subscription(first.id)).await),
        GiftRejection::RedeemedByYou
    );
    kit.db.cleanup().await;
}
