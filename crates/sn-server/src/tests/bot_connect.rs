use super::app_links::{Lines, subscription};
use super::documents::{LIST, page_with, with_web};
use super::*;
use crate::routes::public_app::CONNECT_PATH;
use sn_domain::settings::keys;
use sn_remnawave::fake::Fault;
use std::sync::Mutex;

const LAYOUT: &str = "/api/admin/bot/layout";
const OLD: &str = "/connect?key=https%3A%2F%2Fsub.example.com%2Fshort961&client=happ&lang=ru";

async fn site(h: &Http, url: &str) {
    let mut conn = h.services().store().conn().await.unwrap();
    conn.settings()
        .set(keys::PUBLIC_URL, &json!(url), None)
        .await
        .unwrap();
    drop(conn);
    h.services().reload().await.unwrap();
    h.services().set_remna(Some(h.remna.clone()));
}

async fn switch(h: &Http, owner: &str, on: bool) -> (StatusCode, Value) {
    let reply = h
        .write(
            Method::PUT,
            LAYOUT,
            owner,
            json!({ "connect": { "on": on } }),
        )
        .await;
    h.services().set_remna(Some(h.remna.clone()));
    reply
}

async fn ask(h: &Http, body: Value) -> (StatusCode, HeaderMap, Value) {
    h.send(Method::POST, CONNECT_PATH, None, Some(body)).await
}

#[tokio::test]
async fn подключение_включается_только_при_адресе_с_https() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (_, view) = h.get(LAYOUT, &owner).await;
    assert_eq!(view["connect"]["on"], false);
    assert_eq!(view["connect"]["picks"], Value::Null);
    assert!(
        view["connect"]["off"]
            .as_str()
            .unwrap()
            .contains("Не задан адрес сервиса")
    );
    assert_eq!(view["screens"][2]["key"], "connect");
    assert_eq!(view["screens"][2]["title"], "Подключение");
    let (status, body) = switch(&h, &owner, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "bot_layout.invalid");

    site(&h, "http://vpn.example.com").await;
    let (status, body) = switch(&h, &owner, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("нет https"),
        "{body}"
    );

    site(&h, "https://vpn.example.com").await;
    let (status, body) = switch(&h, &owner, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["connect"]["on"], true);
    assert_eq!(body["connect"]["off"], Value::Null);
    let ios = &body["connect"]["platforms"][0];
    assert_eq!(ios["platform"], "ios");
    assert_eq!(ios["phone"], true);
    assert_eq!(ios["apps"][0]["name"], "Happ");
    assert_eq!(ios["apps"][0]["auto"], true);
    let sub = &body["screens"][1]["slots"][0];
    assert_eq!(sub["key"], "sub.btn.connect");
    assert_eq!(sub["text"], "Подключиться");
    assert_eq!(sub["kind"], "callback");
    let auto = &body["screens"][2]["slots"][0];
    assert_eq!(auto["text"], "Автоподключение {app}");

    let (status, body) = h
        .write(
            Method::PUT,
            LAYOUT,
            &owner,
            json!({ "connect": { "on": true, "apps": { "ios": ["happ", "gone"] } } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["connect"]["picks"], json!({ "ios": ["happ"] }));
    let (_, kept) = h
        .write(Method::PUT, LAYOUT, &owner, json!({ "hidden": {} }))
        .await;
    assert_eq!(kept["connect"]["picks"], json!({ "ios": ["happ"] }));

    let mut conn = h.services().store().conn().await.unwrap();
    let details: Vec<Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'settings.bot_layout' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    drop(conn);
    assert_eq!(details.len(), 2);
    assert_eq!(details[0]["bot_connect"], true);
    assert_eq!(details[1]["bot_connect_apps"], json!({ "ios": ["happ"] }));
    h.db.cleanup().await;
}

#[tokio::test]
async fn прежний_адрес_перехода_работает_только_при_включённом_подключении() {
    let Some((h, dir)) = with_web().await else {
        return;
    };
    let owner = h.owner().await;
    site(&h, "https://vpn.example.com").await;
    let (status, headers, _) = page_with(&h, OLD, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!headers.contains_key(header::LOCATION));

    let (status, body) = switch(&h, &owner, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for path in [OLD.to_string(), OLD.replace("/connect?", "/connect/?")] {
        let (status, headers, body) = page_with(&h, &path, &[]).await;
        assert_eq!(status, StatusCode::TEMPORARY_REDIRECT, "{path}");
        assert_eq!(
            headers[header::LOCATION],
            "/open-app#key=https%3A%2F%2Fsub.example.com%2Fshort961&client=happ&lang=ru"
        );
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
        assert!(!body.contains("short961"), "{body}");
    }
    for path in ["/connect", "/connect?client=happ", "/connect/how?key=1"] {
        let (status, headers, _) = page_with(&h, path, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(!headers.contains_key(header::LOCATION), "{path}");
    }

    let (status, body) = h
        .write(
            Method::POST,
            LIST,
            &owner,
            json!({ "kind": "page", "title": "Как подключиться", "path": "connect", "body_ru": "<p>Своя страница</p>" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = page_with(&h, "/connect", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Своя страница"), "{body}");
    let (status, headers, _) = page_with(&h, OLD, &[]).await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/open-app#")
    );
    switch(&h, &owner, false).await;
    let (status, _, body) = page_with(&h, OLD, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Своя страница"), "{body}");
    h.db.cleanup().await;
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn страница_перехода_получает_ссылки_по_коду_и_на_языке_клиента() {
    let Some(h) = http().await else { return };
    let client = h.client(5_093_118_962).await;
    subscription(&h, client, 962).await;
    let (status, headers, body) = ask(&h, json!({ "key": "short962" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(body["locale"], "ru");
    assert_eq!(body["subscription_url"], "https://sub.example.com/short962");
    assert_eq!(
        body["apps"]["ios"][0]["link"],
        "happ://add/https://sub.example.com/short962"
    );
    assert_eq!(
        body["apps"]["windows"][0]["link"],
        "hiddify://import/https://sub.example.com/short962"
    );
    let (status, _, again) = ask(&h, json!({ "key": "short962" })).await;
    assert_eq!((status, &again), (StatusCode::OK, &body));

    let (status, _, foreign) =
        ask(&h, json!({ "key": "https://evil.example/short962", "link": "happ://add/https://evil.example" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(foreign, body);
    let (status, _, refused) = ask(&h, json!({ "key": "https://evil.example/other" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused["error"]["code"], "connect_link.expired");
    assert_eq!(
        refused["error"]["message"],
        "Ссылка устарела. Получите новую в боте или в кабинете"
    );
    assert!(!refused.to_string().contains("evil"), "{refused}");
    let (status, _, _) = ask(&h, json!({})).await;
    assert!(status.is_client_error());

    h.remna.fail_on("get_user", Fault::Redirected);
    let (status, _, down) = ask(&h, json!({ "key": "short962" })).await;
    assert!(status.is_server_error(), "{down}");
    assert_eq!(
        down["error"]["message"],
        "Сервис VPN сейчас недоступен. Попробуйте через несколько минут."
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn переходов_с_одного_адреса_не_больше_ста_двадцати_в_минуту() {
    let Some(h) = http().await else { return };
    for _ in 0..120 {
        let hit = h
            .services()
            .limits()
            .hit_ip(
                sn_services::limits::rules::CONNECT_LINK_IP,
                Some("203.0.113.9"),
            )
            .await;
        assert!(hit.is_ok());
    }
    let hit = h
        .services()
        .limits()
        .hit_ip(
            sn_services::limits::rules::CONNECT_LINK_IP,
            Some("203.0.113.9"),
        )
        .await;
    assert!(hit.is_err());
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключ_подписки_не_попадает_в_журнал() {
    let Some((h, dir)) = with_web().await else {
        return;
    };
    let owner = h.owner().await;
    site(&h, "https://vpn.example.com").await;
    switch(&h, &owner, true).await;
    let client = h.client(5_093_118_961).await;
    subscription(&h, client, 961).await;
    let lines = Arc::new(Mutex::new(Vec::new()));
    let second = tracing::Dispatch::new(Lines(Arc::default()));
    let journal = tracing::Dispatch::new(Lines(lines.clone()));
    let guard = tracing::dispatcher::set_default(&journal);
    assert_eq!(
        page_with(&h, OLD, &[]).await.0,
        StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        ask(&h, json!({ "key": "short961" })).await.0,
        StatusCode::OK
    );
    assert_eq!(
        ask(&h, json!({ "key": "gone961" })).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    h.remna.fail_on("get_user", Fault::Unavailable);
    assert!(
        ask(&h, json!({ "key": "short961" }))
            .await
            .0
            .is_server_error()
    );
    drop(guard);
    drop(second);
    let lines = lines.lock().unwrap().clone();
    assert!(
        lines.iter().any(|line| line.contains(CONNECT_PATH)),
        "журнал не собран: {lines:?}"
    );
    for line in &lines {
        for secret in ["short961", "gone961", "sub.example.com", "happ://"] {
            assert!(!line.contains(secret), "{secret}: {line}");
        }
    }
    h.db.cleanup().await;
    std::fs::remove_dir_all(dir).ok();
}
