use super::admin_access::{access_http, admin_id, custom, enable, key};
use super::*;

const ADDRESS: &str = "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC";
const LIST: &str = "/api/admin/m/referral/withdrawals?status=pending&limit=100";

fn usd(minor: i64) -> Value {
    json!({ "minor": minor, "currency": "USD" })
}

async fn asked(h: &Http, owner: &str, client: ClientId) -> i64 {
    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/referrals/balance", client.0),
            owner,
            json!({ "delta": usd(10_000), "reason": "бонус", "request_id": Uuid::new_v4(), "notify": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = h.client_token(client).await;
    let (status, body) = h
        .write(
            Method::POST,
            "/api/client/m/referral/withdrawals",
            &token,
            json!({ "amount": "100", "method": "usdt_trc20", "details": ADDRESS }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["id"].as_i64().unwrap()
}

async fn decide(h: &Http, token: &str, id: i64, body: Value) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/m/referral/withdrawals/{id}/decision"),
        token,
        body,
    )
    .await
}

async fn closed(h: &Http, token: &str, client: ClientId, who: &str) {
    for path in [
        "/api/admin/payments".to_string(),
        "/api/admin/m/referral/summary".to_string(),
        "/api/admin/m/referral/referrers".to_string(),
        "/api/admin/m/referral/model".to_string(),
        "/api/admin/m/referral/notices".to_string(),
        "/api/admin/m/referral/rewards".to_string(),
        format!("/api/admin/m/referral/clients/{}", client.0),
    ] {
        let (status, body) = h.get(&path, token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who} {path}: {body}");
    }
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/m/referral/clients/{}/percent", client.0),
            token,
            json!({ "percent": 50 }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/referrals/balance", client.0),
            token,
            json!({ "delta": usd(100), "reason": "бонус", "request_id": Uuid::new_v4(), "notify": false }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
}

async fn in_menu(h: &Http, token: &str) -> bool {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["menu"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["module"] == "referral")
}

#[tokio::test]
async fn сотрудник_с_правом_закрывает_заявки_и_не_видит_остальных_денег() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["referral"]).await;
    let client = h.client(5_093_118_801).await;
    let first = asked(&h, &owner, client).await;
    let (anna_id, anna) = custom(
        &h,
        &owner,
        "anna@example.com",
        json!({ "permissions": ["clients_read", "withdrawals"] }),
    )
    .await;
    assert!(in_menu(&h, &anna).await);

    let (status, page) = h.get(LIST, &anna).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["id"], first, "{page}");
    assert_eq!(page["items"][0]["details"], ADDRESS, "{page}");

    let (status, body) = decide(&h, &anna, first, json!({ "decision": "paid" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "paid", "{body}");
    let author: Option<i64> = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_scalar("SELECT admin_id FROM referral_withdrawals WHERE id = $1")
            .bind(first)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(author, Some(anna_id));

    let second = asked(&h, &owner, client).await;
    let (status, body) = decide(
        &h,
        &anna,
        second,
        json!({ "decision": "rejected", "comment": "неверный кошелёк" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "rejected", "{body}");
    let (status, card) = h
        .get(&format!("/api/admin/clients/{}", client.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["referral_balance"], usd(10_000), "{card}");

    closed(&h, &anna, client, "anna").await;
    h.db.cleanup().await;
}

#[tokio::test]
async fn поддержке_право_на_заявки_включает_владелец() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["referral"]).await;
    let client = h.client(5_093_118_802).await;
    let id = asked(&h, &owner, client).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let support_id = admin_id(&h, &support).await;
    let path = format!("/api/admin/admins/{support_id}/withdrawals");
    let (_, balance) = custom(
        &h,
        &owner,
        "balance@example.com",
        json!({ "permissions": ["clients_read", "balance", "clients_finance"] }),
    )
    .await;

    for (who, token) in [("поддержка", &support), ("баланс", &balance)] {
        assert!(!in_menu(&h, token).await, "{who}");
        let (status, body) = h.get(LIST, token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        let (status, body) = decide(&h, token, id, json!({ "decision": "paid" })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
    }
    let (status, body) = h
        .write(Method::POST, &path, &support, json!({ "on": true }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, view) = h
        .write(Method::POST, &path, &owner, json!({ "on": true }))
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["withdrawals"], true, "{view}");
    assert_eq!(view["balance"], false, "{view}");
    assert!(in_menu(&h, &support).await);
    closed(&h, &support, client, "поддержка").await;
    let (status, page) = h
        .get("/api/admin/audit?action=admin.permission_changed", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.to_string().contains("Заявки на вывод"), "{page}");

    let (status, view) = h
        .write(Method::POST, &path, &owner, json!({ "on": false }))
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["withdrawals"], false, "{view}");
    let (status, body) = h.get(LIST, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, created) = key(&h, &owner, json!(["money"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let money = created["token"].as_str().unwrap().to_string();
    let (status, body) = decide(&h, &money, id, json!({ "decision": "paid" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.db.cleanup().await;
}
