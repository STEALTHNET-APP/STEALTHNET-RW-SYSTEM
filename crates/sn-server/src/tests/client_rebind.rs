use super::mini_account::mini_http;
use super::*;
use sn_services::auth::sign_init_data;

const TG: i64 = 5_093_118_422;
const BOT: &str = "123456:TEST-token";

fn init_data(h: &Http, telegram: i64) -> String {
    let user = format!(r#"{{"id":{telegram},"first_name":"Алексей","username":"alex_new"}}"#);
    let auth_date = h.services().now().timestamp().to_string();
    let hash = sign_init_data(&[("auth_date", &auth_date), ("user", &user)], BOT);
    let encoded: String = user
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("auth_date={auth_date}&user={encoded}&hash={hash}")
}

async fn mini_login(h: &Http, telegram: i64) -> (String, ClientId) {
    let (status, _, login) = h
        .send(
            Method::POST,
            "/api/client/auth/miniapp",
            None,
            Some(json!({ "init_data": init_data(h, telegram) })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{login}");
    (
        login["token"].as_str().unwrap().to_string(),
        ClientId(login["principal"]["client_id"].as_i64().unwrap()),
    )
}

async fn sql(h: &Http, query: &str, id: i64) {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query(query)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn support_with_login(h: &Http, email: &str) -> String {
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.admins()
            .create(&NewAdmin {
                email: email.into(),
                password_hash: hash,
                role: AdminRole::Support,
                must_change_password: false,
            })
            .await
            .unwrap();
        sqlx::query("UPDATE admins SET permissions = ARRAY['clients_login'] WHERE email = $1")
            .bind(email)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    h.login(email).await
}

fn has_identity(card: &Value, kind: &str, value: &str) -> bool {
    card["identities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["kind"] == kind && i["value"] == value)
}

#[tokio::test]
async fn администратор_переносит_telegram_и_мини_приложение_открывает_новый_аккаунт() {
    let Some(h) = mini_http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (old_mini, newcomer) = mini_login(&h, TG).await;
    sql(
        &h,
        "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) VALUES ($1, 'main', 'USD', 250)",
        newcomer.0,
    )
    .await;
    let client = h.client(TG + 1).await;
    let path = format!("/api/admin/clients/{}/telegram", client.0);

    let (status, body) = h
        .write(Method::PUT, &path, &support, json!({ "telegram_id": TG }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = h.send(Method::DELETE, &path, Some(&support), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    for bad in [json!("abc"), json!("0"), json!(-7), json!("12 34")] {
        let (status, body) = h
            .write(Method::PUT, &path, &owner, json!({ "telegram_id": bad }))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "client.telegram_invalid");
    }

    let (status, body) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "telegram_id": TG.to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "client.telegram_taken");
    assert_eq!(body["error"]["client_id"], newcomer.0);
    let summary = &body["error"]["owner"];
    assert_eq!(summary["client_id"], newcomer.0);
    assert_eq!(summary["telegram_username"], "alex_new");
    assert_eq!(summary["balance"]["minor"], 250);
    assert_eq!(summary["closes"], false);
    assert_eq!(summary["other_logins"], json!([]));
    assert_eq!(h.get("/api/client/me", &old_mini).await.0, StatusCode::OK);

    let (status, body) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "telegram_id": TG.to_string(), "from": newcomer.0 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "saved");
    assert_eq!(body["telegram_id"], TG.to_string());
    assert_eq!(body["previous"], (TG + 1).to_string());
    assert_eq!(body["from_client"], newcomer.0);
    assert_eq!(body["closed_client"], Value::Null);

    assert_eq!(
        h.get("/api/client/me", &old_mini).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (fresh_mini, opened) = mini_login(&h, TG).await;
    assert_eq!(opened, client);
    let (status, me) = h.get("/api/client/me", &fresh_mini).await;
    assert_eq!(status, StatusCode::OK, "{me}");

    let (_, card) = h
        .get(&format!("/api/admin/clients/{}", client.0), &owner)
        .await;
    assert!(has_identity(&card, "telegram", &TG.to_string()), "{card}");
    assert!(
        !has_identity(&card, "telegram", &(TG + 1).to_string()),
        "{card}"
    );
    let (_, history) = h
        .get(&format!("/api/admin/clients/{}/history", client.0), &owner)
        .await;
    assert!(
        history.to_string().contains("client.telegram_set"),
        "{history}"
    );
    assert!(
        !history.to_string().contains("client_telegram_linked"),
        "{history}"
    );
    let (_, card) = h
        .get(&format!("/api/admin/clients/{}", newcomer.0), &owner)
        .await;
    assert!(!has_identity(&card, "telegram", &TG.to_string()), "{card}");
    let (_, history) = h
        .get(
            &format!("/api/admin/clients/{}/history", newcomer.0),
            &owner,
        )
        .await;
    assert!(
        history.to_string().contains("client.telegram_moved"),
        "{history}"
    );

    let (status, _, body) = h.send(Method::DELETE, &path, Some(&owner), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "client.telegram_only_login");

    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/clients/{}/email", client.0),
            &owner,
            json!({ "email": "alexey@example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = h.send(Method::DELETE, &path, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["telegram_id"], TG.to_string());
    assert_eq!(
        h.get("/api/client/me", &fresh_mini).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (_, again) = mini_login(&h, TG).await;
    assert_ne!(again, client);
    assert_ne!(again, newcomer);
    h.db.cleanup().await;
}

#[tokio::test]
async fn почта_переносится_из_карточки_после_подтверждения_и_без_денег_не_видно_оплат() {
    let Some(h) = mini_http().await else { return };
    let owner = h.owner().await;
    let source = h.client(TG).await;
    let target = h.client(TG + 1).await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/clients/{}/email", source.0),
            &owner,
            json!({ "email": "olga@example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let path = format!("/api/admin/clients/{}/email", target.0);

    let helper = support_with_login(&h, "helper@example.com").await;
    let (status, body) = h
        .write(
            Method::PUT,
            &path,
            &helper,
            json!({ "email": "OLGA@example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "client.email_taken");
    assert_eq!(body["error"]["client_id"], source.0);
    let summary = &body["error"]["owner"];
    assert_eq!(summary["other_logins"], json!(["telegram"]));
    assert_eq!(summary["balance"]["minor"], 0, "{summary}");
    assert!(summary.get("paid_total").is_none(), "{summary}");
    assert!(summary.get("payments_count").is_none(), "{summary}");

    let (status, body) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "email": "olga@example.com", "from": target.0 }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "email": "olga@example.com", "from": source.0 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["from_client"], source.0);
    let (_, card) = h
        .get(&format!("/api/admin/clients/{}", target.0), &owner)
        .await;
    assert!(has_identity(&card, "email", "olga@example.com"), "{card}");
    let (_, card) = h
        .get(&format!("/api/admin/clients/{}", source.0), &owner)
        .await;
    assert!(!has_identity(&card, "email", "olga@example.com"), "{card}");
    let (_, history) = h
        .get(&format!("/api/admin/clients/{}/history", source.0), &owner)
        .await;
    assert!(
        history.to_string().contains("client.email_moved"),
        "{history}"
    );
    h.db.cleanup().await;
}
