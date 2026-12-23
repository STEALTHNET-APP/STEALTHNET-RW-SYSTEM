use super::rewards::{self, REWARD_TASK, RewardFilter, RewardStatus};
use super::terms::{self, TermsDraft};
use super::*;
use crate::catalog::testing::{
    TestCore, antibot, antibot_actions, client, context, order, paid_payment, suspect, usd,
};
use crate::context::{GrantRefusal, GrantSpec, GrantTarget};
use chrono::{DateTime, Utc};
use sn_domain::ids::{OrderId, PeriodId, SquadId, SubscriptionId, TariffId};
use sn_domain::ledger::NewLedgerEntry;
use sn_domain::money::PayCurrency;
use sn_domain::order::{OrderKind, PurchaseIntent};
use sn_domain::paging::PageRequest;
use sn_domain::pricing::{AdjustmentSource, Quote, QuoteLine, QuoteLineKind};
use sn_store::Store;
use sn_store::testing::{TestDb, test_store};
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub(super) struct Bench {
    pub(super) db: TestDb,
    pub(super) core: Arc<TestCore>,
    pub(super) ctx: ModuleContext,
}

impl Bench {
    pub(super) async fn new() -> Option<Self> {
        let db = test_store().await?;
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        Some(Bench { db, core, ctx })
    }

    pub(super) fn store(&self) -> &Store {
        &self.db.store
    }

    pub(super) async fn run(&self) {
        ReferralModule
            .run_task(&self.ctx, REWARD_TASK)
            .await
            .unwrap();
    }

    pub(super) async fn event(&self, event: &DomainEvent) {
        ReferralModule.on_event(&self.ctx, event).await.unwrap();
    }

    pub(super) async fn pair(&self) -> (ClientId, ClientId) {
        let referrer = client(self.store()).await;
        let friend = self.friend_of(referrer).await;
        (referrer, friend)
    }

    pub(super) async fn friend_of(&self, referrer: ClientId) -> ClientId {
        let friend = client(self.store()).await;
        let mut conn = self.store().conn().await.unwrap();
        store::link(&mut conn, friend, referrer).await.unwrap();
        friend
    }

    pub(super) async fn buys(&self, friend: ClientId) -> PaymentId {
        let (payment, event) = buy(self.store(), friend, &Buy::default()).await;
        self.event(&event).await;
        payment
    }

    pub(super) async fn sql(&self, sql: &str, id: i64) {
        let mut conn = self.store().conn().await.unwrap();
        sqlx::query(sql)
            .bind(id)
            .execute(conn.conn())
            .await
            .unwrap();
    }

    pub(super) async fn close(self) {
        self.db.cleanup().await;
    }

    async fn rewards(&self) -> Vec<(ClientId, String, Option<String>)> {
        let mut conn = self.store().conn().await.unwrap();
        let rows: Vec<(i64, String, Option<String>)> =
            sqlx::query_as("SELECT referral_id, status, reason FROM referral_rewards ORDER BY id")
                .fetch_all(conn.conn())
                .await
                .unwrap();
        rows.into_iter()
            .map(|(id, status, reason)| (ClientId(id), status, reason))
            .collect()
    }

    async fn state(&self, friend: ClientId) -> Option<(String, Option<String>)> {
        self.rewards()
            .await
            .into_iter()
            .find(|(id, _, _)| *id == friend)
            .map(|(_, status, reason)| (status, reason))
    }

    pub(super) async fn percents(&self, referrer: ClientId) -> Money {
        let mut conn = self.store().conn().await.unwrap();
        conn.ledger()
            .balance(referrer, Wallet::Referral, Currency::Usd)
            .await
            .unwrap()
    }

    pub(super) fn told(&self, template: &str) -> usize {
        self.core
            .notifications()
            .iter()
            .filter(|(_, n)| n.template == template)
            .count()
    }
}

pub(super) struct Buy {
    pub(super) kind: OrderKind,
    pub(super) provider: &'static str,
    pub(super) amount: Amount,
    pub(super) promo: bool,
    pub(super) personal: bool,
}

impl Default for Buy {
    fn default() -> Self {
        Buy {
            kind: OrderKind::New,
            provider: "cryptopay",
            amount: Amount::new(1000, PayCurrency::Usd),
            promo: false,
            personal: false,
        }
    }
}

fn quote(total: Money, promo: bool, personal: bool) -> Quote {
    let mut lines = vec![QuoteLine {
        kind: QuoteLineKind::Period {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            days: 30,
            months: 1,
        },
        label: "Стандарт · 30 дней".into(),
        amount: total,
        stars: None,
    }];
    if promo {
        lines.push(QuoteLine {
            kind: QuoteLineKind::Adjustment {
                source: AdjustmentSource::Promo {
                    code: "ЛЕТО".into(),
                    promo_id: Some(7),
                },
            },
            label: "Промокод ЛЕТО".into(),
            amount: Money::new(-100, total.currency),
            stars: None,
        });
    }
    if personal {
        lines.push(QuoteLine {
            kind: QuoteLineKind::Adjustment {
                source: AdjustmentSource::PersonalDiscount {
                    discount_id: 3,
                    percent: 10,
                    invitation: false,
                },
            },
            label: "Личная скидка 10 %".into(),
            amount: Money::new(-100, total.currency),
            stars: None,
        });
    }
    Quote {
        currency: total.currency,
        lines,
        subtotal: total,
        discount: Money::zero(total.currency),
        total,
        stars: None,
        days: 30,
        extra_devices: 0,
    }
}

pub(super) async fn buy(store: &Store, payer: ClientId, buy: &Buy) -> (PaymentId, DomainEvent) {
    let intent = match buy.kind {
        OrderKind::TopUp => PurchaseIntent::TopUp {
            amount: buy.amount.as_money().unwrap_or(usd(0)),
        },
        OrderKind::Module => PurchaseIntent::Module {
            module: ModuleId::Options,
            kind: "traffic".into(),
            payload: serde_json::json!({}),
        },
        _ => PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        },
    };
    let created = order(
        store,
        payer,
        buy.kind,
        intent,
        quote(
            buy.amount.as_money().unwrap_or(usd(0)),
            buy.promo,
            buy.personal,
        ),
    )
    .await;
    let payment = paid_payment(store, created.id, payer, buy.provider, buy.amount).await;
    (
        payment.id,
        DomainEvent::PaymentPaid {
            payment_id: payment.id,
            order_id: created.id,
            client_id: payer,
            order_kind: buy.kind,
            amount: buy.amount,
            provider: payment.provider.clone(),
            item: None,
        },
    )
}

pub(super) async fn switch(store: &Store, draft: serde_json::Value) {
    let draft: TermsDraft = serde_json::from_value(draft).unwrap();
    let mut tx = store.begin().await.unwrap();
    terms::save(&mut tx, &draft, None).await.unwrap();
    tx.commit().await.unwrap();
}

pub(super) async fn days(store: &Store) {
    switch(
        store,
        serde_json::json!({ "model": "gift", "gift": { "kind": "days", "days": 30 } }),
    )
    .await;
}

async fn percent(store: &Store) {
    switch(store, serde_json::json!({ "model": "percent" })).await;
}

async fn tariff(store: &Store, name: &str) -> TariffId {
    let mut conn = store.conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "WITH c AS (INSERT INTO tariff_categories (name) VALUES ($1) RETURNING id), \
         t AS (INSERT INTO tariffs (category_id, name, on_sale) SELECT id, $1, false FROM c RETURNING id), \
         p AS (INSERT INTO tariff_periods (tariff_id, days, price_usd_minor) SELECT id, 30, 500 FROM t), \
         q AS (INSERT INTO tariff_squads (tariff_id, squad_uuid) SELECT id, gen_random_uuid() FROM t) \
         SELECT id FROM t",
    )
    .bind(name)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    TariffId(id)
}

async fn tariff_gift(store: &Store, tariff: TariffId) {
    switch(
        store,
        serde_json::json!({ "model": "gift", "gift": { "kind": "tariff", "tariff_id": tariff, "days": 14 } }),
    )
    .await;
}

fn custom_draft() -> serde_json::Value {
    serde_json::json!({
        "model": "gift",
        "gift": {
            "kind": "custom", "name": "  Свой   тариф ", "days": 7, "devices": 2, "traffic_gb": 50,
            "traffic_reset": "month", "squads": [uuid::Uuid::from_u128(5), uuid::Uuid::from_u128(5)]
        }
    })
}

pub(super) async fn subscription(
    store: &Store,
    client_id: ClientId,
    kind: &str,
    tariff: Option<TariffId>,
    left: i32,
) -> SubscriptionId {
    let mut conn = store.conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, tariff_id, kind, status, expire_at, remna_user_id) \
         VALUES ($1, $2, $3, 'active', now() + make_interval(days => $4), \
           (SELECT COALESCE(max(remna_user_id), 100) + 1 FROM subscriptions)) RETURNING id",
    )
    .bind(client_id.0)
    .bind(tariff.map(|t| t.0))
    .bind(kind)
    .bind(left)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    SubscriptionId(id)
}

pub(super) async fn topped_up(store: &Store, client_id: ClientId, kind: LedgerKind) {
    let (payment, _) = buy(
        store,
        client_id,
        &Buy {
            kind: OrderKind::TopUp,
            ..Buy::default()
        },
    )
    .await;
    let mut conn = store.conn().await.unwrap();
    conn.ledger()
        .append(&NewLedgerEntry {
            client_id,
            wallet: Wallet::Main,
            amount: usd(1000),
            kind,
            order_id: None,
            payment_id: (kind == LedgerKind::TopUp).then_some(payment),
            admin_id: None,
            comment: None,
            idempotency_key: Some(format!("test:{}:{}", client_id.0, payment.0)),
        })
        .await
        .unwrap();
}

pub(super) async fn refunded(store: &Store, payment: PaymentId) -> DomainEvent {
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE payments SET status = 'refunded' WHERE id = $1")
        .bind(payment.0)
        .execute(conn.conn())
        .await
        .unwrap();
    let payment = conn.payments().get(payment).await.unwrap();
    DomainEvent::PaymentRefunded {
        payment_id: payment.id,
        order_id: payment.order_id,
        client_id: payment.client_id,
        amount: payment.amount,
    }
}

#[tokio::test]
async fn без_переключения_идут_только_проценты() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(bench.percents(referrer).await, usd(300));
    assert!(bench.rewards().await.is_empty());
    assert!(bench.core.days().is_empty());
    let shown = overview(&bench.ctx, referrer).await.unwrap();
    assert_eq!(shown.model, Model::Percent);
    assert_eq!(shown.levels, [30, 10, 10]);
    assert_eq!(shown.gift, None);
    let mut conn = bench.store().conn().await.unwrap();
    assert_eq!(terms::current(&mut conn).await.unwrap(), Terms::default());
    assert_eq!(terms::enabled_at(&mut conn).await.unwrap(), None);
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn первая_оплата_друга_даёт_дни_один_раз() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    let grand = client(bench.store()).await;
    {
        let mut conn = bench.store().conn().await.unwrap();
        store::link(&mut conn, referrer, grand).await.unwrap();
    }
    subscription(bench.store(), grand, "paid", None, 10).await;
    let target = subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    let (_, event) = buy(bench.store(), friend, &Buy::default()).await;
    bench.event(&event).await;
    bench.event(&event).await;
    assert_eq!(
        bench.rewards().await,
        [(friend, "waiting".to_string(), None)]
    );
    let queued: i64 = {
        let mut conn = bench.store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE kind = 'module_task' AND payload ->> 'task' = 'rewards'",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(queued, 1);
    bench.run().await;
    bench.run().await;
    bench.event(&event).await;
    for kind in [OrderKind::Renewal, OrderKind::New, OrderKind::Change] {
        let (_, next) = buy(
            bench.store(),
            friend,
            &Buy {
                kind,
                ..Buy::default()
            },
        )
        .await;
        bench.event(&next).await;
    }
    ReferralModule
        .run_task(&bench.ctx, SETTLE_TASK)
        .await
        .unwrap();
    let given: Vec<(SubscriptionId, u32)> = bench.core.days().iter().map(|d| (d.0, d.1)).collect();
    assert_eq!(given, [(target, 30)]);
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(bench.percents(grand).await, usd(0));
    let told: Vec<(ClientId, Notification)> = bench
        .core
        .notifications()
        .into_iter()
        .filter(|(_, n)| n.template == TEMPLATE_REWARD)
        .collect();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].0, referrer);
    assert_eq!(
        told[0].1.params,
        serde_json::json!({ "days": 30, "plan": null })
    );
    assert_eq!(bench.told(TEMPLATE_CREDIT), 0);
    let mut conn = bench.store().conn().await.unwrap();
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'referral.reward' AND entity_id = $1",
    )
    .bind(referrer.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(logged, 1);
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn промокод_в_первой_оплате_лишает_подарка_и_потом() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    let (_, event) = buy(
        bench.store(),
        friend,
        &Buy {
            promo: true,
            ..Buy::default()
        },
    )
    .await;
    bench.event(&event).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.rewards().await,
        [(friend, "canceled".to_string(), Some("promo".to_string()))]
    );
    assert!(bench.core.days().is_empty());

    switch(
        bench.store(),
        serde_json::json!({ "model": "gift", "skip_promo": false }),
    )
    .await;
    let other = bench.friend_of(referrer).await;
    let (_, event) = buy(
        bench.store(),
        other,
        &Buy {
            promo: true,
            ..Buy::default()
        },
    )
    .await;
    bench.event(&event).await;
    bench.run().await;
    assert_eq!(bench.core.days().len(), 1);
    assert_eq!(bench.state(other).await.unwrap().0, "issued");
    bench.close().await;
}

#[tokio::test]
async fn личная_скидка_в_первой_оплате_считается_как_промокод() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    let personal = Buy {
        personal: true,
        ..Buy::default()
    };
    let (_, event) = buy(bench.store(), friend, &personal).await;
    bench.event(&event).await;
    bench.run().await;
    assert_eq!(
        bench.rewards().await,
        [(friend, "canceled".to_string(), Some("promo".to_string()))]
    );
    assert!(bench.core.days().is_empty());

    switch(
        bench.store(),
        serde_json::json!({ "model": "gift", "skip_promo": false }),
    )
    .await;
    let other = bench.friend_of(referrer).await;
    let (_, event) = buy(bench.store(), other, &personal).await;
    bench.event(&event).await;
    bench.run().await;
    assert_eq!(bench.core.days().len(), 1);
    assert_eq!(bench.state(other).await.unwrap().0, "issued");
    bench.close().await;
}

#[tokio::test]
async fn пополнения_и_докупки_не_считаются_покупкой() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    for kind in [OrderKind::TopUp, OrderKind::Module] {
        let (_, event) = buy(
            bench.store(),
            friend,
            &Buy {
                kind,
                ..Buy::default()
            },
        )
        .await;
        bench.event(&event).await;
    }
    let (_, free) = buy(
        bench.store(),
        friend,
        &Buy {
            provider: providers::MANUAL,
            amount: Amount::new(0, PayCurrency::Usd),
            promo: true,
            ..Buy::default()
        },
    )
    .await;
    bench.event(&free).await;
    assert!(bench.rewards().await.is_empty());
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(bench.core.days().len(), 1);
    bench.close().await;
}

#[tokio::test]
async fn звёзды_считаются_оплатой() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    let (_, event) = buy(
        bench.store(),
        friend,
        &Buy {
            provider: providers::STARS,
            amount: Amount::new(350, PayCurrency::Xtr),
            ..Buy::default()
        },
    )
    .await;
    bench.event(&event).await;
    bench.run().await;
    assert_eq!(bench.core.days().len(), 1);
    bench.close().await;
}

#[tokio::test]
async fn с_баланса_считаются_только_свои_деньги() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let referrer = client(bench.store()).await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    let from_balance = Buy {
        provider: providers::BALANCE,
        ..Buy::default()
    };

    let saver = bench.friend_of(referrer).await;
    topped_up(bench.store(), saver, LedgerKind::TopUp).await;
    let (_, event) = buy(bench.store(), saver, &from_balance).await;
    bench.event(&event).await;
    assert_eq!(bench.state(saver).await.unwrap().0, "waiting");

    let lucky = bench.friend_of(referrer).await;
    topped_up(bench.store(), lucky, LedgerKind::Contest).await;
    let (_, event) = buy(bench.store(), lucky, &from_balance).await;
    bench.event(&event).await;
    assert_eq!(bench.state(lucky).await, None);
    bench.buys(lucky).await;
    assert_eq!(bench.state(lucky).await.unwrap().0, "waiting");

    let refunder = bench.friend_of(referrer).await;
    topped_up(bench.store(), refunder, LedgerKind::TopUp).await;
    bench
        .sql(
            "UPDATE payments SET status = 'refunded' WHERE client_id = $1",
            refunder.0,
        )
        .await;
    let (_, event) = buy(bench.store(), refunder, &from_balance).await;
    bench.event(&event).await;
    assert_eq!(bench.state(refunder).await, None);

    bench.run().await;
    assert_eq!(bench.core.days().len(), 2);
    bench.close().await;
}

#[tokio::test]
async fn перенесённые_платежи_считаются_прошлыми_покупками() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let referrer = client(bench.store()).await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    let mut friends = Vec::new();
    for (kind, status, paid) in [
        ("new", "paid", true),
        ("topup", "paid", true),
        ("module", "refunded", true),
        ("renewal", "paid", false),
    ] {
        let friend = bench.friend_of(referrer).await;
        let mut conn = bench.store().conn().await.unwrap();
        sqlx::query(
            "WITH o AS (INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor, created_at) \
               VALUES ($1, $2, 'fulfilled', '{\"type\": \"imported\", \"source\": \"old\", \"old_id\": \"1\", \"label\": null}', \
               '{}', 'USD', 0, now() - interval '1 year') RETURNING id) \
             INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, paid_at, created_at) \
             SELECT id, $1, 'stars', 300, 'XTR', $3, CASE WHEN $4 THEN now() - interval '1 year' END, \
               now() - interval '1 year' FROM o",
        )
        .bind(friend.0)
        .bind(kind)
        .bind(status)
        .bind(paid)
        .execute(conn.conn())
        .await
        .unwrap();
        friends.push(friend);
    }
    days(bench.store()).await;
    for friend in &friends {
        bench.buys(*friend).await;
    }
    ReferralModule
        .run_task(&bench.ctx, SETTLE_TASK)
        .await
        .unwrap();
    assert!(bench.rewards().await.is_empty());
    assert!(bench.core.days().is_empty());
    assert_eq!(bench.percents(referrer).await, usd(0));
    bench.close().await;
}

#[tokio::test]
async fn продление_перенесённой_подписки_не_первая_покупка() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let referrer = client(bench.store()).await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    for (trial, expected) in [(false, None), (true, Some("waiting"))] {
        let friend = bench.friend_of(referrer).await;
        let held = subscription(bench.store(), friend, "paid", None, 1).await;
        if trial {
            let earlier = order(
                bench.store(),
                friend,
                OrderKind::Trial,
                PurchaseIntent::Trial,
                quote(usd(0), false, false),
            )
            .await;
            let mut conn = bench.store().conn().await.unwrap();
            sqlx::query("UPDATE orders SET subscription_id = $2 WHERE id = $1")
                .bind(earlier.id.0)
                .bind(held.0)
                .execute(conn.conn())
                .await
                .unwrap();
        }
        let (_, event) = buy(
            bench.store(),
            friend,
            &Buy {
                kind: OrderKind::Renewal,
                ..Buy::default()
            },
        )
        .await;
        let DomainEvent::PaymentPaid { order_id, .. } = &event else {
            panic!("ждали оплату");
        };
        let mut conn = bench.store().conn().await.unwrap();
        sqlx::query("UPDATE orders SET subscription_id = $2 WHERE id = $1")
            .bind(order_id.0)
            .bind(held.0)
            .execute(conn.conn())
            .await
            .unwrap();
        drop(conn);
        bench.event(&event).await;
        assert_eq!(
            bench
                .state(friend)
                .await
                .map(|(status, _)| status)
                .as_deref(),
            expected
        );
    }
    bench.close().await;
}

#[tokio::test]
async fn оплаты_до_включения_подарка_не_дают() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    let (_, late) = buy(bench.store(), friend, &Buy::default()).await;
    let silent = bench.friend_of(referrer).await;
    buy(bench.store(), silent, &Buy::default()).await;
    days(bench.store()).await;
    bench.event(&late).await;
    for _ in 0..2 {
        ReferralModule
            .run_task(&bench.ctx, SETTLE_TASK)
            .await
            .unwrap();
    }
    assert!(bench.rewards().await.is_empty());
    assert_eq!(bench.percents(referrer).await, usd(600));
    bench.buys(friend).await;
    bench.buys(silent).await;
    bench.run().await;
    assert!(bench.rewards().await.is_empty());
    assert!(bench.core.days().is_empty());
    assert_eq!(bench.percents(referrer).await, usd(600));
    bench.close().await;
}

#[tokio::test]
async fn переключение_туда_и_обратно_не_смешивает_модели() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, first) = bench.pair().await;
    let target = subscription(bench.store(), referrer, "paid", None, 10).await;
    days(bench.store()).await;
    let (_, event) = buy(bench.store(), first, &Buy::default()).await;
    let silent = bench.friend_of(referrer).await;
    buy(bench.store(), silent, &Buy::default()).await;
    let waiting = bench.friend_of(referrer).await;
    bench.buys(waiting).await;
    percent(bench.store()).await;

    bench.event(&event).await;
    ReferralModule
        .run_task(&bench.ctx, SETTLE_TASK)
        .await
        .unwrap();
    assert_eq!(bench.percents(referrer).await, usd(0));
    assert_eq!(bench.state(first).await.unwrap().0, "issued");
    assert_eq!(bench.state(waiting).await.unwrap().0, "issued");
    assert_eq!(bench.state(silent).await, None);
    assert_eq!(
        bench
            .core
            .days()
            .iter()
            .filter(|d| d.0 == target && d.1 == 30)
            .count(),
        2
    );

    let later = bench.friend_of(referrer).await;
    bench.buys(later).await;
    bench.buys(first).await;
    assert_eq!(bench.percents(referrer).await, usd(600));
    assert_eq!(bench.state(later).await, None);

    days(bench.store()).await;
    bench.buys(later).await;
    bench.buys(first).await;
    ReferralModule
        .run_task(&bench.ctx, SETTLE_TASK)
        .await
        .unwrap();
    assert_eq!(bench.percents(referrer).await, usd(600));
    assert_eq!(bench.core.days().len(), 2);
    let mut conn = bench.store().conn().await.unwrap();
    let rows: Vec<(String, DateTime<Utc>)> =
        sqlx::query_as("SELECT model, since FROM referral_terms ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap();
    let models: Vec<&str> = rows.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(models, ["gift", "percent", "gift"]);
    assert_eq!(terms::enabled_at(&mut conn).await.unwrap(), Some(rows[2].1));
    drop(conn);
    switch(
        bench.store(),
        serde_json::json!({ "model": "gift", "gift": { "kind": "days", "days": 7 } }),
    )
    .await;
    let mut conn = bench.store().conn().await.unwrap();
    assert_eq!(terms::enabled_at(&mut conn).await.unwrap(), Some(rows[2].1));
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn подарок_ждёт_подписку_и_выдаётся_позже() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let (referrer, friend) = bench.pair().await;
    days(bench.store()).await;
    bench.buys(friend).await;
    bench.run().await;
    bench.run().await;
    assert_eq!(
        bench.state(friend).await.unwrap(),
        ("waiting".to_string(), Some("no_subscription".to_string()))
    );
    assert_eq!(bench.told(TEMPLATE_REWARD_WAITING), 1);
    assert_eq!(bench.told(TEMPLATE_REWARD), 0);
    let shown = overview(&bench.ctx, referrer).await.unwrap();
    assert_eq!(
        shown.gift.as_ref().map(|g| (g.received, g.waiting)),
        Some((0, 1))
    );

    let target = subscription(bench.store(), referrer, "trial", None, 2).await;
    bench
        .sql(
            "UPDATE subscriptions SET status = 'disabled' WHERE id = $1",
            target.0,
        )
        .await;
    bench.run().await;
    assert!(bench.core.days().is_empty());
    bench
        .sql(
            "UPDATE subscriptions SET status = 'active' WHERE id = $1",
            target.0,
        )
        .await;
    ReferralModule
        .run_task(&bench.ctx, SETTLE_TASK)
        .await
        .unwrap();
    assert_eq!(bench.core.days()[0].0, target);
    assert_eq!(bench.state(friend).await.unwrap().0, "issued");
    assert_eq!(bench.told(TEMPLATE_REWARD), 1);
    assert_eq!(bench.told(TEMPLATE_REWARD_WAITING), 1);
    let shown = overview(&bench.ctx, referrer).await.unwrap();
    assert_eq!(shown.levels, [0, 0, 0]);
    let gift = shown.gift.unwrap();
    assert_eq!(
        (gift.kind, gift.days, gift.plan, gift.skip_promo),
        ("days", 30, None, true)
    );
    assert_eq!((gift.received, gift.waiting), (1, 0));
    bench.close().await;
}

#[tokio::test]
async fn тариф_достаётся_тому_у_кого_нет_платной_подписки() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let prize = tariff(bench.store(), "Премиум").await;
    let other = tariff(bench.store(), "Базовый").await;
    tariff_gift(bench.store(), prize).await;
    for held in [None, Some(("trial", 2)), Some(("paid", -3))] {
        let (referrer, friend) = bench.pair().await;
        if let Some((kind, left)) = held {
            subscription(bench.store(), referrer, kind, Some(other), left).await;
        }
        bench.buys(friend).await;
        bench.run().await;
        let grants = bench.core.grants();
        let (grant, _) = grants.last().unwrap();
        assert_eq!(grant.client_id, referrer);
        assert_eq!(grant.module, ModuleId::Referral);
        assert_eq!(grant.target, GrantTarget::Auto);
        assert!(matches!(
            grant.spec,
            GrantSpec::Tariff { tariff_id, days: 14, .. } if tariff_id == prize
        ));
        assert_eq!(bench.state(friend).await.unwrap().0, "issued");
    }
    assert_eq!(bench.core.grants().len(), 3);
    assert!(bench.core.days().is_empty());
    let told = bench.core.notifications();
    assert_eq!(
        told.last().unwrap().1.params,
        serde_json::json!({ "days": 14, "plan": "Премиум" })
    );
    bench.close().await;
}

#[tokio::test]
async fn тариф_не_меняет_действующую_подписку() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let prize = tariff(bench.store(), "Премиум").await;
    let other = tariff(bench.store(), "Базовый").await;
    tariff_gift(bench.store(), prize).await;

    let (same, friend) = bench.pair().await;
    let held = subscription(bench.store(), same, "paid", Some(prize), 5).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((held, 14))
    );

    let (single, friend) = bench.pair().await;
    let held = subscription(bench.store(), single, "paid", Some(other), 5).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((held, 14))
    );
    let told = bench.core.notifications();
    assert_eq!(
        told.last().unwrap().1.params,
        serde_json::json!({ "days": 14, "plan": null })
    );

    let (unknown, friend) = bench.pair().await;
    let held = subscription(bench.store(), unknown, "manual", None, 5).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((held, 14))
    );
    assert!(bench.core.grants().is_empty());

    let (off, friend) = bench.pair().await;
    let held = subscription(bench.store(), off, "paid", Some(other), 5).await;
    bench
        .sql(
            "UPDATE subscriptions SET status = 'disabled' WHERE id = $1",
            held.0,
        )
        .await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.state(friend).await.unwrap(),
        ("waiting".to_string(), Some("subscription_off".to_string()))
    );

    bench.core.multi.store(true, Ordering::SeqCst);
    let (several, friend) = bench.pair().await;
    subscription(bench.store(), several, "paid", Some(other), 5).await;
    bench.buys(friend).await;
    bench.run().await;
    let grants = bench.core.grants();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].0.target, GrantTarget::New);
    assert_eq!(grants[0].0.client_id, several);
    bench.close().await;
}

#[tokio::test]
async fn занятая_категория_не_переводит_подписку_на_тариф_подарка() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let prize = tariff(bench.store(), "Премиум").await;
    let other = tariff(bench.store(), "Базовый").await;
    tariff_gift(bench.store(), prize).await;
    bench.core.multi.store(true, Ordering::SeqCst);
    let (referrer, friend) = bench.pair().await;
    let held = subscription(bench.store(), referrer, "paid", Some(other), 5).await;
    *bench.core.grant_lands.lock().unwrap() = Some(held);
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((held, 14))
    );
    assert_eq!(bench.state(friend).await.unwrap().0, "issued");
    let mut conn = bench.store().conn().await.unwrap();
    let granted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM orders WHERE kind = 'module_grant'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(granted, 0);
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn свой_тариф_продлевает_уже_подаренную_подписку() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let other = tariff(bench.store(), "Базовый").await;
    switch(bench.store(), custom_draft()).await;
    bench.core.multi.store(true, Ordering::SeqCst);
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", Some(other), 5).await;
    bench.buys(friend).await;
    bench.run().await;
    let grants = bench.core.grants();
    assert_eq!(grants.len(), 1);
    let (grant, order_id) = &grants[0];
    assert_eq!(grant.target, GrantTarget::New);
    match &grant.spec {
        GrantSpec::Custom {
            name,
            days,
            devices,
            traffic,
            squads,
        } => {
            assert_eq!((name.as_str(), *days, *devices), ("Свой тариф", 7, 2));
            assert_eq!(traffic.limit_bytes, Some(50 * sn_domain::traffic::GIB));
            assert_eq!(traffic.reset, sn_domain::traffic::TrafficReset::Month);
            assert_eq!(squads, &[SquadId(uuid::Uuid::from_u128(5))]);
        }
        other => panic!("ждали свой тариф: {other:?}"),
    }

    let second = bench.friend_of(referrer).await;
    bench.buys(second).await;
    bench.run().await;
    assert_eq!(
        bench.state(second).await.unwrap(),
        ("waiting".to_string(), Some("busy".to_string()))
    );
    let mine = subscription(bench.store(), referrer, "manual", None, 7).await;
    fulfilled(bench.store(), *order_id, mine).await;
    bench
        .sql(
            "UPDATE referral_rewards SET try_at = now() WHERE referral_id = $1",
            second.0,
        )
        .await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((mine, 7))
    );
    assert_eq!(bench.core.grants().len(), 1);

    let (lone, friend) = bench.pair().await;
    bench.core.multi.store(false, Ordering::SeqCst);
    let held = subscription(bench.store(), lone, "paid", Some(other), 5).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((held, 7))
    );
    bench.close().await;
}

async fn fulfilled(store: &Store, order_id: OrderId, subscription_id: SubscriptionId) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE orders SET status = 'fulfilled', subscription_id = $2 WHERE id = $1")
        .bind(order_id.0)
        .bind(subscription_id.0)
        .execute(conn.conn())
        .await
        .unwrap();
}

#[tokio::test]
async fn возврат_отменяет_только_невыданный_подарок() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    days(bench.store()).await;
    let (_, friend) = bench.pair().await;
    let payment = bench.buys(friend).await;
    bench.run().await;
    let event = refunded(bench.store(), payment).await;
    bench.event(&event).await;
    assert_eq!(
        bench.state(friend).await.unwrap(),
        ("canceled".to_string(), Some("refund".to_string()))
    );

    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    let payment = bench.buys(friend).await;
    bench.run().await;
    let event = refunded(bench.store(), payment).await;
    bench.event(&event).await;
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(bench.state(friend).await.unwrap().0, "issued");
    assert_eq!(bench.core.days().len(), 1);

    let early = bench.friend_of(referrer).await;
    let (payment, paid) = buy(bench.store(), early, &Buy::default()).await;
    let event = refunded(bench.store(), payment).await;
    bench.event(&event).await;
    bench.event(&paid).await;
    bench.run().await;
    assert_eq!(
        bench.state(early).await.unwrap(),
        ("canceled".to_string(), Some("refund".to_string()))
    );

    let partial = bench.friend_of(referrer).await;
    let (payment, paid) = buy(bench.store(), partial, &Buy::default()).await;
    bench.event(&paid).await;
    bench
        .sql(
            "UPDATE payments SET status = 'partially_refunded', refunded_minor = 100 WHERE id = $1",
            payment.0,
        )
        .await;
    bench
        .event(&DomainEvent::PaymentRefunded {
            payment_id: payment,
            order_id: OrderId(0),
            client_id: partial,
            amount: Amount::new(100, PayCurrency::Usd),
        })
        .await;
    bench.run().await;
    assert_eq!(bench.state(partial).await.unwrap().0, "issued");
    bench.close().await;
}

#[tokio::test]
async fn антибот_и_блокировка_не_дают_подарка() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    days(bench.store()).await;
    let (referrer, blocked_friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    let fake = bench.friend_of(referrer).await;
    antibot(
        bench.store(),
        serde_json::json!({ "mode": "block", "referral_guard": true }),
    )
    .await;
    suspect(bench.store(), fake).await;
    bench.buys(fake).await;
    assert_eq!(
        bench.state(fake).await.unwrap(),
        ("canceled".to_string(), Some("antibot".to_string()))
    );
    assert!(
        antibot_actions(bench.store(), fake)
            .await
            .contains(&"no_bonus".to_string())
    );

    let late = bench.friend_of(referrer).await;
    bench.buys(late).await;
    bench
        .sql(
            "UPDATE clients SET status = 'blocked' WHERE id = $1",
            referrer.0,
        )
        .await;
    bench.buys(blocked_friend).await;
    bench.run().await;
    for friend in [late, blocked_friend] {
        assert_eq!(
            bench.state(friend).await.unwrap(),
            ("canceled".to_string(), Some("referrer_blocked".to_string()))
        );
    }
    assert!(bench.core.days().is_empty());
    bench.close().await;
}

#[tokio::test]
async fn сбой_выдачи_не_повторяется_сам_и_повторяется_вручную() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    days(bench.store()).await;
    let (referrer, friend) = bench.pair().await;
    let target = subscription(bench.store(), referrer, "paid", None, 10).await;
    bench.core.fail_days.store(true, Ordering::SeqCst);
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(
        bench.state(friend).await.unwrap(),
        ("failed".to_string(), Some("days_failed".to_string()))
    );
    bench.core.fail_days.store(false, Ordering::SeqCst);
    bench.run().await;
    assert!(bench.core.days().is_empty());
    let (id, error) = {
        let mut conn = bench.store().conn().await.unwrap();
        let page = rewards::list(
            &mut conn,
            RewardFilter::Status(RewardStatus::Failed),
            Some(referrer),
            PageRequest::default(),
        )
        .await
        .unwrap();
        (page.items[0].reward.id, page.items[0].reward.error.clone())
    };
    assert!(error.unwrap().contains("Remnawave недоступна"));
    let done = rewards::retry(&bench.ctx, id, None).await.unwrap();
    assert_eq!(done.status, RewardStatus::Issued);
    assert_eq!(done.subscription_id, Some(target));
    assert!(rewards::retry(&bench.ctx, id, None).await.is_err());
    assert!(rewards::retry(&bench.ctx, id + 100, None).await.is_err());
    assert_eq!(bench.core.days().len(), 1);

    let second = bench.friend_of(referrer).await;
    bench.buys(second).await;
    {
        let mut conn = bench.store().conn().await.unwrap();
        sqlx::query("ALTER TABLE referral_rewards DISABLE TRIGGER referral_rewards_touch")
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query(
            "UPDATE referral_rewards SET status = 'issuing', updated_at = now() - interval '20 minutes' \
             WHERE referral_id = $1",
        )
        .bind(second.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    bench.run().await;
    assert_eq!(
        bench.state(second).await.unwrap(),
        ("failed".to_string(), Some("interrupted".to_string()))
    );
    assert_eq!(bench.core.days().len(), 1);
    bench.close().await;
}

#[tokio::test]
async fn одновременные_задачи_выдают_подарок_один_раз() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    days(bench.store()).await;
    let (referrer, friend) = bench.pair().await;
    subscription(bench.store(), referrer, "paid", None, 10).await;
    bench.buys(friend).await;
    bench.core.slow_days_ms.store(200, Ordering::SeqCst);
    let (a, b, c) = tokio::join!(
        rewards::run(&bench.ctx, 50),
        rewards::run(&bench.ctx, 50),
        rewards::run(&bench.ctx, 50),
    );
    let issued = a.unwrap().issued + b.unwrap().issued + c.unwrap().issued;
    assert_eq!(issued, 1);
    assert_eq!(bench.core.days().len(), 1);
    assert_eq!(bench.told(TEMPLATE_REWARD), 1);
    bench.close().await;
}

#[tokio::test]
async fn заказ_на_проверке_и_отказы_ядра() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let prize = tariff(bench.store(), "Премиум").await;
    tariff_gift(bench.store(), prize).await;
    let (_, friend) = bench.pair().await;
    let payment = bench.buys(friend).await;
    bench
        .sql(
            "UPDATE orders SET status = 'review' WHERE id = (SELECT order_id FROM payments WHERE id = $1)",
            payment.0,
        )
        .await;
    bench.run().await;
    assert_eq!(
        bench.state(friend).await.unwrap(),
        ("waiting".to_string(), Some("order_review".to_string()))
    );
    bench
        .sql(
            "UPDATE orders SET status = 'fulfilled' WHERE id = (SELECT order_id FROM payments WHERE id = $1)",
            payment.0,
        )
        .await;
    bench
        .sql(
            "UPDATE referral_rewards SET try_at = now() WHERE referral_id = $1",
            friend.0,
        )
        .await;
    for (code, status, reason) in [
        ("grant.unavailable", "waiting", "unavailable"),
        ("grant.no_squads", "failed", "no_squads"),
    ] {
        bench.core.refuse(Some(GrantRefusal::new(code, "отказ")));
        bench.run().await;
        assert_eq!(
            bench.state(friend).await.unwrap(),
            (status.to_string(), Some(reason.to_string()))
        );
        bench
            .sql(
                "UPDATE referral_rewards SET try_at = now() WHERE referral_id = $1",
                friend.0,
            )
            .await;
    }

    let (blocked, friend) = bench.pair().await;
    bench
        .core
        .refuse(Some(GrantRefusal::new("grant.client_blocked", "отказ")));
    bench.buys(friend).await;
    bench.run().await;
    assert_eq!(bench.state(friend).await.unwrap().0, "canceled");
    bench.core.refuse(None);

    let second = bench.friend_of(blocked).await;
    bench.buys(second).await;
    bench
        .sql(
            "UPDATE tariffs SET deleted_at = now() WHERE id = $1",
            prize.0,
        )
        .await;
    bench.run().await;
    assert_eq!(
        bench.state(second).await.unwrap(),
        ("failed".to_string(), Some("tariff_missing".to_string()))
    );
    let held = subscription(bench.store(), blocked, "paid", None, 0).await;
    let third = bench.friend_of(blocked).await;
    bench.buys(third).await;
    bench.run().await;
    assert_eq!(
        bench.core.days().last().map(|d| (d.0, d.1)),
        Some((held, 14))
    );
    let mut conn = bench.store().conn().await.unwrap();
    let mut current = terms::current(&mut conn).await.unwrap();
    assert!(
        !terms::refresh_name(&mut conn, &mut current.gift)
            .await
            .unwrap()
    );
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn настройки_подарка_проверяются_и_пишутся_в_журнал() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let ready = tariff(bench.store(), "Премиум").await;
    let bare = tariff(bench.store(), "Пустой").await;
    bench
        .sql("DELETE FROM tariff_squads WHERE tariff_id = $1", bare.0)
        .await;
    let custom = |patch: serde_json::Value| {
        let mut draft = custom_draft();
        for (key, value) in patch.as_object().unwrap() {
            draft["gift"][key] = value.clone();
        }
        draft
    };
    for bad in [
        serde_json::json!({ "model": "gift", "gift": { "kind": "days", "days": 0 } }),
        serde_json::json!({ "model": "gift", "gift": { "kind": "days", "days": 366 } }),
        serde_json::json!({ "model": "gift", "gift": { "kind": "tariff", "tariff_id": 9999, "days": 30 } }),
        serde_json::json!({ "model": "gift", "gift": { "kind": "tariff", "tariff_id": bare, "days": 30 } }),
        serde_json::json!({ "model": "gift", "gift": { "kind": "tariff", "tariff_id": ready, "days": 0 } }),
        custom(serde_json::json!({ "name": "   " })),
        custom(serde_json::json!({ "name": "я".repeat(101) })),
        custom(serde_json::json!({ "days": 3651 })),
        custom(serde_json::json!({ "devices": 101 })),
        custom(serde_json::json!({ "traffic_gb": 1_000_001 })),
        custom(serde_json::json!({ "squads": [] })),
    ] {
        let draft: TermsDraft = serde_json::from_value(bad.clone()).unwrap();
        let mut tx = bench.store().begin().await.unwrap();
        let saved = terms::save(&mut tx, &draft, None).await;
        assert!(matches!(saved, Err(ModuleError::Invalid(_))), "{bad}");
        tx.rollback().await.unwrap();
    }
    days(bench.store()).await;
    days(bench.store()).await;
    tariff_gift(bench.store(), ready).await;
    switch(
        bench.store(),
        custom(serde_json::json!({ "traffic_gb": 0 })),
    )
    .await;
    percent(bench.store()).await;
    let mut conn = bench.store().conn().await.unwrap();
    let kept = terms::current(&mut conn).await.unwrap();
    assert_eq!(kept.model, Model::Percent);
    match &kept.gift {
        Gift::Custom {
            traffic_gb,
            traffic_reset,
            ..
        } => {
            assert_eq!(*traffic_gb, None);
            assert_eq!(*traffic_reset, sn_domain::traffic::TrafficReset::NoReset);
        }
        other => panic!("ждали свой тариф: {other:?}"),
    }
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'referral.model'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(logged, 4);
    drop(conn);
    bench.close().await;
}

#[test]
fn подарок_подписывается_на_обоих_языках() {
    let days = Gift::Days { days: 21 };
    let plan = Gift::Tariff {
        tariff_id: TariffId(3),
        name: "Премиум".into(),
        days: 30,
    };
    assert_eq!(days.label(), "21\u{a0}день к подписке");
    assert_eq!(plan.label(), "«Премиум» на 30\u{a0}дней");
    assert!(plan.same_plan(&Gift::Tariff {
        tariff_id: TariffId(3),
        name: "Старое имя".into(),
        days: 5
    }));
    assert!(!plan.same_plan(&days));
    assert_eq!(RewardFilter::parse(None), Some(RewardFilter::All));
    assert_eq!(
        RewardFilter::parse(Some("failed")),
        Some(RewardFilter::Status(RewardStatus::Failed))
    );
    assert_eq!(RewardFilter::parse(Some("что-то")), None);
}
