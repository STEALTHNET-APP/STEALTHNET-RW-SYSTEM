use super::*;
use sn_domain::module::ModuleId;

fn tariff_body(category: &Value, offer_new: Option<bool>) -> Value {
    let mut extra = json!({ "max": 2, "monthly": { "usd": 99, "rub": 4900 }, "monthly_stars": 50 });
    if let Some(offer_new) = offer_new {
        extra["offer_new"] = json!(offer_new);
    }
    json!({
        "category_id": category["id"],
        "name": "Стандарт",
        "devices": { "included": 3, "extra": extra },
        "traffic": { "limit_bytes": null, "reset": "no_reset" },
        "squads": [Uuid::from_u128(1)],
        "periods": [{ "days": 30, "prices": { "usd": 299, "rub": 19900 }, "stars": 150 }]
    })
}

#[tokio::test]
async fn выключенное_предложение_доп_устройств_сохраняется_и_не_мешает_их_купить() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    h.services()
        .modules()
        .set_enabled(h.services().store(), ModuleId::Options, true, None)
        .await
        .unwrap();
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    let (status, category) = h
        .write(
            Method::POST,
            "/api/admin/categories",
            &owner,
            json!({ "name": "Основные" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{category}");
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/tariffs",
            &owner,
            tariff_body(&category, Some(false)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["devices"]["extra"]["offer_new"], false, "{created}");
    let id = created["id"].as_i64().unwrap();
    let period = created["periods"][0]["id"].as_i64().unwrap();
    let (status, list) = h.get("/api/admin/tariffs", &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        list["tariffs"][0]["devices"]["extra"]["offer_new"], false,
        "{list}"
    );

    let client = h.client(5_401).await;
    let token = h.client_token(client).await;
    let (status, catalog) = h.get("/api/client/catalog", &token).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(
        catalog["tariffs"][0]["tariff"]["devices"]["extra"]["offer_new"], false,
        "{catalog}"
    );
    let (status, quote) = h
        .write(
            Method::POST,
            "/api/client/quote",
            &token,
            json!({ "tariff_id": id, "period_id": period, "extra_devices": 2 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{quote}");
    assert_eq!(quote["kind"], "new", "{quote}");
    assert_eq!(quote["quote"]["total"]["minor"], 299 + 2 * 99, "{quote}");

    let (status, kept) = h
        .write(
            Method::PUT,
            &format!("/api/admin/tariffs/{id}"),
            &owner,
            tariff_body(&category, None),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(
        kept["devices"]["extra"]["offer_new"], false,
        "без поля в запросе значение прежнее: {kept}"
    );

    let (status, saved) = h
        .write(
            Method::PUT,
            &format!("/api/admin/tariffs/{id}"),
            &owner,
            tariff_body(&category, Some(true)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        saved["devices"]["extra"].get("offer_new").is_none(),
        "{saved}"
    );
    let (_, catalog) = h.get("/api/client/catalog", &token).await;
    assert!(
        catalog["tariffs"][0]["tariff"]["devices"]["extra"]
            .get("offer_new")
            .is_none(),
        "{catalog}"
    );
    h.db.cleanup().await;
}
