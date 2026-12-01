use super::money::{Scene, scene};
use super::*;
use crate::catalog::testing::{TestCore, context};
use crate::catalog::utm::links::{LinksQuery, page};
use crate::catalog::utm::steps::{self, Step, StepQuery};
use sn_domain::money::Money;
use sn_store::testing::test_store;

struct Ivan {
    only: i64,
    tried: i64,
    tried_connected: i64,
    paid_direct: i64,
    full: i64,
}

async fn ivan(s: &Scene) -> Ivan {
    let seed = &s.seed;
    let label = Some(("blogger_ivan", "nov"));
    let only = seed.client(utc(2026, 3, 2, 10), "bot", label).await;
    let tried = seed.client(utc(2026, 3, 3, 10), "web", label).await;
    let tried_connected = seed.client(utc(2026, 3, 4, 10), "bot", label).await;
    let paid_direct = seed.client(utc(2026, 3, 5, 10), "miniapp", label).await;
    let full = seed.client(utc(2026, 3, 6, 10), "bot", label).await;
    for (client, day) in [(tried, 3), (tried_connected, 4), (full, 6)] {
        seed.buy(Buy {
            client,
            kind: "trial",
            at: utc(2026, 3, day, 11),
            ..Buy::default()
        })
        .await;
    }
    for (client, day) in [(paid_direct, 7), (full, 9), (full, 20)] {
        let sub = seed.subscription(client, "paid", Some(s.start)).await;
        seed.buy(Buy {
            client,
            subscription: Some(sub),
            kind: "new",
            at: utc(2026, 3, day, 9),
            tariff: Some(s.start),
            total: 30_000,
            amount: 30_000,
            ..Buy::default()
        })
        .await;
    }
    let connected_sub = seed.subscription(tried_connected, "trial", None).await;
    seed.exec(&format!(
        "UPDATE subscriptions SET first_connected_at = '2026-03-04 12:00+00' WHERE id = {connected_sub}; \
         UPDATE subscriptions SET first_connected_at = '2026-03-08 12:00+00' WHERE client_id IN ({paid_direct}, {full}); \
         INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"') \
           ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value"
    ))
    .await;
    Ivan {
        only,
        tried,
        tried_connected,
        paid_direct,
        full,
    }
}

fn step(step: Step, from: Option<NaiveDate>, to: Option<NaiveDate>) -> StepQuery {
    StepQuery {
        step,
        source: "blogger_ivan".into(),
        medium: None,
        campaign: Some("nov".into()),
        from,
        to,
        page: None,
    }
}

#[tokio::test]
async fn шаги_воронки_метки_открываются_списками_клиентов() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let i = ivan(&s).await;
    spans::refresh(&db.store, Currency::Rub, None)
        .await
        .unwrap();
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let march = (Some(day(2026, 3, 1)), Some(day(2026, 3, 31)));
    let ids = |p: &crate::catalog::analytics::lists::ListPage| {
        p.items.iter().map(|x| x.client_id).collect::<Vec<_>>()
    };
    let arrived = steps::page(&ctx, &step(Step::Arrived, march.0, march.1), now(), true)
        .await
        .unwrap();
    assert_eq!(arrived.total, 5);
    assert_eq!(
        ids(&arrived),
        [i.full, i.paid_direct, i.tried_connected, i.tried, i.only]
    );
    assert_eq!(
        arrived.items[1].what,
        "Регистрация · мини-приложение · есть оплата"
    );
    assert_eq!(
        arrived.items[2].what,
        "Регистрация · бот · подключение без оплаты"
    );
    assert_eq!(
        arrived.items[3].what,
        "Регистрация · сайт · пробный период без подключения"
    );
    assert_eq!(arrived.items[4].what, "Регистрация · бот · без подключения");
    assert!(arrived.items.iter().all(|x| x.amount.is_none()));
    let tried = steps::page(&ctx, &step(Step::Trials, march.0, march.1), now(), true)
        .await
        .unwrap();
    assert_eq!(ids(&tried), [i.full, i.tried_connected, i.tried]);
    assert_eq!(tried.items[0].what, "Пробный период · потом оплата");
    assert_eq!(tried.items[0].at, Some(utc(2026, 3, 6, 11)));
    let connected = steps::page(&ctx, &step(Step::Connected, march.0, march.1), now(), true)
        .await
        .unwrap();
    assert_eq!(connected.total, 3);
    assert_eq!(ids(&connected), [i.full, i.paid_direct, i.tried_connected]);
    assert_eq!(
        connected.items[2].what,
        "Первое подключение · в день регистрации"
    );
    assert_eq!(
        connected.items[1].what,
        "Первое подключение · через 3 дня после регистрации"
    );
    let paid = steps::page(&ctx, &step(Step::Paid, march.0, march.1), now(), true)
        .await
        .unwrap();
    assert_eq!(ids(&paid), [i.full, i.paid_direct]);
    assert_eq!(paid.items[0].amount, Some(60_000));
    assert_eq!(paid.items[1].amount, Some(30_000));
    assert_eq!(
        paid.items[0].what,
        "Первая оплата · через 3 дня после регистрации · всего 2 оплаты"
    );
    assert_eq!(paid.items[0].at, Some(utc(2026, 3, 9, 9)));
    let hidden = steps::page(&ctx, &step(Step::Paid, march.0, march.1), now(), false)
        .await
        .unwrap();
    assert!(hidden.items.iter().all(|x| x.amount.is_none()));
    let whole = steps::page(&ctx, &step(Step::Arrived, None, None), now(), true)
        .await
        .unwrap();
    assert_eq!(whole.total, 5);
    let april = steps::page(
        &ctx,
        &step(Step::Arrived, Some(day(2026, 4, 1)), None),
        now(),
        true,
    )
    .await
    .unwrap();
    assert_eq!(april.total, 0);
    let other = steps::page(
        &ctx,
        &StepQuery {
            medium: Some("cpc".into()),
            ..step(Step::Arrived, None, None)
        },
        now(),
        true,
    )
    .await
    .unwrap();
    assert_eq!(other.total, 0);
    let found = page(
        &ctx,
        &LinksQuery {
            from: march.0,
            to: march.1,
        },
        now(),
        true,
    )
    .await
    .unwrap();
    let label = found
        .stray
        .iter()
        .find(|x| x.source_key == "blogger_ivan")
        .unwrap();
    assert_eq!(
        (
            label.registrations,
            label.trials,
            label.connected,
            label.paid
        ),
        (arrived.total, tried.total, connected.total, paid.total)
    );
}

#[tokio::test]
async fn бюджет_ссылки_и_окупаемость_считаются_с_запуска() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    s.seed
        .exec(
            "INSERT INTO utm_links (title, source, campaign, budget_minor, budget_currency, created_at) \
               VALUES ('Паблики про игры', 'vk', 'games', 30000, 'RUB', '2026-03-28 10:00+00'); \
             INSERT INTO utm_links (title, source, campaign) VALUES ('Осенние шортсы', 'tiktok', 'osen'); \
             INSERT INTO utm_clicks (at, channel, source, campaign, clicks) VALUES \
               ('2026-03-24 09:00+00', 'bot', 'vk', 'games', 10), \
               ('2026-04-02 09:00+00', 'bot', 'vk', 'games', 3); \
             INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"') \
               ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
        )
        .await;
    spans::refresh(&db.store, Currency::Rub, None)
        .await
        .unwrap();
    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let april = LinksQuery {
        from: Some(day(2026, 4, 1)),
        to: Some(day(2026, 4, 15)),
    };
    let found = page(&ctx, &april, now(), true).await.unwrap();
    assert!(!found.all);
    let vk = found.links.iter().find(|r| r.link.source == "vk").unwrap();
    assert_eq!(vk.link.budget, Some(Money::new(30_000, Currency::Rub)));
    assert_eq!((vk.stats.registrations, vk.stats.clicks), (0, 3));
    let launch = vk.launch.as_ref().unwrap();
    assert_eq!(
        (
            launch.registrations,
            launch.paid,
            launch.revenue_all,
            launch.clicks
        ),
        (1, 1, 15_000, 13)
    );
    assert_eq!(launch.since, Some(utc(2026, 3, 24, 10)));
    let tiktok = found
        .links
        .iter()
        .find(|r| r.link.source == "tiktok")
        .unwrap();
    assert!(tiktok.link.budget.is_none());
    assert!(tiktok.launch.is_none());
    assert_eq!(tiktok.stats.registrations, 0);
    assert_eq!(tiktok.stats.since, Some(utc(2026, 2, 25, 10)));
    let whole = page(&ctx, &LinksQuery::default(), now(), true)
        .await
        .unwrap();
    assert!(whole.all);
    let vk = whole.links.iter().find(|r| r.link.source == "vk").unwrap();
    assert_eq!(
        (
            vk.stats.registrations,
            vk.stats.revenue_all,
            vk.stats.clicks
        ),
        (1, 15_000, 13)
    );
    assert_eq!(vk.launch.as_ref(), Some(&vk.stats));
    let tiktok = whole
        .links
        .iter()
        .find(|r| r.link.source == "tiktok")
        .unwrap();
    assert_eq!(tiktok.stats.registrations, 1);
    let blind = page(&ctx, &april, now(), false).await.unwrap();
    assert!(
        blind
            .links
            .iter()
            .all(|r| r.link.budget.is_none() && r.launch.is_none())
    );
}
