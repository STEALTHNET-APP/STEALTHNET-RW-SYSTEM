use super::gift_tests::{Bench, Buy, buy, days, refunded, subscription, switch, topped_up};
use super::terms::{self, TermsDraft};
use super::*;
use crate::catalog::testing::{
    antibot, antibot_actions, client, order, paid_payment, suspect, usd,
};
use sn_domain::ids::OrderId;
use sn_domain::money::PayCurrency;
use sn_domain::order::{OrderKind, PurchaseIntent};
use sn_domain::pricing::Quote;
use sn_store::Store;

async fn first(store: &Store, percent: u8, payments: u32) {
    switch(
        store,
        serde_json::json!({ "model": "percent", "first": { "percent": percent, "payments": payments } }),
    )
    .await;
}

async fn friend_percent(store: &Store, percent: u8, payments: u32) {
    switch(
        store,
        serde_json::json!({ "model": "percent", "friend": { "kind": "percent", "percent": percent, "payments": payments } }),
    )
    .await;
}

async fn friend_days(store: &Store, model: &str) {
    switch(
        store,
        serde_json::json!({ "model": model, "friend": { "kind": "days", "days": 7 } }),
    )
    .await;
}

async fn main_balance(store: &Store, client_id: ClientId) -> i64 {
    let mut conn = store.conn().await.unwrap();
    conn.ledger()
        .balance(client_id, Wallet::Main, Currency::Usd)
        .await
        .unwrap()
        .minor
}

async fn count(store: &Store, sql: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn percents_of(store: &Store) -> Vec<i32> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT percent FROM referral_credits ORDER BY payment_id, level")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

async fn partly(store: &Store, payment: PaymentId, minor: i64) -> DomainEvent {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "UPDATE payments SET status = 'partially_refunded', refunded_minor = $2 WHERE id = $1",
    )
    .bind(payment.0)
    .bind(minor)
    .execute(conn.conn())
    .await
    .unwrap();
    DomainEvent::PaymentRefunded {
        payment_id: payment,
        order_id: OrderId(0),
        client_id: ClientId(0),
        amount: Amount::new(minor, PayCurrency::Usd),
    }
}

async fn spend(store: &Store, client_id: ClientId, minor: i64) {
    let mut tx = store.begin().await.unwrap();
    tx.ledger()
        .append(&NewLedgerEntry {
            client_id,
            wallet: Wallet::Main,
            amount: usd(-minor),
            kind: LedgerKind::Purchase,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: None,
            idempotency_key: None,
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn imported(store: &Store, client_id: ClientId) {
    let total = usd(1000);
    let created = order(
        store,
        client_id,
        OrderKind::New,
        PurchaseIntent::Imported {
            source: "old".into(),
            old_id: "1".into(),
            label: None,
        },
        Quote {
            currency: Currency::Usd,
            lines: Vec::new(),
            subtotal: total,
            discount: usd(0),
            total,
            stars: None,
            days: 30,
            extra_devices: 0,
        },
    )
    .await;
    paid_payment(
        store,
        created.id,
        client_id,
        "oldpay",
        Amount::new(1000, PayCurrency::Usd),
    )
    .await;
}

fn stars() -> Buy {
    Buy {
        provider: "stars",
        amount: Amount::new(500, PayCurrency::Xtr),
        ..Buy::default()
    }
}

fn from_balance() -> Buy {
    Buy {
        provider: "balance",
        ..Buy::default()
    }
}

fn topup() -> Buy {
    Buy {
        kind: OrderKind::TopUp,
        ..Buy::default()
    }
}

async fn given_days(bench: &Bench) -> usize {
    bench
        .core
        .days()
        .iter()
        .filter(|(_, _, reason)| reason == "бонус за приглашение")
        .count()
}

#[tokio::test]
async fn выключенное_ничего_не_меняет() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), friend, "paid", None, 10).await;
    for _ in 0..3 {
        bench.buys(friend).await;
    }
    ReferralModule
        .run_task(&bench.ctx, SETTLE_TASK)
        .await
        .unwrap();
    assert_eq!(bench.percents(referrer).await, usd(900));
    assert_eq!(percents_of(bench.store()).await, [30, 30, 30]);
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    assert!(bench.core.days().is_empty());
    for table in [
        "referral_payment_numbers",
        "referral_welcome_payments",
        "referral_welcomes",
        "referral_rewards",
        "referral_terms",
    ] {
        assert_eq!(
            count(bench.store(), &format!("SELECT count(*) FROM {table}")).await,
            0,
            "{table}"
        );
    }
    let shown = overview(&bench.ctx, friend).await.unwrap();
    assert_eq!(
        (shown.first, shown.friend, shown.welcome),
        (None, None, None)
    );
    bench.close().await;
}

#[tokio::test]
async fn процент_первых_оплат_действует_ровно_n_раз() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    let grand = client(bench.store()).await;
    {
        let mut conn = bench.store().conn().await.unwrap();
        store::link(&mut conn, referrer, grand).await.unwrap();
    }
    first(bench.store(), 50, 2).await;
    for _ in 0..4 {
        bench.buys(friend).await;
    }
    assert_eq!(
        percents_of(bench.store()).await,
        [50, 10, 50, 10, 30, 10, 30, 10]
    );
    assert_eq!(bench.percents(referrer).await, usd(1600));
    assert_eq!(bench.percents(grand).await, usd(400));
    let shown = overview(&bench.ctx, referrer).await.unwrap();
    assert_eq!(
        shown.first,
        Some(FirstPayments {
            percent: 50,
            payments: 2
        })
    );
    bench.close().await;
}

#[tokio::test]
async fn бонус_приглашённому_действует_ровно_n_раз_и_не_повторяется() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    friend_percent(bench.store(), 20, 2).await;
    let offer = overview(&bench.ctx, friend).await.unwrap().welcome.unwrap();
    assert_eq!(offer.left, 2);
    for (paid, balance) in [(1, 200), (2, 400), (3, 400)] {
        let (_, event) = buy(bench.store(), friend, &Buy::default()).await;
        bench.event(&event).await;
        bench.event(&event).await;
        ReferralModule
            .run_task(&bench.ctx, SETTLE_TASK)
            .await
            .unwrap();
        assert_eq!(main_balance(bench.store(), friend).await, balance, "{paid}");
    }
    assert_eq!(bench.told(TEMPLATE_WELCOME), 2);
    assert_eq!(bench.percents(referrer).await, usd(900));
    assert_eq!(overview(&bench.ctx, friend).await.unwrap().welcome, None);
    assert_eq!(
        overview(&bench.ctx, referrer).await.unwrap().friend,
        Some(FriendBonus::Percent {
            percent: 20,
            payments: 2
        })
    );
    bench.close().await;
}

#[tokio::test]
async fn две_одновременные_оплаты_не_делят_одно_место() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    for _ in 0..5 {
        let (referrer, friend) = bench.pair().await;
        switch(
            bench.store(),
            serde_json::json!({
                "model": "percent", "first": { "percent": 50, "payments": 1 },
                "friend": { "kind": "percent", "percent": 20, "payments": 1 }
            }),
        )
        .await;
        let mut events = Vec::new();
        for _ in 0..2 {
            events.push(buy(bench.store(), friend, &Buy::default()).await.1);
        }
        let mut tasks = Vec::new();
        for event in events.iter().chain(events.iter()) {
            let (ctx, event) = (bench.ctx.clone(), event.clone());
            tasks.push(tokio::spawn(async move {
                ReferralModule.on_event(&ctx, &event).await
            }));
        }
        for task in tasks {
            task.await.unwrap().unwrap();
        }
        assert_eq!(bench.percents(referrer).await, usd(800));
        assert_eq!(main_balance(bench.store(), friend).await, 200);
    }
    bench.close().await;
}

#[tokio::test]
async fn оплата_записанная_позже_не_получает_занятый_номер() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    first(bench.store(), 50, 1).await;
    let (hidden, late) = buy(bench.store(), friend, &Buy::default()).await;
    bench
        .sql(
            "UPDATE payments SET status = 'pending' WHERE id = $1",
            hidden.0,
        )
        .await;
    bench.buys(friend).await;
    assert_eq!(bench.percents(referrer).await, usd(500));
    bench
        .sql(
            "UPDATE payments SET status = 'paid' WHERE id = $1",
            hidden.0,
        )
        .await;
    bench.event(&late).await;
    assert_eq!(bench.percents(referrer).await, usd(800));
    bench.close().await;
}

#[tokio::test]
async fn события_не_по_порядку_не_теряют_первую_оплату() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    first(bench.store(), 50, 1).await;
    let (_, one) = buy(bench.store(), friend, &Buy::default()).await;
    let (_, two) = buy(bench.store(), friend, &Buy::default()).await;
    bench.event(&two).await;
    assert_eq!(bench.percents(referrer).await, usd(300));
    bench.event(&one).await;
    assert_eq!(bench.percents(referrer).await, usd(800));
    bench.close().await;
}

#[tokio::test]
async fn прежние_и_перенесённые_оплаты_входят_в_счёт() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (_, old) = bench.pair().await;
    bench.buys(old).await;
    let (_, moved) = bench.pair().await;
    imported(bench.store(), moved).await;
    switch(
        bench.store(),
        serde_json::json!({
            "model": "percent", "first": { "percent": 50, "payments": 2 },
            "friend": { "kind": "percent", "percent": 20, "payments": 2 }
        }),
    )
    .await;
    for friend in [old, moved] {
        assert_eq!(
            overview(&bench.ctx, friend)
                .await
                .unwrap()
                .welcome
                .unwrap()
                .left,
            1
        );
        bench.buys(friend).await;
        bench.buys(friend).await;
        assert_eq!(main_balance(bench.store(), friend).await, 200);
    }
    assert_eq!(percents_of(bench.store()).await, [30, 50, 30, 50, 30]);
    bench.close().await;
}

#[tokio::test]
async fn звёзды_и_баланс_не_дают_процента_и_не_занимают_место() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    switch(
        bench.store(),
        serde_json::json!({
            "model": "percent", "first": { "percent": 50, "payments": 1 },
            "friend": { "kind": "percent", "percent": 20, "payments": 1 }
        }),
    )
    .await;
    for spec in [stars(), from_balance()] {
        let (_, event) = buy(bench.store(), friend, &spec).await;
        bench.event(&event).await;
    }
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    let (_, event) = buy(bench.store(), friend, &topup()).await;
    bench.event(&event).await;
    assert_eq!(bench.percents(referrer).await, usd(500));
    assert_eq!(main_balance(bench.store(), friend).await, 200);
    bench.close().await;
}

#[tokio::test]
async fn личный_процент_главнее_процента_первых_оплат() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    first(bench.store(), 50, 3).await;
    {
        let mut conn = bench.store().conn().await.unwrap();
        ensure_code(&mut conn, referrer).await.unwrap();
        store::replace_percent(&mut conn, referrer, Some(40))
            .await
            .unwrap();
    }
    bench.buys(friend).await;
    assert_eq!(bench.percents(referrer).await, usd(400));
    let shown = overview(&bench.ctx, referrer).await.unwrap();
    assert_eq!((shown.levels[0], shown.first), (40, None));
    bench.close().await;
}

#[tokio::test]
async fn частичный_и_полный_возврат_снимают_долю_бонуса() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    switch(
        bench.store(),
        serde_json::json!({
            "model": "percent", "first": { "percent": 50, "payments": 1 },
            "friend": { "kind": "percent", "percent": 20, "payments": 1 }
        }),
    )
    .await;
    let payment = bench.buys(friend).await;
    let part = partly(bench.store(), payment, 400).await;
    bench.event(&part).await;
    bench.event(&part).await;
    assert_eq!(main_balance(bench.store(), friend).await, 120);
    assert_eq!(bench.percents(referrer).await, usd(300));
    let full = refunded(bench.store(), payment).await;
    bench.event(&full).await;
    bench.event(&full).await;
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(
        count(bench.store(), "SELECT count(*) FROM payment_notices").await,
        0
    );
    bench.buys(friend).await;
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    assert_eq!(bench.percents(referrer).await, usd(300));
    bench.close().await;
}

#[tokio::test]
async fn потраченный_бонус_при_возврате_уходит_на_решение_один_раз() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (_, friend) = bench.pair().await;
    friend_percent(bench.store(), 20, 1).await;
    let payment = bench.buys(friend).await;
    spend(bench.store(), friend, 150).await;
    let full = refunded(bench.store(), payment).await;
    bench.event(&full).await;
    bench.event(&full).await;
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    let mut conn = bench.store().conn().await.unwrap();
    let notices: Vec<(Option<i64>, String)> =
        sqlx::query_as("SELECT amount_minor, text FROM payment_notices")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].0, Some(150));
    assert!(notices[0].1.contains("бонус за приглашение"));
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn возврат_раньше_начисления_не_даёт_бонуса() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (_, friend) = bench.pair().await;
    friend_percent(bench.store(), 20, 2).await;
    let (payment, paid) = buy(bench.store(), friend, &Buy::default()).await;
    let full = refunded(bench.store(), payment).await;
    bench.event(&full).await;
    bench.event(&paid).await;
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    assert_eq!(bench.told(TEMPLATE_WELCOME), 0);
    let (payment, paid) = buy(bench.store(), friend, &Buy::default()).await;
    let part = partly(bench.store(), payment, 500).await;
    bench.event(&part).await;
    bench.event(&paid).await;
    assert_eq!(main_balance(bench.store(), friend).await, 100);
    bench.close().await;
}

#[tokio::test]
async fn пропущенный_бонус_доводится_без_событий() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (_, friend) = bench.pair().await;
    buy(bench.store(), friend, &Buy::default()).await;
    friend_percent(bench.store(), 20, 3).await;
    buy(bench.store(), friend, &Buy::default()).await;
    let report = settle(&bench.ctx, 50).await.unwrap();
    assert_eq!(report.welcomes, 1);
    assert_eq!(main_balance(bench.store(), friend).await, 200);
    assert_eq!(settle(&bench.ctx, 50).await.unwrap().welcomes, 0);
    bench.close().await;
}

#[tokio::test]
async fn дни_приглашённому_за_первую_покупку_в_обоих_режимах() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    for model in ["percent", "gift"] {
        friend_days(bench.store(), model).await;
        let (referrer, friend) = bench.pair().await;
        assert_eq!(
            overview(&bench.ctx, friend)
                .await
                .unwrap()
                .welcome
                .unwrap()
                .left,
            1
        );
        let before = given_days(&bench).await;
        let (_, event) = buy(bench.store(), friend, &topup()).await;
        bench.event(&event).await;
        bench.run().await;
        assert_eq!(given_days(&bench).await, before, "{model}: пополнение");
        let (_, event) = buy(bench.store(), friend, &Buy::default()).await;
        bench.event(&event).await;
        bench.event(&event).await;
        bench.run().await;
        assert_eq!(given_days(&bench).await, before, "{model}: подписки нет");
        bench
            .sql(
                "UPDATE orders SET status = 'fulfilled' WHERE client_id = $1",
                friend.0,
            )
            .await;
        let target = subscription(bench.store(), friend, "paid", None, 30).await;
        bench.run().await;
        bench.run().await;
        bench.buys(friend).await;
        bench
            .sql(
                "UPDATE orders SET status = 'fulfilled' WHERE client_id = $1",
                friend.0,
            )
            .await;
        bench.run().await;
        assert_eq!(given_days(&bench).await, before + 1, "{model}");
        assert!(
            bench
                .core
                .days()
                .contains(&(target, 7, "бонус за приглашение".into()))
        );
        assert_eq!(overview(&bench.ctx, friend).await.unwrap().welcome, None);
        let mut conn = bench.store().conn().await.unwrap();
        let shown = rewards::counts(&mut conn, Some(referrer)).await.unwrap();
        assert_eq!(shown.issued, 0, "{model}");
        drop(conn);
    }
    assert_eq!(bench.told(TEMPLATE_WELCOME_DAYS), 2);
    bench.close().await;
}

#[tokio::test]
async fn дни_даются_за_звёзды_и_за_свои_деньги_на_балансе() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    friend_days(bench.store(), "percent").await;
    let (_, by_stars) = bench.pair().await;
    let (_, by_balance) = bench.pair().await;
    let (_, by_gift) = bench.pair().await;
    topped_up(bench.store(), by_balance, LedgerKind::TopUp).await;
    topped_up(bench.store(), by_gift, LedgerKind::Contest).await;
    for (friend, spec) in [
        (by_stars, stars()),
        (by_balance, from_balance()),
        (by_gift, from_balance()),
    ] {
        let (_, event) = buy(bench.store(), friend, &spec).await;
        bench.event(&event).await;
    }
    let mut conn = bench.store().conn().await.unwrap();
    let got: Vec<i64> = sqlx::query_scalar(
        "SELECT referral_id FROM referral_rewards WHERE for_friend ORDER BY referral_id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(got, [by_stars.0, by_balance.0]);
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn возврат_до_выдачи_отменяет_дни() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    friend_days(bench.store(), "percent").await;
    let (_, friend) = bench.pair().await;
    let payment = bench.buys(friend).await;
    let full = refunded(bench.store(), payment).await;
    bench.event(&full).await;
    subscription(bench.store(), friend, "paid", None, 30).await;
    bench.run().await;
    assert_eq!(given_days(&bench).await, 0);
    assert_eq!(
        count(
            bench.store(),
            "SELECT count(*) FROM referral_rewards WHERE for_friend AND status = 'canceled' AND reason = 'refund'"
        )
        .await,
        1
    );
    bench.close().await;
}

#[tokio::test]
async fn подарок_пригласившему_и_бонус_другу_не_мешают_друг_другу() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    days(bench.store()).await;
    switch(
        bench.store(),
        serde_json::json!({
            "model": "gift", "first": { "percent": 50, "payments": 1 },
            "friend": { "kind": "percent", "percent": 20, "payments": 2 }
        }),
    )
    .await;
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(bench.told(TEMPLATE_REWARD), 1);
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(main_balance(bench.store(), friend).await, 200);
    assert_eq!(overview(&bench.ctx, referrer).await.unwrap().first, None);
    bench.close().await;
}

#[tokio::test]
async fn антибот_не_даёт_бонус_приглашённому() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    antibot(
        bench.store(),
        serde_json::json!({ "mode": "block", "referral_guard": true }),
    )
    .await;
    let (referrer, friend) = bench.pair().await;
    suspect(bench.store(), friend).await;
    friend_percent(bench.store(), 20, 2).await;
    assert_eq!(overview(&bench.ctx, friend).await.unwrap().welcome, None);
    bench.buys(friend).await;
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(main_balance(bench.store(), friend).await, 0);
    let actions = antibot_actions(bench.store(), friend).await;
    assert_eq!(actions.iter().filter(|a| *a == "no_bonus").count(), 1);
    bench.close().await;
}

#[tokio::test]
async fn заблокированный_пригласивший_не_лишает_друга_бонуса() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    friend_percent(bench.store(), 20, 1).await;
    bench
        .sql(
            "UPDATE clients SET status = 'blocked' WHERE id = $1",
            referrer.0,
        )
        .await;
    bench.buys(friend).await;
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(main_balance(bench.store(), friend).await, 200);
    let (_, outcast) = bench.pair().await;
    bench
        .sql(
            "UPDATE clients SET status = 'blocked' WHERE id = $1",
            outcast.0,
        )
        .await;
    bench.buys(outcast).await;
    assert_eq!(main_balance(bench.store(), outcast).await, 0);
    let lonely = client(bench.store()).await;
    bench.buys(lonely).await;
    assert_eq!(main_balance(bench.store(), lonely).await, 0);
    bench.close().await;
}

async fn refuse(store: &Store, draft: serde_json::Value) -> String {
    let draft: TermsDraft = serde_json::from_value(draft).unwrap();
    let mut tx = store.begin().await.unwrap();
    terms::save(&mut tx, &draft, None)
        .await
        .unwrap_err()
        .to_string()
}

#[tokio::test]
async fn условия_проверяются_и_сохраняются_по_отдельности() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let store = bench.store();
    for draft in [
        serde_json::json!({ "model": "percent", "first": { "percent": 0, "payments": 1 } }),
        serde_json::json!({ "model": "percent", "first": { "percent": 101, "payments": 1 } }),
        serde_json::json!({ "model": "percent", "first": { "percent": 40, "payments": 0 } }),
        serde_json::json!({ "model": "percent", "first": { "percent": 40, "payments": 101 } }),
        serde_json::json!({ "model": "percent", "friend": { "kind": "days", "days": 0 } }),
        serde_json::json!({ "model": "gift", "friend": { "kind": "percent", "percent": 0, "payments": 1 } }),
    ] {
        refuse(store, draft).await;
    }
    first(store, 60, 1).await;
    assert!(
        refuse(
            store,
            serde_json::json!({ "model": "percent", "friend": { "kind": "percent", "percent": 21, "payments": 1 } }),
        )
        .await
        .contains("больше 100")
    );
    first(store, 10, 1).await;
    assert!(
        refuse(
            store,
            serde_json::json!({ "model": "percent", "friend": { "kind": "percent", "percent": 60, "payments": 2 } }),
        )
        .await
        .contains("больше 100")
    );
    first(store, 60, 100).await;
    friend_percent(store, 20, 100).await;
    let mut conn = store.conn().await.unwrap();
    let saved = terms::current(&mut conn).await.unwrap();
    assert_eq!(saved.first.unwrap().percent, 60);
    assert!(saved.friend.is_some());
    drop(conn);
    switch(
        store,
        serde_json::json!({ "model": "percent", "first": null }),
    )
    .await;
    let mut conn = store.conn().await.unwrap();
    let saved = terms::current(&mut conn).await.unwrap();
    assert_eq!(saved.first, None);
    assert!(saved.friend.is_some());
    drop(conn);
    bench.close().await;
}
