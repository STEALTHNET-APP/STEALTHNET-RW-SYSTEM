use super::module_hooks::{Installed, install_manifest, manifest_with};
use super::*;
use axum::extract::State;
use axum::response::IntoResponse;
use sn_store::SessionChannel;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct Quests {
    seen: Arc<Mutex<Vec<(String, Value)>>>,
    answers: Arc<Mutex<HashMap<i64, Value>>>,
    slow: Arc<Mutex<Duration>>,
}

impl Quests {
    fn say(&self, client: ClientId, answer: Value) {
        self.answers.lock().unwrap().insert(client.0, answer);
    }

    fn asked(&self) -> Vec<Value> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|(path, _)| path == "/cabinet/status")
            .map(|(_, body)| body.clone())
            .collect()
    }
}

async fn answer(
    State(quests): State<Quests>,
    uri: axum::http::Uri,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let client = body["data"]["client_id"].as_i64().unwrap_or_default();
    quests
        .seen
        .lock()
        .unwrap()
        .push((uri.path().to_string(), body));
    if uri.path() != "/cabinet/status" {
        return axum::Json(json!({ "url": "https://quests.example/" })).into_response();
    }
    let slow = *quests.slow.lock().unwrap();
    tokio::time::sleep(slow).await;
    match quests.answers.lock().unwrap().get(&client) {
        Some(Value::String(raw)) => raw.clone().into_response(),
        Some(answer) => axum::Json(answer.clone()).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn install(h: &Http, owner: &str, status: bool) -> (Installed, Quests) {
    let quests = Quests::default();
    let app = axum::Router::new()
        .fallback(answer)
        .with_state(quests.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let rights = ["clients_read", "marketing"];
    let mut manifest = manifest_with(port, &rights);
    if status {
        manifest["cabinet"]["status_path"] = json!("/cabinet/status");
    }
    (install_manifest(h, owner, &manifest, &rights).await, quests)
}

async fn enter(h: &Http, client: ClientId) -> String {
    h.services()
        .auth()
        .client_session_for(client, SessionChannel::Miniapp, &Default::default(), false)
        .await
        .unwrap()
        .token
}

async fn call(h: &Http, token: &str, method: Method, path: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn status(h: &Http, token: &str) -> Value {
    let (code, body) = call(h, token, Method::GET, "/api/client/modules/game/status").await;
    assert_eq!(code, StatusCode::OK, "{body}");
    body
}

async fn list(h: &Http, token: &str) -> Value {
    let (code, body) = call(h, token, Method::GET, "/api/client/modules").await;
    assert_eq!(code, StatusCode::OK, "{body}");
    body["items"].clone()
}

fn plain() -> Value {
    json!({ "visible": true, "label": null, "status": null, "progress": null })
}

#[tokio::test]
async fn модуль_без_статуса_работает_как_раньше_и_запросов_не_получает() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (_installed, quests) = install(&h, &owner, false).await;
    let token = enter(&h, h.client(5_093_118_424).await).await;
    assert_eq!(
        list(&h, &token).await,
        json!([{ "module": "game", "button": "Игра", "icon": "trophy" }])
    );
    assert_eq!(status(&h, &token).await, plain());
    assert!(quests.seen.lock().unwrap().is_empty());
    let (_, view) = h.get("/api/admin/settings/miniapp", &owner).await;
    assert_eq!(
        view["modules"],
        json!([{ "module": "game", "button": "Игра", "icon": "trophy", "off": null }])
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn статус_свой_у_каждого_клиента_и_сбрасывается_после_открытия() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (_installed, quests) = install(&h, &owner, true).await;
    let (_, view) = h.get("/api/admin/settings/miniapp", &owner).await;
    assert_eq!(view["modules"][0]["asks"], true);

    let first = h.client(5_093_118_424).await;
    let second = h.client(5_093_118_425).await;
    let (mine, other) = (enter(&h, first).await, enter(&h, second).await);
    let full = json!({ "visible": true, "label": "Задания", "status": "Есть приз", "progress": { "value": 3, "max": 5 } });
    quests.say(first, full.clone());
    quests.say(second, json!({ "progress": { "value": 1, "max": 5 } }));

    let before = list(&h, &mine).await;
    assert_eq!(
        before,
        json!([{ "module": "game", "button": "Игра", "icon": "trophy", "asks": true }]),
        "список не ждёт модуль"
    );
    assert!(quests.asked().is_empty());

    let together = futures_util::future::join_all((0..4).map(|_| status(&h, &mine))).await;
    assert!(together.iter().all(|card| *card == full), "{together:?}");
    let asked = quests.asked();
    assert_eq!(asked.len(), 1, "одновременные запросы идут одним");
    assert_eq!(asked[0]["type"], "cabinet_status");
    assert_eq!(asked[0]["module"], "game");
    assert_eq!(
        asked[0]["data"],
        json!({ "client_id": first, "locale": "ru", "place": "miniapp" })
    );
    assert_eq!(list(&h, &mine).await[0]["card"], full);
    assert_eq!(list(&h, &other).await[0].get("card"), None);
    let theirs = status(&h, &other).await;
    assert_eq!(theirs["progress"], json!({ "value": 1, "max": 5 }));
    assert_eq!(theirs["label"], Value::Null);

    quests.say(first, json!({ "visible": false }));
    assert_eq!(status(&h, &mine).await, full, "минуту ответ из памяти");
    assert_eq!(quests.asked().len(), 2);
    let (code, opened) = call(&h, &mine, Method::POST, "/api/client/modules/game/open").await;
    assert_eq!(code, StatusCode::OK, "{opened}");
    assert_eq!(list(&h, &mine).await[0].get("card"), None);
    assert_eq!(status(&h, &mine).await["visible"], false);
    assert_eq!(quests.asked().len(), 3);
    let (code, _) = call(&h, &mine, Method::POST, "/api/client/modules/game/open").await;
    assert_eq!(code, StatusCode::OK, "скрытая кнопка доступ не закрывает");
    assert!(list(&h, &other).await[0]["card"].is_object());

    let (code, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/languages",
            &owner,
            json!({ "english": true, "default": "ru" }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    h.services()
        .clients()
        .set_locale(second, sn_domain::client::Locale::En)
        .await
        .unwrap();
    status(&h, &other).await;
    assert_eq!(quests.asked().last().unwrap()["data"]["locale"], "en");
    h.db.cleanup().await;
}

#[tokio::test]
async fn сбой_мусор_и_тишина_модуля_оставляют_обычную_кнопку() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (_installed, quests) = install(&h, &owner, true).await;
    for (id, answer) in [
        (1, json!("это не JSON")),
        (2, json!({ "status": "<b>3 из 5</b>" })),
        (3, json!({ "visible": false, "label": "я".repeat(33) })),
        (4, json!({ "progress": { "value": 9, "max": 5 } })),
        (5, Value::String("x".repeat(70 * 1024))),
    ] {
        let client = h.client(5_093_118_500 + id).await;
        let token = enter(&h, client).await;
        quests.say(client, answer.clone());
        assert_eq!(status(&h, &token).await, plain(), "{id}");
    }
    let silent = enter(&h, h.client(5_093_118_600).await).await;
    assert_eq!(status(&h, &silent).await, plain(), "код 500");
    let asked = quests.asked().len();
    assert_eq!(status(&h, &silent).await, plain());
    assert_eq!(quests.asked().len(), asked, "сбой тоже помнится");

    let late = h.client(5_093_118_601).await;
    let token = enter(&h, late).await;
    quests.say(late, json!({ "visible": false }));
    *quests.slow.lock().unwrap() = Duration::from_secs(5);
    let started = Instant::now();
    assert_eq!(status(&h, &token).await, plain());
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(1400), "{waited:?}");
    assert!(waited < Duration::from_secs(4), "{waited:?}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn у_выключенного_модуля_нет_ни_кнопки_ни_статуса() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (_installed, quests) = install(&h, &owner, true).await;
    let client = h.client(5_093_118_424).await;
    let token = enter(&h, client).await;
    quests.say(client, json!({ "status": "3 из 5" }));
    assert_eq!(status(&h, &token).await["status"], "3 из 5");
    let (code, body) = h
        .write(
            Method::PATCH,
            "/api/admin/ext-modules/game",
            &owner,
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(list(&h, &token).await, json!([]));
    for module in ["game", "none"] {
        let path = format!("/api/client/modules/{module}/status");
        let (code, body) = call(&h, &token, Method::GET, &path).await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{body}");
    }
    let (code, _) = call(&h, "чужой", Method::GET, "/api/client/modules/game/status").await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
    assert_eq!(quests.asked().len(), 1);
    h.db.cleanup().await;
}
