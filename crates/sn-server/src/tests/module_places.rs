use super::module_hooks::{install_game, spawn_game};
use super::*;

const LAYOUT: &str = "/api/admin/settings/miniapp";

async fn save(h: &Http, owner: &str, body: Value) -> (StatusCode, Value) {
    h.write(Method::PUT, LAYOUT, owner, body).await
}

async fn view(h: &Http, owner: &str) -> Value {
    let (status, body) = h.get(LAYOUT, owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn site(h: &Http) -> Value {
    let (status, _, body) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["miniapp"].clone()
}

fn layout() -> Value {
    json!({
        "module_tabs": true,
        "home": [{ "kind": "sections", "items": [{ "to": "module:game", "on": false }] }],
        "tabs": [
            { "std": "home" }, { "std": "plans" },
            { "to": "module:game", "label": { "ru": "Бонусы" } }, { "std": "profile" }
        ],
        "profile": [{ "kind": "links", "items": [{ "to": "module:game", "icon": "gift" }] }]
    })
}

async fn open(
    h: &Http,
    client: ClientId,
    channel: sn_store::SessionChannel,
    body: Value,
) -> StatusCode {
    let token = h
        .services()
        .auth()
        .client_session_for(client, channel, &Default::default(), false)
        .await
        .unwrap()
        .token;
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/client/modules/game/open")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    router(h.state.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn место_модуля_переживает_выключение_удаление_и_возврат() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (port, seen) = spawn_game().await;
    assert_eq!(view(&h, &owner).await["modules"], json!([]));
    let installed = install_game(&h, &owner, port).await;

    let before = view(&h, &owner).await;
    assert_eq!(
        before["modules"],
        json!([{ "module": "game", "button": "Игра", "icon": "trophy", "off": null }])
    );
    assert_eq!(site(&h).await, Value::Null, "без правок вид прежний");

    let (status, saved) = save(&h, &owner, layout()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let public = site(&h).await;
    assert_eq!(public["tabs"][2]["to"], "module:game", "{public}");
    let text = public["home"].to_string();
    assert!(
        text.contains(r#"{"on":false,"to":"module:game"}"#),
        "{text}"
    );

    let client = h.client(5_093_118_424).await;
    for (channel, body, back) in [
        (
            sn_store::SessionChannel::Cabinet,
            json!({ "from": "profile" }),
            "/cabinet",
        ),
        (sn_store::SessionChannel::Miniapp, json!({}), "/app"),
        (
            sn_store::SessionChannel::Miniapp,
            json!({ "from": "profile" }),
            "/app/profile",
        ),
    ] {
        assert_eq!(open(&h, client, channel, body).await, StatusCode::OK);
        let (_, _, raw) = seen.last();
        let raw: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(raw["data"]["back"], back, "{raw}");
    }

    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/ext-modules/game",
            &owner,
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let off = view(&h, &owner).await;
    assert_eq!(off["modules"][0]["off"], "Модуль выключен", "{off}");
    for part in ["home", "tabs", "profile"] {
        assert_eq!(off[part], saved[part], "место сохраняется");
    }

    let mut conn = h.db.store.conn().await.unwrap();
    sqlx::query("DELETE FROM ext_modules WHERE id = 'game'")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let gone = view(&h, &owner).await;
    assert_eq!(gone["modules"], json!([]), "{gone}");
    assert_eq!(gone["tabs"], saved["tabs"]);
    let mut again = layout();
    again["header"] = json!({ "balance": false });
    let (status, body) = save(&h, &owner, again).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    drop(installed);
    h.db.cleanup().await;
}

#[tokio::test]
async fn вкладка_админки_до_обновления_не_убирает_модули_из_меню() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let old = json!({ "tabs": [{ "std": "home" }, { "std": "plans" }, { "std": "profile" }] });
    let (status, body) = save(&h, &owner, old.clone()).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "без модулей в меню всё как раньше: {body}"
    );
    let (status, body) = save(&h, &owner, layout()).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = save(&h, &owner, old.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "miniapp.outdated");
    assert_eq!(view(&h, &owner).await["tabs"][2]["to"], "module:game");

    let mut fresh = old;
    fresh["module_tabs"] = json!(true);
    let (status, body) = save(&h, &owner, fresh).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tabs"].as_array().unwrap().len(), 3);
    h.db.cleanup().await;
}
