use super::*;

const LIST: &str = "/api/admin/alert-channels";
const DISCORD: &str = "https://discord.com/api/webhooks/1234567890/SecretToken-abc9f3k";

#[tokio::test]
async fn выключенный_модуль_каналов_закрывает_все_адреса() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    for (method, path) in [
        (Method::GET, LIST.to_string()),
        (Method::POST, LIST.to_string()),
        (Method::PUT, format!("{LIST}/1")),
        (Method::POST, format!("{LIST}/1/test")),
        (Method::POST, format!("{LIST}/1/disable")),
        (Method::DELETE, format!("{LIST}/1")),
    ] {
        let (status, _, body) = h
            .send(method.clone(), &path, Some(&owner), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}");
    }
    let (status, body) = h.get("/api/admin/alerts", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn адрес_discord_хранится_секретом_и_показывается_маской() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/alert_channels",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = h.get(LIST, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, list) = h.get(LIST, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["channels"], json!([]));
    assert_eq!(list["group"]["linked"], false);
    assert_eq!(list["rules"]["channels_max"], 10);
    let nodes = list["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "nodes")
        .unwrap();
    assert_eq!(nodes["critical"], true);
    assert_eq!(nodes["group"], "Инфраструктура");
    for (input, needle) in [
        (
            json!({ "type": "discord", "name": "Дежурные", "url": "https://discord.com.evil.test/api/webhooks/1/x", "kinds": ["nodes"] }),
            "не адрес вебхука Discord",
        ),
        (
            json!({ "type": "discord", "name": "Дежурные", "url": DISCORD, "kinds": [] }),
            "хотя бы одно",
        ),
        (
            json!({ "type": "discord", "name": "Дежурные", "url": DISCORD, "kinds": ["nope"] }),
            "Неизвестный вид",
        ),
        (
            json!({ "type": "discord", "name": "Дежурные", "url": DISCORD, "kinds": ["nodes"], "quiet": { "from": 8, "to": 8 } }),
            "совпадают",
        ),
        (
            json!({ "type": "email", "name": "Финансы", "email": "not-an-email", "kinds": ["sales"] }),
            "почты",
        ),
        (
            json!({ "type": "webhook", "name": "CRM", "endpoint_id": 1, "kinds": ["sales"] }),
            "«Вебхуки»",
        ),
    ] {
        let (status, body) = h.write(Method::POST, LIST, &owner, input.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{input}: {body}");
        assert!(
            body["error"]["message"].as_str().unwrap().contains(needle),
            "{input}: {body}"
        );
    }
    let (status, created) = h
        .write(
            Method::POST,
            LIST,
            &owner,
            json!({ "type": "discord", "name": "  Дежурные  ", "url": DISCORD, "kinds": ["security", "nodes"], "quiet": { "from": 23, "to": 8 } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["id"].as_i64().unwrap();
    assert_eq!(created["name"], "Дежурные");
    assert_eq!(created["type"], "discord");
    assert_eq!(created["target"], "discord.com/api/webhooks/…9f3k");
    assert_eq!(created["kinds"], json!(["nodes", "security"]));
    assert_eq!(created["quiet"], json!({ "from": 23, "to": 8 }));
    assert_eq!(created["active"], true);
    let (status, list) = h.get(LIST, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(!list.to_string().contains("SecretToken"));
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("{LIST}/{id}"),
            &owner,
            json!({ "name": "Ночная смена", "kinds": ["nodes"], "quiet": null }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Ночная смена");
    assert_eq!(body["target"], "discord.com/api/webhooks/…9f3k");
    assert_eq!(body["quiet"], Value::Null);
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("{LIST}/{id}"),
            &owner,
            json!({ "type": "slack", "name": "Ночная смена", "kinds": ["nodes"] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, mail) = h
        .write(
            Method::POST,
            LIST,
            &owner,
            json!({ "type": "email", "name": "", "email": " Finance@Example.com ", "kinds": ["sales", "refunds"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{mail}");
    assert_eq!(mail["name"], "Почта");
    assert_eq!(mail["target"], "finance@example.com");
    assert!(
        mail["problem"]
            .as_str()
            .unwrap()
            .contains("письма не уйдут"),
        "{mail}"
    );
    let (status, _, body) = h
        .send(
            Method::POST,
            &format!("{LIST}/{id}/disable"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], false);
    let (status, page) = h
        .get("/api/admin/audit?action=alert_channels.created", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["title"], "Добавлен канал уведомлений");
    let (status, page) = h.get("/api/admin/audit", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(!page.to_string().contains("SecretToken"));
    assert!(!page.to_string().contains("/api/webhooks"));
    let (status, _, body) = h
        .send(Method::DELETE, &format!("{LIST}/{id}"), Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = h.get(LIST, &owner).await;
    assert_eq!(list["channels"].as_array().unwrap().len(), 1);
    h.db.cleanup().await;
}

#[tokio::test]
async fn расписание_отчётов_хранится_а_цифры_закрыты_правом_деньги() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let reports = format!("{LIST}/reports");
    let send = format!("{LIST}/reports/send");
    let preview = format!("{LIST}/reports/preview");
    for (method, path) in [
        (Method::PUT, &reports),
        (Method::POST, &send),
        (Method::GET, &preview),
    ] {
        let (status, _, body) = h
            .send(method.clone(), path, Some(&owner), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}");
    }
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/alert_channels",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, list) = h.get(LIST, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        list["reports"],
        json!({
            "day": false,
            "week": false,
            "month": false,
            "hour": 9,
            "shown": "day",
            "analytics": false,
            "group": false,
            "topic": null
        })
    );
    let choice = list["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["kind"] == "reports")
        .unwrap();
    assert_eq!(choice["group"], "Отчёты");
    assert_eq!(choice["critical"], false);
    let (status, body) = h
        .write(
            Method::PUT,
            &reports,
            &owner,
            json!({ "day": true, "hour": 24 }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            &reports,
            &owner,
            json!({ "day": true, "week": true, "month": false, "hour": 8 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["week"], true);
    assert_eq!(body["hour"], 8);
    let (status, body) = h.get(&preview, &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "state": "off" }));
    let (status, body) = h.write(Method::POST, &send, &owner, json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("«Бизнес-аналитики»"),
        "{body}"
    );

    let editor = h.admin("editor@example.com", AdminRole::Custom).await;
    let (status, me) = h.get("/api/admin/me", &editor).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let id = me["admin"]["admin_id"].as_i64().unwrap();
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["settings"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, list) = h.get(LIST, &editor).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["reports"]["hour"], 8);
    let (status, body) = h.get(&preview, &editor).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    h.db.cleanup().await;
}
