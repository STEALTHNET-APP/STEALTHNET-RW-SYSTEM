use super::app_links::{Lines, mini, subscription};
use super::*;
use crate::routes::public_app::DEVICE_PATH;
use sn_domain::ids::SubscriptionId;
use sn_remnawave::fake::Fault;
use std::sync::Mutex;

fn path(id: SubscriptionId) -> String {
    format!("/api/client/subscriptions/{}/device-link", id.0)
}

async fn open(h: &Http, token: &str) -> (StatusCode, HeaderMap, Value) {
    h.send(
        Method::POST,
        DEVICE_PATH,
        None,
        Some(json!({ "token": token })),
    )
    .await
}

#[tokio::test]
async fn страница_другого_устройства_не_показывает_лишнего() {
    let Some(h) = http().await else { return };
    let client = h.client(5_093_119_101).await;
    let id = subscription(&h, client, 9101).await;
    let token = mini(&h, client).await;
    let (status, _, _) = h.send(Method::POST, &path(id), None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let stranger = h.client(5_093_119_102).await;
    let foreign = mini(&h, stranger).await;
    for method in [Method::GET, Method::POST, Method::DELETE] {
        let (status, body) = h.write(method, &path(id), &foreign, json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }

    let (status, headers, issued) = h
        .send(Method::POST, &path(id), Some(&token), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(!issued.to_string().contains("sub.example.com"), "{issued}");
    let link = issued["path"]
        .as_str()
        .unwrap()
        .strip_prefix("/open-app#")
        .unwrap()
        .to_string();
    let (_, active) = h.get(&path(id), &token).await;
    assert_eq!(active["until"], issued["expires_at"]);

    let (status, headers, page) = open(&h, &link).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let mut names: Vec<&str> = page
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "expires_at",
            "happ_link",
            "link_expires_at",
            "locale",
            "state",
            "subscription_url",
            "tariff",
        ]
    );
    assert_eq!(page["state"], "ready");
    assert_eq!(
        page["subscription_url"],
        "https://sub.example.com/short9101"
    );

    let (status, body) = h.write(Method::DELETE, &path(id), &token, json!({})).await;
    assert_eq!((status, &body["removed"]), (StatusCode::OK, &json!(1)));
    let (status, _, body) = open(&h, &link).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "device_link.expired");
    let (status, _, _) = h.send(Method::GET, DEVICE_PATH, None, None).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    h.db.cleanup().await;
}

#[tokio::test]
async fn ссылка_для_устройства_не_попадает_в_журнал() {
    let Some(h) = http().await else { return };
    let client = h.client(5_093_119_103).await;
    let id = subscription(&h, client, 9103).await;
    let token = mini(&h, client).await;
    let lines = Arc::new(Mutex::new(Vec::new()));
    let second = tracing::Dispatch::new(Lines(Arc::default()));
    let journal = tracing::Dispatch::new(Lines(lines.clone()));
    let guard = tracing::dispatcher::set_default(&journal);
    let (_, issued) = h.write(Method::POST, &path(id), &token, json!({})).await;
    let link = issued["path"].as_str().unwrap()["/open-app#".len()..].to_string();
    assert_eq!(open(&h, &link).await.0, StatusCode::OK);
    h.remna.fail_on("get_user", Fault::Unavailable);
    assert!(open(&h, &link).await.0.is_server_error());
    h.write(Method::DELETE, &path(id), &token, json!({})).await;
    assert_eq!(open(&h, &link).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    drop(guard);
    drop(second);
    let lines = lines.lock().unwrap().clone();
    assert!(
        lines.iter().any(|line| line.contains(DEVICE_PATH)),
        "журнал не собран: {lines:?}"
    );
    for line in &lines {
        for secret in [link.as_str(), "short9103", "sub.example.com"] {
            assert!(!line.contains(secret), "{secret}: {line}");
        }
    }
    h.db.cleanup().await;
}
