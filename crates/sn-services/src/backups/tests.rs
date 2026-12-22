use super::*;
use crate::{Clock, EnvFallbacks, FixedClock, ServiceDeps, SystemClock};
use sn_domain::alerts::AlertsConfig;
use sn_domain::payment::providers;
use sn_domain::settings::{keys, secret_keys};
use sn_modules::ModuleRegistry;
use sn_payments::ProviderRegistry;
use sn_remnawave::fake::{FakeRemnawave, sample_user};
use sn_store::Store;
use sn_store::testing::{TestDb, empty_test_store, test_store};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Semaphore;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "4321:TEST";
const BOT: &str = "123456:BOTTOKEN";

static RESTORES: Semaphore = Semaphore::const_new(1);

struct Env {
    db: TestDb,
    store: Store,
    services: Services,
    fake: Arc<FakeRemnawave>,
    dir: PathBuf,
}

impl Env {
    async fn cleanup(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        self.db.cleanup().await;
    }

    fn ops(&self) -> BackupOps<'_> {
        self.services.backups()
    }

    async fn restore(&self, path: &Path, password: Option<String>) -> ServiceResult<Value> {
        let _turn = RESTORES.acquire().await;
        self.ops().restore_now(path, password).await
    }
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sn-backups-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn services_for(
    store: Store,
    key: &str,
    dir: &Path,
    telegram_api: &str,
    clock: Arc<dyn Clock>,
) -> (Services, Arc<FakeRemnawave>) {
    let services = Services::new(ServiceDeps {
        store,
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(key).unwrap()),
        clock,
        env: EnvFallbacks {
            bot_token: Some(BOT.into()),
            ..EnvFallbacks::default()
        },
    });
    services.set_backup_env(Some(BackupEnv {
        dir: Some(dir.join("copies")),
        host_dir: None,
        telegram_api: telegram_api.to_string(),
        secret_key: Some(key.to_string()),
        kdf: KdfParams::QUICK,
        upload_dir: dir.join("uploads"),
        telegram_part: telegram::PART_SIZE,
        container: false,
    }));
    services.reload().await.unwrap();
    let fake = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    (services, fake)
}

async fn env_with(key: &str, telegram_api: &str) -> Option<Env> {
    env_on(key, telegram_api, Arc::new(SystemClock)).await
}

async fn env_on(key: &str, telegram_api: &str, clock: Arc<dyn Clock>) -> Option<Env> {
    let db = test_store().await?;
    let dir = temp_dir();
    let store = db.store.clone();
    let (services, fake) = services_for(store.clone(), key, &dir, telegram_api, clock).await;
    Some(Env {
        db,
        store,
        services,
        fake,
        dir,
    })
}

async fn env() -> Option<Env> {
    env_with(&SecretBox::generate_key_base64(), "http://127.0.0.1:9").await
}

async fn partial_env(key: &str, last: i64) -> Option<Env> {
    let db = empty_test_store().await?;
    let store = db.store.clone();
    let migrator = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(
            sn_store::MIGRATOR
                .iter()
                .filter(|m| m.version <= last || m.version == 400)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    migrator.run(store.pool()).await.unwrap();
    let dir = temp_dir();
    let (services, fake) = services_for(
        store.clone(),
        key,
        &dir,
        "http://127.0.0.1:9",
        Arc::new(SystemClock),
    )
    .await;
    Some(Env {
        db,
        store,
        services,
        fake,
        dir,
    })
}

async fn exec(store: &Store, sql: &str) {
    let mut conn = store.conn().await.unwrap();
    sqlx::Executor::execute(conn.conn(), sql).await.unwrap();
}

async fn seed(env: &Env) {
    exec(
        &env.store,
        "INSERT INTO clients (registration_source, note) VALUES ('bot', 'первый'), ('web', 'второй'), ('admin', NULL);\
         INSERT INTO subscriptions (client_id, kind, remna_user_id, remna_username, short_uuid, status, expire_at, traffic_limit_bytes) \
           SELECT id, 'paid', 100 + id, 'user' || id, 'short' || (100 + id), 'active', now() + interval '30 days', 107374182400 FROM clients WHERE id <= 2;\
         INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor) \
           SELECT id, 'new', 'fulfilled', '{}'::jsonb, '{}'::jsonb, 'USD', 299 FROM clients WHERE id <= 2;\
         INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, provider_txid) \
           SELECT id, client_id, 'cryptopay', 299, 'USD', 'paid', 'tx-' || id FROM orders;",
    )
    .await;
    let mut conn = env.store.conn().await.unwrap();
    conn.settings()
        .set(keys::BRAND_NAME, &serde_json::json!("Тестовый VPN"), None)
        .await
        .unwrap();
    crate::settings::write_secret(
        &mut conn,
        env.services.secrets(),
        &secret_keys::provider(providers::CRYPTOPAY, "api_token"),
        Some(TOKEN),
        None,
    )
    .await
    .unwrap();
    drop(conn);
    for id in [101, 102] {
        let mut user = sample_user(id, &format!("user{}", id - 100));
        user.traffic_limit_bytes = 107_374_182_400;
        user.hwid_device_limit = Some(3);
        env.fake.insert_user(user);
    }
    env.fake.insert_user(sample_user(500, "stranger"));
    env.services.reload().await.unwrap();
    env.services.set_remna(Some(env.fake.clone()));
}

struct Remna(Vec<u8>);

impl archive::Visitor for Remna {
    fn manifest(&mut self, _raw: &[u8]) -> std::io::Result<()> {
        Ok(())
    }

    fn remna(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        self.0.extend_from_slice(chunk);
        Ok(())
    }
}

fn remna_snapshot(path: &Path, password: Option<&str>) -> Vec<Value> {
    let mut visitor = Remna(Vec::new());
    archive::read(path, password, &mut visitor).unwrap();
    visitor
        .0
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect()
}

async fn fingerprint(store: &Store) -> BTreeMap<String, String> {
    let mut conn = store.conn().await.unwrap();
    let schema: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    let found = dump::inspect(conn.conn(), &schema, &load::RESTORE_SKIPPED)
        .await
        .unwrap();
    let mut out = BTreeMap::new();
    for table in found.tables {
        let hash: String = sqlx::query_scalar(&format!(
            "SELECT md5(coalesce(string_agg(t::text, E'\\n' ORDER BY t::text), '')) FROM {} t",
            dump::qualified(&schema, &table.name)
        ))
        .fetch_one(conn.conn())
        .await
        .unwrap();
        out.insert(table.name, hash);
    }
    out
}

async fn secret_token(services: &Services) -> Option<String> {
    let mut conn = services.store().conn().await.unwrap();
    crate::settings::read_secret(
        &mut conn,
        services.secrets(),
        &secret_keys::provider(providers::CRYPTOPAY, "api_token"),
    )
    .await
    .unwrap()
}

async fn set_password(env: &Env, password: &str) {
    let mut conn = env.store.conn().await.unwrap();
    let sealed = env
        .services
        .secrets()
        .unwrap()
        .seal_str(PASSWORD_KEY, password)
        .unwrap();
    conn.secrets()
        .set(PASSWORD_KEY, &sealed, None)
        .await
        .unwrap();
}

async fn scalar_i64(store: &Store, sql: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn копия_и_восстановление_возвращают_базу_вместе_с_подписками_и_снимком_remnawave() {
    let Some(env) = env().await else { return };
    seed(&env).await;
    exec(
        &env.store,
        "INSERT INTO theme_files (theme, path, content_type, bytes, sha256) \
         VALUES ('0123456789abcdef', 'logo.png', 'image/png', '\\x89504e4700ff'::bytea, 'demo')",
    )
    .await;
    let before = fingerprint(&env.store).await;
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    assert!(made.name.ends_with(".tar.gz"), "{}", made.name);
    assert_eq!(made.manifest.counts.clients, 3);
    assert_eq!(made.manifest.counts.subscriptions, 2);
    assert_eq!(made.manifest.counts.payments, 2);
    let remna = made.manifest.remnawave.clone().unwrap();
    assert_eq!(remna.source, "remnawave");
    assert_eq!((remna.users, remna.linked, remna.missing), (3, 2, 0));
    assert!(!made.manifest.secret_key.included);
    let inspection = inspect_file(&made.path, None).unwrap();
    assert_eq!(inspection.remna_lines, 2);
    exec(
        &env.store,
        "UPDATE clients SET note = 'испорчено';\
         INSERT INTO clients (registration_source) VALUES ('web');\
         UPDATE subscriptions SET expire_at = now() - interval '1 day', status = 'expired';\
         DELETE FROM secrets WHERE NOT starts_with(key, 'backups.');",
    )
    .await;
    assert_ne!(fingerprint(&env.store).await, before);
    let result = env.restore(&made.path, None).await.unwrap();
    let after = fingerprint(&env.store).await;
    let changed: Vec<&String> = before
        .iter()
        .filter(|(table, hash)| after.get(*table) != Some(*hash))
        .map(|(table, _)| table)
        .collect();
    assert_eq!(changed, ["audit_log", "bot_state"], "{changed:?}");
    assert_eq!(result["keys"], "same");
    assert_eq!(result["migrated"], 0);
    assert!(
        result["before"]
            .as_str()
            .unwrap()
            .contains("before-restore")
    );
    assert_eq!(secret_token(&env.services).await.as_deref(), Some(TOKEN));
    let snapshot = remna_snapshot(&made.path, None);
    let users: Vec<&Value> = snapshot.iter().skip(1).collect();
    assert_eq!(snapshot[0]["source"], "remnawave");
    assert_eq!(users.len(), 2);
    assert_eq!(users[0]["user"]["shortUuid"], "short101");
    assert_eq!(users[0]["user"]["hwidDeviceLimit"], 3);
    assert_eq!(users[0]["user"]["trafficLimitBytes"], 107_374_182_400i64);
    assert_eq!(users[0]["panel"]["short_uuid"], "short101");
    let runs = scalar_i64(
        &env.store,
        "SELECT count(*) FROM backup_runs WHERE kind = 'restore' AND state = 'done'",
    )
    .await;
    assert_eq!(runs, 1);
    let leftovers = scalar_i64(
        &env.store,
        "SELECT count(*) FROM pg_namespace WHERE nspname LIKE 'sn_restore_%'",
    )
    .await;
    assert_eq!(leftovers, 0);
    let copies = env.ops().copies().await.unwrap();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().any(|c| c.kind == RunKind::BeforeRestore));
    env.cleanup().await;
}

#[tokio::test]
async fn адреса_клиентов_не_попадают_в_копию() {
    let Some(env) = env().await else { return };
    seed(&env).await;
    let fill = "INSERT INTO client_ips (subscription_id, ip, first_seen_at, last_seen_at) \
           SELECT id, '192.0.2.1', now(), now() FROM subscriptions;\
         INSERT INTO ip_book (data, loaded_at) VALUES ('\\x00', now());\
         INSERT INTO torrent_reports (client_id, subscription_id, remna_user_id, node_uuid, node_name, \
             address, blocked, happened_at) \
           SELECT client_id, id, id, '00000000-0000-4000-8000-000000000001', 'NL-1', '192.0.2.1', true, now() \
           FROM subscriptions;\
         INSERT INTO torrent_measures (kind, client_id, subscription_id, reports, hours, created_at) \
           SELECT 'restrict', client_id, id, 10, 24, now() FROM subscriptions;\
         INSERT INTO antishare_seen (subscription_id, ip, started_at, ended_at) \
           SELECT id, '192.0.2.1', now(), now() FROM subscriptions;";
    exec(&env.store, fill).await;
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let names: Vec<&str> = made
        .manifest
        .tables
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(names.contains(&"subscriptions"));
    assert!(!names.contains(&"client_ips"));
    assert!(!names.contains(&"ip_book"));
    assert!(!names.contains(&"torrent_reports"));
    assert!(!names.contains(&"antishare_seen"));
    assert!(names.contains(&"antishare_cases"));
    let result = env.restore(&made.path, None).await.unwrap();
    assert_eq!(result["warnings"], serde_json::json!([]));
    for table in ["client_ips", "ip_book", "torrent_reports", "antishare_seen"] {
        let rows = scalar_i64(&env.store, &format!("SELECT count(*) FROM {table}")).await;
        assert_eq!(rows, 0, "{table}");
    }
    for table in ["subscriptions", "torrent_measures"] {
        let rows = scalar_i64(&env.store, &format!("SELECT count(*) FROM {table}")).await;
        assert_eq!(rows, 2, "{table}");
    }
    env.cleanup().await;
}

#[tokio::test]
async fn замеры_серверов_не_попадают_в_копию_а_доступ_агентов_остаётся() {
    let Some(env) = env().await else { return };
    seed(&env).await;
    let fill = "INSERT INTO agent_servers (name, token_hash, enrolled_at) VALUES ('Amsterdam', '\\x01', now());\
         INSERT INTO agent_samples (server_id, at, cpu) SELECT id, now(), 10 FROM agent_servers;\
         INSERT INTO agent_incidents (server_id, kind, since, seen_at) \
           SELECT id, 'lost', now(), now() FROM agent_servers;\
         INSERT INTO agent_ports (server_id, own_ports) SELECT id, '{443}' FROM agent_servers;\
         INSERT INTO agent_networks (asn, name, kind) VALUES (64500, 'Example', 'mobile');\
         INSERT INTO agent_quality (server_id, at, asn, people, active, sent, lost, speeds, speed, \
           delays, delay, passed, stuck) \
           SELECT id, now(), 64500, 3, 3, 10, 1, 1, 1, 1, 1, 1, 0 FROM agent_servers;";
    exec(&env.store, fill).await;
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let names: Vec<&str> = made
        .manifest
        .tables
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(names.contains(&"agent_servers"));
    assert!(names.contains(&"agent_ports"));
    for skipped in [
        "agent_samples",
        "agent_incidents",
        "agent_quality",
        "agent_networks",
    ] {
        assert!(!names.contains(&skipped), "{skipped}");
    }
    let result = env.restore(&made.path, None).await.unwrap();
    assert_eq!(result["warnings"], serde_json::json!([]));
    for (table, rows) in [
        ("agent_servers WHERE token_hash = '\\x01'", 1),
        ("agent_ports WHERE own_ports = '{443}'", 1),
        ("agent_samples", 0),
        ("agent_incidents", 0),
        ("agent_quality", 0),
        ("agent_networks", 0),
    ] {
        let found = scalar_i64(&env.store, &format!("SELECT count(*) FROM {table}")).await;
        assert_eq!(found, rows, "{table}");
    }
    env.cleanup().await;
}

#[tokio::test]
async fn копия_старой_версии_восстанавливается_с_обновлением_базы() {
    let key = SecretBox::generate_key_base64();
    let Some(old) = partial_env(&key, 300).await else {
        return;
    };
    seed(&old).await;
    let made = old.ops().make_now(RunKind::Manual, None).await.unwrap();
    assert!(
        made.manifest
            .migrations
            .iter()
            .all(|v| *v <= 300 || *v == 400)
    );
    assert!(!made.manifest.migrations.contains(&320));
    let Some(fresh) = env_with(&key, "http://127.0.0.1:9").await else {
        old.cleanup().await;
        return;
    };
    let preview_source = made.path.clone();
    let inspection = inspect_file(&preview_source, None).unwrap();
    let preview = fresh
        .ops()
        .preview_of(&inspection, "старая".into())
        .unwrap();
    assert!(!preview.same_version);
    assert!(preview.migrations_to_apply > 0);
    assert_eq!(preview.keys, "same");
    let result = fresh.restore(&made.path, None).await.unwrap();
    assert!(result["migrated"].as_u64().unwrap() > 0);
    assert_eq!(
        scalar_i64(&fresh.store, "SELECT count(*) FROM clients").await,
        3
    );
    assert_eq!(
        scalar_i64(
            &fresh.store,
            "SELECT count(*) FROM subscriptions WHERE short_uuid = 'short101'"
        )
        .await,
        1
    );
    assert_eq!(
        scalar_i64(&fresh.store, "SELECT count(*) FROM legacy_invoices").await,
        0
    );
    let applied = scalar_i64(
        &fresh.store,
        "SELECT count(*) FROM _sqlx_migrations WHERE success",
    )
    .await;
    assert_eq!(applied as usize, load::known_migrations().len());
    assert_eq!(secret_token(&fresh.services).await.as_deref(), Some(TOKEN));
    let next: i64 = scalar_i64(
        &fresh.store,
        "INSERT INTO clients (registration_source) VALUES ('web') RETURNING id",
    )
    .await;
    assert_eq!(next, 4);
    old.cleanup().await;
    fresh.cleanup().await;
}

#[tokio::test]
async fn копия_с_паролем_несёт_ключ_и_переносит_секреты_на_сервер_с_другим_ключом() {
    let Some(source) = env().await else { return };
    seed(&source).await;
    set_password(&source, "длинный пароль копий").await;
    let keys = source
        .services
        .secrets()
        .unwrap()
        .seal("remna.keys:1", b"{\"vless\":\"uuid-1\"}")
        .unwrap();
    {
        let mut conn = source.store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO remna_snapshots (subscription_id, remna_user_id, short_uuid, keys_nonce, keys_sealed) \
             VALUES (1, 101, 'short101', $1, $2)",
        )
        .bind(&keys.nonce)
        .bind(&keys.ciphertext)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let made = source.ops().make_now(RunKind::Manual, None).await.unwrap();
    assert!(made.name.ends_with(".tar.gz.enc"), "{}", made.name);
    assert!(made.manifest.secret_key.included);
    assert!(matches!(
        inspect_file(&made.path, None),
        Err(ArchiveError::PasswordNeeded)
    ));
    let err = source
        .ops()
        .preview(
            &Source::File {
                name: made.name.clone(),
            },
            Some("неверный пароль"),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "backups.wrong_password");
    let Some(target) = env().await else {
        source.cleanup().await;
        return;
    };
    let before = fingerprint(&target.store).await;
    let err = target
        .restore(&made.path, Some("неверный пароль".into()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "backups.wrong_password");
    assert_eq!(fingerprint(&target.store).await, before);
    let result = target
        .restore(&made.path, Some("длинный пароль копий".into()))
        .await
        .unwrap();
    assert_eq!(result["keys"], "from_copy");
    assert_eq!(result["secrets"]["mode"], "rekeyed");
    assert_eq!(secret_token(&target.services).await.as_deref(), Some(TOKEN));
    let (nonce, sealed): (Vec<u8>, Vec<u8>) = {
        let mut conn = target.store.conn().await.unwrap();
        sqlx::query_as(
            "SELECT keys_nonce, keys_sealed FROM remna_snapshots WHERE subscription_id = 1",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    let plain = target
        .services
        .secrets()
        .unwrap()
        .open(
            "remna.keys:1",
            &sn_store::SealedSecret {
                nonce,
                ciphertext: sealed,
            },
        )
        .unwrap();
    assert_eq!(plain, b"{\"vless\":\"uuid-1\"}");
    source.cleanup().await;
    target.cleanup().await;
}

#[tokio::test]
async fn копия_без_пароля_на_сервере_с_другим_ключом_предупреждает_и_стирает_секреты() {
    let Some(source) = env().await else { return };
    seed(&source).await;
    let made = source.ops().make_now(RunKind::Manual, None).await.unwrap();
    let Some(target) = env().await else {
        source.cleanup().await;
        return;
    };
    let inspection = inspect_file(&made.path, None).unwrap();
    let preview = target
        .ops()
        .preview_of(&inspection, "чужая".into())
        .unwrap();
    assert_eq!(preview.keys, "lost");
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.contains("придётся ввести заново"))
    );
    let result = target.restore(&made.path, None).await.unwrap();
    assert_eq!(result["secrets"]["mode"], "cleared");
    assert_eq!(secret_token(&target.services).await, None);
    assert_eq!(
        scalar_i64(&target.store, "SELECT count(*) FROM clients").await,
        3
    );
    assert_eq!(
        scalar_i64(
            &target.store,
            "SELECT count(*) FROM secrets WHERE NOT starts_with(key, 'backups.')"
        )
        .await,
        0
    );
    source.cleanup().await;
    target.cleanup().await;
}

#[tokio::test]
async fn битый_и_обрезанный_файл_не_трогают_базу() {
    let Some(env) = env().await else { return };
    seed(&env).await;
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let before = fingerprint(&env.store).await;
    let bytes = std::fs::read(&made.path).unwrap();
    let broken = env.dir.join("broken.tar.gz");
    let mut damaged = bytes.clone();
    let at = damaged.len() / 2;
    damaged[at] ^= 0x5a;
    std::fs::write(&broken, &damaged).unwrap();
    assert!(env.restore(&broken, None).await.is_err());
    let cut = env.dir.join("cut.tar.gz");
    std::fs::write(&cut, &bytes[..bytes.len() - 100]).unwrap();
    let err = env.restore(&cut, None).await.unwrap_err();
    assert!(err.to_string().contains("обрезан"), "{err}");
    let foreign = env.dir.join("foreign.tar.gz");
    std::fs::write(&foreign, b"PK\x03\x04 not a backup").unwrap();
    assert!(env.restore(&foreign, None).await.is_err());
    assert_eq!(fingerprint(&env.store).await, before);
    let failed = scalar_i64(
        &env.store,
        "SELECT count(*) FROM backup_runs WHERE kind = 'restore' AND state = 'failed'",
    )
    .await;
    assert_eq!(failed, 3);
    env.cleanup().await;
}

#[tokio::test]
async fn на_сервере_хранятся_только_последние_копии() {
    let Some(env) = env().await else { return };
    let mut config = BackupConfig {
        keep: 2,
        ..BackupConfig::default()
    };
    config.telegram = TelegramTarget::Off;
    {
        let mut conn = env.store.conn().await.unwrap();
        conn.settings()
            .set_as(CONFIG_KEY, &config, None)
            .await
            .unwrap();
    }
    let mut names = Vec::new();
    for _ in 0..3 {
        names.push(
            env.ops()
                .make_now(RunKind::Manual, None)
                .await
                .unwrap()
                .name,
        );
    }
    let left: Vec<String> = env
        .ops()
        .copies()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&names[2]));
    assert!(left.contains(&names[1]));
    assert!(!left.contains(&names[0]));
    env.cleanup().await;
}

#[tokio::test]
async fn копия_по_расписанию_делается_один_раз_за_слот() {
    let clock = Arc::new(FixedClock::new(Utc::now()));
    let key = SecretBox::generate_key_base64();
    let Some(env) = env_on(&key, "http://127.0.0.1:9", clock).await else {
        return;
    };
    {
        let mut conn = env.store.conn().await.unwrap();
        conn.settings()
            .set_as(
                CONFIG_KEY,
                &BackupConfig {
                    schedule: Schedule::Hours { hours: 1 },
                    ..BackupConfig::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    assert_eq!(
        env.ops().next_run_in().await.unwrap(),
        Some(std::time::Duration::ZERO)
    );
    let made = env.ops().run_scheduled().await.unwrap().unwrap();
    assert!(made.name.contains("-auto"));
    assert!(env.ops().run_scheduled().await.unwrap().is_none());
    let wait = env.ops().next_run_in().await.unwrap().unwrap();
    assert!(wait > std::time::Duration::ZERO && wait <= std::time::Duration::from_secs(3600));
    env.cleanup().await;
}

#[tokio::test]
async fn копия_уходит_в_тему_группы_уведомлений_частями_на_поддельном_bot_api() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/createForumTopic")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {"message_thread_id": 77, "name": "Резервные копии"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendDocument")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {"message_id": 5}
        })))
        .mount(&server)
        .await;
    let Some(env) = env_with(&SecretBox::generate_key_base64(), &server.uri()).await else {
        return;
    };
    seed(&env).await;
    let mut backup_env = env.ops().env();
    backup_env.telegram_part = 4096;
    env.services.set_backup_env(Some(backup_env));
    {
        let mut conn = env.store.conn().await.unwrap();
        conn.settings()
            .set_as(
                sn_domain::alerts::SETTING_KEY,
                &AlertsConfig {
                    chat_id: Some(-100_500),
                    title: Some("Админы".into()),
                    forum: true,
                    ..AlertsConfig::default()
                },
                None,
            )
            .await
            .unwrap();
        conn.settings()
            .set_as(
                CONFIG_KEY,
                &BackupConfig {
                    telegram: TelegramTarget::Alerts,
                    ..BackupConfig::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let parts = made.size.div_ceil(4096);
    assert!(parts > 1, "размер {}", made.size);
    let requests = server.received_requests().await.unwrap();
    let documents: Vec<String> = requests
        .iter()
        .filter(|r| r.url.path().ends_with("/sendDocument"))
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert_eq!(documents.len() as u64, parts);
    assert!(documents[0].contains(&format!("{}.part001", made.name)));
    assert!(documents[0].contains("77"));
    assert!(documents[0].contains("-100500"));
    assert!(documents[0].contains("Часть 1 из"));
    assert!(documents[0].contains("Тестовый VPN"));
    let copies = env.ops().copies().await.unwrap();
    let sent = copies[0].telegram.clone().unwrap();
    assert_eq!(sent.state, "sent");
    assert_eq!(sent.parts, Some(parts));
    let topics = env.services.alerts().topics().await.unwrap();
    assert_eq!(topics.get("Резервные копии"), Some(&77));
    env.cleanup().await;
}

async fn mount_closed_topic(server: &MockServer, reopen: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendMessage")))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: TOPIC_CLOSED"
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendMessage")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {"message_id": 9}
        })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/reopenForumTopic")))
        .respond_with(reopen)
        .mount(server)
        .await;
}

async fn bodies(server: &MockServer, name: &str) -> Vec<serde_json::Value> {
    let tail = format!("/{name}");
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with(&tail))
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn закрытую_тему_для_копий_бот_открывает_а_не_создаёт_новую() {
    let server = MockServer::start().await;
    mount_closed_topic(
        &server,
        ResponseTemplate::new(200).set_body_json(serde_json::json!({"ok": true, "result": true})),
    )
    .await;
    let Some(env) = env_with(&SecretBox::generate_key_base64(), &server.uri()).await else {
        return;
    };
    {
        let mut conn = env.store.conn().await.unwrap();
        conn.settings()
            .set_as(
                sn_domain::alerts::SETTING_KEY,
                &AlertsConfig {
                    chat_id: Some(-100_500),
                    title: Some("Админы".into()),
                    forum: true,
                    ..AlertsConfig::default()
                },
                None,
            )
            .await
            .unwrap();
        conn.settings()
            .set_as(
                CONFIG_KEY,
                &BackupConfig {
                    telegram: TelegramTarget::Alerts,
                    ..BackupConfig::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    let alerts = env.services.alerts();
    alerts.remember_topic("Резервные копии", 77).await.unwrap();

    env.ops().check_telegram().await.unwrap();
    assert!(bodies(&server, "createForumTopic").await.is_empty());
    let reopened = bodies(&server, "reopenForumTopic").await;
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0]["message_thread_id"], 77);
    let sent = bodies(&server, "sendMessage").await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["message_thread_id"], 77);
    assert_eq!(
        alerts.topics().await.unwrap().get("Резервные копии"),
        Some(&77)
    );
    assert_eq!(alerts.topics_problem().await.unwrap(), None);

    server.reset().await;
    mount_closed_topic(
        &server,
        ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: not enough rights to manage topics"
        })),
    )
    .await;
    env.ops().check_telegram().await.unwrap();
    assert!(bodies(&server, "createForumTopic").await.is_empty());
    let sent = bodies(&server, "sendMessage").await;
    assert_eq!(sent.len(), 2);
    assert!(sent[1].get("message_thread_id").is_none());
    let problem = alerts.topics_problem().await.unwrap().unwrap();
    assert_eq!(problem.closed.as_deref(), Some("Резервные копии"));
    assert!(problem.rights);
    assert_eq!(
        alerts.topics().await.unwrap().get("Резервные копии"),
        Some(&77)
    );
    env.cleanup().await;
}

#[tokio::test]
async fn неудачная_отправка_в_telegram_приходит_уведомлением_админам() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendDocument")))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: chat not found"
        })))
        .mount(&server)
        .await;
    let Some(env) = env_with(&SecretBox::generate_key_base64(), &server.uri()).await else {
        return;
    };
    {
        let mut conn = env.store.conn().await.unwrap();
        conn.settings()
            .set_as(
                sn_domain::alerts::SETTING_KEY,
                &AlertsConfig {
                    chat_id: Some(-100_500),
                    ..AlertsConfig::default()
                },
                None,
            )
            .await
            .unwrap();
        conn.settings()
            .set_as(
                CONFIG_KEY,
                &BackupConfig {
                    telegram: TelegramTarget::Chat { chat_id: -100_777 },
                    ..BackupConfig::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    assert!(env.services.alerts().collect().await.unwrap().is_empty());
    env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let copies = env.ops().copies().await.unwrap();
    let failed = copies[0].telegram.clone().unwrap();
    assert_eq!(failed.state, "failed");
    assert!(failed.error.unwrap().contains("чат не найден"));
    let alerts = env.services.alerts().collect().await.unwrap();
    let backup_alerts: Vec<_> = alerts
        .iter()
        .filter(|a| a.kind == AlertKind::Backups)
        .collect();
    assert_eq!(backup_alerts.len(), 1, "{alerts:?}");
    assert!(
        backup_alerts[0]
            .html
            .contains("Копия не отправлена в Telegram")
    );
    assert!(env.services.alerts().collect().await.unwrap().is_empty());
    env.cleanup().await;
}

#[tokio::test]
async fn все_зашифрованные_столбцы_известны_восстановлению() {
    let Some(env) = env().await else { return };
    let mut conn = env.store.conn().await.unwrap();
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns \
         WHERE table_schema = current_schema() AND data_type = 'bytea' AND column_name LIKE '%nonce' \
         ORDER BY 1, 2",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let unknown: Vec<&(String, String)> = columns
        .iter()
        .filter(|(t, c)| !sealed::COLUMNS.contains(&(t.as_str(), c.as_str())))
        .collect();
    assert!(
        unknown.is_empty(),
        "новый зашифрованный столбец {unknown:?}: добавьте его перешифровку в backups/sealed.rs"
    );
    assert!(columns.len() >= 4, "{columns:?}");
    env.cleanup().await;
}

#[test]
fn часовой_пояс_подписывается_как_utc_со_сдвигом() {
    use chrono::FixedOffset;
    assert_eq!(utc_label(FixedOffset::east_opt(0).unwrap()), "UTC");
    assert_eq!(utc_label(FixedOffset::east_opt(3 * 3600).unwrap()), "UTC+3");
    assert_eq!(
        utc_label(FixedOffset::east_opt(5 * 3600 + 1800).unwrap()),
        "UTC+5:30"
    );
    assert_eq!(utc_label(FixedOffset::west_opt(4 * 3600).unwrap()), "UTC−4");
    assert_eq!(size_text(500), "1 КБ");
    assert_eq!(size_text(19_500_000), "18,6 МБ");
    assert_eq!(
        counts_line(&Counts {
            clients: 1284,
            subscriptions: 1,
            active_subscriptions: None,
            payments: 22
        }),
        "1\u{a0}284 клиента, 1 подписка, 22 оплаты"
    );
}

#[tokio::test]
async fn без_папки_для_копий_панель_объясняет_что_делать() {
    let Some(env) = env().await else { return };
    let mut backup_env = env.ops().env();
    backup_env.dir = None;
    env.services.set_backup_env(Some(backup_env));
    let err = env.ops().make_now(RunKind::Manual, None).await.unwrap_err();
    assert_eq!(err.code(), NO_DIR);
    let view = env.ops().view(None).await.unwrap();
    assert!(!view.storage.configured);
    let problem = view.storage.problem.unwrap();
    assert!(problem.contains("SN_BACKUP_DIR"), "{problem}");
    assert!(!problem.contains("stealthnet update"), "{problem}");
    assert!(err.to_string().contains("SN_BACKUP_DIR"), "{err}");
    assert_eq!(view.next_at, None);
    assert_eq!(env.ops().next_run_in().await.unwrap(), None);
    let mut docker = env.ops().env();
    docker.container = true;
    env.services.set_backup_env(Some(docker));
    let view = env.ops().view(None).await.unwrap();
    assert!(
        view.storage
            .problem
            .unwrap()
            .contains("sudo stealthnet update")
    );
    let err = env.ops().make_now(RunKind::Manual, None).await.unwrap_err();
    assert!(err.to_string().contains("sudo stealthnet update"), "{err}");
    env.cleanup().await;
}

#[tokio::test]
async fn в_копии_считаются_живые_клиенты_действующие_подписки_и_оплаченные_счета() {
    let Some(env) = env().await else { return };
    seed(&env).await;
    exec(
        &env.store,
        "INSERT INTO clients (registration_source, deleted_at) VALUES ('bot', now()), ('web', now());\
         INSERT INTO subscriptions (client_id, kind, status, expire_at) \
           SELECT id, 'paid', 'active', now() + interval '10 days' FROM clients WHERE deleted_at IS NOT NULL;\
         INSERT INTO subscriptions (client_id, kind, status, expire_at, ended_at, remna_missing_at) VALUES \
           (3, 'trial', 'limited', now() + interval '2 days', NULL, NULL), \
           (3, 'paid', 'expired', now() - interval '1 day', NULL, NULL), \
           (3, 'paid', NULL, now() - interval '1 hour', NULL, NULL), \
           (3, 'paid', NULL, now() + interval '1 hour', NULL, NULL), \
           (3, 'paid', 'disabled', now() + interval '5 days', NULL, NULL), \
           (3, 'paid', 'active', now() + interval '3 days', now(), NULL), \
           (3, 'paid', 'active', now() + interval '3 days', NULL, now());\
         INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor) \
           SELECT 3, 'new', 'pending', '{}'::jsonb, '{}'::jsonb, 'USD', 199 FROM generate_series(1, 6);\
         INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status) \
           SELECT o.id, 3, CASE WHEN n = 6 THEN 'balance' ELSE 'cryptopay' END, 199, 'USD', \
             (ARRAY['pending', 'canceled', 'failed', 'refunded', 'partially_refunded', 'paid'])[n::int] \
           FROM (SELECT id, row_number() OVER (ORDER BY id) AS n FROM orders WHERE client_id = 3) o;",
    )
    .await;
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let counts = made.manifest.counts;
    assert_eq!(counts.clients, 3);
    assert_eq!(counts.subscriptions, 4);
    assert_eq!(counts.active_subscriptions, Some(4));
    assert_eq!(counts.payments, 4);
    let rows = |name: &str| {
        made.manifest
            .tables
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.rows)
    };
    assert_eq!(rows("clients"), Some(5));
    assert_eq!(rows("subscriptions"), Some(11));
    assert_eq!(rows("payments"), Some(8));
    let ops = env.ops();
    let values = caption::values(
        &ops.caption_facts(&made),
        ops.services.settings().remna_offset(),
    );
    let (caption, _) = BackupOps::caption(&made, None, &values, 0, 1, false);
    assert!(
        caption.contains("3 клиента, 4 подписки, 4 оплаты"),
        "{caption}"
    );
    assert!(!caption.contains(super::SITE_VIDEOS_NOTE));
    assert!(!ops.site_videos().await);
    let (with_videos, _) = BackupOps::caption(&made, None, &values, 1, 3, true);
    assert!(
        with_videos.ends_with(&format!(
            "{}\nЧасть 2 из 3. Соберите части в один файл: <code>cat {}.part* &gt; {}</code>",
            super::SITE_VIDEOS_NOTE,
            made.name,
            made.name
        )),
        "{with_videos}"
    );
    let copies = env.ops().copies().await.unwrap();
    assert_eq!(copies[0].counts, Some(counts));
    let preview = env
        .ops()
        .preview(
            &Source::File {
                name: made.name.clone(),
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(preview.counts, counts);
    assert_eq!(
        preview.rows,
        made.manifest.tables.iter().map(|t| t.rows).sum::<u64>()
    );
    env.cleanup().await;
}

fn form_field(body: &str, name: &str) -> Option<String> {
    let marker = format!("name=\"{name}\"\r\n\r\n");
    let start = body.find(&marker)? + marker.len();
    let end = body[start..].find("\r\n--")?;
    Some(body[start..start + end].to_string())
}

async fn captions(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/sendDocument"))
        .filter_map(|r| form_field(&String::from_utf8_lossy(&r.body), "caption"))
        .collect()
}

async fn chat_env(server: &MockServer, caption: Option<&str>) -> Option<Env> {
    let env = env_with(&SecretBox::generate_key_base64(), &server.uri()).await?;
    seed(&env).await;
    let mut conn = env.store.conn().await.unwrap();
    conn.settings()
        .set_as(
            CONFIG_KEY,
            &BackupConfig {
                telegram: TelegramTarget::Chat { chat_id: -100_700 },
                caption: caption.map(str::to_string),
                ..BackupConfig::default()
            },
            None,
        )
        .await
        .unwrap();
    drop(conn);
    Some(env)
}

async fn backup_admin(env: &Env) -> AdminId {
    let mut conn = env.store.conn().await.unwrap();
    conn.admins()
        .create(&sn_store::NewAdmin {
            email: "backups@example.com".into(),
            password_hash: "x".into(),
            role: sn_domain::access::AdminRole::Owner,
            must_change_password: false,
        })
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn по_умолчанию_подпись_к_копии_прежняя_а_своя_заполняется_подстановками() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendDocument")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {"message_id": 5}
        })))
        .mount(&server)
        .await;
    let Some(env) = chat_env(&server, None).await else {
        return;
    };
    let ops = env.ops();
    let first = ops.make_now(RunKind::Manual, None).await.unwrap();
    let offset = env.services.settings().remna_offset();
    let local = first.manifest.created_at.with_timezone(&offset);
    let old = [
        "<b>Резервная копия Тестовый VPN</b>".to_string(),
        format!(
            "{} {} · вручную · {}",
            local.format("%d.%m.%Y %H:%M"),
            utc_label(offset),
            size_text(first.size)
        ),
        counts_line(&first.manifest.counts),
        "Без пароля: ключей платёжек в копии нет.".to_string(),
    ]
    .join("\n");
    assert_eq!(captions(&server).await, vec![old]);
    let view = ops.view(None).await.unwrap();
    assert_eq!(view.config.caption.text, None);
    assert_eq!(view.config.caption.default, caption::DEFAULT);
    assert_eq!(view.config.caption.samples["sha256"], first.sha256);
    assert_eq!(
        view.config.caption.samples["remnawave_version"],
        sn_remnawave::SUPPORTED_VERSION
    );
    assert_eq!(view.config.caption.samples["brand"], "Тестовый VPN");

    let admin = backup_admin(&env).await;
    let meta = RequestMeta::default();
    let unknown = ops
        .set_caption(admin, Some("{brand} {name}"), &meta)
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), "backups.caption");
    let template = "<b>{brand}</b> #backup\r\nRemnawave {remnawave_version} · PostgreSQL {postgres}\n<code>{sha256}</code>\n{disk}";
    let view = ops.set_caption(admin, Some(template), &meta).await.unwrap();
    let clean = "<b>{brand}</b> #backup\nRemnawave {remnawave_version} · PostgreSQL {postgres}\n<code>{sha256}</code>\n{disk}";
    assert_eq!(view.config.caption.text.as_deref(), Some(clean));
    assert_eq!(ops.config().await.unwrap().caption.as_deref(), Some(clean));
    let second = ops.make_now(RunKind::Manual, None).await.unwrap();
    let sent = captions(&server).await;
    assert_eq!(sent.len(), 2);
    let head = format!(
        "<b>Тестовый VPN</b> #backup\nRemnawave {} · PostgreSQL {}\n<code>{}</code>\nсвободно ",
        sn_remnawave::SUPPORTED_VERSION,
        second.manifest.postgres.clone().unwrap(),
        second.sha256
    );
    assert!(sent[1].starts_with(&head), "{}", sent[1]);
    assert_eq!(
        second
            .manifest
            .remnawave
            .as_ref()
            .and_then(|r| r.version.as_deref()),
        Some(sn_remnawave::SUPPORTED_VERSION)
    );

    let view = ops
        .set_caption(admin, Some(caption::DEFAULT), &meta)
        .await
        .unwrap();
    assert_eq!(view.config.caption.text, None);
    ops.set_caption(admin, None, &meta).await.unwrap();
    assert_eq!(ops.config().await.unwrap().caption, None);
    assert_eq!(
        scalar_i64(
            &env.store,
            "SELECT count(*) FROM audit_log WHERE action = 'backups.caption_changed'"
        )
        .await,
        2
    );
    env.cleanup().await;
}

#[tokio::test]
async fn свою_подпись_которую_не_принял_telegram_бот_заменяет_прежней() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendDocument")))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: can't parse entities: unsupported start tag"
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{BOT}/sendDocument")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {"message_id": 6}
        })))
        .mount(&server)
        .await;
    let Some(env) = chat_env(&server, Some("<b>{brand}</b> своя")).await else {
        return;
    };
    let made = env.ops().make_now(RunKind::Manual, None).await.unwrap();
    let sent = captions(&server).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], "<b>Тестовый VPN</b> своя");
    assert!(
        sent[1].starts_with("<b>Резервная копия Тестовый VPN</b>\n"),
        "{}",
        sent[1]
    );
    let copies = env.ops().copies().await.unwrap();
    let delivery = copies
        .iter()
        .find(|c| c.name == made.name)
        .and_then(|c| c.telegram.clone())
        .unwrap();
    assert_eq!(delivery.state, "sent");
    env.cleanup().await;
}

#[test]
fn настройки_копий_без_подписи_читаются_и_пишутся_как_раньше() {
    let old: BackupConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(old, BackupConfig::default());
    let written = serde_json::to_value(BackupConfig::default()).unwrap();
    assert!(written.get("caption").is_none(), "{written}");
    let custom = BackupConfig {
        caption: Some("{brand}".into()),
        ..BackupConfig::default()
    };
    let written = serde_json::to_value(&custom).unwrap();
    assert_eq!(written["caption"], "{brand}");
    let back: BackupConfig = serde_json::from_value(written).unwrap();
    assert_eq!(back, custom);
    let info: RemnaInfo =
        serde_json::from_str(r#"{"source":"remnawave","taken_at":null}"#).unwrap();
    assert_eq!(info.version, None);
    assert!(
        serde_json::to_value(&info)
            .unwrap()
            .get("version")
            .is_none()
    );
}
