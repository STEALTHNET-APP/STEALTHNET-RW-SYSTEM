use super::money::scene;
use super::*;
use crate::catalog::analytics::lists::{ListQuery, page};
use crate::catalog::analytics::metric::Days;
use crate::catalog::analytics::query::Step;
use crate::catalog::testing::{TestCore, context};
use sn_store::testing::test_store;

fn days(r: &TabReport) -> &Days {
    match &metric(r, "days").detail {
        Detail::Days(found) => found,
        other => panic!("{other:?}"),
    }
}

fn stepped(query: TabQuery, step: Step) -> TabQuery {
    filtered(query, |q| q.step = Some(step))
}

async fn busy(db: &Store) -> super::money::Scene {
    let s = scene(db.clone()).await;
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
    s
}

#[tokio::test]
async fn одно_число_выручки_на_главной_в_деньгах_по_дням_и_платёжках() {
    let Some(db) = test_store().await else {
        return;
    };
    busy(&db.store).await;
    let march = || month(3, Compare::None);
    let money = ctx_report(&db.store, "money", march()).await;
    let daily = ctx_report(&db.store, "days", march()).await;
    let pay = ctx_report(&db.store, "payments", march()).await;
    let home = {
        let mut conn = db.store.conn().await.unwrap();
        conn.subscriptions()
            .dashboard_in(utc(2026, 3, 30, 20), Currency::Rub, msk())
            .await
            .unwrap()
    };
    let expected = 186_000.0;
    assert_eq!(value(&money, "revenue"), expected);
    assert_eq!(days(&daily).total[0], Some(expected));
    assert_eq!(table_total(&pay, "invoices").unwrap()[0], Some(expected));
    assert_eq!(home.revenue_30d_minor as f64, expected);
}

#[tokio::test]
async fn по_дням_сходится_с_другими_вкладками() {
    let Some(db) = test_store().await else {
        return;
    };
    busy(&db.store).await;
    for step in [Step::Day, Step::Week, Step::Month] {
        let q = || stepped(month(3, Compare::None), step);
        let daily = ctx_report(&db.store, "days", q()).await;
        let money = ctx_report(&db.store, "money", q()).await;
        let people = ctx_report(&db.store, "clients", q()).await;
        let kept = ctx_report(&db.store, "retention", q()).await;
        let table = days(&daily);
        assert_eq!(table.total[0], metric(&money, "revenue").value);
        assert_eq!(table.total[2], metric(&money, "check").value);
        assert_eq!(table.total[3], metric(&people, "registrations").value);
        assert_eq!(table.total[4], metric(&people, "trials").value);
        assert_eq!(table.total[7], metric(&kept, "churned").value);
        let renewed: f64 = ["on_time", "late"]
            .iter()
            .filter_map(|key| match &metric(&kept, key).detail {
                Detail::Bars { bars, .. } => Some(bars),
                _ => None,
            })
            .next()
            .map(|bars| bars[0].value + bars[1].value)
            .unwrap();
        assert_eq!(table.total[6], Some(renewed));
        match &metric(&money, "revenue").detail {
            Detail::Series { points, .. } => {
                let back: Vec<(NaiveDate, Option<f64>)> = table
                    .rows
                    .iter()
                    .rev()
                    .map(|r| (r.from, r.cells[0]))
                    .collect();
                let line: Vec<(NaiveDate, Option<f64>)> =
                    points.iter().map(|p| (p.at, Some(p.value))).collect();
                assert_eq!(back, line);
            }
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn строки_идут_от_последней_а_незаконченный_день_не_портит_среднее() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let a = seed.client(utc(2026, 4, 13, 9), "bot", None).await;
    for (d, amount) in [(13, 20_000), (14, 10_000), (14, 30_000), (15, 90_000)] {
        seed.buy(Buy {
            client: a,
            kind: "topup",
            at: utc(2026, 4, d, 9),
            days: 0,
            total: amount,
            amount,
            ..Buy::default()
        })
        .await;
    }
    let q = TabQuery {
        from: Some(day(2026, 4, 13)),
        to: Some(day(2026, 4, 15)),
        compare: Some(Compare::Prev),
        ..TabQuery::default()
    };
    let r = ctx_report(&db.store, "days", q).await;
    let table = days(&r);
    let seen: Vec<(NaiveDate, bool)> = table.rows.iter().map(|r| (r.from, r.live)).collect();
    assert_eq!(
        seen,
        [
            (day(2026, 4, 15), true),
            (day(2026, 4, 14), false),
            (day(2026, 4, 13), false)
        ]
    );
    assert_eq!(
        table.total[..3],
        [Some(150_000.0), Some(4.0), Some(37_500.0)]
    );
    let average = table.average.as_ref().unwrap();
    assert_eq!(average[..3], [Some(30_000.0), Some(1.5), Some(20_000.0)]);
    assert_eq!(table.rows[0].cells[7], None);
    assert_eq!(table.rows[2].cells[3], Some(1.0));
    assert_eq!(average[3], Some(0.5));
    assert_eq!(table.total[5], Some(1.0));
    assert_eq!(table.rows[2].cells[5], Some(1.0));

    let file = super::super::days::workbook(&r).unwrap();
    assert_eq!(&file[..2], b"PK");

    let single = TabQuery {
        from: Some(day(2026, 4, 15)),
        to: Some(day(2026, 4, 15)),
        ..TabQuery::default()
    };
    let r = ctx_report(&db.store, "days", single).await;
    assert_eq!(days(&r).rows.len(), 1);
    assert_eq!(days(&r).average, None);
}

#[tokio::test]
async fn год_показывается_по_дням_целиком() {
    let Some(db) = test_store().await else {
        return;
    };
    let year = TabQuery {
        from: Some(day(2025, 4, 15)),
        to: Some(day(2026, 4, 15)),
        ..TabQuery::default()
    };
    let r = ctx_report(&db.store, "days", stepped(year.clone(), Step::Day)).await;
    assert_eq!(days(&r).rows.len(), 366);
    assert_eq!(r.range.step, Step::Day);
    let r = ctx_report(&db.store, "days", year.clone()).await;
    assert_eq!(r.range.step, Step::Month);
    let r = ctx_report(&db.store, "money", stepped(year, Step::Day)).await;
    assert_eq!(r.range.step, Step::Week);
}

#[tokio::test]
async fn списки_за_числами_платёжек_совпадают_с_числами() {
    let Some(db) = test_store().await else {
        return;
    };
    busy(&db.store).await;
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let r = ctx_report(&db.store, "payments", month(3, Compare::None)).await;
    let Detail::Table { columns, rows, .. } = &metric(&r, "invoices").detail else {
        panic!("нет таблицы");
    };
    let mut seen = 0;
    for row in rows {
        let link = row.list.as_ref().unwrap();
        for (i, column) in columns.iter().enumerate() {
            let (Some(set), Some(value)) = (column.list, row.cells[i]) else {
                continue;
            };
            if value <= 0.0 {
                continue;
            }
            let q = ListQuery {
                set: set.into(),
                slice: link.slice.clone(),
                from: link.from,
                to: link.to,
                ..ListQuery::default()
            };
            let found = page(&ctx, &owner(), &q, now()).await.unwrap();
            if column.title == "Выручка" {
                let sum: i64 = found.items.iter().filter_map(|x| x.amount).sum();
                assert_eq!(sum as f64, value, "{} {}", row.label, column.title);
            } else {
                assert_eq!(found.total as f64, value, "{} {}", row.label, column.title);
            }
            seen += 1;
        }
    }
    assert!(seen > 4, "{seen}");
}

#[tokio::test]
async fn список_за_числом_дня_совпадает_с_числом() {
    let Some(db) = test_store().await else {
        return;
    };
    busy(&db.store).await;
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let r = ctx_report(&db.store, "days", month(3, Compare::None)).await;
    let table = days(&r);
    let mut seen = 0;
    for (i, column) in table.columns.iter().enumerate() {
        let Some(list) = &column.list else { continue };
        for row in &table.rows {
            let q = ListQuery {
                set: list.set.clone(),
                from: Some(row.from),
                to: Some(row.to),
                ..ListQuery::default()
            };
            let found = page(&ctx, &owner(), &q, now()).await.unwrap();
            if i == 0 {
                let sum: i64 = found.items.iter().filter_map(|x| x.amount).sum();
                assert_eq!(
                    Some(sum as f64),
                    row.cells[0],
                    "{} {}",
                    column.title,
                    row.from
                );
            } else {
                assert_eq!(
                    Some(found.total as f64),
                    row.cells[i],
                    "{} {}",
                    column.title,
                    row.from
                );
            }
            seen += found.total;
        }
    }
    assert!(seen > 10, "{seen}");
}
