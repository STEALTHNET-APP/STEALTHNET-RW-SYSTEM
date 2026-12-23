use super::gift_tests::{Bench, Buy, buy, days, subscription, topped_up};
use super::invited::{
    Counts, FriendStatus, FriendsPage, FriendsQuery, OPENS_AT, Summary, View, clean_name, friends,
    glance, set_consent, set_view,
};
use super::*;
use crate::catalog::testing::{client, usd};
use sn_domain::money::PayCurrency;
use sn_domain::order::OrderKind;
use std::collections::HashSet;

impl Bench {
    async fn general(&self, view: &str) {
        let mut conn = self.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO module_states (module, enabled, config) VALUES ('referral', true, $1) \
             ON CONFLICT (module) DO UPDATE SET config = EXCLUDED.config",
        )
        .bind(serde_json::json!({ "invited_view": view }))
        .execute(conn.conn())
        .await
        .unwrap();
    }

    async fn admin(&self) -> AdminId {
        let mut conn = self.store().conn().await.unwrap();
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO admins (email, password_hash, role) \
             VALUES (gen_random_uuid()::text || '@example.com', 'x', 'owner') RETURNING id",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap();
        AdminId(id)
    }

    async fn summary(&self, referrer: ClientId) -> Summary {
        glance(&self.ctx, referrer).await.unwrap().summary.unwrap()
    }

    async fn page(&self, referrer: ClientId) -> FriendsPage {
        friends(&self.ctx, referrer, &FriendsQuery::default())
            .await
            .unwrap()
    }

    async fn crowd(&self, referrer: ClientId, size: usize) -> Vec<ClientId> {
        let mut found = Vec::new();
        for _ in 0..size {
            found.push(self.friend_of(referrer).await);
        }
        found
    }

    async fn paid_with(&self, friend: ClientId, kind: OrderKind, provider: &'static str) {
        let what = Buy {
            kind,
            provider,
            ..Buy::default()
        };
        buy(self.store(), friend, &what).await;
    }

    async fn alias(&self, friend: ClientId) -> i32 {
        let mut conn = self.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT alias FROM referral_aliases WHERE client_id = $1")
            .bind(friend.0)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    }
}

#[test]
fn имя_приглашённого_чистится() {
    assert_eq!(clean_name("  Марина \n К. ").as_deref(), Some("Марина К."));
    assert_eq!(clean_name("Ма\u{202e}рина").as_deref(), Some("Марина"));
    assert_eq!(clean_name("   "), None);
    assert_eq!(clean_name("—"), None);
    assert_eq!(clean_name(&"я".repeat(40)), Some("я".repeat(40)));
    assert_eq!(clean_name(&"я".repeat(41)), None);
}

#[test]
fn настройка_списка_проверяется() {
    let config = |value| ModuleConfig::from_value(&serde_json::json!({ "invited_view": value }));
    for good in ["none", "summary", "list", ""] {
        assert!(ReferralModule.validate_config(&config(good)).is_ok());
    }
    assert!(ReferralModule.validate_config(&config("all")).is_err());
    assert!(
        ReferralModule
            .validate_config(&ModuleConfig::default())
            .is_ok()
    );
}

#[tokio::test]
async fn по_умолчанию_ничего_не_видно_а_личная_настройка_главнее() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let referrer = client(bench.store()).await;
    let friends_of = bench.crowd(referrer, 5).await;
    let nothing = glance(&bench.ctx, referrer).await.unwrap();
    assert_eq!((nothing.summary, nothing.list), (None, None));
    assert_eq!(
        glance(&bench.ctx, friends_of[0]).await.unwrap().consent,
        None
    );
    let refused = friends(&bench.ctx, referrer, &FriendsQuery::default())
        .await
        .unwrap_err();
    assert_eq!(refused.code, "referral.list_closed");

    let admin = bench.admin().await;
    set_view(&bench.ctx, referrer, Some(View::Summary), admin)
        .await
        .unwrap();
    let seen = glance(&bench.ctx, referrer).await.unwrap();
    assert_eq!(seen.summary.unwrap().invited, 5);
    assert_eq!(seen.list, None);
    assert!(
        friends(&bench.ctx, referrer, &FriendsQuery::default())
            .await
            .is_err()
    );

    bench.general("list").await;
    assert_eq!(glance(&bench.ctx, referrer).await.unwrap().list, None);
    set_view(&bench.ctx, referrer, Some(View::None), admin)
        .await
        .unwrap();
    assert_eq!(glance(&bench.ctx, referrer).await.unwrap().summary, None);
    for _ in 0..2 {
        set_view(&bench.ctx, referrer, None, admin).await.unwrap();
    }
    assert!(
        glance(&bench.ctx, referrer)
            .await
            .unwrap()
            .list
            .unwrap()
            .open
    );
    assert_eq!(bench.page(referrer).await.items.len(), 5);
    let mut conn = bench.store().conn().await.unwrap();
    let written: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'client.referral_invited_view' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        written,
        [
            serde_json::json!({ "view_before": "general", "view": "summary" }),
            serde_json::json!({ "view_before": "summary", "view": "none" }),
            serde_json::json!({ "view_before": "none", "view": "general" }),
        ]
    );
    drop(conn);
    bench.close().await;
}

#[tokio::test]
async fn сводка_считает_только_свои_оплаты_подписки() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let lonely = client(bench.store()).await;
    assert_eq!(bench.summary(lonely).await, Summary::default());
    let referrer = client(bench.store()).await;
    let crowd = bench.crowd(referrer, 11).await;
    let [
        active,
        gifted,
        trial,
        lapsed,
        empty,
        topup,
        module,
        manual,
        from_gift,
        from_own,
        stars,
    ] = crowd[..]
    else {
        panic!("нужно одиннадцать приглашённых");
    };
    let store = bench.store();
    for (who, kind, left) in [
        (active, "paid", 20),
        (gifted, "gift", 20),
        (trial, "trial", 3),
        (lapsed, "paid", 20),
        (topup, "manual", 20),
        (from_own, "paid", 20),
    ] {
        subscription(store, who, kind, None, left).await;
    }
    bench
        .sql(
            "UPDATE subscriptions SET status = 'expired' WHERE client_id = $1",
            lapsed.0,
        )
        .await;
    bench.paid_with(active, OrderKind::New, "cryptopay").await;
    bench
        .paid_with(active, OrderKind::Renewal, "cryptopay")
        .await;
    bench.paid_with(lapsed, OrderKind::New, "cryptopay").await;
    bench.paid_with(topup, OrderKind::TopUp, "cryptopay").await;
    bench
        .paid_with(module, OrderKind::Module, "cryptopay")
        .await;
    bench.paid_with(manual, OrderKind::New, "manual").await;
    bench.paid_with(from_gift, OrderKind::New, "balance").await;
    topped_up(store, from_own, LedgerKind::TopUp).await;
    bench.paid_with(from_own, OrderKind::New, "balance").await;
    let what = Buy {
        provider: "stars",
        amount: Amount::new(250, PayCurrency::Xtr),
        ..Buy::default()
    };
    buy(store, stars, &what).await;
    assert_eq!(
        bench.summary(referrer).await,
        Summary {
            invited: 11,
            paid: 4,
            active: 2
        }
    );
    let page = bench.page(referrer).await;
    assert_eq!(
        page.counts,
        Counts {
            active: 2,
            unpaid: 2,
            trial: 1,
            expired: 1,
            nothing: 5,
            deleted: 0
        }
    );
    let payments = |status| {
        let mut found: Vec<u32> = page
            .items
            .iter()
            .filter(|f| f.status == status)
            .map(|f| f.payments)
            .collect();
        found.sort_unstable();
        found
    };
    assert_eq!(payments(FriendStatus::Active), [1, 2]);
    assert_eq!(payments(FriendStatus::Unpaid), [0, 0]);
    assert_eq!(payments(FriendStatus::Trial), [0]);
    assert_eq!(payments(FriendStatus::Expired), [1]);
    assert_eq!(payments(FriendStatus::Nothing), [0, 0, 0, 0, 1]);
    assert!(empty.0 > 0);
    bench.close().await;
}

#[tokio::test]
async fn полный_возврат_убирает_из_оплативших_а_частичный_нет() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    let crowd = bench.crowd(referrer, 5).await;
    let mut payments = Vec::new();
    for friend in &crowd[..2] {
        subscription(bench.store(), *friend, "paid", None, 20).await;
        payments.push(bench.buys(*friend).await);
    }
    assert_eq!(bench.summary(referrer).await.paid, 2);
    let earned = |page: &FriendsPage| page.items.iter().map(|f| f.earned.minor).sum::<i64>();
    assert_eq!(earned(&bench.page(referrer).await), 600);
    for (payment, status, back) in [
        (payments[0], "refunded", 1000),
        (payments[1], "partially_refunded", 500),
    ] {
        bench
            .sql(
                &format!(
                    "UPDATE payments SET status = '{status}', refunded_minor = {back} WHERE id = $1"
                ),
                payment.0,
            )
            .await;
        schedule_reversal(&bench.ctx, payment).await.unwrap();
    }
    let summary = bench.summary(referrer).await;
    assert_eq!((summary.paid, summary.active), (1, 1));
    let page = bench.page(referrer).await;
    assert_eq!(page.counts.unpaid, 1);
    assert_eq!(earned(&page), 150);
    bench.close().await;
}

#[tokio::test]
async fn перенесённые_оплаты_и_начисления_сходятся_с_заработком() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    let crowd = bench.crowd(referrer, 6).await;
    bench.paid_with(crowd[0], OrderKind::New, "oldpay").await;
    bench.paid_with(crowd[1], OrderKind::New, "balance").await;
    bench.paid_with(crowd[2], OrderKind::TopUp, "oldpay").await;
    bench
        .sql(
            "UPDATE orders SET intent = '{\"type\": \"imported\", \"source\": \"x\", \"old_id\": \"1\", \"label\": null}' \
             WHERE client_id >= $1",
            crowd[0].0,
        )
        .await;
    assert_eq!(bench.summary(referrer).await.paid, 2);
    let deep = bench.friend_of(crowd[0]).await;
    bench.buys(deep).await;
    bench.buys(crowd[3]).await;
    bench.buys(crowd[5]).await;
    for (old, friend, level, minor) in [
        ("a", Some(crowd[0]), 1, 70),
        ("b", None, 1, 40),
        ("c", Some(deep), 2, 9),
    ] {
        let mut conn = bench.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO legacy_referral_credits (source, old_id, referrer_id, referral_id, level, amount_minor, currency, earned_at) \
             VALUES ('x', $1, $2, $3, $4, $5, 'USD', now())",
        )
        .bind(old)
        .bind(referrer.0)
        .bind(friend.map(|f| f.0))
        .bind(level)
        .bind(i64::from(minor))
        .execute(conn.conn())
        .await
        .unwrap();
    }
    bench
        .sql(
            "UPDATE clients SET deleted_at = now() WHERE id = $1",
            crowd[5].0,
        )
        .await;
    let page = bench.page(referrer).await;
    assert_eq!(page.counts.deleted, 1);
    assert_eq!(page.items.len(), 5);
    let listed: i64 = page.items.iter().map(|f| f.earned.minor).sum();
    assert_eq!(listed, 370);
    assert_eq!(page.rest.deeper, usd(109));
    assert_eq!(page.rest.other, usd(340));
    let earned = overview(&bench.ctx, referrer).await.unwrap().earned;
    assert_eq!(
        earned.minor,
        listed + page.rest.deeper.minor + page.rest.other.minor
    );
    assert_eq!(bench.summary(referrer).await.invited, 6);
    bench.close().await;
}

#[tokio::test]
async fn покупка_без_регистрации_видна_только_после_входа() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    let guest = client(bench.store()).await;
    let code = {
        let mut conn = bench.store().conn().await.unwrap();
        conn.guest_purchases()
            .create(guest, &[7; 32], chrono::Utc::now())
            .await
            .unwrap();
        ensure_code(&mut conn, referrer).await.unwrap()
    };
    subscription(bench.store(), guest, "paid", None, 30).await;
    bench.paid_with(guest, OrderKind::New, "cryptopay").await;
    assert_eq!(bench.summary(referrer).await, Summary::default());
    guest_entered(&bench.ctx, guest, &code).await.unwrap();
    assert_eq!(
        bench.summary(referrer).await,
        Summary {
            invited: 1,
            paid: 1,
            active: 1
        }
    );
    bench.close().await;
}

#[tokio::test]
async fn подарки_и_проценты_видны_вместе() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    let crowd = bench.crowd(referrer, 6).await;
    bench.buys(crowd[0]).await;
    days(bench.store()).await;
    for friend in &crowd[1..4] {
        bench.buys(*friend).await;
    }
    for (friend, status) in [
        (crowd[1], "issued"),
        (crowd[2], "failed"),
        (crowd[3], "canceled"),
    ] {
        bench
            .sql(
                &format!(
                    "UPDATE referral_rewards SET status = '{status}' WHERE referral_id = $1 AND NOT for_friend"
                ),
                friend.0,
            )
            .await;
    }
    let page = bench.page(referrer).await;
    assert!(page.gifts);
    let mut gifts: Vec<bool> = page
        .items
        .iter()
        .filter_map(|f| f.gift.as_ref())
        .map(|g| {
            assert_eq!((g.days, g.plan.as_deref()), (30, None));
            g.waiting
        })
        .collect();
    gifts.sort_unstable();
    assert_eq!(gifts, [false, true]);
    assert_eq!(page.items.iter().map(|f| f.earned.minor).sum::<i64>(), 300);
    bench.close().await;
}

#[tokio::test]
async fn список_открывается_от_пяти_живых_и_листается_по_месяцам() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    let mut crowd = bench.crowd(referrer, 4).await;
    let gone = bench.friend_of(referrer).await;
    bench
        .sql(
            "UPDATE clients SET deleted_at = now() WHERE id = $1",
            gone.0,
        )
        .await;
    let state = glance(&bench.ctx, referrer).await.unwrap();
    let list = state.list.unwrap();
    assert_eq!((list.open, list.opens_at), (false, OPENS_AT));
    assert_eq!(state.summary.unwrap().invited, 5);
    assert_eq!(
        friends(&bench.ctx, referrer, &FriendsQuery::default())
            .await
            .unwrap_err()
            .code,
        "referral.list_closed"
    );
    crowd.extend(bench.crowd(referrer, 9).await);
    for (at, friend) in crowd.iter().enumerate() {
        bench
            .sql(
                &format!(
                    "UPDATE clients SET created_at = '2026-{:02}-15T10:00:00Z' WHERE id = $1",
                    1 + at % 3
                ),
                friend.0,
            )
            .await;
    }
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = friends(
            &bench.ctx,
            referrer,
            &FriendsQuery {
                after: after.take(),
                limit: Some(4),
                status: Some(FriendStatus::Nothing),
            },
        )
        .await
        .unwrap();
        seen.extend(page.items.into_iter().map(|f| (f.month, f.alias)));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    let mut sorted = seen.clone();
    sorted.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    assert_eq!(seen, sorted);
    assert_eq!(seen.len(), 13);
    assert_eq!(seen.first().unwrap().0, "2026-03");
    assert_eq!(seen.iter().map(|s| s.1).collect::<HashSet<_>>().len(), 13);
    for bad in ["", "2026-03", "2026/03.1", "2026-03.x", "9.1000"] {
        let query = FriendsQuery {
            after: Some(bad.into()),
            ..FriendsQuery::default()
        };
        assert!(friends(&bench.ctx, referrer, &query).await.is_err());
    }
    let paid = FriendsQuery {
        status: Some(FriendStatus::Active),
        ..FriendsQuery::default()
    };
    assert!(
        friends(&bench.ctx, referrer, &paid)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    bench.close().await;
}

#[tokio::test]
async fn номер_постоянный_и_ответ_не_содержит_лишнего() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    let other = client(bench.store()).await;
    let crowd = bench.crowd(referrer, 6).await;
    let strangers = bench.crowd(other, 5).await;
    for friend in &crowd {
        bench
            .sql(
                "INSERT INTO client_identities (client_id, kind, value) VALUES ($1, 'email', 'secret-' || $1 || '@example.com')",
                friend.0,
            )
            .await;
    }
    bench.buys(crowd[0]).await;
    let first = bench.page(referrer).await;
    let again = bench.page(referrer).await;
    assert_eq!(first, again);
    bench.crowd(referrer, 3).await;
    let later: HashSet<i32> = bench
        .page(referrer)
        .await
        .items
        .iter()
        .map(|f| f.alias)
        .collect();
    assert!(first.items.iter().all(|f| later.contains(&f.alias)));
    let own: HashSet<i32> = first.items.iter().map(|f| f.alias).collect();
    for stranger in strangers {
        let page = bench.page(other).await;
        assert_eq!(page.items.len(), 5);
        let _ = bench.alias(stranger).await;
    }
    assert_eq!(own.len(), 6);
    let json = serde_json::to_value(&first).unwrap();
    let mut keys: Vec<&str> = json["items"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "alias", "earned", "gift", "month", "name", "payments", "status"
        ]
    );
    let text = json.to_string();
    for word in [
        "secret", "example", "client", "email", "created", "T0", "tx-",
    ] {
        assert!(!text.contains(word), "{word}");
    }
    assert!(first.items.iter().all(|f| f.name.is_none()));
    bench.close().await;
}

#[tokio::test]
async fn имя_видно_только_с_согласия_и_до_смены_пригласившего() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    let referrer = client(bench.store()).await;
    let next = client(bench.store()).await;
    let crowd = bench.crowd(referrer, 5).await;
    let friend = crowd[0];
    assert_eq!(
        set_consent(&bench.ctx, friend, Some("Марина"))
            .await
            .unwrap_err()
            .code,
        "referral.name_not_needed"
    );
    bench.general("list").await;
    assert_eq!(
        set_consent(&bench.ctx, friend, Some("  "))
            .await
            .unwrap_err()
            .code,
        "referral.bad_name"
    );
    let before = glance(&bench.ctx, friend).await.unwrap().consent.unwrap();
    assert_eq!(before.name, None);
    let saved = set_consent(&bench.ctx, friend, Some(" Марина "))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.alias, before.alias);
    assert_eq!(saved.name.as_deref(), Some("Марина"));
    let names = |page: FriendsPage| -> Vec<(i32, String)> {
        page.items
            .into_iter()
            .filter_map(|f| f.name.map(|name| (f.alias, name)))
            .collect()
    };
    assert_eq!(
        names(bench.page(referrer).await),
        [(before.alias, "Марина".to_string())]
    );
    let revoked = set_consent(&bench.ctx, friend, None).await.unwrap();
    assert_eq!(revoked, Some(before.clone()));
    assert!(names(bench.page(referrer).await).is_empty());

    set_consent(&bench.ctx, friend, Some("Марина"))
        .await
        .unwrap();
    for to in [next, referrer] {
        let mut conn = bench.store().conn().await.unwrap();
        conn.referrals().set(friend, to, None).await.unwrap();
        drop(conn);
        let now = glance(&bench.ctx, friend).await.unwrap().consent.unwrap();
        assert_eq!(now.name, None);
    }
    assert_eq!(bench.alias_for(friend, referrer).await, before.alias);

    set_consent(&bench.ctx, friend, Some("Марина"))
        .await
        .unwrap();
    bench.general("summary").await;
    assert_eq!(glance(&bench.ctx, friend).await.unwrap().consent, None);
    assert_eq!(set_consent(&bench.ctx, friend, None).await.unwrap(), None);
    bench.general("list").await;
    assert!(names(bench.page(referrer).await).is_empty());
    bench
        .sql(
            "UPDATE clients SET status = 'blocked' WHERE id = $1",
            referrer.0,
        )
        .await;
    assert_eq!(glance(&bench.ctx, friend).await.unwrap().consent, None);
    bench.close().await;
}

#[tokio::test]
async fn тысячи_приглашённых_получают_разные_номера_и_быстро_считаются() {
    let Some(bench) = Bench::new().await else {
        return;
    };
    bench.general("list").await;
    let referrer = client(bench.store()).await;
    bench
        .sql(
            "WITH made AS (INSERT INTO clients (registration_source, created_at) \
                 SELECT 'bot', now() - make_interval(hours => n) FROM generate_series(1, 6000) n RETURNING id) \
             INSERT INTO referral_links (client_id, referrer_id) SELECT id, $1 FROM made",
            referrer.0,
        )
        .await;
    let page = bench.page(referrer).await;
    assert_eq!(page.counts.nothing, 6000);
    let mut conn = bench.store().conn().await.unwrap();
    let (rows, unique): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(DISTINCT alias) FROM referral_aliases WHERE referrer_id = $1",
    )
    .bind(referrer.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!((rows, unique), (6000, 6000));
    drop(conn);
    let started = std::time::Instant::now();
    bench.page(referrer).await;
    bench.summary(referrer).await;
    assert!(started.elapsed().as_secs() < 5);
    bench.close().await;
}

impl Bench {
    async fn alias_for(&self, friend: ClientId, referrer: ClientId) -> i32 {
        let mut conn = self.store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT alias FROM referral_aliases WHERE client_id = $1 AND referrer_id = $2",
        )
        .bind(friend.0)
        .bind(referrer.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
    }
}
