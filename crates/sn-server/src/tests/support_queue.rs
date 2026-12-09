use super::*;
use sn_domain::ids::TicketId;
use sn_domain::support::TicketChannel;
use sn_store::NewTicket;
use std::collections::BTreeSet;

async fn with_queue() -> Option<Http> {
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

async fn open(h: &Http, client: ClientId, body: &str) -> TicketId {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.tickets()
        .open(&NewTicket {
            client_id: client,
            subscription_id: None,
            channel: TicketChannel::Bot,
            subject: Some("Не подключается".into()),
            body: body.into(),
            ai: false,
        })
        .await
        .unwrap()
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

#[tokio::test]
async fn при_выключенной_очереди_ответы_поддержки_прежние() {
    let Some(h) = with_queue().await else { return };
    let owner = h.owner().await;
    let client = h.client(5_093_118_501).await;
    let ticket = open(&h, client, "Не открывается приложение").await;

    let (status, list) = h
        .get("/api/admin/support/tickets?filter=waiting", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        keys(&list),
        set(&["items", "next", "next_id", "counts", "files"])
    );
    assert_eq!(
        keys(&list["counts"]),
        set(&["waiting", "answered", "closed"])
    );
    assert_eq!(
        keys(&list["items"][0]),
        set(&[
            "ticket",
            "client_name",
            "telegram_username",
            "email",
            "waiting_since",
            "last_message_at",
            "preview",
            "last_author",
            "unread",
            "ai"
        ])
    );

    let (status, thread) = h
        .get(&format!("/api/admin/support/tickets/{}", ticket.0), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{thread}");
    assert_eq!(keys(&thread), set(&["ticket", "messages", "admins", "ai"]));

    let (status, refused) = h
        .get("/api/admin/support/tickets?filter=mine", &owner)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["error"]["code"], "validation.filter");

    for path in ["claim", "release", "presence"] {
        let (status, body) = h
            .write(
                Method::POST,
                &format!("/api/admin/m/support_queue/tickets/{}/{path}", ticket.0),
                &owner,
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}: {body}");
    }

    let (status, alerts) = h.get("/api/admin/alerts", &owner).await;
    assert_eq!(status, StatusCode::OK, "{alerts}");
    assert!(
        !alerts.to_string().contains("support_late"),
        "вид просрочки виден только с модулем: {alerts}"
    );
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM support_claims) + (SELECT count(*) FROM support_sla_alerts)",
    )
    .fetch_one(h.services().store().pool())
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn взять_себе_и_перехват_пишется_в_журнал() {
    let Some(h) = with_queue().await else { return };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/support_queue",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let anna = h.admin("anna@example.test", AdminRole::Support).await;
    let oleg = h.admin("oleg@example.test", AdminRole::Support).await;
    let viewer = h.admin("view@example.test", AdminRole::ReadOnly).await;
    let client = h.client(5_093_118_502).await;
    let ticket = open(&h, client, "Не приходит ключ").await;
    let claim = format!("/api/admin/m/support_queue/tickets/{}/claim", ticket.0);
    let presence = format!("/api/admin/m/support_queue/tickets/{}/presence", ticket.0);

    let (status, _) = h.write(Method::POST, &claim, &viewer, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = h.write(Method::POST, &claim, &anna, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["claim"]["email"], "anna@example.test");

    let (status, body) = h.write(Method::POST, &claim, &oleg, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "support.claimed");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("anna@example.test"),
        "{body}"
    );

    let (status, body) = h
        .write(Method::POST, &claim, &oleg, json!({ "takeover": true }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["claim"]["email"], "oleg@example.test");

    let row: (String, Option<i64>, Option<String>, Option<i64>, Value) = sqlx::query_as(
        "SELECT l.action, l.actor_id, l.entity_kind, l.entity_id, l.details FROM audit_log l \
         WHERE l.action = 'ticket.taken_over'",
    )
    .fetch_one(h.services().store().pool())
    .await
    .unwrap();
    let oleg_id: i64 =
        sqlx::query_scalar("SELECT id FROM admins WHERE email = 'oleg@example.test'")
            .fetch_one(h.services().store().pool())
            .await
            .unwrap();
    assert_eq!(row.1, Some(oleg_id));
    assert_eq!(row.2.as_deref(), Some("ticket"));
    assert_eq!(row.3, Some(ticket.0));
    assert_eq!(row.4["from"], "anna@example.test");

    let (status, journal) = h
        .get("/api/admin/audit?action=ticket.taken_over", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    let items = journal["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{journal}");
    assert_eq!(
        items[0]["title"],
        "Обращение перехвачено у другого сотрудника"
    );
    assert!(journal.to_string().contains("Было в работе у"), "{journal}");

    let (status, mine) = h.get("/api/admin/support/tickets?filter=mine", &oleg).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(mine["items"][0]["ticket"]["id"], ticket.0);
    assert_eq!(mine["counts"]["mine"], 1);
    assert_eq!(mine["queue"]["sla_minutes"], 60);
    assert_eq!(
        mine["items"][0]["queue"]["claimed_by"]["email"],
        "oleg@example.test"
    );
    let (status, waiting) = h
        .get("/api/admin/support/tickets?filter=waiting", &anna)
        .await;
    assert_eq!(status, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["counts"]["mine"], 0);
    assert!(
        waiting["items"][0]["queue"]["due_at"].is_string(),
        "{waiting}"
    );

    let (status, thread) = h
        .get(&format!("/api/admin/support/tickets/{}", ticket.0), &anna)
        .await;
    assert_eq!(status, StatusCode::OK, "{thread}");
    assert_eq!(thread["queue"]["claimed_by"]["email"], "oleg@example.test");
    assert_eq!(thread["queue"]["first_reply_at"], Value::Null);

    let (status, seen) = h.write(Method::POST, &presence, &anna, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen["viewers"], json!([]));
    let (_, seen) = h.write(Method::POST, &presence, &oleg, json!({})).await;
    assert_eq!(seen["viewers"][0]["email"], "anna@example.test");
    let (status, _, _) = h.send(Method::DELETE, &presence, Some(&anna), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, seen) = h.write(Method::POST, &presence, &oleg, json!({})).await;
    assert_eq!(seen["viewers"], json!([]));

    let release = format!("/api/admin/m/support_queue/tickets/{}/release", ticket.0);
    let (_, body) = h.write(Method::POST, &release, &anna, json!({})).await;
    assert_eq!(body["claim"]["email"], "oleg@example.test");
    let (_, body) = h.write(Method::POST, &release, &oleg, json!({})).await;
    assert_eq!(body["claim"], Value::Null);
    let taken: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'ticket.taken_over'")
            .fetch_one(h.services().store().pool())
            .await
            .unwrap();
    assert_eq!(taken, 1);
}
