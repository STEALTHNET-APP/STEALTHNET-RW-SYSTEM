use super::*;

const EXTRA: &str = "777001:EXTRA-secret-token-abcdefgh";

fn schema() -> Value {
    json!({
        "screens": [
            {
                "id": "s1",
                "name": "Помощь",
                "text": "Пишем здесь\nНомер: {telegram_id}\nНик: @{telegram_username}",
                "rows": [
                    [{"id": "b1", "text": "Документы", "action": {"kind": "screen", "screen": "s2"}}],
                    [{"id": "b2", "text": "Главное меню", "action": {"kind": "menu"}}]
                ]
            },
            {
                "id": "s2",
                "name": "Документы",
                "text": "Документы",
                "rows": [
                    [{"id": "b3", "text": "Правила", "action": {"kind": "url", "url": "@rules_example"}}],
                    [{"id": "b4", "text": "Назад", "action": {"kind": "back"}}]
                ]
            }
        ],
        "entries": {"support": "s1"}
    })
}

#[tokio::test]
async fn экраны_бота_правятся_проверяются_и_публикуются_из_админки() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, missing) = h.get("/api/admin/bot/screens", &owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/multi-bots",
            &owner,
            json!({ "name": "Резерв", "token": EXTRA }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, _) = h.get("/api/admin/bot/screens", &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, view) = h.get("/api/admin/bot/screens?bot=777001", &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["bot_id"], 777_001);
    assert_eq!(view["draft"]["version"], 0);
    assert!(view["live"].is_null());
    assert_eq!(view["environment"]["command"], "support");
    assert_eq!(
        view["environment"]["variables"].as_array().unwrap().len(),
        4
    );
    assert!(!view.to_string().contains("EXTRA-secret"));

    let (status, preview) = h
        .write(
            Method::POST,
            "/api/admin/bot/screens/777001/preview",
            &owner,
            json!({ "schema": schema(), "variant": "no_username" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        preview["screens"][0]["rendered"]["text"],
        "Пишем здесь\nНомер: <code>123456789</code>"
    );
    assert_eq!(
        preview["screens"][1]["rendered"]["rows"][0][0]["target"]["value"],
        "https://t.me/rules_example"
    );

    let (status, saved) = h
        .write(
            Method::PUT,
            "/api/admin/bot/screens/777001/draft",
            &owner,
            json!({ "version": 0, "schema": schema() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["draft"]["version"], 1);
    let (status, stale) = h
        .write(
            Method::PUT,
            "/api/admin/bot/screens/777001/draft",
            &owner,
            json!({ "version": 0, "schema": schema() }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{stale}");
    assert_eq!(stale["error"]["code"], "bot_screens.conflict");

    let (status, live) = h
        .write(
            Method::POST,
            "/api/admin/bot/screens/777001/publish",
            &owner,
            json!({ "version": 1, "rev": 0 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{live}");
    assert_eq!(live["live"]["rev"], 1);
    assert_eq!(live["live"]["enabled"], true);
    assert_eq!(
        live["live"]["schema"]["screens"][1]["rows"][0][0]["action"]["url"],
        "https://t.me/rules_example"
    );

    let mut broken = schema();
    broken["screens"][1]["rows"] = json!([]);
    let (status, saved) = h
        .write(
            Method::PUT,
            "/api/admin/bot/screens/777001/draft",
            &owner,
            json!({ "version": live["draft"]["version"], "schema": broken }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        saved["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["blocking"] == true)
    );
    let (status, refused) = h
        .write(
            Method::POST,
            "/api/admin/bot/screens/777001/publish",
            &owner,
            json!({ "version": saved["draft"]["version"], "rev": 1 }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "bot_screens.invalid");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Экран «Документы»: Тупик"),
        "{refused}"
    );

    let (status, switched) = h
        .write(
            Method::PUT,
            "/api/admin/bot/screens/777001/enabled",
            &owner,
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    assert_eq!(switched["live"]["enabled"], false);
    let (status, off) = h
        .write(
            Method::PUT,
            "/api/admin/bot/screens/off",
            &owner,
            json!({ "off": true, "bot": 777001 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["off"], true);
    let (status, nothing) = h
        .write(
            Method::POST,
            "/api/admin/bot/screens/777001/rollback",
            &owner,
            json!({ "rev": 1 }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{nothing}");
    assert_eq!(nothing["error"]["message"], "Прошлых версий нет");
}
