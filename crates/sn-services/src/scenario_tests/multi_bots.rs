use super::*;
use crate::auth::{ClientLogin, INIT_DATA_BAD, INIT_DATA_OLD, sign_init_data};
use crate::multi_bots::valid_token;

const PRIMARY: &str = "123456:TEST-primary-token-abcdefgh";
const EXTRA: &str = "777001:TEST-extra-token-abcdefghijk";
const OTHER: &str = "888002:TEST-other-token-abcdefghijk";
const EXTRA_ID: i64 = 777_001;
const PRIMARY_ID: i64 = 123_456;

async fn bots_env() -> Option<Env> {
    env_with_fallbacks(
        ModuleRegistry::catalog_only(),
        EnvFallbacks {
            bot_token: Some(PRIMARY.into()),
            ..EnvFallbacks::default()
        },
    )
    .await
}

fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn signed(telegram_id: i64, opened: DateTime<Utc>, bot: &str) -> String {
    let user = format!(r#"{{"id":{telegram_id},"first_name":"Алексей","language_code":"ru"}}"#);
    let auth_date = opened.timestamp().to_string();
    let hash = sign_init_data(&[("auth_date", &auth_date), ("user", &user)], bot);
    format!("auth_date={auth_date}&user={}&hash={hash}", encoded(&user))
}

async fn open(env: &Env, telegram_id: i64, bot: &str) -> ServiceResult<ClientLogin> {
    env.services
        .auth()
        .miniapp_login(&signed(telegram_id, start(), bot), &meta("203.0.113.41"))
        .await
}

async fn session_bot(services: &Services, session: i64) -> Option<i64> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT bot_id FROM client_sessions WHERE id = $1")
        .bind(session)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn rows(services: &Services, client: ClientId) -> Vec<(i64, bool)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT bot_id, unreachable FROM client_bots WHERE client_id = $1 ORDER BY bot_id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn unreachable_flag(services: &Services, client: ClientId) -> bool {
    let mut conn = services.store().conn().await.unwrap();
    conn.clients().get(client).await.unwrap().bot_unreachable
}

async fn audit_actions(services: &Services) -> Vec<(String, serde_json::Value)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT action, details FROM audit_log WHERE action LIKE 'multi_bot.%' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

fn scoped(services: &Services) -> Services {
    let extra = services.extra_bots();
    let bot = extra
        .iter()
        .find(|bot| bot.bot_id == EXTRA_ID)
        .expect("дополнительный бот в реестре");
    services.scoped_to(bot)
}

#[tokio::test]
async fn вход_в_мини_приложение_проверяется_токеном_того_бота_откуда_пришёл_клиент() {
    let Some(env) = bots_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    services
        .multi_bots()
        .add("Резерв", EXTRA, admin)
        .await
        .unwrap();

    let via_extra = open(&env, 5_100_000_001, EXTRA).await.unwrap();
    let session = via_extra.principal.session_id.unwrap();
    assert_eq!(session_bot(services, session).await, Some(EXTRA_ID));
    let bound = services
        .for_client_session(&via_extra.principal)
        .await
        .unwrap();
    assert_eq!(bound.extra_bot_id(), Some(EXTRA_ID));
    assert_eq!(bound.bot_token().as_deref(), Some(EXTRA));
    assert_eq!(
        rows(services, via_extra.principal.client_id).await,
        vec![(EXTRA_ID, false)]
    );

    let via_primary = open(&env, 5_100_000_002, PRIMARY).await.unwrap();
    let session = via_primary.principal.session_id.unwrap();
    assert_eq!(session_bot(services, session).await, None);
    let bound = services
        .for_client_session(&via_primary.principal)
        .await
        .unwrap();
    assert_eq!(bound.extra_bot_id(), None);
    assert_eq!(bound.bot_token().as_deref(), Some(PRIMARY));

    assert_eq!(code(open(&env, 5_100_000_003, OTHER).await), INIT_DATA_BAD);
    let old = signed(5_100_000_004, start() - Duration::hours(3), EXTRA);
    assert_eq!(
        code(
            services
                .auth()
                .miniapp_login(&old, &meta("203.0.113.42"))
                .await
        ),
        INIT_DATA_OLD
    );

    services
        .multi_bots()
        .set_enabled(EXTRA_ID, false, admin)
        .await
        .unwrap();
    assert_eq!(code(open(&env, 5_100_000_001, EXTRA).await), INIT_DATA_BAD);
    let fallback = services
        .for_client_session(&via_extra.principal)
        .await
        .unwrap();
    assert_eq!(fallback.extra_bot_id(), None);
    env.db.cleanup().await;
}

#[tokio::test]
async fn без_дополнительных_ботов_вход_и_уведомления_как_раньше() {
    let Some(env) = bots_env().await else { return };
    let services = &env.services;
    assert!(!services.multi_bot_active());
    let login = open(&env, 5_100_000_010, PRIMARY).await.unwrap();
    let client = login.principal.client_id;
    assert_eq!(
        session_bot(services, login.principal.session_id.unwrap()).await,
        None
    );
    let again = telegram_client(services, 5_100_000_010).await;
    assert_eq!(again, client);
    assert!(rows(services, client).await.is_empty());
    let chosen = services.multi_bots().choose(client).await.unwrap().unwrap();
    assert_eq!((chosen.bot_id, chosen.extra), (Some(PRIMARY_ID), false));
    assert_eq!(chosen.token, PRIMARY);
    let targets = services.multi_bots().targets(client).await.unwrap();
    assert_eq!(targets.len(), 1);
    assert!(
        !services
            .multi_bots()
            .unreachable(client, Some(PRIMARY_ID))
            .await
            .unwrap()
    );
    assert!(unreachable_flag(services, client).await);
    assert!(rows(services, client).await.is_empty());
    let bound = services.for_client_session(&login.principal).await.unwrap();
    assert!(!bound.is_extra_bot());
    env.db.cleanup().await;
}

#[tokio::test]
async fn уведомления_идут_через_последнего_доступного_бота_клиента() {
    let Some(env) = bots_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    services
        .multi_bots()
        .add("Резерв", EXTRA, admin)
        .await
        .unwrap();
    let client = telegram_client(services, 5_100_000_020).await;
    assert_eq!(rows(services, client).await, vec![(PRIMARY_ID, false)]);
    let extra = scoped(services);
    let (same, created) = extra
        .clients()
        .ensure_telegram(&profile(5_100_000_020), RegistrationSource::Bot, None)
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(same.id, client);
    sqlx::query("UPDATE client_bots SET seen_at = now() - interval '1 hour' WHERE bot_id = $1")
        .bind(PRIMARY_ID)
        .execute(services.store().pool())
        .await
        .unwrap();
    let chosen = services.multi_bots().choose(client).await.unwrap().unwrap();
    assert_eq!((chosen.bot_id, chosen.extra), (Some(EXTRA_ID), true));
    assert_eq!(chosen.token, EXTRA);
    let targets: Vec<Option<i64>> = services
        .multi_bots()
        .targets(client)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.bot_id)
        .collect();
    assert_eq!(targets, vec![Some(PRIMARY_ID), Some(EXTRA_ID)]);

    assert!(
        services
            .multi_bots()
            .unreachable(client, Some(EXTRA_ID))
            .await
            .unwrap()
    );
    assert!(!unreachable_flag(services, client).await);
    let chosen = services.multi_bots().choose(client).await.unwrap().unwrap();
    assert_eq!(chosen.bot_id, Some(PRIMARY_ID));

    assert!(
        !services
            .multi_bots()
            .unreachable(client, Some(PRIMARY_ID))
            .await
            .unwrap()
    );
    assert!(unreachable_flag(services, client).await);
    assert!(
        services
            .multi_bots()
            .choose(client)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        services
            .multi_bots()
            .targets(client)
            .await
            .unwrap()
            .is_empty()
    );

    extra
        .clients()
        .ensure_telegram(&profile(5_100_000_020), RegistrationSource::Bot, None)
        .await
        .unwrap();
    assert_eq!(
        rows(services, client).await,
        vec![(PRIMARY_ID, true), (EXTRA_ID, false)]
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn добавление_и_удаление_бота_пишут_журнал_и_не_показывают_токен() {
    let Some(env) = bots_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let ops = services.multi_bots();
    assert_eq!(code(ops.add("  ", EXTRA, admin).await), "multi_bots.name");
    assert_eq!(
        code(ops.add("Резерв", "777001:короткий", admin).await),
        "multi_bots.token"
    );
    assert_eq!(
        code(ops.add("Основной", PRIMARY, admin).await),
        "multi_bots.primary"
    );
    let added = ops.add("  Резерв  ", EXTRA, admin).await.unwrap();
    assert_eq!(added.name, "Резерв");
    assert_eq!(added.bot_id, EXTRA_ID);
    assert!(added.enabled);
    assert_eq!(
        code(ops.add("Ещё раз", EXTRA, admin).await),
        "multi_bots.exists"
    );
    assert_eq!(services.extra_token(EXTRA_ID).as_deref(), Some(EXTRA));

    let listed = ops.list().await.unwrap();
    assert_eq!(listed.bots.len(), 1);
    assert!(listed.primary.is_some());
    let shown = serde_json::to_string(&listed).unwrap();
    assert!(!shown.contains("TEST-extra-token"), "{shown}");
    assert!(!shown.contains("TEST-primary-token"), "{shown}");
    assert!(!format!("{:?}", services.extra_bots()).contains("TEST-extra-token"));
    let choice = ops
        .targets(telegram_client(services, 5_100_000_030).await)
        .await
        .unwrap();
    assert!(!format!("{choice:?}").contains("TEST-"));

    let off = ops.set_enabled(EXTRA_ID, false, admin).await.unwrap();
    assert!(!off.enabled);
    assert_eq!(off.status["state"], "off");
    assert!(!services.multi_bot_active());
    assert_eq!(
        ops.token_any(EXTRA_ID).await.unwrap().as_deref(),
        Some(EXTRA)
    );
    ops.set_enabled(EXTRA_ID, false, admin).await.unwrap();
    ops.set_enabled(EXTRA_ID, true, admin).await.unwrap();
    assert!(services.multi_bot_active());
    ops.remove(EXTRA_ID, admin).await.unwrap();
    assert!(!services.multi_bot_active());
    assert_eq!(ops.token_any(EXTRA_ID).await.unwrap(), None);
    assert_eq!(code(ops.remove(EXTRA_ID, admin).await), "not_found");

    let actions = audit_actions(services).await;
    let names: Vec<&str> = actions.iter().map(|(action, _)| action.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "multi_bot.created",
            "multi_bot.disabled",
            "multi_bot.enabled",
            "multi_bot.deleted"
        ]
    );
    for (_, details) in &actions {
        assert_eq!(details["name"], "Резерв");
        assert!(!details.to_string().contains("TEST-"));
    }
    let mut conn = services.store().conn().await.unwrap();
    let journal: Vec<String> = sqlx::query_scalar("SELECT details::text FROM audit_log")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert!(journal.iter().all(|row| !row.contains("TEST-extra-token")));
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn бота_с_незавершёнными_оплатами_звёздами_не_удалить() {
    let Some(env) = bots_env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    services
        .multi_bots()
        .add("Резерв", EXTRA, admin)
        .await
        .unwrap();
    let client = telegram_client(services, 5_100_000_040).await;
    let tariff = tariff_with(
        services,
        CurrencyPrices {
            usd: Some(699),
            rub: Some(49_900),
        },
    )
    .await;
    let payment = pending_payment(services, client, &tariff, providers::STARS, true).await;
    let pool = services.store().pool();
    sqlx::query("UPDATE payments SET provider_payload = jsonb_build_object('stars', 100, 'bot_id', $2::bigint) WHERE id = $1")
        .bind(payment.id.0)
        .bind(EXTRA_ID)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(
        services.multi_bots().invoice_bot(payment.id).await.unwrap(),
        Some(EXTRA_ID)
    );
    assert_eq!(
        services
            .multi_bots()
            .stars_token(payment.id)
            .await
            .unwrap()
            .as_deref(),
        Some(EXTRA)
    );
    assert_eq!(
        code(services.multi_bots().remove(EXTRA_ID, admin).await),
        "multi_bots.invoices_open"
    );
    sqlx::query("UPDATE payments SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(payment.id.0)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bot_star_events (charge_id, event, payload, source, next_attempt_at, status) \
         VALUES ('charge-extra-1', 'successful_payment', \
           jsonb_build_object('telegram_payment_charge_id', 'charge-extra-1', 'bot_id', $1::bigint), \
           'update', now(), 'review')",
    )
    .bind(EXTRA_ID)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(
        code(services.multi_bots().remove(EXTRA_ID, admin).await),
        "multi_bots.stars_pending"
    );
    sqlx::query("UPDATE bot_star_events SET status = 'closed', resolved_at = now() WHERE charge_id = 'charge-extra-1'")
        .execute(pool)
        .await
        .unwrap();
    services.multi_bots().remove(EXTRA_ID, admin).await.unwrap();
    assert_eq!(
        code(services.multi_bots().stars_token(payment.id).await),
        "stars.bot_gone"
    );
    assert!(services.extra_token(EXTRA_ID).is_none());
    env.db.cleanup().await;
}

#[test]
fn токен_доп_бота_проверяется_до_сохранения() {
    assert_eq!(valid_token(EXTRA).map(|(id, _)| id), Some(EXTRA_ID));
    assert_eq!(valid_token(OTHER).map(|(id, _)| id), Some(888_002));
}

#[tokio::test]
async fn первый_бот_записывается_при_регистрации_и_виден_в_карточке() {
    let Some(env) = bots_env().await else { return };
    let services = &env.services;
    let card = |id: ClientId| async move { services.clients().card(id).await.unwrap().bots };
    let early = open(&env, 5_100_000_101, PRIMARY)
        .await
        .unwrap()
        .principal
        .client_id;
    assert_eq!(card(early).await, None);

    let admin = owner(services).await;
    services
        .multi_bots()
        .add("Резерв", EXTRA, admin)
        .await
        .unwrap();
    let found = card(early).await.unwrap();
    assert!(found.recorded);
    assert!(found.first.unwrap().main);
    let late = open(&env, 5_100_000_102, EXTRA)
        .await
        .unwrap()
        .principal
        .client_id;
    open(&env, 5_100_000_102, PRIMARY).await.unwrap();
    open(&env, 5_100_000_101, EXTRA).await.unwrap();
    let found = card(late).await.unwrap();
    assert_eq!(found.first.unwrap().name, "Резерв");
    assert_eq!(found.opened.len(), 2);
    assert!(card(early).await.unwrap().first.unwrap().main);

    let profile = sn_domain::client::TelegramProfile {
        id: 5_100_000_103,
        username: None,
        first_name: None,
        last_name: None,
        language_code: None,
        is_premium: false,
    };
    let (site, _) = services
        .clients()
        .ensure_telegram(&profile, RegistrationSource::Web, None)
        .await
        .unwrap();
    assert_eq!(card(site.id).await.and_then(|bots| bots.first), None);

    services.multi_bots().remove(EXTRA_ID, admin).await.unwrap();
    let gone = card(late).await.unwrap().first.unwrap();
    assert_eq!((gone.name.as_str(), gone.removed), ("Резерв", true));

    sqlx::query("DELETE FROM client_first_bots WHERE client_id = $1")
        .bind(late.0)
        .execute(services.store().pool())
        .await
        .unwrap();
    let unknown = card(late).await.unwrap();
    assert_eq!((unknown.first, unknown.recorded), (None, false));
    env.db.cleanup().await;
}
