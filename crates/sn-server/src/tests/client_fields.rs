use super::*;
use sn_services::Actor;

const NOTE: &str = "Служебно: проверить оплату 7f3a";

#[tokio::test]
async fn клиент_получает_о_себе_только_открытые_поля() {
    let Some(h) = http().await else {
        return;
    };
    let client = h.client(5_301).await;
    h.services()
        .clients()
        .set_note(client, Some(NOTE), Actor::System)
        .await
        .unwrap();
    let token = h.client_token(client).await;
    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let mut fields: Vec<&str> = me["client"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        ["created_at", "id", "locale", "public_id", "status"],
        "{me}"
    );
    let card = h.services().clients().card(client).await.unwrap();
    assert_eq!(card.client.note.as_deref(), Some(NOTE));
    let stored = serde_json::to_value(&card.client).unwrap();
    for field in fields {
        assert_eq!(me["client"][field], stored[field], "{field}");
    }
    assert_eq!(me["client"]["id"], client.0);
    assert_eq!(me["client"]["status"], "active");
    for path in [
        "/api/client/me",
        "/api/client/security",
        "/api/client/security/logins",
        "/api/client/catalog",
        "/api/client/topup",
        "/api/client/trial",
        "/api/client/payments",
        "/api/client/subscriptions",
        "/api/client/support/unread",
        "/api/client/support/tickets",
    ] {
        let (status, body) = h.get(path, &token).await;
        assert!(!body.to_string().contains(NOTE), "{path} {status}: {body}");
    }
    h.db.cleanup().await;
}
