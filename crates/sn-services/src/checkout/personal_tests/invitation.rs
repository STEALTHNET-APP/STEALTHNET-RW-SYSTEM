use super::*;
use crate::Actor;
use sn_domain::client::{RegistrationSource, TelegramProfile};
use sn_modules::catalog::antibot::AntibotModule;
use sn_modules::catalog::referral::friend_discount::{
    self, Applied, FriendDiscount, PercentChoice, TermsChange,
};
use sn_modules::catalog::referral::{self, ReferralModule};

async fn program() -> Option<Kit> {
    kit_with(vec![Arc::new(ReferralModule)]).await
}

fn ten(payments: Option<u32>) -> FriendDiscount {
    FriendDiscount {
        percent: 10,
        payments,
        days: None,
        ends_at: None,
    }
}

async fn set(
    kit: &Kit,
    partner: ClientId,
    friend: Option<FriendDiscount>,
    apply_invited: bool,
) -> Applied {
    let admin = admin(kit).await;
    friend_discount::set_terms(
        &kit.services.module_context(),
        partner,
        &TermsChange {
            percent: None,
            friend,
            apply_invited,
        },
        admin,
    )
    .await
    .unwrap()
    .1
}

async fn join(kit: &Kit, partner: ClientId, telegram_id: i64) -> ClientId {
    let code = {
        let mut conn = kit.services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, partner).await.unwrap()
    };
    let profile = TelegramProfile {
        id: telegram_id,
        username: None,
        first_name: Some("Друг".into()),
        last_name: None,
        language_code: Some("ru".into()),
        is_premium: false,
    };
    kit.services
        .clients()
        .ensure_telegram(
            &profile,
            RegistrationSource::Bot,
            Some(&format!("ref_{code}")),
        )
        .await
        .unwrap()
        .0
        .id
}

async fn all(kit: &Kit, client_id: ClientId) -> Vec<DiscountView> {
    kit.services
        .client_discounts()
        .view(client_id)
        .await
        .unwrap()
        .discounts
}

async fn earned(kit: &Kit, paid: &Payment) -> Vec<i64> {
    referral::accrue(
        &kit.services.module_context(),
        paid.id,
        paid.client_id,
        paid.amount,
        &paid.provider,
    )
    .await
    .unwrap();
    sqlx::query_scalar("SELECT amount_minor FROM referral_credits WHERE payment_id = $1")
        .bind(paid.id.0)
        .fetch_all(kit.services.store().pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn друг_видит_скидку_сразу_после_регистрации_а_партнёр_получает_с_оплаченного() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_401).await;
    let tariff = standard(&kit.services).await;
    let admin = admin(&kit).await;
    let (row, _) = friend_discount::set_terms(
        &kit.services.module_context(),
        partner,
        &TermsChange {
            percent: Some(PercentChoice { personal: Some(30) }),
            friend: Some(ten(Some(3))),
            apply_invited: false,
        },
        admin,
    )
    .await
    .unwrap();
    let row = row.expect("участник со своими условиями есть в списке");
    assert_eq!(row.friend.unwrap().terms, ten(Some(3)));
    let friend = join(&kit, partner, 7_402).await;
    let month = cart(&tariff, 30, None);
    let view = priced(&kit, friend, &month).await;
    assert_eq!(
        view.quote.total.minor, 269,
        "цена верна до обработки события о регистрации"
    );
    assert_eq!(
        view.promotion.expect("пометка в расчёте").name,
        "Скидка по приглашению"
    );
    let shown = all(&kit, friend).await.remove(0);
    assert_eq!((shown.percent, shown.payments), (10, Some(3)));
    let overview = referral::overview(&kit.services.module_context(), friend)
        .await
        .unwrap();
    let offer = overview.invitation.expect("друг видит скидку в кабинете");
    assert_eq!((offer.percent, offer.left), (10, Some(3)));
    let own = referral::overview(&kit.services.module_context(), partner)
        .await
        .unwrap();
    assert_eq!(own.friend_discount.unwrap().terms, ten(Some(3)));
    assert_eq!(total(&kit, partner, &month).await, 299);

    let bill = invoice(&kit, friend, &month).await;
    assert_eq!(bill.amount.minor, 269);
    report(&kit, &bill, ProviderStatus::Paid).await;
    assert_eq!(earned(&kit, &bill).await, [81], "30% от 2,69, а не от 2,99");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn первые_две_оплаты_со_скидкой_даже_при_одновременных_счетах() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_411).await;
    let tariff = standard(&kit.services).await;
    set(&kit, partner, Some(ten(Some(2))), false).await;
    let friend = join(&kit, partner, 7_412).await;
    let month = cart(&tariff, 30, None);
    assert_eq!(total(&kit, friend, &month).await, 269);
    let id = all(&kit, friend).await.remove(0).id;

    let first = invoice(&kit, friend, &month).await;
    let second = invoice(&kit, friend, &month).await;
    let third = invoice(&kit, friend, &month).await;
    assert_eq!(counts(&kit, friend, id).await, (0, 2));
    assert_eq!(
        payment(&kit, first.public_id).await.status,
        PaymentStatus::Canceled,
        "третий счёт забирает место самого старого"
    );
    assert_eq!(
        payment(&kit, second.public_id).await.status,
        PaymentStatus::Pending
    );
    tokio::join!(
        report(&kit, &second, ProviderStatus::Paid),
        report(&kit, &third, ProviderStatus::Paid),
        report(&kit, &second, ProviderStatus::Paid),
    );
    assert_eq!(counts(&kit, friend, id).await, (2, 0));
    assert_eq!(shown(&kit, friend, id).await.state, DiscountState::Used);
    assert_eq!(total(&kit, friend, &month).await, 299);
    assert!(
        journal(&kit, "order", third.order_id.0, AGAIN_AUDIT)
            .await
            .is_empty()
    );

    report(&kit, &first, ProviderStatus::Paid).await;
    assert_eq!(counts(&kit, friend, id).await, (3, 0));
    let again = journal(&kit, "order", first.order_id.0, AGAIN_AUDIT).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0]["limit"], 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn одновременные_покупки_с_баланса_не_тратят_скидку_сверх_числа() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_421).await;
    let tariff = standard(&kit.services).await;
    set(&kit, partner, Some(ten(Some(2))), false).await;
    let friend = join(&kit, partner, 7_422).await;
    credit(&kit.services, friend, 100_000).await;
    let month = cart(&tariff, 30, None);
    let buy = || async {
        kit.services
            .checkout()
            .start(
                friend,
                &request(month.clone(), sn_domain::payment::providers::BALANCE),
            )
            .await
            .is_ok()
    };
    let done = tokio::join!(buy(), buy(), buy(), buy(), buy());
    let bought = [done.0, done.1, done.2, done.3, done.4]
        .into_iter()
        .filter(|ok| *ok)
        .count();
    let cheap: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM payments WHERE client_id = $1 AND status = 'paid' AND amount_minor = 269",
    )
    .bind(friend.0)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap();
    assert!(bought >= 1);
    assert!(cheap <= 2, "со скидкой прошло {cheap}");
    let spent = 100_000 - balance(&kit.services, friend).await;
    let full = i64::try_from(bought).unwrap() - cheap;
    assert_eq!(spent, cheap * 269 + full * 299);
    while total(&kit, friend, &month).await == 269 {
        buy_with_balance(&kit.services, friend, month.clone()).await;
    }
    let discount = all(&kit, friend).await.remove(0);
    assert_eq!((discount.used, discount.held), (2, 0));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn полный_возврат_отдаёт_место_а_частичный_нет() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_431).await;
    let tariff = standard(&kit.services).await;
    set(&kit, partner, Some(ten(Some(2))), false).await;
    let friend = join(&kit, partner, 7_432).await;
    credit(&kit.services, friend, 10_000).await;
    let month = cart(&tariff, 30, None);
    let first = buy_with_balance(&kit.services, friend, month.clone()).await;
    buy_with_balance(&kit.services, friend, month.clone()).await;
    assert_eq!(total(&kit, friend, &month).await, 299);
    let paid = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments().for_order(first.id).await.unwrap().remove(0)
    };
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
    inbox
        .refund(paid.id, &refund(Some(100)), admin)
        .await
        .unwrap();
    assert_eq!(total(&kit, friend, &month).await, 299);
    inbox.refund(paid.id, &refund(None), admin).await.unwrap();
    assert_eq!(total(&kit, friend, &month).await, 269);
    buy_with_balance(&kit.services, friend, month.clone()).await;
    assert_eq!(total(&kit, friend, &month).await, 299);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn уже_приглашённые_меняются_только_по_отметке_и_с_учётом_покупок() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_441).await;
    let tariff = standard(&kit.services).await;
    let month = cart(&tariff, 30, None);
    let fresh = join(&kit, partner, 7_442).await;
    let bought = join(&kit, partner, 7_443).await;
    let done = join(&kit, partner, 7_444).await;
    for friend in [fresh, bought, done] {
        referral::link_by_start_param(&kit.services.module_context(), friend, &{
            let mut conn = kit.services.store().conn().await.unwrap();
            format!(
                "ref_{}",
                referral::ensure_code(&mut conn, partner).await.unwrap()
            )
        })
        .await
        .unwrap();
        credit(&kit.services, friend, 10_000).await;
    }
    buy_with_balance(&kit.services, bought, month.clone()).await;
    for _ in 0..2 {
        buy_with_balance(&kit.services, done, month.clone()).await;
    }

    assert_eq!(
        set(&kit, partner, Some(ten(Some(2))), false).await,
        Applied::default()
    );
    for friend in [fresh, bought, done] {
        assert_eq!(total(&kit, friend, &month).await, 299);
    }
    let applied = set(&kit, partner, Some(ten(Some(2))), true).await;
    assert_eq!(
        (applied.granted, applied.changed, applied.revoked),
        (2, 0, 0)
    );
    assert_eq!(all(&kit, fresh).await[0].payments, Some(2));
    let one = all(&kit, bought).await.remove(0);
    assert!(one.once, "одна покупка уже была, осталась одна");
    assert_eq!(total(&kit, done, &month).await, 299);

    let applied = set(
        &kit,
        partner,
        Some(FriendDiscount {
            percent: 20,
            payments: None,
            days: None,
            ends_at: None,
        }),
        true,
    )
    .await;
    assert_eq!(
        (applied.granted, applied.changed, applied.revoked),
        (1, 2, 0)
    );
    for friend in [fresh, bought, done] {
        assert_eq!(total(&kit, friend, &month).await, 239);
    }
    assert_eq!(set(&kit, partner, None, false).await, Applied::default());
    assert_eq!(total(&kit, fresh, &month).await, 239, "выданное осталось");
    assert_eq!(set(&kit, partner, None, true).await.revoked, 3);
    assert_eq!(total(&kit, fresh, &month).await, 299);
    let late = join(&kit, partner, 7_445).await;
    assert_eq!(total(&kit, late, &month).await, 299);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn срок_в_днях_считается_с_регистрации() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_451).await;
    let tariff = standard(&kit.services).await;
    let month = cart(&tariff, 30, None);
    let terms = FriendDiscount {
        days: Some(30),
        ..ten(None)
    };
    set(&kit, partner, Some(terms), false).await;
    let friend = join(&kit, partner, 7_452).await;
    assert_eq!(total(&kit, friend, &month).await, 269);
    let left = all(&kit, friend).await[0].ends_at.unwrap() - Utc::now();
    assert!((29..=30).contains(&left.num_days()), "{left}");
    sqlx::query("UPDATE clients SET created_at = now() - interval '31 days' WHERE id = $1")
        .bind(friend.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    set(&kit, partner, Some(terms), true).await;
    assert_eq!(total(&kit, friend, &month).await, 299);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn смена_пригласившего_снимает_прежнюю_скидку() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_461).await;
    let other = client(&kit.services, 7_462).await;
    let tariff = standard(&kit.services).await;
    let month = cart(&tariff, 30, None);
    set(&kit, partner, Some(ten(None)), false).await;
    set(
        &kit,
        other,
        Some(FriendDiscount {
            percent: 20,
            ..ten(None)
        }),
        false,
    )
    .await;
    let friend = join(&kit, partner, 7_463).await;
    assert_eq!(total(&kit, friend, &month).await, 269);
    sqlx::query("UPDATE domain_events SET dispatched_at = now()")
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let actor = Actor::Admin(admin(&kit).await);
    let links = kit.services.referral_links();
    links.set_referrer(friend, other, actor).await.unwrap();
    assert_eq!(total(&kit, friend, &month).await, 239);
    links
        .remove_referrer(friend, Some(other), actor)
        .await
        .unwrap();
    assert_eq!(total(&kit, friend, &month).await, 299);
    credit(&kit.services, friend, 1_000).await;
    buy_with_balance(&kit.services, friend, month.clone()).await;
    links.set_referrer(friend, partner, actor).await.unwrap();
    assert_eq!(
        total(&kit, friend, &month).await,
        299,
        "покупка уже была: скидка новым клиентам не выдаётся"
    );
    let revoked = journal(&kit, "client", friend.0, REVOKED).await;
    assert_eq!(revoked.len(), 2);
    assert!(revoked.iter().all(|record| record["invitation"] == true));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn скидка_не_складывается_и_не_выдаётся_дважды() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_471).await;
    let tariff = standard(&kit.services).await;
    let month = cart(&tariff, 30, None);
    set(&kit, partner, Some(ten(Some(3))), false).await;
    let friend = join(&kit, partner, 7_472).await;
    let views = tokio::join!(
        total(&kit, friend, &month),
        total(&kit, friend, &month),
        total(&kit, friend, &month),
    );
    assert_eq!(views, (269, 269, 269));
    assert_eq!(all(&kit, friend).await.len(), 1);
    let big = grant(&kit, friend, &gift(50, true)).await;
    let bill = invoice(&kit, friend, &month).await;
    assert_eq!(bill.amount.minor, 149);
    report(&kit, &bill, ProviderStatus::Paid).await;
    assert_eq!(counts(&kit, friend, big).await, (1, 0));
    let own = all(&kit, friend)
        .await
        .into_iter()
        .find(|discount| discount.id != big)
        .unwrap();
    assert_eq!((own.used, own.held), (0, 0), "меньшая не потратилась");
    assert_eq!(total(&kit, friend, &month).await, 269);
    let self_code = join(&kit, friend, 7_472).await;
    assert_eq!(self_code, friend);
    assert_eq!(
        all(&kit, friend).await.len(),
        2,
        "своя ссылка ничего не даёт"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_списывает_со_скидкой_пока_она_не_кончилась() {
    let Some(kit) = program().await else { return };
    let partner = client(&kit.services, 7_481).await;
    let tariff = standard(&kit.services).await;
    set(&kit, partner, Some(ten(Some(2))), false).await;
    let friend = join(&kit, partner, 7_482).await;
    let mut held = provision(&kit, friend, &tariff, 30).await;
    for (hours, price) in [(12, 269), (13, 299)] {
        held = expire_in(
            &kit,
            &held,
            moment(Duration::hours(hours)),
            SubscriptionStatus::Active,
        )
        .await;
        let before = balance(&kit.services, friend).await;
        assert_eq!(renew(&kit, kit.services.now()).await, (1, 0));
        assert_eq!(before - balance(&kit.services, friend).await, price);
        let last = renewal_orders(&kit, friend).await.pop().unwrap();
        kit.services.fulfillment().run(last.id).await.unwrap();
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn массовые_приглашения_остаются_без_скидки() {
    let Some(kit) = kit_with(vec![Arc::new(ReferralModule), Arc::new(AntibotModule)]).await else {
        return;
    };
    let partner = client(&kit.services, 7_491).await;
    for n in 0..25 {
        client(&kit.services, 10_000 + n).await;
    }
    sqlx::query("UPDATE client_identities SET created_at = now() - interval '100 days'")
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let tariff = standard(&kit.services).await;
    let month = cart(&tariff, 30, None);
    set(&kit, partner, Some(ten(None)), false).await;
    let mut last = partner;
    for n in 0..6 {
        last = join(&kit, partner, 8_000_000_000 + n * 50_000_000).await;
        total(&kit, last, &month).await;
    }
    assert_eq!(total(&kit, last, &month).await, 299);
    let record = journal(&kit, "client", last.0, REVOKED).await;
    assert_eq!(record.len(), 1);
    assert_eq!(record[0]["reason"], "Антибот не засчитал приглашение");
    set(&kit, partner, Some(ten(None)), true).await;
    assert_eq!(
        total(&kit, last, &month).await,
        299,
        "отметка не возвращает"
    );
    kit.db.cleanup().await;
}
