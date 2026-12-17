use super::*;
use sn_modules::catalog::broadcast::{BroadcastModule, TEST_LETTERS};
use sn_store::{NewSession, SessionChannel, SessionScope};

const TEST: &str = "/api/admin/m/broadcast/test";
const MODULE: &str = "/api/admin/modules/broadcast";
const LIST: &str = "/api/admin/m/broadcast/broadcasts";
const SITE: &str = "/api/admin/m/broadcast/site";
const NEWS: &str = "/api/client/m/broadcast/news";

async fn broadcast_http() -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(vec![Arc::new(BroadcastModule)]).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna: Arc::new(FakeRemnawave::new()),
    })
}

fn letter(to: &str) -> Value {
    json!({ "email": to, "subject": "Проверка", "text": "Привет" })
}

#[tokio::test]
async fn проверочные_письма_рассылки_на_адрес_ограничены_для_каждого_администратора() {
    let Some(h) = broadcast_http().await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/broadcast",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for n in 0..TEST_LETTERS.limit {
        let (status, body) = h
            .write(
                Method::POST,
                TEST,
                &owner,
                letter(&format!("box{n}@example.com")),
            )
            .await;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{n}: {body}");
    }
    let (status, body) = h
        .write(Method::POST, TEST, &owner, letter("last@example.com"))
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"]["code"], "broadcast.rate_limited");
    let (status, body) = h
        .write(
            Method::POST,
            TEST,
            &owner,
            json!({ "client_id": 1, "text": "Привет" }),
        )
        .await;
    assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    let marketer = h.admin("marketer@example.com", AdminRole::Admin).await;
    let (status, body) = h
        .write(Method::POST, TEST, &marketer, letter("other@example.com"))
        .await;
    assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    h.clock
        .set(start() + Duration::seconds(TEST_LETTERS.window_seconds + 1));
    let (status, body) = h
        .write(Method::POST, TEST, &owner, letter("later@example.com"))
        .await;
    assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    h.db.cleanup().await;
}

async fn turn(h: &Http, method: Method, path: &str, owner: &str, enabled: bool) {
    let (status, body) = h
        .write(method, path, owner, json!({ "enabled": enabled }))
        .await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
}

async fn profile_news(h: &Http, token: &str) -> Value {
    let (status, me) = h.get("/api/client/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert!(me.as_object().unwrap().contains_key("news"), "{me}");
    me["news"].clone()
}

async fn news_closed(h: &Http, token: &str, code: &str) {
    assert_eq!(profile_news(h, token).await, Value::Null);
    for path in [NEWS.to_string(), format!("{NEWS}/state")] {
        let (status, body) = h.get(&path, token).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], code, "{path}: {body}");
    }
}

async fn session(
    h: &Http,
    client: ClientId,
    channel: SessionChannel,
    scope: SessionScope,
) -> String {
    let token = format!("{channel:?}-{scope:?}");
    let mut conn = h.services().store().conn().await.unwrap();
    conn.sessions()
        .create_client(
            client,
            channel,
            scope,
            &NewSession {
                token_hash: sn_services::auth::token_hash(&token),
                expires_at: Utc::now() + Duration::days(1),
                ip: None,
                user_agent: None,
            },
        )
        .await
        .unwrap();
    token
}

#[tokio::test]
async fn новости_сайта_приходят_с_профилем_только_при_включённом_показе() {
    let Some(h) = broadcast_http().await else {
        return;
    };
    let owner = h.owner().await;
    let client = h.client(5_400_001).await;
    let cabinet = session(&h, client, SessionChannel::Cabinet, SessionScope::Full).await;
    news_closed(&h, &cabinet, "news.off").await;

    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, body) = h
        .write(Method::PUT, SITE, &support, json!({ "enabled": true }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    news_closed(&h, &cabinet, "news.off").await;

    turn(&h, Method::PUT, SITE, &owner, true).await;
    assert_eq!(
        profile_news(&h, &cabinet).await,
        json!({ "unread": 0, "card": null })
    );
    let (status, made) = h
        .write(
            Method::POST,
            LIST,
            &owner,
            json!({
                "channel": "site",
                "text": "<b>Новые серверы</b>",
                "audience": { "kind": "all" },
                "site": { "shown": true, "card": true },
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let id = made["id"].as_i64().unwrap();
    let (status, _, sent) = h
        .send(
            Method::POST,
            &format!("{LIST}/{id}/send"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let news = profile_news(&h, &cabinet).await;
    assert_eq!(news["unread"], 1, "{news}");
    assert_eq!(news["card"]["id"], id, "{news}");
    assert_eq!(news["card"]["text"], "<b>Новые серверы</b>", "{news}");

    for (from, to) in [
        ("broadcast_site_clients", "broadcast_site_hidden"),
        ("broadcast_site_hidden", "broadcast_site_clients"),
    ] {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query(&format!("ALTER TABLE {from} RENAME TO {to}"))
            .execute(conn.conn())
            .await
            .unwrap();
        drop(conn);
        let news = profile_news(&h, &cabinet).await;
        assert_eq!(news.is_null(), to == "broadcast_site_hidden", "{news}");
    }

    let mini = session(&h, client, SessionChannel::Miniapp, SessionScope::Full).await;
    assert_eq!(profile_news(&h, &mini).await, Value::Null);
    let view = session(
        &h,
        client,
        SessionChannel::Cabinet,
        SessionScope::SubscriptionView,
    )
    .await;
    assert_eq!(profile_news(&h, &view).await, Value::Null);
    let (status, body) = h.get(NEWS, &view).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, left) = h
        .write(
            Method::POST,
            &format!("{NEWS}/{id}/close"),
            &cabinet,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{left}");
    assert_eq!(left, json!({ "unread": 0 }));
    assert_eq!(
        profile_news(&h, &cabinet).await,
        json!({ "unread": 0, "card": null })
    );
    let (status, feed) = h.get(NEWS, &cabinet).await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    assert_eq!(feed["items"][0]["id"], id, "{feed}");

    turn(&h, Method::PATCH, MODULE, &owner, false).await;
    news_closed(&h, &cabinet, "module.disabled").await;
    turn(&h, Method::PATCH, MODULE, &owner, true).await;
    turn(&h, Method::PUT, SITE, &owner, false).await;
    news_closed(&h, &cabinet, "news.off").await;
    h.db.cleanup().await;
}
