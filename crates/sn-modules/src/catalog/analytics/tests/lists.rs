use super::money::scene;
use super::*;
use crate::catalog::analytics::lists::{Devices, ListQuery, NAME, NAME_JOIN, needs_clients, page};
use crate::catalog::testing::{TestCore, context};
use crate::catalog::utm::links::{LinkInput, LinksQuery, check};
use axum::http::StatusCode;
use sn_store::testing::test_store;

fn march(set: &str, slice: Option<&str>) -> ListQuery {
    ListQuery {
        set: set.into(),
        slice: slice.map(str::to_string),
        from: Some(day(2026, 3, 1)),
        to: Some(day(2026, 3, 31)),
        ..ListQuery::default()
    }
}

fn devices(slice: &str) -> ListQuery {
    ListQuery {
        set: "devices".into(),
        slice: Some(slice.into()),
        ..ListQuery::default()
    }
}

#[tokio::test]
async fn кто_упёрся_в_лимит_устройств_виден_списком_как_в_виджете() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    s.seed
        .exec(&format!(
            "UPDATE subscriptions SET devices_count = 3, hwid_limit = 3, extra_devices = 1, \
               online_at = '2026-04-14 10:00+00', expire_at = '2026-05-01 12:00+00' WHERE client_id = {a}; \
             UPDATE subscriptions SET devices_count = 2, hwid_limit = 5 WHERE client_id = {b}; \
             UPDATE subscriptions SET devices_count = 0, hwid_limit = 2 WHERE client_id = {c}; \
             WITH fresh AS (INSERT INTO clients (registration_source, created_at) \
                 SELECT 'bot', '2026-03-01 10:00+00' FROM generate_series(1, 55) RETURNING id) \
             INSERT INTO subscriptions (client_id, kind, tariff_id, devices_count, hwid_limit, online_at, expire_at) \
               SELECT fresh.id, 'paid', {pro}, 2, 2, '2026-04-01 10:00+00'::timestamptz + fresh.id * interval '1 minute', \
                 '2026-06-01 10:00+00' FROM fresh; \
             INSERT INTO subscriptions (client_id, kind, tariff_id, devices_count, hwid_limit, ended_at) \
               VALUES ({d}, 'paid', {start}, 5, 5, '2026-04-01 10:00+00'); \
             INSERT INTO subscriptions (client_id, kind, tariff_id, devices_count, hwid_limit, expire_at) \
               VALUES ({d}, 'paid', {start}, 5, 5, '2026-04-10 10:00+00'); \
             INSERT INTO subscriptions (client_id, kind, tariff_id, devices_count, hwid_limit, status) \
               VALUES ({d}, 'paid', {start}, 5, 5, 'disabled'); \
             INSERT INTO subscriptions (client_id, kind, tariff_id, devices_count, hwid_limit) \
               VALUES ({d}, 'paid', {start}, 7, 0); \
             INSERT INTO subscriptions (client_id, kind, devices_count) VALUES ({e}, 'gift', 4)",
            a = s.a,
            b = s.b,
            c = s.c,
            d = s.d,
            e = s.e,
            start = s.start,
            pro = s.pro
        ))
        .await;
    let mut r = ctx_report(&db.store, "clients", month(4, Compare::None)).await;
    assert_eq!(value(&r, "devices"), 56.0);
    let Detail::Bars { bars, list, .. } = &metric(&r, "devices").detail else {
        panic!("у устройств нет столбиков");
    };
    let list = list.as_ref().expect("у виджета нет списка");
    assert_eq!(
        (list.set.as_str(), list.slice.as_deref()),
        ("devices", Some("full"))
    );
    assert_eq!(
        bars.iter().map(|b| b.value).collect::<Vec<_>>(),
        vec![2.0, 0.0, 56.0, 1.0, 1.0, 1.0]
    );
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    for bar in bars {
        let link = bar.list.as_ref().expect("у столбика нет списка");
        assert!(link.title.is_some(), "{}", bar.label);
        let q = ListQuery {
            set: link.set.clone(),
            slice: link.slice.clone(),
            ..ListQuery::default()
        };
        let found = page(&ctx, &owner(), &q, now()).await.unwrap();
        assert_eq!(found.total as f64, bar.value, "{}", bar.label);
    }

    let full = page(&ctx, &owner(), &devices("full"), now()).await.unwrap();
    assert_eq!((full.total, full.items.len(), full.more), (56, 50, true));
    let first = &full.items[0];
    assert_eq!(first.client_id, s.a);
    assert_eq!(first.what, "Старт · докуплено 1 · до 01.05.2026");
    assert_eq!(first.at, Some(utc(2026, 4, 14, 10)));
    assert_eq!(
        first.devices,
        Some(Devices {
            count: Some(3),
            limit: Some(3)
        })
    );
    assert_eq!(full.items[1].what, "Про · до 01.06.2026");
    let rest = ListQuery {
        page: Some(1),
        ..devices("full")
    };
    let next = page(&ctx, &owner(), &rest, now()).await.unwrap();
    assert_eq!((next.total, next.items.len(), next.more), (56, 6, false));
    let all: Vec<_> = full.items.iter().chain(&next.items).collect();
    assert!(all.iter().all(|i| matches!(
        i.devices,
        Some(Devices { count: Some(c), limit: Some(l) }) if l > 0 && c >= l
    )));
    let mut seen: Vec<i64> = all.iter().map(|i| i.client_id).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 56);
    let whole = ListQuery {
        slice: None,
        ..devices("full")
    };
    assert_eq!(page(&ctx, &owner(), &whole, now()).await.unwrap().total, 56);

    let none = page(&ctx, &owner(), &devices("none"), now()).await.unwrap();
    let mut counts: Vec<Option<i32>> = none
        .items
        .iter()
        .map(|i| i.devices.and_then(|d| d.count))
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, vec![None, Some(0)]);

    let start = ListQuery {
        tariff: Some(s.start),
        ..devices("full")
    };
    let only = page(&ctx, &owner(), &start, now()).await.unwrap();
    assert_eq!((only.total, only.items[0].client_id), (1, s.a));
    let filtered_report = ctx_report(
        &db.store,
        "clients",
        filtered(month(4, Compare::None), |q| q.tariff = Some(s.start)),
    )
    .await;
    assert_eq!(value(&filtered_report, "devices"), 1.0);

    let wrong = page(&ctx, &owner(), &devices("7"), now())
        .await
        .unwrap_err();
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);

    let money_key = principal(AdminRole::Admin, Some(7), &[Permission::Money]);
    let denied = page(&ctx, &money_key, &devices("full"), now())
        .await
        .unwrap_err();
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(
        page(&ctx, &money_key, &march("revenue", None), now())
            .await
            .is_ok()
    );
    let reader = principal(
        AdminRole::Admin,
        Some(7),
        &[Permission::Money, Permission::ClientsRead],
    );
    let seen_by_reader = page(&ctx, &reader, &devices("full"), now()).await.unwrap();
    assert_eq!(seen_by_reader.total, 56);
    let admin = principal(AdminRole::Admin, None, &[]);
    assert!(page(&ctx, &admin, &devices("full"), now()).await.is_ok());

    let shown = serde_json::to_string(&r).unwrap();
    assert!(shown.contains("\"set\":\"devices\""));
    r.hide_lists(|l| needs_clients(&l.set));
    let hidden = serde_json::to_string(&r).unwrap();
    assert!(!hidden.contains("\"set\":\"devices\""));
    assert!(hidden.contains("\"set\":\"active\""));
}

#[tokio::test]
async fn списки_за_цифрами_совпадают_с_цифрами() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    spans::refresh(&db.store, Currency::Rub, None)
        .await
        .unwrap();
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let renewals = page(
        &ctx,
        &owner(),
        &march("revenue", Some("kind:renewal")),
        now(),
    )
    .await
    .unwrap();
    assert_eq!(renewals.total, 1);
    assert_eq!(renewals.items[0].client_id, s.b);
    assert_eq!(renewals.items[0].amount, Some(89_000));
    assert!(renewals.items[0].what.starts_with("Продления"));
    let all = page(&ctx, &owner(), &march("revenue", None), now())
        .await
        .unwrap();
    assert_eq!(all.total, 4);
    let registered = page(&ctx, &owner(), &march("registered", None), now())
        .await
        .unwrap();
    assert_eq!(registered.total, 4);
    let bots = page(
        &ctx,
        &owner(),
        &march("registered", Some("channel:bot")),
        now(),
    )
    .await
    .unwrap();
    assert_eq!(bots.total, 3);
    let fresh = page(&ctx, &owner(), &march("mrr_new", None), now())
        .await
        .unwrap();
    assert_eq!(fresh.total, 3);
    let yk = page(
        &ctx,
        &owner(),
        &march("invoices", Some("provider:yookassa")),
        now(),
    )
    .await
    .unwrap();
    assert_eq!(yk.total, 2);
    let vk = page(&ctx, &owner(), &march("source", Some("utm:vk")), now())
        .await
        .unwrap();
    assert_eq!(vk.total, 1);
    assert_eq!(vk.items[0].client_id, s.e);
}

#[tokio::test]
async fn ссылки_меток_проверяются_и_получают_цифры() {
    let Some(db) = test_store().await else {
        return;
    };
    let _s = scene(db.store.clone()).await;
    let input = |source: &str, campaign: &str| LinkInput {
        title: "Паблики про игры".into(),
        source: source.into(),
        medium: None,
        campaign: Some(campaign.into()),
        content: None,
        term: None,
        budget: None,
    };
    let (_, utm) = check(&input("vk", "games")).unwrap();
    assert_eq!(utm.to_param(), "s_vk__k_games");
    assert!(check(&input("вк", "games")).is_err());
    assert!(check(&input("vk", "a__b")).is_err());
    assert!(check(&input("vk", &"x".repeat(60))).is_err());
    assert!(
        check(&LinkInput {
            title: " ".into(),
            ..input("vk", "games")
        })
        .is_err()
    );
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("INSERT INTO utm_links (title, source, campaign) VALUES ('Паблики про игры', 'vk', 'games')")
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query("INSERT INTO settings (key, value) VALUES ('bot.username', '\"example_vpn_bot\"'), ('core.currency', '\"RUB\"') ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    spans::refresh(&db.store, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    let q = LinksQuery {
        from: Some(day(2026, 2, 1)),
        to: Some(day(2026, 3, 31)),
    };
    let found = crate::catalog::utm::links::page(&ctx, &q, now(), true)
        .await
        .unwrap();
    assert_eq!(found.bot.as_deref(), Some("example_vpn_bot"));
    assert!(!found.preparing);
    assert_eq!(found.links.len(), 1);
    assert_eq!(found.links[0].param, "s_vk__k_games");
    assert_eq!(
        (
            found.links[0].stats.registrations,
            found.links[0].stats.paid,
            found.links[0].stats.revenue
        ),
        (1, 1, 15_000)
    );
    assert_eq!(found.stray.len(), 1);
    assert_eq!(found.stray[0].source_key, "tiktok");
    assert_eq!(found.stray[0].registrations, 1);
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("UPDATE utm_links SET archived_at = now() WHERE source = 'vk'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let after = crate::catalog::utm::links::page(&ctx, &q, now(), true)
        .await
        .unwrap();
    assert!(after.links.is_empty());
    assert_eq!(after.archived.len(), 1);
    assert!(after.archived[0].link.archived_at.is_some());
    let old = &after.archived[0].stats;
    assert_eq!((old.registrations, old.paid, old.revenue), (1, 1, 15_000));
    assert!(!after.stray.iter().any(|s| s.source_key == "vk"));
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO utm_links (title, source, campaign) VALUES ('Игры снова', 'vk', 'games')",
        )
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let twin = crate::catalog::utm::links::page(&ctx, &q, now(), true)
        .await
        .unwrap();
    assert_eq!(twin.links.len(), 1);
    assert_eq!(twin.links[0].link.title, "Игры снова");
    assert_eq!(twin.links[0].stats.registrations, 1);
    assert_eq!(twin.archived.len(), 1);
    assert_eq!(twin.archived[0].stats.registrations, 0);
    {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query("DELETE FROM utm_links WHERE source = 'vk'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let gone = crate::catalog::utm::links::page(&ctx, &q, now(), true)
        .await
        .unwrap();
    assert!(gone.links.is_empty() && gone.archived.is_empty());
    let vk = gone
        .stray
        .iter()
        .find(|s| s.source_key == "vk" && s.campaign == "games")
        .unwrap();
    assert_eq!((vk.registrations, vk.paid, vk.revenue), (1, 1, 15_000));
}

#[tokio::test]
async fn клиент_сервиса_входа_назван_началом_почты_или_логином() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let at = utc(2026, 3, 5, 10);
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(seed.client(at, "web", None).await);
    }
    seed.exec(&format!(
        "INSERT INTO client_identities (client_id, kind, value, meta) VALUES \
         ({a}, 'yandex', 'id:1', '{{\"email\": \"ivan.petrov@example.com\", \"login\": \"vanya\"}}'), \
         ({b}, 'yandex', 'id:2', '{{\"login\": \"olga-login\"}}'), \
         ({c}, 'yandex', 'id:3', '{{}}'), \
         ({d}, 'yandex', 'id:4', '{{\"email\": \"other@example.com\"}}'), \
         ({d}, 'telegram', '704', '{{\"username\": \"dima_demo\"}}')",
        a = ids[0],
        b = ids[1],
        c = ids[2],
        d = ids[3],
    ))
    .await;
    let mut conn = db.store.conn().await.unwrap();
    let names: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {NAME} FROM unnest($1::bigint[]) x(client_id) {NAME_JOIN} ORDER BY x.client_id"
    ))
    .bind(&ids)
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        names,
        [
            "ivan.petrov".to_string(),
            "olga-login".into(),
            format!("клиент №{}", ids[2]),
            "@dima_demo".into(),
        ]
    );
    drop(conn);
    db.cleanup().await;
}
