use super::super::campaigns::{CampaignRow, collect, collect_sources, workbook};
use super::super::query::SourceFilter;
use super::*;
use crate::catalog::testing::{TestCore, context};
use crate::module::Module;
use sn_store::testing::test_store;
use std::io::{Cursor, Read};

fn row(source: &str, campaign: &str, n: [i64; 4]) -> CampaignRow {
    CampaignRow {
        source: source.into(),
        campaign: campaign.into(),
        arrived: n[0],
        tried: n[1],
        connected: n[2],
        paid: n[3],
    }
}

fn sheet(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name("xl/worksheets/sheet1.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

async fn people(store: &Store) -> Seed {
    let seed = Seed {
        store: store.clone(),
    };
    let cat = seed.category("Основные").await;
    let tariff = seed.tariff(cat, "Старт").await;
    seed.client(utc(2026, 3, 4, 10), "bot", None).await;
    for (source, campaign, at) in [
        ("blogger", "osen", utc(2026, 3, 5, 10)),
        ("blogger", "osen", utc(2026, 3, 6, 10)),
        ("blogger", "", utc(2026, 3, 7, 10)),
        ("=cmd", "promo", utc(2026, 3, 8, 10)),
        ("blogger", "osen", utc(2026, 2, 8, 10)),
    ] {
        seed.client(at, "bot", Some((source, campaign))).await;
    }
    let same = seed
        .client(utc(2026, 3, 9, 10), "bot", Some(("blogger", "osen")))
        .await;
    let sub = seed.subscription(same, "paid", Some(tariff)).await;
    seed.buy(Buy {
        client: same,
        kind: "trial",
        at: utc(2026, 3, 9, 11),
        ..Buy::default()
    })
    .await;
    seed.buy(Buy {
        client: same,
        subscription: Some(sub),
        at: utc(2026, 3, 10, 9),
        tariff: Some(tariff),
        total: 30_000,
        amount: 30_000,
        ..Buy::default()
    })
    .await;
    seed.exec(&format!(
        "UPDATE subscriptions SET first_connected_at = '2026-03-09 12:00+00' WHERE id = {sub}; \
         UPDATE client_utm SET medium = 'story' WHERE client_id = {same}; \
         UPDATE client_utm SET campaign = NULL WHERE campaign = ''; \
         INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"') \
           ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value"
    ))
    .await;
    spans::refresh(store, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    seed
}

#[tokio::test]
async fn короткий_отчёт_складывает_каналы_и_берёт_только_метки() {
    let Some(db) = test_store().await else {
        return;
    };
    people(&db.store).await;
    let (start, end) = (utc(2026, 2, 28, 21), utc(2026, 3, 31, 21));
    let all = collect(&db.store, start, end, now(), None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        all,
        vec![
            row("blogger", "osen", [3, 1, 1, 1]),
            row("blogger", "", [1, 0, 0, 0]),
            row("=cmd", "promo", [1, 0, 0, 0]),
        ]
    );
    let one = SourceFilter::parse("utm:blogger/osen");
    let found = collect(&db.store, start, end, now(), one.as_ref())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found, vec![row("blogger", "osen", [3, 1, 1, 1])]);
    let found = collect(&db.store, start, end, now(), Some(&SourceFilter::Gift))
        .await
        .unwrap()
        .unwrap();
    assert!(found.is_empty());
    let minute = chrono::Duration::minutes(1);
    let found = collect(
        &db.store,
        utc(2026, 3, 5, 10),
        utc(2026, 3, 6, 10) + minute,
        now(),
        one.as_ref(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(found[0].arrived, 2);
    let found = collect(
        &db.store,
        utc(2026, 3, 5, 10) + minute,
        utc(2026, 3, 6, 10),
        now(),
        one.as_ref(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(found.iter().all(|r| r.arrived == 0));
}

#[tokio::test]
async fn отчёт_по_списку_источников_не_показывает_чужих_и_отвечает_нулями() {
    let Some(db) = test_store().await else {
        return;
    };
    people(&db.store).await;
    let (start, end) = (utc(2026, 2, 28, 21), utc(2026, 3, 31, 21));
    let ask = |sources: Vec<&str>| {
        let sources: Vec<String> = sources.into_iter().map(str::to_string).collect();
        let store = db.store.clone();
        async move {
            collect_sources(&store, start, end, now(), &sources)
                .await
                .unwrap()
                .unwrap()
        }
    };
    assert_eq!(
        ask(vec!["=cmd", "vesna"]).await,
        vec![row("=cmd", "promo", [1, 0, 0, 0]), row("vesna", "", [0; 4])]
    );
    assert_eq!(ask(vec!["vesna"]).await, vec![row("vesna", "", [0; 4])]);
    assert!(ask(vec![]).await.is_empty());
}

#[test]
fn файл_из_шести_столбцов_с_итогом_и_без_формул() {
    let body = sheet(
        &workbook(&[
            row("=cmd", "promo", [5, 4, 3, 2]),
            row("blogger", "", [1, 0, 0, 0]),
        ])
        .unwrap(),
    );
    for title in [
        "Источник",
        "Кампания",
        "Пришли",
        "Попробовали",
        "Подключились",
        "Оплатили",
    ] {
        assert!(body.contains(&format!(">{title}</t>")), "{title}");
    }
    assert!(!body.contains("<f>") && !body.contains("r=\"G1\""));
    assert!(body.contains(
        "<c r=\"A2\" s=\"0\" t=\"inlineStr\"><is><t xml:space=\"preserve\">=cmd</t></is></c>"
    ));
    assert!(body.contains(">без кампании</t>"));
    assert!(body.contains(">Итого</t>"));
    assert!(body.contains("<c r=\"C4\" s=\"3\"><v>6</v></c>"));
    let body = sheet(&workbook(&[row("blogger", "osen", [1, 0, 0, 0])]).unwrap());
    assert!(!body.contains("Итого"));
}

#[tokio::test]
async fn файл_отдаётся_только_с_правом_деньги() {
    use tower::ServiceExt;
    let Some(db) = test_store().await else {
        return;
    };
    people(&db.store).await;
    let core = TestCore::new(&db.store);
    let router = super::super::AnalyticsModule
        .admin_routes(context(&db.store, &core, Currency::Rub))
        .unwrap();
    let ask = |who: AdminPrincipal| {
        let request = axum::http::Request::get(
            "/sources.xlsx?from=2026-03-01&to=2026-03-31&source=utm:blogger",
        )
        .extension(who)
        .body(axum::body::Body::empty())
        .unwrap();
        router.clone().oneshot(request)
    };
    let denied = ask(principal(
        AdminRole::Custom,
        None,
        &[Permission::ClientsRead],
    ))
    .await
    .unwrap();
    assert_eq!(denied.status(), axum::http::StatusCode::FORBIDDEN);
    let response = ask(principal(AdminRole::Custom, None, &[Permission::Money]))
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"sources-2026-03-01-2026-03-31.xlsx\""
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body = sheet(&bytes);
    assert!(body.contains(">blogger</t>") && !body.contains("=cmd"));
}
