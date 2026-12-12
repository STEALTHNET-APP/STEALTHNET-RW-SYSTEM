use super::*;
use crate::db::LockSpace;
use std::process::Stdio;
use tokio::task::JoinHandle;

const HANG_PROBE_ENV: &str = "SN_TEST_HANG_PROBE";
const HANG_PROBE: &str = "testing::tests::тест_который_зависает_по_просьбе";

async fn exists(admin: &mut PgConnection, schema: &str) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = $1)")
        .bind(schema)
        .fetch_one(admin)
        .await
        .unwrap()
}

async fn note(admin: &mut PgConnection, schema: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT obj_description(oid, 'pg_namespace') FROM pg_namespace WHERE nspname = $1",
    )
    .bind(schema)
    .fetch_one(admin)
    .await
    .unwrap()
}

async fn run(admin: &mut PgConnection, sql: &str) {
    sqlx::query(sql).execute(admin).await.unwrap();
}

fn undated() -> String {
    format!(
        "{SCHEMA_PREFIX}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    )
}

#[test]
fn брошенная_схема_узнаётся_по_времени_в_имени_или_по_отметке_уборки() {
    let now = 1_800_000_000;
    let dated = |born: i64| format!("{SCHEMA_PREFIX}{born}_0123456789ab");
    let seen = |at: i64| format!("{SEEN_NOTE}{at}");
    assert_eq!(
        verdict(&dated(now - STALE_AFTER_SECS - 1), None, now),
        Verdict::Remove
    );
    assert_eq!(
        verdict(&dated(now - STALE_AFTER_SECS + 60), None, now),
        Verdict::Keep
    );
    assert_eq!(verdict(&dated(now + 30), None, now), Verdict::Keep);
    let legacy = "sn_t_0123456789abcdef";
    assert_eq!(verdict(legacy, None, now), Verdict::Mark);
    assert_eq!(verdict(legacy, Some("чужая заметка"), now), Verdict::Mark);
    assert_eq!(verdict(legacy, Some(&seen(now - 3600)), now), Verdict::Keep);
    assert_eq!(
        verdict(legacy, Some(&seen(now - UNDATED_STALE_AFTER_SECS - 1)), now),
        Verdict::Remove
    );
    assert_eq!(verdict("sn_t_1234567890123456", None, now), Verdict::Mark);
    assert_eq!(verdict("public", None, now), Verdict::Keep);
    assert_eq!(verdict("sn_restore_0123456789ab", None, now), Verdict::Keep);
    let named = schema_name(now);
    assert_eq!(
        born_at(named.strip_prefix(SCHEMA_PREFIX).unwrap()),
        Some(now)
    );
}

#[test]
fn тест_ждёт_новое_окно_только_если_до_конца_текущего_мало_времени() {
    let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().to_utc();
    let window = Duration::from_secs(15 * 60);
    let needed = Duration::from_secs(60);
    assert_eq!(
        window_wait(at("2026-11-19T21:30:00Z"), window, needed),
        None
    );
    assert_eq!(
        window_wait(at("2026-11-19T21:43:59Z"), window, needed),
        None
    );
    assert_eq!(
        window_wait(at("2026-11-19T21:44:30Z"), window, needed),
        Some(Duration::from_millis(30_200))
    );
    assert_eq!(
        window_wait(at("2026-11-19T21:44:59.900Z"), window, needed),
        Some(Duration::from_millis(300))
    );
    assert_eq!(
        window_wait(at("1969-12-31T23:59:30Z"), window, needed),
        Some(Duration::from_millis(30_200))
    );
    assert_eq!(
        window_wait(at("2026-11-19T21:44:30Z"), Duration::ZERO, needed),
        None
    );
}

#[tokio::test]
async fn схема_без_cleanup_удаляется_когда_тест_отпускает_базу() {
    let Some(url) = test_database_url() else {
        return;
    };
    let started = Utc::now().timestamp();
    let db = test_store().await.unwrap();
    let schema = db.schema().to_owned();
    let born = born_at(schema.strip_prefix(SCHEMA_PREFIX).unwrap()).unwrap();
    assert!((started..=Utc::now().timestamp()).contains(&born));
    let mut admin = admin(&url, "10s").await.unwrap();
    assert!(exists(&mut admin, &schema).await);
    drop(db);
    assert!(!exists(&mut admin, &schema).await);
    admin.close().await.unwrap();
}

#[tokio::test]
async fn миграции_тестов_не_стоят_в_очереди_за_общей_блокировкой() {
    let Some(url) = test_database_url() else {
        return;
    };
    let mut other = admin(&url, "120s").await.unwrap();
    sqlx::migrate::Migrate::lock(&mut other).await.unwrap();
    let db = tokio::time::timeout(Duration::from_secs(60), test_store()).await;
    other.close().await.unwrap();
    db.expect("тест ждёт, пока другой закончит миграции")
        .unwrap()
        .cleanup()
        .await;
}

#[tokio::test]
async fn замки_одного_теста_не_мешают_другому() {
    let (Some(db), Some(other)) = (empty_test_store().await, empty_test_store().await) else {
        return;
    };
    let mut held = db.store.begin().await.unwrap();
    held.lock(LockSpace::Worker, 1).await.unwrap();
    let mut same = db.store.begin().await.unwrap();
    assert!(!same.try_lock(LockSpace::Worker, 1).await.unwrap());
    let mut foreign = other.store.begin().await.unwrap();
    assert!(foreign.try_lock(LockSpace::Worker, 1).await.unwrap());
    for tx in [held, same, foreign] {
        tx.rollback().await.unwrap();
    }
    db.cleanup().await;
    other.cleanup().await;
}

#[tokio::test]
async fn схема_упавшего_теста_удаляется_даже_посреди_транзакции() {
    let Some(url) = test_database_url() else {
        return;
    };
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let failed: JoinHandle<()> = tokio::spawn(async move {
        let db = test_store().await.unwrap();
        let mut tx = db.store.pool().begin().await.unwrap();
        sqlx::query("SELECT count(*) FROM clients")
            .execute(&mut *tx)
            .await
            .unwrap();
        sender.send(db.schema().to_owned()).unwrap();
        panic!("тест упал посреди транзакции");
    });
    assert!(failed.await.unwrap_err().is_panic());
    let schema = receiver.await.unwrap();
    let mut admin = admin(&url, "10s").await.unwrap();
    assert!(!exists(&mut admin, &schema).await);
    admin.close().await.unwrap();
}

#[tokio::test]
async fn уборка_удаляет_брошенные_схемы_и_не_трогает_свежие() {
    let Some(url) = test_database_url() else {
        return;
    };
    let mut admin = admin(&url, "120s").await.unwrap();
    run(
        &mut admin,
        &format!("SELECT pg_advisory_lock({SWEEP_LOCK})"),
    )
    .await;
    let now = Utc::now().timestamp();
    let old = schema_name(now - STALE_AFTER_SECS - 60);
    let fresh = schema_name(now - STALE_AFTER_SECS + 600);
    let unmarked = undated();
    let marked_long_ago = undated();
    let marked_recently = undated();
    for schema in [&old, &fresh, &unmarked, &marked_long_ago, &marked_recently] {
        run(&mut admin, &format!("CREATE SCHEMA {}", quoted(schema))).await;
    }
    run(
        &mut admin,
        &format!("CREATE TABLE {}.leftover (id int)", quoted(&old)),
    )
    .await;
    let long_ago = now - UNDATED_STALE_AFTER_SECS - 60;
    run(
        &mut admin,
        &format!(
            "COMMENT ON SCHEMA {} IS '{SEEN_NOTE}{long_ago}'",
            quoted(&marked_long_ago)
        ),
    )
    .await;
    let recently = now - 600;
    run(
        &mut admin,
        &format!(
            "COMMENT ON SCHEMA {} IS '{SEEN_NOTE}{recently}'",
            quoted(&marked_recently)
        ),
    )
    .await;
    sweep_stale(&mut admin, now).await;
    let old_left = exists(&mut admin, &old).await;
    let marked_long_ago_left = exists(&mut admin, &marked_long_ago).await;
    let fresh_left = exists(&mut admin, &fresh).await;
    let recent_note = note(&mut admin, &marked_recently).await;
    let unmarked_note = note(&mut admin, &unmarked).await;
    for schema in [&old, &fresh, &unmarked, &marked_long_ago, &marked_recently] {
        run(
            &mut admin,
            &format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(schema)),
        )
        .await;
    }
    admin.close().await.unwrap();
    assert!(!old_left, "схема с временем старше {STALE_AFTER_SECS} с");
    assert!(!marked_long_ago_left, "схема с отметкой старше суток");
    assert!(fresh_left, "свежая схема соседнего прогона");
    assert_eq!(recent_note, Some(format!("{SEEN_NOTE}{recently}")));
    assert!(unmarked_note.is_some_and(|n| n.starts_with(SEEN_NOTE)));
}

#[tokio::test]
async fn уборка_не_ждёт_соединение_которое_тест_ещё_держит() {
    let Some(url) = test_database_url() else {
        return;
    };
    let db = empty_test_store().await.unwrap();
    let schema = db.schema().to_owned();
    let held = db.store.conn().await.unwrap();
    assert_eq!((db.store.pool().size(), db.store.pool().num_idle()), (1, 0));
    tokio::time::timeout(Duration::from_secs(60), db.cleanup())
        .await
        .expect("уборка ждала соединение, которое держит сам тест");
    drop(held);
    let mut admin = admin(&url, "10s").await.unwrap();
    assert!(!exists(&mut admin, &schema).await);
    admin.close().await.unwrap();
}

#[tokio::test]
async fn уборка_доводит_удаление_если_её_соединение_оборвали() {
    let Some(url) = test_database_url() else {
        return;
    };
    let db = empty_test_store().await.unwrap();
    let schema = db.schema().to_owned();
    let mut blocker = admin(&url, "10s").await.unwrap();
    let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut blocker)
        .await
        .unwrap();
    run(
        &mut blocker,
        &format!("CREATE TABLE {}.probe (id int)", quoted(&schema)),
    )
    .await;
    run(&mut blocker, "BEGIN").await;
    run(
        &mut blocker,
        &format!("LOCK TABLE {}.probe", quoted(&schema)),
    )
    .await;
    let removing = tokio::spawn({
        let (url, schema) = (url.clone(), schema.clone());
        async move { remove(&url, &schema).await }
    });
    let mut watcher = admin(&url, "10s").await.unwrap();
    let waiting = async {
        loop {
            let pid: Option<i32> = sqlx::query_scalar(
                "SELECT pid FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)) LIMIT 1",
            )
            .bind(blocker_pid)
            .fetch_optional(&mut watcher)
            .await
            .unwrap();
            if let Some(pid) = pid {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let cleaner = tokio::time::timeout(Duration::from_secs(30), waiting)
        .await
        .expect("уборка не дошла до удаления таблиц");
    let killed: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(cleaner)
        .fetch_one(&mut watcher)
        .await
        .unwrap();
    assert!(killed);
    run(&mut blocker, "ROLLBACK").await;
    blocker.close().await.unwrap();
    let removed = tokio::time::timeout(Duration::from_secs(60), removing)
        .await
        .expect("уборка не закончилась за 60 с")
        .unwrap();
    let left = exists(&mut watcher, &schema).await;
    watcher.close().await.unwrap();
    drop(db);
    assert!(removed, "уборка сдалась после обрыва своего соединения");
    assert!(!left);
}

#[tokio::test]
async fn тест_который_зависает_по_просьбе() {
    if std::env::var_os(HANG_PROBE_ENV).is_none() {
        return;
    }
    let db = empty_test_store().await.unwrap();
    let mut setup = admin(&test_database_url().unwrap(), "10s").await.unwrap();
    let table = format!("{}.probe", quoted(db.schema()));
    run(
        &mut setup,
        &format!("CREATE TABLE {table} (id int PRIMARY KEY)"),
    )
    .await;
    run(&mut setup, &format!("INSERT INTO {table} VALUES (1)")).await;
    setup.close().await.unwrap();
    let mut holder = db.store.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM probe WHERE id = 1 FOR UPDATE")
        .execute(&mut *holder)
        .await
        .unwrap();
    sqlx::query("UPDATE probe SET id = 1 WHERE id = 1")
        .execute(db.store.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn зависший_тест_с_базой_останавливает_прогон_с_отчётом_и_убирает_схему() {
    let Some(url) = test_database_url() else {
        return;
    };
    let run = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([HANG_PROBE, "--exact"])
        .env(HANG_ENV, "2")
        .env(HANG_PROBE_ENV, "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(90), run)
        .await
        .expect("сторож не остановил зависший тест за 90 с")
        .unwrap();
    let report = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(HUNG_EXIT_CODE), "{report}");
    assert!(
        report.contains(&format!(
            "тест {HANG_PROBE} держит тестовую базу дольше 2 с"
        )),
        "{report}"
    );
    assert!(
        report.contains("соединений в пуле теста 2, из них свободных 0"),
        "{report}"
    );
    assert!(report.contains(": idle in transaction "), "{report}");
    assert!(
        report.contains("ждёт Lock/transactionid, мешают соединения ["),
        "{report}"
    );
    assert!(
        report.contains("последний запрос: UPDATE probe SET id = 1 WHERE id = 1"),
        "{report}"
    );
    let schema = report
        .split_whitespace()
        .map(|word| word.trim_end_matches(','))
        .find(|word| word.starts_with(SCHEMA_PREFIX))
        .unwrap_or_else(|| panic!("в отчёте нет схемы теста: {report}"))
        .to_owned();
    let mut admin = admin(&url, "10s").await.unwrap();
    assert!(!exists(&mut admin, &schema).await, "{report}");
    admin.close().await.unwrap();
}
