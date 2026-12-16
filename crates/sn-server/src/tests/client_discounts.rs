use super::*;

async fn admin_id(h: &Http, token: &str) -> i64 {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["admin"]["admin_id"].as_i64().unwrap()
}

fn path_of(client: ClientId) -> String {
    format!("/api/admin/clients/{}/discounts", client.0)
}

async fn grant(h: &Http, client: ClientId, token: &str, body: Value) -> (StatusCode, Value) {
    h.write(Method::POST, &path_of(client), token, body).await
}

async fn revoke(h: &Http, client: ClientId, id: i64, token: &str) -> (StatusCode, Value) {
    let (status, _, body) = h
        .send(
            Method::DELETE,
            &format!("{}/{id}", path_of(client)),
            Some(token),
            None,
        )
        .await;
    (status, body)
}

async fn switch(h: &Http, admin: i64, token: &str, on: bool) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/admins/{admin}/discounts"),
        token,
        json!({ "on": on }),
    )
    .await
}

async fn notices(h: &Http, client: ClientId) -> Vec<Value> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT payload -> 'params' FROM jobs WHERE payload ->> 'template' = 'personal_discount' \
         AND (payload ->> 'client_id')::bigint = $1 ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn journal(h: &Http, token: &str, client: ClientId, action: &str) -> Vec<Value> {
    let (status, page) = h
        .get(
            &format!("/api/admin/audit?client={}&action={action}", client.0),
            token,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["items"].as_array().unwrap().clone()
}

fn fields(item: &Value) -> Vec<(String, String)> {
    item["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["label"].as_str().unwrap_or_default().to_string(),
                f["value"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn поддержка_выдаёт_личную_скидку_только_с_галочкой_владельца() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let admin = h.admin("admin@example.com", AdminRole::Admin).await;
    let support_no = admin_id(&h, &support).await;
    let client = h.client(8_500_001).await;

    let (status, me) = h.get("/api/admin/me", &support).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        me["permissions"],
        json!(["clients_read", "clients_write", "support"])
    );
    for token in [&support, &viewer, &admin, &owner] {
        let (status, view) = h.get(&path_of(client), token).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        assert_eq!(view["discounts"], json!([]), "{view}");
    }
    for token in [&support, &viewer] {
        let (status, body) = grant(
            &h,
            client,
            token,
            json!({ "percent": 20, "request_id": Uuid::new_v4() }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, _, _) = h.send(Method::GET, &path_of(client), None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    for token in [&support, &admin] {
        let (status, body) = switch(&h, support_no, token, true).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, view) = switch(&h, support_no, &owner, true).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["role"], "support");
    assert_eq!(view["discounts"], true);
    let (_, me) = h.get("/api/admin/me", &support).await;
    assert_eq!(
        me["permissions"],
        json!(["clients_read", "clients_write", "support", "discounts"])
    );

    let (status, view) = grant(
        &h,
        client,
        &support,
        json!({ "percent": 20, "once": true, "request_id": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["discounts"][0]["admin"], "support@example.com");
    let id = view["discounts"][0]["id"].as_i64().unwrap();
    let (status, body) = h
        .get(
            &format!("/api/admin/clients/{}/payments", client.0),
            &support,
        )
        .await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let (status, view) = revoke(&h, client, id, &support).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["discounts"][0]["state"], "revoked");

    let (status, page) = h
        .get("/api/admin/audit?action=admin.permission_changed", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        page["items"][0]["title"], "Выдано право «Личные скидки»",
        "{page}"
    );

    let (status, view) = switch(&h, support_no, &owner, false).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["discounts"], false);
    let (status, body) = grant(
        &h,
        client,
        &support,
        json!({ "percent": 20, "request_id": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = revoke(&h, client, id, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn выдача_и_отзыв_личной_скидки_пишутся_в_журнал_и_не_повторяются() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(8_500_101).await;
    let other = h.client(8_500_102).await;
    let tariff = h.tariff().await;
    let request = Uuid::new_v4();
    let body = json!({
        "percent": 25,
        "once": true,
        "tariff_ids": [tariff.id],
        "ends_at": "2026-12-01T00:00:00Z",
        "reason": "Извинились за сбой",
        "request_id": request,
        "notify": true,
    });
    let (status, view) = grant(&h, client, &owner, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, again) = grant(&h, client, &owner, body).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["discounts"], view["discounts"]);
    let list = view["discounts"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{view}");
    let item = &list[0];
    assert_eq!(item["percent"], 25);
    assert_eq!(item["once"], true);
    assert_eq!(item["tariff_ids"], json!([tariff.id]));
    assert_eq!(item["source"], "admin");
    assert_eq!(item["reason"], "Извинились за сбой");
    assert_eq!(item["state"], "active");
    assert_eq!(item["used"], 0);
    assert_eq!(
        view["tariffs"],
        json!([{ "id": tariff.id, "name": "Стандарт", "on_sale": true }])
    );
    let sent = notices(&h, client).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["percent"], 25);
    assert_eq!(sent[0]["tariffs"], json!(["Стандарт"]));

    let granted = journal(&h, &owner, client, "client.discount_granted").await;
    assert_eq!(granted.len(), 1, "{granted:?}");
    assert_eq!(granted[0]["title"], "Выдана личная скидка");
    let shown = fields(&granted[0]);
    for (label, value) in [
        ("Скидка, %", "25"),
        ("На одну оплату", "да"),
        ("Тарифы", "Стандарт"),
        ("Причина", "Извинились за сбой"),
        ("Клиенту сообщили", "да"),
    ] {
        assert!(
            shown.iter().any(|(l, v)| l == label && v == value),
            "{label}: {shown:?}"
        );
    }

    let id = item["id"].as_i64().unwrap();
    let (status, body) = revoke(&h, other, id, &owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, view) = revoke(&h, client, id, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, view) = revoke(&h, client, id, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["discounts"][0]["state"], "revoked");
    assert_eq!(
        journal(&h, &owner, client, "client.discount_revoked")
            .await
            .len(),
        1
    );
    let (status, history) = h
        .get(
            &format!("/api/admin/clients/{}/history?limit=50", client.0),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{history}");
    let actions: Vec<&str> = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["action"].as_str())
        .filter(|a| a.starts_with("client.discount_"))
        .collect();
    assert_eq!(
        actions,
        ["client.discount_revoked", "client.discount_granted"]
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn неверная_личная_скидка_отклоняется_понятным_текстом() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let client = h.client(8_500_201).await;
    for (body, code) in [
        (json!({ "percent": 0 }), "discount.invalid"),
        (json!({ "percent": 91 }), "discount.invalid"),
        (
            json!({ "percent": 10, "ends_at": "2026-11-16T14:00:00Z" }),
            "discount.invalid",
        ),
        (
            json!({ "percent": 10, "tariff_ids": [404] }),
            "discount.invalid",
        ),
        (
            json!({ "percent": 10, "reason": "я".repeat(301) }),
            "discount.invalid",
        ),
    ] {
        let mut body = body;
        body["request_id"] = json!(Uuid::new_v4());
        let (status, answer) = grant(&h, client, &owner, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {answer}");
        assert_eq!(answer["error"]["code"], code, "{body}: {answer}");
    }
    let (status, body) = grant(&h, client, &owner, json!({ "percent": 10 })).await;
    assert!(status.is_client_error(), "{body}");
    let (status, body) = grant(
        &h,
        ClientId(999_999),
        &owner,
        json!({ "percent": 10, "request_id": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, view) = h.get(&path_of(client), &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["discounts"], json!([]), "{view}");
    assert!(notices(&h, client).await.is_empty());
    h.db.cleanup().await;
}
