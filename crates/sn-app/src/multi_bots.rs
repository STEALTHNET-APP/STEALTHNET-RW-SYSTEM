use sn_bot::{Bot, BotConfig};
use sn_services::{BotRuntime, BotState, Services};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const TICK: Duration = Duration::from_secs(5);
const STOP_WAIT: Duration = Duration::from_secs(10);

struct Running {
    token: String,
    stop: CancellationToken,
    runtime: Arc<BotRuntime>,
    task: JoinHandle<()>,
    shown: Option<String>,
}

fn shown(state: &BotState) -> String {
    match state {
        BotState::Running { username, .. } => {
            format!("running:{}", username.as_deref().unwrap_or_default())
        }
        BotState::Failed {
            problem, detail, ..
        } => format!(
            "failed:{problem:?}:{}",
            detail.as_deref().unwrap_or_default()
        ),
        other => format!("{other:?}"),
    }
}

async fn halt(services: &Services, bot_id: i64, running: Running) {
    running.stop.cancel();
    let mut task = running.task;
    if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
        task.abort();
        tracing::warn!(
            bot = bot_id,
            "дополнительный бот не остановился за 10 секунд"
        );
    }
    services.forget_extra_runtime(bot_id);
    if let Err(err) = services
        .multi_bots()
        .set_status(bot_id, &BotState::Off)
        .await
    {
        tracing::warn!(bot = bot_id, error = %err, "состояние остановленного бота не сохранено");
    }
}

pub async fn supervise(
    services: Services,
    config: BotConfig,
    run_bots: bool,
    cancel: CancellationToken,
) {
    let mut running: HashMap<i64, Running> = HashMap::new();
    loop {
        if let Err(err) = services.multi_bots().refresh().await {
            tracing::warn!(error = %err, "список дополнительных ботов не прочитан");
        }
        if run_bots {
            let wanted = services.extra_bots();
            let gone: Vec<i64> = running
                .iter()
                .filter(|(bot_id, bot)| {
                    bot.task.is_finished()
                        || !wanted
                            .iter()
                            .any(|extra| extra.bot_id == **bot_id && extra.token == bot.token)
                })
                .map(|(bot_id, _)| *bot_id)
                .collect();
            for bot_id in gone {
                if let Some(bot) = running.remove(&bot_id) {
                    halt(&services, bot_id, bot).await;
                    tracing::info!(bot = bot_id, "дополнительный бот остановлен");
                }
            }
            for extra in wanted.iter() {
                if running.contains_key(&extra.bot_id) {
                    continue;
                }
                let (bot, runtime) = Bot::extra(&services, extra, config.clone());
                let stop = cancel.child_token();
                let token = stop.clone();
                let bot_id = extra.bot_id;
                let task = tokio::spawn(async move {
                    if let Err(err) = bot.run(token).await {
                        tracing::error!(bot = bot_id, error = %err, "дополнительный бот остановился с ошибкой");
                    }
                });
                tracing::info!(bot = bot_id, "дополнительный бот запущен");
                running.insert(
                    bot_id,
                    Running {
                        token: extra.token.clone(),
                        stop,
                        runtime,
                        task,
                        shown: None,
                    },
                );
            }
            for (bot_id, bot) in running.iter_mut() {
                let state = bot.runtime.state();
                let now = shown(&state);
                if bot.shown.as_deref() == Some(now.as_str()) {
                    continue;
                }
                match services.multi_bots().set_status(*bot_id, &state).await {
                    Ok(()) => bot.shown = Some(now),
                    Err(err) => {
                        tracing::warn!(bot = *bot_id, error = %err, "состояние дополнительного бота не сохранено")
                    }
                }
            }
        }
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = services.extra_bots_changed().notified() => {}
            _ = tokio::time::sleep(TICK) => {}
        }
    }
    for (bot_id, bot) in running.drain() {
        halt(&services, bot_id, bot).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_modules::ModuleRegistry;
    use sn_payments::ProviderRegistry;
    use sn_services::{EnvFallbacks, ServiceDeps, SystemClock};
    use sn_store::SecretBox;
    use sn_store::testing::test_store;
    use std::sync::Mutex;
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PRIMARY: &str = "123456:TEST-primary-token-abcdefgh";
    const EXTRA: &str = "777001:EXTRA-secret-token-abcdefgh";

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match self.0.lock() {
                Ok(mut kept) => kept.extend_from_slice(buf),
                Err(poisoned) => poisoned.into_inner().extend_from_slice(buf),
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
        type Writer = Captured;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    impl Captured {
        fn text(&self) -> String {
            match self.0.lock() {
                Ok(kept) => String::from_utf8_lossy(&kept).into_owned(),
                Err(poisoned) => String::from_utf8_lossy(&poisoned.into_inner()).into_owned(),
            }
        }
    }

    async fn state_of(services: &Services) -> serde_json::Value {
        let view = services.multi_bots().list().await.unwrap();
        view.bots
            .first()
            .map(|bot| bot.status.clone())
            .unwrap_or_default()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn супервизор_запускает_и_гасит_доп_бота_и_не_пишет_токен_в_журнал() {
        let logs = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let Some(db) = test_store().await else { return };
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex(r"/getMe$"))
            .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
                "ok": false, "error_code": 401, "description": "Unauthorized"
            })))
            .mount(&server)
            .await;
        let services = Services::new(ServiceDeps {
            store: db.store.clone(),
            payments: Arc::new(ProviderRegistry::builtin()),
            modules: Arc::new(ModuleRegistry::catalog_only()),
            secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
            clock: Arc::new(SystemClock),
            env: EnvFallbacks {
                bot_token: Some(PRIMARY.into()),
                ..EnvFallbacks::default()
            },
        });
        services.reload().await.unwrap();
        let admin = services
            .auth()
            .upsert_owner("owner@example.com", "пароль-владельца-супервизора")
            .await
            .unwrap()
            .0;
        services
            .multi_bots()
            .add("Резерв", EXTRA, admin)
            .await
            .unwrap();
        let cancel = CancellationToken::new();
        let config = BotConfig {
            api_base: server.uri(),
            ..BotConfig::default()
        };
        let task = tokio::spawn(supervise(services.clone(), config, true, cancel.clone()));
        let started = std::time::Instant::now();
        loop {
            let state = state_of(&services).await;
            if state["state"] == "failed" && state["problem"] == "bad_token" {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(15), "{state}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let started = std::time::Instant::now();
        loop {
            let stored: serde_json::Value = sqlx::query_scalar("SELECT status FROM multi_bots")
                .fetch_one(services.store().pool())
                .await
                .unwrap();
            if stored["problem"] == "bad_token" {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(15), "{stored}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        services
            .multi_bots()
            .set_enabled(777_001, false, admin)
            .await
            .unwrap();
        let started = std::time::Instant::now();
        while services.extra_runtime(777_001).is_some() {
            assert!(started.elapsed() < Duration::from_secs(15));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(state_of(&services).await["state"], "off");
        cancel.cancel();
        task.await.unwrap();
        let text = logs.text();
        assert!(text.contains("дополнительный бот запущен"), "{text}");
        assert!(text.contains("дополнительный бот остановлен"), "{text}");
        assert!(!text.contains("EXTRA-secret-token"), "{text}");
        assert!(!text.contains("TEST-primary-token"), "{text}");
        db.cleanup().await;
    }
}
