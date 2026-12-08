use super::*;
use sn_services::updates::{BuildInfo, UpdateConfig};
use std::path::{Path, PathBuf};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const OLD: &str = "9636b626a1b72edef737125021a44ce286963c8a";
const NEW: &str = "38ea03e426da7fd6ec823484a8ccb608a92afdbd";
const NEWER: &str = "5d41402abc4b2a76b9719d911017c592ae7a4b1c";

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(helper: Option<Value>) -> Folder {
    let dir = std::env::temp_dir().join(format!("sn-updater-{}", Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("request")).unwrap();
    std::fs::create_dir_all(dir.join("status")).unwrap();
    if let Some(helper) = helper {
        std::fs::write(dir.join("status/helper.json"), helper.to_string()).unwrap();
    }
    Folder(dir)
}

async fn registry(commit: &str, created: &str) -> MockServer {
    registry_of(commit, created, "0.1.60").await
}

async fn registry_of(commit: &str, created: &str, version: &str) -> MockServer {
    let server = MockServer::start().await;
    let config = format!("sha256:{}", "ab".repeat(32));
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "schemaVersion": 2,
            "config": { "digest": config },
            "layers": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/v2/stealthnet-app/stealthnet-rw-system/blobs/{config}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "architecture": sn_services::updates::host_arch(),
            "os": "linux",
            "created": created,
            "config": { "Labels": {
                "org.opencontainers.image.revision": commit,
                "org.opencontainers.image.created": created,
                "org.opencontainers.image.version": version
            } }
        })))
        .mount(&server)
        .await;
    server
}

fn configure(http: &Http, dir: &Path, server: &MockServer) {
    configure_at(http, dir, server.uri());
}

fn configure_at(http: &Http, dir: &Path, registry: String) {
    let mut config = UpdateConfig::new(
        BuildInfo::new(Some(OLD), Some("2026-11-16T10:00:00Z")).with_label(Some("0.1.59")),
    );
    config.dir = Some(dir.to_path_buf());
    config.registry = registry;
    http.services().set_update_config(Some(config));
}

fn closed_registry() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

async fn audit_count(http: &Http, action: &str) -> usize {
    let mut conn = http.services().store().conn().await.unwrap();
    conn.audit()
        .recent_by_action(action, 50)
        .await
        .unwrap()
        .len()
}

fn request_file(dir: &Path) -> PathBuf {
    dir.join("request/request.json")
}

#[tokio::test]
async fn обновление_из_админки_заявка_пароль_отмена_и_ход() {
    let Some(http) = http().await else { return };
    let owner = http.owner().await;
    let admin = http.admin("admin@example.com", AdminRole::Admin).await;
    let support = http.admin("support@example.com", AdminRole::Support).await;

    let (status, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["helper"]["installed"], false);
    assert_eq!(body["can_update"], false);
    assert_eq!(body["current"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["latest"], Value::Null);
    let (status, _) = http.get("/api/admin/system", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let dir = folder(Some(json!({ "schema": 1, "panel_updates": true })));
    let server = registry(NEW, "2026-11-17T13:05:00Z").await;
    configure(&http, &dir.0, &server);

    let (status, _) = http
        .write(Method::POST, "/api/admin/system/check", &admin, json!({}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["state"], "ok");
    assert_eq!(body["latest"]["commit"], NEW);
    assert_eq!(body["latest"]["label"], "0.1.60");
    assert_eq!(body["current"]["commit"], OLD);
    assert_eq!(body["current"]["label"], "0.1.59");
    assert_eq!(body["helper"]["installed"], true);
    assert_eq!(body["can_update"], true);
    let (status, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"]["code"], "system.check_rate_limited");

    let (status, body) = http.get("/api/admin/system", &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["latest"], Value::Null);
    assert_eq!(body["can_update"], false);
    let (_, summary) = http.get("/api/admin/system/summary", &support).await;
    assert_eq!(summary["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(summary["commit"], OLD);
    assert_eq!(summary["built_at"], "2026-11-16T10:00:00Z");
    assert_eq!(summary["label"], "0.1.59");
    assert_eq!(summary["update"], Value::Null);
    let (_, summary) = http.get("/api/admin/system/summary", &owner).await;
    assert_eq!(summary["update"]["commit"], NEW);
    assert_eq!(summary["update"]["label"], "0.1.60");

    let update = |password: &str, target: &str| json!({ "target": target, "password": password });
    let (status, _) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &admin,
            update(PASSWORD, NEW),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update("не тот", NEW),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "auth.wrong_password");
    assert_eq!(audit_count(&http, "system.update_denied").await, 2);
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update(PASSWORD, OLD),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "system.update_stale");
    assert!(!request_file(&dir.0).exists());

    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update(PASSWORD, NEW),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let line = std::fs::read_to_string(request_file(&dir.0)).unwrap();
    assert_eq!(
        line,
        format!(
            "{{\"id\":\"{id}\",\"action\":\"update\",\"target\":\"{NEW}\",\"requested_at\":\"2026-11-16T14:52:00Z\",\"admin_id\":1}}\n"
        )
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(request_file(&dir.0))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(audit_count(&http, "system.update_requested").await, 1);
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"]["state"], "requested");
    assert_eq!(body["update"]["from_label"], "0.1.59");
    assert_eq!(body["update"]["to_label"], "0.1.60");
    assert_eq!(body["update"]["to"], NEW);
    assert_eq!(body["can_update"], false);
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update(PASSWORD, NEW),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "system.update_in_progress");

    let (status, _, _) = http
        .send(
            Method::DELETE,
            "/api/admin/system/update",
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!request_file(&dir.0).exists());
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"], Value::Null);
    assert_eq!(body["can_update"], true);
    let (status, _, body) = http
        .send(
            Method::DELETE,
            "/api/admin/system/update",
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "system.update_started");

    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update(PASSWORD, NEW),
        )
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    http.clock.set(start() + Duration::seconds(31));
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update(PASSWORD, NEW),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    std::fs::remove_file(request_file(&dir.0)).unwrap();
    let running = json!({
        "schema": 1, "id": id, "origin": "panel", "admin_id": 1,
        "from": OLD, "to": NEW, "from_version": "0.1.59", "to_version": "0.1.60", "state": "running",
        "steps": [
            { "key": "check", "state": "done", "seconds": 1 },
            { "key": "download", "state": "running" },
            { "key": "backup", "state": "pending" },
            { "key": "migrate", "state": "pending" },
            { "key": "start", "state": "pending" },
            { "key": "verify", "state": "pending" }
        ],
        "started_at": "2026-11-16T14:52:33Z", "finished_at": null, "error": null
    });
    std::fs::write(dir.0.join("status/update.json"), running.to_string()).unwrap();
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"]["state"], "running");
    assert_eq!(body["update"]["by"], "owner@example.com");
    assert_eq!(body["update"]["steps"][1]["state"], "running");
    assert_eq!(body["update"]["steps"].as_array().unwrap().len(), 6);

    let mut done = running.clone();
    done["state"] = json!("done");
    done["finished_at"] = json!("2026-11-16T14:53:21Z");
    done["downtime"] = json!(31);
    done["backup"] = json!("2026-11-16_1452_9636b62");
    std::fs::write(dir.0.join("status/update.json"), done.to_string()).unwrap();
    let mut line = done.clone();
    line["seconds"] = json!(48);
    let history = format!(
        "{}\n{}\n",
        json!({ "id": "earlier", "origin": "command", "state": "rolled_back", "error": "migrate_failed", "from": OLD, "to": NEW, "started_at": "2026-11-15T10:00:00Z" }),
        line
    );
    std::fs::write(dir.0.join("status/history.jsonl"), history).unwrap();
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"]["state"], "done");
    assert_eq!(body["update"]["downtime"], 31);
    assert_eq!(body["history"][0]["result"], "done");
    assert_eq!(body["history"][0]["by"], "owner@example.com");
    assert_eq!(body["history"][0]["seconds"], 48);
    assert_eq!(body["history"][0]["to_label"], "0.1.60");
    assert_eq!(body["history"][1]["to_label"], Value::Null);
    assert_eq!(body["history"][1]["result"], "rolled_back");
    assert_eq!(body["history"][1]["by"], Value::Null);
    http.get("/api/admin/system", &owner).await;
    assert_eq!(audit_count(&http, "system.update_finished").await, 1);
    let (_, body) = http.get("/api/admin/system", &support).await;
    assert_eq!(body["error"]["code"], "auth.forbidden");

    http.clock.set(start() + Duration::seconds(70));
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            update(PASSWORD, NEW),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    http.clock.set(start() + Duration::seconds(102));
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"]["state"], "failed", "{body}");
    assert_eq!(body["update"]["error"], "helper_silent");
    assert!(!request_file(&dir.0).exists());
    assert_eq!(audit_count(&http, "system.update_canceled").await, 2);

    let (status, body) = http
        .write(
            Method::PUT,
            "/api/admin/system/settings",
            &owner,
            json!({ "check_enabled": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["enabled"], false);
    let (status, _) = http
        .write(
            Method::PUT,
            "/api/admin/system/settings",
            &admin,
            json!({ "check_enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    http.db.cleanup().await;
}

#[tokio::test]
async fn обновление_без_помощника_с_отказавшей_версией_и_кодом_входа() {
    let Some(http) = http().await else { return };
    let owner = http.owner().await;
    let dir = folder(Some(json!({ "schema": 1, "panel_updates": false })));
    let server = registry(NEW, "2026-11-17T13:05:00Z").await;
    configure(&http, &dir.0, &server);
    let (_, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(body["latest"]["commit"], NEW);
    assert_eq!(body["helper"]["panel_updates"], false);
    assert_eq!(body["can_update"], false);
    let request = json!({ "target": NEW, "password": PASSWORD });
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            request.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "system.helper_missing");

    std::fs::write(
        dir.0.join("status/helper.json"),
        json!({ "schema": 1, "panel_updates": true, "blocked": NEW }).to_string(),
    )
    .unwrap();
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["helper"]["blocked"], NEW);
    assert_eq!(body["can_update"], false);
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            request.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "system.update_stale");

    std::fs::write(
        dir.0.join("status/helper.json"),
        json!({ "schema": 1, "panel_updates": true }).to_string(),
    )
    .unwrap();
    let (_, setup) = http
        .write(Method::POST, "/api/admin/auth/2fa/setup", &owner, json!({}))
        .await;
    let secret = setup["secret"].as_str().unwrap().to_string();
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/auth/2fa/enable",
            &owner,
            json!({ "secret": secret, "code": totp_code(&secret, start()), "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["totp_required"], true);
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            request.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "auth.totp_required");
    http.clock.set(start() + Duration::seconds(30));
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            json!({ "target": NEW, "password": PASSWORD, "code": totp_code(&secret, start() + Duration::seconds(30)) }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert!(request_file(&dir.0).exists());

    let mut old = UpdateConfig::new(BuildInfo::new(Some(NEW), Some("2026-11-18T10:00:00Z")));
    old.dir = Some(dir.0.clone());
    old.registry = server.uri();
    http.services().set_update_config(Some(old));
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["latest"], Value::Null);
    http.db.cleanup().await;
}

#[tokio::test]
async fn заявка_по_старым_сведениям_перепроверяет_реестр_и_не_сжигает_код() {
    let Some(http) = http().await else { return };
    let owner = http.owner().await;
    let dir = folder(Some(json!({ "schema": 1, "panel_updates": true })));
    let first = registry(NEW, "2026-11-17T13:05:00Z").await;
    configure(&http, &dir.0, &first);
    let (_, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(body["latest"]["commit"], NEW);
    assert_eq!(body["check"]["ready_in"], 60);
    assert_eq!(body["can_update"], true);

    let (_, setup) = http
        .write(Method::POST, "/api/admin/auth/2fa/setup", &owner, json!({}))
        .await;
    let secret = setup["secret"].as_str().unwrap().to_string();
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/auth/2fa/enable",
            &owner,
            json!({ "secret": secret, "code": totp_code(&secret, start()), "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let second = registry_of(NEWER, "2026-11-17T15:00:00Z", "0.1.61").await;
    configure(&http, &dir.0, &second);
    let later = start() + Duration::minutes(5);
    http.clock.set(later);
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["check"]["ready_in"], 0);
    assert_eq!(body["latest"]["commit"], NEW);
    let code = totp_code(&secret, later);
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            json!({ "target": NEW, "password": PASSWORD, "code": code }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "system.update_stale");
    assert_eq!(
        body["error"]["message"],
        "Уже вышла версия 0.1.61. Подтвердите обновление до неё"
    );
    assert!(!request_file(&dir.0).exists());
    assert_eq!(audit_count(&http, "system.update_denied").await, 0);
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["latest"]["commit"], NEWER);
    assert_eq!(body["latest"]["label"], "0.1.61");
    assert_eq!(body["check"]["last_checked_at"], "2026-11-16T14:57:00Z");
    assert_eq!(body["can_update"], true);

    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            json!({ "target": NEWER, "password": PASSWORD, "code": code }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let line = std::fs::read_to_string(request_file(&dir.0)).unwrap();
    assert!(line.contains(&format!("\"target\":\"{NEWER}\"")), "{line}");
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"]["to"], NEWER);
    assert_eq!(body["update"]["to_label"], "0.1.61");
    http.db.cleanup().await;
}

#[tokio::test]
async fn без_ответа_реестра_обновить_нельзя_а_ошибка_устаревшей_заявки_уходит_после_проверки() {
    let Some(http) = http().await else { return };
    let owner = http.owner().await;
    let dir = folder(Some(json!({ "schema": 1, "panel_updates": true })));
    let server = registry(NEW, "2026-11-17T13:05:00Z").await;
    configure(&http, &dir.0, &server);
    http.write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;

    let closed = closed_registry();
    configure_at(&http, &dir.0, closed.clone());
    http.clock.set(start() + Duration::hours(2));
    let (status, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["state"], "unreachable");
    assert_eq!(body["check"]["last_ok_at"], "2026-11-16T14:52:00Z");
    assert_eq!(body["latest"]["commit"], NEW);
    assert_eq!(body["can_update"], false);
    let request = json!({ "target": NEW, "password": PASSWORD });
    for after in [30, 90] {
        http.clock
            .set(start() + Duration::hours(2) + Duration::seconds(after));
        let (status, body) = http
            .write(
                Method::POST,
                "/api/admin/system/update",
                &owner,
                request.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "system.update_unchecked");
    }
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["check"]["last_checked_at"], "2026-11-16T16:53:30Z");
    assert!(!request_file(&dir.0).exists());
    assert_eq!(audit_count(&http, "system.update_requested").await, 0);

    configure(&http, &dir.0, &server);
    http.clock.set(start() + Duration::hours(3));
    let (status, body) = http
        .write(
            Method::POST,
            "/api/admin/system/update",
            &owner,
            request.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    std::fs::remove_file(request_file(&dir.0)).unwrap();
    let stale = json!({
        "schema": 1, "id": id, "origin": "panel", "admin_id": 1,
        "from": OLD, "to": NEWER, "from_version": "0.1.59", "to_version": "0.1.61", "state": "failed",
        "steps": [
            { "key": "check", "state": "done", "seconds": 1 },
            { "key": "download", "state": "failed", "seconds": 3 }
        ],
        "started_at": "2026-11-16T17:52:01Z", "finished_at": "2026-11-16T17:52:05Z", "error": "stale_request"
    });
    std::fs::write(dir.0.join("status/update.json"), stale.to_string()).unwrap();
    std::fs::write(dir.0.join("status/history.jsonl"), format!("{stale}\n")).unwrap();
    let (_, body) = http.get("/api/admin/system", &owner).await;
    assert_eq!(body["update"]["state"], "failed", "{body}");
    assert_eq!(body["update"]["error"], "stale_request");
    assert_eq!(body["update"]["to"], NEW);
    assert_eq!(body["update"]["to_label"], "0.1.60");
    assert_eq!(body["history"][0]["to"], NEW);
    assert_eq!(body["history"][0]["to_label"], "0.1.60");
    assert_eq!(body["check"]["ready_in"], 60);

    let newer = registry_of(NEWER, "2026-11-17T15:00:00Z", "0.1.61").await;
    configure(&http, &dir.0, &newer);
    http.clock
        .set(start() + Duration::hours(3) + Duration::seconds(70));
    let (status, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["update"], Value::Null, "{body}");
    assert_eq!(body["latest"]["commit"], NEWER);
    assert_eq!(body["can_update"], true);
    assert_eq!(body["history"][0]["error"], "stale_request");

    configure_at(&http, &dir.0, closed);
    http.clock.set(start() + Duration::hours(4));
    let (_, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(body["check"]["state"], "unreachable");
    assert_eq!(body["update"], Value::Null, "{body}");
    assert_eq!(body["can_update"], false);
    http.db.cleanup().await;
}

#[tokio::test]
async fn исходный_код_ведёт_на_релиз_сборки_а_без_релиза_на_коммит() {
    let Some(http) = http().await else { return };
    let owner = http.owner().await;
    let admin = http.admin("admin@example.com", AdminRole::Admin).await;
    let dir = folder(None);
    let server = registry(NEW, "2026-11-17T13:05:00Z").await;
    Mock::given(method("GET"))
        .and(path("/repos/stealthnet-app/stealthnet-rw-system/releases"))
        .and(query_param("per_page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "tag_name": "v0.1.60",
            "target_commitish": NEW,
            "draft": false,
            "published_at": "2026-11-17T13:30:00Z",
            "body": "## Новая заметка\n\n- Что появилось.\n\n### Что меняется у установленных панелей\n\n- Ничего, пока не включите `{brand}`.\n\n[Изменения в коде с v0.1.59](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/compare/v0.1.59...v0.1.60)\n"
        }])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("/releases/tags/"))
        .respond_with(ResponseTemplate::new(404))
        .expect(0)
        .mount(&server)
        .await;
    let mut config = UpdateConfig::new(
        BuildInfo::new(Some(OLD), Some("2026-11-16T10:00:00Z")).with_label(Some("0.1.59")),
    );
    config.dir = Some(dir.0.clone());
    config.registry = server.uri();
    config.releases = Some(format!(
        "{}/repos/stealthnet-app/stealthnet-rw-system",
        server.uri()
    ));
    http.services().set_update_config(Some(config));
    let (status, body) = http
        .write(Method::POST, "/api/admin/system/check", &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["latest"]["source_url"],
        "https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/releases/tag/v0.1.60"
    );
    assert_eq!(
        body["current"]["source_url"],
        format!("https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/tree/{OLD}")
    );
    assert_eq!(
        body["latest"]["commit_url"],
        format!("https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/commit/{NEW}")
    );
    assert_eq!(
        body["current"]["commit_url"],
        format!("https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/commit/{OLD}")
    );
    let notes = &body["notes"];
    assert_eq!(notes["since"], "0.1.59");
    assert_eq!(notes["more"], false);
    assert_eq!(
        notes["url"],
        "https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/releases"
    );
    let release = &notes["releases"][0];
    assert_eq!(release["label"], "0.1.60");
    assert_eq!(
        release["url"],
        "https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/releases/tag/v0.1.60"
    );
    assert_eq!(release["published_at"], "2026-11-17T13:30:00Z");
    assert_eq!(
        release["sections"],
        json!([{
            "title": [{ "text": "Новая заметка" }],
            "installed": [[
                { "text": "Ничего, пока не включите " },
                { "text": "{brand}", "code": true },
                { "text": "." }
            ]]
        }])
    );
    let (_, again) = http.get("/api/admin/system", &owner).await;
    assert_eq!(again["notes"], body["notes"]);
    let (status, other) = http.get("/api/admin/system", &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(other["notes"], Value::Null);
    http.db.cleanup().await;
}
