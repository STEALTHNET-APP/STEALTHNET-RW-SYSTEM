use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use chrono::{DateTime, Duration, SubsecRound, Utc};
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::ids::{ClientId, OrderId, TariffId};
use sn_domain::order::{OrderChannel, OrderStatus};

fn draft(percent: u8, once: bool) -> ClientDiscountDraft {
    ClientDiscountDraft {
        percent,
        once,
        payments: None,
        tariff_ids: Vec::new(),
        ends_at: None,
        reason: None,
    }
}

async fn add(db: &mut impl Db, client: ClientId, draft: &ClientDiscountDraft) -> i64 {
    db.client_discounts()
        .create(&NewClientDiscount {
            client_id: client,
            draft,
            source: DiscountSource::Admin,
            invited_by: None,
            request_id: None,
            created_by: None,
        })
        .await
        .unwrap()
        .discount
        .id
}

async fn usable(db: &mut impl Db, client: ClientId, now: DateTime<Utc>) -> Vec<i64> {
    db.client_discounts()
        .usable(client, now)
        .await
        .unwrap()
        .into_iter()
        .map(|discount| discount.id)
        .collect()
}

async fn held(db: &mut impl Db, id: i64, order: OrderId, until: Option<DateTime<Utc>>) {
    assert!(
        db.client_discounts()
            .add_use(id, order, DiscountUseStatus::Reserved, until)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn личная_скидка_хранится_и_отзывается() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let alice = client(&mut conn, &Person::NOBODY).await;
    let bob = client(&mut conn, &Person::NOBODY).await;
    let now = Utc::now().trunc_subsecs(6);
    let full = ClientDiscountDraft {
        percent: 35,
        once: true,
        payments: None,
        tariff_ids: vec![TariffId(7), TariffId(3)],
        ends_at: Some(now + Duration::days(3)),
        reason: Some("давно с нами".into()),
    };
    let created = conn
        .client_discounts()
        .create(&NewClientDiscount {
            client_id: alice,
            draft: &full,
            source: DiscountSource::Auto,
            invited_by: None,
            request_id: Some("auto:1"),
            created_by: None,
        })
        .await
        .unwrap();
    assert_eq!(created.client_id, alice);
    assert_eq!(created.discount.percent, 35);
    assert!(created.discount.once);
    assert_eq!(created.discount.tariff_ids, full.tariff_ids);
    assert_eq!(created.discount.ends_at, full.ends_at);
    assert_eq!(created.source, DiscountSource::Auto);
    assert_eq!(created.reason.as_deref(), Some("давно с нами"));
    let id = created.discount.id;
    let mut repo = conn.client_discounts();
    assert_eq!(repo.find(id).await.unwrap().as_ref(), Some(&created));
    assert_eq!(
        repo.by_request("auto:1").await.unwrap().as_ref(),
        Some(&created)
    );
    assert!(repo.by_request("auto:2").await.unwrap().is_none());
    let twice = repo
        .create(&NewClientDiscount {
            client_id: alice,
            draft: &full,
            source: DiscountSource::Auto,
            invited_by: None,
            request_id: Some("auto:1"),
            created_by: None,
        })
        .await;
    assert!(twice.is_err_and(|error| error.is_conflict()));
    assert_eq!(usable(&mut conn, alice, now).await, [id]);
    assert!(usable(&mut conn, bob, now).await.is_empty());
    assert!(
        usable(&mut conn, alice, now + Duration::days(3))
            .await
            .is_empty(),
        "в миг окончания скидки уже нет"
    );
    let revoked = conn
        .client_discounts()
        .revoke(id, None)
        .await
        .unwrap()
        .unwrap();
    assert!(revoked.revoked_at.is_some());
    assert!(
        conn.client_discounts()
            .revoke(id, None)
            .await
            .unwrap()
            .is_none(),
        "второй отзыв ничего не меняет"
    );
    assert!(usable(&mut conn, alice, now).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn разовая_скидка_держится_счётом_и_тратится_оплатой() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let alice = client(&mut conn, &Person::NOBODY).await;
    let now = Utc::now();
    let soon = Some(now + Duration::hours(1));
    let once = add(&mut conn, alice, &draft(20, true)).await;
    let always = add(&mut conn, alice, &draft(10, false)).await;
    let first = order(&mut conn, alice, usd(100)).await;
    let second = order(&mut conn, alice, usd(100)).await;
    held(&mut conn, once, first, soon).await;
    held(&mut conn, always, second, soon).await;
    assert!(
        !conn
            .client_discounts()
            .add_use(once, first, DiscountUseStatus::Used, None)
            .await
            .unwrap(),
        "у заказа одна запись"
    );
    assert_eq!(
        usable(&mut conn, alice, now).await,
        [once, always],
        "неоплаченный счёт клиента не прячет скидку: новый счёт её заберёт"
    );
    assert_eq!(
        conn.client_discounts().usage(once, now, &[]).await.unwrap(),
        DiscountUsage { used: 0, held: 1 }
    );
    assert_eq!(
        conn.client_discounts()
            .usage(once, now, &[first])
            .await
            .unwrap(),
        DiscountUsage::default()
    );
    assert_eq!(
        conn.client_discounts()
            .unpaid_holds(once, now, second)
            .await
            .unwrap(),
        [first]
    );
    assert!(
        conn.client_discounts()
            .unpaid_holds(once, now, first)
            .await
            .unwrap()
            .is_empty()
    );
    let later = now + Duration::hours(2);
    assert_eq!(
        conn.client_discounts()
            .usage(once, later, &[])
            .await
            .unwrap(),
        DiscountUsage::default(),
        "срок брони вышел"
    );
    conn.orders()
        .transition(first, OrderStatus::Paid)
        .await
        .unwrap();
    assert!(
        conn.client_discounts()
            .move_use(
                first,
                &[DiscountUseStatus::Reserved],
                DiscountUseStatus::Used
            )
            .await
            .unwrap()
    );
    conn.orders()
        .transition(second, OrderStatus::Paid)
        .await
        .unwrap();
    conn.client_discounts()
        .move_use(
            second,
            &[DiscountUseStatus::Reserved],
            DiscountUseStatus::Used,
        )
        .await
        .unwrap();
    assert_eq!(
        usable(&mut conn, alice, now).await,
        [always],
        "разовая потрачена, многоразовая осталась"
    );
    let list = conn.client_discounts().list(alice, now, 10).await.unwrap();
    let seen: Vec<(i64, u32, u32)> = list
        .iter()
        .map(|item| (item.record.discount.id, item.used, item.held))
        .collect();
    assert_eq!(seen, [(always, 1, 0), (once, 1, 0)], "живые сверху");
    assert!(list.iter().all(|item| item.last_used_at.is_some()));
    assert!(
        conn.client_discounts()
            .move_use(
                first,
                &[DiscountUseStatus::Reserved, DiscountUseStatus::Used],
                DiscountUseStatus::Released
            )
            .await
            .unwrap()
    );
    assert_eq!(
        usable(&mut conn, alice, now).await,
        [once, always],
        "после возврата денег разовая снова у клиента"
    );
    assert_eq!(
        conn.client_discounts()
            .use_of(first)
            .await
            .unwrap()
            .unwrap()
            .status,
        DiscountUseStatus::Released
    );
    db.cleanup().await;
}

#[tokio::test]
async fn списание_автопродления_занимает_разовую_скидку() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let alice = client(&mut conn, &Person::NOBODY).await;
    let now = Utc::now();
    let once = add(&mut conn, alice, &draft(20, true)).await;
    let charge = order(&mut conn, alice, usd(100)).await;
    conn.orders()
        .set_channel(charge, OrderChannel::Autorenew)
        .await
        .unwrap();
    held(&mut conn, once, charge, Some(now + Duration::hours(1))).await;
    assert!(
        usable(&mut conn, alice, now).await.is_empty(),
        "пока касса отвечает, скидка занята"
    );
    let other = order(&mut conn, alice, usd(100)).await;
    assert!(
        conn.client_discounts()
            .unpaid_holds(once, now, other)
            .await
            .unwrap()
            .is_empty(),
        "списание с карты новый счёт не отменяет"
    );
    conn.orders()
        .transition(charge, OrderStatus::Canceled)
        .await
        .unwrap();
    assert_eq!(usable(&mut conn, alice, now).await, [once]);
    db.cleanup().await;
}
