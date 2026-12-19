use super::*;
use sn_domain::traffic::GIB;

#[tokio::test]
async fn выдача_с_пакетом_или_своим_лимитом_не_меняет_тариф() {
    let Some(h) = http().await else { return };
    let admin = h.admin("support@example.com", AdminRole::Support).await;
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    let tariff = h.tariff().await;
    let first = tariff.periods[0].id.0;
    let second = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query("UPDATE tariffs SET traffic_limit_bytes = $1 WHERE id = $2")
            .bind(90 * GIB as i64)
            .bind(tariff.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query_scalar::<_, i64>("INSERT INTO tariff_periods (tariff_id, days, traffic_limit_bytes, sort, price_rub_minor) VALUES ($1, 90, $2, 1, 49900) RETURNING id")
            .bind(tariff.id.0).bind(150 * GIB as i64).fetch_one(conn.conn()).await.unwrap()
    };
    let (_, options) = h.get("/api/admin/clients/grant-options", &admin).await;
    let periods = &options["tariffs"][0]["periods"];
    assert_eq!(periods[0]["traffic_limit_bytes"], 90 * GIB);
    assert_eq!(periods[1]["traffic_limit_bytes"], 150 * GIB);
    for (index, (mut body, days, gb)) in [
        (json!({"period_id": second}), 90, 150),
        (
            json!({"days": 7, "custom_traffic": {"period_id": second}}),
            7,
            150,
        ),
        (
            json!({"days": 11, "custom_traffic": {"gigabytes": 37}}),
            11,
            37,
        ),
        (json!({"days": 10}), 10, 90),
        (json!({"period_id": first}), 90, 90),
    ]
    .into_iter()
    .enumerate()
    {
        let client = h.client(5_201 + index as i64).await;
        body["tariff_id"] = json!(tariff.id.0);
        let path = format!("/api/admin/clients/{}/grant", client.0);
        let (status, result) = h.write(Method::POST, &path, &admin, body).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["days"], days);
        let public = serde_json::from_value(result["order_id"].clone()).unwrap();
        let mut conn = h.services().store().conn().await.unwrap();
        let order = conn.orders().by_public_id(public).await.unwrap();
        drop(conn);
        let outcome = h.services().fulfillment().run(order.id).await.unwrap();
        assert!(
            matches!(
                outcome,
                sn_services::fulfillment::FulfillmentOutcome::Done { .. }
            ),
            "{outcome:?}"
        );
        let (_, card) = h
            .get(&format!("/api/admin/clients/{}", client.0), &admin)
            .await;
        let id = card["subscriptions"][0]["remna"]["user_id"]
            .as_i64()
            .unwrap();
        let user = h.remna.user(sn_domain::ids::RemnaUserId(id)).unwrap();
        assert_eq!(user.traffic_limit_bytes, i64::from(gb) * GIB as i64);
        let expected = order.paid_at.unwrap() + Duration::days(i64::from(days));
        assert!((user.expire_at - expected).num_seconds().abs() <= 1);
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn лимит_нельзя_подменить_для_безлимита_или_готового_срока() {
    let Some(h) = http().await else { return };
    let admin = h.owner().await;
    let tariff = h.tariff().await;
    let client = h.client(5_220).await;
    let path = format!("/api/admin/clients/{}/grant", client.0);
    let mut body =
        json!({"tariff_id": tariff.id.0, "days": 7, "custom_traffic": {"gigabytes": 10}});
    let (status, result) = h.write(Method::POST, &path, &admin, body.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
    assert_eq!(result["error"]["code"], "grant.traffic");
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query("UPDATE tariffs SET traffic_limit_bytes = $1 WHERE id = $2")
            .bind(90 * GIB as i64)
            .bind(tariff.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    for (period, choice) in [
        (None, json!({"gigabytes": 0})),
        (None, json!({"gigabytes": 1_000_001})),
        (None, json!({"period_id": 99999})),
        (Some(tariff.periods[0].id.0), json!({"gigabytes": 10})),
    ] {
        body["period_id"] = json!(period);
        body["custom_traffic"] = choice;
        let (status, result) = h.write(Method::POST, &path, &admin, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
        assert_eq!(result["error"]["code"], "grant.traffic");
    }
    h.db.cleanup().await;
}
