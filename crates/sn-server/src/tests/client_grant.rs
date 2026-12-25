use super::*;
use sn_domain::ids::{PeriodId, SubscriptionId};
use sn_domain::order::{Order, OrderStatus};
use sn_domain::pricing::QuoteLineKind;
use sn_domain::traffic::{GIB, TrafficReset};
use sn_remnawave::RemnaUser;
use sn_services::fulfillment::FulfillmentOutcome;

fn main_squad(h: &Http) {
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
}

async fn packages(h: &Http) -> (Tariff, PeriodId, PeriodId) {
    let tariff = h.tariff().await;
    let first = tariff.periods[0].id;
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query("UPDATE tariffs SET traffic_limit_bytes = $1 WHERE id = $2")
        .bind(50 * GIB as i64)
        .bind(tariff.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    sqlx::query("UPDATE tariff_periods SET days = 30 WHERE id = $1")
        .bind(first.0)
        .execute(conn.conn())
        .await
        .unwrap();
    let second = sqlx::query_scalar::<_, i64>(
        "INSERT INTO tariff_periods (tariff_id, days, traffic_limit_bytes, sort, price_rub_minor) \
         VALUES ($1, 60, $2, 1, 59900) RETURNING id",
    )
    .bind(tariff.id.0)
    .bind(100 * GIB as i64)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    let tariff = conn.tariffs().get(tariff.id).await.unwrap();
    (tariff, first, PeriodId(second))
}

async fn grant(h: &Http, admin: &str, client: ClientId, body: Value) -> (StatusCode, Value) {
    let path = format!("/api/admin/clients/{}/grant", client.0);
    h.write(Method::POST, &path, admin, body).await
}

async fn deliver(h: &Http, result: &Value) -> (Order, SubscriptionId) {
    let public = serde_json::from_value(result["order_id"].clone()).unwrap();
    let order = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.orders().by_public_id(public).await.unwrap()
    };
    let outcome = h.services().fulfillment().run(order.id).await.unwrap();
    let FulfillmentOutcome::Done {
        subscription_id: Some(subscription),
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    (order, subscription)
}

async fn panel(h: &Http, subscription: SubscriptionId) -> RemnaUser {
    let mut conn = h.services().store().conn().await.unwrap();
    let link = conn
        .subscriptions()
        .get(subscription)
        .await
        .unwrap()
        .remna
        .unwrap();
    h.remna.user(link.user_id).unwrap()
}

fn line_period(order: &Order) -> PeriodId {
    match order.quote.lines[0].kind {
        QuoteLineKind::Period { period_id, .. } => period_id,
        ref other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn выдача_с_пакетом_или_своим_лимитом_не_меняет_тариф() {
    let Some(h) = http().await else { return };
    let admin = h.admin("support@example.com", AdminRole::Support).await;
    main_squad(&h);
    let (tariff, first, second) = packages(&h).await;
    let (_, options) = h.get("/api/admin/clients/grant-options", &admin).await;
    let periods = &options["tariffs"][0]["periods"];
    assert_eq!(periods[0]["traffic_limit_bytes"], 50 * GIB);
    assert_eq!(periods[1]["traffic_limit_bytes"], 100 * GIB);
    let base = tariff.snapshot(tariff.period(first).unwrap());
    for (index, (mut body, days, gb, period)) in [
        (json!({"period_id": second.0}), 60, 100, second),
        (
            json!({"days": 7, "custom_traffic": {"period_id": second.0}}),
            7,
            100,
            second,
        ),
        (
            json!({"days": 11, "custom_traffic": {"gigabytes": 37}}),
            11,
            37,
            first,
        ),
        (json!({"days": 10}), 10, 50, first),
        (json!({"period_id": first.0}), 30, 50, first),
    ]
    .into_iter()
    .enumerate()
    {
        let client = h.client(5_201 + index as i64).await;
        body["tariff_id"] = json!(tariff.id.0);
        let (status, result) = grant(&h, &admin, client, body).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let mut keys: Vec<&String> = result.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["days", "order_id", "plan"], "{result}");
        assert_eq!(result["days"], days);
        assert_eq!(result["plan"], "new");
        let (order, subscription) = deliver(&h, &result).await;
        assert_eq!(line_period(&order), period);
        let snapshot = order.snapshot.clone().unwrap();
        let mut expected = tariff.snapshot(tariff.period(period).unwrap());
        expected.days = days;
        expected.max_extra_devices = 0;
        expected.traffic.limit_bytes = Some(gb * GIB);
        assert_eq!(snapshot, expected);
        assert_eq!(snapshot.devices_included, base.devices_included);
        assert_eq!(snapshot.squads, base.squads);
        assert_eq!(snapshot.traffic.reset, base.traffic.reset);
        let user = panel(&h, subscription).await;
        assert_eq!(user.traffic_limit_bytes, (gb * GIB) as i64);
        assert_eq!(
            user.traffic_limit_strategy,
            TrafficReset::NoReset.strategy()
        );
        assert_eq!(user.hwid_device_limit, Some(3));
        assert_eq!(
            user.active_internal_squads
                .iter()
                .map(|s| s.uuid)
                .collect::<Vec<_>>(),
            [Uuid::from_u128(1)]
        );
        let expected = order.paid_at.unwrap() + Duration::days(i64::from(days));
        assert!((user.expire_at - expected).num_seconds().abs() <= 1);
    }
    let mut conn = h.services().store().conn().await.unwrap();
    assert_eq!(conn.tariffs().get(tariff.id).await.unwrap(), tariff);
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn лимит_нельзя_подменить_для_безлимита_или_готового_срока() {
    let Some(h) = http().await else { return };
    let admin = h.owner().await;
    let reader = h.admin("viewer@example.com", AdminRole::ReadOnly).await;
    main_squad(&h);
    let tariff = h.tariff().await;
    let client = h.client(5_220).await;
    let mut body =
        json!({"tariff_id": tariff.id.0, "days": 7, "custom_traffic": {"gigabytes": 10}});
    let (status, result) = grant(&h, &admin, client, body.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
    assert_eq!(result["error"]["code"], "grant.traffic");
    let (status, result) = grant(
        &h,
        &admin,
        client,
        json!({"tariff_id": tariff.id.0, "days": 7}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let (_, subscription) = deliver(&h, &result).await;
    assert_eq!(panel(&h, subscription).await.traffic_limit_bytes, 0);
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query("UPDATE tariffs SET traffic_limit_bytes = $1 WHERE id = $2")
            .bind(50 * GIB as i64)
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
        (
            Some(tariff.periods[0].id.0),
            json!({"period_id": tariff.periods[0].id.0}),
        ),
    ] {
        body["period_id"] = json!(period);
        body["custom_traffic"] = choice;
        let (status, result) = grant(&h, &admin, client, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
        assert_eq!(result["error"]["code"], "grant.traffic");
    }
    body["period_id"] = Value::Null;
    body["custom_traffic"] = json!({"gigabytes": 10});
    let (status, result) = grant(&h, &reader, client, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{result}");
    for (offset, gb) in [1_u64, 1_000_000].into_iter().enumerate() {
        let other = h.client(5_221 + offset as i64).await;
        body["custom_traffic"] = json!({"gigabytes": gb});
        let (status, result) = grant(&h, &admin, other, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let (_, subscription) = deliver(&h, &result).await;
        let user = panel(&h, subscription).await;
        assert_eq!(user.traffic_limit_bytes, (gb * GIB) as i64);
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn свой_объём_действует_только_на_эту_выдачу() {
    let Some(h) = http().await else { return };
    let admin = h.owner().await;
    main_squad(&h);
    let (tariff, first, _) = packages(&h).await;
    let client = h.client(5_240).await;
    let (status, result) = grant(
        &h,
        &admin,
        client,
        json!({"tariff_id": tariff.id.0, "days": 11, "custom_traffic": {"gigabytes": 37}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let (_, subscription) = deliver(&h, &result).await;
    assert_eq!(
        panel(&h, subscription).await.traffic_limit_bytes,
        (37 * GIB) as i64
    );
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let held = conn.subscriptions().get(subscription).await.unwrap();
        assert_eq!(held.tariff_id, Some(tariff.id));
        assert_eq!(held.autorenew.period_id, None);
    }
    let (_, history) = h
        .get(&format!("/api/admin/clients/{}/history", client.0), &admin)
        .await;
    let granted = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "order" && item["order"]["kind"] == "admin_grant")
        .unwrap_or_else(|| panic!("{history}"));
    assert_eq!(granted["order"]["traffic_limit_bytes"], 37 * GIB);
    let (_, journal) = h
        .get(
            &format!("/api/admin/audit?client={}&action=client.grant", client.0),
            &admin,
        )
        .await;
    let field = journal["items"][0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "traffic_limit_bytes")
        .cloned()
        .unwrap_or_else(|| panic!("{journal}"));
    assert_eq!(field["label"], "Лимит трафика");
    assert_eq!(field["value"], "37\u{a0}ГБ");
    let before = panel(&h, subscription).await;
    let (status, result) = grant(
        &h,
        &admin,
        client,
        json!({"tariff_id": tariff.id.0, "days": 10, "subscription_id": subscription.0}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["plan"], "renewal");
    deliver(&h, &result).await;
    let after = panel(&h, subscription).await;
    assert_eq!(after.traffic_limit_bytes, ((37 + 50) * GIB) as i64);
    assert!(
        (after.expire_at - (before.expire_at + Duration::days(10)))
            .num_seconds()
            .abs()
            <= 1
    );
    let period = tariff.period(first).unwrap();
    let order = {
        let currency = h.services().settings().currency;
        let quote = quote(&QuoteRequest {
            currency,
            tariff: &tariff,
            period_id: first,
            extra_devices: 0,
            sell_extra_devices: true,
            adjustments: &[],
            promotion: None,
            personal: None,
        })
        .unwrap();
        let mut tx = h.services().store().begin().await.unwrap();
        let order = tx
            .orders()
            .create(&NewOrder {
                client_id: client,
                subscription_id: Some(subscription),
                kind: OrderKind::Renewal,
                intent: PurchaseIntent::Subscription {
                    tariff_id: tariff.id,
                    period_id: first,
                    extra_devices: 0,
                    target: None,
                },
                quote,
                snapshot: Some(tariff.snapshot(period)),
            })
            .await
            .unwrap();
        tx.orders()
            .transition(order.id, OrderStatus::Paid)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        order
    };
    let outcome = h.services().fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    assert_eq!(
        panel(&h, subscription).await.traffic_limit_bytes,
        ((37 + 50 + 50) * GIB) as i64
    );
    let (status, result) = grant(
        &h,
        &admin,
        client,
        json!({
            "tariff_id": tariff.id.0, "days": 5, "subscription_id": subscription.0,
            "custom_traffic": {"gigabytes": 20},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    deliver(&h, &result).await;
    assert_eq!(
        panel(&h, subscription).await.traffic_limit_bytes,
        ((37 + 50 + 50 + 20) * GIB) as i64
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn сохранение_тарифа_не_сбрасывает_свой_объём() {
    let Some(h) = http().await else { return };
    let admin = h.owner().await;
    main_squad(&h);
    let (tariff, first, _) = packages(&h).await;
    let mut held = Vec::new();
    for (number, mut body) in [
        (5_250, json!({"period_id": first.0})),
        (
            5_251,
            json!({"days": 11, "custom_traffic": {"gigabytes": 37}}),
        ),
        (5_252, json!({"period_id": first.0})),
    ] {
        let client = h.client(number).await;
        body["tariff_id"] = json!(tariff.id.0);
        let (status, result) = grant(&h, &admin, client, body).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        held.push(deliver(&h, &result).await.1);
    }
    let (status, result) = h
        .write(
            Method::POST,
            &format!("/api/admin/subscriptions/{}/actions/limits", held[2].0),
            &admin,
            json!({"limits": {"traffic_limit_bytes": null}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");

    let mut body = serde_json::to_value(&tariff).unwrap();
    body["traffic"] = json!({"limit_bytes": 80 * GIB, "reset": "month"});
    let (status, saved) = h
        .write(
            Method::PUT,
            &format!("/api/admin/tariffs/{}?apply=true", tariff.id.0),
            &admin,
            body,
        )
        .await;

    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        saved["applied"],
        json!({
            "users": 1, "failed": 0, "squads": false, "traffic": true, "devices": false,
            "external": false, "own_traffic": 2,
        })
    );
    for (subscription, gb, reset) in [
        (held[0], 80, TrafficReset::Month),
        (held[1], 37, TrafficReset::NoReset),
        (held[2], 0, TrafficReset::NoReset),
    ] {
        let user = panel(&h, subscription).await;
        assert_eq!(user.traffic_limit_bytes, (gb * GIB) as i64);
        assert_eq!(user.traffic_limit_strategy, reset.strategy());
    }
    h.db.cleanup().await;
}
