use super::*;
use crate::alert_channels::{
    AlertChannels, ChannelInput, ChannelType, Period, Quiet, Schedule, Sender, Tap,
};
use crate::alerts::{Alert, AlertsUpdate, RouteInput};
use crate::ext_modules::signing;
use crate::webhooks::{EndpointInput, Webhooks};
use chrono::Timelike;
use sn_domain::access::{AdminPrincipal, AdminRole};
use sn_domain::alerts::AlertKind;
use sn_modules::catalog::alert_channels::AlertChannelsModule;
use sn_modules::catalog::mail::MailModule;
use sn_modules::catalog::webhooks::WebhooksModule;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DISCORD: &str = "/api/webhooks/1/discordtoken";
const SLACK: &str = "/services/T1/B2/slacktoken";
const BROKEN: &str = "/api/webhooks/2/broken";
const GONE: &str = "/api/webhooks/3/gone";
const BUSY: &str = "/api/webhooks/4/busy";

fn session(admin_id: AdminId) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role: AdminRole::Owner,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

fn loopback() -> EnvFallbacks {
    EnvFallbacks {
        webhooks_loopback: true,
        ..EnvFallbacks::default()
    }
}

async fn local_env() -> Option<Env> {
    env_with_fallbacks(ModuleRegistry::catalog_only(), loopback()).await
}

async fn switch(services: &Services, module: ModuleId, on: bool, admin: AdminId) {
    services
        .settings_ops()
        .toggle_module(module, on, admin)
        .await
        .unwrap();
}

async fn hooks() -> MockServer {
    let server = MockServer::start().await;
    for (at, response) in [
        (DISCORD, ResponseTemplate::new(204)),
        (SLACK, ResponseTemplate::new(200).set_body_string("ok")),
        (BROKEN, ResponseTemplate::new(500)),
        (
            GONE,
            ResponseTemplate::new(404)
                .set_body_json(serde_json::json!({ "message": "Unknown Webhook", "code": 10015 })),
        ),
        (
            BUSY,
            ResponseTemplate::new(429).insert_header("retry-after", "300"),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(at))
            .respond_with(response)
            .mount(&server)
            .await;
    }
    server
}

fn hook(
    kind: ChannelType,
    name: &str,
    url: String,
    kinds: &[AlertKind],
    quiet: Option<Quiet>,
) -> ChannelInput {
    ChannelInput {
        kind: Some(kind),
        name: name.into(),
        url: Some(url),
        email: None,
        endpoint_id: None,
        token: None,
        chat_id: None,
        by_topic: None,
        kinds: kinds.iter().map(|k| k.as_str().to_string()).collect(),
        quiet,
    }
}

async fn bodies(server: &MockServer, at: &str) -> Vec<serde_json::Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == at)
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct Row {
    channel_id: i64,
    kind: String,
    held: bool,
    status: String,
    attempts: i32,
    next_at: DateTime<Utc>,
    error: Option<String>,
}

async fn queue(services: &Services) -> Vec<Row> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT channel_id, kind, held, status, attempts, next_at, error \
         FROM alert_channel_queue ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn ticket(services: &Services, client: ClientId, body: &str) {
    services
        .support()
        .open(
            client,
            &OpenTicket {
                subscription_id: None,
                channel: TicketChannel::Cabinet,
                subject: None,
                body: body.into(),
            },
        )
        .await
        .unwrap();
}

async fn link_group(services: &Services) {
    set_bot(services).await;
    let link = services.alerts().link().await.unwrap();
    let code = link
        .link
        .strip_prefix("https://t.me/stealth_vpn_bot?startgroup=alerts_")
        .and_then(|rest| rest.strip_suffix("&admin=manage_topics"))
        .unwrap()
        .to_string();
    assert!(
        services
            .alerts()
            .bind_group(&code, -100_500, Some("Админы".into()), false)
            .await
            .unwrap()
    );
}

async fn group_route(services: &Services, kind: AlertKind, on: bool, admin: AdminId) {
    services
        .alerts()
        .update(
            &AlertsUpdate {
                routes: vec![RouteInput {
                    kind,
                    on,
                    topic: None,
                }],
            },
            admin,
        )
        .await
        .unwrap();
}

fn alert(kind: AlertKind, html: &str) -> Alert {
    Alert {
        kind,
        html: html.into(),
        path: "/admin/support".into(),
    }
}

async fn split(services: &Services, alerts: Vec<Alert>) -> Vec<Alert> {
    let group = services.alerts().config().await.unwrap();
    let tap = Tap::load(services, &group).await.unwrap();
    tap.split(services, alerts).await.unwrap()
}

#[tokio::test]
async fn выключенный_модуль_не_меняет_группу_и_ничего_не_отправляет() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = hooks().await;
    let admin = owner(services).await;
    let channels = AlertChannels::new(services);
    assert_eq!(
        channels.overview().await.unwrap_err().code(),
        "module.disabled"
    );
    let client = telegram_client(services, 7_401).await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    switch(services, ModuleId::AlertChannels, true, admin).await;
    channels
        .create(
            &session(admin),
            &hook(
                ChannelType::Discord,
                "Дежурные",
                format!("{}{DISCORD}", server.uri()),
                &[AlertKind::Support, AlertKind::Trials, AlertKind::Nodes],
                None,
            ),
        )
        .await
        .unwrap();
    switch(services, ModuleId::AlertChannels, false, admin).await;

    let group = services.alerts().config().await.unwrap();
    let tap = Tap::load(services, &group).await.unwrap();
    assert_eq!(tap.config(&group), group);
    let sender = Sender::new(services.clone());
    ticket(services, client, "Не подключается iPhone").await;
    assert!(!sender.collect(false).await.unwrap());
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].kind, AlertKind::Support);

    link_group(services).await;
    group_route(services, AlertKind::Support, false, admin).await;
    ticket(services, client, "Второе обращение").await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert!(services.alerts().collect_nodes().await.unwrap().is_empty());
    group_route(services, AlertKind::Support, true, admin).await;
    ticket(services, client, "Третье обращение").await;
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].html.contains("«Третье обращение»"),
        "{}",
        got[0].html
    );

    assert!(queue(services).await.is_empty());
    assert_eq!(sender.round().await.unwrap(), 0);
    assert!(server.received_requests().await.unwrap().is_empty());
    env.db.cleanup().await;
}

#[tokio::test]
async fn каналы_получают_только_выбранные_виды_и_не_мешают_группе() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = hooks().await;
    let admin = owner(services).await;
    let by_owner = session(admin);
    switch(services, ModuleId::AlertChannels, true, admin).await;
    let client = telegram_client(services, 7_402).await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    link_group(services).await;
    group_route(services, AlertKind::Support, false, admin).await;
    let channels = AlertChannels::new(services);
    let discord = channels
        .create(
            &by_owner,
            &hook(
                ChannelType::Discord,
                "Дежурные",
                format!("{}{DISCORD}", server.uri()),
                &[AlertKind::Support],
                None,
            ),
        )
        .await
        .unwrap();
    let slack = channels
        .create(
            &by_owner,
            &hook(
                ChannelType::Slack,
                "ops",
                format!("{}{SLACK}", server.uri()),
                &[AlertKind::Support, AlertKind::Security],
                None,
            ),
        )
        .await
        .unwrap();
    assert!(discord.target.as_deref().unwrap().ends_with("/…oken"));

    ticket(services, client, "Не подключается *iPhone*").await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    let rows = queue(services).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|r| r.kind == "support" && !r.held));
    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 2);
    let posted = bodies(&server, DISCORD).await;
    assert_eq!(posted.len(), 1);
    let embed = &posted[0]["embeds"][0];
    assert_eq!(embed["title"], AlertKind::Support.topic_ru());
    let text = embed["description"].as_str().unwrap();
    assert!(text.contains("Новое обращение"), "{text}");
    assert!(text.contains("Не подключается \\*iPhone\\*"), "{text}");
    assert_eq!(
        posted[0]["allowed_mentions"]["parse"],
        serde_json::json!([])
    );
    let posted = bodies(&server, SLACK).await;
    assert_eq!(posted.len(), 1);
    let text = posted[0]["blocks"][0]["text"]["text"].as_str().unwrap();
    assert!(
        text.starts_with(&format!(
            "*{}*\n*Новое обращение",
            AlertKind::Support.topic_ru()
        )),
        "{text}"
    );
    assert!(queue(services).await.iter().all(|r| r.status == "sent"));
    let overview = channels.overview().await.unwrap();
    assert!(overview.channels.iter().all(|c| c.last_ok_at.is_some()));
    assert!(overview.group.linked);

    group_route(services, AlertKind::Support, true, admin).await;
    ticket(services, client, "Второе обращение").await;
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(queue(services).await.len(), 4);
    assert_eq!(sender.round().await.unwrap(), 2);

    channels
        .set_active(&by_owner, slack.id, false)
        .await
        .unwrap();
    services.alerts().unlink(admin).await.unwrap();
    ticket(services, client, "Третье обращение").await;
    assert!(sender.collect(false).await.unwrap());
    let rows = queue(services).await;
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(rows[4].channel_id, discord.id);
    assert_eq!(sender.round().await.unwrap(), 1);
    assert_eq!(bodies(&server, DISCORD).await.len(), 3);
    assert_eq!(bodies(&server, SLACK).await.len(), 2);
    env.db.cleanup().await;
}

#[tokio::test]
async fn тихие_часы_придерживают_некритичное_до_конца_окна() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = hooks().await;
    let admin = owner(services).await;
    switch(services, ModuleId::AlertChannels, true, admin).await;
    let offset = services.settings().remna_offset();
    let now = services.now();
    let hour = now.with_timezone(&offset).hour() as u8;
    let quiet = Quiet {
        from: hour,
        to: (hour + 2) % 24,
    };
    AlertChannels::new(services)
        .create(
            &session(admin),
            &hook(
                ChannelType::Discord,
                "Дежурные",
                format!("{}{DISCORD}", server.uri()),
                &[AlertKind::Support, AlertKind::Sales, AlertKind::Security],
                Some(quiet),
            ),
        )
        .await
        .unwrap();
    let back = split(
        services,
        vec![
            alert(AlertKind::Support, "<b>Новое обращение №1</b>"),
            alert(AlertKind::Sales, "Продажа на 500 ₽"),
            alert(AlertKind::Security, "<b>Вход заблокирован</b>"),
            alert(AlertKind::Refunds, "Возврат не выбран каналом"),
        ],
    )
    .await;
    assert!(back.is_empty());
    let rows = queue(services).await;
    assert_eq!(rows.len(), 3, "{rows:?}");
    let end = quiet.ends_after(now, offset);
    assert_eq!(end.with_timezone(&offset).hour(), u32::from(quiet.to));
    assert!(end > now && end <= now + Duration::hours(2));
    assert!(rows[0].held && rows[0].next_at == end);
    assert!(rows[1].held && rows[1].next_at == end);
    assert!(!rows[2].held && rows[2].next_at == now);

    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 1);
    let posted = bodies(&server, DISCORD).await;
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0]["embeds"].as_array().unwrap().len(), 1);
    assert_eq!(
        posted[0]["embeds"][0]["title"],
        AlertKind::Security.topic_ru()
    );
    assert_eq!(posted[0]["embeds"][0]["color"], 0x00E5_484D);
    let overview = AlertChannels::new(services).overview().await.unwrap();
    assert_eq!(overview.channels[0].held, 2);

    env.clock.set(end - Duration::minutes(1));
    assert_eq!(sender.round().await.unwrap(), 0);
    env.clock.set(end + Duration::seconds(5));
    assert_eq!(sender.round().await.unwrap(), 2);
    let posted = bodies(&server, DISCORD).await;
    assert_eq!(posted.len(), 2);
    let embeds = posted[1]["embeds"].as_array().unwrap();
    assert_eq!(embeds.len(), 2);
    assert_eq!(embeds[0]["title"], AlertKind::Support.topic_ru());
    assert_eq!(embeds[1]["title"], AlertKind::Sales.topic_ru());
    env.db.cleanup().await;
}

#[tokio::test]
async fn сбой_повторяется_а_удалённый_вебхук_не_повторяется() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = hooks().await;
    let admin = owner(services).await;
    let by_owner = session(admin);
    switch(services, ModuleId::AlertChannels, true, admin).await;
    let channels = AlertChannels::new(services);
    let mut ids = Vec::new();
    for (name, at) in [("Сбой", BROKEN), ("Удалён", GONE), ("Занят", BUSY)] {
        let view = channels
            .create(
                &by_owner,
                &hook(
                    ChannelType::Discord,
                    name,
                    format!("{}{at}", server.uri()),
                    &[AlertKind::Support],
                    None,
                ),
            )
            .await
            .unwrap();
        ids.push(view.id);
    }
    split(
        services,
        vec![alert(AlertKind::Support, "Новое обращение №5")],
    )
    .await;
    let sender = Sender::new(services.clone());
    let now = services.now();
    assert_eq!(sender.round().await.unwrap(), 0);
    let rows = queue(services).await;
    assert_eq!(rows[0].status, "pending");
    assert_eq!(rows[0].attempts, 1);
    assert_eq!(rows[0].next_at, now + Duration::seconds(30));
    assert_eq!(rows[0].error.as_deref(), Some("Discord ответил кодом 500"));
    assert_eq!(rows[1].status, "failed");
    assert!(
        rows[1].error.as_deref().unwrap().contains("вебхук удалён"),
        "{:?}",
        rows[1].error
    );
    assert_eq!(rows[2].status, "pending");
    assert_eq!(rows[2].next_at, now + Duration::seconds(300));
    let overview = channels.overview().await.unwrap();
    let broken = overview.channels.iter().find(|c| c.id == ids[0]).unwrap();
    assert_eq!(broken.failures, 1);
    assert_eq!(broken.pending, 1);
    env.clock.set(now + Duration::seconds(31));
    assert_eq!(sender.round().await.unwrap(), 0);
    let rows = queue(services).await;
    assert_eq!(rows[0].attempts, 2);
    assert_eq!(
        rows[0].next_at,
        now + Duration::seconds(31) + Duration::seconds(120)
    );
    assert_eq!(rows[2].attempts, 1);
    assert_eq!(bodies(&server, GONE).await.len(), 1);

    channels.set_active(&by_owner, ids[0], false).await.unwrap();
    let rows = queue(services).await;
    assert_eq!(rows[0].status, "skipped");
    env.clock.set(now + Duration::hours(25));
    assert_eq!(sender.round().await.unwrap(), 0);
    let rows = queue(services).await;
    assert_eq!(rows[2].status, "skipped");
    env.db.cleanup().await;
}

#[tokio::test]
async fn письмо_одно_на_пачку_и_вебхук_с_подписью() {
    let registry = ModuleRegistry::new(vec![
        Arc::new(MailModule),
        Arc::new(WebhooksModule),
        Arc::new(AlertChannelsModule),
    ])
    .unwrap();
    let Some(env) = env_with_fallbacks(registry, loopback()).await else {
        return;
    };
    let services = &env.services;
    let admin = owner(services).await;
    let by_owner = session(admin);
    let mut config = serde_json::Map::new();
    config.insert("transport".into(), serde_json::json!("resend"));
    config.insert("resend_api_key".into(), serde_json::json!("re_test"));
    config.insert("from_email".into(), serde_json::json!("robot@example.com"));
    config.insert("from_name".into(), serde_json::json!("Сервис"));
    services
        .settings_ops()
        .update_module_config(
            ModuleId::Mail,
            &ModuleConfigUpdate {
                config,
                clear: Vec::new(),
            },
            admin,
        )
        .await
        .unwrap();
    assert!(services.mail().available());
    let resend = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/emails"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "id": "1" })))
        .mount(&resend)
        .await;
    let receiver = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&receiver)
        .await;
    switch(services, ModuleId::AlertChannels, true, admin).await;
    let channels = AlertChannels::new(services);
    let mut input = hook(
        ChannelType::Webhook,
        "CRM",
        String::new(),
        &[AlertKind::Support],
        None,
    );
    input.url = None;
    input.endpoint_id = Some(1);
    assert_eq!(
        channels.create(&by_owner, &input).await.unwrap_err().code(),
        "validation.invalid_value"
    );
    switch(services, ModuleId::Webhooks, true, admin).await;
    let created = Webhooks::new(services)
        .create(
            &by_owner,
            &EndpointInput {
                name: "CRM".into(),
                url: format!("{}/hook", receiver.uri()),
                events: vec!["payment_paid".into()],
            },
        )
        .await
        .unwrap();
    input.endpoint_id = Some(created.endpoint.id);
    let webhook = channels.create(&by_owner, &input).await.unwrap();
    assert_eq!(webhook.target.as_deref(), Some("CRM"));
    assert!(webhook.problem.is_none(), "{:?}", webhook.problem);
    channels
        .create(
            &by_owner,
            &ChannelInput {
                kind: Some(ChannelType::Email),
                name: "Финансы".into(),
                url: None,
                email: Some("ops@example.com".into()),
                endpoint_id: None,
                token: None,
                chat_id: None,
                by_topic: None,
                kinds: vec!["support".into(), "sales".into()],
                quiet: None,
            },
        )
        .await
        .unwrap();
    split(
        services,
        vec![
            alert(
                AlertKind::Support,
                "<b>Новое обращение №7</b>\nКлиент: Алексей",
            ),
            alert(AlertKind::Sales, "<b>Продажа</b> на 500 ₽"),
        ],
    )
    .await;
    let sender = Sender::new(services.clone()).with_mail_base(resend.uri());
    assert_eq!(sender.round().await.unwrap(), 3);
    let letters: Vec<serde_json::Value> = resend
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0]["to"], serde_json::json!(["ops@example.com"]));
    assert_eq!(letters[0]["subject"], "Уведомления панели: 2");
    let html = letters[0]["html"].as_str().unwrap();
    assert!(html.contains("<b>Новое обращение №7</b><br>"), "{html}");
    assert!(html.contains("Канал «Финансы»"), "{html}");
    let hooks = receiver.received_requests().await.unwrap();
    assert_eq!(hooks.len(), 1);
    let header = |name: &str| {
        hooks[0]
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string()
    };
    let id = header("webhook-id");
    assert!(id.starts_with("msg_"), "{id}");
    let timestamp: i64 = header("webhook-timestamp").parse().unwrap();
    let key = signing::key(&created.secret).unwrap();
    assert_eq!(
        header("webhook-signature"),
        signing::signature(&key, &id, timestamp, &hooks[0].body).unwrap()
    );
    let body: serde_json::Value = serde_json::from_slice(&hooks[0].body).unwrap();
    assert_eq!(body["type"], "alert");
    assert_eq!(body["data"]["kind"], "support");
    assert_eq!(body["data"]["critical"], false);
    assert_eq!(body["data"]["text"], "Новое обращение №7\nКлиент: Алексей");
    env.db.cleanup().await;
}

async fn analytics_on(services: &Services, admin: AdminId) {
    switch(services, ModuleId::Analytics, true, admin).await;
    count_again(services).await;
}

async fn count_again(services: &Services) {
    let currency = services.module_context().currency;
    sn_modules::catalog::analytics::spans::refresh(
        services.store(),
        currency,
        Some(Duration::zero()),
    )
    .await
    .unwrap();
}

fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, day, hour, minute, 0)
        .unwrap()
}

const DAILY: Schedule = Schedule {
    day: true,
    week: false,
    month: false,
    hour: 9,
};

#[tokio::test]
async fn отчёт_по_расписанию_уходит_один_раз_каналу_и_группе() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let server = hooks().await;
    let admin = owner(services).await;
    let by_owner = session(admin);
    switch(services, ModuleId::AlertChannels, true, admin).await;
    analytics_on(services, admin).await;
    link_group(services).await;
    let channels = AlertChannels::new(services);
    channels
        .create(
            &by_owner,
            &hook(
                ChannelType::Discord,
                "Финансы",
                format!("{}{DISCORD}", server.uri()),
                &[AlertKind::Reports],
                None,
            ),
        )
        .await
        .unwrap();
    let view = channels.save_reports(&by_owner, DAILY).await.unwrap();
    assert_eq!(view.schedule, DAILY);
    assert!(view.analytics && !view.group);
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert!(
        queue(services).await.is_empty(),
        "только что включённый отчёт задним числом не уходит"
    );

    env.clock.set(at(16, 20, 0));
    let client = telegram_client(services, 7_420).await;
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE clients SET created_at = $1 WHERE id = $2")
        .bind(at(16, 20, 0))
        .bind(client.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    count_again(services).await;
    env.clock.set(at(17, 8, 59));
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert!(queue(services).await.is_empty());
    env.clock.set(at(17, 9, 0));
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "у группы вид выключен"
    );
    let rows = queue(services).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].kind, "reports");
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert_eq!(queue(services).await.len(), 1, "второй раз не уходит");
    let sender = Sender::new(services.clone());
    assert_eq!(sender.round().await.unwrap(), 1);
    let posted = bodies(&server, DISCORD).await;
    let embed = &posted[0]["embeds"][0];
    assert_eq!(embed["title"], "Отчёты");
    let text = embed["description"].as_str().unwrap();
    assert!(
        text.contains("Отчёт за 16\u{a0}ноября, понедельник"),
        "{text}"
    );
    assert!(text.contains("изменение к 15\u{a0}ноября"), "{text}");
    assert!(text.contains("Регистрации: 1 \\(было 0\\)"), "{text}");

    group_route(services, AlertKind::Reports, true, admin).await;
    env.clock.set(at(18, 9, 30));
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].kind, AlertKind::Reports);
    assert_eq!(got[0].path, "/admin/analytics?period=yesterday");
    assert!(
        got[0]
            .html
            .starts_with("📊 <b>Отчёт за 17\u{a0}ноября, вторник</b>"),
        "{}",
        got[0].html
    );
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert_eq!(queue(services).await.len(), 2);
    env.db.cleanup().await;
}

#[tokio::test]
async fn показатели_отчёта_есть_в_бизнес_аналитике() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    analytics_on(services, admin).await;
    for (tab, title, keys) in crate::alert_channels::reports::SECTIONS {
        let found = sn_modules::catalog::analytics::report(
            &services.module_context(),
            tab,
            &sn_modules::catalog::analytics::TabQuery::default(),
            services.now(),
        )
        .await
        .unwrap();
        assert!(!found.preparing);
        for key in keys {
            assert!(found.metric(key).is_some(), "{title}: {key}");
        }
    }
    env.db.cleanup().await;
}

#[tokio::test]
async fn без_каналов_уведомлений_и_аналитики_отчётов_нет() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let by_owner = session(admin);
    let channels = AlertChannels::new(services);
    assert!(!services.alerts().kinds().contains(&AlertKind::Reports));
    for code in [
        channels.save_reports(&by_owner, DAILY).await.unwrap_err(),
        channels.send_report(&by_owner).await.unwrap_err(),
        channels.preview_report().await.unwrap_err(),
    ] {
        assert_eq!(code.code(), "module.disabled");
    }
    switch(services, ModuleId::AlertChannels, true, admin).await;
    assert!(services.alerts().kinds().contains(&AlertKind::Reports));
    link_group(services).await;
    channels.save_reports(&by_owner, DAILY).await.unwrap();
    env.clock.set(at(17, 9, 5));
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "вид не отмечен ни у группы, ни у каналов"
    );
    group_route(services, AlertKind::Reports, true, admin).await;
    env.clock.set(at(18, 9, 5));
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "«Бизнес-аналитика» выключена"
    );
    assert_eq!(channels.preview_report().await.unwrap().state, "off");
    analytics_on(services, admin).await;
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "пропущенный отчёт не догоняет"
    );
    switch(services, ModuleId::AlertChannels, false, admin).await;
    env.clock.set(at(19, 9, 5));
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert!(!services.alerts().kinds().contains(&AlertKind::Reports));
    switch(services, ModuleId::AlertChannels, true, admin).await;
    env.clock.set(at(20, 9, 5));
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(queue(services).await.is_empty());
    env.db.cleanup().await;
}

#[tokio::test]
async fn отчёт_по_кнопке_уходит_сразу_и_не_меняет_расписание() {
    let Some(env) = local_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let by_owner = session(admin);
    switch(services, ModuleId::AlertChannels, true, admin).await;
    let channels = AlertChannels::new(services);
    let refused = channels.send_report(&by_owner).await.unwrap_err();
    assert!(
        refused.to_string().contains("«Бизнес-аналитики»"),
        "{refused}"
    );
    analytics_on(services, admin).await;
    let refused = channels.send_report(&by_owner).await.unwrap_err();
    assert!(refused.to_string().contains("некому"), "{refused}");
    link_group(services).await;
    group_route(services, AlertKind::Reports, true, admin).await;
    let weekly = Schedule {
        day: false,
        week: true,
        ..DAILY
    };
    channels.save_reports(&by_owner, weekly).await.unwrap();
    assert_eq!(channels.send_report(&by_owner).await.unwrap(), Period::Week);
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0]
            .html
            .starts_with("📊 <b>Отчёт за неделю, 9–15\u{a0}ноября</b>"),
        "{}",
        got[0].html
    );
    assert!(services.alerts().collect().await.unwrap().is_empty());
    channels.send_report(&by_owner).await.unwrap();
    env.clock.set(at(16, 15, 30));
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "просьба старше 15 минут отменяется"
    );
    env.clock.set(at(23, 9, 0));
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].html.contains("16–22\u{a0}ноября"), "{}", got[0].html);
    env.clock.set(at(23, 10, 0));
    channels
        .save_reports(
            &by_owner,
            Schedule {
                day: true,
                ..weekly
            },
        )
        .await
        .unwrap();
    assert!(services.alerts().collect().await.unwrap().is_empty());
    channels
        .save_reports(
            &by_owner,
            Schedule {
                hour: 8,
                day: true,
                ..weekly
            },
        )
        .await
        .unwrap();
    env.clock.set(at(24, 8, 0));
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].html.contains("Отчёт за 23\u{a0}ноября"),
        "{}",
        got[0].html
    );
    env.db.cleanup().await;
}
