use super::admin_access::{access_http, admin_id, custom, enable, key};
use super::support_balance::{assert_balances, assert_no_payments, rich_client, row};
use super::*;
use sn_domain::access::Permission;

const REASON: &str = "Компенсация за простой";

fn usd(minor: i64) -> Value {
    json!({ "minor": minor, "currency": "USD" })
}

fn rights(me: &Value) -> Vec<String> {
    me["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect()
}

async fn main_balance(
    h: &Http,
    token: &str,
    client: ClientId,
    minor: i64,
    request: &str,
) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/clients/{}/balance", client.0),
        token,
        json!({ "delta": usd(minor), "comment": REASON, "idempotency_key": request }),
    )
    .await
}

async fn referral_balance(
    h: &Http,
    token: &str,
    client: ClientId,
    minor: i64,
) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/clients/{}/referrals/balance", client.0),
        token,
        json!({ "delta": usd(minor), "reason": REASON, "request_id": Uuid::new_v4(), "notify": false }),
    )
    .await
}

async fn from_main(h: &Http, token: &str, client: ClientId, minor: i64) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/clients/{}/referrals/from-main", client.0),
        token,
        json!({ "amount": usd(minor), "reason": REASON, "request_id": Uuid::new_v4() }),
    )
    .await
}

async fn section(h: &Http, token: &str, client: ClientId) -> Value {
    let (status, body) = h
        .get(&format!("/api/admin/clients/{}/referrals", client.0), token)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn ledger_author(h: &Http, request: &str) -> (Option<i64>, Option<String>) {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_as("SELECT admin_id, comment FROM balance_entries WHERE idempotency_key = $1")
        .bind(format!("admin_adjust:{request}"))
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn audit_actors(h: &Http, owner: &str, client: ClientId, action: &str) -> Vec<String> {
    let (status, page) = h
        .get(
            &format!("/api/admin/audit?client={}&action={action}", client.0),
            owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            item["actor"]["email"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

async fn closed_money(h: &Http, token: &str, client: ClientId, who: &str) {
    for path in [
        "/api/admin/payments".to_string(),
        "/api/admin/m/analytics/tab/money".to_string(),
        "/api/admin/m/referral/summary".to_string(),
        "/api/admin/clients/bulk-balance".to_string(),
        "/api/admin/clients?balance=yes".to_string(),
        "/api/admin/clients?paid=yes".to_string(),
        format!("/api/admin/m/referral/clients/{}", client.0),
    ] {
        let (status, body) = h.get(&path, token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who} {path}: {body}");
    }
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/clients/bulk-balance/preview",
            token,
            json!({ "ids": [client.0], "delta": usd(100) }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/clients/bulk-balance",
            token,
            json!({ "operation_id": Uuid::new_v4(), "ids": [client.0], "delta": usd(100), "reason": REASON }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
}

#[tokio::test]
async fn сотрудник_с_правом_на_баланс_меняет_оба_баланса_и_не_видит_оборотов() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["referral", "analytics"]).await;
    let client = rich_client(&h, &owner, 5_093_118_700).await;
    let card = format!("/api/admin/clients/{}", client.0);
    let (anna_id, anna) = custom(
        &h,
        &owner,
        "anna@example.com",
        json!({ "permissions": ["clients_read", "balance"] }),
    )
    .await;

    let (status, me) = h.get("/api/admin/me", &anna).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let granted = rights(&me);
    assert!(granted.contains(&"balance".to_string()), "{me}");
    for closed in ["money", "refunds", "discounts", "clients_write", "support"] {
        assert!(!granted.contains(&closed.to_string()), "{closed}: {me}");
    }

    let (status, body) = h.get(&card, &anna).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_balances(&body);
    assert_no_payments(&body);
    let line = row(&h, &anna, client).await;
    assert_eq!(line["balance"]["minor"], 620, "{line}");
    assert!(line["paid_total"].is_null(), "{line}");

    let (status, body) = main_balance(&h, &anna, client, 100, "anna-add").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(720), "{body}");
    let (status, body) = main_balance(&h, &anna, client, -50, "anna-take").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(670), "{body}");
    let (status, body) = main_balance(&h, &anna, client, -50, "anna-take").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["balance"],
        usd(670),
        "повтор не списывает второй раз: {body}"
    );
    for request in ["anna-add", "anna-take"] {
        assert_eq!(
            ledger_author(&h, request).await,
            (Some(anna_id), Some(REASON.to_string())),
            "{request}"
        );
    }

    let shown = section(&h, &anna, client).await;
    assert!(shown.get("money").is_none(), "{shown}");
    assert!(shown.get("percent").is_none(), "{shown}");
    assert!(shown.get("gifts").is_none(), "{shown}");
    assert_eq!(
        shown["wallet"],
        json!({ "balance": usd(250), "free": usd(250), "main_balance": usd(670) }),
        "{shown}"
    );

    let (status, body) = referral_balance(&h, &anna, client, 300).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(550), "{body}");
    let (status, body) = referral_balance(&h, &anna, client, -100).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(450), "{body}");
    let (status, body) = from_main(&h, &anna, client, 70).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "balance": usd(600), "referral_balance": usd(520), "repeated": false })
    );
    for action in [
        "client.referral_credited",
        "client.referral_debited",
        "client.referral_from_main",
    ] {
        assert_eq!(
            audit_actors(&h, &owner, client, action).await,
            ["anna@example.com"],
            "{action}"
        );
    }

    let (status, body) = h.get(&card, &anna).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(600), "{body}");
    assert_eq!(body["referral_balance"], usd(520), "{body}");
    assert_no_payments(&body);

    let (status, history) = h.get(&format!("{card}/history?limit=50"), &anna).await;
    assert_eq!(status, StatusCode::OK, "{history}");
    let items = history["items"].as_array().unwrap();
    assert!(items.iter().all(|e| e["type"] != "payment"), "{history}");
    assert!(
        items.iter().all(|e| e["kind"] != "balance_changed"),
        "{history}"
    );
    let (status, invited) = h
        .get(&format!("{card}/referrals/invited?limit=20"), &anna)
        .await;
    assert_eq!(status, StatusCode::OK, "{invited}");

    closed_money(&h, &anna, client, "anna").await;

    let (status, body) = h.get(&card, &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["stats"]["paid_total"]["minor"], 300, "{body}");
    assert_eq!(body["balance"], usd(600), "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn с_правом_деньги_баланс_и_обороты_как_раньше() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["referral"]).await;
    let client = rich_client(&h, &owner, 5_093_118_701).await;
    let card = format!("/api/admin/clients/{}", client.0);
    let (_, cashier) = custom(
        &h,
        &owner,
        "cashier@example.com",
        json!({ "permissions": ["clients_read", "money"] }),
    )
    .await;
    let (status, created) = key(&h, &owner, json!(["clients_read", "money"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let money_key = created["token"].as_str().unwrap().to_string();

    for (who, token) in [("сотрудник", &cashier), ("ключ", &money_key)] {
        let (status, me) = h.get("/api/admin/me", token).await;
        assert_eq!(status, StatusCode::OK, "{who}: {me}");
        let granted = rights(&me);
        for open in ["money", "balance", "discounts"] {
            assert!(granted.contains(&open.to_string()), "{who} {open}: {me}");
        }
        let (status, body) = h.get(&card, token).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        assert_eq!(body["stats"]["paid_total"]["minor"], 300, "{who}: {body}");
        assert_eq!(body["stats"]["payments_count"], 1, "{who}: {body}");
        let line = row(&h, token, client).await;
        assert_eq!(line["paid_total"]["minor"], 300, "{who}: {line}");
        let (status, body) = h.get("/api/admin/payments", token).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        let shown = section(&h, token, client).await;
        assert!(shown["money"]["earned"].is_object(), "{who}: {shown}");
        assert_eq!(
            shown["money"]["balance"], shown["wallet"]["balance"],
            "{who}: {shown}"
        );
        assert_eq!(
            shown["money"]["free"], shown["wallet"]["free"],
            "{who}: {shown}"
        );
        assert_eq!(
            shown["money"]["main_balance"], shown["wallet"]["main_balance"],
            "{who}: {shown}"
        );
    }

    let (status, body) = main_balance(&h, &cashier, client, 80, "cashier-add").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(700), "{body}");
    let (status, body) = referral_balance(&h, &cashier, client, 50).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(300), "{body}");
    let (status, body) = from_main(&h, &cashier, client, 100).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["referral_balance"], usd(400), "{body}");
    let (status, body) = main_balance(&h, &money_key, client, 20, "key-add").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(620), "{body}");
    let (status, body) = h.get("/api/admin/clients/bulk-balance", &cashier).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/clients/bulk-balance/preview",
            &cashier,
            json!({ "ids": [client.0], "delta": usd(100) }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn без_права_на_баланс_и_денег_менять_баланс_нельзя() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["referral", "analytics"]).await;
    let client = rich_client(&h, &owner, 5_093_118_702).await;
    let card = format!("/api/admin/clients/{}", client.0);
    let (_, plain) = custom(
        &h,
        &owner,
        "plain@example.com",
        json!({ "permissions": ["clients_read", "clients_write", "discounts", "refunds"] }),
    )
    .await;
    let (_, helper) = custom(
        &h,
        &owner,
        "helper@example.com",
        json!({ "permissions": ["clients_read", "clients_write", "support"] }),
    )
    .await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let viewer = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    let (status, created) = key(
        &h,
        &owner,
        json!(["clients_read", "clients_write", "support"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let support_key = created["token"].as_str().unwrap().to_string();

    for (who, token) in [
        ("выборочный без права", &plain),
        ("выборочный с поддержкой", &helper),
        ("поддержка", &support),
        ("наблюдатель", &viewer),
        ("ключ с поддержкой", &support_key),
    ] {
        let (status, body) = main_balance(&h, token, client, 100, &format!("try-{who}")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        let (status, body) = referral_balance(&h, token, client, 100).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        let (status, body) = from_main(&h, token, client, 100).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        let shown = section(&h, token, client).await;
        assert!(shown.get("wallet").is_none(), "{who}: {shown}");
        assert!(shown.get("money").is_none(), "{who}: {shown}");
        closed_money(&h, token, client, who).await;
    }
    let (status, body) = h.get(&card, &plain).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("balance").is_none(), "{body}");
    assert!(body.get("referral_balance").is_none(), "{body}");

    let (status, body) = h.get(&card, &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_balances(&body);
    h.db.cleanup().await;
}

#[tokio::test]
async fn поддержке_и_ключу_право_на_баланс_включается_отдельно() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["referral"]).await;
    let client = rich_client(&h, &owner, 5_093_118_703).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let support_id = admin_id(&h, &support).await;
    let switch = |on: bool| {
        let path = format!("/api/admin/admins/{support_id}/balance");
        let owner = owner.clone();
        let h = &h;
        async move {
            h.write(Method::POST, &path, &owner, json!({ "on": on }))
                .await
        }
    };

    let (status, body) = h.get("/api/admin/admins", &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = body
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == support_id)
        .cloned()
        .unwrap();
    assert_eq!(listed["balance"], false, "{listed}");
    assert_eq!(
        body.as_array()
            .unwrap()
            .iter()
            .find(|item| item["email"] == "owner@example.com")
            .unwrap()["balance"],
        true,
        "{body}"
    );

    let (status, body) = main_balance(&h, &support, client, 100, "support-before").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, view) = switch(true).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["balance"], true, "{view}");
    assert_eq!(view["discounts"], false, "{view}");
    let (status, body) = main_balance(&h, &support, client, 100, "support-after").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(720), "{body}");
    let (status, body) = referral_balance(&h, &support, client, 100).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = h.get("/api/admin/payments", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = h
        .get(&format!("/api/admin/clients/{}", client.0), &support)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_no_payments(&body);

    let (status, page) = h
        .get("/api/admin/audit?action=admin.permission_changed", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let text = page.to_string();
    assert!(text.contains("Изменение баланса"), "{page}");

    let (status, view) = switch(false).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["balance"], false, "{view}");
    let (status, body) = main_balance(&h, &support, client, 100, "support-off").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, created) = key(&h, &owner, json!(["clients_read", "balance"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let balance_key = created["token"].as_str().unwrap().to_string();
    let (status, body) = main_balance(&h, &balance_key, client, 30, "key-balance").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(750), "{body}");
    let (status, body) = h
        .get(&format!("/api/admin/clients/{}", client.0), &balance_key)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balance"], usd(750), "{body}");
    assert_no_payments(&body);
    let (status, body) = h.get("/api/admin/payments", &balance_key).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn финансы_в_карточке_без_доступа_к_деньгам_и_изменению_баланса() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["analytics", "referral", "gifts"]).await;
    let (id, token) = custom(
        &h,
        &owner,
        "finance@example.com",
        json!({"permissions":["clients_read","clients_finance"]}),
    )
    .await;
    let client = rich_client(&h, &owner, 5093118622).await;
    let card = format!("/api/admin/clients/{}", client.0);
    let (status, body) = h.get(&card, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_balances(&body);
    assert_eq!(body["stats"]["paid_total"]["minor"], 300);
    let (_, history) = h.get(&format!("{card}/history?limit=50"), &token).await;
    let items = history["items"].as_array().unwrap();
    assert!(
        items.iter().any(|e| e["kind"] == "balance_changed"),
        "{history}"
    );
    let line = row(&h, &token, client).await;
    assert!(
        line["balance"].is_null() && line["paid_total"].is_null(),
        "{line}"
    );
    let referral = section(&h, &token, client).await;
    assert_eq!(referral["money"]["balance"]["minor"], 250, "{referral}");
    closed_money(&h, &token, client, "clients_finance").await;
    let payment = items.iter().find(|e| e["type"] == "payment").unwrap()["payment"]["number"]
        .as_i64()
        .unwrap();
    let refund = format!("/api/admin/payments/{payment}/refund");
    assert_eq!(h.get(&refund, &token).await.0, StatusCode::FORBIDDEN);
    let (status, body) = h
        .write(
            Method::POST,
            &refund,
            &token,
            json!({"method":"balance","subscription_action":"keep"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        h.get("/api/admin/m/gifts/gifts", &token).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        main_balance(&h, &token, client, 100, "forbidden").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        referral_balance(&h, &token, client, -100).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        from_main(&h, &token, client, 100).await.0,
        StatusCode::FORBIDDEN
    );
    assert_balances(&h.get(&card, &owner).await.1);
    let access = format!("/api/admin/admins/{id}/access");
    for permission in ["clients_finance", "clients_disconnect"] {
        let (status, body) = h
            .write(
                Method::PUT,
                &access,
                &owner,
                json!({"permissions":[permission]}),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let (status, body) = key(&h, &owner, json!(["clients_read", permission])).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, body) = h
        .write(
            Method::PUT,
            &access,
            &owner,
            json!({"permissions":["clients_read"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_no_payments(&h.get(&card, &token).await.1);
    assert_eq!(
        h.get(&format!("{card}/gifts"), &token).await.0,
        StatusCode::FORBIDDEN
    );
    h.db.cleanup().await;
}

fn reader_manifest(version: &str, rights: &[&str]) -> String {
    json!({
        "format": 1,
        "id": "reader",
        "name": "Справка",
        "version": version,
        "author": "Студия Пример",
        "permissions": rights
    })
    .to_string()
}

async fn put_module(
    h: &Http,
    owner: &str,
    version: &str,
    rights: &[&str],
    confirmed: &[&str],
    update: Option<&str>,
) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        "/api/admin/ext-modules",
        owner,
        json!({
            "manifest": reader_manifest(version, rights),
            "permissions": confirmed,
            "events": [],
            "update": update
        }),
    )
    .await
}

fn kinds(history: &Value) -> Vec<String> {
    history["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let field = if item["type"] == "event" {
                "kind"
            } else {
                "type"
            };
            item[field].as_str().unwrap_or_default().to_string()
        })
        .collect()
}

#[tokio::test]
async fn модуль_с_финансами_клиента_только_смотрит_и_получает_право_после_подтверждения() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["analytics", "referral", "gifts"]).await;
    let client = rich_client(&h, &owner, 5_093_118_777).await;
    let card = format!("/api/admin/clients/{}", client.0);
    let feed = format!("{card}/history?limit=50");
    let old = ["clients_read"];
    let new = ["clients_read", "clients_finance"];

    let (status, body) = put_module(&h, &owner, "1.0.0", &old, &old, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["credentials"]["api_key"].as_str().unwrap().to_string();
    let (status, body) = h.get(&card, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_no_payments(&body);
    assert!(body.get("balance").is_none(), "{body}");

    let (status, preview) = h
        .write(
            Method::POST,
            "/api/admin/ext-modules/preview",
            &owner,
            json!({ "manifest": reader_manifest("1.1.0", &new), "update": "reader" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let asked = preview["preview"]["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "clients_finance")
        .unwrap();
    assert_eq!(asked["title"], "Просмотр финансов клиента");
    assert_eq!(asked["change"], "added");
    assert_eq!(asked["sensitive"], false);
    assert_eq!(preview["preview"]["sensitive"], false);
    let (status, body) = put_module(&h, &owner, "1.1.0", &new, &old, Some("reader")).await;
    assert!(status.is_client_error(), "{status} {body}");
    assert_no_payments(&h.get(&card, &token).await.1);

    let (status, body) = put_module(&h, &owner, "1.1.0", &new, &new, Some("reader")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, me) = h.get("/api/admin/ext-modules/me", &token).await;
    assert_eq!(me["permissions"], json!(new));
    let (status, body) = h.get(&card, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_balances(&body);
    assert_eq!(body["stats"]["paid_total"]["minor"], 300, "{body}");
    let (_, history) = h.get(&feed, &token).await;
    let seen = kinds(&history);
    for kind in ["payment", "balance_changed"] {
        assert!(seen.iter().any(|k| k == kind), "{kind}: {history}");
    }

    closed_money(&h, &token, client, "модуль с clients_finance").await;
    let payment = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["type"] == "payment")
        .unwrap()["payment"]["number"]
        .as_i64()
        .unwrap();
    let refund = format!("/api/admin/payments/{payment}/refund");
    for path in [
        refund.as_str(),
        "/api/admin/webhooks",
        "/api/admin/m/gifts/gifts",
    ] {
        let (status, body) = h.get(path, &token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }
    let (status, body) = h
        .write(
            Method::POST,
            &refund,
            &token,
            json!({ "method": "balance", "subscription_action": "keep" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, home) = h.get("/api/admin/dashboard", &token).await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert!(
        home["revenue"].is_null() && home["today"]["payments"].is_null(),
        "{home}"
    );
    for delta in [100, -100] {
        let (status, body) = main_balance(&h, &token, client, delta, "module").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, body) = referral_balance(&h, &token, client, delta).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, body) = from_main(&h, &token, client, 100).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_balances(&h.get(&card, &owner).await.1);

    let (status, created) = key(&h, &owner, json!(["clients_read"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let plain = created["token"].as_str().unwrap().to_string();
    let mut conn = h.services().store().conn().await.unwrap();
    conn.api_keys()
        .set_permissions(
            created["key"]["id"].as_i64().unwrap(),
            &[Permission::ClientsRead, Permission::ClientsFinance],
        )
        .await
        .unwrap();
    drop(conn);
    let (status, body) = h.get(&card, &plain).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_no_payments(&body);
    assert!(body.get("balance").is_none(), "{body}");
    h.db.cleanup().await;
}
