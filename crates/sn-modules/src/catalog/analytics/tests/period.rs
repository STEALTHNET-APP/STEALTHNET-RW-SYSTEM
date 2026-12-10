use super::super::data_since;
use super::*;
use sn_store::testing::test_store;

async fn since(seed: &Seed) -> Option<NaiveDate> {
    spans::refresh(&seed.store, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    let mut conn = seed.store.conn().await.unwrap();
    data_since(&mut conn, msk()).await.unwrap()
}

#[tokio::test]
async fn всё_время_начинается_с_первого_клиента_оплаты_или_расхода() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    assert_eq!(since(&seed).await, None);

    let client = seed.client(utc(2026, 3, 10, 22), "bot", None).await;
    assert_eq!(since(&seed).await, Some(day(2026, 3, 11)));

    seed.buy(Buy {
        client,
        at: utc(2026, 3, 5, 9),
        total: 30_000,
        amount: 30_000,
        ..Buy::default()
    })
    .await;
    assert_eq!(since(&seed).await, Some(day(2026, 3, 5)));

    seed.exec(
        "INSERT INTO server_finance_payments (title, amount_minor, currency, panel_currency, paid_at) \
         VALUES ('Домен', 1000, 'RUB', 'RUB', '2026-02-20 22:30+00')",
    )
    .await;
    assert_eq!(since(&seed).await, Some(day(2026, 2, 21)));

    seed.exec(
        "WITH l AS (INSERT INTO utm_links (title, source) VALUES ('Радио', 'radio') RETURNING id) \
         INSERT INTO utm_spends (link_id, spent_on, amount_minor, currency) \
         SELECT id, '2026-02-01', 5000, 'RUB' FROM l",
    )
    .await;
    assert_eq!(since(&seed).await, Some(day(2026, 2, 1)));
    db.cleanup().await;
}

#[test]
fn десять_лет_подряд_открываются_а_больше_нет() {
    let long = |from| TabQuery {
        from: Some(from),
        compare: Some(Compare::None),
        ..TabQuery::default()
    };
    let all = range(&long(day(2016, 4, 18)), msk(), now()).unwrap();
    assert_eq!(all.dates.days(), 3_650);
    assert!(all.labels().len() <= 122, "{}", all.labels().len());
    assert!(range(&long(day(2015, 1, 1)), msk(), now()).is_err());
}
