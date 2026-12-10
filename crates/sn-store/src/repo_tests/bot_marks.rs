use super::fixtures::*;
use crate::testing::{empty_test_store, test_store};
use crate::*;
use sn_domain::ids::ClientId;
use std::borrow::Cow;

const REAL: i64 = 123_456;
const TRIAL: i64 = 777_001;
const RESERVE: i64 = 888_002;
const WITHOUT_OWNER: i64 = 1_580;

async fn mark(db: &mut impl Db, id: ClientId) -> (bool, Option<i64>) {
    sqlx::query_as("SELECT bot_unreachable, bot_unreachable_by FROM clients WHERE id = $1")
        .bind(id.0)
        .fetch_one(db.conn())
        .await
        .unwrap()
}

async fn imported(db: &mut impl Db) -> ClientId {
    let id = client(db, &Person::NOBODY).await;
    sqlx::query("UPDATE clients SET bot_unreachable = true WHERE id = $1")
        .bind(id.0)
        .execute(db.conn())
        .await
        .unwrap();
    id
}

async fn refused(db: &mut impl Db, bot: Option<i64>) -> ClientId {
    let id = client(db, &Person::NOBODY).await;
    db.clients().mark_bot_unreachable(id, bot).await.unwrap();
    id
}

async fn drop_foreign(db: &mut impl Db, primary: Option<i64>, extra: &[i64]) -> u64 {
    db.clients()
        .drop_foreign_bot_marks(primary, extra)
        .await
        .unwrap()
}

#[tokio::test]
async fn снимаются_только_отметки_чужого_бота() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let imported = imported(&mut conn).await;
    let by_real = refused(&mut conn, Some(REAL)).await;
    let by_trial = refused(&mut conn, Some(TRIAL)).await;
    let without_bot = refused(&mut conn, None).await;
    let open = client(&mut conn, &Person::NOBODY).await;
    assert_eq!(mark(&mut conn, imported).await, (true, None));
    assert_eq!(mark(&mut conn, by_real).await, (true, Some(REAL)));
    assert_eq!(mark(&mut conn, by_trial).await, (true, Some(TRIAL)));
    assert_eq!(mark(&mut conn, without_bot).await, (true, Some(0)));

    assert_eq!(drop_foreign(&mut conn, None, &[]).await, 0);
    assert_eq!(drop_foreign(&mut conn, Some(REAL), &[]).await, 2);
    assert_eq!(mark(&mut conn, imported).await, (true, None));
    assert_eq!(mark(&mut conn, by_real).await, (true, Some(REAL)));
    for id in [by_trial, without_bot, open] {
        assert_eq!(mark(&mut conn, id).await, (false, None));
    }
    assert_eq!(drop_foreign(&mut conn, Some(REAL), &[]).await, 0);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn отметку_из_переноса_бот_не_переписывает_а_свою_обновляет() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let imported = imported(&mut conn).await;
    let own = refused(&mut conn, Some(TRIAL)).await;
    for id in [imported, own] {
        conn.clients()
            .mark_bot_unreachable(id, Some(REAL))
            .await
            .unwrap();
    }
    assert_eq!(mark(&mut conn, imported).await, (true, None));
    assert_eq!(mark(&mut conn, own).await, (true, Some(REAL)));

    let moved = client(&mut conn, &Person::NOBODY).await;
    conn.clients()
        .copy_bot_unreachable(moved, own)
        .await
        .unwrap();
    assert_eq!(mark(&mut conn, moved).await, (true, Some(REAL)));
    conn.clients().clear_bot_unreachable(own).await.unwrap();
    assert_eq!(mark(&mut conn, own).await, (false, None));
    conn.clients()
        .copy_bot_unreachable(moved, own)
        .await
        .unwrap();
    assert_eq!(mark(&mut conn, moved).await, (false, None));
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn открытый_дополнительный_бот_снимает_отметку_основного() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let open = refused(&mut conn, Some(REAL)).await;
    let closed = refused(&mut conn, Some(REAL)).await;
    let never = refused(&mut conn, Some(REAL)).await;
    conn.multi_bots().seen(open, RESERVE).await.unwrap();
    conn.multi_bots().mark(closed, RESERVE, true).await.unwrap();
    assert_eq!(drop_foreign(&mut conn, Some(REAL), &[]).await, 0);
    assert_eq!(drop_foreign(&mut conn, Some(REAL), &[TRIAL]).await, 0);
    assert_eq!(drop_foreign(&mut conn, Some(REAL), &[RESERVE]).await, 1);
    assert_eq!(mark(&mut conn, open).await, (false, None));
    for id in [closed, never] {
        assert_eq!(mark(&mut conn, id).await, (true, Some(REAL)));
    }
    drop(conn);
    db.cleanup().await;
}

async fn delivery(
    db: &mut impl Db,
    broadcast: i64,
    client: ClientId,
    state: &str,
    error: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO broadcast_recipients (broadcast_id, channel, client_id, chat_id, state, error, done_at) \
         VALUES ($1, 'bot', $2, 5300000000 + $2, $3, $4, \
                 '2026-12-01T10:00:00Z'::timestamptz + make_interval(hours => $1::int))",
    )
    .bind(broadcast)
    .bind(client.0)
    .bind(state)
    .bind(error)
    .execute(db.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn при_обновлении_снимаются_отметки_чат_не_найден_остальные_остаются() {
    let Some(db) = empty_test_store().await else {
        return;
    };
    let old = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| m.version < WITHOUT_OWNER)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    old.run(db.store.pool()).await.unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let mut broadcasts = Vec::new();
    for _ in 0..2 {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO broadcasts (text, audience, status) \
             VALUES ('Новости', '{\"kind\":\"all\"}'::jsonb, 'done') RETURNING id",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap();
        broadcasts.push(id);
    }
    let (first, last) = (broadcasts[0], broadcasts[1]);
    let missing = "Чат с клиентом не найден";
    let stopped = "Клиент остановил бота";
    let lost = imported(&mut conn).await;
    delivery(&mut conn, first, lost, "blocked", Some(missing)).await;
    let lost_again = imported(&mut conn).await;
    delivery(&mut conn, first, lost_again, "blocked", Some(stopped)).await;
    delivery(&mut conn, last, lost_again, "blocked", Some(missing)).await;
    let left = imported(&mut conn).await;
    delivery(&mut conn, first, left, "blocked", Some(missing)).await;
    delivery(&mut conn, last, left, "blocked", Some(stopped)).await;
    let reached = imported(&mut conn).await;
    delivery(&mut conn, first, reached, "blocked", Some(missing)).await;
    delivery(&mut conn, last, reached, "sent", None).await;
    let transferred = imported(&mut conn).await;
    let failed = imported(&mut conn).await;
    delivery(&mut conn, first, failed, "failed", Some(missing)).await;
    let open = client(&mut conn, &Person::NOBODY).await;
    delivery(&mut conn, first, open, "blocked", Some(missing)).await;
    drop(conn);

    db.store.migrate().await.unwrap();

    let mut conn = db.store.conn().await.unwrap();
    for id in [lost, lost_again, open] {
        assert_eq!(mark(&mut conn, id).await, (false, None));
    }
    for id in [left, reached, transferred, failed] {
        assert_eq!(mark(&mut conn, id).await, (true, None));
    }
    drop(conn);
    db.cleanup().await;
}
