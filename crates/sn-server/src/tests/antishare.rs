use super::*;
use sn_domain::access::Permission;

const BASE: &str = "/api/admin/m/antishare";
const ADDRESS: &str = "192.0.2.10";

async fn seeded(h: &Http) -> (ClientId, i64) {
    let client = h.client(5_093_118_700).await;
    let mut conn = h.services().store().conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, status, expire_at, remna_user_id, hwid_limit) \
         VALUES ($1, 'paid', 'active', now() + interval '90 days', 77, 1) RETURNING id",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    for sql in [
        "INSERT INTO antishare_cases (subscription_id, score, reasons, first_at, last_at, times) \
         VALUES ($1, 65, '[{\"kind\":\"networks\",\"points\":65,\"text\":\"3 сети одновременно, а устройство в тарифе одно\",\"details\":{}}]', $2, $2, 1)",
        "INSERT INTO client_ips (subscription_id, ip, first_seen_at, last_seen_at) \
         VALUES ($1, '192.0.2.10', $2, $2)",
        "INSERT INTO antishare_seen (subscription_id, ip, started_at, ended_at) \
         VALUES ($1, '192.0.2.10', $2, $2)",
    ] {
        sqlx::query(sql)
            .bind(id)
            .bind(start())
            .execute(conn.conn())
            .await
            .unwrap();
    }
    (client, id)
}

fn reads(client: ClientId, id: i64) -> Vec<String> {
    vec![
        format!("{BASE}/summary"),
        format!("{BASE}/preview"),
        format!("{BASE}/cases"),
        format!("{BASE}/cases?state=done"),
        format!("{BASE}/cases/{id}"),
        format!("{BASE}/clients/{}", client.0),
        format!("{BASE}/skips"),
        format!("{BASE}/measures"),
        format!("{BASE}/geography"),
        format!("{BASE}/geography?period=all"),
    ]
}

fn measures() -> Value {
    json!({
        "score": 80, "warn": true, "drop": false, "suspend": false, "hours": 24,
        "pause_hours": 24, "spare_paying": true, "hourly": 20, "confirmed": true,
    })
}

fn writes(client: ClientId, id: i64) -> Vec<(Method, String, Value)> {
    vec![
        (
            Method::POST,
            format!("{BASE}/cases/{id}/warn"),
            json!({ "text": "Проверьте доступ" }),
        ),
        (Method::POST, format!("{BASE}/cases/{id}/drop"), json!({})),
        (
            Method::POST,
            format!("{BASE}/cases/{id}/dismiss"),
            json!({ "days": 7 }),
        ),
        (Method::POST, format!("{BASE}/cases/{id}/reopen"), json!({})),
        (
            Method::POST,
            format!("{BASE}/skips"),
            json!({ "client_id": client.0 }),
        ),
        (
            Method::DELETE,
            format!("{BASE}/skips/{}", client.0),
            json!({}),
        ),
        (Method::PUT, format!("{BASE}/measures"), measures()),
        (Method::POST, format!("{BASE}/measures/resume"), json!({})),
        (Method::POST, format!("{BASE}/measures/1/lift"), json!({})),
    ]
}

async fn with_rights(h: &Http, email: &str, role: AdminRole, rights: &[Permission]) -> String {
    let token = h.admin(email, role).await;
    let mut conn = h.services().store().conn().await.unwrap();
    let admin = conn.admins().by_email(email).await.unwrap().unwrap();
    conn.admins()
        .set_role(admin.id, role, rights)
        .await
        .unwrap();
    token
}

#[tokio::test]
async fn анти_шаринг_открыт_только_с_правами_на_клиентов_и_модули() {
    let Some(h) = admin_access::access_http().await else {
        return;
    };
    let owner = h.owner().await;
    let (client, id) = seeded(&h).await;
    for path in reads(client, id) {
        let (status, body) = h.get(&path, &owner).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
    }
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/antishare",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for path in reads(client, id) {
        let (status, body) = h.get(&path, &owner).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
    let (_, details) = h.get(&format!("{BASE}/cases/{id}?hours=336"), &owner).await;
    assert_eq!(details["client"]["telegram_username"], "morozov_a");

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let richer = with_rights(
        &h,
        "richer@example.com",
        AdminRole::Support,
        &[Permission::Money, Permission::Infrastructure],
    )
    .await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let stranger = with_rights(
        &h,
        "clients@example.com",
        AdminRole::Custom,
        &[Permission::ClientsRead, Permission::ClientsWrite],
    )
    .await;
    let modules = with_rights(
        &h,
        "modules@example.com",
        AdminRole::Custom,
        &[Permission::Modules, Permission::ClientsWrite],
    )
    .await;
    let watcher = with_rights(
        &h,
        "watcher@example.com",
        AdminRole::Custom,
        &[Permission::ClientsRead, Permission::Modules],
    )
    .await;
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({
                "name": "Интеграция",
                "permissions": ["modules", "clients_read", "clients_write"],
                "expires_in_days": 30,
                "password": PASSWORD,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();

    let preview = format!("{BASE}/measures/preview");
    for (who, token) in [
        ("поддержка", &support),
        ("поддержка с деньгами", &richer),
        ("наблюдатель", &viewer),
        ("только клиенты", &stranger),
        ("без просмотра клиентов", &modules),
        ("ключ API", &key),
    ] {
        for path in reads(client, id) {
            let (status, body) = h.get(&path, token).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
            assert!(!body.to_string().contains(ADDRESS));
        }
        for (method, path, body) in writes(client, id) {
            let (status, body) = h.write(method, &path, token, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {path}: {body}");
        }
        let (status, body) = h.write(Method::POST, &preview, token, measures()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who} → {preview}: {body}");
    }
    for path in reads(client, id) {
        let (status, body) = h.get(&path, &watcher).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
    let (status, body) = h.write(Method::POST, &preview, &watcher, measures()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (method, path, body) in writes(client, id) {
        let (status, body) = h.write(method, &path, &watcher, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }

    let (status, body) = h
        .write(
            Method::POST,
            &format!("{BASE}/cases/{id}/dismiss"),
            &owner,
            json!({ "days": 7 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for token in [&support, &viewer, &key] {
        let card = format!("/api/admin/clients/{}", client.0);
        for path in [card.clone(), format!("{card}/history?limit=50")] {
            let (status, body) = h.get(&path, token).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            let text = body.to_string();
            assert!(!text.contains(ADDRESS), "{path}");
            assert!(!text.contains("antishare"), "{path}: {text}");
        }
    }
    let (status, journal) = h.get("/api/admin/audit?limit=50", &owner).await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    let text = journal.to_string();
    assert!(text.contains("antishare.dismissed"), "{text}");
    assert!(!text.contains(ADDRESS));
    h.db.cleanup().await;
}
