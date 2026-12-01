use crate::testing::empty_test_store;
use crate::*;
use sha2::{Digest, Sha384};
use std::borrow::Cow;

const AUTHOR_SCHEMA: [&str; 4] = [
    "CREATE TABLE multi_bots (
        bot_id bigint PRIMARY KEY CHECK (bot_id > 0),
        name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
        username text,
        enabled boolean NOT NULL DEFAULT true,
        status jsonb NOT NULL DEFAULT '{\"state\":\"starting\"}'::jsonb,
        last_error text,
        created_by bigint REFERENCES admins (id) ON DELETE SET NULL,
        updated_by bigint REFERENCES admins (id) ON DELETE SET NULL,
        created_at timestamptz NOT NULL DEFAULT now(),
        updated_at timestamptz NOT NULL DEFAULT now()
    );
    CREATE INDEX multi_bots_enabled_idx ON multi_bots (bot_id) WHERE enabled;
    CREATE TRIGGER multi_bots_touch BEFORE UPDATE ON multi_bots
        FOR EACH ROW EXECUTE FUNCTION touch_updated_at();",
    "ALTER TABLE client_sessions ADD COLUMN bot_id bigint CHECK (bot_id > 0);
    CREATE INDEX client_sessions_bot_id_idx ON client_sessions (bot_id) WHERE bot_id IS NOT NULL;",
    "CREATE TABLE multi_bot_dialogs (
        bot_id bigint NOT NULL REFERENCES multi_bots(bot_id) ON DELETE CASCADE,
        chat_id bigint NOT NULL,
        state jsonb NOT NULL,
        expires_at timestamptz NOT NULL,
        PRIMARY KEY (bot_id, chat_id)
    );
    CREATE INDEX multi_bot_dialogs_expiry_idx ON multi_bot_dialogs (expires_at);",
    "CREATE TABLE multi_bot_broadcast_delivery (
        broadcast_id bigint NOT NULL,
        client_id bigint NOT NULL,
        channel text NOT NULL DEFAULT 'bot' CHECK (channel = 'bot'),
        bot_id bigint NOT NULL CHECK (bot_id > 0),
        state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','sending','sent','blocked','failed','unknown','skipped')),
        error text,
        updated_at timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (broadcast_id, client_id, bot_id),
        FOREIGN KEY (broadcast_id, channel, client_id)
            REFERENCES broadcast_recipients (broadcast_id, channel, client_id) ON DELETE CASCADE
    );
    CREATE INDEX multi_bot_broadcast_delivery_status_idx
        ON multi_bot_broadcast_delivery (broadcast_id, bot_id, state);
    CREATE FUNCTION multi_bot_broadcast_close_children() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN
        IF NEW.channel = 'bot' AND NEW.state IN ('sent','failed','blocked','skipped') THEN
            UPDATE multi_bot_broadcast_delivery
            SET state = CASE WHEN state = 'sending' THEN 'unknown' ELSE 'skipped' END,
                updated_at = now()
            WHERE broadcast_id = NEW.broadcast_id AND client_id = NEW.client_id
              AND state IN ('pending','sending');
        END IF;
        RETURN NEW;
    END;
    $$;
    CREATE TRIGGER multi_bot_broadcast_close_children_trigger
        AFTER UPDATE OF state ON broadcast_recipients
        FOR EACH ROW WHEN (OLD.state IS DISTINCT FROM NEW.state)
        EXECUTE FUNCTION multi_bot_broadcast_close_children();",
];

const AUTHOR_HISTORY: [(i64, &str, &str); 4] = [
    (
        730,
        "multi bots",
        "613603e50722fa83195ae016a4c28a8a3fba1b3fc8ae704da1774af1359b878fa4397727e40e01e25c26287bf4ed2974",
    ),
    (
        740,
        "miniapp bot session",
        "e949c1ab51a5c5f717ddc798e28c5cc651d23b0a9d0d6cc947407a0df461b65990ce710640819a19a2064ed3d7003361",
    ),
    (
        750,
        "multi bot dialogs",
        "3d1ff17cd35f2974dd92812cbf08e83d0be153c54ebc77fab83c45dc53ff10cb9dc91dbf8fa2e53e257c5a9ddea5bbaa",
    ),
    (
        760,
        "multi bot broadcast delivery",
        "a4e1506e93642638d83d5e9afc7de80c410907d2de11483ec1071d07147f956b3060dcab24c6337158ce2a5f9d831c6d",
    ),
];

async fn official_until(store: &Store, last: i64) {
    let migrator = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| m.version <= last)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    migrator.run(store.pool()).await.unwrap();
}

async fn author_build(store: &Store) {
    official_until(store, 720).await;
    for (sql, (version, description, checksum)) in AUTHOR_SCHEMA.iter().zip(AUTHOR_HISTORY) {
        let mut tx = store.pool().begin().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
             VALUES ($1, $2, true, decode($3, 'hex'), 1)",
        )
        .bind(version)
        .bind(description)
        .bind(checksum)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

async fn author_data(store: &Store) -> (i64, i64, i64) {
    let pool = store.pool();
    let client: i64 = sqlx::query_scalar(
        "INSERT INTO clients (locale, registration_source) VALUES ('ru', 'bot') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO client_identities (client_id, kind, value, verified, meta) \
         VALUES ($1, 'telegram', '5300000001', true, \
           '{\"first_name\":\"Алексей\",\"bot_ids\":[123456,777001,123456,777001],\"bot_unreachable_ids\":[123456]}'::jsonb)",
    )
    .bind(client)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO multi_bots (bot_id, name, username, enabled, status) \
         VALUES (777001, 'Резерв', 'stealth_reserve_bot', true, '{\"state\":\"running\"}'::jsonb)",
    )
    .execute(pool)
    .await
    .unwrap();
    let session: i64 = sqlx::query_scalar(
        "INSERT INTO client_sessions (client_id, token_hash, channel, scope, expires_at, bot_id) \
         VALUES ($1, '\\x0102'::bytea, 'miniapp', 'full', now() + interval '30 days', 777001) RETURNING id",
    )
    .bind(client)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO multi_bot_dialogs (bot_id, chat_id, state, expires_at) \
         VALUES (777001, 5300000001, '{\"awaiting\":\"support_message\"}'::jsonb, now() + interval '1 hour')",
    )
    .execute(pool)
    .await
    .unwrap();
    let broadcast: i64 = sqlx::query_scalar(
        "INSERT INTO broadcasts (text, audience, status) VALUES ('Новости', '{\"kind\":\"all\"}'::jsonb, 'sending') \
         RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO broadcast_recipients (broadcast_id, channel, client_id, chat_id, state) \
         VALUES ($1, 'bot', $2, 5300000001, 'sending')",
    )
    .bind(broadcast)
    .bind(client)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO multi_bot_broadcast_delivery (broadcast_id, client_id, bot_id, state) \
         VALUES ($1, $2, 123456, 'sent'), ($1, $2, 777001, 'pending')",
    )
    .bind(broadcast)
    .bind(client)
    .execute(pool)
    .await
    .unwrap();
    (client, session, broadcast)
}

#[test]
fn контрольные_суммы_истории_автора_совпадают_с_учтёнными_при_обновлении() {
    for ((version, description, checksum), (known_version, known_description, known)) in
        AUTHOR_HISTORY.iter().zip(crate::db::MULTIBOT_HISTORY)
    {
        assert_eq!(
            (version, description, checksum),
            (&known_version, &known_description, &known)
        );
        assert_eq!(checksum.len(), 96);
    }
    let official = MIGRATOR.iter().find(|m| m.version == 760).unwrap();
    assert_eq!(official.description, "utm budget");
    assert_ne!(hex::encode(official.checksum.as_ref()), AUTHOR_HISTORY[3].2);
    let ours = MIGRATOR.iter().find(|m| m.version == 780).unwrap();
    assert_eq!(
        Sha384::digest(ours.sql.as_bytes()).as_slice(),
        ours.checksum.as_ref()
    );
}

#[tokio::test]
async fn база_сборки_мультибота_обновляется_штатно_и_сохраняет_данные() {
    let Some(db) = empty_test_store().await else {
        return;
    };
    author_build(&db.store).await;
    let (client, session, broadcast) = author_data(&db.store).await;
    db.store.migrate().await.unwrap();
    let pool = db.store.pool();

    let history: Vec<(i64, String, Vec<u8>)> = sqlx::query_as(
        "SELECT version, description, checksum FROM _sqlx_migrations WHERE version >= 720 ORDER BY version",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let versions: Vec<i64> = history.iter().map(|row| row.0).collect();
    let official: Vec<i64> = MIGRATOR
        .iter()
        .map(|m| m.version)
        .filter(|v| *v >= 720)
        .collect();
    assert_eq!(&versions[..4], [720, 760, 770, 780]);
    assert_eq!(versions, official);
    for (version, description, checksum) in &history {
        let official = MIGRATOR.iter().find(|m| m.version == *version).unwrap();
        assert_eq!(description, official.description.as_ref());
        assert_eq!(checksum.as_slice(), official.checksum.as_ref());
    }
    assert_eq!(db.store.pending_migrations().await.unwrap(), 0);

    let bot: (String, Option<String>, bool) =
        sqlx::query_as("SELECT name, username, enabled FROM multi_bots WHERE bot_id = 777001")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        bot,
        ("Резерв".into(), Some("stealth_reserve_bot".into()), true)
    );
    let bound: Option<i64> = sqlx::query_scalar("SELECT bot_id FROM client_sessions WHERE id = $1")
        .bind(session)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(bound, Some(777_001));
    let dialogs: i64 = sqlx::query_scalar("SELECT count(*) FROM multi_bot_dialogs")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(dialogs, 1);
    let budget: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'utm_links' AND column_name = 'budget_minor'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(budget, 1);

    let rows: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT bot_id, unreachable FROM client_bots WHERE client_id = $1 ORDER BY seen_at DESC",
    )
    .bind(client)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(rows, vec![(777_001, false), (123_456, true)]);

    sqlx::query(
        "UPDATE broadcast_recipients SET state = 'failed', done_at = now() WHERE broadcast_id = $1",
    )
    .bind(broadcast)
    .execute(pool)
    .await
    .unwrap();
    let states: Vec<(i64, String)> = sqlx::query_as(
        "SELECT bot_id, state FROM multi_bot_broadcast_delivery WHERE broadcast_id = $1 ORDER BY bot_id",
    )
    .bind(broadcast)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        states,
        vec![(123_456, "sent".into()), (777_001, "skipped".into())]
    );

    db.store.migrate().await.unwrap();
    let again: i64 = sqlx::query_scalar("SELECT count(*) FROM client_bots WHERE client_id = $1")
        .bind(client)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(again, 2);
    db.cleanup().await;
}

#[tokio::test]
async fn чужая_запись_с_тем_же_номером_не_удаляется() {
    let Some(db) = empty_test_store().await else {
        return;
    };
    official_until(&db.store, 720).await;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (730, 'multi bots', true, decode('00ff', 'hex'), 1)",
    )
    .execute(db.store.pool())
    .await
    .unwrap();
    assert!(db.store.migrate().await.is_err());
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE version = 730")
        .fetch_one(db.store.pool())
        .await
        .unwrap();
    assert_eq!(kept, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn миграция_мультибота_на_чистой_базе_и_повторно_ничего_не_ломает() {
    let Some(db) = empty_test_store().await else {
        return;
    };
    db.store.migrate().await.unwrap();
    let sql = MIGRATOR
        .iter()
        .find(|m| m.version == 780)
        .unwrap()
        .sql
        .to_string();
    sqlx::raw_sql(&sql).execute(db.store.pool()).await.unwrap();
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.tables WHERE table_schema = current_schema() \
         AND table_name IN ('multi_bots', 'multi_bot_dialogs', 'multi_bot_broadcast_delivery', 'client_bots')",
    )
    .fetch_one(db.store.pool())
    .await
    .unwrap();
    assert_eq!(tables, 4);
    db.cleanup().await;
}
