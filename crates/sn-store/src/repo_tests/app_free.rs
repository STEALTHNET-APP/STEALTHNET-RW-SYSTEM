use super::fixtures::*;
use crate::testing::test_store;
use crate::*;
use chrono::{DateTime, Duration, SubsecRound, Utc};
use sn_domain::app_free::FreePeriod;
use sn_domain::ids::{ClientId, RemnaUserId, SquadId};
use sn_domain::subscription::RemnaLink;
use uuid::Uuid;

const LIMIT: u64 = 20 << 30;

fn squad(n: u128) -> SquadId {
    SquadId(Uuid::from_u128(n))
}

fn granted(user: i64, started_at: DateTime<Utc>, at: DateTime<Utc>) -> AppFreeGrant {
    AppFreeGrant {
        remna: RemnaLink {
            user_id: RemnaUserId(user),
            username: format!("sn_{user}-free"),
            short_uuid: Some(format!("short{user}")),
        },
        squad: squad(2),
        device_limit: Some(1),
        traffic_limit_bytes: LIMIT,
        traffic_used_bytes: 5,
        spent_bytes: 0,
        period: FreePeriod {
            started_at,
            refresh_at: started_at + Duration::days(30),
        },
        online_at: None,
        at,
    }
}

async fn on_free(
    db: &mut impl Db,
    user: i64,
    started_at: DateTime<Utc>,
    at: DateTime<Utc>,
) -> ClientId {
    let client = client(db, &Person::NOBODY).await;
    db.app_free().enter(client, at).await.unwrap();
    db.app_free()
        .grant(client, &granted(user, started_at, at))
        .await
        .unwrap();
    client
}

async fn premium(db: &mut impl Db, client: ClientId, user: i64, expire_at: DateTime<Utc>) {
    sqlx::query(
        "INSERT INTO subscriptions (client_id, kind, status, expire_at, remna_user_id, remna_username) \
         VALUES ($1, 'paid', 'active', $2, $3, 'sn_' || $3::text)",
    )
    .bind(client.0)
    .bind(expire_at)
    .bind(user)
    .execute(db.conn())
    .await
    .unwrap();
}

async fn due(db: &mut impl Db, now: DateTime<Utc>, squad: SquadId, limit: u64) -> Vec<ClientId> {
    db.app_free()
        .to_settle(now, squad, limit, now - Duration::days(90), 100)
        .await
        .unwrap()
}

async fn stops(db: &mut impl Db, now: DateTime<Utc>, all: bool) -> Vec<ClientId> {
    db.app_free()
        .to_stop(now, all, now - Duration::days(1), 100)
        .await
        .unwrap()
}

#[tokio::test]
async fn вход_помнит_первое_время_а_выдача_заполняет_строку() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = Utc::now().trunc_subsecs(0);
    let client = client(&mut conn, &Person::NOBODY).await;
    assert_eq!(conn.app_free().get(client).await.unwrap(), None);
    let first = conn.app_free().enter(client, now).await.unwrap();
    assert_eq!(first.status, AppFreeStatus::Idle);
    assert_eq!((first.remna.as_ref(), first.period), (None, None));
    let later = now + Duration::hours(5);
    let again = conn.app_free().enter(client, later).await.unwrap();
    assert_eq!((again.entered_at, again.seen_at), (now, later));
    let back = conn.app_free().enter(client, now).await.unwrap();
    assert_eq!(back.seen_at, later, "время входа не уходит назад");

    let grant = granted(700, now, later);
    let row = conn.app_free().grant(client, &grant).await.unwrap();
    assert_eq!(row.status, AppFreeStatus::Active);
    assert_eq!(row.remna, Some(grant.remna.clone()));
    assert_eq!((row.squad, row.device_limit), (Some(squad(2)), Some(1)));
    assert_eq!(
        (row.traffic_limit_bytes, row.traffic_used_bytes),
        (Some(LIMIT), 5)
    );
    assert_eq!(row.period, Some(grant.period));
    assert_eq!(row.seen_at, later);
    conn.app_free().bound(client, later).await.unwrap();
    let online = AppFreeGrant {
        online_at: Some(later + Duration::hours(1)),
        at: later + Duration::hours(2),
        ..grant.clone()
    };
    let row = conn.app_free().grant(client, &online).await.unwrap();
    assert_eq!(row.bound_at, Some(later), "тот же пользователь");
    assert_eq!(row.seen_at, later + Duration::hours(1));
    let wrong_clock = AppFreeGrant {
        online_at: Some(later + Duration::days(400)),
        ..online
    };
    let row = conn.app_free().grant(client, &wrong_clock).await.unwrap();
    assert_eq!(row.seen_at, later + Duration::hours(1));
    let replaced = granted(701, now, later);
    let row = conn.app_free().grant(client, &replaced).await.unwrap();
    assert_eq!(row.bound_at, None, "новый пользователь без устройства");
    conn.app_free()
        .measured(client, 900, "новая", later)
        .await
        .unwrap();
    let row = conn.app_free().get(client).await.unwrap().unwrap();
    assert_eq!(row.traffic_used_bytes, 900);
    assert_eq!(
        row.remna.unwrap().short_uuid.as_deref(),
        Some("новая"),
        "ссылку сменили в Remnawave"
    );
    let stranger = ClientId(client.0 + 100);
    assert!(conn.app_free().grant(stranger, &grant).await.is_err());
    db.cleanup().await;
}

#[tokio::test]
async fn обновляются_только_те_кому_пора() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = Utc::now().trunc_subsecs(0);
    let month_ago = now - Duration::days(30);
    let ready = on_free(&mut conn, 701, month_ago, now).await;
    let earlier = on_free(&mut conn, 702, month_ago - Duration::hours(1), now).await;
    let fresh = on_free(&mut conn, 703, now - Duration::days(1), now).await;
    let paying = on_free(&mut conn, 704, month_ago, now).await;
    premium(&mut conn, paying, 804, now + Duration::days(5)).await;
    let blocked = on_free(&mut conn, 705, month_ago, now).await;
    sqlx::query("UPDATE clients SET status = 'blocked', blocked_at = now() WHERE id = $1")
        .bind(blocked.0)
        .execute(conn.conn())
        .await
        .unwrap();
    let asleep = on_free(
        &mut conn,
        706,
        now - Duration::days(120),
        now - Duration::days(91),
    )
    .await;
    let waiting = on_free(&mut conn, 707, month_ago, now).await;
    conn.app_free()
        .postpone(waiting, now + Duration::minutes(5))
        .await
        .unwrap();
    let lapsed = on_free(&mut conn, 708, month_ago + Duration::hours(1), now).await;
    premium(&mut conn, lapsed, 808, now - Duration::days(2)).await;

    assert_eq!(
        due(&mut conn, now, squad(2), LIMIT).await,
        [earlier, ready],
        "ровно в назначенное время"
    );
    assert_eq!(
        due(&mut conn, now - Duration::seconds(1), squad(2), LIMIT).await,
        [earlier]
    );
    let later = now + Duration::hours(1);
    assert_eq!(
        due(&mut conn, later, squad(2), LIMIT).await,
        [earlier, ready, waiting, lapsed]
    );
    assert_eq!(
        due(&mut conn, now, squad(3), LIMIT).await,
        [earlier, ready, lapsed, fresh],
        "сменили сквад"
    );
    assert_eq!(
        due(&mut conn, now, squad(2), LIMIT * 2).await,
        [earlier, ready, lapsed, fresh],
        "сменили лимит"
    );
    assert!(
        !due(&mut conn, later, squad(3), LIMIT)
            .await
            .contains(&asleep)
    );
    let one = conn
        .app_free()
        .to_settle(now, squad(2), LIMIT, now - Duration::days(90), 1)
        .await
        .unwrap();
    assert_eq!(one, [earlier]);
    db.cleanup().await;
}

#[tokio::test]
async fn останавливаются_заблокированные_и_купившие() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = Utc::now().trunc_subsecs(0);
    let plain = on_free(&mut conn, 711, now, now).await;
    let bought = on_free(&mut conn, 712, now, now).await;
    assert!(
        conn.app_free()
            .stop_after(bought, now + Duration::minutes(10))
            .await
            .unwrap()
    );
    assert!(
        !conn
            .app_free()
            .stop_after(bought, now + Duration::hours(10))
            .await
            .unwrap(),
        "повторный вход не откладывает остановку"
    );
    let silent = on_free(
        &mut conn,
        713,
        now - Duration::days(3),
        now - Duration::days(2),
    )
    .await;
    premium(&mut conn, silent, 813, now + Duration::days(20)).await;
    let switching = on_free(&mut conn, 714, now, now).await;
    premium(&mut conn, switching, 814, now + Duration::days(20)).await;
    let blocked = on_free(&mut conn, 715, now, now).await;
    sqlx::query("UPDATE clients SET status = 'blocked', blocked_at = now() WHERE id = $1")
        .bind(blocked.0)
        .execute(conn.conn())
        .await
        .unwrap();
    let idle = client(&mut conn, &Person::NOBODY).await;
    conn.app_free().enter(idle, now).await.unwrap();

    assert_eq!(stops(&mut conn, now, false).await, [silent, blocked]);
    let later = now + Duration::minutes(10);
    assert_eq!(
        stops(&mut conn, later, false).await,
        [bought, silent, blocked]
    );
    assert_eq!(
        stops(&mut conn, later, true).await,
        [plain, bought, silent, switching, blocked]
    );
    for client in [bought, silent, blocked] {
        conn.app_free().paused(client).await.unwrap();
        let row = conn.app_free().get(client).await.unwrap().unwrap();
        assert_eq!(row.status, AppFreeStatus::Paused);
        assert!(row.period.is_some(), "дата обновления помнится");
    }
    conn.app_free().paused(idle).await.unwrap();
    let row = conn.app_free().get(idle).await.unwrap().unwrap();
    assert_eq!(row.status, AppFreeStatus::Idle);
    assert!(stops(&mut conn, later, false).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn premium_считается_по_действующей_подписке() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = Utc::now().trunc_subsecs(0);
    let client = client(&mut conn, &Person::NOBODY).await;
    assert!(!conn.app_free().premium(client, now).await.unwrap());
    premium(&mut conn, client, 820, now).await;
    assert!(
        !conn.app_free().premium(client, now).await.unwrap(),
        "закончилась в эту секунду"
    );
    premium(&mut conn, client, 821, now + Duration::seconds(1)).await;
    assert!(conn.app_free().premium(client, now).await.unwrap());
    for change in [
        "ended_at = now()",
        "ended_at = NULL, remna_missing_at = now()",
        "remna_missing_at = NULL, remna_user_id = NULL, remna_username = NULL",
    ] {
        sqlx::query(&format!(
            "UPDATE subscriptions SET {change} WHERE expire_at > $1"
        ))
        .bind(now)
        .execute(conn.conn())
        .await
        .unwrap();
        assert!(
            !conn.app_free().premium(client, now).await.unwrap(),
            "{change}"
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn пользователи_удалённых_клиентов_находятся_и_забываются() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let now = Utc::now().trunc_subsecs(0);
    let gone = on_free(&mut conn, 831, now, now).await;
    let kept = on_free(&mut conn, 832, now, now).await;
    let idle = client(&mut conn, &Person::NOBODY).await;
    conn.app_free().enter(idle, now).await.unwrap();
    for client in [gone, idle] {
        sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
            .bind(client.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let found = conn.app_free().leftovers(None, 10).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0, found[0].1.user_id), (gone, RemnaUserId(831)));
    assert!(
        conn.app_free()
            .leftovers(Some(kept), 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(conn.app_free().forget(gone).await.unwrap());
    assert!(!conn.app_free().forget(gone).await.unwrap());
    assert!(
        conn.app_free()
            .leftovers(None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    db.cleanup().await;
}
