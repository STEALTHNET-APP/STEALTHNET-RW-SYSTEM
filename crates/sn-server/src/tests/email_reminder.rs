use super::mini_account::{letter_code, local_smtp, mini_http};
use super::*;
use sn_domain::module::ModuleId;
use sn_services::settings::ModuleConfigUpdate;

async fn mail_on(h: &Http, port: u16) {
    let admin = h
        .services()
        .auth()
        .upsert_owner("owner@example.com", PASSWORD)
        .await
        .unwrap()
        .0;
    let config = json!({
        "transport": "smtp",
        "smtp_host": "127.0.0.1",
        "smtp_port": port,
        "security": "none",
        "from_email": "robot@example.com",
    });
    let ops = h.services().settings_ops();
    ops.update_module_config(
        ModuleId::Mail,
        &ModuleConfigUpdate {
            config: config.as_object().unwrap().clone(),
            clear: Vec::new(),
        },
        admin,
    )
    .await
    .unwrap();
    ops.toggle_module(ModuleId::Mail, true, admin)
        .await
        .unwrap();
}

#[tokio::test]
async fn напоминание_о_почте_настраивается_с_правом_настроек_и_видно_в_кабинете() {
    let Some(h) = mini_http().await else { return };
    let (port, letters) = local_smtp().await;
    mail_on(&h, port).await;
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let path = "/api/admin/settings/email_reminder";
    let currency = h.services().settings().currency;

    let (status, body) = h.get(path, &owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "enabled": false, "bonus": null, "currency": currency, "mail": true })
    );
    assert_eq!(h.get(path, &support).await.0, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(
            Method::PUT,
            path,
            &support,
            json!({ "enabled": true, "bonus_minor": 5000 }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = h
        .write(
            Method::PUT,
            path,
            &owner,
            json!({ "enabled": true, "bonus_minor": 10_000_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = h
        .write(
            Method::PUT,
            path,
            &owner,
            json!({ "enabled": true, "bonus_minor": 5000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bonus = json!({ "minor": 5000, "currency": currency });
    assert_eq!(body["bonus"], bonus);

    let client = h.client(5_093_118_954).await;
    let token = h.client_token(client).await;
    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["email_reminder"], json!({ "bonus": bonus }));
    let (status, state) = h.get("/api/client/security/email", &token).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!((&state["offer"], &state["bonus"]), (&bonus, &Value::Null));

    let (status, _) = h
        .write(
            Method::DELETE,
            "/api/client/security/email/reminder",
            &token,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["email_reminder"], Value::Null);

    let (status, body) = h
        .write(
            Method::POST,
            "/api/client/security/email/start",
            &token,
            json!({ "email": "dana@example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let code = letter_code(letters.lock().unwrap().last().unwrap());
    let (status, state) = h
        .write(
            Method::POST,
            "/api/client/security/email/confirm",
            &token,
            json!({ "email": "dana@example.com", "code": code }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["bonus"], bonus);
    assert_eq!(state["offer"], Value::Null);
    let (_, me) = h.get("/api/client/me", &token).await;
    assert_eq!(me["email_reminder"], Value::Null);
    assert_eq!(me["balance"], bonus);
}
