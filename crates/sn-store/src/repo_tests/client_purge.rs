use crate::testing::{TestDb, empty_test_store};
use crate::*;
use sn_domain::ids::ClientId;
use std::borrow::Cow;

const OLD_DELETE: [&str; 2] = [
    "DELETE FROM client_identities WHERE client_id = $1",
    "UPDATE clients SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL",
];

async fn install_0_1_536(db: &TestDb) {
    sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| m.version < 1120)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    }
    .run(db.store.pool())
    .await
    .unwrap();
}

async fn old_client(db: &TestDb, telegram: i64) -> i64 {
    let pool = db.store.pool();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO clients (locale, registration_source, note) VALUES ('ru', 'bot', 'звонил вчера') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO client_identities (client_id, kind, value, verified) VALUES ($1, 'telegram', $2, true)",
    )
    .bind(id)
    .bind(telegram.to_string())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO trial_claims (kind, value, client_id) VALUES ('telegram', $1, $2)")
        .bind(telegram.to_string())
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_consents (telegram_id, version) VALUES ($1, 'v1')")
        .bind(telegram)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO roulette_spins (client_id, request_id, source, config_version, sector, prize, label, state) \
         VALUES ($1, gen_random_uuid(), 'free', 1, 0, '{}', 'Пусто', 'empty')",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn old_delete(db: &TestDb, id: i64) {
    for sql in OLD_DELETE {
        sqlx::query(sql)
            .bind(id)
            .execute(db.store.pool())
            .await
            .unwrap();
    }
}

async fn traces(db: &TestDb, id: i64, telegram: i64) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM trial_claims WHERE client_id = $1), \
                (SELECT count(*) FROM roulette_spins WHERE client_id = $1), \
                (SELECT count(*) FROM bot_consents WHERE telegram_id = $2)",
    )
    .bind(id)
    .bind(telegram)
    .fetch_one(db.store.pool())
    .await
    .unwrap()
}

async fn unpurged(db: &TestDb) -> Vec<ClientId> {
    let mut conn = db.store.conn().await.unwrap();
    conn.clients().unpurged(100).await.unwrap()
}

async fn purge(db: &TestDb, ids: &[ClientId]) -> PurgeReport {
    let mut tx = db.store.begin().await.unwrap();
    let report = tx.clients().purge(ids).await.unwrap();
    tx.commit().await.unwrap();
    report
}

#[tokio::test]
async fn чистка_встаёт_на_базу_0_1_536_и_не_мешает_откату() {
    let Some(db) = empty_test_store().await else {
        return;
    };
    install_0_1_536(&db).await;
    let old_columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'clients' ORDER BY ordinal_position",
    )
    .fetch_all(db.store.pool())
    .await
    .unwrap();
    assert!(!old_columns.iter().any(|c| c == "purged_at"));
    let old_columns = old_columns.join(", ");
    let alive = old_client(&db, 501).await;
    let gone = old_client(&db, 502).await;
    old_delete(&db, gone).await;
    let before: Vec<(i64, Option<chrono::DateTime<chrono::Utc>>, Option<String>)> =
        sqlx::query_as("SELECT id, deleted_at, note FROM clients ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();

    db.store.migrate().await.unwrap();
    db.store.migrate().await.unwrap();

    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    assert_eq!(
        versions,
        MIGRATOR.iter().map(|m| m.version).collect::<Vec<_>>()
    );
    let after: Vec<(i64, Option<chrono::DateTime<chrono::Utc>>, Option<String>)> =
        sqlx::query_as("SELECT id, deleted_at, note FROM clients ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    assert_eq!(after, before, "обновление само ничего не чистит");
    assert_eq!(traces(&db, alive, 501).await, (1, 1, 1));
    assert_eq!(traces(&db, gone, 502).await, (1, 1, 1));
    let marked: i64 =
        sqlx::query_scalar("SELECT count(*) FROM clients WHERE purged_at IS NOT NULL")
            .fetch_one(db.store.pool())
            .await
            .unwrap();
    assert_eq!(marked, 0);

    {
        let mut tx = db.store.pool().begin().await.unwrap();
        let added = sqlx::query(&format!(
            "INSERT INTO clients (locale, registration_source) VALUES ('ru', 'web') RETURNING {old_columns}"
        ))
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let added: i64 = sqlx::Row::get(&added, "id");
        for sql in OLD_DELETE {
            sqlx::query(sql)
                .bind(alive)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let rows = sqlx::query(&format!("SELECT {old_columns} FROM clients ORDER BY id"))
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(rows.len(), 3);
        let deleted: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM clients WHERE deleted_at IS NOT NULL ORDER BY id")
                .fetch_all(&mut *tx)
                .await
                .unwrap();
        assert_eq!(deleted, vec![alive, gone]);
        assert!(added > gone);
        tx.rollback().await.unwrap();
    }

    assert_eq!(unpurged(&db).await, vec![ClientId(gone)]);
    let report = purge(&db, &[ClientId(gone), ClientId(alive)]).await;
    assert_eq!(report.clients, 1, "живых чистка не трогает");
    assert_eq!(traces(&db, gone, 502).await, (0, 0, 0));
    assert_eq!(traces(&db, alive, 501).await, (1, 1, 1));
    let note: Option<String> = sqlx::query_scalar("SELECT note FROM clients WHERE id = $1")
        .bind(gone)
        .fetch_one(db.store.pool())
        .await
        .unwrap();
    assert_eq!(note, None);
    assert!(unpurged(&db).await.is_empty());

    let later = old_client(&db, 503).await;
    old_delete(&db, later).await;
    db.store.migrate().await.unwrap();
    assert_eq!(
        unpurged(&db).await,
        vec![ClientId(later)],
        "удалённый на старой версии после отката дочищается при повторном обновлении"
    );
    assert_eq!(purge(&db, &[ClientId(later)]).await.clients, 1);
    assert_eq!(traces(&db, later, 503).await, (0, 0, 0));
    assert_eq!(purge(&db, &[ClientId(later)]).await.clients, 1);
    assert!(unpurged(&db).await.is_empty());
    assert_eq!(traces(&db, alive, 501).await, (1, 1, 1));
    db.cleanup().await;
}
