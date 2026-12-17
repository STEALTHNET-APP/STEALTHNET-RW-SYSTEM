use super::*;
use sn_remnawave::models::{InternalSquad, SquadInfo};

const OPTIONS: &str = "/api/admin/m/limits/options";
const RULES: &str = "/api/admin/m/limits/rules";

async fn category(h: &Http, owner: &str, name: &str) -> i64 {
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/categories",
            owner,
            json!({ "name": name }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["id"].as_i64().unwrap()
}

async fn tariff(h: &Http, owner: &str, category: i64, name: &str, on_sale: bool) -> i64 {
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/tariffs",
            owner,
            json!({
                "category_id": category,
                "name": name,
                "on_sale": on_sale,
                "devices": { "included": 1, "extra": null },
                "traffic": { "limit_bytes": null, "reset": "no_reset" },
                "squads": [Uuid::from_u128(1)],
                "periods": [{ "days": 30, "prices": { "usd": 299, "rub": 19900 }, "stars": 150 }]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["id"].as_i64().unwrap()
}

#[tokio::test]
async fn правило_трафика_сохраняет_тарифы_и_своё_сообщение() {
    let Some(h) = admin_access::access_http().await else {
        return;
    };
    h.services().set_remna(Some(h.remna.clone()));
    let owner = h.owner().await;
    admin_access::enable(&h, &owner, &["limits"]).await;
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    let usual = category(&h, &owner, "Обычные").await;
    let family = category(&h, &owner, "Семейные").await;
    let first = tariff(&h, &owner, usual, "Стандарт", true).await;
    let hidden = tariff(&h, &owner, family, "Большой", false).await;
    let twin = tariff(&h, &owner, family, "Стандарт", true).await;

    let (status, options) = h.get(OPTIONS, &owner).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    let listed: Vec<(i64, &str, &str, bool)> = options["tariffs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["id"].as_i64().unwrap(),
                t["name"].as_str().unwrap(),
                t["category"].as_str().unwrap(),
                t["on_sale"].as_bool().unwrap(),
            )
        })
        .filter(|(id, ..)| [first, hidden, twin].contains(id))
        .collect();
    assert_eq!(
        listed,
        [
            (first, "Стандарт", "Обычные", true),
            (hidden, "Большой", "Семейные", false),
            (twin, "Стандарт", "Семейные", true),
        ]
    );
    let names = |text: &Value| -> Vec<String> {
        text["vars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap().to_string())
            .collect()
    };
    let warning = &options["texts"]["warning"];
    assert_eq!(warning["title"], "Превышен порог трафика");
    assert!(warning["ru"].as_str().unwrap().contains("{used}"));
    assert!(warning["en"].as_str().unwrap().contains("{used}"));
    assert_eq!(
        names(warning),
        [
            "when",
            "used",
            "limit",
            "per",
            "tariff",
            "sub_index",
            "id",
            "user"
        ]
    );
    assert_eq!(
        names(&options["texts"]["restricted"]),
        [
            "when",
            "used",
            "limit",
            "per",
            "until",
            "tariff",
            "sub_index",
            "id",
            "user"
        ]
    );
    assert_eq!(options["english"], false);
    assert_eq!(options["message_max"], 3500);

    let (status, saved) = h
        .write(
            Method::PUT,
            "/api/admin/bot/content",
            &owner,
            json!({ "texts": { "notify.traffic_warning": "Общий: {used} из {limit}" } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, options) = h.get(OPTIONS, &owner).await;
    assert_eq!(
        options["texts"]["warning"]["ru"],
        "Общий: {used} из {limit}"
    );

    let rule = |tariffs: Value, message: Value| {
        json!({
            "audience": "paid", "traffic": "unlimited", "tariff_ids": tariffs,
            "period": "day", "limit_gb": 50, "warn": true, "alert": false,
            "restriction": "none", "message": message
        })
    };
    let text = "{user}, на тарифе можно <b>{limit}</b> {per}";
    let (status, made) = h
        .write(
            Method::POST,
            RULES,
            &owner,
            rule(json!([hidden, first]), json!(text)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["tariff_ids"], json!([hidden, first]));
    assert_eq!(made["audience"], "all");
    assert_eq!(made["message"], text);
    assert!(made["message_en"].is_null());
    assert_eq!(made["group"], "Тарифы «Большой», «Стандарт» (Обычные)");
    assert_eq!(
        made["tariffs"],
        json!([
            { "id": hidden, "name": "Большой", "category": "Семейные", "deleted": false },
            { "id": first, "name": "Стандарт", "category": "Обычные", "deleted": false }
        ])
    );
    let (_, list) = h.get(RULES, &owner).await;
    assert_eq!(list[0]["description"], made["description"]);
    assert_eq!(list[0]["message"], text);

    for (tariffs, message, expected) in [
        (
            json!([first]),
            json!("Пауза до {until}"),
            "Сообщение клиенту: подстановки {until} здесь нет",
        ),
        (json!([i64::MAX]), json!(null), "тарифа больше нет"),
    ] {
        let (status, body) = h
            .write(Method::POST, RULES, &owner, rule(tariffs, message))
            .await;
        assert!(status.is_client_error(), "{status}: {body}");
        assert!(body.to_string().contains(expected), "{body}");
    }

    let path = format!("{RULES}/{}", made["id"]);
    let (status, plain) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({
                "audience": "paid", "traffic": "unlimited", "period": "week",
                "limit_gb": 300, "warn": true, "restriction": "none"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    assert_eq!(plain["tariff_ids"], json!([]));
    assert!(plain["message"].is_null());
    assert_eq!(plain["group"], "Платные без лимита трафика");

    let support = h
        .admin("support-limits@example.com", AdminRole::Support)
        .await;
    let (status, _) = h.get(OPTIONS, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    h.db.cleanup().await;
}

#[tokio::test]
async fn правило_для_выбранных_клиентов_срок_меры_и_список_не_трогать() {
    let Some(h) = admin_access::access_http().await else {
        return;
    };
    let owner = h.owner().await;
    admin_access::enable(&h, &owner, &["limits"]).await;
    let first = h.client(9_101).await.0;
    let second = h.client(9_102).await.0;

    let (_, options) = h.get(OPTIONS, &owner).await;
    assert_eq!(options["hold_hours_max"], 720);
    assert_eq!(options["clients_max"], 1000);

    let rule = |clients: Value, hours: Value| {
        json!({
            "audience": "clients", "traffic": "any", "client_ids": clients, "period": "week", "limit_gb": 100,
            "warn": true, "alert": true, "restriction": "disable", "hold_hours": hours
        })
    };
    let (status, made) = h
        .write(
            Method::POST,
            RULES,
            &owner,
            rule(json!([second, first]), json!(72)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["audience"], "clients");
    assert_eq!(made["hold_hours"], 72);
    assert_eq!(made["group"], "Выбранные клиенты (2)");
    let (_, list) = h.get(RULES, &owner).await;
    let mut shown: Vec<i64> = list[0]["clients"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            assert_eq!(c["client"]["client_id"], c["id"]);
            c["id"].as_i64().unwrap()
        })
        .collect();
    shown.sort_unstable();
    assert_eq!(shown, [first, second]);

    for (clients, hours, expected) in [
        (json!([]), json!(72), "хотя бы одного клиента"),
        (json!([first]), json!(0), "от 1 до 720"),
        (json!([first]), json!(721), "от 1 до 720"),
        (json!([i64::MAX]), json!(null), "клиента больше нет"),
    ] {
        let (status, body) = h
            .write(Method::POST, RULES, &owner, rule(clients, hours))
            .await;
        assert!(status.is_client_error(), "{status}: {body}");
        assert!(body.to_string().contains(expected), "{body}");
    }

    let path = format!("{RULES}/{}", made["id"]);
    let (status, plain) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({
                "audience": "all", "traffic": "any", "period": "day",
                "limit_gb": 300, "warn": true, "restriction": "disable"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    assert_eq!(plain["client_ids"], json!([]));
    assert_eq!(plain["clients"], json!([]));
    assert!(plain["hold_hours"].is_null());

    const SKIPS: &str = "/api/admin/m/limits/skips";
    const CONFIG: &str = "/api/admin/modules/limits/config";
    let (status, empty) = h.get(SKIPS, &owner).await;
    assert_eq!((status, empty), (StatusCode::OK, json!([])));
    let (status, saved) = h
        .write(
            Method::PUT,
            CONFIG,
            &owner,
            json!({ "config": { "skip": format!("{first}, {second}") } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, skips) = h.get(SKIPS, &owner).await;
    assert_eq!(skips.as_array().unwrap().len(), 2, "{skips}");
    assert_eq!(skips[0]["client"]["client_id"], skips[0]["id"]);
    assert_eq!(skips[0]["holds"], json!([]));
    let (status, _) = h
        .write(
            Method::PUT,
            CONFIG,
            &owner,
            json!({ "config": { "quota_minutes": "5" }, "clear": [] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, kept) = h.get(SKIPS, &owner).await;
    assert_eq!(kept, skips, "частота проверки не стирает список");
    let (status, refused) = h
        .write(
            Method::PUT,
            CONFIG,
            &owner,
            json!({ "config": { "skip": "@ivan" } }),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {refused}");
    let (status, _) = h
        .write(
            Method::PUT,
            CONFIG,
            &owner,
            json!({ "config": { "skip": null } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h.get(SKIPS, &owner).await.1, json!([]));
    let minutes: Option<String> = {
        let mut conn = h.db.store.conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT config->>'quota_minutes' FROM module_states WHERE module = 'limits'",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(
        minutes.as_deref(),
        Some("5"),
        "список не стирает частоту проверки"
    );

    let support = h
        .admin("support-skips@example.com", AdminRole::Support)
        .await;
    assert_eq!(h.get(SKIPS, &support).await.0, StatusCode::FORBIDDEN);
    h.db.cleanup().await;
}
