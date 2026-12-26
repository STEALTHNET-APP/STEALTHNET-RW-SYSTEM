use super::telegram_link::{TG, begin, by_email, cabinet, env, param, site_client, status};
use super::*;
use crate::settings::{TELEGRAM_BONUS_INVALID, TelegramBonusUpdate};
use crate::telegram_bonus::{AUDIT, TelegramReminderView};
use crate::telegram_link::{BLOCKED, TelegramLinkStatus, TelegramLinked};
use sn_domain::client::NewIdentity;
use sn_domain::ledger::Wallet;
use sn_domain::settings::{TELEGRAM_BONUS_LIMIT, TelegramBonus};

const BONUS: i64 = 5_000;

fn cash(services: &Services, minor: i64) -> Money {
    Money::new(minor, services.settings().currency)
}

async fn reward(services: &Services, admin: AdminId, bonus_minor: Option<i64>) {
    services
        .settings_ops()
        .update_telegram_bonus(&TelegramBonusUpdate { bonus_minor }, admin)
        .await
        .unwrap();
}

async fn link(services: &Services, client: ClientId, telegram: i64) -> TelegramLinked {
    let (_, me) = cabinet(services, client).await;
    let request = begin(services, &me).await;
    services
        .telegram_links()
        .confirm(&param(&request), &profile(telegram))
        .await
        .unwrap()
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
         WHERE client_id = $1 AND kind = 'telegram_bonus' ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn granted(services: &Services) -> Vec<(Option<i64>, i64)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as("SELECT client_id, telegram_id FROM telegram_bonuses ORDER BY id")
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

async fn reminder(services: &Services, client: ClientId) -> Option<TelegramReminderView> {
    let identities = {
        let mut conn = services.store().conn().await.unwrap();
        conn.clients().identities(client).await.unwrap()
    };
    services
        .auth()
        .telegram_reminder(client, &identities)
        .await
        .unwrap()
}

async fn offer(services: &Services, client: ClientId) -> Option<Money> {
    services
        .oauth()
        .logins(client)
        .await
        .unwrap()
        .telegram_bonus
}

#[tokio::test]
async fn без_суммы_бонус_за_telegram_не_предлагается_и_не_начисляется() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    assert_eq!(services.settings_ops().telegram_bonus().bonus, None);
    let client = by_email(services, "alexey@mail.example").await;
    assert_eq!(offer(services, client).await, None);
    assert_eq!(reminder(services, client).await, None);
    let linked = link(services, client, TG).await;
    assert_eq!((linked.client_id, linked.bonus), (client, None));
    assert_eq!(balance(services, client).await, cash(services, 0));
    assert!(granted(services).await.is_empty());
    assert!(audits(services, AUDIT).await.is_empty());
    env.db.cleanup().await;
}

#[tokio::test]
async fn бонус_приходит_один_раз_на_клиента_и_на_аккаунт_telegram() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    reward(services, admin, Some(BONUS)).await;
    let client = by_email(services, "alexey@mail.example").await;
    assert_eq!(offer(services, client).await, Some(cash(services, BONUS)));
    assert_eq!(
        reminder(services, client).await,
        Some(TelegramReminderView {
            bonus: cash(services, BONUS)
        })
    );
    let links = services.telegram_links();
    let (_, me) = cabinet(services, client).await;
    let request = begin(services, &me).await;
    let linked = links.confirm(&param(&request), &profile(TG)).await.unwrap();
    assert_eq!(linked.bonus, Some(cash(services, BONUS)));
    assert_eq!(
        status(services, &me, &request).await,
        TelegramLinkStatus::Linked {
            account: "@morozov_a".into(),
            bonus: Some(cash(services, BONUS)),
        }
    );
    assert_eq!(balance(services, client).await, cash(services, BONUS));
    assert_eq!(
        bonus_entries(services, client).await,
        vec![(BONUS, format!("telegram_bonus:client:{}", client.0))]
    );
    let audit = audits(services, AUDIT).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["telegram_id"], TG);
    assert_eq!(audit[0]["amount"], serde_json::json!(cash(services, BONUS)));
    assert_eq!(offer(services, client).await, None);
    assert_eq!(reminder(services, client).await, None);
    let again = links.confirm(&param(&request), &profile(TG)).await.unwrap();
    assert_eq!((again.repeated, again.bonus), (true, None));

    services
        .clients()
        .remove_telegram(client, Actor::Admin(admin))
        .await
        .unwrap();
    assert_eq!(balance(services, client).await, cash(services, BONUS));
    assert_eq!(offer(services, client).await, None);
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(link(services, client, TG + 1).await.bonus, None);

    let other = by_email(services, "irina@mail.example").await;
    assert_eq!(offer(services, other).await, Some(cash(services, BONUS)));
    let moved = link(services, other, TG).await;
    assert_eq!((moved.client_id, moved.bonus), (other, None));
    assert_eq!(balance(services, other).await, cash(services, 0));
    assert_eq!(granted(services).await, vec![(Some(client.0), TG)]);
    assert_eq!(bonus_entries(services, client).await.len(), 1);
    env.db.cleanup().await;
}

#[tokio::test]
async fn после_удаления_аккаунта_бонус_за_тот_же_telegram_не_повторяется() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    reward(services, admin, Some(BONUS)).await;
    let first = by_email(services, "alexey@mail.example").await;
    assert_eq!(
        link(services, first, TG).await.bonus,
        Some(cash(services, BONUS))
    );
    services.clients().delete_own(first).await.unwrap();
    assert!(granted(services).await.is_empty());
    let second = by_email(services, "alexey@mail.example").await;
    assert_ne!(second, first);
    assert_eq!(link(services, second, TG).await.bonus, None);
    assert_eq!(balance(services, second).await, cash(services, 0));
    let third = by_email(services, "irina@mail.example").await;
    assert_eq!(
        link(services, third, TG + 1).await.bonus,
        Some(cash(services, BONUS)),
        "чужому Telegram отметка не мешает"
    );
    services
        .clients()
        .delete(second, Actor::Admin(admin))
        .await
        .unwrap();
    let fourth = by_email(services, "oleg@mail.example").await;
    assert_eq!(
        link(services, fourth, TG).await.bonus,
        Some(cash(services, BONUS)),
        "администратор снял отметку"
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn пустой_аккаунт_бота_присоединяется_и_бонус_приходит() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    reward(services, admin, Some(BONUS)).await;
    let empty = telegram_client(services, TG).await;
    services.events().dispatch_pending(100).await.unwrap();
    let client = by_email(services, "alexey@mail.example").await;
    let linked = link(services, client, TG).await;
    assert_eq!(
        (linked.client_id, linked.bonus),
        (client, Some(cash(services, BONUS)))
    );
    assert_eq!(balance(services, client).await, cash(services, BONUS));
    assert_eq!(granted(services).await, vec![(Some(client.0), TG)]);
    let mut conn = services.store().conn().await.unwrap();
    let left: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM clients WHERE id = $1)")
        .bind(empty.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert!(!left);
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn бонус_не_дают_без_входа_на_сайт_заблокированному_и_при_привязке_администратором() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    reward(services, admin, Some(BONUS)).await;

    let coded = site_client(services, &[]).await;
    assert_eq!(offer(services, coded).await, None);
    assert_eq!(reminder(services, coded).await, None);
    assert_eq!(link(services, coded, TG).await.bonus, None);
    assert_eq!(balance(services, coded).await, cash(services, 0));

    let carded = by_email(services, "alexey@mail.example").await;
    services
        .clients()
        .set_telegram(carded, &(TG + 1).to_string(), None, Actor::Admin(admin))
        .await
        .unwrap();
    assert_eq!(balance(services, carded).await, cash(services, 0));
    assert_eq!(offer(services, carded).await, None);

    let blocked = by_email(services, "irina@mail.example").await;
    let (_, me) = cabinet(services, blocked).await;
    let request = begin(services, &me).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.clients()
            .set_status(blocked, ClientStatus::Blocked, None)
            .await
            .unwrap();
    }
    assert_eq!(
        code(
            services
                .telegram_links()
                .confirm(&param(&request), &profile(TG + 2))
                .await
        ),
        BLOCKED
    );
    assert_eq!(balance(services, blocked).await, cash(services, 0));
    assert!(granted(services).await.is_empty());
    assert!(audits(services, AUDIT).await.is_empty());
    env.db.cleanup().await;
}

#[tokio::test]
async fn с_неподтверждённой_почтой_бонус_не_предлагается_пока_привязка_невозможна() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    reward(services, admin, Some(BONUS)).await;
    let client = site_client(
        services,
        &[NewIdentity::new(IdentityKind::Email, "alexey@mail.example", false).unwrap()],
    )
    .await;
    assert_eq!(offer(services, client).await, None);
    assert_eq!(reminder(services, client).await, None);
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("UPDATE client_identities SET verified = true WHERE client_id = $1")
            .bind(client.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    assert_eq!(offer(services, client).await, Some(cash(services, BONUS)));
    assert_eq!(
        reminder(services, client).await,
        Some(TelegramReminderView {
            bonus: cash(services, BONUS)
        })
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn бонус_за_telegram_в_другой_валюте_не_действует() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let foreign = match services.settings().currency {
        Currency::Usd => Currency::Rub,
        Currency::Rub => Currency::Usd,
    };
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::TELEGRAM_BONUS,
                &TelegramBonus {
                    bonus: Some(Money::new(BONUS, foreign)),
                },
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let client = by_email(services, "alexey@mail.example").await;
    assert_eq!(offer(services, client).await, None);
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(link(services, client, TG).await.bonus, None);
    assert_eq!(balance(services, client).await, cash(services, 0));
    env.db.cleanup().await;
}

#[tokio::test]
async fn карточка_привязки_telegram_скрывается_на_30_дней() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    reward(services, admin, Some(BONUS)).await;
    let client = by_email(services, "alexey@mail.example").await;
    let shown = Some(TelegramReminderView {
        bonus: cash(services, BONUS),
    });
    assert_eq!(reminder(services, client).await, shown);
    services
        .auth()
        .hide_telegram_reminder(client)
        .await
        .unwrap();
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(offer(services, client).await, Some(cash(services, BONUS)));
    env.clock
        .set(super::start() + Duration::days(30) - Duration::minutes(1));
    assert_eq!(reminder(services, client).await, None);
    env.clock
        .set(super::start() + Duration::days(30) + Duration::minutes(1));
    assert_eq!(reminder(services, client).await, shown);
    reward(services, admin, None).await;
    assert_eq!(reminder(services, client).await, None);
    reward(services, admin, Some(BONUS)).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::BOT_USERNAME, &"", None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    assert_eq!(reminder(services, client).await, None);
    assert_eq!(offer(services, client).await, None);
    env.db.cleanup().await;
}

#[tokio::test]
async fn настройка_бонуса_за_telegram_проверяет_сумму_и_пишется_в_журнал() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = owner(services).await;
    let ops = services.settings_ops();
    let update = |bonus_minor| TelegramBonusUpdate { bonus_minor };
    for wrong in [TELEGRAM_BONUS_LIMIT + 1, -1] {
        assert_eq!(
            code(ops.update_telegram_bonus(&update(Some(wrong)), admin).await),
            TELEGRAM_BONUS_INVALID
        );
    }
    let zero = ops
        .update_telegram_bonus(&update(Some(0)), admin)
        .await
        .unwrap();
    assert_eq!(zero.bonus, None);
    assert!(audits(services, "settings.telegram_bonus").await.is_empty());
    let saved = ops
        .update_telegram_bonus(&update(Some(BONUS)), admin)
        .await
        .unwrap();
    assert_eq!(
        (saved.bonus, saved.currency),
        (Some(cash(services, BONUS)), services.settings().currency)
    );
    ops.update_telegram_bonus(&update(Some(BONUS)), admin)
        .await
        .unwrap();
    let off = ops
        .update_telegram_bonus(&update(None), admin)
        .await
        .unwrap();
    assert_eq!(off.bonus, None);
    let top = ops
        .update_telegram_bonus(&update(Some(TELEGRAM_BONUS_LIMIT)), admin)
        .await
        .unwrap();
    assert_eq!(top.bonus, Some(cash(services, TELEGRAM_BONUS_LIMIT)));
    let journal = audits(services, "settings.telegram_bonus").await;
    assert_eq!(journal.len(), 3);
    assert_eq!(
        journal[0]["bonus"],
        serde_json::json!(cash(services, BONUS))
    );
    assert_eq!(journal[0]["bonus_before"], serde_json::Value::Null);
    assert_eq!(journal[1]["bonus"], serde_json::Value::Null);
    assert_eq!(
        journal[1]["bonus_before"],
        serde_json::json!(cash(services, BONUS))
    );
    env.db.cleanup().await;
}
