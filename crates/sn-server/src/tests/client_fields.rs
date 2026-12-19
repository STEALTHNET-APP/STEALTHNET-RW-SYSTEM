use super::*;
use sn_domain::ids::CategoryId;
use sn_domain::tariff::{DeviceDiscount, ExtraDevices, TrafficAddon, TrafficLeftover, TrafficPack};
use sn_domain::traffic::{GIB, TrafficReset};
use sn_remnawave::{ExternalSquad, ExternalSquadInfo};
use sn_services::Actor;

const NOTE: &str = "Служебно: проверить оплату 7f3a";

#[tokio::test]
async fn клиент_получает_о_себе_только_открытые_поля() {
    let Some(h) = http().await else {
        return;
    };
    let client = h.client(5_301).await;
    h.services()
        .clients()
        .set_note(client, Some(NOTE), Actor::System)
        .await
        .unwrap();
    let token = h.client_token(client).await;
    let (status, me) = h.get("/api/client/me", &token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let mut fields: Vec<&str> = me["client"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        ["created_at", "id", "locale", "public_id", "status"],
        "{me}"
    );
    let card = h.services().clients().card(client).await.unwrap();
    assert_eq!(card.client.note.as_deref(), Some(NOTE));
    let stored = serde_json::to_value(&card.client).unwrap();
    for field in fields {
        assert_eq!(me["client"][field], stored[field], "{field}");
    }
    assert_eq!(me["client"]["id"], client.0);
    assert_eq!(me["client"]["status"], "active");
    for path in [
        "/api/client/me",
        "/api/client/security",
        "/api/client/security/logins",
        "/api/client/catalog",
        "/api/client/topup",
        "/api/client/trial",
        "/api/client/payments",
        "/api/client/subscriptions",
        "/api/client/support/unread",
        "/api/client/support/tickets",
    ] {
        let (status, body) = h.get(path, &token).await;
        assert!(!body.to_string().contains(NOTE), "{path} {status}: {body}");
    }
    h.db.cleanup().await;
}

fn internal(uuid: Uuid, name: &str) -> InternalSquad {
    InternalSquad {
        uuid,
        name: name.into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }
}

fn external(uuid: Uuid) -> ExternalSquad {
    ExternalSquad {
        uuid,
        name: "Партнёры".into(),
        view_position: 0,
        info: ExternalSquadInfo::default(),
        subscription_settings: None,
        hwid_settings: None,
        custom_remarks: None,
        subpage_config_uuid: None,
    }
}

fn term(days: u32, usd: i64, sort: i32, active: bool) -> NewPeriod {
    NewPeriod {
        id: None,
        traffic_limit_bytes: None,
        days,
        prices: CurrencyPrices {
            usd: Some(usd),
            rub: None,
        },
        stars: Some(Stars(usd / 2)),
        sort,
        active,
    }
}

fn standard(
    category_id: CategoryId,
    squads: &[Uuid],
    outside: Uuid,
    periods: Vec<NewPeriod>,
) -> NewTariff {
    NewTariff {
        category_id,
        name: "Стандарт".into(),
        description: Some("Для дома и работы".into()),
        on_sale: true,
        sort: 0,
        devices: DevicePolicy {
            included: 2,
            extra: Some(ExtraDevices {
                max: 3,
                monthly: CurrencyPrices {
                    usd: Some(99),
                    rub: None,
                },
                monthly_stars: Some(Stars(50)),
                offer_new: true,
            }),
        },
        traffic: TrafficPolicy {
            limit_bytes: Some(200 * GIB),
            reset: TrafficReset::Month,
        },
        traffic_addon: Some(TrafficAddon {
            packs: vec![TrafficPack {
                gb: 50,
                prices: CurrencyPrices {
                    usd: Some(149),
                    rub: None,
                },
                stars: Some(Stars(75)),
            }],
            leftover: TrafficLeftover::Carry,
        }),
        squads: squads.iter().copied().map(SquadId).collect(),
        external_squad: Some(SquadId(outside)),
        periods,
    }
}

#[tokio::test]
async fn в_каталоге_клиента_тариф_без_сквадов_и_выключенных_сроков() {
    let Some(h) = http().await else {
        return;
    };
    let owner = h.owner().await;
    let squads = [Uuid::from_u128(0x5101), Uuid::from_u128(0x5102)];
    let outside = Uuid::from_u128(0x5103);
    h.remna.set_squads(vec![
        internal(squads[0], "Основной"),
        internal(squads[1], "Резерв"),
    ]);
    h.remna.set_external_squads(vec![external(outside)]);
    let (tariff, category) = {
        let mut tx = h.services().store().begin().await.unwrap();
        let category = tx
            .tariffs()
            .create_category(&NewCategory {
                name: "Основные".into(),
                sort: 0,
                visible: true,
            })
            .await
            .unwrap();
        let periods = vec![
            term(30, 299, 0, true),
            term(90, 699, 1, true),
            term(180, 1299, 2, true),
            term(365, 2399, 3, false),
        ];
        let tariff = tx
            .tariffs()
            .create(&standard(category.id, &squads, outside, periods))
            .await
            .unwrap();
        tx.tariffs()
            .set_device_discounts(
                tariff.id,
                &[DeviceDiscount {
                    from: 2,
                    percent: 10,
                }],
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        (tariff, category.id)
    };
    let period = |days: u32| tariff.periods.iter().find(|p| p.days == days).unwrap().id.0;

    let client = h.client(5_302).await;
    let grant = format!("/api/admin/clients/{}/grant", client.0);
    let body = json!({ "tariff_id": tariff.id.0, "period_id": period(180) });
    let (status, granted) = h.write(Method::POST, &grant, &owner, body).await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    let public: Uuid = serde_json::from_value(granted["order_id"].clone()).unwrap();
    let order = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.orders().by_public_id(public).await.unwrap().id
    };
    h.services().fulfillment().run(order).await.unwrap();
    {
        let mut tx = h.services().store().begin().await.unwrap();
        let periods = vec![term(30, 299, 0, true), term(90, 699, 1, true)];
        tx.tariffs()
            .update(tariff.id, &standard(category, &squads, outside, periods))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let stored = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.tariffs().get(tariff.id).await.unwrap()
    };
    let record = serde_json::to_value(&stored).unwrap();
    assert_eq!(record["squads"], json!(squads));
    assert_eq!(record["external_squad"], json!(outside));
    assert_eq!(record["periods"].as_array().unwrap().len(), 4);

    let token = h.client_token(client).await;
    let (status, catalog) = h.get("/api/client/catalog", &token).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let offer = &catalog["tariffs"][0];
    let mut fields: Vec<&str> = offer["tariff"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "category_id",
            "description",
            "device_discounts",
            "devices",
            "id",
            "name",
            "on_sale",
            "periods",
            "sort",
            "traffic",
            "traffic_addon",
        ],
        "{catalog}"
    );
    for field in fields.iter().filter(|f| **f != "periods") {
        assert_eq!(offer["tariff"][field], record[field], "{field}");
    }
    let active: Vec<Value> = record["periods"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["active"] == true)
        .cloned()
        .collect();
    assert_eq!(offer["tariff"]["periods"], Value::Array(active));
    let ids = |list: &Value, key: &str| -> Vec<i64> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|p| p[key].as_i64().unwrap())
            .collect()
    };
    assert_eq!(
        ids(&offer["tariff"]["periods"], "id"),
        [period(30), period(90)]
    );
    assert_eq!(
        ids(&offer["periods"], "period_id"),
        [period(30), period(90)]
    );
    let text = catalog.to_string();
    for squad in [squads[0], squads[1], outside] {
        assert!(!text.contains(&squad.to_string()), "{squad}: {catalog}");
    }

    let (status, list) = h.get("/api/client/subscriptions", &token).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list[0]["subscription"]["period_days"], 180, "{list}");
    assert_eq!(list[0]["subscription"]["tariff_id"], tariff.id.0);
    assert_eq!(list[0]["tariff"]["name"], "Стандарт");
    assert_eq!(list[0]["tariff"]["sells_traffic"], true, "{list}");
    let subscription = list[0]["subscription"]["id"].as_i64().unwrap();
    let cart = |days: u32| {
        json!({
            "tariff_id": tariff.id.0,
            "period_id": period(days),
            "extra_devices": 0,
            "subscription_id": subscription,
        })
    };
    let (status, renewal) = h
        .write(Method::POST, "/api/client/quote", &token, cart(90))
        .await;
    assert_eq!(status, StatusCode::OK, "{renewal}");
    assert_eq!(renewal["kind"], "renewal");
    assert_eq!(renewal["quote"]["days"], 90);
    assert_eq!(renewal["current"]["subscription_id"], subscription);
    let (status, refused) = h
        .write(Method::POST, "/api/client/quote", &token, cart(180))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "tariff.period_inactive");

    {
        let mut tx = h.services().store().begin().await.unwrap();
        let periods = vec![term(30, 299, 0, true), term(90, 699, 1, true)];
        let mut plain = standard(category, &squads, outside, periods);
        plain.traffic_addon = None;
        tx.tariffs().update(tariff.id, &plain).await.unwrap();
        tx.commit().await.unwrap();
    }
    let (status, list) = h.get("/api/client/subscriptions", &token).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list[0]["tariff"]["sells_traffic"], false, "{list}");
    h.db.cleanup().await;
}
