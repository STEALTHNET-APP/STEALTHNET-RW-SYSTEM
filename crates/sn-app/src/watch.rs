use sn_services::Services;
use sn_services::bot_webhook::UPDATES_CHANNEL;
use sn_services::server_clock::REPORT_EVERY;
use sn_services::settings::SETTINGS_CHANNEL;
use sn_services::support::live;
use sqlx::postgres::PgListener;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const RECONNECT_DELAY: Duration = Duration::from_secs(5);
const PROXY_FIRST: Duration = Duration::from_secs(15);
const CLOCK_FIRST: Duration = Duration::from_secs(15);

pub async fn proxy(services: Services, cancel: CancellationToken) {
    let mut wait = PROXY_FIRST;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(wait) => {}
        }
        wait = sn_services::egress::WATCH_EVERY;
        if services.pause_gate().is_paused() {
            continue;
        }
        if let Err(err) = services.egress_ops().watch().await {
            tracing::warn!(error = %err, "проверка прокси не прошла");
        }
    }
}

pub async fn clock(services: Services, cancel: CancellationToken) {
    report_clock(services, CLOCK_FIRST, REPORT_EVERY, cancel).await;
}

async fn report_clock(
    services: Services,
    first: Duration,
    every: Duration,
    cancel: CancellationToken,
) {
    let mut wait = first;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(wait) => {}
        }
        wait = every;
        if services.pause_gate().is_paused() {
            continue;
        }
        if let Err(err) = services.server_clock_ops().report().await {
            tracing::debug!(error = %err, "расхождение часов не записано");
        }
    }
}

async fn reload(services: &Services) {
    if let Err(err) = services.reload().await {
        tracing::warn!(error = %err, "настройки не перечитаны");
    }
}

async fn listen(services: &Services, cancel: &CancellationToken) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(services.store().pool()).await?;
    let support: String = sqlx::query_scalar(live::CHANNEL_QUERY)
        .fetch_one(&mut listener)
        .await?;
    listener
        .listen_all([SETTINGS_CHANNEL, UPDATES_CHANNEL, support.as_str()])
        .await?;
    reload(services).await;
    services.bot_updates_signal().notify_one();
    services.support_live().resync();
    let own = services.instance_id().to_string();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            message = listener.try_recv() => match message? {
                Some(notification) if notification.channel() == support => {
                    services.support_live().notified(notification.payload());
                }
                Some(notification) if notification.channel() == UPDATES_CHANNEL => {
                    if notification.payload() != own {
                        services.bot_updates_signal().notify_one();
                    }
                }
                Some(notification) if notification.payload() == own => {}
                Some(_) => {
                    tracing::info!("настройки изменены в другом процессе, перечитываем");
                    reload(services).await;
                }
                None => {
                    tracing::warn!("связь с базой для уведомлений о настройках восстановлена");
                    reload(services).await;
                    services.bot_updates_signal().notify_one();
                    services.support_live().resync();
                }
            }
        }
    }
}

pub async fn settings_changes(services: Services, cancel: CancellationToken) {
    loop {
        match listen(&services, &cancel).await {
            Ok(()) => return,
            Err(err) => {
                tracing::warn!(error = %err, "подписка на изменения настроек прервалась");
            }
        }
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(RECONNECT_DELAY) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_bot::{Bot, BotConfig};
    use sn_domain::ids::AdminId;
    use sn_domain::settings::UpdatesMode;
    use sn_modules::ModuleRegistry;
    use sn_payments::ProviderRegistry;
    use sn_services::bot_webhook::Inbound;
    use sn_services::settings::BotUpdate;
    use sn_services::{BotState, EnvFallbacks, ServiceDeps, SystemClock};
    use sn_store::SecretBox;
    use std::sync::Arc;
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const TOKEN: &str = "123456:TEST-two-processes-token-0000";

    fn ok(result: serde_json::Value) -> ResponseTemplate {
        ResponseTemplate::new(200)
            .set_body_json(serde_json::json!({ "ok": true, "result": result }))
    }

    fn process(store: &sn_store::Store, key: &str) -> Services {
        Services::new(ServiceDeps {
            store: store.clone(),
            payments: Arc::new(ProviderRegistry::builtin()),
            modules: Arc::new(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()),
            secrets: Some(SecretBox::from_base64(key).unwrap()),
            clock: Arc::new(SystemClock),
            env: EnvFallbacks {
                bot_token: Some(TOKEN.into()),
                public_url: Some("https://panel.example.com".into()),
                ..EnvFallbacks::default()
            },
        })
    }

    async fn bot_api() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex(r"/getMe$"))
            .respond_with(ok(serde_json::json!({
                "id": 123_456, "is_bot": true, "first_name": "Бот", "username": "two_process_bot"
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path_regex(r"/getWebhookInfo$"))
            .respond_with(ok(
                serde_json::json!({ "url": "", "pending_update_count": 0 }),
            ))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path_regex(r"/getUpdates$"))
            .respond_with(ok(serde_json::json!([])).set_delay(Duration::from_millis(100)))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path_regex(r"/sendMessage$"))
            .respond_with(ok(serde_json::json!({
                "message_id": 10, "chat": {"id": 1, "type": "private"}, "date": 0
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path_regex(
                r"/(setWebhook|deleteWebhook|setMyCommands|deleteMyCommands|setChatMenuButton)$",
            ))
            .respond_with(ok(serde_json::json!(true)))
            .mount(&server)
            .await;
        server
    }

    async fn called(server: &MockServer, name: &str, chat: Option<i64>) -> bool {
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|r| r.url.path().ends_with(&format!("/{name}")))
            .any(|r| match chat {
                Some(chat) => serde_json::from_slice::<serde_json::Value>(&r.body)
                    .is_ok_and(|body| body["chat_id"] == chat),
                None => true,
            })
    }

    async fn wait(what: &str, deadline: Duration, mut check: impl AsyncFnMut() -> bool) {
        let until = tokio::time::Instant::now() + deadline;
        while tokio::time::Instant::now() < until {
            if check().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("не дождались: {what}");
    }

    #[tokio::test]
    async fn расхождение_часов_записывается_для_админки_и_снимается_само() {
        let Some(db) = sn_store::testing::test_store().await else {
            return;
        };
        let services = process(&db.store, &SecretBox::generate_key_base64());
        services.reload().await.unwrap();
        let cancel = CancellationToken::new();
        let watcher = tokio::spawn(report_clock(
            services.clone(),
            Duration::from_millis(20),
            Duration::from_millis(20),
            cancel.clone(),
        ));
        let telegram = services.now() - Duration::from_secs(7_200);
        services.server_clock().answered(telegram);
        services.server_clock().answered(telegram);
        wait(
            "расхождение записано",
            Duration::from_secs(6),
            async || {
                services
                    .server_clock_ops()
                    .notice()
                    .await
                    .unwrap()
                    .is_some_and(|drift| drift.seconds >= 7_200)
            },
        )
        .await;
        services.server_clock().answered(services.now());
        wait(
            "запись снята",
            Duration::from_secs(6),
            async || {
                services
                    .server_clock_ops()
                    .notice()
                    .await
                    .unwrap()
                    .is_none()
            },
        )
        .await;
        cancel.cancel();
        watcher.await.unwrap();
        db.cleanup().await;
    }

    #[tokio::test]
    async fn события_поддержки_из_базы_доходят_до_открытых_потоков() {
        let Some(db) = sn_store::testing::test_store().await else {
            return;
        };
        let services = process(&db.store, &SecretBox::generate_key_base64());
        services.reload().await.unwrap();
        let (client, _) = services
            .clients()
            .ensure_telegram(
                &sn_domain::client::TelegramProfile {
                    id: 9_404,
                    username: None,
                    first_name: Some("Вера".into()),
                    last_name: None,
                    language_code: Some("ru".into()),
                    is_premium: false,
                },
                sn_domain::client::RegistrationSource::Bot,
                None,
            )
            .await
            .unwrap();
        let mut stream = services.support_live().client(client.id).unwrap();
        let cancel = CancellationToken::new();
        let watcher = tokio::spawn(settings_changes(services.clone(), cancel.clone()));
        let next = async |stream: &mut live::LiveStream| {
            tokio::time::timeout(Duration::from_secs(6), stream.next())
                .await
                .expect("событие не пришло")
        };
        assert_eq!(next(&mut stream).await, live::Delivery::Resync);
        let id = services
            .support()
            .from_telegram(client.id, "Не открывается приложение", None)
            .await
            .unwrap();
        let sn_services::support::Delivered::Opened(id) = id else {
            panic!("обращение должно открыться");
        };
        let mut kinds = Vec::new();
        while kinds.len() < 2 {
            let live::Delivery::Changes(changes) = next(&mut stream).await else {
                panic!("ждали изменения обращения");
            };
            kinds.extend(changes.into_iter().map(|change| {
                assert_eq!(change.id, id);
                change.kind
            }));
        }
        assert_eq!(kinds, [live::LiveKind::New, live::LiveKind::Message]);
        cancel.cancel();
        watcher.await.unwrap();
        db.cleanup().await;
    }

    #[tokio::test]
    async fn обновление_из_вебхука_доходит_до_бота_в_другом_процессе() {
        let Some(db) = sn_store::testing::test_store().await else {
            return;
        };
        let key = SecretBox::generate_key_base64();
        let web = process(&db.store, &key);
        let bot = process(&db.store, &key);
        web.reload().await.unwrap();
        bot.reload().await.unwrap();
        let api = bot_api().await;
        let cancel = CancellationToken::new();
        let watcher = tokio::spawn(settings_changes(bot.clone(), cancel.clone()));
        let config = BotConfig {
            api_base: api.uri(),
            poll_timeout: Duration::from_secs(1),
            workers: 2,
            queue_recheck: Duration::from_secs(120),
            webhook_check_every: Duration::from_secs(120),
            ..BotConfig::default()
        };
        let runner = tokio::spawn(Bot::new(bot.clone(), config).run(cancel.clone()));
        wait(
            "бот запустился опросом",
            Duration::from_secs(6),
            async || matches!(bot.bot_runtime().state(), BotState::Running { .. }),
        )
        .await;
        assert_eq!(web.bot_runtime().state(), BotState::Off);

        web.settings_ops()
            .update_bot(
                &BotUpdate {
                    updates: Some(UpdatesMode::Webhook),
                    ..BotUpdate::default()
                },
                AdminId(1),
            )
            .await
            .unwrap();
        wait(
            "процесс бота узнал о вебхуке и выставил его",
            Duration::from_secs(6),
            async || called(&api, "setWebhook", None).await,
        )
        .await;
        assert_eq!(bot.settings().bot_updates.mode, UpdatesMode::Webhook);
        assert_eq!(bot.bot_webhook_keys(), web.bot_webhook_keys());

        let keys = web.bot_webhook_keys().unwrap();
        let update = serde_json::json!({
            "update_id": 77,
            "message": {
                "message_id": 77,
                "from": {"id": 9_303, "is_bot": false, "first_name": "Ксения", "language_code": "ru"},
                "chat": {"id": 9_303, "type": "private"},
                "date": 1,
                "text": "/start"
            }
        });
        let accepted = web
            .bot_webhook()
            .accept(
                &keys.path_segment(),
                Some(&keys.header_token()),
                update.to_string().as_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(accepted, Inbound::Queued(77));
        wait(
            "бот в другом процессе ответил",
            Duration::from_secs(4),
            async || called(&api, "sendMessage", Some(9_303)).await,
        )
        .await;
        cancel.cancel();
        runner.await.unwrap().unwrap();
        watcher.await.unwrap();
        db.cleanup().await;
    }
}
