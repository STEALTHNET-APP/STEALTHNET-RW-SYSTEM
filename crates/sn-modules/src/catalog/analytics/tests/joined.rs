use super::*;
use crate::catalog::testing::{TestCore, context};
use crate::catalog::utm::links::{LinksQuery, page};
use sn_domain::ids::ClientId;
use sn_store::testing::test_store;

const TABLES: [(&str, &str); 6] = [
    ("analytics_spans", "order_id"),
    ("analytics_islands", "client_id, seq"),
    ("analytics_terms", "client_id, number"),
    ("analytics_clients", "client_id"),
    ("analytics_payments", "payment_id"),
    ("analytics_attempts", "payment_id"),
];

struct Joined {
    guest: i64,
    owner: i64,
    order: i64,
    payment: i64,
}

async fn tables(seed: &Seed) -> Vec<Value> {
    let mut conn = seed.store.conn().await.unwrap();
    let mut out = Vec::new();
    for (table, order) in TABLES {
        out.push(
            sqlx::query_scalar(&format!(
                "SELECT jsonb_build_object('{table}', COALESCE(jsonb_agg(to_jsonb(t) ORDER BY {order}), '[]')) \
                 FROM {table} t"
            ))
            .fetch_one(conn.conn())
            .await
            .unwrap(),
        );
    }
    out
}

async fn settle(seed: &Seed) {
    let mut sql = String::new();
    for table in ["orders", "payments", "clients"] {
        sql.push_str(&format!(
            "ALTER TABLE {table} DISABLE TRIGGER {table}_touch; \
             UPDATE {table} SET updated_at = now() - interval '2 hours'; \
             ALTER TABLE {table} ENABLE TRIGGER {table}_touch; "
        ));
    }
    seed.exec(&sql).await;
}

async fn stale(seed: &Seed) {
    seed.exec("UPDATE analytics_state SET refreshed_at = now() - interval '1 minute'")
        .await;
}

async fn hand_over(seed: &Seed, guest: i64, owner: i64) {
    let mut tx = seed.store.begin().await.unwrap();
    tx.guest_purchases()
        .hand_over(ClientId(guest), ClientId(owner), None, Utc::now())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn paid_client(seed: &Seed, client: i64, tariff: i64, month: u32, date: u32) -> (i64, i64) {
    let subscription = seed.subscription(client, "paid", Some(tariff)).await;
    seed.exec(&format!(
        "UPDATE subscriptions SET first_connected_at = '2026-{month:02}-{date:02} 12:00+00' WHERE id = {subscription}"
    ))
    .await;
    seed.buy(Buy {
        client,
        subscription: Some(subscription),
        at: utc(2026, month, date, 9),
        tariff: Some(tariff),
        total: 30_000,
        amount: 30_000,
        ..Buy::default()
    })
    .await
}

async fn guest_order(seed: &Seed, owner_bought: bool, between: i64) -> Joined {
    let category = seed.category("Основные").await;
    let tariff = seed.tariff(category, "Старт").await;
    let owner = seed
        .client(utc(2026, 1, 10, 9), "bot", Some(("vk", "winter")))
        .await;
    if owner_bought {
        paid_client(seed, owner, tariff, 1, 10).await;
    }
    seed.exec(&format!(
        "WITH made AS (INSERT INTO clients (registration_source, created_at) \
           SELECT 'bot', '2026-02-01 09:00+00' FROM generate_series(1, {between}) RETURNING id) \
         INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor, created_at, paid_at) \
         SELECT id, 'new', 'fulfilled', '{{}}', '{{\"days\": 30}}', 'RUB', 30000, \
           '2026-02-01 09:00+00', '2026-02-01 09:00+00' FROM made"
    ))
    .await;
    let guest = seed.client(utc(2026, 3, 5, 9), "web", None).await;
    let (order, payment) = paid_client(seed, guest, tariff, 3, 5).await;
    seed.exec(
        "INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"') \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value; \
         INSERT INTO utm_links (title, source, campaign) VALUES ('Зима', 'vk', 'winter')",
    )
    .await;
    Joined {
        guest,
        owner,
        order,
        payment,
    }
}

async fn refresh(seed: &Seed) -> spans::Refreshed {
    spans::refresh(&seed.store, Currency::Rub, None)
        .await
        .unwrap()
}

async fn same_as_full(seed: &Seed) {
    let found = tables(seed).await;
    let done = spans::refresh(&seed.store, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    assert!(done.full);
    for (found, full) in found.iter().zip(tables(seed).await) {
        assert_eq!(*found, full);
    }
}

#[tokio::test]
async fn присоединённый_гостевой_заказ_не_ломает_аналитику_и_метки() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let j = guest_order(&seed, true, 0).await;
    assert!(refresh(&seed).await.full);
    assert_eq!(
        seed.scalar(&format!(
            "SELECT client_id FROM analytics_spans WHERE order_id = {}",
            j.order
        ))
        .await,
        j.guest
    );
    settle(&seed).await;
    hand_over(&seed, j.guest, j.owner).await;
    stale(&seed).await;

    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let query = TabQuery {
        from: Some(day(2026, 3, 1)),
        to: Some(day(2026, 3, 31)),
        ..TabQuery::default()
    };
    let report = crate::catalog::analytics::report(&ctx, "money", &query, now())
        .await
        .unwrap();
    assert!(!report.preparing);
    stale(&seed).await;
    let links = page(
        &ctx,
        &LinksQuery {
            from: Some(day(2026, 1, 1)),
            to: Some(day(2026, 3, 31)),
        },
        now(),
        false,
    )
    .await
    .unwrap();
    assert!(!links.preparing);
    assert_eq!(links.links.len(), 1);
    assert_eq!(links.links[0].stats.paid, 1);
    assert_eq!(links.links[0].stats.revenue_all, 60_000);

    assert_eq!(
        seed.scalar(&format!(
            "SELECT client_id FROM analytics_spans WHERE order_id = {}",
            j.order
        ))
        .await,
        j.owner
    );
    assert_eq!(
        seed.scalar(&format!(
            "SELECT count(*) FROM analytics_payments WHERE payment_id = {} AND client_id = {}",
            j.payment, j.owner
        ))
        .await,
        1
    );
    for (table, _) in TABLES {
        assert_eq!(
            seed.scalar(&format!(
                "SELECT count(*) FROM {table} WHERE client_id = {}",
                j.guest
            ))
            .await,
            0,
            "{table}"
        );
    }
    let before = tables(&seed).await;
    assert!(!refresh(&seed).await.full);
    assert_eq!(tables(&seed).await, before);
    same_as_full(&seed).await;
}

#[tokio::test]
async fn возвращённый_после_присоединения_заказ_уходит_и_у_прежнего_владельца() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let j = guest_order(&seed, true, 0).await;
    assert!(refresh(&seed).await.full);
    settle(&seed).await;
    hand_over(&seed, j.guest, j.owner).await;
    seed.exec(&format!(
        "UPDATE orders SET status = 'refunded' WHERE id = {}; \
         UPDATE payments SET status = 'refunded', refunded_minor = amount_minor WHERE id = {}",
        j.order, j.payment
    ))
    .await;
    assert!(!refresh(&seed).await.full);
    assert_eq!(
        seed.scalar(&format!(
            "SELECT count(*) FROM analytics_spans WHERE order_id = {}",
            j.order
        ))
        .await,
        0
    );
    same_as_full(&seed).await;
}

#[tokio::test]
async fn прежний_владелец_убирается_раньше_записи_новых_при_большом_пересчёте() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let j = guest_order(&seed, true, 4_100).await;
    assert!(refresh(&seed).await.full);
    hand_over(&seed, j.guest, j.owner).await;
    let done = refresh(&seed).await;
    assert!(!done.full);
    assert_eq!(done.clients, 4_102);
    same_as_full(&seed).await;
}

#[tokio::test]
async fn новый_владелец_без_своих_покупок_получает_оплату_и_подключение() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let j = guest_order(&seed, false, 0).await;
    assert!(refresh(&seed).await.full);
    settle(&seed).await;
    hand_over(&seed, j.guest, j.owner).await;
    assert!(!refresh(&seed).await.full);
    assert_eq!(
        seed.scalar(&format!(
            "SELECT count(*) FROM analytics_clients WHERE client_id = {} \
             AND first_paid_at IS NOT NULL AND first_island_at IS NOT NULL",
            j.owner
        ))
        .await,
        1
    );
    same_as_full(&seed).await;
}
