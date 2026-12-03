use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use sn_domain::payment::PaymentStatus;
use sn_domain::subscription::SubscriptionKind;

const CHAT: i64 = -1_001_234_567_890;
const OTHER: i64 = -1_009_876_543_210;

fn person(telegram: i64) -> Person<'static> {
    Person {
        telegram: Some(telegram),
        first_name: Some("Алексей"),
        ..Person::NOBODY
    }
}

fn sub(kind: SubscriptionKind) -> Sub {
    Sub {
        kind,
        status: None,
        expire_at: None,
        connected: false,
    }
}

async fn age(conn: &mut impl Db, table: &str, column: &str, hours: i32) {
    sqlx::query(&format!(
        "UPDATE {table} SET {column} = {column} - make_interval(hours => $1)"
    ))
    .bind(hours)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn ответ_о_подписке_помнится_для_своего_канала() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(conn.channel().known(501, CHAT).await.unwrap(), None);
    conn.channel().remember(501, CHAT, false).await.unwrap();
    let known = conn.channel().known(501, CHAT).await.unwrap().unwrap();
    assert!(!known.member);
    assert!((0..60).contains(&known.age_seconds), "{known:?}");
    assert_eq!(
        conn.channel().known(501, OTHER).await.unwrap(),
        None,
        "после смены канала ответ не годится"
    );
    conn.channel().remember(501, CHAT, true).await.unwrap();
    age(&mut conn, "channel_members", "checked_at", 7).await;
    let known = conn.channel().known(501, CHAT).await.unwrap().unwrap();
    assert!(known.member);
    assert!(known.age_seconds >= 7 * 3_600, "{known:?}");
    conn.channel().remember(501, OTHER, false).await.unwrap();
    assert_eq!(conn.channel().known(501, CHAT).await.unwrap(), None);
    assert!(
        (0..60).contains(
            &conn
                .channel()
                .known(501, OTHER)
                .await
                .unwrap()
                .unwrap()
                .age_seconds
        )
    );
    db.cleanup().await;
}

#[tokio::test]
async fn напоминание_берётся_один_раз_за_период() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    assert!(conn.channel().reminder_due(502, 7).await.unwrap());
    assert!(conn.channel().claim_reminder(502, 7).await.unwrap());
    assert!(!conn.channel().reminder_due(502, 7).await.unwrap());
    assert!(
        !conn.channel().claim_reminder(502, 7).await.unwrap(),
        "второе напоминание за период не берётся"
    );
    assert!(conn.channel().reminder_due(503, 7).await.unwrap());
    age(&mut conn, "channel_reminders", "sent_at", 3 * 24).await;
    assert!(!conn.channel().reminder_due(502, 7).await.unwrap());
    assert!(conn.channel().reminder_due(502, 2).await.unwrap());
    assert!(conn.channel().claim_reminder(502, 2).await.unwrap());
    assert!(!conn.channel().reminder_due(502, 2).await.unwrap());
    db.cleanup().await;
}

#[tokio::test]
async fn платящим_считается_оплата_или_подписка_не_пробная() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let newcomer = client(&mut conn, &person(601)).await;
    assert!(!conn.channel().customer(newcomer).await.unwrap());
    for kind in [SubscriptionKind::Trial, SubscriptionKind::Promo] {
        subscription(&mut conn, newcomer, sub(kind)).await;
    }
    payment(&mut conn, newcomer, "cryptopay", usd(500)).await;
    paid(&mut conn, newcomer, "balance", usd(500)).await;
    assert!(
        !conn.channel().customer(newcomer).await.unwrap(),
        "пробный, промокод, неоплаченный счёт и списание с баланса не в счёт"
    );

    for (telegram, kind) in [
        (602, SubscriptionKind::Paid),
        (603, SubscriptionKind::Gift),
        (604, SubscriptionKind::Manual),
        (605, SubscriptionKind::Custom),
    ] {
        let owner = client(&mut conn, &person(telegram)).await;
        subscription(&mut conn, owner, sub(kind)).await;
        assert!(conn.channel().customer(owner).await.unwrap(), "{kind:?}");
    }

    let payer = client(&mut conn, &person(606)).await;
    let id = paid(&mut conn, payer, "cryptopay", usd(500)).await;
    assert!(conn.channel().customer(payer).await.unwrap());
    conn.payments()
        .transition(id, PaymentStatus::Refunded, None, None)
        .await
        .unwrap();
    assert!(
        conn.channel().customer(payer).await.unwrap(),
        "платил хоть раз, даже если деньги вернули"
    );
    db.cleanup().await;
}
