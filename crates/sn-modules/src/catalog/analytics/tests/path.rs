use super::super::lists::{ListQuery, page};
use super::super::path::{PathReport, PurchaseRow, Stop};
use super::super::sources::stats;
use super::super::steps::{PurchaseStep, record, sweep};
use super::*;
use crate::catalog::testing::{TestCore, context};
use sn_domain::access::ClientChannel;
use sn_domain::ids::ClientId;
use sn_store::testing::test_store;
use sn_store::{ClientConditions, ClientPath, PathStop, SqlArgs};

struct Crowd {
    seed: Seed,
    pro: i64,
    nobody: i64,
    nosub: i64,
    lapsed: i64,
    early: i64,
}

impl Crowd {
    async fn paid(&self, client: i64, tariff: i64, terms: &[(&str, DateTime<Utc>, i64)]) -> i64 {
        let sub = self.seed.subscription(client, "paid", Some(tariff)).await;
        for (kind, at, days) in terms {
            self.seed
                .buy(Buy {
                    client,
                    subscription: Some(sub),
                    kind,
                    at: *at,
                    tariff: Some(tariff),
                    days: *days,
                    total: 30_000,
                    amount: 30_000,
                    channel: Some("bot"),
                    ..Buy::default()
                })
                .await;
        }
        sub
    }

    async fn trial(&self, client: i64, at: DateTime<Utc>) {
        self.seed
            .buy(Buy {
                client,
                kind: "trial",
                at,
                provider: "manual",
                days: 3,
                ..Buy::default()
            })
            .await;
    }
}

async fn crowd(store: Store) -> Crowd {
    let seed = Seed { store };
    let cat = seed.category("Основные").await;
    let start = seed.tariff(cat, "Старт").await;
    let pro = seed.tariff(cat, "Про").await;
    let came = utc(2026, 3, 2, 8);
    let mut ids = Vec::new();
    for i in 0..10 {
        let utm = (i % 2 == 0).then_some(("vk", "games"));
        let channel = if i == 5 { "web" } else { "bot" };
        ids.push(seed.client(came, channel, utm).await);
    }
    let gone = seed.client(came, "bot", None).await;
    seed.exec(&format!(
        "UPDATE clients SET deleted_at = '2026-03-05 10:00+00' WHERE id = {gone}"
    ))
    .await;
    seed.client(utc(2026, 2, 27, 8), "bot", None).await;
    let c = Crowd {
        seed,
        pro,
        nobody: ids[0],
        nosub: ids[9],
        lapsed: ids[4],
        early: ids[5],
    };
    for id in [ids[1], ids[2], ids[3], ids[4]] {
        c.trial(id, utc(2026, 3, 2, 9)).await;
    }
    c.seed
        .exec(&format!(
            "INSERT INTO subscriptions (client_id, kind, created_at, expire_at, first_connected_at) VALUES \
               ({}, 'trial', '2026-03-02 09:00+00', '2026-03-05 09:00+00', '2026-03-02 10:00+00'), \
               ({}, 'trial', '2026-03-02 09:00+00', '2026-05-05 09:00+00', '2026-03-02 10:00+00')",
            ids[2], ids[3]
        ))
        .await;
    let first = utc(2026, 3, 3, 9);
    let sub = c.paid(ids[4], start, &[("new", first, 30)]).await;
    c.seed
        .exec(&format!(
            "UPDATE subscriptions SET first_connected_at = '2026-03-03 10:00+00' WHERE id = {sub}"
        ))
        .await;
    c.paid(ids[5], pro, &[("new", utc(2026, 3, 20, 9), 30)])
        .await;
    c.paid(
        ids[6],
        start,
        &[("new", first, 30), ("renewal", utc(2026, 4, 1, 9), 30)],
    )
    .await;
    c.paid(
        ids[7],
        start,
        &[("new", first, 7), ("renewal", utc(2026, 3, 9, 9), 7)],
    )
    .await;
    c.paid(
        ids[8],
        pro,
        &[
            ("new", first, 7),
            ("renewal", utc(2026, 3, 9, 9), 7),
            ("renewal", utc(2026, 3, 18, 9), 30),
        ],
    )
    .await;
    c.seed
        .buy(Buy {
            client: ids[9],
            kind: "topup",
            at: first,
            days: 0,
            total: 50_000,
            amount: 50_000,
            intent: Some(json!({"type": "top_up", "amount": {"minor": 50_000, "currency": "RUB"}})),
            ..Buy::default()
        })
        .await;
    c
}

async fn build(store: &Store, query: TabQuery) -> PathReport {
    ctx_report(store, "path", query).await.path.unwrap()
}

fn steps(r: &PathReport) -> Vec<(&'static str, i64)> {
    r.journey.steps.iter().map(|s| (s.key, s.value)).collect()
}

fn stops(r: &PathReport) -> Vec<(PathStop, i64)> {
    all_stops(r).map(|s| (s.key, s.count)).collect()
}

fn all_stops(r: &PathReport) -> impl Iterator<Item = &Stop> {
    r.journey.steps.iter().flat_map(|s| s.stops.iter())
}

fn rows(found: &[PurchaseRow]) -> Vec<(&'static str, i64, Vec<i64>)> {
    found
        .iter()
        .map(|r| (r.key, r.total, r.channels.clone()))
        .collect()
}

fn left(found: &[PurchaseRow]) -> Vec<(PathStop, i64)> {
    found
        .iter()
        .filter_map(|r| r.stop.as_ref())
        .map(|s| (s.key, s.count))
        .collect()
}

async fn recipients(store: &Store, path: &ClientPath) -> Vec<i64> {
    let text = serde_json::to_string(path).unwrap();
    let conditions = ClientConditions::from_query([("path", text.as_str())]).unwrap();
    assert!(conditions.uses_money());
    let mut args = SqlArgs::with_clock(now()).unwrap();
    let parts = conditions
        .conditions(&mut args, now(), Currency::Rub)
        .unwrap();
    let sql = format!(
        "SELECT c.id FROM clients c WHERE $1::timestamptz < $2::timestamptz AND {} ORDER BY c.id",
        parts.join(" AND ")
    );
    let mut conn = store.conn().await.unwrap();
    args.bind_scalar(sqlx::query_scalar::<_, i64>(&sql))
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

async fn listed(store: &Store, stop: &Stop, filters: &TabQuery) -> Vec<i64> {
    let core = TestCore::new(store);
    let ctx = context(store, &core, Currency::Rub);
    let list = stop.list.as_ref().unwrap();
    let q = ListQuery {
        set: list.set.clone(),
        slice: list.slice.clone(),
        from: list.from,
        to: list.to,
        source: filters.source.clone(),
        channel: filters.channel.clone(),
        tariff: filters.tariff,
        ..ListQuery::default()
    };
    let found = page(&ctx, &owner(), &q, now()).await.unwrap();
    assert_eq!(found.total, stop.count, "{:?}", stop.key);
    let mut ids: Vec<i64> = found.items.iter().map(|i| i.client_id).collect();
    ids.sort_unstable();
    ids
}

async fn moscow(seed: &Seed) {
    seed.exec(
        "INSERT INTO settings (key, value) VALUES ('remnawave.utc_offset_minutes', '180') \
         ON CONFLICT (key) DO UPDATE SET value = '180'",
    )
    .await;
}

#[tokio::test]
async fn путь_клиента_делит_пришедших_без_остатка_и_совпадает_с_источниками() {
    let Some(db) = test_store().await else {
        return;
    };
    let c = crowd(db.store.clone()).await;
    moscow(&c.seed).await;
    let r = build(&db.store, month(3, Compare::None)).await;
    assert_eq!(
        steps(&r),
        vec![
            ("came", 10),
            ("tried", 4),
            ("connected", 3),
            ("paid", 6),
            ("renewed", 3),
            ("third", 1)
        ]
    );
    assert_eq!(
        stops(&r),
        vec![
            (PathStop::Came, 1),
            (PathStop::Tried, 1),
            (PathStop::Connected, 1),
            (PathStop::Free, 1),
            (PathStop::Lapsed, 1),
            (PathStop::Nosub, 1),
            (PathStop::Early, 1),
            (PathStop::LapsedTwice, 1),
            (PathStop::EarlyTwice, 1),
        ]
    );
    let stuck: i64 = stops(&r).iter().map(|s| s.1).sum();
    assert_eq!(stuck + 1, 10);
    let step = |key: &str| r.journey.steps.iter().find(|s| s.key == key).unwrap();
    assert_eq!(step("came").passed, Some(90.0));
    assert_eq!(step("connected").passed, Some(85.7));
    assert_eq!(step("paid").passed, Some(60.0));
    assert_eq!(step("paid").share, Some(60.0));
    assert_eq!(
        step("tried").note.as_deref(),
        Some("ещё 5 — сразу с оплатой")
    );

    let found = stats(
        &db.store,
        utc(2026, 2, 28, 21),
        utc(2026, 3, 31, 21),
        now(),
        &Filters::default(),
    )
    .await
    .unwrap();
    assert_eq!(found.iter().map(|s| s.registrations).sum::<i64>(), 10);
    assert_eq!(found.iter().map(|s| s.trials).sum::<i64>(), 4);
    assert_eq!(found.iter().map(|s| s.connected).sum::<i64>(), 3);
    assert_eq!(found.iter().map(|s| s.paid).sum::<i64>(), 6);

    for stop in all_stops(&r) {
        let ids = listed(&db.store, stop, &TabQuery::default()).await;
        if let Some(write) = &stop.write {
            assert_eq!(recipients(&db.store, write).await, ids, "{:?}", stop.key);
        } else {
            assert!(!stop.lost, "{:?}", stop.key);
        }
        match stop.key {
            PathStop::Came => assert_eq!(ids, vec![c.nobody]),
            PathStop::Nosub => assert_eq!(ids, vec![c.nosub]),
            PathStop::Lapsed => assert_eq!(ids, vec![c.lapsed]),
            PathStop::Early => assert_eq!(ids, vec![c.early]),
            _ => {}
        }
    }
}

#[tokio::test]
async fn путь_клиента_слушается_фильтров() {
    let Some(db) = test_store().await else {
        return;
    };
    let c = crowd(db.store.clone()).await;
    moscow(&c.seed).await;
    c.seed
        .exec(
            "INSERT INTO utm_clicks (at, channel, source, campaign, clicks) VALUES \
               ('2026-03-24 09:00+00', 'bot', 'vk', 'games', 30)",
        )
        .await;
    let vk = filtered(month(3, Compare::None), |q| {
        q.source = Some("utm:vk/games".into())
    });
    let r = build(&db.store, vk.clone()).await;
    let clicks = r.journey.clicks.clone().unwrap();
    assert_eq!((clicks.clicks, clicks.came), (30, 5));
    assert_eq!(steps(&r)[0], ("came", 5));
    for stop in all_stops(&r) {
        let ids = listed(&db.store, stop, &vk).await;
        if let Some(write) = &stop.write {
            assert_eq!(recipients(&db.store, write).await, ids, "{:?}", stop.key);
        }
    }
    let web = filtered(month(3, Compare::None), |q| {
        q.channel = Some("cabinet".into())
    });
    let r = build(&db.store, web).await;
    assert_eq!(steps(&r)[0], ("came", 1));
    assert_eq!(stops(&r), vec![(PathStop::Early, 1)]);
    let pro = filtered(month(3, Compare::None), |q| q.tariff = Some(c.pro));
    let r = build(&db.store, pro).await;
    assert_eq!(steps(&r), vec![("paid", 2), ("renewed", 1), ("third", 1)]);
    assert!(r.journey.note.is_some());
    let odd = filtered(month(3, Compare::None), |q| {
        q.provider = Some("yookassa".into())
    });
    assert!(build(&db.store, odd).await.ignored.is_some());
}

async fn invoice(seed: &Seed, client: i64, kind: &str, channel: &str, at: &str) {
    seed.exec(&format!(
        "WITH o AS (INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor, created_at, channel) \
           VALUES ({client}, '{kind}', 'pending', '{{}}', '{{}}', 'RUB', 30000, '{at}', '{channel}') RETURNING id) \
         INSERT INTO payments (order_id, client_id, provider, pay_method, amount_minor, currency, status, created_at) \
           SELECT o.id, {client}, 'yookassa', 'sbp', 30000, 'RUB', 'pending', '{at}' FROM o"
    ))
    .await;
}

async fn step(seed: &Seed, client: i64, channel: &str, number: i32, at: &str) {
    seed.exec(&format!(
        "INSERT INTO purchase_steps (client_id, channel, step, day, at) \
         VALUES ({client}, '{channel}', {number}, '{at}'::timestamptz::date, '{at}')"
    ))
    .await;
}

#[tokio::test]
async fn путь_покупки_по_каналам_и_отдельно_для_продления() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    moscow(&seed).await;
    let cat = seed.category("Основные").await;
    let start = seed.tariff(cat, "Старт").await;
    let mut ids = Vec::new();
    for _ in 0..7 {
        ids.push(seed.client(utc(2026, 3, 1, 8), "bot", None).await);
    }
    invoice(&seed, ids[3], "new", "cabinet", "2026-03-10 10:00+00").await;
    let r = build(&db.store, month(3, Compare::None)).await;
    assert!(!r.purchases.complete && r.purchases.since.is_none());
    assert_eq!(
        rows(&r.purchases.first),
        vec![("invoice", 1, vec![0, 1, 0]), ("paid", 0, vec![0, 0, 0])]
    );

    step(&seed, ids[0], "bot", 1, "2026-03-05 10:00+00").await;
    step(&seed, ids[1], "bot", 1, "2026-03-06 10:00+00").await;
    step(&seed, ids[1], "bot", 2, "2026-03-06 10:01+00").await;
    step(&seed, ids[1], "miniapp", 1, "2026-03-06 10:05+00").await;
    step(&seed, ids[2], "miniapp", 3, "2026-03-07 10:00+00").await;
    step(&seed, ids[4], "bot", 1, "2026-03-08 10:00+00").await;
    let sub = seed.subscription(ids[4], "paid", Some(start)).await;
    for (kind, at) in [
        ("new", utc(2026, 3, 8, 11)),
        ("renewal", utc(2026, 4, 5, 11)),
    ] {
        seed.buy(Buy {
            client: ids[4],
            subscription: Some(sub),
            kind,
            at,
            tariff: Some(start),
            total: 30_000,
            amount: 30_000,
            channel: Some("bot"),
            ..Buy::default()
        })
        .await;
    }
    step(&seed, ids[4], "bot", 3, "2026-03-28 10:00+00").await;
    step(&seed, ids[5], "cabinet", 1, "2026-04-15 11:40+00").await;
    invoice(&seed, ids[6], "topup", "bot", "2026-03-10 10:00+00").await;
    let r = build(&db.store, month(3, Compare::None)).await;
    assert!(r.purchases.complete);
    assert_eq!(r.purchases.since, Some(day(2026, 3, 5)));
    assert_eq!(
        r.purchases.channels,
        vec!["Бот", "Кабинет", "Мини-приложение"]
    );
    assert_eq!(
        rows(&r.purchases.first),
        vec![
            ("opened", 5, vec![3, 1, 2]),
            ("picked", 4, vec![2, 1, 1]),
            ("checkout", 3, vec![1, 1, 1]),
            ("invoice", 2, vec![1, 1, 0]),
            ("paid", 1, vec![1, 0, 0]),
        ]
    );
    assert_eq!(
        left(&r.purchases.first),
        vec![
            (PathStop::Opened, 1),
            (PathStop::Picked, 1),
            (PathStop::Checkout, 1),
            (PathStop::Invoice, 1),
        ]
    );
    assert_eq!(
        rows(&r.purchases.again),
        vec![
            ("opened", 1, vec![1, 0, 0]),
            ("picked", 1, vec![1, 0, 0]),
            ("checkout", 1, vec![1, 0, 0]),
            ("invoice", 0, vec![0, 0, 0]),
            ("paid", 0, vec![0, 0, 0]),
        ]
    );
    assert_eq!(left(&r.purchases.again), vec![]);
    for row in &r.purchases.first {
        let Some(stop) = &row.stop else { continue };
        let ids = listed(&db.store, stop, &TabQuery::default()).await;
        assert_eq!(ids.len() as i64, stop.count);
        let write = stop.write.as_ref().unwrap();
        assert_eq!(recipients(&db.store, write).await, ids, "{:?}", stop.key);
    }
    let bill = r.purchases.first[3].stop.as_ref().unwrap();
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let q = ListQuery {
        set: "path".into(),
        slice: bill.list.as_ref().unwrap().slice.clone(),
        from: Some(day(2026, 3, 1)),
        to: Some(day(2026, 3, 31)),
        ..ListQuery::default()
    };
    let found = page(&ctx, &owner(), &q, now()).await.unwrap();
    assert_eq!(found.items[0].client_id, ids[3]);
    assert_eq!(found.items[0].amount, Some(30_000));
    assert!(
        found.items[0].what.contains(" · "),
        "{}",
        found.items[0].what
    );

    let r = build(&db.store, month(4, Compare::None)).await;
    let open = r
        .purchases
        .first
        .iter()
        .find(|x| x.key == "opened")
        .unwrap();
    assert_eq!((open.total, open.stop.is_none()), (1, true));
    assert_eq!(
        r.purchases
            .again
            .iter()
            .map(|x| x.total)
            .collect::<Vec<_>>(),
        vec![1, 1, 1, 1, 1]
    );

    let mut limited = build(&db.store, month(3, Compare::None)).await;
    limited.hide_lists();
    limited.hide_write();
    assert!(
        limited
            .purchases
            .first
            .iter()
            .filter_map(|r| r.stop.as_ref())
            .all(|s| s.list.is_none() && s.write.is_none() && s.count > 0)
    );
}

#[tokio::test]
async fn шаги_покупки_пишутся_раз_в_день_и_уходят_вместе_с_клиентом() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let a = seed.client(utc(2026, 3, 1, 8), "bot", None).await;
    let b = seed.client(utc(2026, 3, 1, 8), "bot", None).await;
    for _ in 0..3 {
        record(
            &db.store,
            ClientId(a),
            ClientChannel::Bot,
            PurchaseStep::Opened,
            None,
        )
        .await
        .unwrap();
    }
    record(
        &db.store,
        ClientId(a),
        ClientChannel::Miniapp,
        PurchaseStep::Picked,
        None,
    )
    .await
    .unwrap();
    step(&seed, b, "bot", 1, "2025-01-01 10:00+00").await;
    assert_eq!(seed.scalar("SELECT count(*) FROM purchase_steps").await, 3);
    {
        let mut conn = db.store.conn().await.unwrap();
        sweep(&mut conn).await.unwrap();
    }
    assert_eq!(seed.scalar("SELECT count(*) FROM purchase_steps").await, 2);
    seed.exec(&format!("DELETE FROM clients WHERE id = {a}"))
        .await;
    assert_eq!(seed.scalar("SELECT count(*) FROM purchase_steps").await, 0);
}

#[tokio::test]
async fn рассылка_по_пути_никому_не_уходит_на_устаревшем_расчёте() {
    let Some(db) = test_store().await else {
        return;
    };
    let c = crowd(db.store.clone()).await;
    let r = build(&db.store, month(3, Compare::None)).await;
    let write = all_stops(&r).find_map(|s| s.write.clone()).unwrap();
    assert!(!recipients(&db.store, &write).await.is_empty());
    c.seed
        .exec("UPDATE analytics_state SET refreshed_at = '2026-04-01 00:00+00'")
        .await;
    assert!(recipients(&db.store, &write).await.is_empty());
}

#[tokio::test]
async fn повторные_оплаты_по_тарифам() {
    let Some(db) = test_store().await else {
        return;
    };
    let c = crowd(db.store.clone()).await;
    moscow(&c.seed).await;
    let r = ctx_report(&db.store, "retention", month(3, Compare::None)).await;
    let Detail::Bars { bars, .. } = &metric(&r, "repeat").detail else {
        panic!("нет полос");
    };
    assert_eq!(
        bars.iter().map(|b| b.value).collect::<Vec<_>>(),
        vec![2.0, 1.0, 0.0]
    );
    assert_eq!(value(&r, "repeat"), 75.0);
    assert_eq!(
        metric(&r, "repeat").note.as_deref(),
        Some("у 1 срок ещё идёт")
    );
    assert_eq!(
        table(&r, "repeat_tariffs"),
        vec![
            (
                "Старт".to_string(),
                vec![
                    Some(3.0),
                    Some(0.0),
                    Some(2.0),
                    Some(66.7),
                    Some(0.0),
                    Some(18.0)
                ]
            ),
            (
                "Про".to_string(),
                vec![
                    Some(2.0),
                    Some(1.0),
                    Some(1.0),
                    Some(100.0),
                    Some(1.0),
                    Some(6.0)
                ]
            ),
        ]
    );
    assert_eq!(
        table_total(&r, "repeat_tariffs").unwrap()[0..4],
        [Some(5.0), Some(1.0), Some(3.0), Some(75.0)]
    );
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let Detail::Table { rows, .. } = &metric(&r, "repeat_tariffs").detail else {
        panic!("нет таблицы");
    };
    for (list, value) in bars
        .iter()
        .map(|b| (b.list.as_ref().unwrap(), b.value))
        .chain(
            rows.iter()
                .map(|r| (r.list.as_ref().unwrap(), r.cells[0].unwrap())),
        )
    {
        let q = ListQuery {
            set: list.set.clone(),
            slice: list.slice.clone(),
            from: list.from,
            to: list.to,
            ..ListQuery::default()
        };
        let found = page(&ctx, &owner(), &q, now()).await.unwrap();
        assert_eq!(found.total as f64, value, "{:?}", list.slice);
    }
}
