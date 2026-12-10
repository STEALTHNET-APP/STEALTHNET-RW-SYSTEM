use super::super::metric::{BTotal, Column, Row, Unit};
use super::super::sources::{SourceStat, stats};
use super::money::scene;
use super::*;
use sn_store::testing::test_store;

const LABEL: Option<(&str, &str)> = Some(("blogger", "osen"));

impl Seed {
    async fn comer(&self, utm: Option<(&str, &str)>) -> i64 {
        self.client(utc(2026, 3, 5, 10), "bot", utm).await
    }

    async fn trial(&self, client: i64) -> i64 {
        self.buy(Buy {
            client,
            kind: "trial",
            at: utc(2026, 3, 5, 11),
            ..Buy::default()
        })
        .await;
        self.subscription(client, "trial", None).await
    }

    async fn paid(&self, client: i64, tariff: i64) -> i64 {
        let sub = self.subscription(client, "paid", Some(tariff)).await;
        self.buy(Buy {
            client,
            subscription: Some(sub),
            kind: "new",
            at: utc(2026, 3, 6, 9),
            tariff: Some(tariff),
            total: 30_000,
            amount: 30_000,
            ..Buy::default()
        })
        .await;
        sub
    }

    async fn set(&self, sub: i64, fields: &str) {
        self.exec(&format!(
            "UPDATE subscriptions SET first_connected_at = '2026-03-05 12:00+00', {fields} WHERE id = {sub}"
        ))
        .await;
    }
}

const LATER: &str = "expire_at = '2026-05-01 12:00+00'";
const PAST: &str = "expire_at = '2026-04-10 12:00+00'";

async fn march(db: &Store) -> Vec<SourceStat> {
    spans::refresh(db, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    stats(
        db,
        utc(2026, 2, 28, 21),
        utc(2026, 3, 31, 21),
        now(),
        &Filters::default(),
    )
    .await
    .unwrap()
}

fn live(found: &[SourceStat], source: &str) -> (i64, i64, i64, i64) {
    let x = found.iter().find(|x| x.source_key == source).unwrap();
    (x.connected, x.trial_live, x.paid, x.paid_live)
}

#[tokio::test]
async fn действуют_только_подключившиеся_с_пробной_подпиской_на_сегодня() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    for fields in [
        LATER,
        "expire_at = NULL",
        PAST,
        "expire_at = '2026-05-01 12:00+00', ended_at = '2026-04-01 12:00+00'",
        "expire_at = '2026-05-01 12:00+00', status = 'disabled'",
    ] {
        let client = seed.comer(LABEL).await;
        let sub = seed.trial(client).await;
        seed.set(sub, fields).await;
    }
    let away = seed.comer(LABEL).await;
    let sub = seed.trial(away).await;
    seed.exec(&format!(
        "UPDATE subscriptions SET {LATER} WHERE id = {sub}"
    ))
    .await;
    assert_eq!(live(&march(&db.store).await, "blogger"), (5, 2, 0, 0));
}

#[tokio::test]
async fn активные_только_оплатившие_с_платной_подпиской_без_отсрочки() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let cat = seed.category("Основные").await;
    let tariff = seed.tariff(cat, "Старт").await;
    let mut subs = Vec::new();
    for fields in [
        LATER,
        "expire_at = '2026-05-01 12:00+00', status = 'limited'",
        PAST,
        "expire_at = '2026-04-17 12:00+00'",
        "expire_at = '2026-05-20 12:00+00'",
        "expire_at = '2026-05-01 12:00+00', ended_at = '2026-04-01 12:00+00'",
    ] {
        let client = seed.comer(LABEL).await;
        let sub = seed.paid(client, tariff).await;
        seed.set(sub, fields).await;
        subs.push((client, sub));
    }
    seed.exec(&format!(
        "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days, status) VALUES \
           ({grace}, '2026-04-14 12:00+00', '2026-04-17 12:00+00', 3, 'granted'), \
           ({renewed}, '2026-04-14 12:00+00', '2026-04-17 12:00+00', 3, 'granted')",
        grace = subs[3].1,
        renewed = subs[4].1,
    ))
    .await;
    let turned = seed.comer(LABEL).await;
    let sub = seed.trial(turned).await;
    seed.set(sub, "kind = 'paid', expire_at = '2026-05-01 12:00+00'")
        .await;
    seed.buy(Buy {
        client: turned,
        subscription: Some(sub),
        at: utc(2026, 3, 6, 9),
        tariff: Some(tariff),
        total: 30_000,
        amount: 30_000,
        ..Buy::default()
    })
    .await;
    let gifted = seed.comer(LABEL).await;
    let sub = seed.paid(gifted, tariff).await;
    seed.set(sub, PAST).await;
    let gift = seed.subscription(gifted, "gift", Some(tariff)).await;
    seed.set(gift, LATER).await;
    let gone = seed.comer(LABEL).await;
    let sub = seed.paid(gone, tariff).await;
    seed.set(sub, LATER).await;
    seed.exec(&format!(
        "UPDATE clients SET deleted_at = '2026-04-01 10:00+00' WHERE id = {gone}"
    ))
    .await;
    assert_eq!(live(&march(&db.store).await, "blogger"), (8, 0, 8, 4));
}

fn source_table(r: &TabReport, key: &str) -> (Vec<String>, Vec<Row>, Option<Row>, String) {
    match &metric(r, key).detail {
        Detail::Table {
            columns,
            rows,
            total,
            note,
        } => (
            columns.iter().map(|c| c.title.clone()).collect(),
            rows.clone(),
            total.as_deref().cloned(),
            note.clone().unwrap_or_default(),
        ),
        other => panic!("ждали таблицу, а пришло {other:?}"),
    }
}

#[tokio::test]
async fn итог_источников_не_складывает_кампании_дважды_и_считает_доли_из_сумм() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let seed = &s.seed;
    for utm in [LABEL, LABEL, Some(("blogger", "zima"))] {
        let client = seed.comer(utm).await;
        let sub = seed.trial(client).await;
        seed.set(sub, LATER).await;
    }
    let buyer = seed.comer(Some(("blogger", "zima"))).await;
    let sub = seed.paid(buyer, s.start).await;
    seed.set(sub, LATER).await;
    seed.exec(
        "INSERT INTO utm_clicks (at, channel, source, campaign, clicks) VALUES \
           ('2026-03-24 09:00+00', 'bot', 'vk', 'games', 10), \
           ('2026-03-24 10:00+00', 'site', 'blogger', 'osen', 4)",
    )
    .await;
    let r = ctx_report(&db.store, "sources", month(3, Compare::None)).await;
    let (columns, rows, total, note) = source_table(&r, "sources");
    let total = total.unwrap();
    assert_eq!(total.label, "Итого");
    let at = |title: &str| columns.iter().position(|c| c == title).unwrap();
    let blogger = rows.iter().find(|r| r.label == "blogger").unwrap();
    assert_eq!(blogger.children.len(), 2);
    assert_eq!(blogger.cells[at("Действуют")], Some(3.0));
    assert_eq!(blogger.cells[at("Активные")], Some(1.0));
    let zima = blogger.children.iter().find(|c| c.label == "zima").unwrap();
    assert_eq!(zima.cells[at("Действуют")], Some(1.0));
    assert_eq!(zima.cells[at("Активные")], Some(1.0));
    for title in [
        "Пришли",
        "Попробовали",
        "Подключились",
        "Действуют",
        "Оплатили",
        "Активные",
        "Выручка за период",
    ] {
        let sum: f64 = rows.iter().filter_map(|r| r.cells[at(title)]).sum();
        assert_eq!(total.cells[at(title)], Some(sum), "{title}");
    }
    assert_eq!(total.cells[at("Перешли")], Some(14.0));
    assert_eq!(total.cells[at("Пришли")], Some(value(&r, "sources")));
    let found = march(&db.store).await;
    let revenue: i64 = found.iter().map(|x| x.revenue_all).sum();
    let paid: i64 = found.iter().map(|x| x.paid).sum();
    assert_eq!(
        total.cells[at("LTV")],
        Some((revenue as f64 / paid as f64).round())
    );
    assert!(note.starts_with("«Действуют» — у скольких из подключившихся"));
    let (_, rows, total, _) = source_table(&r, "utm");
    assert_eq!(rows.len(), 2);
    assert_eq!(total.unwrap().cells[at("Пришли")], Some(5.0));
    let (_, rows, total, _) = source_table(&r, "unlabeled");
    assert_eq!((rows.len(), total), (1, None));
    let q = filtered(month(3, Compare::None), |q| {
        q.source = Some("utm:blogger".into())
    });
    let r = ctx_report(&db.store, "sources", q).await;
    let (_, rows, total, _) = source_table(&r, "sources");
    assert_eq!((rows.len(), total), (1, None));
    assert_eq!(rows[0].cells[at("Действуют")], Some(3.0));
}

#[tokio::test]
async fn без_пробного_периода_столбца_действуют_нет_а_активные_есть() {
    let Some(db) = test_store().await else {
        return;
    };
    scene(db.store.clone()).await;
    let r = ctx_report(&db.store, "sources", month(3, Compare::None)).await;
    let (columns, rows, total, note) = source_table(&r, "sources");
    assert!(
        !columns
            .iter()
            .any(|c| c == "Попробовали" || c == "Действуют")
    );
    assert!(columns.iter().any(|c| c == "Активные"));
    assert!(note.starts_with("«Активные» — у скольких из оплативших"));
    assert!(
        rows.iter()
            .chain(total.as_ref())
            .all(|r| r.cells.len() == columns.len())
    );
}

#[test]
fn строка_итого_есть_только_когда_строк_больше_одной() {
    let row = |label: &str, cells: Vec<Option<f64>>| Row {
        label: label.into(),
        sub: None,
        cells,
        list: None,
        children: vec![Row::total(vec![Some(100.0), Some(100.0)])],
    };
    let columns = || {
        vec![
            Column::new("Оплат", Unit::Count),
            Column::new("Пик", Unit::Count),
        ]
    };
    let cells = |detail: Detail| match detail {
        Detail::Table { total, .. } => total.map(|t| t.cells),
        _ => None,
    };
    let two = vec![
        row("а", vec![Some(2.0), None]),
        row("б", vec![Some(3.0), None]),
    ];
    assert_eq!(
        cells(Detail::table(columns(), two.clone()).summed()),
        Some(vec![Some(5.0), None])
    );
    assert_eq!(
        cells(Detail::table(columns(), two[..1].to_vec()).summed()),
        None
    );
    assert_eq!(
        cells(Detail::table(columns(), two).total(Row::total(vec![None, None]))),
        None
    );
}

fn breakdown_total(r: &TabReport, key: &str, by: &str) -> Option<BTotal> {
    match &metric(r, key).detail {
        Detail::Series { breakdowns, .. } => breakdowns
            .iter()
            .find(|b| b.key == by)
            .and_then(|b| b.total),
        _ => None,
    }
}

#[tokio::test]
async fn итог_из_чего_сложилось_равен_показателю_и_помнит_прошлый_период() {
    let Some(db) = test_store().await else {
        return;
    };
    scene(db.store.clone()).await;
    let r = ctx_report(&db.store, "money", month(3, Compare::Prev)).await;
    let revenue = metric(&r, "revenue");
    for by in ["kind", "provider", "method", "channel"] {
        let total = breakdown_total(&r, "revenue", by).unwrap();
        assert_eq!(Some(total.value), revenue.value, "{by}");
        assert_eq!(total.prev, revenue.prev, "{by}");
        assert_eq!(total.count, Some(4), "{by}");
    }
    assert_eq!(breakdown_total(&r, "referral", "kind"), None);
    assert_eq!(
        breakdown_total(&r, "refunds", "kind").map(|t| t.value),
        metric(&r, "refunds").value
    );
    assert_eq!(table_total(&r, "mrr_moves"), None);
    assert_eq!(table_total(&r, "arpu"), None);
    let r = ctx_report(&db.store, "clients", month(3, Compare::Prev)).await;
    let total = breakdown_total(&r, "registrations", "channel").unwrap();
    let regs = metric(&r, "registrations");
    assert_eq!((Some(total.value), total.prev), (regs.value, regs.prev));
    let balances = table_total(&r, "balances").unwrap();
    assert_eq!(balances[1], None);
}

#[tokio::test]
async fn итог_по_тарифам_считает_среднюю_цену_из_сумм() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    s.seed.paid(s.f, s.start).await;
    let r = ctx_report(&db.store, "tariffs", month(3, Compare::None)).await;
    assert_eq!(
        table_total(&r, "sales"),
        Some(vec![Some(3.0), Some(154_000.0), Some(51_333.0)])
    );
    assert_eq!(table_total(&r, "gifts_sold"), None);
    assert_eq!(table_total(&r, "prizes"), Some(vec![Some(0.0), None]));
}
