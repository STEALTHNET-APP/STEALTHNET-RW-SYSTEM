use super::*;

#[tokio::test]
async fn заготовки_ответов_общие_для_поддержки_и_по_умолчанию_прежние() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let help = h.admin("help@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let (status, view) = h.get("/api/admin/support/replies", &help).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["builtin"], true);
    assert_eq!(view["version"], 0);
    assert_eq!(
        view["limits"],
        json!({ "count": 50, "title": 40, "text": 4000 })
    );
    let titles: Vec<&str> = view["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["Обновите подписку", "Подключитесь заново", "Дата и время"]
    );
    let (status, _) = h.get("/api/admin/support/replies", &viewer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mine = json!({
        "version": 0,
        "items": [
            { "title": "Возврат", "text": "Деньги вернутся на карту за 3 рабочих дня." },
            { "title": "Обновите подписку", "text": "Обновите подписку в приложении." }
        ]
    });
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/support/replies",
            &viewer,
            mine.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, saved) = h
        .write(
            Method::PUT,
            "/api/admin/support/replies",
            &help,
            mine.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["builtin"], false);
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["items"][0]["title"], "Возврат");
    let (status, view) = h.get("/api/admin/support/replies", &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["items"], saved["items"]);

    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/support/replies",
            &owner,
            mine.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "support.replies_stale");
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/support/replies",
            &owner,
            json!({ "version": 1, "items": [{ "title": "Возврат", "text": "" }] }),
        )
        .await;
    assert_eq!(
        body["error"]["code"], "support.reply_text",
        "{status} {body}"
    );

    let (status, page) = h
        .get("/api/admin/audit?action=support.replies", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(item["title"], "Изменены заготовки ответов поддержки");
    assert_eq!(item["actor"]["email"], "help@example.com");
    assert_eq!(item["target"]["label"], "Заготовки ответов");
    let field = |key: &str| {
        item["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
            .map(|f| f["value"].clone())
    };
    assert_eq!(field("added"), Some(json!("Возврат")));
    assert_eq!(
        field("removed"),
        Some(json!("Подключитесь заново, Дата и время"))
    );
    assert_eq!(field("changed"), Some(json!("Обновите подписку")));
    assert_eq!(field("count"), Some(json!("2")));

    let (status, empty) = h
        .write(
            Method::PUT,
            "/api/admin/support/replies",
            &owner,
            json!({ "version": 1, "items": [] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["builtin"], false);
    let (_, view) = h.get("/api/admin/support/replies", &help).await;
    assert_eq!(view["items"], json!([]));
    h.db.cleanup().await;
}
