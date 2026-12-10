use super::money::scene;
use super::*;
use crate::catalog::testing::TestCore;
use crate::context::HostingPayment;
use sn_domain::payment::{PaymentFee, ProviderFee, ProviderFees};
use sn_store::testing::test_store;
use std::collections::{BTreeMap, HashMap};

fn fee(percent: u32, fixed_minor: i64, methods: &[(&str, u32)]) -> ProviderFees {
    let mut fees = ProviderFees::default();
    fees.set(
        Currency::Rub,
        ProviderFee {
            base: Some(PaymentFee {
                percent,
                fixed_minor,
            }),
            methods: methods
                .iter()
                .map(|(code, p)| (code.to_string(), *p))
                .collect::<BTreeMap<_, _>>(),
        },
    );
    fees
}

fn cells(r: &TabReport, key: &str, label: &str) -> Vec<Option<f64>> {
    table(r, key)
        .into_iter()
        .find(|(name, _)| name == label)
        .unwrap_or_else(|| panic!("нет строки {label}"))
        .1
}

fn note(r: &TabReport) -> Option<String> {
    match &metric(r, "margin").detail {
        Detail::Table { note, .. } => note.clone(),
        _ => None,
    }
}

fn parts(r: &TabReport) -> Vec<(String, Option<f64>)> {
    match &metric(r, "margin").detail {
        Detail::Table { rows, .. } => rows
            .iter()
            .flat_map(|r| &r.children)
            .map(|c| (c.label.clone(), c.cells[0]))
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn комиссия_считается_с_суммы_и_с_каждой_оплаты() {
    let one = PaymentFee {
        percent: 350,
        fixed_minor: 1_000,
    };
    assert_eq!(one.charged(100_000, 2), 5_500);
    assert_eq!(one.charged(0, 0), 0);
    let small = PaymentFee {
        percent: 275,
        fixed_minor: 0,
    };
    assert_eq!(small.charged(1_999, 1), 55);
}

#[tokio::test]
async fn прибыль_вычитает_комиссии_платёжек() {
    let Some(db) = test_store().await else {
        return;
    };
    scene(db.store.clone()).await;
    let core = TestCore::new(&db.store);
    let plain = ctx_report_with(&db.store, "economy", month(3, Compare::Prev), core.as_ref()).await;
    assert_eq!(metric(&plain, "margin").title, "Прибыль");
    assert_eq!(value(&plain, "margin"), 177_000.0);
    assert!(parts(&plain).is_empty());
    assert_eq!(
        note(&plain).as_deref(),
        Some("Комиссия не указана и не вычтена: ЮKassa.")
    );

    *core.fees.lock().unwrap() = HashMap::from([
        ("yookassa".to_string(), fee(350, 0, &[("sbp", 70)])),
        ("platega".to_string(), fee(1_000, 500, &[])),
        ("stars".to_string(), fee(5_000, 0, &[])),
        ("balance".to_string(), fee(5_000, 0, &[])),
    ]);
    let r = ctx_report_with(&db.store, "economy", month(3, Compare::Prev), core.as_ref()).await;
    assert_eq!(cells(&r, "margin", "Выручка")[0], Some(179_000.0));
    let charged = parts(&r);
    assert_eq!(charged.len(), 2);
    assert_eq!(charged[0].1, Some(-10_400.0));
    assert_eq!(charged[1], ("ЮKassa".to_string(), Some(-525.0)));
    let fees = cells(&r, "margin", "Комиссии платёжек");
    assert_eq!(fees[0], Some(-10_925.0));
    assert_eq!(fees[2], Some(-10_400.0));
    assert_eq!(value(&r, "margin"), 166_075.0);
    assert_eq!(metric(&r, "margin").prev, Some(88_600.0));
    assert_eq!(table_total(&r, "margin").unwrap()[..1], [Some(166_075.0)]);
    assert_eq!(note(&r), None);
}

#[tokio::test]
async fn нулевая_комиссия_считается_указанной() {
    let Some(db) = test_store().await else {
        return;
    };
    scene(db.store.clone()).await;
    let core = TestCore::new(&db.store);
    *core.fees.lock().unwrap() = HashMap::from([("yookassa".to_string(), fee(0, 0, &[]))]);
    let r = ctx_report_with(&db.store, "economy", month(3, Compare::None), core.as_ref()).await;
    assert_eq!(note(&r), None);
    assert_eq!(value(&r, "margin"), 177_000.0);
    assert_eq!(metric(&r, "margin").prev, None);
}

#[tokio::test]
async fn прибыль_по_месяцам_сходится_с_прибылью_месяца() {
    let Some(db) = test_store().await else {
        return;
    };
    scene(db.store.clone()).await;
    let core = TestCore::new(&db.store);
    *core.fees.lock().unwrap() = HashMap::from([("yookassa".to_string(), fee(350, 100, &[]))]);
    *core.hosting.lock().unwrap() = vec![
        HostingPayment {
            at: utc(2026, 2, 28, 22),
            amount_minor: 40_000,
            provider: "Хостер".into(),
        },
        HostingPayment {
            at: utc(2026, 1, 10, 10),
            amount_minor: 7_000,
            provider: "Хостер".into(),
        },
    ];
    let march = ctx_report_with(&db.store, "economy", month(3, Compare::None), core.as_ref()).await;
    let april = ctx_report_with(&db.store, "economy", month(4, Compare::None), core.as_ref()).await;
    let rows = table(&april, "profit_months");
    let names: Vec<&str> = rows.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        ["Апрель 2026", "Март 2026", "Февраль 2026", "Январь 2026"]
    );
    assert_eq!(rows[1].1[2], Some(value(&march, "margin")));
    assert_eq!(rows[0].1[2], Some(value(&april, "margin")));
    assert_eq!(rows[1].1[2], Some(134_175.0));
    assert_eq!(rows[3].1[2], Some(-7_000.0));
    let sum: f64 = rows.iter().filter_map(|(_, c)| c[2]).sum();
    assert_eq!(table_total(&april, "profit_months").unwrap()[2], Some(sum));
    assert_eq!(value(&april, "profit_months"), sum);
}
