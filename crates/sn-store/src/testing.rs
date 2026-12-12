use crate::db::{Store, StoreOptions};
use chrono::{DateTime, Utc};
use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{Connection, Executor};
use std::collections::BTreeMap;
use std::future::Future;
use std::io::Write;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub const TEST_DATABASE_ENV: &str = "SN_TEST_DATABASE_URL";
pub const HANG_ENV: &str = "SN_TEST_HANG_SECS";
pub const SCHEMA_PREFIX: &str = "sn_t_";
pub const STALE_AFTER_SECS: i64 = 6 * 3600;
pub const UNDATED_STALE_AFTER_SECS: i64 = 24 * 3600;
pub const DAY: Duration = Duration::from_secs(24 * 3600);
pub const WINDOW_ROOM: Duration = Duration::from_secs(60);
pub const HANG_AFTER: Duration = Duration::from_secs(5 * 60);

const SEEN_NOTE: &str = "sn-test seen ";
const SWEEP_LOCK: i64 = 0x736e_7465_7374;
const CLEANUP_WAIT: Duration = Duration::from_secs(90);
const REMOVE_WAIT: Duration = Duration::from_secs(60);
const GONE_WAIT: Duration = Duration::from_secs(10);
const GONE_EVERY: Duration = Duration::from_millis(50);
const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_MAX: Duration = Duration::from_secs(2);
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const WATCH_EVERY: Duration = Duration::from_secs(1);
const REPORT_WAIT: Duration = Duration::from_secs(15);
const HUNG_EXIT_CODE: i32 = 101;
const STOP_WAIT: Duration = REPORT_WAIT.saturating_add(CLEANUP_WAIT);
const DROP_TABLES_AT_ONCE: u32 = 50;
const ADMIN_APP: &str = "sn-test-admin";

const SCHEMA_BACKENDS: &str = "FROM pg_stat_activity a \
     WHERE a.pid <> pg_backend_pid() AND a.datname = current_database() \
       AND a.usename = current_user AND a.backend_type = 'client backend' \
       AND a.application_name <> $2 \
       AND (a.application_name = $1 OR a.pid IN ( \
           SELECT l.pid FROM pg_locks l JOIN pg_class c ON c.oid = l.relation \
           WHERE l.database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
             AND c.relnamespace = (SELECT oid FROM pg_namespace WHERE nspname = $1)))";

static UNLOCKED: LazyLock<Migrator> = LazyLock::new(|| {
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_locking(false);
    migrator
});
static SCHEMA_WORK: Semaphore = Semaphore::const_new(4);
static SWEPT: AtomicBool = AtomicBool::new(false);
static WATCHED: Mutex<BTreeMap<String, Watched>> = Mutex::new(BTreeMap::new());
static WATCHDOG: Once = Once::new();

pub struct TestDb {
    pub store: Store,
    schema: String,
    url: String,
    removed: bool,
}

#[derive(Clone)]
struct Watched {
    test: String,
    url: String,
    store: Store,
    since: Instant,
    stopping: bool,
}

pub fn test_database_url() -> Option<String> {
    std::env::var(TEST_DATABASE_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
}

pub async fn test_store() -> Option<TestDb> {
    let db = empty_test_store().await?;
    let _turn = SCHEMA_WORK.acquire().await;
    UNLOCKED
        .run(db.store.pool())
        .await
        .expect("миграции не применились");
    Some(db)
}

pub async fn empty_test_store() -> Option<TestDb> {
    let url = test_database_url()?;
    let database = PgConnectOptions::from_str(&url)
        .ok()
        .and_then(|o| o.get_database().map(str::to_string))
        .unwrap_or_default();
    assert!(
        database.starts_with("sn_test"),
        "{TEST_DATABASE_ENV} должен указывать на базу с именем sn_test*, сейчас: {database}"
    );
    let schema = schema_name(Utc::now().timestamp());
    let store = Store::connect_lazy(
        &url,
        StoreOptions {
            max_connections: 4,
            search_path: Some(schema.clone()),
            application_name: schema.clone(),
            ..StoreOptions::default()
        },
    )
    .expect("строка подключения к тестовой базе не читается");
    let db = TestDb {
        store,
        schema,
        url,
        removed: false,
    };
    watch(&db);
    sweep_once(&db.url);
    let mut admin = admin(&db.url, "10s")
        .await
        .expect("тестовая база недоступна");
    sqlx::query(&format!("CREATE SCHEMA {}", quoted(&db.schema)))
        .execute(&mut admin)
        .await
        .expect("не удалось создать схему для теста");
    let _ = admin.close().await;
    Some(db)
}

pub async fn wait_for_window_room(store: &Store, window: Duration) {
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(store.pool())
        .await
        .expect("тестовая база недоступна");
    if let Some(wait) = window_wait(now, window, WINDOW_ROOM) {
        tokio::time::sleep(wait).await;
    }
}

fn window_wait(now: DateTime<Utc>, window: Duration, needed: Duration) -> Option<Duration> {
    let window = i64::try_from(window.as_micros()).ok().filter(|w| *w > 0)?;
    let into = now.timestamp_micros().rem_euclid(window);
    let left = Duration::from_micros(u64::try_from(window - into).ok()?);
    (left < needed).then(|| left + Duration::from_millis(200))
}

impl TestDb {
    pub fn schema(&self) -> &str {
        &self.schema
    }

    pub async fn cleanup(mut self) {
        if stopping(&self.schema) {
            tokio::time::sleep(STOP_WAIT).await;
        }
        let _ = tokio::time::timeout(CLOSE_WAIT, self.store.close()).await;
        self.removed = remove(&self.url, &self.schema).await;
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        if watched().remove(&self.schema).is_some_and(|w| w.stopping) {
            std::thread::sleep(STOP_WAIT);
        }
        if self.removed {
            return;
        }
        let url = self.url.clone();
        let schema = self.schema.clone();
        if let Ok(worker) = std::thread::Builder::new()
            .name("sn-test-cleanup".into())
            .spawn(move || on_own_runtime(CLEANUP_WAIT, remove(&url, &schema)))
        {
            let _ = worker.join();
        }
    }
}

fn hang_limit() -> Option<Duration> {
    let secs = match std::env::var(HANG_ENV) {
        Ok(raw) => raw.trim().parse::<u64>().unwrap_or_else(|_| {
            panic!(
                "{HANG_ENV} — через сколько секунд тест с базой считается зависшим, 0 — не следить; сейчас: {raw}"
            )
        }),
        Err(_) => HANG_AFTER.as_secs(),
    };
    (secs > 0).then(|| Duration::from_secs(secs))
}

fn watched() -> MutexGuard<'static, BTreeMap<String, Watched>> {
    WATCHED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stopping(schema: &str) -> bool {
    watched().get(schema).is_some_and(|w| w.stopping)
}

fn watch(db: &TestDb) {
    let Some(limit) = hang_limit() else {
        return;
    };
    let test = std::thread::current()
        .name()
        .unwrap_or("без имени")
        .to_owned();
    watched().insert(
        db.schema.clone(),
        Watched {
            test,
            url: db.url.clone(),
            store: db.store.clone(),
            since: Instant::now(),
            stopping: false,
        },
    );
    WATCHDOG.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("sn-test-watchdog".into())
            .spawn(move || watchdog(limit));
    });
}

fn watchdog(limit: Duration) {
    loop {
        std::thread::sleep(WATCH_EVERY);
        let hung: Vec<(String, Watched)> = watched()
            .iter_mut()
            .filter(|(_, w)| !w.stopping && w.since.elapsed() >= limit)
            .map(|(schema, w)| {
                w.stopping = true;
                (schema.clone(), w.clone())
            })
            .collect();
        if !hung.is_empty() {
            stop(&hung, limit);
        }
    }
}

fn stop(hung: &[(String, Watched)], limit: Duration) -> ! {
    let report = on_own_runtime(REPORT_WAIT, report(hung, limit)).unwrap_or_else(|| {
        let names: Vec<&str> = hung.iter().map(|(_, w)| w.test.as_str()).collect();
        format!(
            "\nтесты с базой зависли дольше {} с: {}, прогон остановлен\n",
            limit.as_secs(),
            names.join(", ")
        )
    });
    {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(report.as_bytes());
        let _ = stderr.flush();
    }
    on_own_runtime(CLEANUP_WAIT, async {
        for (schema, w) in hung {
            remove(&w.url, schema).await;
        }
    });
    std::process::exit(HUNG_EXIT_CODE);
}

async fn report(hung: &[(String, Watched)], limit: Duration) -> String {
    let mut out = String::new();
    for (schema, w) in hung {
        out += &format!(
            "\nтест {} держит тестовую базу дольше {} с: похоже, завис, прогон остановлен\n  схема {schema}, соединений в пуле теста {}, из них свободных {}\n",
            w.test,
            limit.as_secs(),
            w.store.pool().size(),
            w.store.pool().num_idle()
        );
        for line in activity(&w.url, schema).await {
            out += &format!("  {line}\n");
        }
    }
    out += &format!("  предел задаёт {HANG_ENV} в секундах, 0 — не следить\n");
    out
}

#[derive(sqlx::FromRow)]
struct Backend {
    pid: i32,
    state: Option<String>,
    secs: Option<i32>,
    wait: Option<String>,
    blockers: Vec<i32>,
    query: Option<String>,
}

impl Backend {
    fn line(self) -> String {
        let secs = self.secs.map(|s| format!(" {s} с")).unwrap_or_default();
        let wait = self.wait.map(|w| format!(", ждёт {w}")).unwrap_or_default();
        let blockers = if self.blockers.is_empty() {
            String::new()
        } else {
            format!(", мешают соединения {:?}", self.blockers)
        };
        let query = self
            .query
            .filter(|q| !q.is_empty())
            .map(|q| format!("; последний запрос: {q}"))
            .unwrap_or_default();
        format!(
            "соединение {}: {}{secs}{wait}{blockers}{query}",
            self.pid,
            self.state.unwrap_or_default()
        )
    }
}

async fn activity(url: &str, schema: &str) -> Vec<String> {
    let Ok(mut admin) = admin(url, "2s").await else {
        return vec!["база не ответила, какие соединения у теста".into()];
    };
    let backends = sqlx::query_as::<_, Backend>(
        "SELECT pid, state, extract(epoch FROM now() - state_change)::int AS secs, \
                wait_event_type || '/' || wait_event AS wait, pg_blocking_pids(pid) AS blockers, \
                left(regexp_replace(query, '\\s+', ' ', 'g'), 200) AS query \
         FROM pg_stat_activity WHERE application_name = $1 ORDER BY pid",
    )
    .bind(schema)
    .fetch_all(&mut admin)
    .await;
    let _ = admin.close().await;
    match backends {
        Err(e) => vec![format!("соединения теста не прочитать: {e}")],
        Ok(backends) if backends.is_empty() => {
            vec!["открытых соединений у теста в базе нет".into()]
        }
        Ok(backends) => backends.into_iter().map(Backend::line).collect(),
    }
}

fn schema_name(born: i64) -> String {
    format!(
        "{SCHEMA_PREFIX}{born}_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn on_own_runtime<F: Future>(wait: Duration, work: F) -> Option<F::Output> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime.block_on(async { tokio::time::timeout(wait, work).await.ok() })
}

async fn admin(url: &str, lock_timeout: &str) -> Result<PgConnection, sqlx::Error> {
    let options = PgConnectOptions::from_str(url)?
        .application_name(ADMIN_APP)
        .options([
            ("lock_timeout", lock_timeout),
            ("statement_timeout", "120s"),
        ]);
    PgConnection::connect_with(&options).await
}

async fn remove(url: &str, schema: &str) -> bool {
    let _turn = SCHEMA_WORK.acquire().await;
    let deadline = Instant::now() + REMOVE_WAIT;
    let mut pause = RETRY_FIRST;
    loop {
        if let Ok(mut admin) = admin(url, "10s").await {
            let removed = terminate_and_drop(&mut admin, schema).await;
            let _ = admin.close().await;
            if removed {
                return true;
            }
        }
        if Instant::now() + pause >= deadline {
            return false;
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(RETRY_MAX);
    }
}

async fn terminate_and_drop(admin: &mut PgConnection, schema: &str) -> bool {
    let _ = sqlx::query(&format!(
        "SELECT pg_terminate_backend(a.pid) {SCHEMA_BACKENDS}"
    ))
    .bind(schema)
    .bind(ADMIN_APP)
    .execute(&mut *admin)
    .await;
    wait_gone(admin, schema).await;
    drop_schema(admin, schema).await.is_ok()
}

async fn wait_gone(admin: &mut PgConnection, schema: &str) {
    let count = format!("SELECT count(*) {SCHEMA_BACKENDS}");
    let until = Instant::now() + GONE_WAIT;
    while Instant::now() < until {
        let left: Result<i64, _> = sqlx::query_scalar(&count)
            .bind(schema)
            .bind(ADMIN_APP)
            .fetch_one(&mut *admin)
            .await;
        if !matches!(left, Ok(n) if n > 0) {
            return;
        }
        tokio::time::sleep(GONE_EVERY).await;
    }
}

async fn drop_schema(admin: &mut PgConnection, schema: &str) -> Result<(), sqlx::Error> {
    let tables = format!(
        "DO $$ DECLARE tables text; BEGIN \
         FOR tables IN \
             SELECT string_agg(t.name, ', ') FROM ( \
                 SELECT format('%I.%I', n.nspname, c.relname) AS name, \
                        (row_number() OVER (ORDER BY c.oid DESC) - 1) / {DROP_TABLES_AT_ONCE} AS part \
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = '{}' AND c.relkind IN ('r', 'p')) t \
             GROUP BY t.part ORDER BY t.part \
         LOOP \
             EXECUTE 'DROP TABLE IF EXISTS ' || tables || ' CASCADE'; \
             COMMIT; \
         END LOOP; END $$",
        schema.replace('\'', "''")
    );
    admin.execute(tables.as_str()).await?;
    let rest = format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(schema));
    admin.execute(rest.as_str()).await?;
    Ok(())
}

fn sweep_once(url: &str) {
    if SWEPT.swap(true, Ordering::SeqCst) {
        return;
    }
    let url = url.to_owned();
    let _ = std::thread::Builder::new()
        .name("sn-test-sweep".into())
        .spawn(move || on_own_runtime(CLEANUP_WAIT, sweep(&url)));
}

async fn sweep(url: &str) {
    let Ok(mut admin) = admin(url, "2s").await else {
        return;
    };
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(SWEEP_LOCK)
        .fetch_one(&mut admin)
        .await
        .unwrap_or(false);
    if locked {
        sweep_stale(&mut admin, Utc::now().timestamp()).await;
    }
    let _ = admin.close().await;
}

async fn sweep_stale(admin: &mut PgConnection, now: i64) {
    let found: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT n.nspname::text, obj_description(n.oid, 'pg_namespace') \
         FROM pg_namespace n WHERE n.nspname LIKE 'sn\\_t\\_%' ORDER BY n.nspname",
    )
    .fetch_all(&mut *admin)
    .await
    .unwrap_or_default();
    for (schema, note) in found {
        let statement = match verdict(&schema, note.as_deref(), now) {
            Verdict::Keep => continue,
            Verdict::Mark => format!(
                "COMMENT ON SCHEMA {} IS '{SEEN_NOTE}{now}'",
                quoted(&schema)
            ),
            Verdict::Remove => format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(&schema)),
        };
        let _ = sqlx::query(&statement).execute(&mut *admin).await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Keep,
    Mark,
    Remove,
}

fn verdict(schema: &str, note: Option<&str>, now: i64) -> Verdict {
    let Some(rest) = schema.strip_prefix(SCHEMA_PREFIX) else {
        return Verdict::Keep;
    };
    if let Some(born) = born_at(rest) {
        return if now - born > STALE_AFTER_SECS {
            Verdict::Remove
        } else {
            Verdict::Keep
        };
    }
    let seen = note
        .and_then(|n| n.strip_prefix(SEEN_NOTE))
        .and_then(|at| at.trim().parse::<i64>().ok());
    match seen {
        Some(seen) if now - seen > UNDATED_STALE_AFTER_SECS => Verdict::Remove,
        Some(_) => Verdict::Keep,
        None => Verdict::Mark,
    }
}

fn born_at(rest: &str) -> Option<i64> {
    let (born, tail) = rest.split_once('_')?;
    if born.is_empty() || tail.is_empty() || !born.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    born.parse().ok()
}

#[cfg(test)]
mod tests;
