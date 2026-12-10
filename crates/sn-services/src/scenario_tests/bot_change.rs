use super::*;
use crate::settings::BotUpdate;

const TRIAL: &str = "123456:TEST-trial-token-abcdefghijk";
const TRIAL_REISSUED: &str = "123456:TEST-trial-token-reissued-00";
const TRIAL_ID: i64 = 123_456;
const REAL: &str = "777001:TEST-real-token-abcdefghijkl";
const REAL_ID: i64 = 777_001;
const RESERVE: &str = "888002:TEST-reserve-token-abcdefghi";
const RESERVE_ID: i64 = 888_002;

async fn trial_env() -> Option<Env> {
    env_with_fallbacks(
        ModuleRegistry::catalog_only(),
        EnvFallbacks {
            bot_token: Some(TRIAL.into()),
            ..EnvFallbacks::default()
        },
    )
    .await
}

async fn restarted(env: &Env, token: Option<&str>) -> Services {
    let services = Services::new(ServiceDeps {
        store: env.db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: None,
        clock: env.clock.clone(),
        env: EnvFallbacks {
            bot_token: token.map(Into::into),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    services
}

async fn connect(services: &Services, token: &str, admin: AdminId) {
    services
        .settings_ops()
        .update_bot(
            &BotUpdate {
                token: Some(token.into()),
                ..BotUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
}

async fn refused(services: &Services, client: ClientId, bot: i64) -> bool {
    services
        .multi_bots()
        .unreachable(client, Some(bot))
        .await
        .unwrap()
}

async fn mark(services: &Services, client: ClientId) -> (bool, Option<i64>) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as("SELECT bot_unreachable, bot_unreachable_by FROM clients WHERE id = $1")
        .bind(client.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn chosen(services: &Services, client: ClientId) -> Option<i64> {
    services
        .multi_bots()
        .choose(client)
        .await
        .unwrap()
        .and_then(|choice| choice.bot_id)
}

#[tokio::test]
async fn после_смены_бота_отметки_прежнего_снимаются_а_отметки_нового_остаются() {
    let Some(env) = trial_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let lost = telegram_client(services, 5_200_000_001).await;
    let open = telegram_client(services, 5_200_000_002).await;
    assert!(!refused(services, lost, TRIAL_ID).await);
    assert_eq!(mark(services, lost).await, (true, Some(TRIAL_ID)));

    connect(services, REAL, admin).await;
    assert_eq!(services.primary_bot_id(), Some(REAL_ID));
    assert_eq!(mark(services, lost).await, (false, None));
    assert_eq!(mark(services, open).await, (false, None));

    assert!(!refused(services, open, REAL_ID).await);
    services.reload().await.unwrap();
    assert_eq!(mark(services, open).await, (true, Some(REAL_ID)));
    assert_eq!(mark(services, lost).await, (false, None));
    env.db.cleanup().await;
}

#[tokio::test]
async fn новый_токен_того_же_бота_отметки_не_снимает() {
    let Some(env) = trial_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 5_200_000_011).await;
    refused(services, client, TRIAL_ID).await;

    connect(services, TRIAL_REISSUED, admin).await;
    assert_eq!(
        services.primary_bot_token().as_deref(),
        Some(TRIAL_REISSUED)
    );
    assert_eq!(mark(services, client).await, (true, Some(TRIAL_ID)));
    env.db.cleanup().await;
}

#[tokio::test]
async fn смена_токена_на_сервере_видна_после_перезапуска() {
    let Some(env) = trial_env().await else { return };
    let client = telegram_client(&env.services, 5_200_000_021).await;
    refused(&env.services, client, TRIAL_ID).await;

    for token in [Some(TRIAL), Some(TRIAL_REISSUED), None] {
        let services = restarted(&env, token).await;
        assert_eq!(mark(&services, client).await, (true, Some(TRIAL_ID)));
    }
    let services = restarted(&env, Some(REAL)).await;
    assert_eq!(mark(&services, client).await, (false, None));
    env.db.cleanup().await;
}

#[tokio::test]
async fn опоздавший_отказ_прежнего_бота_клиента_не_закрывает() {
    let Some(env) = trial_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let client = telegram_client(services, 5_200_000_031).await;
    connect(services, REAL, admin).await;

    assert!(refused(services, client, TRIAL_ID).await);
    assert_eq!(mark(services, client).await, (false, None));
    assert_eq!(chosen(services, client).await, Some(REAL_ID));
    let mut conn = services.store().conn().await.unwrap();
    assert!(
        conn.multi_bots()
            .of_client(client)
            .await
            .unwrap()
            .is_empty()
    );
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn смена_основного_бота_снимает_отметку_и_при_дополнительных_ботах() {
    let Some(env) = trial_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    services
        .multi_bots()
        .add("Резерв", RESERVE, admin)
        .await
        .unwrap();
    let client = telegram_client(services, 5_200_000_041).await;
    assert!(!refused(services, client, TRIAL_ID).await);
    assert_eq!(mark(services, client).await, (true, Some(TRIAL_ID)));
    assert_eq!(chosen(services, client).await, None);

    connect(services, REAL, admin).await;
    assert_eq!(mark(services, client).await, (false, None));
    assert_eq!(chosen(services, client).await, Some(REAL_ID));

    assert!(!refused(services, client, REAL_ID).await);
    assert_eq!(mark(services, client).await, (true, Some(REAL_ID)));
    services.reload().await.unwrap();
    assert_eq!(mark(services, client).await, (true, Some(REAL_ID)));
    env.db.cleanup().await;
}

#[tokio::test]
async fn включённый_снова_дополнительный_бот_снимает_отметку_основного() {
    let Some(env) = trial_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let ops = services.multi_bots();
    ops.add("Резерв", RESERVE, admin).await.unwrap();
    let client = telegram_client(services, 5_200_000_051).await;
    let reserve = services.scoped_to(&services.extra_bots()[0]);
    reserve
        .clients()
        .ensure_telegram(&profile(5_200_000_051), RegistrationSource::Bot, None)
        .await
        .unwrap();
    ops.set_enabled(RESERVE_ID, false, admin).await.unwrap();
    assert!(!refused(services, client, TRIAL_ID).await);
    services.reload().await.unwrap();
    assert_eq!(mark(services, client).await, (true, Some(TRIAL_ID)));

    ops.set_enabled(RESERVE_ID, true, admin).await.unwrap();
    assert_eq!(mark(services, client).await, (false, None));
    env.db.cleanup().await;
}
