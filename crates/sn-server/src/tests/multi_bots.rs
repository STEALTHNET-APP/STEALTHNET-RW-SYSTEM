use super::*;

const EXTRA: &str = "777001:EXTRA-secret-token-abcdefgh";

#[tokio::test]
async fn дополнительные_боты_через_http_только_с_правом_и_без_токена_в_ответах() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let admin = h.admin("admin@example.com", AdminRole::Admin).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    for token in [&admin, &support] {
        let (status, _) = h.get("/api/admin/multi-bots", token).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = h
            .write(
                Method::POST,
                "/api/admin/multi-bots",
                token,
                json!({ "name": "Резерв", "token": EXTRA }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/multi-bots",
            &owner,
            json!({ "name": "Резерв", "token": EXTRA }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["bot_id"], 777_001);
    assert_eq!(created["enabled"], true);
    assert!(created.get("token").is_none());
    assert!(!created.to_string().contains("EXTRA-secret"), "{created}");
    let (status, repeated) = h
        .write(
            Method::POST,
            "/api/admin/multi-bots",
            &owner,
            json!({ "name": "Снова", "token": EXTRA }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{repeated}");
    assert_eq!(repeated["error"]["code"], "multi_bots.exists");
    assert!(!repeated.to_string().contains("EXTRA-secret"));

    let (status, list) = h.get("/api/admin/multi-bots", &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["bots"].as_array().unwrap().len(), 1);
    assert_eq!(list["bots"][0]["name"], "Резерв");
    assert!(!list.to_string().contains("EXTRA-secret"), "{list}");

    let (_, admins) = h.get("/api/admin/admins", &owner).await;
    let id = admins
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["email"] == "admin@example.com")
        .and_then(|item| item["id"].as_i64())
        .unwrap();
    assert_eq!(
        admins
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == id)
            .unwrap()["bot_management"],
        false
    );
    let (status, granted) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/bot-management"),
            &owner,
            json!({ "on": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    assert_eq!(granted["bot_management"], true);

    let (status, off) = h
        .write(
            Method::PATCH,
            "/api/admin/multi-bots/777001",
            &admin,
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["enabled"], false);
    assert_eq!(off["status"]["state"], "off");
    let (status, _, gone) = h
        .send(
            Method::DELETE,
            "/api/admin/multi-bots/777001",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{gone}");
    let (status, list) = h.get("/api/admin/multi-bots", &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list["bots"].as_array().unwrap().is_empty());

    let mut conn = h.services().store().conn().await.unwrap();
    let journal: Vec<(String, Option<i64>, Option<i64>, String)> = sqlx::query_as(
        "SELECT action, actor_id, entity_id, details::text FROM audit_log \
         WHERE action LIKE 'multi_bot.%' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    let actions: Vec<&str> = journal.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(
        actions,
        [
            "multi_bot.created",
            "multi_bot.disabled",
            "multi_bot.deleted"
        ]
    );
    assert!(journal.iter().all(|row| row.2 == Some(777_001)));
    assert_eq!(journal[1].1, Some(id));
    assert!(journal.iter().all(|row| !row.3.contains("EXTRA-secret")));
    drop(conn);
    h.db.cleanup().await;
}
