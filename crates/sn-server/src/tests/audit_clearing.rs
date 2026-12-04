use super::*;

async fn grant_journal(h: &Http, owner: &str, email: &str) {
    let (status, list) = h.get("/api/admin/admins", owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let id = list
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["email"] == email)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/audit-log"),
            owner,
            json!({ "on": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
}

async fn journal_size(h: &Http) -> i64 {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn очистить_журнал_и_сменить_срок_может_только_владелец() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    h.admin("anna@example.com", AdminRole::Admin).await;
    let help = h.admin("help@example.com", AdminRole::Support).await;
    grant_journal(&h, &owner, "anna@example.com").await;
    let anna = h.login("anna@example.com").await;
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Интеграция", "permissions": ["clients_read"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();

    let (status, view) = h.get("/api/admin/audit/retention", &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(
        view,
        json!({ "days": null, "choices": [30, 90, 180, 365], "can_manage": true, "totp_required": false })
    );
    let (status, view) = h.get("/api/admin/audit/retention", &anna).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["can_manage"], false);
    assert_eq!(
        h.get("/api/admin/audit/retention", &help).await.0,
        StatusCode::FORBIDDEN
    );

    let before = journal_size(&h).await;
    let confirm = json!({ "password": PASSWORD });
    for token in [&anna, &help, &key] {
        let (status, body) = h
            .write(
                Method::POST,
                "/api/admin/audit/clear/preview",
                token,
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, body) = h
            .write(
                Method::POST,
                "/api/admin/audit/clear",
                token,
                json!({ "confirm": confirm }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, body) = h
            .write(
                Method::PUT,
                "/api/admin/audit/retention",
                token,
                json!({ "days": 90, "confirm": confirm }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, body) = h
        .write(Method::POST, "/api/admin/audit/clear", &owner, json!({}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/audit/clear",
            &owner,
            json!({ "confirm": { "password": "не тот пароль" } }),
        )
        .await;
    assert_eq!(
        body["error"]["code"], "auth.wrong_password",
        "{status} {body}"
    );
    assert_eq!(journal_size(&h).await, before);

    let (status, preview) = h
        .write(
            Method::POST,
            "/api/admin/audit/clear/preview",
            &owner,
            json!({ "older_than_days": 30 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["removed"], 0);
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/audit/clear",
            &owner,
            json!({ "older_than_days": 30, "confirm": confirm }),
        )
        .await;
    assert_eq!(
        body["error"]["code"], "audit.nothing_to_clear",
        "{status} {body}"
    );

    let (status, preview) = h
        .write(
            Method::POST,
            "/api/admin/audit/clear/preview",
            &owner,
            json!({ "areas": ["admins"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(preview["removed"].as_i64().unwrap() >= 1, "{preview}");
    let admins = preview["areas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "admins")
        .unwrap()
        .clone();
    assert_eq!(admins["title"], "Администраторы и вход");
    let (status, done) = h
        .write(
            Method::POST,
            "/api/admin/audit/clear",
            &owner,
            json!({ "areas": ["admins"], "confirm": confirm }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["removed"], preview["removed"]);
    let (status, page) = h.get("/api/admin/audit?action=audit.cleared", &anna).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(item["title"], "Журнал действий очищен");
    assert_eq!(item["actor"]["email"], "owner@example.com");
    assert_eq!(item["target"]["link"], "/admin/audit");
    let (status, page) = h
        .get("/api/admin/audit?action=admin.permission_changed", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"], json!([]));

    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/audit/retention",
            &owner,
            json!({ "days": 45, "confirm": confirm }),
        )
        .await;
    assert_eq!(
        body["error"]["code"], "audit.retention_days",
        "{status} {body}"
    );
    let (status, view) = h
        .write(
            Method::PUT,
            "/api/admin/audit/retention",
            &owner,
            json!({ "days": 365, "confirm": confirm }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["days"], 365);
    assert_eq!(
        h.get("/api/admin/audit/retention", &anna).await.1["days"],
        365
    );
    h.db.cleanup().await;
}
