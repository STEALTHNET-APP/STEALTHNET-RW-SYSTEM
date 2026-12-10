use super::*;
use sn_domain::module::ModuleId;
use sn_remnawave::models::{NodePlugin, NodePluginConfig, PluginNode, TorrentBlockerPlugin};

const BASE: &str = "/api/admin/m/torrents";
const ADDRESS: &str = "203.0.113.7";

async fn torrents_http() -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    let remna = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(remna.clone()));
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    })
}

async fn enable(h: &Http) {
    h.services()
        .modules()
        .set_enabled(h.services().store(), ModuleId::Torrents, true, None)
        .await
        .unwrap();
}

async fn reported(h: &Http, telegram_id: i64, reports: i32) -> ClientId {
    let client = h.client(telegram_id).await;
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query(
        "WITH s AS (INSERT INTO subscriptions (client_id, kind, status, expire_at) \
             VALUES ($1, 'paid', 'active', $3::timestamptz + interval '20 days') RETURNING id) \
         INSERT INTO torrent_reports (client_id, subscription_id, remna_user_id, node_uuid, node_name, \
             address, blocked, blocked_until, happened_at) \
         SELECT $1, s.id, s.id, '00000000-0000-0000-0000-000000000002', 'NL-2', $4, true, \
                $3::timestamptz + interval '1 hour', $3::timestamptz - n * interval '1 minute' \
         FROM s, generate_series(1, $2) n",
    )
    .bind(client.0)
    .bind(reports)
    .bind(start())
    .bind(ADDRESS)
    .execute(conn.conn())
    .await
    .unwrap();
    client
}

async fn key(h: &Http, owner: &str, permissions: Value) -> String {
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            owner,
            json!({ "name": "Интеграция", "permissions": permissions, "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    created["token"].as_str().unwrap().to_string()
}

fn measures(warn: bool, restrict: bool) -> Value {
    json!({
        "warn": { "on": warn, "reports": 3, "days": 7 },
        "restrict": { "on": restrict, "reports": 10, "days": 7, "hours": 24 }
    })
}

#[tokio::test]
async fn выключенный_модуль_закрывает_все_маршруты() {
    let Some(h) = torrents_http().await else {
        return;
    };
    let owner = h.owner().await;
    for path in ["summary", "clients", "nodes", "preview?reports=3&days=7"] {
        let (status, body) = h.get(&format!("{BASE}/{path}"), &owner).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}: {body}");
    }
    for (method, path, body) in [
        (Method::POST, "clients/1/unblock", json!({})),
        (Method::PUT, "measures", measures(true, true)),
        (Method::PUT, "alert", json!({ "on": true })),
        (Method::POST, "measures/1/lift", json!({})),
    ] {
        let (status, body) = h
            .write(method, &format!("{BASE}/{path}"), &owner, body)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}: {body}");
    }
    assert!(h.remna.calls().is_empty(), "{:?}", h.remna.calls());
    let (status, alerts) = h.get("/api/admin/alerts", &owner).await;
    assert_eq!(status, StatusCode::OK, "{alerts}");
    assert!(!alerts.to_string().contains("torrents"), "{alerts}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn список_показывает_кого_заметили_и_снимает_блокировку() {
    let Some(h) = torrents_http().await else {
        return;
    };
    enable(&h).await;
    let owner = h.owner().await;
    let client = reported(&h, 5_093_118_701, 4).await;
    let (status, list) = h.get(&format!("{BASE}/clients?days=7"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["total"], 1);
    let row = &list["items"][0];
    assert_eq!(row["client_id"], client.0);
    assert_eq!(row["reports"], 4);
    assert_eq!(row["blocked"], true);
    assert_eq!(row["nodes"][0]["name"], "NL-2");
    assert_eq!(row["addresses"][0]["address"], ADDRESS);
    assert_eq!(row["addresses"][0]["state"], "blocked");
    assert!(row["paused"].is_null());

    h.remna.set_plugin_nodes_offline(true);
    let path = format!("{BASE}/clients/{}/unblock", client.0);
    let (status, body) = h.write(Method::POST, &path, &owner, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "torrents.no_nodes");
    assert!(h.remna.unblocked_ips().is_empty());
    h.remna.set_plugin_nodes_offline(false);

    let (status, body) = h.write(Method::POST, &path, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["unblocked"], 1);
    assert_eq!(h.remna.unblocked_ips(), [ADDRESS]);
    let (_, list) = h.get(&format!("{BASE}/clients"), &owner).await;
    assert_eq!(list["items"][0]["addresses"][0]["state"], "lifted");
    assert_eq!(list["items"][0]["blocked"], false);
    let (status, body) = h.write(Method::POST, &path, &owner, json!({})).await;
    assert!(status.is_client_error(), "{status} {body}");
    assert_eq!(body["error"]["code"], "torrents.not_blocked");
    assert_eq!(h.remna.unblocked_ips().len(), 1);

    let mut conn = h.services().store().conn().await.unwrap();
    let journal: Vec<(String, Option<i64>, String)> = sqlx::query_as(
        "SELECT action, entity_id, details::text FROM audit_log WHERE action LIKE 'torrents.%'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(journal.len(), 1, "{journal:?}");
    assert_eq!(journal[0].0, "torrents.unblocked");
    assert_eq!(journal[0].1, Some(client.0));
    assert!(!journal[0].2.contains(ADDRESS), "{journal:?}");
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключу_api_адреса_клиентов_не_отдаются() {
    let Some(h) = torrents_http().await else {
        return;
    };
    enable(&h).await;
    let owner = h.owner().await;
    let client = reported(&h, 5_093_118_702, 4).await;
    let token = key(
        &h,
        &owner,
        json!(["clients_read", "clients_write", "modules"]),
    )
    .await;
    let (status, summary) = h.get(&format!("{BASE}/summary"), &token).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["addresses"], false);
    let (status, list) = h.get(&format!("{BASE}/clients"), &token).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["reports"], 4);
    assert_eq!(list["items"][0]["blocked"], true);
    assert_eq!(list["items"][0]["addresses"], json!([]));
    assert!(!list.to_string().contains(ADDRESS), "{list}");
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/clients/{}/unblock", client.0),
            &token,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(ADDRESS), "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn раздел_закрыт_правами() {
    let Some(h) = torrents_http().await else {
        return;
    };
    enable(&h).await;
    let owner = h.owner().await;
    let client = reported(&h, 5_093_118_703, 2).await;
    let views = ["summary", "clients", "nodes", "preview?reports=3&days=7"];
    let unblock = format!("{BASE}/clients/{}/unblock", client.0);
    let reader = h.admin("reader@example.test", AdminRole::ReadOnly).await;
    let support = h.admin("support@example.test", AdminRole::Support).await;
    let clients_only = key(&h, &owner, json!(["clients_read", "clients_write"])).await;
    let modules_only = key(&h, &owner, json!(["modules"])).await;
    for (who, token) in [
        ("наблюдатель", &reader),
        ("поддержка", &support),
        ("только клиенты", &clients_only),
        ("только модули", &modules_only),
    ] {
        for path in views {
            let (status, body) = h.get(&format!("{BASE}/{path}"), token).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        for (path, body) in [
            ("measures", measures(true, true)),
            ("alert", json!({ "on": true })),
        ] {
            let (status, body) = h
                .write(Method::PUT, &format!("{BASE}/{path}"), token, body)
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        for path in [unblock.as_str(), &format!("{BASE}/measures/1/lift")] {
            let (status, body) = h.write(Method::POST, path, token, json!({})).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
    }
    let viewer = key(&h, &owner, json!(["clients_read", "modules"])).await;
    for path in views {
        let (status, body) = h.get(&format!("{BASE}/{path}"), &viewer).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
    let (status, _) = h.write(Method::POST, &unblock, &viewer, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let admin = h.admin("admin@example.test", AdminRole::Admin).await;
    let (status, body) = h.write(Method::POST, &unblock, &admin, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, _) = h
        .send(Method::GET, &format!("{BASE}/clients"), None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    h.db.cleanup().await;
}

#[tokio::test]
async fn меры_включаются_отдельно_и_попадают_в_журнал() {
    let Some(h) = torrents_http().await else {
        return;
    };
    enable(&h).await;
    let owner = h.owner().await;
    reported(&h, 5_093_118_704, 12).await;
    reported(&h, 5_093_118_705, 3).await;
    let (status, summary) = h.get(&format!("{BASE}/summary"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["days"], 14);
    assert_eq!(summary["measures"]["warn"]["on"], false);
    assert_eq!(summary["measures"]["restrict"]["on"], false);
    assert_eq!(summary["over"], json!({ "warn": 2, "restrict": 1 }));
    assert_eq!(summary["alert"], json!({ "on": false, "ready": false }));
    assert_eq!(summary["addresses"], true);
    let (status, preview) = h
        .get(&format!("{BASE}/preview?reports=5&days=7"), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["clients"], 1);
    let (status, body) = h
        .get(&format!("{BASE}/preview?reports=0&days=7"), &owner)
        .await;
    assert!(status.is_client_error(), "{body}");

    let path = format!("{BASE}/measures");
    let (status, body) = h
        .write(Method::PUT, &path, &owner, measures(true, false))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["measures"]["warn"]["on"], true);
    assert_eq!(body["measures"]["restrict"]["on"], false);
    let (status, _) = h
        .write(Method::PUT, &path, &owner, measures(true, false))
        .await;
    assert_eq!(status, StatusCode::OK);
    let mut wrong = measures(true, true);
    wrong["restrict"]["hours"] = json!(0);
    let (status, body) = h.write(Method::PUT, &path, &owner, wrong).await;
    assert!(status.is_client_error(), "{body}");

    let alert = format!("{BASE}/alert");
    let (status, body) = h
        .write(Method::PUT, &alert, &owner, json!({ "on": true }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["on"], true);
    let (_, alerts) = h.get("/api/admin/alerts", &owner).await;
    assert!(alerts.to_string().contains("torrents"), "{alerts}");

    let mut conn = h.services().store().conn().await.unwrap();
    let journal: Vec<(String, Value)> = sqlx::query_as(
        "SELECT action, details FROM audit_log WHERE action LIKE 'torrents.%' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let actions: Vec<&str> = journal.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actions, ["torrents.measures", "torrents.alert"]);
    assert_eq!(
        journal[0].1["from"]["warn"],
        "выключено, порог: после 3 отчётов за 7 дней"
    );
    assert_eq!(journal[0].1["to"]["warn"], "после 3 отчётов за 7 дней");
    let (status, page) = h.get("/api/admin/audit?limit=10", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let text = page.to_string();
    assert!(text.contains("Торренты: изменены меры"), "{text}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn непрочитанные_настройки_плагина_не_выдаются_за_выключенные() {
    let Some(h) = torrents_http().await else {
        return;
    };
    enable(&h).await;
    let owner = h.owner().await;
    let node = |n: u128, name: &str, plugin: u128| PluginNode {
        uuid: Uuid::from_u128(n),
        name: name.into(),
        address: String::new(),
        ips: Vec::new(),
        is_connected: true,
        is_disabled: false,
        last_status_change: None,
        xray_uptime: 0.0,
        view_position: i64::try_from(n).unwrap(),
        active_plugin_uuid: Some(Uuid::from_u128(plugin)),
        versions: None,
        system: None,
        config_profile: None,
    };
    let plugin = |n: u128, name: &str, enabled: Option<bool>| NodePlugin {
        uuid: Uuid::from_u128(n),
        name: name.into(),
        plugin_config: enabled.map(|enabled| NodePluginConfig {
            torrent_blocker: TorrentBlockerPlugin { enabled },
        }),
    };
    h.remna.set_node_plugins(
        vec![
            plugin(77, "Default", Some(true)),
            plugin(78, "Запасной", Some(false)),
            plugin(79, "Пустой", None),
        ],
        vec![
            node(1, "NL-1", 77),
            node(2, "DE-1", 78),
            node(3, "TR-1", 79),
        ],
    );
    let (status, body) = h.get(&format!("{BASE}/nodes"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found: Vec<(&str, &str, &Value)> = body["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["name"].as_str().unwrap(),
                n["plugin"].as_str().unwrap(),
                &n["trouble"],
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("NL-1", "Default", &Value::Null),
            ("DE-1", "Запасной", &json!("blocker_off")),
            ("TR-1", "Пустой", &json!("unknown")),
        ]
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn старая_remnawave_объясняется_словами() {
    let Some(h) = torrents_http().await else {
        return;
    };
    enable(&h).await;
    let owner = h.owner().await;
    let client = reported(&h, 5_093_118_706, 2).await;
    let (status, nodes) = h.get(&format!("{BASE}/nodes"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{nodes}");
    assert_eq!(nodes, json!({ "supported": true, "nodes": [] }));
    h.remna.without_plugins();
    let (status, nodes) = h.get(&format!("{BASE}/nodes"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{nodes}");
    assert_eq!(nodes, json!({ "supported": false, "nodes": [] }));
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/clients/{}/unblock", client.0),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "torrents.unsupported");
    assert!(body["error"]["message"].as_str().unwrap().contains("2.7.0"));
    h.db.cleanup().await;
}
