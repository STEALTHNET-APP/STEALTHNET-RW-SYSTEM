use super::money::scene;
use super::*;
use sn_store::testing::test_store;

#[tokio::test]
async fn счета_оплаты_брошенные_и_ошибки() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let seed = &s.seed;
    let order: i64 = seed
        .scalar(&format!(
            "SELECT min(id) FROM orders WHERE client_id = {}",
            s.a
        ))
        .await;
    seed.exec(&format!(
        "INSERT INTO payments (order_id, client_id, provider, pay_method, amount_minor, currency, status, created_at, failure_reason) \
           VALUES ({order}, {a}, 'yookassa', 'sbp', 25000, 'RUB', 'failed', '2026-03-07 10:00+00', 'Карта отклонена'); \
         INSERT INTO payments (order_id, client_id, provider, pay_method, amount_minor, currency, status, created_at, expires_at) \
           VALUES ({order}, {a}, 'yookassa', 'sbp', 25000, 'RUB', 'pending', '2026-03-07 11:00+00', '2026-03-08 11:00+00'); \
         INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, created_at) \
           VALUES ({order}, {a}, 'yookassa', 25000, 'RUB', 'canceled', '2026-03-09 11:00+00')",
        a = s.a
    ))
    .await;
    let r = ctx_report(&db.store, "payments", month(3, Compare::None)).await;
    assert_eq!(value(&r, "invoices"), 5.0);
    let invoices = metric(&r, "invoices");
    assert_eq!(invoices.title, "Оплаченные счета");
    assert_eq!(invoices.beside.as_deref(), Some("из 8 счетов"));
    assert_eq!(invoices.note.as_deref(), Some("из 8 счетов"));
    assert_eq!(value(&r, "paid_share"), 62.5);
    assert_eq!(value(&r, "abandoned"), 2.0);
    assert_eq!(value(&r, "failed"), 1.0);
    assert_eq!(value(&r, "time_to_pay"), 180.0);
    let rows = table(&r, "invoices");
    let yk = rows.iter().find(|r| r.0 == "ЮKassa").unwrap();
    assert_eq!(yk.1[0], Some(75_000.0));
    assert_eq!(yk.1[2], Some(2.0));
    assert_eq!(yk.1[3], Some(5.0));
    assert_eq!(yk.1[5], Some(2.0));
    assert_eq!(yk.1[6], Some(1.0));
    let errors = table(&r, "failed");
    assert_eq!(errors[0], ("Карта отклонена".to_string(), vec![Some(1.0)]));
    let q = filtered(month(3, Compare::None), |q| {
        q.provider = Some("platega".into())
    });
    let r = ctx_report(&db.store, "payments", q).await;
    assert_eq!(value(&r, "invoices"), 1.0);
    assert_eq!(value(&r, "provider_refunds"), 10_000.0);
}

#[tokio::test]
async fn итог_по_платёжкам_считается_из_сумм_а_сравнение_по_оплаченным() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let seed = &s.seed;
    let order: i64 = seed
        .scalar(&format!(
            "SELECT min(id) FROM orders WHERE client_id = {}",
            s.a
        ))
        .await;
    seed.exec(&format!(
        "INSERT INTO payments (order_id, client_id, provider, pay_method, amount_minor, currency, status, created_at) \
           SELECT {order}, {a}, 'yookassa', 'sbp', 25000, 'RUB', 'canceled', '2026-03-07 10:00+00' FROM generate_series(1, 3); \
         INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, created_at) \
           SELECT {order}, {a}, 'yookassa', 25000, 'RUB', 'canceled', '2026-02-07 10:00+00' FROM generate_series(1, 4)",
        a = s.a
    ))
    .await;
    let r = ctx_report(&db.store, "payments", month(3, Compare::Prev)).await;
    assert_eq!(value(&r, "invoices"), 5.0);
    assert_eq!(metric(&r, "invoices").prev, Some(1.0));
    let rows = table(&r, "invoices");
    let total = table_total(&r, "invoices").unwrap();
    for i in [0, 2, 3, 5, 6, 8, 9] {
        let sum: f64 = rows.iter().filter_map(|r| r.1[i]).sum();
        assert_eq!(total[i], Some(sum), "столбец {i}");
    }
    assert_eq!(total[1], Some(100.0));
    assert_eq!(total[2..5], [Some(5.0), Some(8.0), Some(62.5)]);
    assert_eq!(total[7], metric(&r, "time_to_pay").value);
    assert_eq!(table_total(&r, "failed"), None);
    let q = filtered(month(3, Compare::None), |q| {
        q.provider = Some("platega".into());
        q.tariff = Some(s.pro);
    });
    let r = ctx_report(&db.store, "payments", q).await;
    assert_eq!(table_total(&r, "invoices"), None);
    assert_eq!(
        metric(&r, "invoices").note.as_deref(),
        Some("из 1 счёта · без фильтра по тарифу")
    );
}

#[tokio::test]
async fn выручка_платёжек_сходится_с_деньгами_до_копейки() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    s.seed
        .buy(Buy {
            client: s.c,
            kind: "topup",
            at: utc(2026, 3, 28, 9),
            days: 0,
            total: 7_000,
            provider: "manual",
            amount: 7_000,
            ..Buy::default()
        })
        .await;
    let (_, late) = s
        .seed
        .buy(Buy {
            client: s.c,
            kind: "topup",
            at: utc(2026, 3, 1, 9),
            days: 0,
            total: 11_000,
            amount: 11_000,
            ..Buy::default()
        })
        .await;
    s.seed
        .exec(&format!(
            "UPDATE payments SET created_at = '2026-02-27 09:00+00' WHERE id = {late}"
        ))
        .await;
    let money = ctx_report(&db.store, "money", month(3, Compare::None)).await;
    let pay = ctx_report(&db.store, "payments", month(3, Compare::None)).await;
    let total = table_total(&pay, "invoices").unwrap();
    assert_eq!(Some(value(&money, "revenue")), total[0]);
    let rows = table(&pay, "invoices");
    let manual = rows.iter().find(|r| r.0 == "Вручную").unwrap();
    assert_eq!(manual.1[0], Some(7_000.0));
    assert_eq!(manual.1[2..], [None; 8]);
    let sum: f64 = rows.iter().filter_map(|r| r.1[0]).sum();
    assert_eq!(total[0], Some(sum));
}

#[tokio::test]
async fn перенесённые_оплаты_есть_в_выручке_но_не_в_счетах() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let client = seed.client(utc(2026, 1, 5, 10), "bot", None).await;
    let mark = r#"UPDATE payments SET provider_payload = '{"imported": {"source": "old", "old_id": "1"}}' WHERE id = "#;
    for (at, amount) in [(utc(2026, 2, 3, 9), 40_000), (utc(2026, 3, 3, 9), 50_000)] {
        let (_, id) = seed
            .buy(Buy {
                client,
                kind: "renewal",
                at,
                days: 0,
                total: amount,
                amount,
                ..Buy::default()
            })
            .await;
        seed.exec(&format!("{mark}{id}")).await;
    }
    let feb = ctx_report(&db.store, "payments", month(2, Compare::None)).await;
    assert_eq!(metric(&feb, "invoices").value, None);
    assert_eq!(metric(&feb, "invoices").beside, None);
    assert_eq!(
        metric(&feb, "invoices").note.as_deref(),
        Some("оплаты за период перенесены из прежней панели, счетов у них нет")
    );
    assert_eq!(metric(&feb, "paid_share").value, None);
    assert_eq!(metric(&feb, "abandoned").value, None);
    let rows = table(&feb, "invoices");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1[0], Some(40_000.0));
    assert_eq!(rows[0].1[2..], [None; 8]);

    seed.buy(Buy {
        client,
        kind: "renewal",
        at: utc(2026, 3, 9, 9),
        days: 0,
        total: 10_000,
        amount: 10_000,
        ..Buy::default()
    })
    .await;
    let march = ctx_report(&db.store, "payments", month(3, Compare::None)).await;
    assert_eq!(value(&march, "invoices"), 1.0);
    assert_eq!(value(&march, "paid_share"), 100.0);
    let rows = table(&march, "invoices");
    assert_eq!(rows[0].1[0], Some(60_000.0));
    assert_eq!(rows[0].1[3], Some(1.0));
    match &metric(&march, "invoices").detail {
        Detail::Table { note, .. } => {
            assert!(note.as_deref().unwrap().contains("из прежней панели"))
        }
        other => panic!("{other:?}"),
    }
    let money = ctx_report(&db.store, "money", month(3, Compare::None)).await;
    assert_eq!(value(&money, "revenue"), 60_000.0);
}
