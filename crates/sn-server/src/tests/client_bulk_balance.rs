use super::*;
use sn_domain::access::Permission;

const START: &str = "/api/admin/clients/bulk-balance";

async fn staff(h: &Http, email: &str, permissions: &[Permission]) -> String {
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let admin = conn
            .admins()
            .create(&NewAdmin {
                email: email.into(),
                password_hash: hash,
                role: AdminRole::Custom,
                must_change_password: false,
            })
            .await
            .unwrap();
        conn.admins()
            .set_access(admin.id, AdminRole::Custom, permissions, None, false, None)
            .await
            .unwrap();
    }
    h.login(email).await
}

fn usd(minor: i64) -> Value {
    json!({ "minor": minor, "currency": "USD" })
}

#[tokio::test]
async fn баланс_отмеченных_только_с_правом_денег_и_не_по_ключу() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let writer = staff(
        &h,
        "writer@example.com",
        &[
            Permission::ClientsRead,
            Permission::ClientsWrite,
            Permission::ClientsDelete,
        ],
    )
    .await;
    let cashier = staff(
        &h,
        "cashier@example.com",
        &[Permission::ClientsRead, Permission::Money],
    )
    .await;
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Интеграция", "permissions": ["clients_read", "clients_write", "money"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();
    let client = h.client(8_700_001).await;

    let operation = Uuid::new_v4();
    let body = json!({
        "operation_id": operation,
        "ids": [client.0],
        "delta": usd(1_000),
        "reason": "Компенсация",
        "notify": true,
    });
    let preview = json!({ "ids": [client.0, 999_999], "delta": usd(1_000) });
    for token in [&writer, &key] {
        for (method, path, body) in [
            (Method::POST, START.to_string(), body.clone()),
            (Method::POST, format!("{START}/preview"), preview.clone()),
            (Method::POST, format!("{START}/{operation}/undo"), json!({})),
        ] {
            let (status, reply) = h.write(method, &path, token, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
        for path in [START.to_string(), format!("{START}/{operation}")] {
            let (status, reply) = h.get(&path, token).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
    }

    let (status, shown) = h
        .write(Method::POST, &format!("{START}/preview"), &cashier, preview)
        .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["missing"], 1);
    assert_eq!(shown["clients"][0]["client_id"], client.0);
    assert_eq!(shown["clients"][0]["balance"], usd(0));
    assert_eq!(shown["clients"][0]["after"], usd(1_000));

    for _ in 0..2 {
        let (status, reply) = h.write(Method::POST, START, &cashier, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(reply["id"], json!(operation));
        h.services()
            .clients()
            .run_balance_operation(operation)
            .await
            .unwrap();
    }
    let (status, report) = h.get(&format!("{START}/{operation}"), &cashier).await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["running"], false);
    assert_eq!(report["admin"], "cashier@example.com");
    assert_eq!(report["clients"][0]["status"], "done");
    assert_eq!(report["clients"][0]["balance"], usd(1_000));

    let mut other = body.clone();
    other["delta"] = usd(5_000);
    let (status, reply) = h.write(Method::POST, START, &cashier, other).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert_eq!(reply["error"]["code"], "balance.operation_reused");

    let (_, history) = h
        .get(
            &format!("/api/admin/clients/{}/history", client.0),
            &cashier,
        )
        .await;
    let actions = |history: &Value| -> Vec<String> {
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["action"].as_str().map(str::to_string))
            .collect()
    };
    assert!(actions(&history).contains(&"client.balance_credited".to_string()));
    let (_, history) = h
        .get(&format!("/api/admin/clients/{}/history", client.0), &writer)
        .await;
    assert!(
        !actions(&history).iter().any(|a| a.contains("balance")),
        "{history}"
    );

    let (status, reply) = h
        .write(
            Method::POST,
            &format!("{START}/{operation}/undo"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["running"], true);
    h.services()
        .clients()
        .run_balance_operation(operation)
        .await
        .unwrap();
    let (_, list) = h.get(START, &cashier).await;
    assert_eq!(list[0]["counts"]["undone"], 1);
    assert_eq!(list[0]["undone_by"], "owner@example.com");
    assert!(list[0].get("clients").is_none());
    h.db.cleanup().await;
}

#[tokio::test]
async fn новые_ссылки_и_сеть_проверяют_права() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let viewer = staff(&h, "viewer@example.com", &[Permission::ClientsRead]).await;
    let nobody = staff(&h, "nobody@example.com", &[Permission::Money]).await;
    let client = h.client(8_700_101).await;
    let friend = h.client(8_700_102).await;
    let links = format!("/api/admin/clients/{}/reissue-links", client.0);

    let (status, _) = h.get(&links, &viewer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(
            Method::POST,
            &links,
            &viewer,
            json!({ "subscriptions": [{ "id": 1, "current": "x" }] }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, rows) = h.get(&links, &owner).await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    assert_eq!(rows, json!([]));
    let (status, reply) = h
        .write(
            Method::POST,
            &links,
            &owner,
            json!({ "subscriptions": [{ "id": 1, "current": "x" }] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");

    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.referrals().set(friend, client, None).await.unwrap();
    }
    let size = format!("/api/admin/referral-network/{}/branch", client.0);
    let (status, _) = h.get(&size, &nobody).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, seen) = h.get(&size, &viewer).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen, json!({ "people": 1, "more": false }));
    for path in [
        "/api/admin/referral-network".to_string(),
        format!("/api/admin/referral-network/{}", client.0),
        format!("/api/admin/referral-network/{}/invited", client.0),
    ] {
        let (status, _) = h.get(&path, &nobody).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        let (status, seen) = h.get(&path, &viewer).await;
        assert_eq!(status, StatusCode::OK, "{path}: {seen}");
        assert!(seen["nodes"][0].get("earned").is_none(), "{path}: {seen}");
        assert!(seen["nodes"][0].get("paid").is_none(), "{path}: {seen}");
        let (status, seen) = h.get(&path, &owner).await;
        assert_eq!(status, StatusCode::OK, "{path}: {seen}");
        assert_eq!(seen["nodes"][0]["earned"], usd(0), "{path}: {seen}");
    }
    h.db.cleanup().await;
}
