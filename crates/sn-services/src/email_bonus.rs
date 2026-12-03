use crate::Actor;
use crate::auth::Auth;
use crate::error::ServiceResult;
use crate::services::Services;
use chrono::Duration;
use serde::Serialize;
use sn_domain::access::ClientChannel;
use sn_domain::client::{Identity, IdentityKind};
use sn_domain::email_bonus::address_key;
use sn_domain::events::DomainEvent;
use sn_domain::ids::ClientId;
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::Money;
use sn_domain::settings::EMAIL_REMINDER_PAUSE_DAYS;
use sn_store::{Db, Tx};

pub const TEMPLATE: &str = "email_bonus";
pub const AUDIT: &str = "client.email_bonus";
pub const COMMENT: &str = "Бонус за привязку почты";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EmailReminderView {
    pub bonus: Option<Money>,
}

fn bonus_now(services: &Services) -> Option<Money> {
    if !services.mail().available() {
        return None;
    }
    let settings = services.settings();
    settings.email_reminder.bonus_in(settings.currency)
}

async fn received(db: &mut impl Db, client_id: ClientId) -> ServiceResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM email_bonuses WHERE client_id = $1)")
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
    if identities.iter().any(Identity::takes_letters) || received(db, client_id).await? {
        return Ok(None);
    }
    Ok(Some(bonus))
}

pub(crate) async fn grant(
    tx: &mut Tx,
    services: &Services,
    client_id: ClientId,
    email: &str,
    channel: ClientChannel,
) -> ServiceResult<Option<Money>> {
    let Some(bonus) = bonus_now(services) else {
        return Ok(None);
    };
    let taken: Option<i64> = sqlx::query_scalar(
        "INSERT INTO email_bonuses (client_id, address_hash, amount_minor, currency, created_at) \
         VALUES ($1, sha256(convert_to($2, 'UTF8')), $3, $4, $5) \
         ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(client_id.0)
    .bind(address_key(email))
    .bind(bonus.minor)
    .bind(bonus.currency.code())
    .bind(services.now())
    .fetch_optional(tx.conn())
    .await?;
    if taken.is_none() {
        return Ok(None);
    }
    let kind = LedgerKind::EmailBonus;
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
            idempotency_key: Some(format!("email_bonus:client:{}", client_id.0)),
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
                "email": email,
                "channel": channel,
            }),
        ))
        .await?;
    if channel != ClientChannel::Bot {
        tx.jobs()
            .enqueue(
                &JobPayload::Notify {
                    client_id,
                    template: TEMPLATE.into(),
                    params: serde_json::json!({ "amount": bonus }),
                },
                None,
            )
            .await?;
    }
    Ok(Some(bonus))
}

impl<'a> Auth<'a> {
    pub async fn email_reminder(
        &self,
        client_id: ClientId,
        identities: &[Identity],
    ) -> ServiceResult<Option<EmailReminderView>> {
        if !self.services.settings().email_reminder.enabled
            || !self.services.mail().available()
            || identities.iter().any(|i| i.kind == IdentityKind::Email)
        {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        let hidden: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM email_reminders WHERE client_id = $1 AND hidden_until > $2)",
        )
        .bind(client_id.0)
        .bind(self.services.now())
        .fetch_one(conn.conn())
        .await?;
        if hidden {
            return Ok(None);
        }
        let bonus = offer(&mut conn, self.services, client_id, identities).await?;
        Ok(Some(EmailReminderView { bonus }))
    }

    pub async fn hide_email_reminder(&self, client_id: ClientId) -> ServiceResult<()> {
        let until = self.services.now() + Duration::days(EMAIL_REMINDER_PAUSE_DAYS);
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "INSERT INTO email_reminders (client_id, hidden_until) VALUES ($1, $2) \
             ON CONFLICT (client_id) DO UPDATE SET hidden_until = EXCLUDED.hidden_until",
        )
        .bind(client_id.0)
        .bind(until)
        .execute(conn.conn())
        .await?;
        Ok(())
    }
}
