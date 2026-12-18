use super::*;
use crate::ext_modules::signing;
use crate::webhooks::{EndpointInput, Sender, Webhooks};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::events::DomainEvent;
use sn_domain::ids::{OrderId, PaymentId};
use sn_domain::money::{Amount, PayCurrency};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn session(admin_id: AdminId, role: AdminRole, extra: &[Permission]) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role,
        permissions: extra.to_vec(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

async fn local_env() -> Option<Env> {
    env_with_fallbacks(
        ModuleRegistry::catalog_only(),
        EnvFallbacks {
            webhooks_loopback: true,
            ..EnvFallbacks::default()
        },
    )
    .await
}

async fn push(services: &Services, event: DomainEvent) {
    let mut tx = services.store().begin().await.unwrap();
    tx.events().push(&event).await.unwrap();
    tx.commit().await.unwrap();
}

fn registered(client: i64) -> DomainEvent {
    DomainEvent::ClientRegistered {
        client_id: ClientId(client),
        source: RegistrationSource::Bot,
        start_param: Some("ref_7".into()),
    }
}

fn paid(client: i64) -> DomainEvent {
    DomainEvent::PaymentPaid {
        payment_id: PaymentId(client),
        order_id: OrderId(client),
        client_id: ClientId(client),
        order_kind: OrderKind::New,
        amount: Amount::new(69_900, PayCurrency::Rub),
        provider: ProviderId::from("yookassa"),
        item: None,
    }
}

fn input(name: &str, url: &str, events: &[&str]) -> EndpointInput {
    EndpointInput {
        name: name.into(),
        url: url.into(),
        events: events.iter().map(|e| e.to_string()).collect(),
    }
}

async fn switch(services: &Services, on: bool, admin: AdminId) {
    services
        .settings_ops()
        .toggle_module(ModuleId::Webhooks, on, admin)
        .await
        .unwrap();
}

async fn queued(services: &Services) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM webhook_deliveries")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn statuses(services: &Services) -> Vec<String> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT status FROM webhook_deliveries ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

fn verify(secret: &str, request: &wiremock::Request) -> serde_json::Value {
    let header = |name: &str| {
        request
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string()
    };
    let id = header("webhook-id");
    let timestamp: i64 = header("webhook-timestamp").parse().unwrap();
    let key = signing::key(secret).unwrap();
    assert_eq!(
        header("webhook-signature"),
        signing::signature(&key, &id, timestamp, &request.body).unwrap()
    );
    let mut forged = request.body.clone();
    forged.push(b' ');
    assert_ne!(
        header("webhook-signature"),
        signing::signature(&key, &id, timestamp, &forged).unwrap()
    );
    serde_json::from_slice(&request.body).unwrap()
}

async fn receiver(status: u16) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(status).set_body_string("принято"))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn выключенный_модуль_ничего_не_ставит_в_очередь_и_не_отправляет() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = receiver(200).await;
    let owner = owner(services).await;
    let by_owner = session(owner, AdminRole::Owner, &[]);
    let webhooks = Webhooks::new(services);
    assert_eq!(
        webhooks.overview(&by_owner).await.unwrap_err().code(),
        "module.disabled"
    );
    push(services, paid(1)).await;
    assert_eq!(queued(services).await, 0);
    switch(services, true, owner).await;
    webhooks
        .create(
            &by_owner,
            &input("CRM", &format!("{}/hook", server.uri()), &["payment_paid"]),
        )
        .await
        .unwrap();
    switch(services, false, owner).await;
    push(services, paid(2)).await;
    push(services, registered(3)).await;
    assert_eq!(queued(services).await, 0);
    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 0);
    assert_eq!(
        webhooks.test(1).await.unwrap_err().code(),
        "module.disabled"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    env.db.cleanup().await;
}

#[tokio::test]
async fn события_уходят_с_подписью_как_у_внешних_модулей() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = receiver(200).await;
    let owner = owner(services).await;
    let by_owner = session(owner, AdminRole::Owner, &[]);
    switch(services, true, owner).await;
    let webhooks = Webhooks::new(services);
    let created = webhooks
        .create(
            &by_owner,
            &input(
                "CRM — оплаты",
                &format!("{}/hook", server.uri()),
                &["payment_paid"],
            ),
        )
        .await
        .unwrap();
    assert!(created.secret.starts_with(signing::SECRET_PREFIX));
    let listed = serde_json::to_string(&webhooks.overview(&by_owner).await.unwrap()).unwrap();
    assert!(!listed.contains(&created.secret));
    {
        let mut conn = services.store().conn().await.unwrap();
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM secrets WHERE key = $1")
            .bind(crate::webhooks::secret_key(created.endpoint.id))
            .fetch_one(conn.conn())
            .await
            .unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains(&created.secret));
    }
    push(services, registered(4)).await;
    push(services, paid(5)).await;
    assert_eq!(queued(services).await, 1);
    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 1);
    assert_eq!(sender.round().await.unwrap(), 0);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body = verify(&created.secret, &requests[0]);
    assert_eq!(body["type"], "payment_paid");
    assert_eq!(body["data"]["client_id"], 5);
    assert!(body["data"].get("type").is_none());
    assert!(body.get("module").is_none());
    let id = body["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("evt_"));
    assert_eq!(
        requests[0]
            .headers
            .get("webhook-id")
            .unwrap()
            .to_str()
            .unwrap(),
        id
    );
    assert_eq!(statuses(services).await, ["done"]);
    let endpoint = webhooks.overview(&by_owner).await.unwrap().endpoints[0].clone();
    assert_eq!(endpoint.last_status, Some(200));
    assert_eq!(endpoint.failure_streak, 0);
    assert!(endpoint.last_success_at.is_some());
    let journal = webhooks.journal(endpoint.id, false, None).await.unwrap();
    assert_eq!(journal.items.len(), 1);
    assert_eq!(journal.items[0].title, "Оплата прошла");
    let rotated = webhooks
        .rotate_secret(&by_owner, endpoint.id)
        .await
        .unwrap();
    assert_ne!(rotated.secret, created.secret);
    webhooks
        .redeliver(&by_owner, endpoint.id, journal.items[0].row.id)
        .await
        .unwrap();
    assert_eq!(sender.round().await.unwrap(), 1);
    let again = server.received_requests().await.unwrap();
    assert_eq!(again.len(), 2);
    let body = verify(&rotated.secret, &again[1]);
    assert_eq!(body["id"], id);
    let mut conn = services.store().conn().await.unwrap();
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE 'webhooks.%' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "webhooks.created",
            "webhooks.secret_rotated",
            "webhooks.redelivered"
        ]
    );
    let details: String = sqlx::query_scalar(
        "SELECT details::text FROM audit_log WHERE action LIKE 'webhooks.%' ORDER BY id LIMIT 1",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert!(!details.contains(&created.secret));
    assert!(!details.contains("/hook"));
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn внутренние_адреса_и_свой_сервер_отклоняются() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let owner = owner(services).await;
    let by_owner = session(owner, AdminRole::Owner, &[]);
    switch(services, true, owner).await;
    let webhooks = Webhooks::new(services);
    for url in [
        "https://10.0.0.5/hook",
        "https://169.254.169.254/latest/meta-data",
        "https://[fd00::1]/hook",
        "https://127.0.0.1/hook",
        "http://127.0.0.1:8080/hook",
        "https://localhost/hook",
    ] {
        let err = webhooks
            .create(&by_owner, &input("CRM", url, &["payment_paid"]))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "validation.invalid_value", "{url}");
    }
    let support = session(
        owner,
        AdminRole::Custom,
        &[Permission::Settings, Permission::Support],
    );
    assert_eq!(
        webhooks
            .create(
                &support,
                &input("CRM", "https://crm.example.com/hook", &["payment_paid"])
            )
            .await
            .unwrap_err()
            .code(),
        "auth.forbidden"
    );
    let by_key = AdminPrincipal {
        api_key: Some(3),
        ..by_owner.clone()
    };
    assert_eq!(
        webhooks
            .create(
                &by_key,
                &input("CRM", "https://crm.example.com/hook", &["payment_paid"])
            )
            .await
            .unwrap_err()
            .code(),
        "auth.session_required"
    );
    assert_eq!(queued(services).await, 0);
    env.db.cleanup().await;
}

#[tokio::test]
async fn адрес_выключается_только_после_суток_ошибок() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = receiver(502).await;
    let owner = owner(services).await;
    let by_owner = session(owner, AdminRole::Owner, &[]);
    switch(services, true, owner).await;
    let webhooks = Webhooks::new(services);
    let created = webhooks
        .create(
            &by_owner,
            &input(
                "n8n",
                &format!("{}/hook", server.uri()),
                &["client_registered"],
            ),
        )
        .await
        .unwrap();
    let id = created.endpoint.id;
    for client in 0..12 {
        push(services, registered(100 + client)).await;
    }
    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 12);
    let endpoint = webhooks.overview(&by_owner).await.unwrap().endpoints[0].clone();
    assert!(endpoint.active);
    assert_eq!(endpoint.failure_streak, 12);
    assert_eq!(endpoint.last_status, Some(502));
    assert_eq!(
        endpoint.last_error.as_deref(),
        Some("адрес ответил кодом 502")
    );
    env.clock.set(start() + chrono::Duration::hours(25));
    assert_eq!(sender.round().await.unwrap(), 12);
    let endpoint = webhooks.overview(&by_owner).await.unwrap().endpoints[0].clone();
    assert!(!endpoint.active);
    assert_eq!(endpoint.disabled_reason.as_deref(), Some("failures"));
    assert_eq!(endpoint.failure_streak, 24);
    assert!(statuses(services).await.iter().all(|s| s == "skipped"));
    assert_eq!(server.received_requests().await.unwrap().len(), 24);
    push(services, registered(500)).await;
    assert_eq!(queued(services).await, 12);
    env.clock.set(start() + chrono::Duration::hours(26));
    assert_eq!(sender.round().await.unwrap(), 0);
    {
        let mut conn = services.store().conn().await.unwrap();
        let auto: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE action = 'webhooks.auto_disabled' AND actor_kind = 'system'",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap();
        assert_eq!(auto, 1);
    }
    let back = webhooks.set_active(&by_owner, id, true).await.unwrap();
    assert!(back.active);
    assert_eq!(back.failure_streak, 0);
    assert_eq!(back.disabled_reason, None);
    let checked = webhooks.test(id).await.unwrap();
    assert!(!checked.ok);
    assert_eq!(checked.sent.http_status, Some(502));
    let after = webhooks.overview(&by_owner).await.unwrap().endpoints[0].clone();
    assert_eq!(after.failure_streak, 0);
    assert_eq!(queued(services).await, 12);
    env.db.cleanup().await;
}

#[tokio::test]
async fn проверка_не_пишется_в_журнал_а_старые_события_не_уходят() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = receiver(200).await;
    let owner = owner(services).await;
    let by_owner = session(owner, AdminRole::Owner, &[]);
    switch(services, true, owner).await;
    let webhooks = Webhooks::new(services);
    let created = webhooks
        .create(
            &by_owner,
            &input(
                "CRM",
                &format!("{}/hook", server.uri()),
                &["client_registered"],
            ),
        )
        .await
        .unwrap();
    let checked = webhooks.test(created.endpoint.id).await.unwrap();
    assert!(checked.ok);
    assert_eq!(checked.sent.http_status, Some(200));
    assert_eq!(checked.sent.response.as_deref(), Some("принято"));
    let requests = server.received_requests().await.unwrap();
    let body = verify(&created.secret, &requests[0]);
    assert_eq!(body["type"], "ping");
    assert!(body["id"].as_str().unwrap().starts_with("msg_test_"));
    assert_eq!(queued(services).await, 0);
    let endpoint = webhooks.overview(&by_owner).await.unwrap().endpoints[0].clone();
    assert_eq!(endpoint.last_attempt_at, None);
    push(services, registered(9)).await;
    env.clock.set(Utc::now() + chrono::Duration::hours(30));
    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 1);
    assert_eq!(statuses(services).await, ["skipped"]);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    let posted = webhooks
        .post(
            created.endpoint.id,
            "automation",
            serde_json::json!({ "rule": 7, "client_id": 9 }),
        )
        .await
        .unwrap();
    assert!(posted.ok);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    let body = verify(&created.secret, &requests[1]);
    assert_eq!(body["type"], "automation");
    assert_eq!(body["data"]["rule"], 7);
    assert!(body["id"].as_str().unwrap().starts_with("msg_"));
    assert_eq!(statuses(services).await, ["skipped"]);
    webhooks
        .set_active(&by_owner, created.endpoint.id, false)
        .await
        .unwrap();
    assert_eq!(
        webhooks
            .post(created.endpoint.id, "automation", serde_json::json!({}))
            .await
            .unwrap_err()
            .code(),
        "webhooks.inactive"
    );
    push(services, registered(10)).await;
    assert_eq!(queued(services).await, 1);
    env.db.cleanup().await;
}
