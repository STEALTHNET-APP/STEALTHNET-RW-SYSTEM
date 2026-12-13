use super::super::lists::{self, ListQuery};
use super::money::{Scene, scene};
use super::*;
use crate::catalog::testing::{TestCore, context};
use sn_store::testing::test_store;

const ON: Parts = Parts {
    utm: false,
    antibot: false,
    referral: true,
};

struct Friends {
    inviter: i64,
    other: i64,
    top: i64,
}

async fn invite(seed: &Seed, client: i64, referrer: i64) {
    seed.exec(&format!(
        "INSERT INTO referral_links (client_id, referrer_id) VALUES ({client}, {referrer})"
    ))
    .await;
}

async fn pay(s: &Scene, client: i64, amount: i64) -> i64 {
    let sub = s.seed.subscription(client, "paid", Some(s.start)).await;
    s.seed
        .buy(Buy {
            client,
            subscription: Some(sub),
            kind: "new",
            at: utc(2026, 3, 20, 9),
            tariff: Some(s.start),
            total: amount,
            amount,
            ..Buy::default()
        })
        .await
        .1
}

async fn friends(s: &Scene) -> Friends {
    let seed = &s.seed;
    let top = seed.client(utc(2026, 1, 1, 10), "bot", None).await;
    let inviter = seed.client(utc(2026, 1, 2, 10), "bot", None).await;
    let other = seed.client(utc(2026, 1, 3, 10), "bot", None).await;
    seed.exec(&format!(
        "INSERT INTO client_identities (client_id, kind, value, meta) VALUES \
           ({inviter}, 'telegram', '101', '{{\"first_name\": \"Вера\"}}'), \
           ({other}, 'telegram', '102', '{{\"first_name\": \"Олег\"}}'); \
         INSERT INTO settings (key, value) VALUES ('core.currency', '\"RUB\"') \
           ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value"
    ))
    .await;
    invite(seed, inviter, top).await;
    let one = seed.client(utc(2026, 3, 2, 10), "bot", None).await;
    let two = seed
        .client(utc(2026, 3, 3, 10), "bot", Some(("radio", "nov")))
        .await;
    let three = seed.client(utc(2026, 3, 4, 10), "bot", None).await;
    let old = seed.client(utc(2026, 2, 4, 10), "bot", None).await;
    for (client, who) in [(one, inviter), (two, inviter), (three, other), (old, other)] {
        invite(seed, client, who).await;
    }
    let payment = pay(s, one, 40_000).await;
    pay(s, two, 10_000).await;
    let late = pay(s, old, 90_000).await;
    seed.exec(&format!(
        "INSERT INTO referral_credits (payment_id, level, referrer_id, referral_id, base_minor, percent, amount_minor, \
           currency, credited_at, reversal_target_minor, reversed_minor) VALUES \
           ({payment}, 1, {inviter}, {one}, 40000, 20, 8000, 'RUB', now(), 1000, 1000), \
           ({payment}, 2, {top}, {one}, 40000, 5, 2000, 'RUB', now(), 0, 0), \
           ({payment}, 3, {other}, {one}, 40000, 1, 400, 'RUB', NULL, 0, 0), \
           ({late}, 1, {other}, {old}, 90000, 20, 18000, 'RUB', now(), 0, 0); \
         INSERT INTO legacy_referral_credits (source, old_id, referrer_id, referral_id, amount_minor, currency, earned_at) VALUES \
           ('panel', '1', {inviter}, {two}, 500, 'RUB', '2026-03-05'), \
           ('panel', '2', {inviter}, NULL, 700, 'RUB', '2026-03-05')"
    ))
    .await;
    Friends {
        inviter,
        other,
        top,
    }
}

#[tokio::test]
async fn кто_приводит_считает_приглашённых_деньги_и_вознаграждение_всех_уровней() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let f = friends(&s).await;
    let mut r = sources_report(&db.store, month(3, Compare::Prev), ON).await;
    assert_eq!(value(&r, "ref_people"), 3.0);
    assert_eq!(metric(&r, "ref_people").prev, Some(1.0));
    assert_eq!(
        metric(&r, "ref_people").note.as_deref(),
        Some("пришли от 2 клиентов")
    );
    let rows = vec![
        (
            "Вера".to_string(),
            vec![
                Some(2.0),
                Some(2.0),
                Some(50_000.0),
                Some(9_500.0),
                Some(40_500.0),
            ],
        ),
        (
            "Олег".to_string(),
            vec![Some(1.0), Some(0.0), Some(0.0), Some(0.0), Some(0.0)],
        ),
    ];
    assert_eq!(table(&r, "ref_people"), rows);
    let total = vec![
        Some(3.0),
        Some(2.0),
        Some(50_000.0),
        Some(9_500.0),
        Some(40_500.0),
    ];
    assert_eq!(table_total(&r, "ref_people"), Some(total.clone()));
    assert_eq!(value(&r, "ref_cost"), 4_750.0);
    assert_eq!(
        metric(&r, "ref_cost").note.as_deref(),
        Some("на одного оплатившего")
    );
    let lists_of = |r: &TabReport| match &metric(r, "ref_people").detail {
        Detail::Table { rows, .. } => rows
            .iter()
            .filter_map(|row| row.list.as_ref().and_then(|l| l.client))
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert_eq!(lists_of(&r), vec![f.inviter, f.other]);
    assert!(!lists_of(&r).contains(&f.top));
    r.hide_people();
    r.hide_lists(|l| lists::needs_clients(&l.set));
    assert_eq!(table(&r, "ref_people"), vec![("Итого".to_string(), total)]);
    let text = serde_json::to_string(&r).unwrap();
    assert!(!text.contains("Вера") && !text.contains("Олег"), "{text}");

    let core = TestCore::new(&db.store);
    let ctx = context(&db.store, &core, Currency::Rub);
    let q = ListQuery {
        set: "invited".into(),
        client: Some(f.inviter),
        from: Some(day(2026, 3, 1)),
        to: Some(day(2026, 3, 31)),
        ..ListQuery::default()
    };
    let page = lists::page(&ctx, &owner(), &q, now()).await.unwrap();
    let mut sums: Vec<_> = page.items.iter().map(|i| i.amount).collect();
    sums.sort();
    assert_eq!(sums, vec![Some(10_000), Some(40_000)]);
    let nobody = ListQuery {
        client: None,
        ..q.clone()
    };
    assert!(lists::page(&ctx, &owner(), &nobody, now()).await.is_err());
    let buyer = principal(AdminRole::Custom, None, &[Permission::Money]);
    assert!(lists::page(&ctx, &buyer, &q, now()).await.is_err());

    let q = filtered(month(3, Compare::None), |q| {
        q.source = Some("utm:radio".into())
    });
    let mut r = sources_report(&db.store, q, ON).await;
    assert_eq!(value(&r, "ref_people"), 1.0);
    r.hide_people();
    assert_eq!(table(&r, "ref_people")[0].0, "Итого");
    assert_eq!(table(&r, "ref_people")[0].1[2], Some(10_000.0));
    db.cleanup().await;
}

#[tokio::test]
async fn цена_приглашённого_сравнивается_с_ценой_клиента_из_рекламы() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    friends(&s).await;
    s.seed
        .exec(
            "WITH l AS (INSERT INTO utm_links (title, source, campaign, created_at) \
               VALUES ('Радио', 'radio', 'nov', '2026-03-01') RETURNING id) \
             INSERT INTO utm_spends (link_id, spent_on, amount_minor, currency) SELECT id, '2026-03-02', 6000, 'RUB' FROM l",
        )
        .await;
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(
        table(&r, "ref_cost"),
        vec![
            (
                "По приглашению".to_string(),
                vec![
                    Some(9_500.0),
                    Some(3.0),
                    Some(2.0),
                    Some(4_750.0),
                    Some(50_000.0)
                ]
            ),
            (
                "Из рекламы".to_string(),
                vec![
                    Some(6_000.0),
                    Some(1.0),
                    Some(1.0),
                    Some(6_000.0),
                    Some(10_000.0)
                ]
            ),
        ]
    );
    assert_eq!(
        metric(&r, "ref_cost").note.as_deref(),
        Some("дешевле, чем из рекламы")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn за_подарки_вместо_начислений_показаны_дни() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let f = friends(&s).await;
    s.seed
        .exec(&format!(
            "DELETE FROM referral_credits; DELETE FROM legacy_referral_credits; \
             INSERT INTO referral_terms (model, gift, skip_promo) VALUES ('gift', '{{\"kind\": \"days\", \"days\": 7}}', false); \
             INSERT INTO referral_rewards (referral_id, referrer_id, payment_id, gift, days, status) \
               SELECT l.client_id, l.referrer_id, p.id, '{{\"kind\": \"days\", \"days\": 7}}', 7, \
                 CASE WHEN row_number() OVER (ORDER BY p.id) = 1 THEN 'issued' ELSE 'waiting' END \
               FROM referral_links l JOIN payments p ON p.client_id = l.client_id WHERE l.referrer_id = {}",
            f.inviter
        ))
        .await;
    let r = sources_report(&db.store, month(3, Compare::None), ON).await;
    assert_eq!(
        table(&r, "ref_people")[0].1,
        vec![Some(2.0), Some(2.0), Some(50_000.0), Some(7.0)]
    );
    assert_eq!(value(&r, "ref_cost"), 4.0);
    assert_eq!(
        metric(&r, "ref_cost").note.as_deref(),
        Some("дней подарка на одного оплатившего")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn ручное_начисление_на_реферальный_баланс_не_входит_в_вознаграждение_и_выплаты() {
    let Some(db) = test_store().await else {
        return;
    };
    let s = scene(db.store.clone()).await;
    let f = friends(&s).await;
    let sources = sources_report(&db.store, month(3, Compare::Prev), ON).await;
    let money = ctx_report(&db.store, "money", month(3, Compare::Prev)).await;
    s.seed
        .exec(&format!(
            "INSERT INTO balance_entries (client_id, wallet, currency, delta_minor, balance_after_minor, kind, comment, created_at) VALUES \
               ({inviter}, 'referral', 'RUB', 70000, 70000, 'admin_adjust', 'Бонус за обзор на канале', '2026-03-21 10:00+00'), \
               ({other}, 'referral', 'RUB', 30000, 30000, 'admin_adjust', 'Розыгрыш в канале', '2026-03-22 10:00+00'), \
               ({other}, 'referral', 'RUB', -10000, 20000, 'admin_adjust', 'Ошибочное начисление', '2026-03-23 10:00+00')",
            inviter = f.inviter,
            other = f.other,
        ))
        .await;
    let sources_after = sources_report(&db.store, month(3, Compare::Prev), ON).await;
    let money_after = ctx_report(&db.store, "money", month(3, Compare::Prev)).await;
    assert_eq!(
        table(&sources_after, "ref_people"),
        table(&sources, "ref_people")
    );
    assert_eq!(
        value(&sources_after, "ref_cost"),
        value(&sources, "ref_cost")
    );
    assert_eq!(value(&money_after, "referral"), value(&money, "referral"));
    assert!(value(&money, "referral") > 0.0);
    assert_eq!(value(&money_after, "net"), value(&money, "net"));
    assert_eq!(value(&money_after, "balance"), value(&money, "balance"));
    db.cleanup().await;
}
