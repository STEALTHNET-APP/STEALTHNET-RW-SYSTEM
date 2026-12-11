use super::sales::{self, Sales, Source};
use super::tests::{admin, context_with, json_of, owner, tg_client};
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::ids::ClientId;
use sn_domain::money::Currency;
use sn_store::testing::test_store;
use sn_store::{Db, Store};
use std::sync::Arc;
use tower::ServiceExt;

struct Pay {
    kind: &'static str,
    provider: &'static str,
    currency: &'static str,
    minor: i64,
    refunded: i64,
}

const CARD: Pay = Pay {
    kind: "new",
    provider: "yookassa",
    currency: "USD",
    minor: 500,
    refunded: 0,
};

async fn pay(store: &Store, client: ClientId, days_ago: f64, pay: Pay) -> i64 {
    let mut conn = store.conn().await.unwrap();
    let order: i64 = sqlx::query_scalar(
        "INSERT INTO orders (client_id, kind, status, intent, quote, total_minor, currency) \
         VALUES ($1, $2, 'paid', '{}'::jsonb, '{\"lines\": []}'::jsonb, $3, 'USD') RETURNING id",
    )
    .bind(client.0)
    .bind(pay.kind)
    .bind(pay.minor)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    let status = if pay.refunded >= pay.minor {
        "refunded"
    } else if pay.refunded > 0 {
        "partially_refunded"
    } else {
        "paid"
    };
    sqlx::query_scalar(
        "INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, refunded_minor, paid_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() - make_interval(secs => $8 * 86400)) RETURNING id",
    )
    .bind(order)
    .bind(client.0)
    .bind(pay.provider)
    .bind(pay.minor)
    .bind(pay.currency)
    .bind(status)
    .bind(pay.refunded)
    .bind(days_ago)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn rule(store: &Store) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "INSERT INTO auto_broadcasts (trigger, amount, unit, text) VALUES ('expired', 1, 'days', 'Вернитесь') RETURNING id",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn broadcast(store: &Store, days_ago: f64, status: &str, rule: Option<i64>) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "INSERT INTO broadcasts (text, audience, status, started_at, finished_at, rule_id, rule_day, rule_version, rule_locale) \
         VALUES ('Привет', '{\"kind\": \"all\"}'::jsonb, $1, now() - make_interval(secs => $2 * 86400), \
           CASE WHEN $1 = 'done' THEN now() - make_interval(secs => $2 * 86400) END, $3, \
           CASE WHEN $3::bigint IS NOT NULL THEN (now() - make_interval(secs => $2 * 86400))::date END, \
           CASE WHEN $3::bigint IS NOT NULL THEN 1 END, \
           CASE WHEN $3::bigint IS NOT NULL THEN 'ru' END) RETURNING id",
    )
    .bind(status)
    .bind(days_ago)
    .bind(rule)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn got(store: &Store, id: i64, client: ClientId, channel: &str, days_ago: f64, state: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO broadcast_recipients (broadcast_id, client_id, channel, chat_id, email, unsubscribe, state, done_at) \
         VALUES ($1, $2, $3, CASE WHEN $3 = 'bot' THEN $2 END, \
           CASE WHEN $3 = 'email' THEN 'c' || $2 || '@example.com' END, \
           CASE WHEN $3 = 'email' THEN gen_random_uuid() END, $5, now() - make_interval(secs => $4 * 86400))",
    )
    .bind(id)
    .bind(client.0)
    .bind(channel)
    .bind(days_ago)
    .bind(state)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn once(store: &Store, id: i64) -> Option<Sales> {
    let mut conn = store.conn().await.unwrap();
    sales::once(&mut conn, &[id], Currency::Usd)
        .await
        .unwrap()
        .first()
        .map(|found| found.sales)
}

async fn settled(store: &Store, id: i64) -> bool {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT settled FROM broadcast_sales WHERE broadcast_id = $1")
        .bind(id)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn оплаты_за_семь_дней_считаются_получателям_и_без_лишнего() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let mut people = Vec::new();
    for chat in 0..9 {
        people.push(tg_client(store, 7000 + chat).await);
    }
    let id = broadcast(store, 20.0, "done", None).await;
    for client in &people[..8] {
        got(store, id, *client, "bot", 20.0, "sent").await;
    }
    got(store, id, people[0], "email", 19.9, "sent").await;
    got(store, id, people[8], "bot", 20.0, "blocked").await;
    pay(store, people[0], 19.0, CARD).await;
    pay(
        store,
        people[0],
        14.0,
        Pay {
            refunded: 200,
            ..CARD
        },
    )
    .await;
    pay(store, people[1], 12.9, CARD).await;
    pay(store, people[2], 21.0, CARD).await;
    pay(
        store,
        people[3],
        18.0,
        Pay {
            refunded: 500,
            ..CARD
        },
    )
    .await;
    pay(
        store,
        people[4],
        18.0,
        Pay {
            provider: "balance",
            ..CARD
        },
    )
    .await;
    pay(
        store,
        people[5],
        18.0,
        Pay {
            currency: "XTR",
            minor: 90,
            ..CARD
        },
    )
    .await;
    pay(
        store,
        people[6],
        18.0,
        Pay {
            kind: "trial",
            ..CARD
        },
    )
    .await;
    pay(store, people[7], 30.0, CARD).await;
    pay(store, people[8], 18.0, CARD).await;
    assert_eq!(once(store, id).await, None);
    sales::refresh(store).await.unwrap();
    assert_eq!(
        once(store, id).await,
        Some(Sales {
            reached: 8,
            buyers: 2,
            before: 1,
            revenue: Some(800),
            counting: false,
        })
    );
    assert!(settled(store, id).await);
    let mut conn = store.conn().await.unwrap();
    let list = sales::buyers(&mut conn, Source::Once(id), None, 0)
        .await
        .unwrap();
    assert_eq!(list.total, 2);
    let sums: Vec<(i64, Option<i64>, Option<i64>)> = list
        .items
        .iter()
        .map(|b| (b.client_id, b.amount, b.stars))
        .collect();
    assert_eq!(
        sums,
        vec![
            (people[0].0, Some(800), None),
            (people[5].0, Some(0), Some(90)),
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn одна_оплата_достаётся_последней_рассылке_в_любом_порядке_подсчёта() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 7100).await;
    let late = broadcast(store, 3.0, "done", None).await;
    let early = broadcast(store, 5.0, "done", None).await;
    got(store, late, client, "bot", 3.0, "sent").await;
    got(store, early, client, "bot", 5.0, "sent").await;
    pay(store, client, 4.0, CARD).await;
    pay(store, client, 2.0, Pay { minor: 700, ..CARD }).await;
    sales::refresh(store).await.unwrap();
    for _ in 0..2 {
        let (a, b) = (
            once(store, early).await.unwrap(),
            once(store, late).await.unwrap(),
        );
        assert_eq!((a.buyers, a.revenue), (1, Some(500)));
        assert_eq!((b.buyers, b.revenue), (1, Some(700)));
        assert_eq!((a.before, b.before), (0, 1));
        assert!(a.counting && b.counting);
        sales::refresh(store).await.unwrap();
    }
    let newest = broadcast(store, 2.5, "done", None).await;
    got(store, newest, client, "bot", 2.5, "sent").await;
    sales::refresh(store).await.unwrap();
    assert_eq!(once(store, late).await.unwrap().buyers, 0);
    assert_eq!(once(store, newest).await.unwrap().revenue, Some(700));
    db.cleanup().await;
}

#[tokio::test]
async fn свежая_рассылка_пересчитывается_а_старая_закрывается() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 7200).await;
    let fresh = broadcast(store, 1.0, "sending", None).await;
    let old = broadcast(store, 40.0, "done", None).await;
    let draft = broadcast(store, 1.0, "draft", None).await;
    got(store, fresh, client, "bot", 1.0, "sent").await;
    got(store, old, client, "bot", 40.0, "sent").await;
    assert_eq!(sales::refresh(store).await.unwrap(), 2);
    assert!(once(store, fresh).await.unwrap().counting);
    assert!(settled(store, old).await);
    assert!(!settled(store, fresh).await);
    assert_eq!(once(store, draft).await, None);
    let paid = pay(store, client, 0.5, CARD).await;
    assert_eq!(sales::refresh(store).await.unwrap(), 1);
    assert_eq!(once(store, fresh).await.unwrap().revenue, Some(500));
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "UPDATE payments SET status = 'refunded', refunded_minor = amount_minor WHERE id = $1",
    )
    .bind(paid)
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let after = once(store, fresh).await.unwrap();
    assert_eq!((after.buyers, after.revenue), (0, Some(0)));
    db.cleanup().await;
}

#[tokio::test]
async fn правило_складывает_свои_дни_и_отдельно_последний_месяц() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let rule = rule(store).await;
    let a = tg_client(store, 7300).await;
    let b = tg_client(store, 7301).await;
    let first = broadcast(store, 60.0, "done", Some(rule)).await;
    let second = broadcast(store, 10.0, "done", Some(rule)).await;
    got(store, first, a, "bot", 60.0, "sent").await;
    got(store, second, a, "bot", 10.0, "sent").await;
    got(store, second, b, "bot", 10.0, "sent").await;
    pay(store, a, 59.0, CARD).await;
    pay(store, a, 9.0, CARD).await;
    sales::refresh(store).await.unwrap();
    let mut conn = store.conn().await.unwrap();
    let found = sales::rules(&mut conn, Currency::Usd).await.unwrap();
    assert_eq!(found.len(), 1);
    let pick = |s: Sales| (s.reached, s.buyers, s.revenue);
    assert_eq!(pick(found[0].total), (3, 1, Some(1000)));
    assert_eq!(pick(found[0].recent), (2, 1, Some(500)));
    assert_eq!(once(store, first).await, None);
    let all = sales::buyers(&mut conn, Source::Rule(rule), None, 0)
        .await
        .unwrap();
    assert_eq!(all.items[0].amount, Some(1000));
    let month = sales::buyers(&mut conn, Source::Rule(rule), Some(30), 0)
        .await
        .unwrap();
    assert_eq!(month.items[0].amount, Some(500));
    db.cleanup().await;
}

#[tokio::test]
async fn отчёт_за_период_называет_правило_про_трафик_по_его_порогу() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let client = tg_client(store, 7350).await;
    let mut conn = store.conn().await.unwrap();
    let traffic: i64 = sqlx::query_scalar(
        "INSERT INTO auto_broadcasts (trigger, amount, unit, percent, text) \
         VALUES ('traffic_low', 0, 'days', 85, 'Трафик заканчивается') RETURNING id",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let expired = rule(store).await;
    for (id, days_ago) in [(traffic, 20.0), (expired, 10.0)] {
        let sent = broadcast(store, days_ago, "done", Some(id)).await;
        got(store, sent, client, "bot", days_ago, "sent").await;
        pay(store, client, days_ago - 1.0, CARD).await;
    }
    sales::refresh(store).await.unwrap();
    let mut conn = store.conn().await.unwrap();
    let now = chrono::Utc::now();
    let span = sales::Span {
        from: now - chrono::Duration::days(30),
        to: now,
    };
    let rows = sales::period(&mut conn, span, Currency::Usd, |_| String::new())
        .await
        .unwrap();
    let seen: Vec<(Source, &str, Option<&str>, i64, i64)> = rows
        .iter()
        .map(|r| {
            (
                r.source,
                r.label.as_str(),
                r.sub.as_deref(),
                r.buyers,
                r.revenue,
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                Source::Rule(traffic),
                "Заканчивается трафик",
                Some("Авторассылка, когда израсходовано 85% трафика"),
                1,
                500
            ),
            (
                Source::Rule(expired),
                "Подписка закончилась и не продлена",
                Some("Авторассылка, через 1 день после окончания"),
                1,
                500
            ),
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn выручка_видна_с_правом_деньги_а_список_с_правом_на_клиентов() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let client = tg_client(store, 7400).await;
    let id = broadcast(store, 2.0, "done", None).await;
    got(store, id, client, "bot", 2.0, "sent").await;
    pay(store, client, 1.0, CARD).await;
    sales::refresh(store).await.unwrap();
    let ctx = context_with(store, None, None);
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx);
    let ask = |uri: String, who: AdminPrincipal| {
        Request::builder()
            .uri(format!("/broadcast{uri}"))
            .extension(who)
            .body(Body::empty())
            .unwrap()
    };
    let full = router
        .clone()
        .oneshot(ask(format!("/sales?ids={id}"), admin(AdminRole::Owner)))
        .await
        .unwrap();
    let full = json_of(full).await;
    assert_eq!(full["items"][0]["revenue"], 500);
    assert_eq!(full["items"][0]["buyers"], 1);
    let denied = router
        .clone()
        .oneshot(ask(format!("/sales?ids={id}"), admin(AdminRole::Support)))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let mut limited = admin(AdminRole::Support);
    limited.api_key = Some(1);
    limited.permissions = vec![Permission::Broadcast];
    let seen = router
        .clone()
        .oneshot(ask(format!("/sales?ids={id}"), limited.clone()))
        .await
        .unwrap();
    let seen = json_of(seen).await;
    assert_eq!(seen["money"], false);
    assert_eq!(seen["items"][0]["buyers"], 1);
    assert!(seen["items"][0].get("revenue").is_none());
    let list = router
        .clone()
        .oneshot(ask(format!("/sales/buyers?broadcast={id}"), limited))
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::FORBIDDEN);
    db.cleanup().await;
}
