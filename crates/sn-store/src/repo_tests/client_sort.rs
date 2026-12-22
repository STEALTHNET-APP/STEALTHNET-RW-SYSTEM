use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use chrono::{DateTime, Duration, Utc};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::money::Currency;
use sn_domain::paging::PageRequest;
use sn_domain::subscription::{AdminStatus, SubscriptionKind, SubscriptionStatus, admin_status};
use std::collections::HashSet;

const DIRECTIONS: [SortDirection; 2] = [SortDirection::Asc, SortDirection::Desc];

fn sub(kind: SubscriptionKind, status: SubscriptionStatus, days: i64) -> Sub {
    Sub {
        kind,
        status: Some(status),
        expire_at: Some(Utc::now() + Duration::days(days)),
        connected: false,
    }
}

async fn exec(db: &mut impl Db, sql: &str, binds: &[i64]) {
    let mut query = sqlx::query(sql);
    for value in binds {
        query = query.bind(*value);
    }
    query.execute(db.conn()).await.unwrap();
}

async fn devices(db: &mut impl Db, id: SubscriptionId, limit: i64, count: i64) {
    exec(
        db,
        "UPDATE subscriptions SET hwid_limit = $2, devices_count = $3 WHERE id = $1",
        &[id.0, limit, count],
    )
    .await;
}

async fn balance(db: &mut impl Db, client: ClientId, minor: i64) {
    exec(
        db,
        "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) VALUES ($1, 'main', 'USD', $2)",
        &[client.0, minor],
    )
    .await;
}

async fn walk(
    db: &mut impl Db,
    filter: &ClientFilter,
    sort: ClientSort,
    limit: u32,
    now: DateTime<Utc>,
) -> Vec<ClientId> {
    let mut out = Vec::new();
    let mut after = None;
    let mut key = None;
    loop {
        let found = db
            .clients()
            .search_sorted_at(
                filter,
                sort,
                PageRequest::new(Some(limit), after),
                key,
                now,
                Currency::Usd,
            )
            .await
            .unwrap();
        assert!(found.page.items.len() <= limit as usize);
        out.extend(found.page.items.iter().map(|item| item.client.id));
        match found.page.next {
            Some(next) => {
                assert_eq!(found.next_key.is_some(), sort.keyed(), "{sort:?}");
                after = Some(next);
                key = found.next_key;
            }
            None => break,
        }
        assert!(out.len() < 500, "{sort:?} не заканчивается");
    }
    out
}

fn rank(status: AdminStatus) -> i64 {
    match status {
        AdminStatus::Active => 0,
        AdminStatus::Expiring => 1,
        AdminStatus::Trial => 2,
        AdminStatus::Limited => 3,
        AdminStatus::Expired => 4,
        AdminStatus::Blocked => 5,
        AdminStatus::NoSubscription => 6,
    }
}

fn shown(item: &ClientListItem, key: ClientSortKey, now: DateTime<Utc>) -> Option<i64> {
    let rank = rank(admin_status(
        item.subscription.as_ref(),
        item.client.is_blocked(),
        now,
    ));
    let sub = item.subscription.as_ref();
    match key {
        ClientSortKey::Created => None,
        ClientSortKey::Subscription => Some(rank),
        ClientSortKey::DaysLeft => sub
            .and_then(|s| s.mirror.expire_at)
            .filter(|_| rank <= 3)
            .map(|at| at.timestamp()),
        ClientSortKey::Devices => sub
            .filter(|s| s.mirror.hwid_limit.is_some() && rank != 6)
            .map(|s| i64::from(s.mirror.devices_count.unwrap_or(0))),
        ClientSortKey::Balance => Some(item.balance_minor),
        ClientSortKey::Paid => Some(item.paid_total_minor),
    }
}

fn expected(items: &[ClientListItem], sort: ClientSort, now: DateTime<Utc>) -> Vec<ClientId> {
    let mut keyed: Vec<(i64, DateTime<Utc>, ClientId)> = items
        .iter()
        .map(|item| {
            let r = match (shown(item, sort.key, now), sort.direction) {
                (None, _) => i64::MIN,
                (Some(v), SortDirection::Desc) => v,
                (Some(v), SortDirection::Asc) => -v,
            };
            (r, item.client.created_at, item.client.id)
        })
        .collect();
    keyed.sort_by(|a, b| b.cmp(a));
    keyed.into_iter().map(|(_, _, id)| id).collect()
}

#[tokio::test]
async fn каждый_порядок_идёт_страницами_без_повторов_и_пропусков() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let mut all = Vec::new();

    let empty = client(&mut conn, &Person::NOBODY).await;
    all.push(empty);

    let rich = client(&mut conn, &Person::NOBODY).await;
    let rich_sub = subscription(
        &mut conn,
        rich,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Active, 30),
    )
    .await;
    devices(&mut conn, rich_sub, 3, 2).await;
    balance(&mut conn, rich, 500).await;
    paid(&mut conn, rich, "test", usd(1_000)).await;
    all.push(rich);

    let trial = client(&mut conn, &Person::NOBODY).await;
    let trial_sub = subscription(
        &mut conn,
        trial,
        sub(SubscriptionKind::Trial, SubscriptionStatus::Active, 1),
    )
    .await;
    devices(&mut conn, trial_sub, 2, 0).await;
    all.push(trial);

    let ending = client(&mut conn, &Person::NOBODY).await;
    let ending_sub = subscription(
        &mut conn,
        ending,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Active, 2),
    )
    .await;
    devices(&mut conn, ending_sub, 5, 1).await;
    balance(&mut conn, ending, 500).await;
    paid(&mut conn, ending, "test", usd(600)).await;
    paid(&mut conn, ending, "test", usd(400)).await;
    all.push(ending);

    let limited = client(&mut conn, &Person::NOBODY).await;
    subscription(
        &mut conn,
        limited,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Limited, 10),
    )
    .await;
    paid(&mut conn, limited, "test", usd(300)).await;
    paid(&mut conn, limited, "balance", usd(5_000)).await;
    all.push(limited);

    let lapsed = client(&mut conn, &Person::NOBODY).await;
    let lapsed_sub = subscription(
        &mut conn,
        lapsed,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Expired, -4),
    )
    .await;
    devices(&mut conn, lapsed_sub, 5, 4).await;
    balance(&mut conn, lapsed, 100).await;
    all.push(lapsed);

    let blocked = client(&mut conn, &Person::NOBODY).await;
    subscription(
        &mut conn,
        blocked,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Active, 20),
    )
    .await;
    exec(
        &mut conn,
        "UPDATE clients SET status = 'blocked', blocked_at = now() WHERE id = $1",
        &[blocked.0],
    )
    .await;
    all.push(blocked);

    let disabled = client(&mut conn, &Person::NOBODY).await;
    let disabled_sub = subscription(
        &mut conn,
        disabled,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Disabled, 40),
    )
    .await;
    devices(&mut conn, disabled_sub, 1, 1).await;
    balance(&mut conn, disabled, 50).await;
    all.push(disabled);

    let twin = client(&mut conn, &Person::NOBODY).await;
    let twin_sub = subscription(
        &mut conn,
        twin,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Active, 30),
    )
    .await;
    exec(
        &mut conn,
        "UPDATE subscriptions SET expire_at = (SELECT expire_at FROM subscriptions WHERE id = $2) WHERE id = $1",
        &[twin_sub.0, rich_sub.0],
    )
    .await;
    devices(&mut conn, twin_sub, 3, 2).await;
    all.push(twin);

    let bare = client(&mut conn, &Person::NOBODY).await;
    subscription(
        &mut conn,
        bare,
        Sub {
            kind: SubscriptionKind::Paid,
            status: None,
            expire_at: None,
            connected: false,
        },
    )
    .await;
    all.push(bare);

    let unlimited = client(&mut conn, &Person::NOBODY).await;
    let unlimited_sub = subscription(
        &mut conn,
        unlimited,
        Sub {
            kind: SubscriptionKind::Paid,
            status: Some(SubscriptionStatus::Active),
            expire_at: None,
            connected: false,
        },
    )
    .await;
    devices(&mut conn, unlimited_sub, 2, 2).await;
    all.push(unlimited);

    let quiet = client(&mut conn, &Person::NOBODY).await;
    all.push(quiet);

    let gone = client(&mut conn, &Person::NOBODY).await;
    balance(&mut conn, gone, 9_999).await;
    exec(
        &mut conn,
        "UPDATE clients SET deleted_at = now() WHERE id = $1",
        &[gone.0],
    )
    .await;

    let now = Utc::now();
    let filter = ClientFilter::default();
    let items = conn
        .clients()
        .search_at(
            &filter,
            PageRequest::new(Some(200), None),
            now,
            Currency::Usd,
        )
        .await
        .unwrap()
        .items;
    assert_eq!(items.len(), all.len());

    let created = walk(&mut conn, &filter, ClientSort::default(), 2, now).await;
    let mut newest = all.clone();
    newest.reverse();
    assert_eq!(created, newest);
    let oldest = walk(
        &mut conn,
        &filter,
        ClientSort {
            key: ClientSortKey::Created,
            direction: SortDirection::Asc,
        },
        3,
        now,
    )
    .await;
    assert_eq!(oldest, all);

    for key in ClientSortKey::ALL
        .into_iter()
        .filter(|k| *k != ClientSortKey::Created)
    {
        for direction in DIRECTIONS {
            let sort = ClientSort { key, direction };
            let want = expected(&items, sort, now);
            for limit in [1, 2, 5, 200] {
                let got = walk(&mut conn, &filter, sort, limit, now).await;
                assert_eq!(got, want, "{sort:?}, по {limit}");
                let unique: HashSet<ClientId> = got.iter().copied().collect();
                assert_eq!(unique.len(), all.len(), "{sort:?}, по {limit}");
            }
        }
    }

    let first = |sort: ClientSort| expected(&items, sort, now)[0];
    let desc = |key| ClientSort {
        key,
        direction: SortDirection::Desc,
    };
    let asc = |key| ClientSort {
        key,
        direction: SortDirection::Asc,
    };
    assert_eq!(first(asc(ClientSortKey::Subscription)), unlimited);
    assert_eq!(first(desc(ClientSortKey::Subscription)), quiet);
    assert_eq!(first(asc(ClientSortKey::DaysLeft)), trial);
    assert_eq!(first(desc(ClientSortKey::DaysLeft)), twin);
    assert_eq!(first(desc(ClientSortKey::Devices)), lapsed);
    assert_eq!(first(asc(ClientSortKey::Devices)), trial);
    assert_eq!(first(desc(ClientSortKey::Balance)), ending);
    assert_eq!(first(asc(ClientSortKey::Balance)), quiet);
    assert_eq!(first(desc(ClientSortKey::Paid)), ending);
    let days_left = expected(&items, asc(ClientSortKey::DaysLeft), now);
    assert_eq!(
        &days_left[..5],
        [trial, ending, limited, twin, rich],
        "ближайшее окончание сверху, равные сроки — новые выше"
    );
    let tail: HashSet<ClientId> = days_left[5..].iter().copied().collect();
    assert_eq!(
        tail,
        HashSet::from([empty, lapsed, blocked, disabled, bare, unlimited, quiet])
    );
}

#[tokio::test]
async fn порядок_сочетается_с_условиями_и_требует_ключ_для_продолжения() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let mut active = Vec::new();
    for minor in [300, 100, 300, 0] {
        let id = client(&mut conn, &Person::NOBODY).await;
        subscription(
            &mut conn,
            id,
            sub(SubscriptionKind::Paid, SubscriptionStatus::Active, 30),
        )
        .await;
        if minor > 0 {
            paid(&mut conn, id, "test", usd(minor)).await;
        }
        active.push(id);
    }
    let lapsed = client(&mut conn, &Person::NOBODY).await;
    subscription(
        &mut conn,
        lapsed,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Expired, -1),
    )
    .await;
    paid(&mut conn, lapsed, "test", usd(9_000)).await;

    let now = Utc::now();
    let filter = ClientFilter {
        conditions: ClientConditions {
            status: Some(ClientSegment::Active),
            ..ClientConditions::default()
        },
        query: None,
    };
    let sort = ClientSort {
        key: ClientSortKey::Paid,
        direction: SortDirection::Desc,
    };
    assert_eq!(
        walk(&mut conn, &filter, sort, 1, now).await,
        [active[2], active[0], active[1], active[3]]
    );

    let err = conn
        .clients()
        .search_sorted_at(
            &filter,
            sort,
            PageRequest::new(Some(1), Some(active[2].0)),
            None,
            now,
            Currency::Usd,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
}

#[tokio::test]
async fn номер_пользователя_remnawave_находит_клиента_и_не_теснит_прежние_совпадения() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = Utc::now();
    let own = client(&mut conn, &Person::NOBODY).await;
    let number = own.0;
    let telegram = client(
        &mut conn,
        &Person {
            telegram: Some(number),
            ..Person::NOBODY
        },
    )
    .await;
    let named = client(&mut conn, &Person::NOBODY).await;
    let named_sub = subscription(
        &mut conn,
        named,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Expired, -4),
    )
    .await;
    let linked = client(&mut conn, &Person::NOBODY).await;
    let linked_sub = subscription(
        &mut conn,
        linked,
        sub(SubscriptionKind::Paid, SubscriptionStatus::Active, 30),
    )
    .await;
    exec(
        &mut conn,
        "UPDATE subscriptions SET remna_username = $2::bigint::text WHERE id = $1",
        &[named_sub.0, number],
    )
    .await;
    exec(
        &mut conn,
        "UPDATE subscriptions SET remna_user_id = $2, ended_at = now() WHERE id = $1",
        &[linked_sub.0, 7_001_002],
    )
    .await;
    let find = |query: String| ClientFilter {
        query: Some(query),
        ..ClientFilter::default()
    };
    for query in ["7001002", " № 7001002 "] {
        assert_eq!(
            walk(
                &mut conn,
                &find(query.into()),
                ClientSort::default(),
                20,
                now
            )
            .await,
            [linked],
            "{query}"
        );
    }

    exec(
        &mut conn,
        "UPDATE subscriptions SET remna_user_id = $2, ended_at = NULL WHERE id = $1",
        &[linked_sub.0, number],
    )
    .await;
    balance(&mut conn, linked, 9_000).await;
    paid(&mut conn, linked, "test", usd(9_000)).await;
    let before: HashSet<ClientId> = HashSet::from([own, telegram, named]);
    let filter = find(number.to_string());
    assert_eq!(
        walk(&mut conn, &filter, ClientSort::default(), 20, now).await,
        [named, telegram, own, linked]
    );
    for key in ClientSortKey::ALL {
        for direction in DIRECTIONS {
            let sort = ClientSort { key, direction };
            let whole = walk(&mut conn, &filter, sort, 20, now).await;
            assert_eq!(whole.len(), 4, "{sort:?}");
            assert_eq!(whole.last(), Some(&linked), "{sort:?}");
            assert_eq!(
                whole[..3].iter().copied().collect::<HashSet<_>>(),
                before,
                "{sort:?}"
            );
            for limit in [1, 2, 3] {
                assert_eq!(
                    walk(&mut conn, &filter, sort, limit, now).await,
                    whole,
                    "{sort:?} по {limit}"
                );
            }
        }
    }
    let counts = conn
        .clients()
        .segment_counts_where(&filter, now, Currency::Usd)
        .await
        .unwrap();
    assert_eq!((counts.total, counts.active), (4, 1));
    db.cleanup().await;
}
