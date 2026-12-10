use super::*;
use crate::catalog::analytics::lists::{BUYERS_SET, ListQuery, needs_clients, page};
use crate::catalog::analytics::metric::TOTAL;
use crate::catalog::testing::{TestCore, context};
use sn_store::testing::test_store;

async fn sent(seed: &Seed, text: &str, rule: Option<i64>, day: &str, reached: i64) -> i64 {
    let rule_id = rule.map_or("NULL".to_string(), |r| r.to_string());
    let rest = if rule.is_some() {
        format!("'{day}'::date, 1, 'ru'")
    } else {
        "NULL::date, NULL::int, NULL".into()
    };
    seed.scalar(&format!(
        "WITH b AS (INSERT INTO broadcasts (text, audience, status, rule_id, rule_day, rule_version, rule_locale) \
             SELECT '{text}', '{{\"kind\": \"all\"}}'::jsonb, 'done', {rule_id}::bigint, {rest} RETURNING id), \
           s AS (INSERT INTO broadcast_sales (broadcast_id, reached, before_buyers, first_at, last_at, settled, counted_at) \
             SELECT id, {reached}, 0, '{day} 09:00+00', '{day} 10:00+00', true, '{day} 12:00+00' FROM b) \
         SELECT id FROM b"
    ))
    .await
}

async fn sold(seed: &Seed, broadcast: i64, client: i64, at: DateTime<Utc>, amount: i64) -> i64 {
    let (_, payment) = seed
        .buy(Buy {
            client,
            at,
            total: amount,
            amount,
            ..Buy::default()
        })
        .await;
    seed.exec(&format!(
        "INSERT INTO broadcast_purchases (payment_id, broadcast_id, client_id, touched_at) \
         VALUES ({payment}, {broadcast}, {client}, now())"
    ))
    .await;
    payment
}

#[tokio::test]
async fn покупки_после_рассылок_видны_за_период_с_итогом_и_списком() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let r = ctx_report(&db.store, "retention", month(3, Compare::None)).await;
    assert!(r.metric("broadcasts").is_none());

    let mut people = Vec::new();
    for _ in 0..4 {
        people.push(seed.client(utc(2026, 1, 4, 10), "bot", None).await);
    }
    let rule = seed
        .scalar(
            "INSERT INTO auto_broadcasts (trigger, amount, unit, text) VALUES ('expired', 1, 'days', 'Вернитесь') RETURNING id",
        )
        .await;
    let news = sent(&seed, "<b>Новые</b> страны", None, "2026-03-05", 200).await;
    sent(&seed, "Тихая", None, "2026-03-20", 50).await;
    let one = sent(&seed, "Вернитесь", Some(rule), "2026-03-10", 30).await;
    let two = sent(&seed, "Вернитесь", Some(rule), "2026-03-11", 20).await;
    let old = sent(&seed, "Февраль", None, "2026-02-05", 10).await;
    sold(&seed, news, people[0], utc(2026, 3, 6, 9), 30_000).await;
    sold(&seed, news, people[0], utc(2026, 3, 7, 9), 10_000).await;
    let returned = sold(&seed, news, people[1], utc(2026, 3, 7, 9), 20_000).await;
    sold(&seed, one, people[2], utc(2026, 3, 11, 9), 15_000).await;
    sold(&seed, two, people[2], utc(2026, 3, 12, 9), 5_000).await;
    sold(&seed, old, people[3], utc(2026, 2, 6, 9), 90_000).await;
    seed.exec(&format!(
        "UPDATE payments SET status = 'partially_refunded', refunded_minor = 5000 WHERE id = {returned}"
    ))
    .await;

    let r = ctx_report(&db.store, "retention", month(3, Compare::Prev)).await;
    let m = metric(&r, "broadcasts");
    assert_eq!(m.value, Some(3.0));
    assert_eq!(m.prev, Some(1.0));
    let Detail::Table { rows, total, .. } = &m.detail else {
        panic!("ожидалась таблица");
    };
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.label.as_str(), r.cells.clone()))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("Тихая", vec![Some(50.0), Some(0.0), Some(0.0)]),
            ("Новые страны", vec![Some(200.0), Some(2.0), Some(55_000.0)]),
            (
                "Подписка закончилась и не продлена",
                vec![Some(50.0), Some(1.0), Some(20_000.0)]
            ),
        ]
    );
    assert!(rows[0].list.is_none());
    assert_eq!(rows[1].sub.as_deref(), Some("5 марта 2026"));
    assert_eq!(
        rows[2].sub.as_deref(),
        Some("Авторассылка, через 1 день после окончания")
    );
    let total = total.as_ref().unwrap();
    assert_eq!(total.label, TOTAL);
    assert_eq!(total.cells, vec![Some(300.0), Some(3.0), Some(75_000.0)]);

    let ctx = context(&db.store, &TestCore::new(&db.store), Currency::Rub);
    let ask = |slice: String| ListQuery {
        set: BUYERS_SET.into(),
        slice: Some(slice),
        from: Some(day(2026, 3, 1)),
        to: Some(day(2026, 3, 31)),
        ..ListQuery::default()
    };
    let found = page(&ctx, &owner(), &ask(format!("once:{news}")), now())
        .await
        .unwrap();
    assert_eq!(found.total, 2);
    assert_eq!(found.items[0].client_id, people[1]);
    assert_eq!(found.items[0].amount, Some(15_000));
    assert_eq!(found.items[1].amount, Some(40_000));
    let found = page(&ctx, &owner(), &ask(format!("rule:{rule}")), now())
        .await
        .unwrap();
    assert_eq!(found.total, 1);
    assert_eq!(found.items[0].amount, Some(20_000));
    let found = page(&ctx, &owner(), &ask(format!("once:{old}")), now())
        .await
        .unwrap();
    assert_eq!(found.total, 0);
    assert_eq!(
        rows[1].list.as_ref().and_then(|l| l.slice.clone()),
        Some(format!("once:{news}"))
    );
    assert!(
        page(&ctx, &owner(), &ask("once:сто".into()), now())
            .await
            .is_err()
    );
    assert!(needs_clients(BUYERS_SET));
    let blind = principal(AdminRole::Admin, Some(1), &[Permission::Money]);
    assert!(
        page(&ctx, &blind, &ask(format!("once:{news}")), now())
            .await
            .is_err()
    );
    db.cleanup().await;
}
