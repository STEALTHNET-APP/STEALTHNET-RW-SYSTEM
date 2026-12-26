use super::email_change::{NO_PROOF, principal};
use super::mail::{Letters, code_in, configure_with, fake_smtp, readable};
use super::*;
use crate::email_bonus::{AUDIT, EmailReminderView, TEMPLATE};
use crate::settings::{EMAIL_BONUS_INVALID, EmailReminderUpdate};
use sn_domain::access::{ClientChannel, ClientPrincipal};
use sn_domain::ledger::Wallet;
use sn_domain::settings::{EMAIL_BONUS_LIMIT, EmailReminder};
use sn_modules::catalog::mail::MailModule;

const BONUS: i64 = 5_000;

fn cash(services: &Services, minor: i64) -> Money {
    Money::new(minor, services.settings().currency)
}

fn foreign(services: &Services) -> Currency {
    match services.settings().currency {
        Currency::Usd => Currency::Rub,
        Currency::Rub => Currency::Usd,
    }
}

async fn mail_env() -> Option<(Env, AdminId, Letters)> {
    let registry = ModuleRegistry::new(vec![Arc::new(MailModule)]).unwrap();
    let env = env_with(registry).await?;
    let admin = owner(&env.services).await;
    let (port, letters) = fake_smtp().await;
    configure_with(&env.services, admin, port, serde_json::json!({})).await;
    Some((env, admin, letters))
}

async fn remind(services: &Services, admin: AdminId, bonus: Option<i64>) {
    services
        .settings_ops()
        .update_email_reminder(
            &EmailReminderUpdate {
                enabled: true,
                bonus_minor: bonus,
            },
            admin,
        )
        .await
        .unwrap();
}

fn last_code(letters: &Letters) -> String {
    code_in(&readable(letters.lock().unwrap().last().unwrap()))
}

async fn link(
    services: &Services,
    who: &ClientPrincipal,
    email: &str,
    ip: &str,
    letters: &Letters,
) -> ServiceResult<Option<Money>> {
    let auth = services.auth();
    auth.email_change_start(who, email, NO_PROOF, &meta(ip))
        .await
        .unwrap();
    let state = auth
        .email_change_confirm(who, email, &last_code(letters), &meta(ip))
        .await?;
    Ok(state.bonus)
}

async fn balance(services: &Services, client: ClientId) -> Money {
    let mut conn = services.store().conn().await.unwrap();
    conn.ledger()
        .balance(client, Wallet::Main, services.settings().currency)
        .await
        .unwrap()
}

async fn bonus_entries(services: &Services, client: ClientId) -> Vec<(i64, String)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT delta_minor, idempotency_key FROM balance_entries \
         WHERE client_id = $1 AND kind = 'email_bonus' ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn notices(services: &Services, client: ClientId) -> Vec<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT payload -> 'params' FROM jobs WHERE payload ->> 'template' = $1 \
         AND (payload ->> 'client_id')::bigint = $2 ORDER BY id",
    )
    .bind(TEMPLATE)
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn audits(services: &Services, action: &str) -> Vec<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(action)
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

async fn reminder(services: &Services, client: ClientId) -> Option<EmailReminderView> {
    let identities = {
        let mut conn = services.store().conn().await.unwrap();
        conn.clients().identities(client).await.unwrap()
    };
    services
        .auth()
        .email_reminder(client, &identities)
        .await
        .unwrap()
}

fn in_bot(client_id: ClientId) -> ClientPrincipal {
    ClientPrincipal {
        client_id,
        channel: ClientChannel::Bot,
        full_access: true,
        session_id: None,
    }
}

#[tokio::test]
async fn бонус_приходит_после_кода_один_раз_и_пишется_в_журналы() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    let client = telegram_client(services, 5_090_000_001).await;
    let me = principal(client);
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(
        services.auth().email_state(client).await.unwrap().offer,
        None
    );

    remind(services, admin, Some(BONUS)).await;
    assert_eq!(
        reminder(services, client).await,
        Some(EmailReminderView {
            bonus: Some(cash(services, BONUS))
        })
    );
    let state = services.auth().email_state(client).await.unwrap();
    assert_eq!(
        (state.offer, state.bonus),
        (Some(cash(services, BONUS)), None)
    );

    let bonus = link(services, &me, "olga@example.com", "203.0.113.61", &letters)
        .await
        .unwrap();
    assert_eq!(bonus, Some(cash(services, BONUS)));
    assert_eq!(balance(services, client).await, cash(services, BONUS));
    assert_eq!(
        bonus_entries(services, client).await,
        vec![(BONUS, format!("email_bonus:client:{}", client.0))]
    );
    assert_eq!(
        notices(services, client).await,
        vec![serde_json::json!({ "amount": cash(services, BONUS) })]
    );
    let audit = audits(services, AUDIT).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["email"], "olga@example.com");
    assert_eq!(audit[0]["amount"], serde_json::json!(cash(services, BONUS)));
    assert_eq!(audit[0]["channel"], "miniapp");
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(
        services.auth().email_state(client).await.unwrap().offer,
        None
    );

    let same = services
        .auth()
        .email_change_confirm(
            &me,
            "olga@example.com",
            &last_code(&letters),
            &meta("203.0.113.61"),
        )
        .await;
    assert_eq!(code(same), "auth.code_invalid");

    let changed = link(
        services,
        &in_bot(client),
        "olga.new@example.com",
        "203.0.113.62",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(changed, None);
    assert_eq!(balance(services, client).await, cash(services, BONUS));
    assert_eq!(bonus_entries(services, client).await.len(), 1);
    assert_eq!(notices(services, client).await.len(), 1);
}

#[tokio::test]
async fn тот_же_ящик_у_другого_клиента_бонуса_не_даёт() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, Some(BONUS)).await;
    let first = telegram_client(services, 5_090_000_011).await;
    let second = telegram_client(services, 5_090_000_012).await;
    let third = telegram_client(services, 5_090_000_013).await;

    let got = link(
        services,
        &principal(first),
        "ivan.petrov@gmail.com",
        "203.0.113.63",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(got, Some(cash(services, BONUS)));

    let state = services.auth().email_state(second).await.unwrap();
    assert_eq!(state.offer, Some(cash(services, BONUS)));
    let again = link(
        services,
        &principal(second),
        "IvanPetrov+promo@googlemail.com",
        "203.0.113.64",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(again, None);
    assert_eq!(balance(services, second).await, cash(services, 0));
    assert!(bonus_entries(services, second).await.is_empty());

    services
        .clients()
        .remove_email(first, Actor::Admin(admin))
        .await
        .unwrap();
    let moved = link(
        services,
        &principal(third),
        "ivan.petrov@gmail.com",
        "203.0.113.65",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(moved, None);
    assert_eq!(balance(services, third).await, cash(services, 0));
    assert_eq!(balance(services, first).await, cash(services, BONUS));
}

#[tokio::test]
async fn после_удаления_аккаунта_бонус_за_ту_же_почту_не_повторяется() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, Some(BONUS)).await;
    let first = telegram_client(services, 5_090_000_021).await;
    let got = link(
        services,
        &principal(first),
        "ivan.petrov@gmail.com",
        "203.0.113.73",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(got, Some(cash(services, BONUS)));
    services.clients().delete_own(first).await.unwrap();
    let second = telegram_client(services, 5_090_000_021).await;
    assert_ne!(second, first);
    let again = link(
        services,
        &principal(second),
        "ivanpetrov@gmail.com",
        "203.0.113.74",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(again, None);
    assert_eq!(balance(services, second).await, cash(services, 0));
    let owners: Vec<Option<i64>> = {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT client_id FROM email_bonuses")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(owners, vec![None], "только отметка, без клиента");

    services
        .clients()
        .delete(second, Actor::Admin(admin))
        .await
        .unwrap();
    let third = telegram_client(services, 5_090_000_021).await;
    let granted = link(
        services,
        &principal(third),
        "ivan.petrov@gmail.com",
        "203.0.113.75",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(
        granted,
        Some(cash(services, BONUS)),
        "после удаления в админке бонус снова доступен"
    );
}

#[tokio::test]
async fn после_отвязки_и_новой_привязки_второго_бонуса_нет() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, Some(BONUS)).await;
    let client = telegram_client(services, 5_090_000_021).await;
    let me = principal(client);
    link(services, &me, "nika@example.com", "203.0.113.66", &letters)
        .await
        .unwrap();
    services
        .clients()
        .remove_email(client, Actor::Admin(admin))
        .await
        .unwrap();

    assert_eq!(
        reminder(services, client).await,
        Some(EmailReminderView { bonus: None })
    );
    assert_eq!(
        services.auth().email_state(client).await.unwrap().offer,
        None
    );
    let relinked = link(
        services,
        &me,
        "nika.other@example.com",
        "203.0.113.67",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(relinked, None);
    assert_eq!(balance(services, client).await, cash(services, BONUS));
    assert_eq!(bonus_entries(services, client).await.len(), 1);
}

#[tokio::test]
async fn одновременные_подтверждения_дают_один_бонус() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, Some(BONUS)).await;
    let auth = services.auth();

    let client = telegram_client(services, 5_090_000_031).await;
    let me = principal(client);
    auth.email_change_start(&me, "mira@example.com", NO_PROOF, &meta("203.0.113.68"))
        .await
        .unwrap();
    let mail_code = last_code(&letters);
    let (first_ip, second_ip) = (meta("203.0.113.68"), meta("203.0.113.69"));
    let (one, two) = tokio::join!(
        auth.email_change_confirm(&me, "mira@example.com", &mail_code, &first_ip),
        auth.email_change_confirm(&me, "mira@example.com", &mail_code, &second_ip),
    );
    let granted: Vec<Option<Money>> = [one, two]
        .into_iter()
        .filter_map(Result::ok)
        .map(|state| state.bonus)
        .collect();
    assert_eq!(granted, vec![Some(cash(services, BONUS))]);
    assert_eq!(balance(services, client).await, cash(services, BONUS));

    let left = telegram_client(services, 5_090_000_032).await;
    let right = telegram_client(services, 5_090_000_033).await;
    let (left_who, right_who) = (principal(left), principal(right));
    let (left_ip, right_ip) = (meta("203.0.113.70"), meta("203.0.113.71"));
    auth.email_change_start(&left_who, "anna.k@gmail.com", NO_PROOF, &left_ip)
        .await
        .unwrap();
    let left_code = last_code(&letters);
    auth.email_change_start(&right_who, "annak@gmail.com", NO_PROOF, &right_ip)
        .await
        .unwrap();
    let right_code = last_code(&letters);
    let (a, b) = tokio::join!(
        auth.email_change_confirm(&left_who, "anna.k@gmail.com", &left_code, &left_ip),
        auth.email_change_confirm(&right_who, "annak@gmail.com", &right_code, &right_ip),
    );
    let bonuses: Vec<Option<Money>> = [a.unwrap().bonus, b.unwrap().bonus]
        .into_iter()
        .filter(Option::is_some)
        .collect();
    assert_eq!(bonuses, vec![Some(cash(services, BONUS))]);
    let total = balance(services, left).await.minor + balance(services, right).await.minor;
    assert_eq!(total, BONUS);
}

#[tokio::test]
async fn без_писем_нет_ни_напоминания_ни_бонуса() {
    let registry = ModuleRegistry::new(vec![Arc::new(MailModule)]).unwrap();
    let Some(env) = env_with(registry).await else {
        return;
    };
    let services = &env.services;
    let admin = owner(services).await;
    remind(services, admin, Some(BONUS)).await;
    services
        .settings_ops()
        .update_module_config(
            ModuleId::Mail,
            &ModuleConfigUpdate {
                config: serde_json::json!({ "transport": "none", "link_without_code": true })
                    .as_object()
                    .unwrap()
                    .clone(),
                clear: Vec::new(),
            },
            admin,
        )
        .await
        .unwrap();
    let client = telegram_client(services, 5_090_000_041).await;
    let me = principal(client);
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(
        services.auth().email_state(client).await.unwrap().offer,
        None
    );
    let linked = services
        .auth()
        .email_link(&me, "lev@example.com", NO_PROOF, &meta("203.0.113.72"))
        .await
        .unwrap();
    assert_eq!((linked.offer, linked.bonus), (None, None));
    assert_eq!(balance(services, client).await, cash(services, 0));

    let (port, letters) = fake_smtp().await;
    configure_with(services, admin, port, serde_json::json!({})).await;
    assert_eq!(reminder(services, client).await, None);
    let state = services.auth().email_state(client).await.unwrap();
    assert!(state.unconfirmed);
    assert_eq!(state.offer, Some(cash(services, BONUS)));
    let confirmed = link(services, &me, "lev@example.com", "203.0.113.73", &letters)
        .await
        .unwrap();
    assert_eq!(confirmed, Some(cash(services, BONUS)));
    assert_eq!(balance(services, client).await, cash(services, BONUS));
}

#[tokio::test]
async fn заблокированному_бонус_не_начисляется() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, Some(BONUS)).await;
    let client = telegram_client(services, 5_090_000_051).await;
    let me = principal(client);
    let auth = services.auth();
    auth.email_change_start(&me, "rita@example.com", NO_PROOF, &meta("203.0.113.74"))
        .await
        .unwrap();
    services
        .clients()
        .block(client, None, Actor::Admin(admin))
        .await
        .unwrap();
    let blocked = auth
        .email_change_confirm(
            &me,
            "rita@example.com",
            &last_code(&letters),
            &meta("203.0.113.74"),
        )
        .await;
    assert!(matches!(blocked, Err(ServiceError::Forbidden)));
    assert_eq!(balance(services, client).await, cash(services, 0));
    assert!(bonus_entries(services, client).await.is_empty());
}

#[tokio::test]
async fn в_боте_бонус_без_отдельного_уведомления() {
    let Some((env, admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, Some(BONUS)).await;
    let client = telegram_client(services, 5_090_000_061).await;
    let got = link(
        services,
        &in_bot(client),
        "bot.user@example.com",
        "203.0.113.75",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(got, Some(cash(services, BONUS)));
    assert!(notices(services, client).await.is_empty());
    assert_eq!(audits(services, AUDIT).await[0]["channel"], "bot");
}

#[tokio::test]
async fn бонус_в_другой_валюте_не_действует() {
    let Some((env, _admin, letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::EMAIL_REMINDER,
                &EmailReminder {
                    enabled: true,
                    bonus: Some(Money::new(BONUS, foreign(services))),
                },
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let client = telegram_client(services, 5_090_000_071).await;
    assert_eq!(
        reminder(services, client).await,
        Some(EmailReminderView { bonus: None })
    );
    assert_eq!(
        services.auth().email_state(client).await.unwrap().offer,
        None
    );
    let got = link(
        services,
        &principal(client),
        "usd@example.com",
        "203.0.113.76",
        &letters,
    )
    .await
    .unwrap();
    assert_eq!(got, None);
    assert_eq!(balance(services, client).await, cash(services, 0));
}

#[tokio::test]
async fn напоминание_скрывается_на_30_дней() {
    let Some((env, admin, _letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    remind(services, admin, None).await;
    let client = telegram_client(services, 5_090_000_081).await;
    assert_eq!(
        reminder(services, client).await,
        Some(EmailReminderView { bonus: None })
    );
    services.auth().hide_email_reminder(client).await.unwrap();
    assert_eq!(reminder(services, client).await, None);
    env.clock
        .set(start() + Duration::days(30) - Duration::minutes(1));
    assert_eq!(reminder(services, client).await, None);
    env.clock
        .set(start() + Duration::days(30) + Duration::minutes(1));
    assert_eq!(
        reminder(services, client).await,
        Some(EmailReminderView { bonus: None })
    );
}

#[tokio::test]
async fn настройка_проверяет_сумму_и_пишется_в_журнал() {
    let Some((env, admin, _letters)) = mail_env().await else {
        return;
    };
    let services = &env.services;
    let ops = services.settings_ops();
    let off = ops.email_reminder();
    assert_eq!((off.enabled, off.bonus, off.mail), (false, None, true));
    let update = |enabled: bool, bonus_minor: Option<i64>| EmailReminderUpdate {
        enabled,
        bonus_minor,
    };
    assert_eq!(
        code(
            ops.update_email_reminder(&update(true, Some(EMAIL_BONUS_LIMIT + 1)), admin)
                .await
        ),
        EMAIL_BONUS_INVALID
    );
    assert_eq!(
        code(
            ops.update_email_reminder(&update(true, Some(-1)), admin)
                .await
        ),
        EMAIL_BONUS_INVALID
    );
    assert!(audits(services, "settings.email_reminder").await.is_empty());

    let zero = ops
        .update_email_reminder(&update(true, Some(0)), admin)
        .await
        .unwrap();
    assert_eq!((zero.enabled, zero.bonus), (true, None));
    let saved = ops
        .update_email_reminder(&update(true, Some(BONUS)), admin)
        .await
        .unwrap();
    assert_eq!(saved.bonus, Some(cash(services, BONUS)));
    ops.update_email_reminder(&update(true, Some(BONUS)), admin)
        .await
        .unwrap();
    let kept = ops
        .update_email_reminder(&update(false, Some(BONUS)), admin)
        .await
        .unwrap();
    assert_eq!(
        (kept.enabled, kept.bonus),
        (false, Some(cash(services, BONUS)))
    );
    let journal = audits(services, "settings.email_reminder").await;
    assert_eq!(journal.len(), 3);
    assert_eq!(
        journal[1]["bonus"],
        serde_json::json!(cash(services, BONUS))
    );
    assert_eq!(journal[1]["bonus_before"], serde_json::Value::Null);
    assert_eq!(journal[2]["enabled"], false);
    assert_eq!(journal[2]["enabled_before"], true);
}
