use super::*;

async fn raw(h: &Http, path: &str, token: &str) -> (StatusCode, HeaderMap, String) {
    let request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn person(h: &Http, telegram_id: i64, username: &str, first_name: &str) -> ClientId {
    h.services()
        .clients()
        .ensure_telegram(
            &TelegramProfile {
                id: telegram_id,
                username: Some(username.into()),
                first_name: Some(first_name.into()),
                last_name: None,
                language_code: Some("ru".into()),
                is_premium: false,
            },
            RegistrationSource::Bot,
            None,
        )
        .await
        .unwrap()
        .0
        .id
}

async fn exports(h: &Http) -> Vec<(Option<i64>, Value)> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT actor_id, details FROM audit_log WHERE action = 'client.export' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn admin_id(h: &Http, token: &str) -> i64 {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["admin"]["admin_id"].as_i64().unwrap()
}

fn lines(body: &str) -> Vec<&str> {
    body.trim_start_matches('\u{feff}')
        .split("\r\n")
        .filter(|line| !line.is_empty())
        .collect()
}

#[tokio::test]
async fn выгрузка_без_права_запрещена_а_с_правом_пишется_в_журнал() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let admin = h.admin("admin@example.com", AdminRole::Admin).await;
    let admin_no = admin_id(&h, &admin).await;
    person(&h, 7001, "morozov_a", "Алексей").await;
    person(&h, 7002, "ryzhov_p", "Павел").await;
    person(&h, 7003, "pavlov_a", "Артём").await;

    let (status, list) = h.get("/api/admin/clients?limit=50", &admin).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().unwrap().len(), 3);
    let (status, _, body) = raw(&h, "/api/admin/clients/export", &admin).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(exports(&h).await.is_empty());

    let (status, headers, body) = raw(&h, "/api/admin/clients/export?format=csv", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers[header::CONTENT_TYPE], "text/csv; charset=utf-8");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"clients-2026-11-16.csv\""
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(body.starts_with('\u{feff}'));
    let rows = lines(&body);
    assert_eq!(rows.len(), 4, "{body}");
    assert!(rows[0].starts_with("Номер;Имя;Telegram ID;Telegram;Почта;Статус;Тариф"));
    assert!(rows[0].contains("Баланс;Оплачено всего"), "{}", rows[0]);
    assert!(body.contains(";7003;pavlov_a;"), "{body}");
    assert!(body.contains("Нет подписки"), "{body}");
    let owner_no = admin_id(&h, &owner).await;
    let journal = exports(&h).await;
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].0, Some(owner_no));
    assert_eq!(journal[0].1["format"], "csv");
    assert_eq!(journal[0].1["count"], 3);

    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{admin_no}/clients-export"),
            &admin,
            json!({ "on": true }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{view}");
    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{admin_no}/clients-export"),
            &owner,
            json!({ "on": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["clients_export"], true);
    assert_eq!(view["backups"], false);

    let (status, _, body) = raw(&h, "/api/admin/clients/export?format=json&q=ryzhov", &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows[0]["telegram_username"], "ryzhov_p");
    assert_eq!(rows[0]["status"], "no_subscription");
    assert!(rows[0].get("subscription_url").is_none());
    let journal = exports(&h).await;
    assert_eq!(journal.len(), 2);
    assert_eq!(journal[1].0, Some(admin_no));
    assert_eq!(journal[1].1["format"], "json");
    assert_eq!(journal[1].1["count"], 1);
    assert_eq!(journal[1].1["query"], "q=ryzhov");

    let (status, journal) = h.get("/api/admin/audit?action=client.export", &owner).await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    assert!(
        journal.to_string().contains("Выгружен список клиентов"),
        "{journal}"
    );

    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{admin_no}/clients-export"),
            &owner,
            json!({ "on": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["clients_export"], false);
    let (status, _, _) = raw(&h, "/api/admin/clients/export", &admin).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(exports(&h).await.len(), 2);
}

#[tokio::test]
async fn выгрузка_показывает_суммы_только_с_правами_и_гасит_формулы() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    person(
        &h,
        7101,
        "plain_user",
        "=HYPERLINK(\"https://example.com\")",
    )
    .await;
    person(&h, 7102, "second_user", "Мария").await;
    let token = h.admin("export@example.com", AdminRole::Custom).await;
    let id = admin_id(&h, &token).await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["clients_export"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["clients_export"], true);
    let (status, _, body) = raw(&h, "/api/admin/clients/export", &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["clients_read", "clients_export"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, _, body) = raw(&h, "/api/admin/clients/export?format=csv", &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = lines(&body);
    assert_eq!(rows.len(), 3, "{body}");
    assert!(!rows[0].contains("Баланс"), "{}", rows[0]);
    assert!(!rows[0].contains("Оплачено"), "{}", rows[0]);
    assert!(
        body.contains("\"'=HYPERLINK(\"\"https://example.com\"\")\""),
        "{body}"
    );
    let (status, _, body) = raw(&h, "/api/admin/clients/export?format=json", &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows: Value = serde_json::from_str(&body).unwrap();
    assert!(rows[0].get("balance").is_none(), "{rows}");
    assert!(rows[0].get("paid_total").is_none(), "{rows}");

    let (status, _, body) = raw(&h, "/api/admin/clients/export?paid=yes", &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = raw(&h, "/api/admin/clients/export?sort=balance_desc", &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = raw(&h, "/api/admin/clients/export?format=xlsx", &token).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, _, body) = raw(&h, "/api/admin/clients/export?format=json", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rows[0]["balance"]["minor"], 0, "{rows}");
    assert_eq!(rows[0]["paid_total"]["minor"], 0, "{rows}");
}

#[tokio::test]
async fn ключу_api_и_модулю_выгрузку_не_дают() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    person(&h, 7201, "key_user", "Ключ").await;
    let key = |permissions: Value| json!({ "name": "Выгрузка", "permissions": permissions, "expires_in_days": 30, "password": PASSWORD });
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            key(json!(["clients_read", "clients_export"])),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.to_string()
            .contains("Ключу нельзя дать выгрузку клиентов"),
        "{body}"
    );
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            key(json!(["clients_read"])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let token = created["token"].as_str().unwrap().to_string();
    let (status, _, body) = raw(&h, "/api/admin/clients/export", &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(
            "UPDATE api_keys SET permissions = '{clients_read,clients_export}' WHERE id = $1",
        )
        .bind(created["key"]["id"].as_i64().unwrap())
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let (status, _, body) = raw(&h, "/api/admin/clients/export", &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, list) = h.get("/api/admin/clients?limit=50", &token).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let (status, _, body) = raw(&h, "/api/admin/clients/export", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(exports(&h).await.len(), 1);

    let manifest = |permission: &str| {
        sn_services::ext_modules::manifest::parse(
            &json!({
                "format": 1,
                "id": "watcher",
                "name": "Наблюдатель",
                "version": "1.0.0",
                "author": "Студия Пример",
                "webhook": "https://watcher.example.com/events",
                "events": ["client_registered"],
                "permissions": ["clients_read", permission],
            })
            .to_string(),
        )
    };
    assert!(manifest("clients_write").is_ok());
    let refused = manifest("clients_export").unwrap_err();
    assert!(
        refused.iter().any(|p| p.path == "permissions[1]"
            && p.message.contains("«Клиенты: выгрузка» модулю дать нельзя")),
        "{refused:?}"
    );
    let unknown = manifest("superuser").unwrap_err();
    let offered: Vec<&str> = unknown
        .iter()
        .find(|p| p.path == "permissions[1]")
        .and_then(|p| p.message.split_once("Есть: "))
        .map(|(_, list)| list.split(", ").collect())
        .unwrap();
    assert!(offered.contains(&"clients_write"), "{offered:?}");
    assert!(!offered.contains(&"clients_export"), "{offered:?}");
}
