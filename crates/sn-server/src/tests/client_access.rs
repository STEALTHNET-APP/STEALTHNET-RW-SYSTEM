use super::*;

#[tokio::test]
async fn регистрация_по_паролю_и_настройка_доступа_через_http() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (status, _, body) = h
        .send(
            Method::POST,
            "/api/client/auth/email/register",
            None,
            Some(json!({ "email": "olga@example.com", "password": "пароль-ольги-1" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = h
        .send(
            Method::POST,
            "/api/client/auth/email/password",
            None,
            Some(json!({ "email": "olga@example.com", "password": "пароль-ольги-1" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, access) = h.get("/api/admin/settings/client_access", &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(access["site_login"], true);
    let (status, saved) = h
        .write(
            Method::PUT,
            "/api/admin/settings/client_access",
            &owner,
            json!({ "miniapp": false, "site_login": false, "self_devices": true, "self_reissue": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["site_login"], false);
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["email_auth"], serde_json::Value::Null);
    assert_eq!(site["client_access"]["reissue"], false);
    let (status, _, body) = h
        .send(
            Method::POST,
            "/api/client/auth/email/password",
            None,
            Some(json!({ "email": "olga@example.com", "password": "пароль-ольги-1" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "auth.site_off");
    h.db.cleanup().await;
}

#[tokio::test]
async fn полный_экран_мини_приложения_через_http() {
    let Some(h) = http().await else { return };
    let path = "/api/admin/settings/client_access";
    let owner = h.owner().await;
    let anna = h.admin("anna@example.com", AdminRole::Admin).await;
    let help = h.admin("help@example.com", AdminRole::Support).await;
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["miniapp_fullscreen"], false);
    let (status, access) = h.get(path, &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(access["miniapp_fullscreen"], false);
    let with = |on: bool| json!({ "miniapp": true, "miniapp_fullscreen": on, "site_login": true, "self_devices": true, "self_reissue": true });
    assert_eq!(h.get(path, &help).await.0, StatusCode::FORBIDDEN);
    let (status, body) = h.write(Method::PUT, path, &help, with(true)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["miniapp_fullscreen"], false);
    let (status, saved) = h.write(Method::PUT, path, &anna, with(true)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["miniapp_fullscreen"], true);
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["miniapp_fullscreen"], true);
    assert_eq!(site["client_access"]["miniapp"], true);
    let (status, page) = h
        .get("/api/admin/audit?action=settings.client_access", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(item["title"], "Изменён доступ клиентов");
    assert_eq!(item["actor"]["email"], "anna@example.com");
    assert_eq!(item["target"]["link"], "/admin/settings/client");
    assert_eq!(
        item["changes"],
        json!([{ "label": "Открывать на весь экран", "before": "нет", "after": "да" }])
    );
    let (status, saved) = h
        .write(
            Method::PUT,
            path,
            &owner,
            json!({ "miniapp": true, "site_login": true, "self_devices": true, "self_reissue": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["miniapp_fullscreen"], false);
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["miniapp_fullscreen"], false);
    h.db.cleanup().await;
}

#[tokio::test]
async fn вопрос_продлить_или_новая_через_http() {
    let Some(h) = http().await else { return };
    let path = "/api/admin/settings/client_access";
    let owner = h.owner().await;
    let anna = h.admin("anna@example.com", AdminRole::Admin).await;
    let help = h.admin("help@example.com", AdminRole::Support).await;
    let client = h.client(5_093_118_803).await;
    let token = h.client_token(client).await;
    let asks = async || h.get("/api/client/me", &token).await.1["buy_ask"].clone();
    assert_eq!(asks().await, false);
    let (status, access) = h.get(path, &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(access["buy_ask"], false);
    let mut body = access.clone();
    body["buy_ask"] = json!(true);
    let (status, refused) = h.write(Method::PUT, path, &help, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(asks().await, false);
    let (status, saved) = h.write(Method::PUT, path, &anna, body).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["buy_ask"], true);
    assert_eq!(asks().await, true);
    let (status, page) = h
        .get("/api/admin/audit?action=settings.client_access", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(item["actor"]["email"], "anna@example.com");
    assert_eq!(
        item["changes"],
        json!([{ "label": "Сначала спрашивать: продлить или оформить новую", "before": "нет", "after": "да" }])
    );
    let (status, saved) = h.write(Method::PUT, path, &owner, access).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(asks().await, false);
    h.db.cleanup().await;
}

const BUTTONS: &str = "/api/admin/settings/bot/buttons";
const BUTTONS_MENU: &str = "/api/admin/settings/bot/buttons/menu";

async fn buttons_panel(api: &str, token: Option<&str>) -> Option<Http> {
    let h = http().await?;
    let services = Services::new(ServiceDeps {
        store: h.db.store.clone(),
        payments: Arc::new(ProviderRegistry::with_telegram_api(api)),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: h.clock.clone(),
        env: EnvFallbacks {
            public_url: Some("https://vpn.example.com".into()),
            bot_token: token.map(str::to_string),
            telegram_api: Some(api.to_string()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    Some(Http {
        state: AppState::new(ServerConfig::default(), services),
        ..h
    })
}

async fn telegram_says(server: &wiremock::MockServer, method_name: &str, result: Value) {
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(format!(
            "/bot123456:TEST-token/{method_name}"
        )))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({ "ok": true, "result": result })),
        )
        .mount(server)
        .await;
}

#[tokio::test]
async fn кнопки_бота_видны_и_ставятся_только_с_правом_настроек() {
    let telegram = wiremock::MockServer::start().await;
    let Some(h) = buttons_panel(&telegram.uri(), Some("123456:TEST-token")).await else {
        return;
    };
    let foreign = json!({
        "type": "web_app", "text": "Кабинет", "web_app": { "url": "https://vpn.example.com/cabinet" }
    });
    telegram_says(&telegram, "getChatMenuButton", foreign).await;
    telegram_says(&telegram, "setChatMenuButton", json!(true)).await;
    telegram_says(
        &telegram,
        "getMe",
        json!({ "id": 123456, "is_bot": true, "username": "vpn_example_bot", "has_main_web_app": true }),
    )
    .await;
    let owner = h.owner().await;
    let help = h.admin("help@example.com", AdminRole::Support).await;
    let (status, _, _) = h.send(Method::GET, BUTTONS, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(h.get(BUTTONS, &help).await.0, StatusCode::FORBIDDEN);
    let (status, _) = h.write(Method::POST, BUTTONS_MENU, &help, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(telegram.received_requests().await.unwrap().is_empty());
    let (status, view) = h.get(BUTTONS, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["username"], "vpn_example_bot");
    assert_eq!(view["main_app"], true);
    assert_eq!(view["same"], false);
    assert_eq!(view["menu"]["url"], "https://vpn.example.com/cabinet");
    assert_eq!(view["wanted"]["type"], "web_app");
    assert_eq!(view["wanted"]["url"], "https://vpn.example.com/app");
    let (status, view) = h.write(Method::POST, BUTTONS_MENU, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["applied"], true);
    let (status, page) = h
        .get("/api/admin/audit?action=settings.bot_menu", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(
        item["title"],
        "Кнопка рядом с полем ввода поставлена заново"
    );
    assert_eq!(item["target"]["link"], "/admin/settings/client");
    assert_eq!(
        item["changes"],
        json!([{
            "label": "Значение",
            "before": "https://vpn.example.com/cabinet",
            "after": "https://vpn.example.com/app"
        }])
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn без_бота_и_без_связи_кнопки_отвечают_понятной_причиной() {
    let Some(h) = buttons_panel("http://127.0.0.1:9", None).await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h.get(BUTTONS, &owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "bot.not_connected");
    h.db.cleanup().await;
    let Some(h) = buttons_panel("http://127.0.0.1:9", Some("123456:TEST-token")).await else {
        return;
    };
    let owner = h.owner().await;
    let (status, body) = h.get(BUTTONS, &owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "bot.telegram_failed");
    assert_eq!(body["error"]["message"], "нет связи с Telegram");
    let (status, body) = h.write(Method::POST, BUTTONS_MENU, &owner, json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn кнопка_рядом_с_полем_ввода_выключается_через_http() {
    let Some(h) = http().await else { return };
    let path = "/api/admin/settings/client_access";
    let owner = h.owner().await;
    let (_, access) = h.get(path, &owner).await;
    assert_eq!(access["menu_button"], true);
    let mut off = access.clone();
    off["menu_button"] = json!(false);
    let (status, saved) = h.write(Method::PUT, path, &owner, off).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["menu_button"], false);
    let (_, page) = h
        .get("/api/admin/audit?action=settings.client_access", &owner)
        .await;
    assert_eq!(
        page["items"][0]["changes"],
        json!([{ "label": "Кнопка рядом с полем ввода", "before": "да", "after": "нет" }])
    );
    h.db.cleanup().await;
}

fn squad_in_netherlands(h: &Http, squad: Uuid) {
    let inbound = sn_remnawave::Inbound {
        uuid: Uuid::from_u128(0x1b),
        profile_uuid: None,
        tag: "IN".into(),
        kind: "vless".into(),
        network: Some("tcp".into()),
        security: Some("reality".into()),
        port: Some(443),
    };
    h.remna.set_squads(vec![InternalSquad {
        uuid: squad,
        name: "Main".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: vec![inbound.clone()],
    }]);
    let mut node = sn_remnawave::NodeDetails::from(sn_remnawave::fake::sample_node(
        Uuid::from_u128(0x2c),
        "NL-1",
        "NL",
    ));
    h.remna.set_hosts(vec![sn_remnawave::Host {
        uuid: Uuid::from_u128(0x3d),
        remark: "Нидерланды".into(),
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
    h.remna.set_node_details(vec![node]);
}

async fn subscription_in(h: &Http, client: ClientId, squad: Uuid) -> i64 {
    let mut user = sn_remnawave::fake::sample_user(731, "sn_places");
    user.active_internal_squads = vec![sn_remnawave::SquadRef {
        uuid: squad,
        name: "Main".into(),
    }];
    h.remna.insert_user(user.clone());
    let mut conn = h.services().store().conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .create(&sn_store::NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: sn_domain::subscription::SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: Default::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            subscription.id,
            &sn_domain::subscription::RemnaLink {
                user_id: user.id,
                username: user.username,
                short_uuid: Some(user.short_uuid),
            },
        )
        .await
        .unwrap();
    subscription.id.0
}

async fn places(
    h: &Http,
    sub: i64,
    sub_token: &str,
    new_token: &str,
) -> (Value, Value, Value, Value) {
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    let (status, _, catalog) = h.send(Method::GET, "/api/public/catalog", None, None).await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let (status, trial) = h.get("/api/client/trial", new_token).await;
    assert_eq!(status, StatusCode::OK, "{trial}");
    assert_eq!(trial["variants"][0]["name"], "Европа");
    let (status, view) = h
        .get(&format!("/api/client/subscriptions/{sub}"), sub_token)
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view["subscription_url"].is_string(), "{view}");
    (
        site["client_access"]["locations"].clone(),
        catalog["tariffs"][0]["countries"].clone(),
        trial["variants"][0]["countries"].clone(),
        view["countries"].clone(),
    )
}

#[tokio::test]
async fn скрытые_локации_не_уходят_клиентам_через_http() {
    let Some(h) = http().await else { return };
    let path = "/api/admin/settings/client_access";
    let owner = h.owner().await;
    let squad = Uuid::from_u128(1);
    squad_in_netherlands(&h, squad);
    h.tariff().await;
    let (status, trial) = h
        .write(
            Method::PUT,
            "/api/admin/settings/trial",
            &owner,
            json!({
                "enabled": true,
                "variants": [{ "id": 1, "name": "Европа", "enabled": true, "days": 3, "devices": 1,
                    "squads": [squad.to_string()], "traffic": { "limit_bytes": null, "reset": "no_reset" } }]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{trial}");
    h.services().set_remna(Some(h.remna.clone()));
    let subscribed = h.client(5_093_118_731).await;
    let sub = subscription_in(&h, subscribed, squad).await;
    let sub_token = h.client_token(subscribed).await;
    let newcomer = h.client(5_093_118_732).await;
    let new_token = h.client_token(newcomer).await;
    assert_eq!(
        places(&h, sub, &sub_token, &new_token).await,
        (json!(true), json!(["NL"]), json!(["NL"]), json!(["NL"]))
    );
    let (_, access) = h.get(path, &owner).await;
    assert_eq!(access["locations"], true);
    let mut hidden = access.clone();
    hidden["locations"] = json!(false);
    let (status, saved) = h.write(Method::PUT, path, &owner, hidden).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["locations"], false);
    h.services().set_remna(Some(h.remna.clone()));
    h.services().forget_squad_countries();
    let asked = h.remna.calls_of("hosts").len();
    assert_eq!(
        places(&h, sub, &sub_token, &new_token).await,
        (json!(false), json!([]), json!([]), json!([]))
    );
    assert_eq!(h.remna.calls_of("hosts").len(), asked);
    let (_, _, catalog) = h.send(Method::GET, "/api/public/catalog", None, None).await;
    assert!(!catalog.to_string().contains("\"NL\""), "{catalog}");
    let (_, page) = h
        .get("/api/admin/audit?action=settings.client_access", &owner)
        .await;
    assert_eq!(page["items"][0]["title"], "Изменён доступ клиентов");
    assert_eq!(
        page["items"][0]["changes"],
        json!([{ "label": "Показывать доступные локации", "before": "да", "after": "нет" }])
    );
    let (status, saved) = h.write(Method::PUT, path, &owner, access).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["locations"], true);
    h.services().set_remna(Some(h.remna.clone()));
    assert_eq!(
        places(&h, sub, &sub_token, &new_token).await,
        (json!(true), json!(["NL"]), json!(["NL"]), json!(["NL"]))
    );
    let (_, page) = h
        .get("/api/admin/audit?action=settings.client_access", &owner)
        .await;
    assert_eq!(
        page["items"][0]["changes"],
        json!([{ "label": "Показывать доступные локации", "before": "нет", "after": "да" }])
    );
    h.db.cleanup().await;
}

const NL_NODE: Uuid = Uuid::from_u128(0x21);
const FI_NODE: Uuid = Uuid::from_u128(0x22);
const DE_NODE: Uuid = Uuid::from_u128(0x23);
const DE_HOSTS: [Uuid; 3] = [
    Uuid::from_u128(0x33),
    Uuid::from_u128(0x34),
    Uuid::from_u128(0x35),
];

fn europe_in_remnawave(h: &Http, squad: Uuid) {
    let inbound = sn_remnawave::Inbound {
        uuid: Uuid::from_u128(0x1b),
        profile_uuid: None,
        tag: "IN".into(),
        kind: "vless".into(),
        network: Some("tcp".into()),
        security: Some("reality".into()),
        port: Some(443),
    };
    h.remna.set_squads(vec![InternalSquad {
        uuid: squad,
        name: "Default-Squad".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: vec![inbound.clone()],
    }]);
    h.remna.set_node_details(
        [(NL_NODE, "NL"), (FI_NODE, "FI"), (DE_NODE, "DE")]
            .into_iter()
            .enumerate()
            .map(|(place, (uuid, code))| {
                let mut node = sn_remnawave::NodeDetails::from(sn_remnawave::fake::sample_node(
                    uuid,
                    &format!("{code}-1"),
                    code,
                ));
                node.view_position = place as i64;
                node.config_profile = Some(sn_remnawave::NodeConfigProfile {
                    active_config_profile_uuid: None,
                    active_inbounds: vec![inbound.clone()],
                });
                node
            })
            .collect(),
    );
    h.remna.set_hosts(
        [
            (Uuid::from_u128(0x31), "Нидерланды", NL_NODE),
            (Uuid::from_u128(0x32), "Финляндия", FI_NODE),
            (DE_HOSTS[0], "Германия [стандарт]", DE_NODE),
            (DE_HOSTS[1], "Германия [расширенный]", DE_NODE),
            (DE_HOSTS[2], "Германия [максимальный]", DE_NODE),
        ]
        .into_iter()
        .map(|(uuid, remark, node)| sn_remnawave::Host {
            uuid,
            remark: remark.into(),
            address: format!("{}.example.com", uuid.simple()),
            port: 443,
            inbound: sn_remnawave::HostInbound {
                config_profile_uuid: None,
                config_profile_inbound_uuid: Some(inbound.uuid),
            },
            nodes: vec![node],
            ..sn_remnawave::Host::default()
        })
        .collect(),
    );
}

async fn countries_everywhere(h: &Http, sub: i64, sub_token: &str, new_token: &str) -> [Value; 4] {
    let (_, catalog, trial, view) = places(h, sub, sub_token, new_token).await;
    let (status, _, html) = fetch_file(h, "/", None).await;
    assert_eq!(status, StatusCode::OK);
    let landing: Vec<&str> = [("NL", "Нидерланд"), ("FI", "Финлянди"), ("DE", "Германи")]
        .into_iter()
        .filter(|(_, name)| html.contains(name))
        .map(|(code, _)| code)
        .collect();
    [catalog, trial, view, json!(landing)]
}

fn same_everywhere(codes: &[&str]) -> [Value; 4] {
    std::array::from_fn(|_| json!(codes))
}

async fn infra_action(h: &Http, token: &str, what: &str, uuid: Uuid, action: &str) {
    let path = format!("/api/admin/infra/{what}/{uuid}/actions/{action}");
    let (status, body) = h.write(Method::POST, &path, token, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
}

fn node_in_remnawave(h: &Http, uuid: Uuid, connected: bool, disabled: bool) {
    let mut nodes = h.remna.node_details();
    let node = nodes
        .iter_mut()
        .find(|node| node.node.uuid == uuid)
        .unwrap();
    node.node.is_connected = connected;
    node.node.is_disabled = disabled;
    h.remna.set_node_details(nodes);
}

#[tokio::test]
async fn выключенные_ноды_и_хосты_не_показываются_клиентам_через_http() {
    let Some(mut h) = http().await else { return };
    let owner = h.owner().await;
    let squad = Uuid::from_u128(1);
    europe_in_remnawave(&h, squad);
    h.tariff().await;
    let (status, trial) = h
        .write(
            Method::PUT,
            "/api/admin/settings/trial",
            &owner,
            json!({
                "enabled": true,
                "variants": [{ "id": 1, "name": "Европа", "enabled": true, "days": 3, "devices": 1,
                    "squads": [squad.to_string()], "traffic": { "limit_bytes": null, "reset": "no_reset" } }]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{trial}");
    h.services().set_remna(Some(h.remna.clone()));
    let subscribed = h.client(5_093_118_741).await;
    let sub = subscription_in(&h, subscribed, squad).await;
    let sub_token = h.client_token(subscribed).await;
    let newcomer = h.client(5_093_118_742).await;
    let new_token = h.client_token(newcomer).await;
    let dir = std::env::temp_dir().join(format!("sn-static-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("index.html"),
        "<!doctype html><html lang=\"ru\"><head><title>S</title></head><body><div id=\"root\"></div></body></html>",
    )
    .unwrap();
    h.state.config = Arc::new(ServerConfig {
        web_dir: Some(dir.clone()),
        ..ServerConfig::default()
    });
    let seen = async |h: &Http| countries_everywhere(h, sub, &sub_token, &new_token).await;

    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI", "DE"]));

    infra_action(&h, &owner, "nodes", DE_NODE, "disable").await;
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI"]));
    infra_action(&h, &owner, "nodes", DE_NODE, "enable").await;
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI", "DE"]));

    infra_action(&h, &owner, "hosts", DE_HOSTS[0], "disable").await;
    infra_action(&h, &owner, "hosts", DE_HOSTS[1], "disable").await;
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI", "DE"]));
    infra_action(&h, &owner, "hosts", DE_HOSTS[2], "disable").await;
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI"]));
    infra_action(&h, &owner, "hosts", DE_HOSTS[1], "enable").await;
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI", "DE"]));

    h.services().node_watch().poll().await.unwrap();
    node_in_remnawave(&h, NL_NODE, false, false);
    h.services().node_watch().poll().await.unwrap();
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI", "DE"]));
    node_in_remnawave(&h, DE_NODE, false, true);
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI", "DE"]));
    h.services().node_watch().poll().await.unwrap();
    assert_eq!(seen(&h).await, same_everywhere(&["NL", "FI"]));

    node_in_remnawave(&h, NL_NODE, false, true);
    node_in_remnawave(&h, FI_NODE, false, true);
    h.services().node_watch().poll().await.unwrap();
    assert_eq!(seen(&h).await, same_everywhere(&[]));
    std::fs::remove_dir_all(dir).unwrap();
    h.db.cleanup().await;
}

#[tokio::test]
async fn ссылка_на_сайт_видна_только_когда_включена_и_есть_куда_вести() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let path = "/api/admin/settings/client_access";
    let landing = |enabled: bool| sn_store::ModuleStateRow {
        module: "landing".into(),
        enabled,
        config: json!({}),
        updated_at: chrono::Utc::now(),
    };
    let shown = async |h: &Http| {
        let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
        site["client_access"]["site_link"].clone()
    };
    h.services().modules().apply_rows(&[landing(true)]);
    assert_eq!(shown(&h).await, false);
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert_eq!(me["site_open"], true, "{me}");
    let (_, mut access) = h.get(path, &owner).await;
    assert_eq!(access["site_link"], false);
    access["site_link"] = json!(true);
    let (status, saved) = h.write(Method::PUT, path, &owner, access).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["site_link"], true);
    h.services().modules().apply_rows(&[landing(true)]);
    assert_eq!(shown(&h).await, true);
    h.services().modules().apply_rows(&[landing(false)]);
    assert_eq!(shown(&h).await, false);
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert_eq!(me["site_open"], false, "{me}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn экран_после_пробного_периода_меняется_только_по_выбору() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let path = "/api/admin/settings/trial";
    let (_, trial) = h.get(path, &owner).await;
    assert!(trial.get("after").is_none(), "{trial}");
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert!(site["trial"].get("after").is_none(), "{site}");
    let mut next = trial.clone();
    next["after"] = json!("connect");
    let (status, saved) = h.write(Method::PUT, path, &owner, next).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["after"], "connect");
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["trial"]["after"], "connect");
    let mut back = saved.clone();
    back["after"] = json!("home");
    let (status, saved) = h.write(Method::PUT, path, &owner, back).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved, trial);
    h.db.cleanup().await;
}
