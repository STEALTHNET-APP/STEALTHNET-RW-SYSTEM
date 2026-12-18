use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x08\x08\x06\0\0\0\0\0\0\0\0\0\0\0IEND\0\0\0\0";
const CLIENT: &str = "/api/client/m/carryover";
const ADMIN: &str = "/api/admin/m/carryover";

async fn with_carryover() -> Option<Http> {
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

async fn switch(h: &Http, owner: &str, body: Value) {
    let (status, saved) = h
        .write(Method::PATCH, "/api/admin/modules/carryover", owner, body)
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
}

async fn upload(h: &Http, token: &str, name: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("{CLIENT}/files?name={name}"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(bytes))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn shot(h: &Http, token: &str) -> i64 {
    let (status, file) = upload(h, token, "screen.png", PNG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{file}");
    file["id"].as_i64().unwrap()
}

async fn notices(h: &Http, client: ClientId, template: &str) -> Vec<Value> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT payload -> 'params' FROM jobs WHERE payload ->> 'template' = $1 \
         AND (payload ->> 'client_id')::bigint = $2 ORDER BY id",
    )
    .bind(template)
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

fn request(files: &[i64]) -> Value {
    json!({
        "service": "  Быстрый   VPN ",
        "ends_on": "2027-01-30",
        "message": "Оплачено на год",
        "files": files,
    })
}

#[tokio::test]
async fn выключенный_модуль_не_отвечает_клиенту_и_админу() {
    let Some(h) = with_carryover().await else {
        return;
    };
    let owner = h.owner().await;
    let client = h.client(5_093_118_701).await;
    let token = h.client_token(client).await;
    let (status, body) = h.get(&format!("{CLIENT}/state"), &token).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "module.disabled");
    let (status, body) = h.get(&format!("{ADMIN}/requests"), &owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn заявка_проходит_путь_от_скриншота_до_выданной_подписки() {
    let Some(h) = with_carryover().await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, json!({ "enabled": true })).await;
    let tariff = h.tariff().await;
    let client = h.client(5_093_118_702).await;
    let token = h.client_token(client).await;

    let (status, state) = h.get(&format!("{CLIENT}/state"), &token).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["allowed"], true);
    assert_eq!(state["request"], Value::Null);
    assert_eq!(state["limits"]["max_files"], 5);

    let (status, refused) = upload(&h, &token, "notes.txt", b"hello".to_vec()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.file_type");
    let (status, refused) = upload(&h, &token, "fake.png", b"GIF89a....".to_vec()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.file_type");
    let (status, refused) = upload(&h, &token, "big.png", vec![0x89; 10 * 1024 * 1024 + 1]).await;
    assert!(
        status == StatusCode::PAYLOAD_TOO_LARGE || status == StatusCode::UNPROCESSABLE_ENTITY,
        "{status} {refused}"
    );

    let first = shot(&h, &token).await;
    let second = shot(&h, &token).await;
    let (status, _, _) = h
        .send(
            Method::DELETE,
            &format!("{CLIENT}/files/{second}"),
            Some(&token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, refused) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests"),
            &token,
            json!({ "service": "VPN", "ends_on": "2026-11-01", "files": [first] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.date");
    let (status, refused) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests"),
            &token,
            request(&[first, second]),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.files_stale");

    let (status, sent) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests"),
            &token,
            request(&[first]),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["allowed"], false);
    assert_eq!(sent["request"]["status"], "open");
    assert_eq!(sent["request"]["service"], "Быстрый VPN");
    assert_eq!(sent["request"]["files"], 1);
    let id = sent["request"]["id"].as_i64().unwrap();

    let (status, again) = upload(&h, &token, "screen.png", PNG.to_vec()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{again}");
    assert_eq!(again["error"]["code"], "carryover.not_allowed");
    let (status, again) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests"),
            &token,
            request(&[first]),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{again}");
    assert_eq!(again["error"]["code"], "carryover.not_allowed");

    let (status, listing) = h.get(&format!("{ADMIN}/requests"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{listing}");
    assert_eq!(listing["counts"]["open"], 1);
    assert_eq!(listing["max_days"], 180);
    assert_eq!(listing["default_tariff"], tariff.id.0);
    let item = &listing["items"][0];
    assert_eq!(item["id"], id);
    assert_eq!(item["client"]["id"], client.0);
    assert_eq!(item["paid_before"], false);
    let file = item["files"][0]["id"].as_i64().unwrap();
    assert_eq!(file, first);

    let picture = Request::builder()
        .method(Method::GET)
        .uri(format!("{ADMIN}/files/{file}"))
        .header(header::AUTHORIZATION, format!("Bearer {owner}"))
        .body(Body::empty())
        .unwrap();
    let response = router(h.state.clone()).oneshot(picture).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    assert!(
        response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );

    let (status, refused) = h
        .write(
            Method::POST,
            &format!("{ADMIN}/requests/{id}/approve"),
            &owner,
            json!({ "tariff_id": tariff.id.0, "days": 181 }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.days");

    let (status, approved) = h
        .write(
            Method::POST,
            &format!("{ADMIN}/requests/{id}/approve"),
            &owner,
            json!({ "tariff_id": tariff.id.0, "days": 45, "answer": "Добро пожаловать" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    let (status, twice) = h
        .write(
            Method::POST,
            &format!("{ADMIN}/requests/{id}/reject"),
            &owner,
            json!({ "answer": "Поздно" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{twice}");
    assert_eq!(twice["error"]["code"], "carryover.decided");

    let mut conn = h.services().store().conn().await.unwrap();
    let orders: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM orders WHERE client_id = $1 \
         AND intent ->> 'module' = 'carryover'",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!(orders, 1);
    drop(conn);
    assert_eq!(
        notices(&h, client, "carryover.approved").await,
        vec![json!({ "service": "Быстрый VPN", "days": 45, "answer": "Добро пожаловать" })]
    );

    let (_, state) = h.get(&format!("{CLIENT}/state"), &token).await;
    assert_eq!(state["allowed"], false);
    assert_eq!(state["request"]["status"], "approved");
    assert_eq!(state["request"]["days"], 45);

    let (status, journal) = h
        .get(
            &format!(
                "/api/admin/audit?client={}&action=carryover.approved",
                client.0
            ),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    assert_eq!(
        journal["items"].as_array().map(Vec::len),
        Some(1),
        "{journal}"
    );

    let (status, _, _) = h
        .send(
            Method::DELETE,
            &format!("{ADMIN}/requests/{id}"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let mut conn = h.services().store().conn().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM carryover_files WHERE id = $1")
        .bind(first)
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(left, 0);
    h.db.cleanup().await;
}

#[tokio::test]
async fn отказ_с_причиной_и_повторная_заявка() {
    let Some(h) = with_carryover().await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, json!({ "enabled": true })).await;
    let client = h.client(5_093_118_703).await;
    let token = h.client_token(client).await;
    let file = shot(&h, &token).await;
    let (status, sent) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests"),
            &token,
            request(&[file]),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let id = sent["request"]["id"].as_i64().unwrap();

    let (status, refused) = h
        .write(
            Method::POST,
            &format!("{ADMIN}/requests/{id}/reject"),
            &owner,
            json!({ "answer": "  " }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.answer");
    let (status, rejected) = h
        .write(
            Method::POST,
            &format!("{ADMIN}/requests/{id}/reject"),
            &owner,
            json!({ "answer": "На скриншоте не видно даты" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(
        notices(&h, client, "carryover.rejected").await,
        vec![json!({ "service": "Быстрый VPN", "answer": "На скриншоте не видно даты" })]
    );

    let (_, state) = h.get(&format!("{CLIENT}/state"), &token).await;
    assert_eq!(state["allowed"], true);
    assert_eq!(state["request"]["status"], "rejected");
    assert_eq!(state["request"]["answer"], "На скриншоте не видно даты");

    let file = shot(&h, &token).await;
    let (status, again) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests"),
            &token,
            request(&[file]),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    let again_id = again["request"]["id"].as_i64().unwrap();
    let (status, cancelled) = h
        .write(
            Method::POST,
            &format!("{CLIENT}/requests/{again_id}/cancel"),
            &token,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["request"]["status"], "cancelled");
    assert_eq!(cancelled["request"]["files"], 0);
    assert_eq!(cancelled["allowed"], true);

    let (_, listing) = h.get(&format!("{ADMIN}/requests?status=all"), &owner).await;
    assert_eq!(
        listing["items"].as_array().map(Vec::len),
        Some(1),
        "{listing}"
    );
    assert_eq!(listing["items"][0]["decided_by"], "owner@example.com");
    h.db.cleanup().await;
}

#[tokio::test]
async fn клиент_с_оплатой_не_подаёт_заявку_пока_оператор_не_разрешит_всем() {
    let Some(h) = with_carryover().await else {
        return;
    };
    let owner = h.owner().await;
    switch(&h, &owner, json!({ "enabled": true })).await;
    let tariff = h.tariff().await;
    let client = h.client(5_093_118_704).await;
    let token = h.client_token(client).await;
    let payment = h.pending_payment(client, &tariff).await;
    sqlx::query("UPDATE payments SET status = 'paid', provider = 'cryptomus' WHERE id = $1")
        .bind(payment.id.0)
        .execute(h.db.store.pool())
        .await
        .unwrap();
    let (_, state) = h.get(&format!("{CLIENT}/state"), &token).await;
    assert_eq!(state["allowed"], false, "{state}");
    let (status, refused) = upload(&h, &token, "screen.png", PNG.to_vec()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "carryover.not_allowed");

    let (status, saved) = h
        .write(
            Method::PUT,
            "/api/admin/modules/carryover/config",
            &owner,
            json!({ "config": { "who": "all", "max_days": "0" } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, state) = h.get(&format!("{CLIENT}/state"), &token).await;
    assert_eq!(state["allowed"], true, "{state}");
    h.db.cleanup().await;
}
