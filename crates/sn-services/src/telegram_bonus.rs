use crate::Actor;
use crate::auth::Auth;
use crate::error::ServiceResult;
use crate::services::Services;
use chrono::Duration;
use serde::Serialize;
use sn_domain::client::{Client, Identity, IdentityKind};
use sn_domain::events::DomainEvent;
use sn_domain::ids::ClientId;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Currency, Money};
use sn_domain::settings::TELEGRAM_REMINDER_PAUSE_DAYS;
use sn_store::{BonusMark, Db, Tx};

pub const AUDIT: &str = "client.telegram_bonus";
pub const COMMENT: &str = "Бонус за привязку Telegram";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TelegramReminderView {
    pub bonus: Money,
}

fn bonus_now(services: &Services) -> Option<Money> {
    let settings = services.settings();
    settings.telegram_bonus.bonus_in(settings.currency)
}

fn site_client(identities: &[Identity]) -> bool {
    !identities.iter().any(|i| i.kind == IdentityKind::Telegram)
        && identities.iter().any(|i| {
            matches!(
                i.kind,
                IdentityKind::Email
                    | IdentityKind::Google
                    | IdentityKind::Apple
                    | IdentityKind::Yandex
                    | IdentityKind::Clerk
            )
        })
}

async fn received(db: &mut impl Db, client_id: ClientId) -> ServiceResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM telegram_bonuses WHERE client_id = $1)")
            .bind(client_id.0)
            .fetch_one(db.conn())
            .await?,
    )
}

pub(crate) async fn offer(
    db: &mut impl Db,
    services: &Services,
    client_id: ClientId,
    identities: &[Identity],
) -> ServiceResult<Option<Money>> {
    let Some(bonus) = bonus_now(services) else {
        return Ok(None);
    };
    if !site_client(identities)
        || identities
            .iter()
            .any(crate::telegram_link::awaits_confirmation)
        || received(db, client_id).await?
    {
        return Ok(None);
    }
    Ok(Some(bonus))
}

pub(crate) async fn granted_since(
    db: &mut impl Db,
    client_id: ClientId,
    request_id: i64,
) -> ServiceResult<Option<Money>> {
    let found: Option<(i64, String)> = sqlx::query_as(
        "SELECT b.amount_minor, b.currency FROM telegram_bonuses b \
         JOIN client_login_requests r ON r.id = $2 \
         WHERE b.client_id = $1 AND b.created_at >= r.created_at",
    )
    .bind(client_id.0)
    .bind(request_id)
    .fetch_optional(db.conn())
    .await?;
    found
        .map(|(minor, currency)| Ok(Money::new(minor, Currency::parse(&currency)?)))
        .transpose()
}

pub(crate) async fn grant(
    tx: &mut Tx,
    services: &Services,
    client: &Client,
    telegram_id: i64,
    identities: &[Identity],
) -> ServiceResult<Option<Money>> {
    let Some(bonus) = bonus_now(services) else {
        return Ok(None);
    };
    if client.is_blocked() || !site_client(identities) {
        return Ok(None);
    }
    if tx
        .account_marks()
        .bonus_taken(BonusMark::Telegram, telegram_id)
        .await?
    {
        return Ok(None);
    }
    let client_id = client.id;
    let taken: Option<i64> = sqlx::query_scalar(
        "INSERT INTO telegram_bonuses (client_id, telegram_id, amount_minor, currency, created_at) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(client_id.0)
    .bind(telegram_id)
    .bind(bonus.minor)
    .bind(bonus.currency.code())
    .bind(services.now())
    .fetch_optional(tx.conn())
    .await?;
    if taken.is_none() {
        return Ok(None);
    }
    let kind = LedgerKind::TelegramBonus;
    let appended = tx
        .ledger()
        .append(&NewLedgerEntry {
            client_id,
            wallet: Wallet::Main,
            amount: bonus,
            kind,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: Some(COMMENT.into()),
            idempotency_key: Some(format!("telegram_bonus:client:{}", client_id.0)),
        })
        .await?;
    if appended.duplicate {
        return Ok(None);
    }
    tx.events()
        .push(&DomainEvent::BalanceChanged {
            client_id,
            wallet: Wallet::Main,
            kind,
            delta: bonus,
        })
        .await?;
    tx.audit()
        .record(&Actor::Client(client_id).audit(
            AUDIT,
            "client",
            Some(client_id.0),
            serde_json::json!({
                "amount": bonus,
                "telegram_id": telegram_id,
            }),
        ))
        .await?;
    Ok(Some(bonus))
}

impl<'a> Auth<'a> {
    pub async fn telegram_reminder(
        &self,
        client_id: ClientId,
        identities: &[Identity],
    ) -> ServiceResult<Option<TelegramReminderView>> {
        if bonus_now(self.services).is_none() {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        if !self
            .services
            .telegram_links()
            .offered(&mut conn, identities)
            .await?
        {
            return Ok(None);
        }
        let hidden: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM telegram_reminders WHERE client_id = $1 AND hidden_until > $2)",
        )
        .bind(client_id.0)
        .bind(self.services.now())
        .fetch_one(conn.conn())
        .await?;
        if hidden {
            return Ok(None);
        }
        let bonus = offer(&mut conn, self.services, client_id, identities).await?;
        Ok(bonus.map(|bonus| TelegramReminderView { bonus }))
    }

    pub async fn hide_telegram_reminder(&self, client_id: ClientId) -> ServiceResult<()> {
        let until = self.services.now() + Duration::days(TELEGRAM_REMINDER_PAUSE_DAYS);
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "INSERT INTO telegram_reminders (client_id, hidden_until) VALUES ($1, $2) \
             ON CONFLICT (client_id) DO UPDATE SET hidden_until = EXCLUDED.hidden_until",
        )
        .bind(client_id.0)
        .bind(until)
        .execute(conn.conn())
        .await?;
        Ok(())
    }
}
