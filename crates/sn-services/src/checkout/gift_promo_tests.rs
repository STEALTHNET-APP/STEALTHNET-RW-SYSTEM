use super::testkit::*;
use super::*;
use crate::client_discounts::DiscountInput;
use crate::fulfillment::FulfillmentOutcome;
use crate::inbox::RefundCommand;
use crate::promotions::PromotionInput;
use sn_domain::client::{RegistrationSource, TelegramProfile};
use sn_domain::ids::AdminId;
use sn_domain::paging::PageRequest;
use sn_domain::payment::{RefundMethod, RefundSubscriptionAction};
use sn_domain::pricing::{personal_line, promotion_line};
use sn_modules::GrantTarget;
use sn_modules::catalog::gifts::{
    self, GiftError, GiftRejection, GiftRequest, GiftStatus, GiftsModule, ITEM_GIFT, MyGift,
};
use sn_modules::catalog::promo::{
    self, ListFilter, NewPromo, NewPromoValue, PromoModule, PromoScope,
};
use sn_modules::catalog::referral::friend_discount::{self, FriendDiscount, TermsChange};
use sn_modules::catalog::referral::{self, ReferralModule};
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};

const FULL: i64 = 299;

async fn gift_kit() -> Option<Kit> {
    let kit = kit_with(vec![
        Arc::new(PromoModule),
        Arc::new(GiftsModule),
        Arc::new(ReferralModule),
    ])
    .await?;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        for module in [ModuleId::Promo, ModuleId::Gifts] {
            conn.modules()
                .set_enabled(module.as_str(), true, None)
                .await
                .unwrap();
        }
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    Some(kit)
}

fn code(name: &str, percent: u8, scope: PromoScope) -> NewPromo {
    NewPromo {
        code: name.into(),
        value: NewPromoValue::Percent { percent },
        max_uses: None,
        per_client: 1,
        valid_from: None,
        valid_until: None,
        first_purchase_only: false,
        tariff_ids: Vec::new(),
        note: None,
        first_tariff_id: None,
        scope,
        others_only: false,
    }
}

async fn create(kit: &Kit, new: &NewPromo) {
    promo::create(&kit.services.module_context(), new, None)
        .await
        .unwrap();
}

fn item(tariff: &Tariff, code: Option<&str>) -> ItemRequest {
    let period = tariff.periods.iter().find(|p| p.days == 30).unwrap();
    ItemRequest {
        module: ModuleId::Gifts,
        kind: ITEM_GIFT.into(),
        payload: GiftRequest {
            tariff_id: tariff.id,
            period_id: period.id,
        }
        .payload(),
        subscription_id: None,
        promo_code: code.map(Into::into),
    }
}

fn order_gift(tariff: &Tariff, code: Option<&str>, provider: &str) -> ItemCheckoutRequest {
    ItemCheckoutRequest {
        item: item(tariff, code),
        provider: provider.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    }
}

fn own_with(tariff: &Tariff, code: &str) -> CartRequest {
    let mut cart = cart(tariff, 30, None);
    cart.promo_code = Some(code.into());
    cart
}

async fn quoted(
    kit: &Kit,
    client_id: ClientId,
    tariff: &Tariff,
    code: &str,
) -> ServiceResult<ItemQuoteView> {
    kit.services
        .checkout()
        .quote_item(client_id, &item(tariff, Some(code)))
        .await
}

async fn invoice(kit: &Kit, client_id: ClientId, tariff: &Tariff, code: &str) -> Payment {
    let started = kit
        .services
        .checkout()
        .start_item(client_id, &order_gift(tariff, Some(code), TEST_PAY))
        .await
        .unwrap();
    let CheckoutResult::Redirect { payment_id, .. } = started else {
        panic!("ожидалась ссылка на оплату: {started:?}");
    };
    payment(kit, payment_id).await
}

async fn from_balance(
    kit: &Kit,
    client_id: ClientId,
    tariff: &Tariff,
    code: Option<&str>,
) -> Order {
    let done = kit
        .services
        .checkout()
        .start_item(client_id, &order_gift(tariff, code, providers::BALANCE))
        .await
        .unwrap();
    let CheckoutResult::Completed { order_id, .. } = done else {
        panic!("оплата с баланса проходит сразу: {done:?}");
    };
    let order = order_by_public_id(&kit.services, order_id).await;
    issue(kit, order.id).await;
    order
}

async fn issue(kit: &Kit, order_id: OrderId) {
    let done = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(matches!(done, FulfillmentOutcome::Done { .. }), "{done:?}");
}

async fn payment(kit: &Kit, public_id: Uuid) -> Payment {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments().by_public_id(public_id).await.unwrap()
}

async fn payment_of(kit: &Kit, order_id: OrderId) -> Payment {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments().for_order(order_id).await.unwrap().remove(0)
}

async fn report(kit: &Kit, payment: &Payment, status: ProviderStatus) {
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("{status:?}:{}:{}", payment.id, Uuid::new_v4()),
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

async fn counts(kit: &Kit) -> (u32, u32) {
    let page = promo::list(
        &kit.services.module_context(),
        ListFilter::All,
        PageRequest::default(),
    )
    .await
    .unwrap();
    (page.items[0].used, page.items[0].reserved)
}

async fn mine(kit: &Kit, client_id: ClientId) -> Vec<MyGift> {
    gifts::mine(&kit.services.module_context(), client_id)
        .await
        .unwrap()
}

async fn admin(kit: &Kit) -> AdminId {
    kit.services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

async fn promote(kit: &Kit, percent: u8, tariff: &Tariff) {
    let admin = admin(kit).await;
    kit.services
        .promotions()
        .create(
            &PromotionInput {
                name: "Зимняя акция".into(),
                percent,
                tariff_ids: vec![tariff.id],
                starts_at: moment(-Duration::hours(1)),
                ends_at: moment(Duration::days(3)),
                enabled: true,
            },
            admin,
        )
        .await
        .unwrap();
}

fn refused_with(result: ServiceResult<ItemQuoteView>, wanted: &str) {
    match result {
        Err(ServiceError::Rejected { code, .. }) => assert_eq!(code, wanted),
        other => panic!("ожидался отказ {wanted}: {other:?}"),
    }
}

#[tokio::test]
async fn промокод_действует_только_там_где_разрешено() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("OWNONLY", 10, PromoScope::Own)).await;
    create(&kit, &code("GIFTONLY", 30, PromoScope::Gift)).await;
    create(&kit, &code("ANYWHERE", 20, PromoScope::All)).await;
    let client_id = client(&kit.services, 9_201).await;
    let tariff = standard(&kit.services).await;
    let checkout = kit.services.checkout();

    let gift = quoted(&kit, client_id, &tariff, "giftonly").await.unwrap();
    assert_eq!(gift.quote.subtotal.minor, FULL);
    assert_eq!(gift.quote.total.minor, 209);
    assert!(gift.quote.lines[0].label.starts_with("Подарок: «"));
    assert!(gift.promotion.is_none() && !gift.others_only);
    refused_with(
        quoted(&kit, client_id, &tariff, "OWNONLY").await,
        "promo.not_for_gifts",
    );
    refused_with(
        quoted(&kit, client_id, &tariff, "NOSUCH").await,
        "promo.not_found",
    );
    let any = quoted(&kit, client_id, &tariff, "ANYWHERE").await.unwrap();
    assert_eq!(any.quote.total.minor, 239);

    let own = checkout
        .quote(client_id, &own_with(&tariff, "OWNONLY"))
        .await;
    assert!(own.is_ok(), "{own:?}");
    let own = checkout
        .quote(client_id, &own_with(&tariff, "ANYWHERE"))
        .await;
    assert!(own.is_ok(), "{own:?}");
    let own = checkout
        .quote(client_id, &own_with(&tariff, "GIFTONLY"))
        .await
        .unwrap_err();
    assert!(own.to_string().contains("в подарок"), "{own}");

    let mut devices = item(&tariff, Some("ANYWHERE"));
    devices.module = ModuleId::Promo;
    assert!(checkout.quote_item(client_id, &devices).await.is_err());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn общий_лимит_кода_везде_считает_и_себя_и_подарок() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("ONEALL", 50, PromoScope::All)).await;
    let client_id = client(&kit.services, 9_211).await;
    credit(&kit.services, client_id, 1_000).await;
    let tariff = standard(&kit.services).await;
    from_balance(&kit, client_id, &tariff, Some("ONEALL")).await;
    assert_eq!(balance(&kit.services, client_id).await, 851);
    assert_eq!(counts(&kit).await, (1, 0));
    let again = kit
        .services
        .checkout()
        .quote(client_id, &own_with(&tariff, "ONEALL"))
        .await
        .unwrap_err();
    assert!(again.to_string().contains("уже использовали"), "{again}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn последнее_использование_достаётся_одному_подарку() {
    let Some(kit) = gift_kit().await else { return };
    let mut last = code("LASTGIFT", 50, PromoScope::Gift);
    last.max_uses = Some(1);
    create(&kit, &last).await;
    let tariff = standard(&kit.services).await;
    let first = client(&kit.services, 9_221).await;
    let second = client(&kit.services, 9_222).await;
    credit(&kit.services, first, 1_000).await;
    credit(&kit.services, second, 1_000).await;
    let checkout = kit.services.checkout();
    let request = order_gift(&tariff, Some("LASTGIFT"), providers::BALANCE);
    let (a, b) = tokio::join!(
        checkout.start_item(first, &request),
        checkout.start_item(second, &request),
    );
    assert_ne!(a.is_ok(), b.is_ok(), "{a:?} / {b:?}");
    assert_eq!(counts(&kit).await, (1, 0));
    let mut left = [
        balance(&kit.services, first).await,
        balance(&kit.services, second).await,
    ];
    left.sort_unstable();
    assert_eq!(left, [851, 1_000]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn второй_счёт_за_подарок_забирает_код_а_повторная_оплата_не_даёт_второй_подарок() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("MOVE", 50, PromoScope::Gift)).await;
    let client_id = client(&kit.services, 9_231).await;
    let tariff = standard(&kit.services).await;
    let first = invoice(&kit, client_id, &tariff, "MOVE").await;
    assert_eq!(first.amount, Amount::new(149, PayCurrency::Usd));
    assert_eq!(counts(&kit).await, (0, 1));
    let second = invoice(&kit, client_id, &tariff, "MOVE").await;
    assert_eq!(
        payment(&kit, first.public_id).await.status,
        PaymentStatus::Canceled
    );
    assert_eq!(counts(&kit).await, (0, 1));
    report(&kit, &second, ProviderStatus::Paid).await;
    report(&kit, &second, ProviderStatus::Paid).await;
    issue(&kit, second.order_id).await;
    let repeat = kit.services.fulfillment().run(second.order_id).await;
    assert!(repeat.is_ok(), "{repeat:?}");
    assert_eq!(mine(&kit, client_id).await.len(), 1);
    assert_eq!(counts(&kit).await, (1, 0));

    report(&kit, &first, ProviderStatus::Paid).await;
    issue(&kit, first.order_id).await;
    assert_eq!(
        mine(&kit, client_id).await.len(),
        2,
        "деньги за отменённый счёт пришли: подарок выдан по цене счёта"
    );
    let over: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'promo.over_limit'")
            .fetch_one(kit.services.store().pool())
            .await
            .unwrap();
    assert_eq!(over, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn неудачная_оплата_подарка_возвращает_код() {
    let Some(kit) = gift_kit().await else { return };
    let mut last = code("BACK", 50, PromoScope::Gift);
    last.max_uses = Some(1);
    create(&kit, &last).await;
    let tariff = standard(&kit.services).await;
    let first = client(&kit.services, 9_241).await;
    let second = client(&kit.services, 9_242).await;
    let held = invoice(&kit, first, &tariff, "BACK").await;
    assert!(quoted(&kit, second, &tariff, "BACK").await.is_err());
    report(&kit, &held, ProviderStatus::Failed).await;
    assert_eq!(counts(&kit).await, (0, 0));
    assert!(quoted(&kit, second, &tariff, "BACK").await.is_ok());
    assert!(mine(&kit, first).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn возврат_отдаёт_уплаченное_гасит_подарок_и_освобождает_код() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("REFUND", 50, PromoScope::Gift)).await;
    let client_id = client(&kit.services, 9_251).await;
    let friend = client(&kit.services, 9_252).await;
    credit(&kit.services, client_id, 1_000).await;
    let tariff = standard(&kit.services).await;
    let bought = from_balance(&kit, client_id, &tariff, Some("REFUND")).await;
    assert_eq!(balance(&kit.services, client_id).await, 851);
    let paid = payment_of(&kit, bought.id).await;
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
    let too_much = inbox.refund(paid.id, &refund(Some(FULL)), admin).await;
    assert!(too_much.is_err(), "больше уплаченного вернуть нельзя");
    inbox
        .refund(paid.id, &refund(Some(49)), admin)
        .await
        .unwrap();
    assert_eq!(counts(&kit).await, (1, 0), "часть вернули: код потрачен");
    inbox.refund(paid.id, &refund(None), admin).await.unwrap();
    assert_eq!(balance(&kit.services, client_id).await, 1_000);
    let refunded: Vec<DomainEvent> = events(&kit.services, client_id)
        .await
        .into_iter()
        .filter(|event| matches!(event, DomainEvent::PaymentRefunded { .. }))
        .collect();
    assert_eq!(refunded.len(), 2);
    for event in &refunded {
        kit.services
            .modules()
            .get(ModuleId::Promo)
            .on_event(&kit.services.module_context(), event)
            .await
            .unwrap();
    }
    assert_eq!(counts(&kit).await, (0, 0), "код снова свободен");
    let gift = mine(&kit, client_id).await.remove(0);
    let redeemed = gifts::redeem(
        &kit.services.module_context(),
        friend,
        &gift.gift.code,
        GrantTarget::Auto,
    )
    .await;
    assert!(redeemed.is_err(), "{redeemed:?}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn скидки_на_подарок_не_складываются() {
    let Some(kit) = gift_kit().await else { return };
    let mut strong = code("STRONG", 50, PromoScope::Gift);
    strong.others_only = true;
    create(&kit, &strong).await;
    let mut weak = code("WEAK", 10, PromoScope::Gift);
    weak.others_only = true;
    create(&kit, &weak).await;
    let client_id = client(&kit.services, 9_261).await;
    credit(&kit.services, client_id, 1_000).await;
    let tariff = standard(&kit.services).await;
    let owner = admin(&kit).await;
    kit.services
        .client_discounts()
        .grant(
            client_id,
            &DiscountInput {
                percent: 70,
                once: false,
                tariff_ids: Vec::new(),
                ends_at: None,
                reason: None,
                request_id: Uuid::new_v4(),
                notify: false,
            },
            owner,
        )
        .await
        .unwrap();
    promote(&kit, 25, &tariff).await;

    let plain = kit
        .services
        .checkout()
        .quote_item(client_id, &item(&tariff, None))
        .await
        .unwrap();
    assert_eq!(plain.quote.total.minor, 224, "без кода действует акция");

    let beaten = quoted(&kit, client_id, &tariff, "WEAK").await.unwrap();
    assert_eq!(beaten.quote.total.minor, 224);
    assert!(promotion_line(&beaten.quote).is_some());
    assert!(promo::promo_in_quote(&beaten.quote).is_none());
    assert!(!beaten.others_only, "код не сработал: запрета нет");
    let note = beaten.promotion.unwrap();
    assert!(note.applied && note.code_skipped && !note.personal);

    let won = quoted(&kit, client_id, &tariff, "STRONG").await.unwrap();
    assert_eq!(won.quote.total.minor, 149);
    assert!(promotion_line(&won.quote).is_none());
    assert!(personal_line(&won.quote).is_none());
    assert_eq!(won.quote.lines.len(), 2);
    assert!(won.others_only);
    let note = won.promotion.unwrap();
    assert!(!note.applied && !note.code_skipped);

    from_balance(&kit, client_id, &tariff, Some("WEAK")).await;
    assert_eq!(balance(&kit.services, client_id).await, 776);
    let page = promo::list(
        &kit.services.module_context(),
        ListFilter::All,
        PageRequest::default(),
    )
    .await
    .unwrap();
    assert!(
        page.items.iter().all(|p| (p.used, p.reserved) == (0, 0)),
        "проигравший код не потрачен"
    );
    assert!(!mine(&kit, client_id).await[0].gift.others_only);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn подарок_с_запретом_активирует_только_другой() {
    let Some(kit) = gift_kit().await else { return };
    let mut friends = code("FRIENDS", 50, PromoScope::Gift);
    friends.others_only = true;
    create(&kit, &friends).await;
    let giver = client(&kit.services, 9_271).await;
    let friend = client(&kit.services, 9_272).await;
    credit(&kit.services, giver, 1_000).await;
    let tariff = standard(&kit.services).await;
    from_balance(&kit, giver, &tariff, Some("FRIENDS")).await;
    from_balance(&kit, giver, &tariff, None).await;
    let all = mine(&kit, giver).await;
    let limited = all.iter().find(|g| g.gift.others_only).unwrap();
    let free = all.iter().find(|g| !g.gift.others_only).unwrap();
    let ctx = kit.services.module_context();
    let code = &limited.gift.code;
    for refused in [
        gifts::preview(&ctx, giver, code, GrantTarget::Auto)
            .await
            .map(drop),
        gifts::redeem(&ctx, giver, code, GrantTarget::Auto)
            .await
            .map(drop),
    ] {
        assert!(
            matches!(refused, Err(GiftError::Rejected(GiftRejection::OthersOnly))),
            "{refused:?}"
        );
    }
    gifts::preview(&ctx, friend, code, GrantTarget::Auto)
        .await
        .unwrap();
    gifts::redeem(&ctx, friend, code, GrantTarget::Auto)
        .await
        .unwrap();
    gifts::redeem(&ctx, giver, &free.gift.code, GrantTarget::Auto)
        .await
        .unwrap();
    let after = mine(&kit, giver).await;
    assert!(after.iter().all(|g| g.gift.status == GiftStatus::Redeemed));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn подарок_за_ноль_выдаётся_один_раз() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("FREEGIFT", 100, PromoScope::Gift)).await;
    let client_id = client(&kit.services, 9_281).await;
    let tariff = standard(&kit.services).await;
    let checkout = kit.services.checkout();
    let request = order_gift(&tariff, Some("FREEGIFT"), TEST_PAY);
    let (a, b) = tokio::join!(
        checkout.start_item(client_id, &request),
        checkout.start_item(client_id, &request),
    );
    let done: Vec<Uuid> = [&a, &b]
        .into_iter()
        .filter_map(|r| match r {
            Ok(CheckoutResult::Completed { order_id, .. }) => Some(*order_id),
            _ => None,
        })
        .collect();
    assert_eq!(done.len(), 1, "{a:?} / {b:?}");
    let order = order_by_public_id(&kit.services, done[0]).await;
    issue(&kit, order.id).await;
    assert_eq!(mine(&kit, client_id).await.len(), 1);
    assert_eq!(counts(&kit).await, (1, 0));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn первая_покупка_у_подарка_учитывает_и_подарки() {
    let Some(kit) = gift_kit().await else { return };
    let mut first = code("NEWBIE", 50, PromoScope::All);
    first.first_purchase_only = true;
    first.per_client = 5;
    create(&kit, &first).await;
    let client_id = client(&kit.services, 9_291).await;
    credit(&kit.services, client_id, 1_000).await;
    let tariff = standard(&kit.services).await;
    assert!(quoted(&kit, client_id, &tariff, "NEWBIE").await.is_ok());
    from_balance(&kit, client_id, &tariff, None).await;
    assert!(quoted(&kit, client_id, &tariff, "NEWBIE").await.is_err());
    let own = kit
        .services
        .checkout()
        .quote(client_id, &own_with(&tariff, "NEWBIE"))
        .await;
    assert!(own.is_ok(), "своя первая подписка ещё не куплена: {own:?}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn код_для_другого_тарифа_не_подходит_к_подарку() {
    let Some(kit) = gift_kit().await else { return };
    let tariff = standard(&kit.services).await;
    let mut other = code("OTHER", 50, PromoScope::Gift);
    other.tariff_ids = vec![tariff.id];
    create(&kit, &other).await;
    let category_id = category(&kit.services, "Премиум").await;
    let premium = super::testkit::tariff(
        &kit.services,
        category_id,
        "Премиум",
        sn_domain::traffic::TrafficPolicy::UNLIMITED,
        vec![squad(3)],
    )
    .await;
    let client_id = client(&kit.services, 9_301).await;
    assert!(quoted(&kit, client_id, &tariff, "OTHER").await.is_ok());
    assert!(quoted(&kit, client_id, &premium, "OTHER").await.is_err());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn платёж_показывает_промокод_и_скидку() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("SHOWN", 50, PromoScope::All)).await;
    let client_id = client(&kit.services, 9_311).await;
    credit(&kit.services, client_id, 1_000).await;
    let tariff = standard(&kit.services).await;
    let order = from_balance(&kit, client_id, &tariff, Some("SHOWN")).await;
    let brief = crate::clients::order_brief(&order, &Default::default());
    let promo = brief.promo.unwrap();
    assert_eq!(promo.code, "SHOWN");
    assert_eq!(promo.discount.minor, 150);
    assert_eq!(promo.full.minor, FULL);
    let plain = from_balance(&kit, client_id, &tariff, None).await;
    let brief = crate::clients::order_brief(&plain, &Default::default());
    assert!(brief.promo.is_none());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn скидка_приглашённого_не_складывается_с_промокодом_на_подарок_и_не_тратится() {
    let Some(kit) = gift_kit().await else { return };
    create(&kit, &code("PRESENT", 50, PromoScope::Gift)).await;
    let tariff = standard(&kit.services).await;
    let partner = client(&kit.services, 9_321).await;
    let owner = admin(&kit).await;
    friend_discount::set_terms(
        &kit.services.module_context(),
        partner,
        &TermsChange {
            percent: None,
            friend: Some(FriendDiscount {
                percent: 10,
                payments: Some(1),
                days: None,
                ends_at: None,
            }),
            apply_invited: false,
        },
        owner,
    )
    .await
    .unwrap();
    let invite = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, partner).await.unwrap()
    };
    let profile = TelegramProfile {
        id: 9_322,
        username: None,
        first_name: Some("Друг".into()),
        last_name: None,
        language_code: Some("ru".into()),
        is_premium: false,
    };
    let friend = kit
        .services
        .clients()
        .ensure_telegram(
            &profile,
            RegistrationSource::Bot,
            Some(&format!("ref_{invite}")),
        )
        .await
        .unwrap()
        .0
        .id;
    credit(&kit.services, friend, 1_000).await;
    let checkout = kit.services.checkout();
    let own = cart(&tariff, 30, None);
    let before = checkout.quote(friend, &own).await.unwrap();
    assert_eq!(before.quote.total.minor, 269);

    let plain = checkout
        .quote_item(friend, &item(&tariff, None))
        .await
        .unwrap();
    assert_eq!(plain.quote.total.minor, FULL);
    let coded = quoted(&kit, friend, &tariff, "PRESENT").await.unwrap();
    assert_eq!(coded.quote.total.minor, 149);
    assert!(personal_line(&coded.quote).is_none());

    from_balance(&kit, friend, &tariff, Some("PRESENT")).await;
    assert_eq!(balance(&kit.services, friend).await, 851);
    let after = checkout.quote(friend, &own).await.unwrap();
    assert_eq!(
        after.quote.total.minor, 269,
        "подарок не занимает скидку приглашённого"
    );
    kit.db.cleanup().await;
}
