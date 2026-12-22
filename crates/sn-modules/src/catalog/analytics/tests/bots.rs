use super::super::lists::{ListQuery, page};
use super::money::scene;
use super::*;
use crate::catalog::testing::{TestCore, context};
use sn_store::testing::test_store;

const NAMES: [&str; 6] = [
    "Основной бот",
    "Резерв",
    "Старый бот",
    "Бот 999009",
    "Без бота",
    "Бот не записан",
];

async fn bots_scene(s: &super::money::Scene) {
    s.seed
        .exec(&format!(
            "INSERT INTO multi_bots (bot_id, name, username) VALUES (777001, 'Резерв', 'reserve_bot'), (777002, 'Пустой', NULL); \
             INSERT INTO multi_bot_removed (bot_id, name, removed_at) VALUES (888002, 'Старый бот', '2026-04-02 10:00+00'); \
             INSERT INTO settings (key, value) VALUES ('bot.username', '\"main_bot\"') ON CONFLICT (key) DO NOTHING; \
             INSERT INTO client_first_bots (client_id, bot_id, recorded) VALUES \
               ({}, 0, false), ({}, 777001, true), ({}, 888002, true), ({}, 999009, false)",
            s.a, s.c, s.d, s.e
        ))
        .await;
}

#[tokio::test]
async fn каждый_клиент_у_одного_бота_а_итоги_сходятся_с_другими_вкладками() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    bots_scene(&s).await;
    let ask = || month(3, Compare::Prev);
    let r = ctx_report(&db.store, "bots", ask()).await;
    let rows = table(&r, "bots_came");
    let labels: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        labels,
        [
            NAMES[0],
            NAMES[1],
            "Пустой",
            NAMES[2],
            NAMES[3],
            NAMES[4],
            NAMES[5]
        ]
    );
    let total = table_total(&r, "bots_came").unwrap();
    for (i, cell) in total.iter().enumerate() {
        if i != 3 {
            let sum: f64 = rows.iter().filter_map(|r| r.1[i]).sum();
            assert_eq!(Some(sum), *cell, "колонка {i}");
        }
    }
    let clients = ctx_report(&db.store, "clients", ask()).await;
    let money = ctx_report(&db.store, "money", ask()).await;
    let sources = ctx_report(&db.store, "sources", ask()).await;
    for (mine, other, key) in [
        ("bots_came", &clients, "registrations"),
        ("bots_trials", &clients, "trials"),
        ("bots_active", &clients, "active_subs"),
        ("bots_revenue", &money, "revenue"),
        ("bots_conversion", &sources, "conversion"),
    ] {
        assert_eq!(value(&r, mine), value(other, key), "{key}");
        if mine != "bots_active" {
            assert_eq!(metric(&r, mine).prev, metric(other, key).prev, "{key}");
        }
    }
    let cell = |name: &str, i: usize| rows.iter().find(|r| r.0 == name).unwrap().1[i];
    assert_eq!(cell("Резерв", 0), Some(1.0));
    assert_eq!(cell("Резерв", 5), Some(50_000.0));
    assert_eq!(cell("Без бота", 5), Some(89_000.0));
}

#[tokio::test]
async fn списки_открывают_ровно_тех_кто_в_строке_и_удалённые_не_теряют_оплат() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    bots_scene(&s).await;
    let before = value(
        &ctx_report(&db.store, "bots", month(3, Compare::None)).await,
        "bots_revenue",
    );
    s.seed
        .exec(&format!(
            "UPDATE clients SET deleted_at = now() WHERE id = {}",
            s.c
        ))
        .await;
    let r = ctx_report(&db.store, "bots", month(3, Compare::None)).await;
    assert_eq!(value(&r, "bots_revenue"), before);
    let rows = table(&r, "bots_came");
    let ctx = context(&db.store, &TestCore::new(&db.store), Currency::Rub);
    let keys = [
        "0", "777001", "777002", "888002", "999009", "none", "unknown",
    ];
    let sets = [
        (0, "registered"),
        (1, "trials"),
        (2, "first_paid"),
        (4, "active"),
    ];
    for (row, key) in rows.iter().zip(keys) {
        for (i, set) in sets {
            let found = page(
                &ctx,
                &owner(),
                &ListQuery {
                    set: set.into(),
                    slice: Some(format!("bot:{key}")),
                    from: Some(day(2026, 3, 1)),
                    to: Some(day(2026, 3, 31)),
                    ..ListQuery::default()
                },
                now(),
            )
            .await
            .unwrap_or_else(|_| panic!("{set} {key}"));
            assert_eq!(Some(found.total as f64), row.1[i], "{set} {}", row.0);
        }
        let paid = page(
            &ctx,
            &owner(),
            &ListQuery {
                set: "revenue".into(),
                slice: Some(format!("bot:{key}")),
                from: Some(day(2026, 3, 1)),
                to: Some(day(2026, 3, 31)),
                ..ListQuery::default()
            },
            now(),
        )
        .await
        .unwrap_or_else(|_| panic!("revenue {key}"));
        let sum: i64 = paid.items.iter().filter_map(|i| i.amount).sum();
        assert_eq!(Some(sum as f64), row.1[5], "{}", row.0);
    }
}

#[tokio::test]
async fn номер_основного_бота_в_старых_данных_считается_основным() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    bots_scene(&s).await;
    spans::refresh(&db.store, Currency::Rub, Some(chrono::Duration::zero()))
        .await
        .unwrap();
    let c = Ctx {
        store: &db.store,
        range: range(&month(3, Compare::None), msk(), now()).unwrap(),
        filters: Filters::default(),
        currency: Currency::Rub,
        titles: titles(),
        names: Default::default(),
    };
    let groups = super::super::bots::build(&c, Some(999_009)).await.unwrap();
    let Detail::Table { rows, .. } = &groups[0].metrics[0].detail else {
        panic!("нет таблицы");
    };
    assert!(rows.iter().all(|r| r.label != "Бот 999009"));
    assert_eq!(rows[0].cells[0], Some(1.0));
}
