use super::*;
use axum::extract::ConnectInfo;
use sn_domain::RemnaUserId;
use sn_domain::module::ModuleId;
use sn_remnawave::UserStatus;
use sn_remnawave::fake::{Fault, sample_device, sample_user};
use sn_remnawave::models::{NodePlugin, NodePluginConfig, PluginNode, TorrentBlockerPlugin};
use std::net::SocketAddr;

const BASE: &str = "/api/admin/m/blocks";
const HOME: &str = "203.0.113.7";
const HWID: &str = "3f8ac21d7b604e51";
const SHORT: &str = "3f8a…4e51";

fn nl() -> Uuid {
    Uuid::from_u128(1)
}

fn tr() -> Uuid {
    Uuid::from_u128(2)
}

fn node(uuid: Uuid, name: &str, connected: bool) -> PluginNode {
    PluginNode {
        uuid,
        name: name.into(),
        address: format!("192.0.2.{}", uuid.as_u128()),
        ips: Vec::new(),
        is_connected: connected,
        is_disabled: false,
        last_status_change: None,
        xray_uptime: 0.0,
        view_position: i64::try_from(uuid.as_u128()).unwrap(),
        active_plugin_uuid: None,
        versions: None,
        system: None,
        config_profile: None,
    }
}

async fn blocks_http(enabled: bool) -> Option<Http> {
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
    remna.set_node_plugins(
        vec![NodePlugin {
            uuid: Uuid::from_u128(77),
            name: "Default".into(),
            plugin_config: Some(NodePluginConfig {
                torrent_blocker: TorrentBlockerPlugin { enabled: true },
            }),
        }],
        vec![node(nl(), "NL-1", true), node(tr(), "TR-1", true)],
    );
    services.set_remna(Some(remna.clone()));
    let h = Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna,
    };
    if enabled {
        enable(&h, ModuleId::Blocks).await;
    }
    Some(h)
}

async fn enable(h: &Http, module: ModuleId) {
    h.services()
        .modules()
        .set_enabled(h.services().store(), module, true, None)
        .await
        .unwrap();
}

async fn from(h: &Http, peer: &str, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(peer.parse().unwrap(), 50_000)));
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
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

async fn linked(h: &Http, telegram_id: i64, remna_user: i64) -> (ClientId, i64) {
    let client = h.client(telegram_id).await;
    h.remna
        .insert_user(sample_user(remna_user, &format!("sn_{remna_user}")));
    let mut conn = h.services().store().conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, status, expire_at, remna_user_id, remna_username) \
         VALUES ($1, 'paid', 'active', $2::timestamptz + interval '20 days', $3, 'sn_' || $3::text) RETURNING id",
    )
    .bind(client.0)
    .bind(start())
    .bind(remna_user)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    (client, id)
}

async fn journal(h: &Http) -> Vec<(String, Value)> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_as("SELECT action, details FROM audit_log WHERE action LIKE 'blocks.%' ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

fn block(address: &str) -> Value {
    json!({ "address": address, "reason": "Перебирает пароли", "hours": 168, "nodes": null })
}

#[tokio::test]
async fn выключенный_модуль_закрывает_все_маршруты() {
    let Some(h) = blocks_http(false).await else {
        return;
    };
    let owner = h.owner().await;
    for path in ["addresses", "nodes", "devices", "devices/of/1"] {
        let (status, body) = h.get(&format!("{BASE}/{path}"), &owner).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}: {body}");
    }
    for (method, path, body) in [
        (Method::POST, "addresses", block(HOME)),
        (Method::POST, "addresses/check", json!({ "address": HOME })),
        (Method::POST, "addresses/1/lift", json!({})),
        (Method::POST, "devices", json!({ "hwid": HWID })),
        (Method::POST, "devices/check", json!({ "hwid": HWID })),
        (Method::PUT, "devices/1", json!({ "action": "unlink" })),
        (Method::POST, "devices/1/remove", json!({})),
        (Method::PUT, "alert", json!({ "on": true })),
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
    assert!(!alerts.to_string().contains("\"blocks\""), "{alerts}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn адрес_блокируется_и_снимается() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let (status, list) = h.get(&format!("{BASE}/addresses"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"], json!([]));
    assert_eq!(
        list["sources"],
        json!({ "history": false, "torrents": false, "covered": 0 })
    );

    let (status, list) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses"),
            &owner,
            block(" 203.0.113.7 "),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["sent"], true);
    let row = &list["items"][0];
    assert_eq!(row["address"], HOME);
    assert_eq!(row["reason"], "Перебирает пароли");
    assert_eq!(row["by"], "owner@example.com");
    assert!(row["nodes"].is_null());
    assert!(row["clients"].is_null(), "без истории число неизвестно");
    assert!(row["until"].is_string());
    for uuid in [nl(), tr()] {
        assert_eq!(h.remna.firewall(uuid).get(HOME), Some(&604_800));
    }
    let (_, nodes) = h.get(&format!("{BASE}/nodes"), &owner).await;
    assert_eq!(nodes["supported"], true);
    assert_eq!(nodes["nodes"][0]["name"], "NL-1");
    assert!(nodes["nodes"][0]["synced_at"].is_string(), "{nodes}");
    assert!(!nodes.to_string().contains("192.0.2"), "{nodes}");

    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses"),
            &owner,
            block(HOME),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "blocks.refused");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("уже заблокирован")
    );

    let path = format!("{BASE}/addresses/{}/lift", row["id"]);
    let (status, list) = h.write(Method::POST, &path, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["sent"], true);
    assert_eq!(list["items"], json!([]));
    assert!(h.remna.firewall(nl()).is_empty());
    let (status, body) = h.write(Method::POST, &path, &owner, json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "blocks.not_blocked");

    let journal = journal(&h).await;
    let actions: Vec<&str> = journal.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actions, ["blocks.address_added", "blocks.address_lifted"]);
    let text = format!("{journal:?}");
    assert!(!text.contains("203.0.113"), "{text}");
    assert!(!text.contains("Перебирает"), "{text}");
    let (_, page) = h.get("/api/admin/audit?limit=10", &owner).await;
    assert!(
        page.to_string()
            .contains("Блокировки: адрес закрыт на нодах")
    );
    assert!(!page.to_string().contains(HOME), "{page}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn блокировка_на_выбранных_нодах_и_без_срока() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let path = format!("{BASE}/addresses");
    let on = |nodes: Value| json!({ "address": HOME, "hours": null, "nodes": nodes });
    for wrong in [json!([]), json!([Uuid::from_u128(9)])] {
        let (status, body) = h.write(Method::POST, &path, &owner, on(wrong)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "blocks.nodes");
    }
    for hours in [0, -1, 8_761] {
        let mut wrong = block(HOME);
        wrong["hours"] = json!(hours);
        let (status, body) = h.write(Method::POST, &path, &owner, wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "blocks.hours");
    }
    let mut wrong = block(HOME);
    wrong["reason"] = json!("я".repeat(301));
    let (_, body) = h.write(Method::POST, &path, &owner, wrong).await;
    assert_eq!(body["error"]["code"], "blocks.reason");
    let (status, list) = h
        .write(Method::POST, &path, &owner, on(json!([tr(), tr()])))
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["nodes"], json!([tr()]));
    assert!(list["items"][0]["until"].is_null());
    assert!(h.remna.firewall(nl()).is_empty());
    assert_eq!(h.remna.firewall(tr()).get(HOME), Some(&0));
    h.db.cleanup().await;
}

#[tokio::test]
async fn недоступные_ноды_получат_блокировку_позже() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    h.remna.fail_on("execute_node_plugin", Fault::Unavailable);
    let (status, list) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses"),
            &owner,
            block(HOME),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["sent"], false);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert!(h.remna.firewall(nl()).is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn история_адресов_считается_только_за_собранные_дни() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    enable(&h, ModuleId::Antishare).await;
    let owner = h.owner().await;
    let (client, subscription) = linked(&h, 5_093_118_804, 45).await;
    let run = |sql: &'static str| {
        let h = &h;
        async move {
            let mut conn = h.services().store().conn().await.unwrap();
            sqlx::query(sql)
                .bind(start())
                .execute(conn.conn())
                .await
                .unwrap();
        }
    };
    let check = |address: &'static str| {
        let (h, owner) = (&h, &owner);
        async move {
            let (status, body) = h
                .write(
                    Method::POST,
                    &format!("{BASE}/addresses/check"),
                    owner,
                    json!({ "address": address }),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        }
    };
    let seen = |covered: i64| json!({ "history": true, "torrents": false, "covered": covered });
    assert_eq!(check(HOME).await["sources"], seen(0), "опроса ещё не было");

    run(
        "INSERT INTO antishare_state (id, since, started_at, finished_at) \
         VALUES (1, $1 - interval '3 days 5 hours', $1, $1)",
    )
    .await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO client_ips (subscription_id, ip, first_seen_at, last_seen_at) \
             VALUES ($1, $2::text::inet, $3, $3)",
        )
        .bind(subscription)
        .bind(HOME)
        .bind(start() - Duration::hours(1))
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let found = check(HOME).await;
    assert_eq!(found["sources"], seen(3));
    assert_eq!(found["clients"], 1);
    assert_eq!(found["people"][0]["client_id"], client.0);
    let empty = check("203.0.113.8").await;
    assert_eq!(empty["clients"], 0);
    assert_eq!(empty["sources"], seen(3));
    let (_, list) = h.get(&format!("{BASE}/addresses"), &owner).await;
    assert_eq!(list["sources"], seen(3));

    run("UPDATE antishare_state SET since = $1 - interval '60 days'").await;
    assert_eq!(check(HOME).await["sources"], seen(14));
    run("UPDATE antishare_state SET problem = 'старая Remnawave', finished_at = $1").await;
    assert_eq!(check(HOME).await["sources"], seen(0), "адреса не приходят");
    run("UPDATE antishare_state SET problem = NULL, finished_at = $1 - interval '25 hours'").await;
    assert_eq!(check(HOME).await["sources"], seen(0), "опрос давно стоит");
    h.db.cleanup().await;
}

#[tokio::test]
async fn нельзя_заблокировать_своё() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    h.remna.set_hosts(vec![
        serde_json::from_value(json!({
            "uuid": Uuid::from_u128(5), "remark": "Нидерланды", "address": "198.51.100.50"
        }))
        .unwrap(),
    ]);
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.settings()
            .set_as(
                sn_domain::settings::keys::PUBLIC_URL,
                &"https://198.51.100.60",
                None,
            )
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO admin_login_addresses (admin_id, address, last_login_at) \
             SELECT id, '198.51.100.70', $1 FROM admins LIMIT 1",
        )
        .bind(start() - Duration::days(3))
        .execute(conn.conn())
        .await
        .unwrap();
    }
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
    let mut config = sn_modules::ModuleConfig::default();
    config
        .0
        .insert("protected".into(), json!("198.51.100.80/29"));
    h.services()
        .modules()
        .set_config(h.services().store(), ModuleId::Blocks, config, None)
        .await
        .unwrap();
    let me = "198.51.100.90";
    for (address, words) in [
        ("192.0.2.1", "вашей ноды «NL-1»"),
        ("198.51.100.50", "хост «Нидерланды»"),
        ("198.51.100.60", "вашей панели"),
        ("198.51.100.70", "входил администратор"),
        ("198.51.100.85", "Не блокировать"),
        (me, "ваш адрес"),
        ("10.0.0.5", "частной или служебной сети"),
        ("127.0.0.1", "частной или служебной сети"),
        ("203.0.113.0/24", "Ingress Filter"),
        ("0.0.0.0/0", "Ingress Filter"),
        ("не адрес", "один IP-адрес"),
    ] {
        let body = json!({ "address": address });
        let (status, checked) =
            from(&h, me, &format!("{BASE}/addresses/check"), &owner, body).await;
        assert_eq!(status, StatusCode::OK, "{address}: {checked}");
        let said = checked["refusal"].as_str().unwrap_or_default();
        assert!(said.contains(words), "{address}: {checked}");
        let (status, body) =
            from(&h, me, &format!("{BASE}/addresses"), &owner, block(address)).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{address}: {body}"
        );
        assert_eq!(body["error"]["code"], "blocks.refused", "{address}");
    }
    let (status, checked) = from(
        &h,
        me,
        &format!("{BASE}/addresses/check"),
        &owner,
        json!({ "address": HOME }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert!(checked["refusal"].is_null(), "{checked}");
    assert_eq!(checked["address"], HOME);
    h.remna.fail_on("hosts", Fault::Unavailable);
    let (status, body) = from(&h, me, &format!("{BASE}/addresses"), &owner, block(HOME)).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "не зная своих адресов, панель не блокирует: {body}"
    );
    assert_eq!(body["error"]["message"], "Remnawave сейчас не отвечает");
    let (_, list) = h.get(&format!("{BASE}/addresses"), &owner).await;
    assert_eq!(list["items"], json!([]));
    assert!(h.remna.firewall(nl()).is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn старая_remnawave_объясняется_словами() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    h.remna.without_plugins();
    let (status, nodes) = h.get(&format!("{BASE}/nodes"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{nodes}");
    assert_eq!(nodes, json!({ "supported": false, "nodes": [] }));
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses"),
            &owner,
            block(HOME),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "blocks.unsupported");
    assert!(body["error"]["message"].as_str().unwrap().contains("2.7.0"));
    let (status, list) = h.get(&format!("{BASE}/addresses"), &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"], json!([]), "в списке ничего не осталось");
    let (status, devices) = h.get(&format!("{BASE}/devices"), &owner).await;
    assert_eq!(status, StatusCode::OK, "устройства работают: {devices}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn раздел_закрыт_правами() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let reader = h.admin("reader@example.test", AdminRole::ReadOnly).await;
    let support = h.admin("support@example.test", AdminRole::Support).await;
    let clients_only = key(&h, &owner, json!(["clients_read", "clients_write"])).await;
    let modules_only = key(&h, &owner, json!(["modules"])).await;
    let views = ["addresses", "nodes", "devices", "devices/of/1"];
    let changes = [
        (Method::POST, "addresses", block(HOME)),
        (Method::POST, "addresses/check", json!({ "address": HOME })),
        (Method::POST, "addresses/1/lift", json!({})),
        (Method::POST, "devices", json!({ "hwid": HWID })),
        (Method::POST, "devices/check", json!({ "hwid": HWID })),
        (Method::PUT, "devices/1", json!({ "action": "unlink" })),
        (Method::POST, "devices/1/remove", json!({})),
        (Method::PUT, "alert", json!({ "on": true })),
    ];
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
        for (method, path, body) in changes.clone() {
            let (status, body) = h
                .write(method, &format!("{BASE}/{path}"), token, body)
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
    }
    let viewer = key(&h, &owner, json!(["clients_read", "modules"])).await;
    let (status, body) = h.get(&format!("{BASE}/devices"), &viewer).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (method, path, body) in changes.clone() {
        let (status, body) = h
            .write(method, &format!("{BASE}/{path}"), &viewer, body)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "ключ → {path}: {body}");
    }
    let (status, _, _) = h
        .send(Method::GET, &format!("{BASE}/devices"), None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let admin = h.admin("admin@example.test", AdminRole::Admin).await;
    let (status, body) = h.get(&format!("{BASE}/addresses"), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(h.remna.firewall(nl()).is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключу_api_адреса_не_отдаются() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let token = key(
        &h,
        &owner,
        json!(["clients_read", "clients_write", "modules"]),
    )
    .await;
    let (status, list) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses"),
            &owner,
            block(HOME),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let id = list["items"][0]["id"].clone();
    for path in ["addresses", "nodes"] {
        let (status, body) = h.get(&format!("{BASE}/{path}"), &token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert_eq!(body["error"]["code"], "blocks.admins_only");
    }
    for (path, body) in [
        ("addresses".to_string(), block("203.0.113.8")),
        (
            "addresses/check".into(),
            json!({ "address": "203.0.113.8" }),
        ),
        (format!("addresses/{id}/lift"), json!({})),
    ] {
        let (status, body) = h
            .write(Method::POST, &format!("{BASE}/{path}"), &token, body)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert!(!body.to_string().contains("203.0.113"), "{body}");
    }
    assert_eq!(h.remna.firewall(nl()).len(), 1);
    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/devices"),
            &token,
            json!({ "hwid": HWID }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn устройство_на_бесплатном_доступе_числится_за_клиентом() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let (paying, _) = linked(&h, 5_093_118_811, 42).await;
    let resting = h.client(5_093_118_812).await;
    for user in [42, 43, 44, 900] {
        h.remna
            .add_device(sample_device(RemnaUserId(user), HWID, start()));
    }
    {
        let mut conn = h.services().store().conn().await.unwrap();
        for (client, user) in [(paying, 43_i64), (resting, 44)] {
            sqlx::query(
                "INSERT INTO app_free_access (client_id, entered_at, seen_at, status, remna_user_id, \
                     squad, traffic_limit_bytes, period_started_at, refresh_at) \
                 VALUES ($1, $2, $2, 'active', $3, gen_random_uuid(), 1, $2, $2 + interval '30 days')",
            )
            .bind(client.0)
            .bind(start())
            .bind(user)
            .execute(conn.conn())
            .await
            .unwrap();
        }
    }
    let (status, found) = h
        .write(
            Method::POST,
            &format!("{BASE}/devices/check"),
            &owner,
            json!({ "hwid": HWID }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let owners: Vec<i64> = found["owners"]
        .as_array()
        .unwrap()
        .iter()
        .map(|owner| owner["client_id"].as_i64().unwrap())
        .collect();
    assert_eq!(owners, [paying.0, resting.0]);
    assert_eq!(found["strangers"], 1, "чужой только 900-й: {found}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn устройство_добавляется_и_по_умолчанию_только_отмечается() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let (client, _) = linked(&h, 5_093_118_801, 42).await;
    h.remna
        .add_device(sample_device(RemnaUserId(42), HWID, start()));
    h.remna
        .add_device(sample_device(RemnaUserId(900), HWID, start()));
    let (status, known) = h
        .get(&format!("{BASE}/devices/of/{}", client.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{known}");
    assert_eq!(known[0]["hwid"], HWID);
    assert_eq!(known[0]["title"], "iPhone 15 Pro · iOS 18.1");

    let check = format!("{BASE}/devices/check");
    let (status, found) = h
        .write(Method::POST, &check, &owner, json!({ "hwid": HWID }))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["owners"][0]["client_id"], client.0);
    assert_eq!(found["owners"].as_array().unwrap().len(), 1);
    assert_eq!(found["strangers"], 1);
    assert_eq!(found["listed"], false);

    let path = format!("{BASE}/devices");
    for wrong in ["", "два слова", &"a".repeat(257)] {
        let (status, body) = h
            .write(Method::POST, &path, &owner, json!({ "hwid": wrong }))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "blocks.hwid");
    }
    let (status, body) = h
        .write(
            Method::POST,
            &path,
            &owner,
            json!({ "hwid": HWID, "action": "удалить" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "blocks.action");

    let (status, list) = h
        .write(
            Method::POST,
            &path,
            &owner,
            json!({ "hwid": format!(" {HWID} "), "reason": "Общий аккаунт" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let row = &list["items"][0];
    assert_eq!(row["action"], "notify");
    assert_eq!(row["title"], "iPhone 15 Pro · iOS 18.1");
    assert_eq!(row["holders"][0]["client_id"], client.0);
    assert_eq!(row["holders"][0]["present"], true);
    assert_eq!(row["holders"][0]["state"], "done");
    assert_eq!(list["alert"], json!({ "on": false, "ready": false }));
    let user = h.remna.user(RemnaUserId(42)).unwrap();
    assert_eq!(user.status, UserStatus::Active);
    assert_eq!(h.remna.devices(RemnaUserId(42)).len(), 1);
    assert!(h.remna.calls_of("delete_user_device").is_empty());
    let (status, body) = h
        .write(Method::POST, &path, &owner, json!({ "hwid": HWID }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "blocks.listed");

    let one = format!("{path}/{}", row["id"]);
    let (status, list) = h
        .write(Method::PUT, &one, &owner, json!({ "action": "unlink" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["action"], "unlink");
    assert_eq!(list["items"][0]["holders"][0]["present"], false);
    assert!(h.remna.devices(RemnaUserId(42)).is_empty());
    assert_eq!(
        h.remna.devices(RemnaUserId(900)).len(),
        1,
        "чужого пользователя панель не трогает"
    );
    let (status, _) = h
        .write(Method::PUT, &one, &owner, json!({ "action": "unlink" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, list) = h
        .write(Method::POST, &format!("{one}/remove"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"], json!([]));
    let (status, body) = h
        .write(Method::POST, &format!("{one}/remove"), &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let journal = journal(&h).await;
    let actions: Vec<&str> = journal.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(
        actions,
        [
            "blocks.device_added",
            "blocks.device_changed",
            "blocks.device_removed"
        ]
    );
    assert_eq!(journal[0].1["hwid"], SHORT);
    assert_eq!(journal[0].1["action"], "только сообщить");
    assert_eq!(journal[1].1["to"]["action"], "отвязать устройство");
    h.db.cleanup().await;
}

#[tokio::test]
async fn уведомление_включает_тот_у_кого_есть_право_на_настройки() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    let owner = h.owner().await;
    let path = format!("{BASE}/alert");
    let no_settings = key(
        &h,
        &owner,
        json!(["clients_read", "clients_write", "modules"]),
    )
    .await;
    let (status, body) = h
        .write(Method::PUT, &path, &no_settings, json!({ "on": true }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h
        .write(Method::PUT, &path, &owner, json!({ "on": true }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["on"], true);
    let (_, list) = h.get(&format!("{BASE}/devices"), &owner).await;
    assert_eq!(list["alert"]["on"], true);
    let (_, alerts) = h.get("/api/admin/alerts", &owner).await;
    assert!(alerts.to_string().contains("\"blocks\""), "{alerts}");
    assert_eq!(journal(&h).await.last().unwrap().0, "blocks.alert");
    h.db.cleanup().await;
}

#[tokio::test]
async fn торренты_и_ручные_блокировки_не_мешают_друг_другу() {
    let Some(h) = blocks_http(true).await else {
        return;
    };
    enable(&h, ModuleId::Torrents).await;
    let owner = h.owner().await;
    let (client, subscription) = linked(&h, 5_093_118_802, 43).await;
    let report = |address: &'static str, minutes: i64| {
        let h = &h;
        async move {
            let mut conn = h.services().store().conn().await.unwrap();
            sqlx::query(
                "INSERT INTO torrent_reports (client_id, subscription_id, remna_user_id, node_uuid, \
                     node_name, address, blocked, blocked_until, happened_at) \
                 VALUES ($1, $2, 43, $3, 'NL-1', $4, true, $5, $6)",
            )
            .bind(client.0)
            .bind(subscription)
            .bind(nl())
            .bind(address)
            .bind(start() + Duration::hours(1))
            .bind(start() - Duration::minutes(minutes))
            .execute(conn.conn())
            .await
            .unwrap();
        }
    };
    report(HOME, 5).await;
    let (status, checked) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses/check"),
            &owner,
            json!({ "address": HOME }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert_eq!(
        checked["sources"],
        json!({ "history": false, "torrents": true, "covered": 0 })
    );
    assert_eq!(checked["clients"], 1);
    assert_eq!(checked["people"][0]["client_id"], client.0);
    let (status, list) = h
        .write(
            Method::POST,
            &format!("{BASE}/addresses"),
            &owner,
            block(HOME),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["clients"], 1);

    let unblock = format!("/api/admin/m/torrents/clients/{}/unblock", client.0);
    let (status, body) = h.write(Method::POST, &unblock, &owner, json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "torrents.blocked_by_hand");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Блокировки")
    );
    report("203.0.113.8", 3).await;
    let (status, body) = h.write(Method::POST, &unblock, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["unblocked"], 1);
    assert_eq!(h.remna.firewall(nl()).get(HOME), Some(&604_800));

    let path = format!("{BASE}/addresses/{}/lift", list["items"][0]["id"]);
    let (status, _) = h.write(Method::POST, &path, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = h.write(Method::POST, &unblock, &owner, json!({})).await;
    assert_eq!(
        body["error"]["code"], "torrents.not_blocked",
        "ручное снятие открывает адрес и для торрентов"
    );
    h.db.cleanup().await;
}
