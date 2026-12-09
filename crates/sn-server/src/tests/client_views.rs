use super::*;

const PATH: &str = "/api/admin/clients/views";

async fn create(h: &Http, token: &str, name: &str, query: &str) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        PATH,
        token,
        json!({ "name": name, "query": query }),
    )
    .await
}

#[tokio::test]
async fn наборы_фильтров_у_каждого_администратора_свои() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;

    let (status, list) = h.get(PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"], json!([]));

    let (status, view) = create(
        &h,
        &owner,
        "  Истекают   без автопродления ",
        "?ends=7&autorenew=no&sort=days_left_asc",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["name"], "Истекают без автопродления");
    assert_eq!(view["query"], "ends=7&autorenew=no&sort=days_left_asc");
    let id = view["id"].as_i64().unwrap();

    let (status, view) = create(&h, &owner, "истекают БЕЗ автопродления", "status=active").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{view}");
    assert!(view.to_string().contains("уже есть"), "{view}");

    let (status, view) = create(&h, &support, "Истекают без автопродления", "ends=7").await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let other = view["id"].as_i64().unwrap();

    let (status, list) = h.get(PATH, &support).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["id"], other);

    let (status, body) = h
        .write(
            Method::PUT,
            &format!("{PATH}/{id}"),
            &support,
            json!({ "name": "Чужой" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _, _) = h
        .send(
            Method::DELETE,
            &format!("{PATH}/{id}"),
            Some(support.as_str()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, view) = h
        .write(
            Method::PUT,
            &format!("{PATH}/{id}"),
            &owner,
            json!({ "name": "Истекают за неделю", "query": "ends=7&q=%D0%90%D0%BB%D0%B5%D0%BA%D1%81%D0%B5%D0%B9" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["name"], "Истекают за неделю");
    assert_eq!(
        view["query"],
        "ends=7&q=%D0%90%D0%BB%D0%B5%D0%BA%D1%81%D0%B5%D0%B9"
    );

    let (status, _, _) = h
        .send(
            Method::DELETE,
            &format!("{PATH}/{id}"),
            Some(owner.as_str()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, list) = h.get(PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"], json!([]));
    let (status, list) = h.get(PATH, &support).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn набор_проверяется_как_сам_список() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    for (query, expected) in [
        ("ends=abc", StatusCode::BAD_REQUEST),
        ("status=whatever", StatusCode::BAD_REQUEST),
        ("sort=sideways", StatusCode::BAD_REQUEST),
        ("paid=yes", StatusCode::FORBIDDEN),
        ("sort=paid_desc", StatusCode::FORBIDDEN),
    ] {
        let (status, body) = create(&h, &support, "Проверка", query).await;
        assert_eq!(status, expected, "{query}: {body}");
    }
    let (status, body) = create(&h, &support, "", "status=active").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = create(&h, &support, &"н".repeat(61), "status=active").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = create(&h, &support, "Длинный", &"q=x&".repeat(600)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = create(&h, &support, "Декабрь", "from=2026-12-01&to=2026-12-09").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = create(&h, &support, "Не дата", "from=вчера").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = create(&h, &owner, "Платившие", "paid=yes&sort=paid_desc").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    for n in 1..30 {
        let (status, body) = create(&h, &owner, &format!("Набор {n}"), "status=active").await;
        assert_eq!(status, StatusCode::OK, "{n}: {body}");
    }
    let (status, body) = create(&h, &owner, "Лишний", "status=active").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, list) = h.get(PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let names: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 30);
    assert_eq!(names[0], "Платившие");
    assert_eq!(names[29], "Набор 29");
}

#[tokio::test]
async fn наборы_только_с_правом_на_клиентов_и_только_из_панели() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let ads = h.admin("ads@example.com", AdminRole::Custom).await;
    let (status, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let id = me["admin"]["admin_id"].as_i64().unwrap();
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["utm"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = h.get(PATH, &ads).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = create(&h, &ads, "Мои", "status=active").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Ключ", "permissions": ["clients_read"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();
    let (status, _) = h.get(PATH, &key).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
