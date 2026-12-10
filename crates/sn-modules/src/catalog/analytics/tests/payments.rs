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
async fn выручка_платёжек_отличается_от_денег_на_ручные_оплаты_и_счета_прошлого_периода() {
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
    assert_eq!(
        value(&money, "revenue") - total[0].unwrap(),
        7_000.0 + 11_000.0
    );
}
