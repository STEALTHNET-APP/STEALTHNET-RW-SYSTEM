use super::store::{self, Visitor};
use super::*;
use crate::catalog::analytics::campaigns::CampaignRow;
use crate::catalog::analytics::metric::Detail;
use crate::catalog::analytics::tests::{Buy, Seed, ctx_report, month, utc};
use crate::catalog::analytics::{query::Compare, sources as stats, spans};
use crate::catalog::testing::{TestCore, context};
use chrono::{Duration, NaiveDate};
use sn_domain::ids::AdminId;
use sn_domain::money::Currency;
use sn_store::Db;
use sn_store::testing::{TestDb, test_store};
use std::io::{Cursor, Read};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const PARTNER: i64 = 5_120_044_871;

struct Bench {
    db: TestDb,
    seed: Seed,
    core: Arc<TestCore>,
    ctx: ModuleContext,
}

async fn bench() -> Option<Bench> {
    let db = test_store().await?;
    let seed = Seed {
        store: db.store.clone(),
    };
    seed.exec(
        "INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"'), \
           ('remnawave.utc_offset_minutes', '180') \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .await;
    let core = TestCore::new(&db.store);
    core.modules_on.store(true, Ordering::SeqCst);
    let ctx = context(&db.store, &core, Currency::Rub);
    Some(Bench {
        db,
        seed,
        core,
        ctx,
    })
}

impl Bench {
    async fn ready(&self) {
        spans::refresh(&self.db.store, Currency::Rub, Some(Duration::zero()))
            .await
            .unwrap();
    }

    async fn open(&self, id: i64, sources: &[&str]) {
        let sources: Vec<String> = sources.iter().map(|s| s.to_string()).collect();
        let mut conn = self.db.store.conn().await.unwrap();
        let admin: i64 = sqlx::query_scalar(
            "INSERT INTO admins (email, password_hash, role) VALUES ('o@example.com', 'x', 'owner') \
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .fetch_optional(conn.conn())
        .await
        .unwrap()
        .unwrap_or(1);
        assert!(
            store::add(&mut conn, id, "Партнёр", &sources, AdminId(admin))
                .await
                .unwrap()
        );
    }

    async fn ask(&self, id: i64, text: &str) -> Reply {
        by_text(&self.ctx, &visitor(id), text).await.unwrap()
    }
}

fn visitor(id: i64) -> Visitor {
    Visitor {
        telegram_id: id,
        name: "Глеб".into(),
        username: Some("gleb_promo".into()),
    }
}

fn unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn table(reply: &Reply) -> Vec<Vec<String>> {
    let Reply::File(report) = reply else {
        panic!("{reply:?}");
    };
    let mut zip = zip::ZipArchive::new(Cursor::new(&report.bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("xl/worksheets/sheet1.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml.split("<row ")
        .skip(1)
        .map(|row| {
            row.split("<c r=")
                .skip(1)
                .map(|cell| {
                    let (open, close) = if cell.contains("<v>") {
                        ("<v>", "</v>")
                    } else {
                        ("preserve\">", "</t>")
                    };
                    cell.split_once(open)
                        .and_then(|(_, rest)| rest.split_once(close))
                        .map(|(text, _)| unescape(text))
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect()
}

fn line(cells: [&str; 6]) -> Vec<String> {
    cells.map(str::to_string).to_vec()
}

const HEAD: [&str; 6] = [
    "Источник",
    "Кампания",
    "Пришли",
    "Попробовали",
    "Подключились",
    "Оплатили",
];

async fn arrivals(bench: &Bench) {
    let cat = bench.seed.category("Основные").await;
    let tariff = bench.seed.tariff(cat, "Старт").await;
    for (source, campaign, at) in [
        ("north_blog", "osen", utc(2026, 3, 1, 0)),
        ("north_blog", "osen", utc(2026, 3, 6, 10)),
        ("north_blog", "", utc(2026, 3, 7, 10)),
        ("north_blog", "osen", utc(2026, 2, 8, 10)),
        ("North_Blog", "zima", utc(2026, 3, 8, 10)),
        ("tg_city", "osen", utc(2026, 3, 8, 10)),
    ] {
        bench.seed.client(at, "bot", Some((source, campaign))).await;
    }
    let payer = bench
        .seed
        .client(utc(2026, 3, 31, 20), "bot", Some(("north_blog", "osen")))
        .await;
    let sub = bench.seed.subscription(payer, "paid", Some(tariff)).await;
    bench
        .seed
        .buy(Buy {
            client: payer,
            kind: "trial",
            at: utc(2026, 3, 31, 21),
            ..Buy::default()
        })
        .await;
    bench
        .seed
        .buy(Buy {
            client: payer,
            subscription: Some(sub),
            at: utc(2026, 4, 2, 9),
            tariff: Some(tariff),
            total: 30_000,
            amount: 30_000,
            ..Buy::default()
        })
        .await;
    bench
        .seed
        .exec(&format!(
            "UPDATE subscriptions SET first_connected_at = '2026-04-01 12:00+00' WHERE id = {sub}; \
             UPDATE client_utm SET campaign = NULL WHERE campaign = ''"
        ))
        .await;
    bench.ready().await;
}

#[tokio::test]
async fn числа_в_файле_те_же_что_в_аналитике_по_источникам() {
    let Some(bench) = bench().await else { return };
    arrivals(&bench).await;
    bench.open(PARTNER, &["north_blog"]).await;
    let march = "01:03:2026:00:00|31:03:2026:23:59";
    for text in [
        format!("{march}|north_blog"),
        format!(" {} | NORTH_blog ", march.replace('|', " | ")),
    ] {
        let reply = bench.ask(PARTNER, &text).await;
        let Reply::File(report) = &reply else {
            panic!("{reply:?}");
        };
        assert_eq!(report.period, "01.03.2026 00:00 – 31.03.2026 23:59");
        assert_eq!(report.sources, ["north_blog"]);
        assert_eq!(report.name, "north_blog-2026-03-01-2026-03-31.xlsx");
        assert_eq!(
            table(&reply),
            [
                line(HEAD),
                line(["north_blog", "osen", "3", "1", "1", "1"]),
                line(["north_blog", "без кампании", "1", "0", "0", "0"]),
                line(["North_Blog", "zima", "1", "0", "0", "0"]),
                line(["Итого", "", "5", "1", "1", "1"]),
            ]
        );
    }
    let mut found = stats::stats(
        &bench.db.store,
        utc(2026, 2, 28, 21),
        utc(2026, 3, 31, 21),
        utc(2026, 4, 15, 12),
        &Default::default(),
    )
    .await
    .unwrap();
    found.retain(|s| s.source_key.to_lowercase() == "north_blog");
    let total = |pick: fn(&stats::SourceStat) -> i64| found.iter().map(pick).sum::<i64>();
    assert_eq!(
        [
            total(|s| s.registrations),
            total(|s| s.trials),
            total(|s| s.connected),
            total(|s| s.paid)
        ],
        [5, 1, 1, 1]
    );
    let report = ctx_report(&bench.db.store, "sources", month(3, Compare::None)).await;
    let shown = report
        .groups
        .iter()
        .flat_map(|group| group.metrics.iter())
        .find_map(|metric| match &metric.detail {
            Detail::Table { columns, rows, .. } => rows
                .iter()
                .find(|row| row.label == "north_blog")
                .map(|row| (columns.clone(), row.cells.clone())),
            _ => None,
        })
        .unwrap();
    let cell = |name: &str| {
        let at = shown.0.iter().position(|c| c.title == name).unwrap();
        shown.1[at]
    };
    assert_eq!(cell("Пришли"), Some(4.0));
    assert_eq!(cell("Подключились"), Some(1.0));
    assert_eq!(cell("Оплатили"), Some(1.0));
    let mut conn = bench.db.store.conn().await.unwrap();
    let person = store::person(&mut conn, PARTNER).await.unwrap().unwrap();
    assert!(person.last_at.is_some());
    assert_eq!(
        person.last_request.as_deref(),
        Some("north_blog: 01.03.2026 00:00 – 31.03.2026 23:59")
    );
    assert_eq!(person.username.as_deref(), Some("gleb_promo"));
    drop(conn);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn граница_до_минуты_в_поясе_панели_и_обе_включительно() {
    let Some(bench) = bench().await else { return };
    bench
        .seed
        .exec(
            "INSERT INTO clients (registration_source, created_at) VALUES \
               ('bot', '2026-03-05 08:59:59.999+00'), ('bot', '2026-03-05 09:00:00+00'), \
               ('bot', '2026-03-05 09:30:59.999+00'), ('bot', '2026-03-05 09:31:00+00'); \
             INSERT INTO client_utm (client_id, source, campaign, start_param, registration_source, created_at) \
               SELECT id, 'tg_city', 'a', 's_tg_city', 'bot', created_at FROM clients",
        )
        .await;
    bench.ready().await;
    bench.open(PARTNER, &["tg_city"]).await;
    for (text, arrived) in [
        ("05:03:2026:12:00|05:03:2026:12:30|tg_city", "2"),
        ("05:03:2026:11:59|05:03:2026:12:31|tg_city", "4"),
        ("05:03:2026:12:30|05:03:2026:12:30|tg_city", "1"),
        ("05:03:2026:12:31|05:03:2026:12:31|tg_city", "1"),
        ("05:03:2026:09:00|05:03:2026:09:31|tg_city", "0"),
    ] {
        let rows = table(&bench.ask(PARTNER, text).await);
        assert_eq!(rows[1][2], arrived, "{text}: {rows:?}");
    }
    bench
        .seed
        .exec("UPDATE settings SET value = '-330' WHERE key = 'remnawave.utc_offset_minutes'")
        .await;
    let rows = table(
        &bench
            .ask(PARTNER, "05:03:2026:03:30|05:03:2026:04:00|tg_city")
            .await,
    );
    assert_eq!(rows[1][2], "2", "{rows:?}");
    bench.db.cleanup().await;
}

#[tokio::test]
async fn никто_не_пришёл_файл_с_нулями() {
    let Some(bench) = bench().await else { return };
    arrivals(&bench).await;
    bench.open(PARTNER, &["radio_mix", "north_blog"]).await;
    let reply = bench
        .ask(PARTNER, "01:01:2025:00:00|02:01:2025:00:00|radio_mix")
        .await;
    assert_eq!(
        table(&reply),
        [
            line(HEAD),
            line(["radio_mix", "без кампании", "0", "0", "0", "0"])
        ]
    );
    let reply = bench
        .ask(PARTNER, "01:01:2025:00:00|02:01:2025:00:00|north_blog")
        .await;
    let rows = table(&reply);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[1][0].eq_ignore_ascii_case("north_blog"), "{rows:?}");
    bench.db.cleanup().await;
}

#[tokio::test]
async fn чужое_закрытое_и_выключенное_молчат() {
    let Some(bench) = bench().await else { return };
    arrivals(&bench).await;
    let mine = "01:03:2026:00:00|31:03:2026:23:59|north_blog";
    assert_eq!(bench.ask(PARTNER, mine).await, Reply::Silent);
    bench.open(PARTNER, &["north_blog"]).await;
    for text in [
        "01:03:2026:00:00|31:03:2026:23:59|tg_city",
        "01:03:2026:00:00|31:03:2026:23:59|north",
        "01:03:2026:00:00|31:03:2026:23:59|north_blog_",
        "01:03:2026:00:00|31:03:2026:23:59|%",
        "01:03:2026:00:00|31:03:2026:23:59",
        "31:03:2026:23:59|01:03:2026:00:00|north_blog",
        "32:03:2026:00:00|33:03:2026:23:59|north_blog",
        "привет",
    ] {
        assert_eq!(bench.ask(PARTNER, text).await, Reply::Silent, "{text}");
    }
    assert!(matches!(bench.ask(PARTNER, mine).await, Reply::File(_)));
    bench.core.limited.store(true, Ordering::SeqCst);
    assert_eq!(bench.ask(PARTNER, mine).await, Reply::TooOften);
    assert_eq!(
        bench
            .ask(PARTNER, "01:03:2026:00:00|31:03:2026:23:59|tg_city")
            .await,
        Reply::Silent
    );
    bench.core.limited.store(false, Ordering::SeqCst);
    {
        let mut conn = bench.db.store.conn().await.unwrap();
        store::pause(&mut conn, PARTNER, true).await.unwrap();
    }
    assert_eq!(bench.ask(PARTNER, mine).await, Reply::Silent);
    assert_eq!(
        by_button(&bench.ctx, &visitor(PARTNER), Quick::Week)
            .await
            .unwrap(),
        Reply::Silent
    );
    assert_eq!(
        hello(&bench.ctx, &visitor(PARTNER)).await.unwrap(),
        Hello::Stranger
    );
    {
        let mut conn = bench.db.store.conn().await.unwrap();
        assert!(store::waiting(&mut conn).await.unwrap().is_empty());
        store::pause(&mut conn, PARTNER, false).await.unwrap();
    }
    assert!(matches!(bench.ask(PARTNER, mine).await, Reply::File(_)));
    bench.core.modules_on.store(false, Ordering::SeqCst);
    assert_eq!(bench.ask(PARTNER, mine).await, Reply::Silent);
    assert_eq!(
        hello(&bench.ctx, &visitor(PARTNER)).await.unwrap(),
        Hello::Silent
    );
    bench.core.modules_on.store(true, Ordering::SeqCst);
    {
        let mut conn = bench.db.store.conn().await.unwrap();
        store::remove(&mut conn, PARTNER).await.unwrap();
    }
    assert_eq!(bench.ask(PARTNER, mine).await, Reply::Silent);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn старт_даёт_подсказку_своим_и_только_номер_остальным() {
    let Some(bench) = bench().await else { return };
    bench.ready().await;
    assert_eq!(
        hello(&bench.ctx, &visitor(700)).await.unwrap(),
        Hello::Stranger
    );
    assert_eq!(
        hello(&bench.ctx, &visitor(700)).await.unwrap(),
        Hello::Stranger
    );
    {
        let mut conn = bench.db.store.conn().await.unwrap();
        let waiting = store::waiting(&mut conn).await.unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].telegram_id, 700);
        assert_eq!(waiting[0].username.as_deref(), Some("gleb_promo"));
    }
    bench.open(700, &["north_blog", "tg_city"]).await;
    let Hello::Guide(guide) = hello(&bench.ctx, &visitor(700)).await.unwrap() else {
        panic!("нет подсказки");
    };
    assert_eq!(guide.sources, ["north_blog", "tg_city"]);
    assert_eq!(guide.zone, "UTC+3");
    let example = request::parse(&guide.example).unwrap();
    assert_eq!(example.source, "north_blog");
    {
        let mut conn = bench.db.store.conn().await.unwrap();
        assert!(store::waiting(&mut conn).await.unwrap().is_empty());
        let person = store::person(&mut conn, 700).await.unwrap().unwrap();
        assert_eq!(person.username.as_deref(), Some("gleb_promo"));
        for id in 1..=230_i64 {
            store::wait(
                &mut conn,
                &Visitor {
                    telegram_id: 10_000 + id,
                    ..visitor(0)
                },
            )
            .await
            .unwrap();
        }
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM stats_bot_waiting")
            .fetch_one(conn.conn())
            .await
            .unwrap();
        assert_eq!(kept, 200);
    }
    let reply = by_button(&bench.ctx, &visitor(700), Quick::Today)
        .await
        .unwrap();
    let rows = table(&reply);
    assert_eq!(rows.len(), 4, "{rows:?}");
    let Reply::File(report) = reply else {
        panic!("нет файла");
    };
    assert!(report.name.starts_with("sources-"), "{}", report.name);
    bench.core.limited.store(true, Ordering::SeqCst);
    assert_eq!(
        hello(&bench.ctx, &visitor(701)).await.unwrap(),
        Hello::Silent
    );
    bench.db.cleanup().await;
}

#[test]
fn часовой_пояс_и_имя_файла() {
    let zone = |minutes: i32| zone_text(FixedOffset::east_opt(minutes * 60).unwrap());
    assert_eq!(zone(180), "UTC+3");
    assert_eq!(zone(0), "UTC+0");
    assert_eq!(zone(-330), "UTC−5:30");
    let day = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
    let span = Span::days(day, day);
    assert_eq!(
        file_name(&span, &["а/б c".into()]),
        "____c-2026-12-09-2026-12-09.xlsx"
    );
}

#[test]
fn пустой_двойник_источника_не_показывается() {
    let row = |source: &str, arrived| CampaignRow {
        source: source.into(),
        arrived,
        ..CampaignRow::default()
    };
    let mut rows = vec![row("Tg_City", 3), row("tg_city", 0), row("vk_ads", 0)];
    sources::drop_twins(&mut rows);
    assert_eq!(rows, vec![row("Tg_City", 3), row("vk_ads", 0)]);
    let mut rows = vec![row("a", 0), row("A", 0)];
    sources::drop_twins(&mut rows);
    assert_eq!(rows, vec![row("a", 0)]);
}
