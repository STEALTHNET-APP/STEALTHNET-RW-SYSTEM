use super::app_links::Lines;
use super::*;
use sn_domain::module::ModuleId;
use std::sync::Mutex;

const ADMIN: &str = "/api/admin/m/servers";
const PUBLIC: &str = "/api/public/m/servers";
const PANEL: &str = "https://panel.example.com";
const TABLES: [&str; 6] = [
    "agent_servers",
    "agent_samples",
    "agent_incidents",
    "agent_ports",
    "agent_networks",
    "agent_quality",
];

struct Agents(std::path::PathBuf);

impl Agents {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sn-agents-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("x86_64"), b"intel").unwrap();
        Agents(path)
    }
}

impl Drop for Agents {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn servers_http(agents: &Agents) -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks {
            public_url: Some(PANEL.into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    services.set_agent_dir(Some(agents.0.clone()));
    let remna = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(remna.clone()));
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    })
}

async fn switch(h: &Http, owner: &str, enabled: bool) {
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/servers",
            owner,
            json!({ "enabled": enabled }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn plain(
    h: &Http,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router(h.state.clone())
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn count(h: &Http, table: &str) -> i64 {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn joined(h: &Http, owner: &str) -> String {
    enrolled(h, owner).await.1
}

async fn enrolled(h: &Http, owner: &str) -> (String, String) {
    let (status, install) = h
        .write(
            Method::POST,
            &format!("{ADMIN}/add"),
            owner,
            json!({ "name": "DE-1" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{install}");
    let command = install["command"].as_str().unwrap();
    let code = command.rsplit(' ').next().unwrap();
    let (status, reply) = plain(h, Method::POST, &format!("{PUBLIC}/enroll"), None, code).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let token = reply
        .lines()
        .find_map(|line| line.strip_prefix("token="))
        .unwrap();
    (code.to_string(), token.to_string())
}

#[tokio::test]
async fn выключенный_модуль_ничего_не_принимает_и_не_показывает() {
    let agents = Agents::new();
    let Some(h) = servers_http(&agents).await else {
        return;
    };
    let owner = h.owner().await;
    let modules = h.services().modules();
    assert!(!modules.is_enabled(ModuleId::Servers));
    assert!(
        modules
            .enabled()
            .iter()
            .all(|m| m.id() != ModuleId::Servers)
    );
    let module = modules.get(ModuleId::Servers);
    assert!(!module.tasks().is_empty() && module.cleanup_tasks().is_empty());
    for (method, path) in [
        (Method::GET, format!("{ADMIN}/status")),
        (Method::POST, format!("{ADMIN}/add")),
        (Method::GET, format!("{ADMIN}/1/day")),
        (Method::GET, format!("{ADMIN}/quality")),
        (Method::GET, format!("{ADMIN}/quality/1")),
        (Method::POST, format!("{ADMIN}/1/code")),
        (Method::POST, format!("{ADMIN}/1/revoke")),
        (Method::PUT, format!("{ADMIN}/1")),
        (Method::DELETE, format!("{ADMIN}/1")),
    ] {
        let (status, body) = h
            .write(method.clone(), &path, &owner, json!({ "name": "DE-1" }))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path} {body}");
    }
    for (method, path) in [
        (Method::GET, format!("{PUBLIC}/install")),
        (Method::GET, format!("{PUBLIC}/agent/x86_64")),
        (Method::POST, format!("{PUBLIC}/enroll")),
        (Method::POST, format!("{PUBLIC}/report")),
        (Method::POST, format!("{PUBLIC}/quality")),
    ] {
        let (status, _) = plain(&h, method.clone(), &path, Some("sna_нет"), "{}").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
    }
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert!(
        !me["modules"]
            .as_array()
            .unwrap()
            .contains(&json!("servers"))
    );
    let (_, alerts) = h.get("/api/admin/settings/alerts", &owner).await;
    assert!(!alerts.to_string().contains("\"servers\""), "{alerts}");
    for table in TABLES {
        assert_eq!(count(&h, table).await, 0, "{table}");
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn после_выключения_агент_получает_отказ_а_серверы_остаются() {
    let agents = Agents::new();
    let Some(h) = servers_http(&agents).await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, true).await;
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert!(
        me["modules"]
            .as_array()
            .unwrap()
            .contains(&json!("servers"))
    );
    let token = joined(&h, &owner).await;
    let report = format!("{PUBLIC}/report");
    let body = r#"{"cpu":10,"rx":5,"tx":6}"#;
    let (status, reply) = plain(&h, Method::POST, &report, Some(&token), body).await;
    assert_eq!((status, reply.as_str()), (StatusCode::OK, "interval=60\n"));

    switch(&h, &owner, false).await;
    h.clock.set(start() + chrono::Duration::minutes(1));
    for path in ["report", "enroll", "quality"] {
        let (status, reply) = plain(
            &h,
            Method::POST,
            &format!("{PUBLIC}/{path}"),
            Some(&token),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(
            !reply.contains("DE-1") && !reply.contains(&token),
            "{reply}"
        );
    }
    assert_eq!(count(&h, "agent_samples").await, 1);

    switch(&h, &owner, true).await;
    h.clock.set(start() + chrono::Duration::minutes(2));
    let (status, _) = plain(&h, Method::POST, &report, Some(&token), body).await;
    assert_eq!(status, StatusCode::OK);
    let (_, view) = h.get(&format!("{ADMIN}/status"), &owner).await;
    assert_eq!(view["servers"][0]["state"], "ok");
    assert_eq!(count(&h, "agent_samples").await, 2);
    h.db.cleanup().await;
}

#[tokio::test]
async fn пределы_и_права_работают_на_настоящем_сервере() {
    let agents = Agents::new();
    let Some(h) = servers_http(&agents).await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, true).await;
    let token = joined(&h, &owner).await;
    let report = format!("{PUBLIC}/report");
    for size in [70 * 1024, 2 * 1024 * 1024] {
        let big = format!("{{\"os\":\"{}\"}}", "x".repeat(size));
        let (status, _) = plain(&h, Method::POST, &report, Some(&token), &big).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{size}");
    }
    let (status, reply) = plain(&h, Method::POST, &report, Some("sna_чужой"), "{}").await;
    assert_eq!((status, reply.as_str()), (StatusCode::UNAUTHORIZED, ""));
    let (status, _) = plain(&h, Method::POST, &report, Some(&owner), "{}").await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "сессия админа — не токен агента"
    );
    let (status, _) = plain(
        &h,
        Method::GET,
        &format!("{ADMIN}/status"),
        Some(&token),
        "",
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "токен агента в админку не пускает"
    );
    let (status, _) = plain(&h, Method::GET, &report, Some(&token), "").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, _) = h.get(&format!("{ADMIN}/status"), &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = plain(&h, Method::GET, &format!("{ADMIN}/status"), None, "").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, view) = h
        .write(
            Method::PUT,
            "/api/admin/settings/maintenance",
            &owner,
            json!({ "enabled": true, "message_ru": "Обновляем", "message_en": "", "until": null }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, _) = plain(&h, Method::POST, &report, Some(&token), "{}").await;
    assert_eq!(status, StatusCode::OK, "тех. работы агентов не касаются");
    h.db.cleanup().await;
}

#[tokio::test]
async fn токен_и_код_установки_не_попадают_в_логи() {
    let agents = Agents::new();
    let Some(h) = servers_http(&agents).await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, true).await;
    let lines = Arc::new(Mutex::new(Vec::new()));
    let second = tracing::Dispatch::new(Lines(Arc::default()));
    let journal = tracing::Dispatch::new(Lines(lines.clone()));
    let guard = tracing::dispatcher::set_default(&journal);
    let (code, token) = enrolled(&h, &owner).await;
    let report = format!("{PUBLIC}/report");
    for body in [r#"{"cpu":10}"#, "не json"] {
        plain(&h, Method::POST, &report, Some(&token), body).await;
    }
    let (status, _) = plain(&h, Method::POST, &format!("{PUBLIC}/enroll"), None, &code).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    drop(guard);
    drop(second);
    let lines = lines.lock().unwrap().clone();
    assert!(
        lines.iter().any(|line| line.contains(&report)),
        "журнал не собран: {lines:?}"
    );
    let bare = code.replace('-', "");
    for line in &lines {
        for secret in [token.as_str(), code.as_str(), bare.as_str(), "sna_"] {
            assert!(!line.contains(secret), "{line}");
        }
    }
    h.db.cleanup().await;
}

const CLIENT: &str = "203.0.113.0";

fn measured(rows: usize) -> String {
    let row = json!([CLIENT, 9, 60, 9000, 90, 40, 596_000, 60, 660_000, 50, 1]);
    json!({ "agent": "1.1.0", "failed": false, "rows": vec![row; rows] }).to_string()
}

async fn measuring(h: &Http, owner: &str, on: bool) {
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/modules/servers/config",
            owner,
            json!({ "config": { "quality": if on { "true" } else { "false" } }, "clear": [] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn качество_связи_включается_отдельно_и_отвечает_отказом_без_него() {
    let agents = Agents::new();
    let Some(h) = servers_http(&agents).await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, true).await;
    let token = joined(&h, &owner).await;
    let (_, status) = h.get(&format!("{ADMIN}/status"), &owner).await;
    let id = status["servers"][0]["id"].as_i64().unwrap();
    let (code, _) = h
        .write(
            Method::PUT,
            &format!("{ADMIN}/{id}"),
            &owner,
            json!({ "ports": [443] }),
        )
        .await;
    assert_eq!(code, StatusCode::OK);
    let quality = format!("{PUBLIC}/quality");
    let report = format!("{PUBLIC}/report");
    let body = r#"{"agent":"1.1.0","cpu":10}"#;

    let (status, _) = plain(&h, Method::POST, &quality, Some(&token), &measured(1)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, reply) = plain(&h, Method::POST, &report, Some(&token), body).await;
    assert_eq!(reply, "interval=60\n");
    let (_, view) = h.get(&format!("{ADMIN}/quality"), &owner).await;
    assert_eq!(view["on"], false);

    measuring(&h, &owner, true).await;
    h.clock.set(start() + chrono::Duration::minutes(1));
    let (_, reply) = plain(&h, Method::POST, &report, Some(&token), body).await;
    assert_eq!(reply, "interval=60\nports=443\n");
    let (status, _) = plain(&h, Method::POST, &quality, Some(&token), &measured(600)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = plain(&h, Method::POST, &quality, Some(&token), &measured(3500)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, _) = plain(&h, Method::POST, &quality, Some(&owner), &measured(1)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = plain(&h, Method::GET, &quality, Some(&token), "").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (status, view) = h.get(&format!("{ADMIN}/quality?span=week"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!((&view["on"], &view["ready"]), (&json!(true), &json!(false)));
    assert_eq!(view["servers"][0]["state"], "ok");
    let (status, _) = h.get(&format!("{ADMIN}/quality?span=year"), &owner).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    measuring(&h, &owner, false).await;
    h.clock.set(start() + chrono::Duration::minutes(2));
    let (_, reply) = plain(&h, Method::POST, &report, Some(&token), body).await;
    assert_eq!(reply, "interval=60\n");
    let (status, _) = plain(&h, Method::POST, &quality, Some(&token), &measured(1)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.db.cleanup().await;
}

#[tokio::test]
async fn сети_клиентов_не_попадают_в_логи_и_журнал() {
    let agents = Agents::new();
    let Some(h) = servers_http(&agents).await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, true).await;
    measuring(&h, &owner, true).await;
    let token = joined(&h, &owner).await;
    let lines = Arc::new(Mutex::new(Vec::new()));
    let second = tracing::Dispatch::new(Lines(Arc::default()));
    let journal = tracing::Dispatch::new(Lines(lines.clone()));
    let guard = tracing::dispatcher::set_default(&journal);
    let quality = format!("{PUBLIC}/quality");
    for body in [measured(1), format!("не json {CLIENT}")] {
        plain(&h, Method::POST, &quality, Some(&token), &body).await;
    }
    drop(guard);
    drop(second);
    let lines = lines.lock().unwrap().clone();
    assert!(
        lines.iter().any(|line| line.contains(&quality)),
        "журнал не собран: {lines:?}"
    );
    assert!(lines.iter().all(|line| !line.contains("203.0.113")));
    let mut conn = h.services().store().conn().await.unwrap();
    let audit: Vec<String> = sqlx::query_scalar("SELECT row_to_json(t)::text FROM audit_log t")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert!(audit.iter().all(|line| !line.contains("203.0.113")));
    drop(conn);
    h.db.cleanup().await;
}
