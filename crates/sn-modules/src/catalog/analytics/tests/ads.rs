use super::super::lists::{self, ListQuery};
use super::money::scene;
use super::*;
use crate::catalog::testing::{TestCore, context};
use sn_store::testing::test_store;

const ON: Parts = Parts {
    utm: true,
    antibot: true,
    referral: false,
};

async fn link(
    seed: &Seed,
    source: &str,
    campaign: &str,
    created: &str,
    budget: Option<i64>,
) -> i64 {
    seed.scalar(&format!(
        "INSERT INTO utm_links (title, source, campaign, created_at, budget_minor, budget_currency) \
         VALUES ('{source} {campaign}', '{source}', NULLIF('{campaign}', ''), '{created}', {}, {}) RETURNING id",
        budget.map_or("NULL".into(), |b| b.to_string()),
        budget.map_or("NULL", |_| "'RUB'"),
    ))
    .await
}

async fn spend(seed: &Seed, link: i64, day: &str, minor: i64) {
    seed.exec(&format!(
        "INSERT INTO utm_spends (link_id, spent_on, amount_minor, currency) VALUES ({link}, '{day}', {minor}, 'RUB')"
    ))
    .await;
}

async fn paid(s: &super::money::Scene, client: i64, at: DateTime<Utc>, amount: i64) {
    let sub = s.seed.subscription(client, "paid", Some(s.start)).await;
    s.seed
        .buy(Buy {
            client,
            subscription: Some(sub),
            kind: "new",
            at,
            tariff: Some(s.start),
            total: amount,
            amount,
            ..Buy::default()
        })
        .await;
}

fn children(r: &TabReport, at: usize) -> Vec<(String, Vec<Option<f64>>)> {
    match &metric(r, "ads").detail {
        Detail::Table { rows, .. } => rows[at]
            .children
            .iter()
            .map(|c| (c.label.clone(), c.cells.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

fn note(r: &TabReport, key: &str) -> String {
    match &metric(r, key).detail {
        Detail::Table { note, .. } => note.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

#[tokio::test]
async fn реклама_считает_расход_цену_клиента_и_окупаемость_по_источникам_и_кампаниям() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let seed = &s.seed;
    let first = link(seed, "radio", "nov", "2026-03-01 09:00+00", None).await;
    let second = link(seed, "radio", "dec", "2026-03-01 09:00+00", Some(70_000)).await;
    spend(seed, first, "2026-02-28", 999).await;
    spend(seed, first, "2026-03-01", 10_000).await;
    spend(seed, first, "2026-03-31", 20_000).await;
    spend(seed, first, "2026-04-01", 5_000).await;
    let a = seed
        .client(utc(2026, 3, 2, 10), "bot", Some(("radio", "nov")))
        .await;
    let b = seed
        .client(utc(2026, 3, 3, 10), "bot", Some(("radio", "nov")))
        .await;
    seed.client(utc(2026, 3, 4, 10), "bot", Some(("radio", "dec")))
        .await;
    paid(&s, a, utc(2026, 3, 5, 9), 30_000).await;
    paid(&s, a, utc(2026, 4, 5, 9), 15_000).await;
    seed.exec(&format!(
        "INSERT INTO antibot_marks (client_id) VALUES ({b}); \
         INSERT INTO antibot_marks (client_id, cleared_at) VALUES ({a}, now()); \
         INSERT INTO utm_clicks (at, channel, source, campaign, clicks) VALUES \
           ('2026-03-24 09:00+00', 'bot', 'vk', 'games', 10)"
    ))
    .await;
    let r = sources_report(&db.store, month(3, Compare::Prev), ON).await;
    assert_eq!(value(&r, "ads"), 100_000.0);
    assert_eq!(metric(&r, "ads").prev, Some(999.0));
    assert_eq!(
        metric(&r, "ads").note.as_deref(),
        Some("окупаемость 45\u{a0}%")
    );
    assert_eq!(
        table(&r, "ads"),
        vec![
            (
                "radio".into(),
                vec![
                    Some(100_000.0),
                    Some(3.0),
                    Some(1.0),
                    Some(33_333.0),
                    Some(100_000.0),
                    Some(45_000.0),
                    Some(45.0),
                    Some(1.0)
                ]
            ),
            (
                "vk".into(),
                vec![
                    None,
                    Some(1.0),
                    Some(1.0),
                    None,
                    None,
                    Some(15_000.0),
                    None,
                    Some(0.0)
                ]
            ),
        ]
    );
    assert_eq!(
        table_total(&r, "ads"),
        Some(vec![
            Some(100_000.0),
            Some(4.0),
            Some(2.0),
            Some(33_333.0),
            Some(100_000.0),
            Some(60_000.0),
            Some(45.0),
            Some(1.0)
        ])
    );
    assert_eq!(
        children(&r, 0),
        vec![
            (
                "dec".into(),
                vec![
                    Some(70_000.0),
                    Some(1.0),
                    Some(0.0),
                    Some(70_000.0),
                    None,
                    Some(0.0),
                    Some(0.0),
                    Some(0.0)
                ]
            ),
            (
                "nov".into(),
                vec![
                    Some(30_000.0),
                    Some(2.0),
                    Some(1.0),
                    Some(15_000.0),
                    Some(30_000.0),
                    Some(45_000.0),
                    Some(150.0),
                    Some(1.0)
                ]
            ),
        ]
    );
    assert!(note(&r, "ads").contains("по тем, у кого указан расход"));
    assert!(!note(&r, "ads").contains("судить рано"));
    let april = sources_report(&db.store, month(4, Compare::None), ON).await;
    assert_eq!(value(&april, "ads"), 5_000.0);
    assert!(note(&april, "ads").contains("судить рано"));
    spend(seed, second, "2026-04-02", 1_000).await;
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(value(&r, "ads"), 30_000.0);

    let q = filtered(month(3, Compare::None), |q| {
        q.source = Some("utm:radio/nov".into())
    });
    let r = sources_report(
        &db.store,
        q,
        Parts {
            antibot: false,
            ..ON
        },
    )
    .await;
    assert_eq!(value(&r, "ads"), 30_000.0);
    assert_eq!(table(&r, "ads").len(), 1);
    assert_eq!(table(&r, "ads")[0].1.len(), 7);
    assert_eq!(table_total(&r, "ads"), None);
    let q = filtered(month(3, Compare::None), |q| q.source = Some("none".into()));
    let r = sources_report(&db.store, q, ON).await;
    assert_eq!(metric(&r, "ads").value, None);
    assert!(table(&r, "ads").is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn реклама_без_расходов_и_переходов_видна_только_при_включённых_метках() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let off = Parts::default();
    let r = sources_report(&db.store, month(3, Compare::None), off).await;
    assert!(r.metric("ads").is_none());
    assert!(r.metric("ref_people").is_none());
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(metric(&r, "ads").value, None);
    assert_eq!(
        metric(&r, "ads").note.as_deref(),
        Some("расходы не указаны")
    );
    let id = link(&s.seed, "radio", "", "2026-03-31 20:59+00", Some(4_000)).await;
    let r = sources_report(&db.store, month(3, Compare::None), off).await;
    assert_eq!(value(&r, "ads"), 4_000.0);
    s.seed
        .exec(&format!(
            "UPDATE utm_links SET created_at = '2026-03-31 21:00+00' WHERE id = {id}"
        ))
        .await;
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(metric(&r, "ads").value, None);
    s.seed
        .exec(&format!(
            "UPDATE utm_links SET created_at = '2026-03-10 21:00+00', budget_currency = 'USD', \
               archived_at = now() WHERE id = {id}"
        ))
        .await;
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(metric(&r, "ads").value, None);
    s.seed
        .exec(&format!(
            "UPDATE utm_links SET budget_currency = 'RUB' WHERE id = {id}"
        ))
        .await;
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(value(&r, "ads"), 4_000.0);
    db.cleanup().await;
}

#[tokio::test]
async fn расход_на_рекламу_вычитается_из_маржи() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let before = ctx_report(&db.store, "economy", month(3, Compare::None)).await;
    assert!(!table(&before, "margin").iter().any(|r| r.0 == "Реклама"));
    let id = link(&s.seed, "radio", "", "2026-01-31 20:59+00", None).await;
    spend(&s.seed, id, "2026-03-15", 12_000).await;
    let after = ctx_report(&db.store, "economy", month(3, Compare::None)).await;
    let row = table(&after, "margin")
        .into_iter()
        .find(|r| r.0 == "Реклама")
        .unwrap();
    assert_eq!(row.1[0], Some(-12_000.0));
    let march = |r: &TabReport| {
        table(r, "profit_months")
            .into_iter()
            .find(|row| row.0 == "Март 2026")
            .unwrap()
            .1[2]
    };
    assert_eq!(march(&after), march(&before).map(|v| v - 12_000.0));
    assert_eq!(value(&after, "margin"), value(&before, "margin") - 12_000.0);
    db.cleanup().await;
}

#[tokio::test]
async fn подозрительные_открываются_списком_только_с_правом_на_клиентов() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let seed = &s.seed;
    let marked = seed
        .client(utc(2026, 3, 2, 10), "bot", Some(("radio", "nov")))
        .await;
    seed.client(utc(2026, 3, 2, 11), "bot", Some(("radio", "nov")))
        .await;
    seed.exec(&format!(
        "INSERT INTO antibot_marks (client_id) VALUES ({marked}), ({}); \
         INSERT INTO utm_clicks (at, channel, source, campaign, clicks) VALUES \
           ('2026-03-24 09:00+00', 'bot', 'radio', 'nov', 10)",
        s.c
    ))
    .await;
    let mut r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(table(&r, "ads")[0].1[7], Some(1.0));
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let q = ListQuery {
        set: "suspicious".into(),
        slice: Some("utm:radio".into()),
        from: Some(day(2026, 3, 1)),
        to: Some(day(2026, 3, 31)),
        ..ListQuery::default()
    };
    let page = lists::page(&ctx, &owner(), &q, now()).await.unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].client_id, marked);
    let buyer = principal(AdminRole::Custom, None, &[Permission::Money]);
    assert!(lists::page(&ctx, &buyer, &q, now()).await.is_err());
    let column = |r: &TabReport| match &metric(r, "ads").detail {
        Detail::Table { columns, .. } => columns[7].list,
        _ => None,
    };
    assert_eq!(column(&r), Some("suspicious"));
    r.hide_lists(|l| lists::needs_clients(&l.set));
    assert_eq!(column(&r), None);
    db.cleanup().await;
}
