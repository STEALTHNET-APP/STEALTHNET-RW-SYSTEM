use super::*;
use sn_domain::ids::SquadId;
use sn_domain::settings::ClientAccess;
use sn_remnawave::fake::FakeRemnawave;
use uuid::Uuid;

const SQUAD: Uuid = Uuid::from_u128(0x4c);

fn netherlands(fake: &FakeRemnawave) {
    let inbound = sn_remnawave::Inbound {
        uuid: Uuid::from_u128(0x4d),
        profile_uuid: None,
        tag: "IN".into(),
        kind: "vless".into(),
        network: Some("tcp".into()),
        security: Some("reality".into()),
        port: Some(443),
    };
    fake.set_squads(vec![sn_remnawave::InternalSquad {
        uuid: SQUAD,
        name: "Main".into(),
        view_position: 0,
        info: sn_remnawave::SquadInfo::default(),
        inbounds: vec![inbound.clone()],
    }]);
    let mut node = sn_remnawave::NodeDetails::from(sn_remnawave::fake::sample_node(
        Uuid::from_u128(0x4e),
        "Амстердам",
        "NL",
    ));
    fake.set_hosts(vec![sn_remnawave::Host {
        uuid: Uuid::from_u128(0x4f),
        remark: "Амстердам".into(),
        address: "nl.example.com".into(),
        port: 443,
        inbound: sn_remnawave::HostInbound {
            config_profile_uuid: None,
            config_profile_inbound_uuid: Some(inbound.uuid),
        },
        ..sn_remnawave::Host::default()
    }]);
    node.config_profile = Some(sn_remnawave::NodeConfigProfile {
        active_config_profile_uuid: None,
        active_inbounds: vec![inbound],
    });
    fake.set_node_details(vec![node]);
}

async fn tariff(db: &TestDb) -> sn_domain::tariff::Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Европа".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap();
    let tariff = tx
        .tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category.id,
            name: "Европа".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 2,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![SquadId(SQUAD)],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: CurrencyPrices {
                    usd: Some(299),
                    rub: Some(29_900),
                },
                stars: Some(Stars(150)),
                sort: 0,
                active: true,
            }],
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    tariff
}

async fn subscription(db: &TestDb, fake: &FakeRemnawave, client: ClientId) -> i64 {
    let mut user = sn_remnawave::fake::sample_user(33, "sn_bot_places");
    user.active_internal_squads = vec![sn_remnawave::SquadRef {
        uuid: SQUAD,
        name: "Main".into(),
    }];
    fake.insert_user(user.clone());
    let mut tx = db.store.begin().await.unwrap();
    let subscription = tx
        .subscriptions()
        .create(&sn_store::NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: sn_domain::subscription::SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: sn_domain::subscription::AutoRenewState::default(),
        })
        .await
        .unwrap();
    tx.subscriptions()
        .link_remna(
            subscription.id,
            &sn_domain::subscription::RemnaLink {
                user_id: user.id,
                username: user.username.clone(),
                short_uuid: Some(user.short_uuid.clone()),
            },
        )
        .await
        .unwrap();
    tx.subscriptions()
        .apply_mirror(subscription.id, &user.mirror(Some(1), chrono::Utc::now()))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    subscription.id.0
}

#[tokio::test]
async fn скрытые_локации_бот_не_называет_и_не_запрашивает() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    netherlands(&fake);
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-локаций")
        .await
        .unwrap()
        .0;
    services
        .settings_ops()
        .update_client_access(
            &ClientAccess {
                locations: false,
                ..ClientAccess::default()
            },
            admin,
        )
        .await
        .unwrap();
    services.set_remna(Some(fake.clone()));
    assert!(!services.settings().client_access.locations);
    let tariff = tariff(&db).await;
    handle_update(&ctx, text_update(1, 733, "/start")).await;
    let client = client_of(&services, 733).await.unwrap();
    let sub = subscription(&db, &fake, client.id).await;
    handle_update(&ctx, callback_update(2, 733, &format!("sub:{sub}"))).await;
    let screen = last_text(&server).await;
    assert!(screen.contains("https://sub.example.com/"), "{screen}");
    handle_update(&ctx, callback_update(3, 733, "buy")).await;
    handle_update(&ctx, callback_update(4, 733, &format!("t:{}", tariff.id))).await;
    let offer = last_text(&server).await;
    assert!(offer.contains("Европа"), "{offer}");
    for text in [&screen, &offer] {
        for place in ["Нидерланд", "Амстердам", "NL"] {
            assert!(!text.contains(place), "{place}: {text}");
        }
    }
    for method in [
        "squad_accessible_nodes",
        "hosts",
        "nodes_detailed",
        "internal_squads",
    ] {
        assert!(fake.calls_of(method).is_empty(), "{method}");
    }
    assert!(fake.calls_of("user_accessible_nodes").is_empty());
    db.cleanup().await;
}
