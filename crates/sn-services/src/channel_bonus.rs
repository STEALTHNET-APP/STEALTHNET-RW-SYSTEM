use crate::Actor;
use crate::channel::{Gate, Membership, fresh_member};
use crate::error::ServiceResult;
use crate::limits::rules;
use crate::services::Services;
use chrono::Duration;
use serde::Serialize;
use sn_domain::access::ClientChannel;
use sn_domain::channel::REMIND_DAYS;
use sn_domain::client::{Client, ClientStatus, Identity, IdentityKind};
use sn_domain::events::DomainEvent;
use sn_domain::ids::ClientId;
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Currency, Money};
use sn_store::{BonusMark, Db};

pub const TEMPLATE: &str = "channel_bonus";
pub const AUDIT: &str = "client.channel_bonus";
pub const COMMENT: &str = "Бонус за подписку на канал";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BonusOffer {
    pub amount: Money,
    pub name: String,
    pub url: String,
    pub member: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Claim {
    Granted { amount: Money },
    Outside,
    Unknown,
    Received,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BonusGiven {
    pub clients: i64,
    pub amount: Money,
}

pub fn telegram_of(identities: &[Identity]) -> Option<i64> {
    identities
        .iter()
        .filter(|identity| identity.kind == IdentityKind::Telegram)
        .find_map(|identity| identity.value.parse().ok())
}

async fn received(db: &mut impl Db, client_id: ClientId, telegram_id: i64) -> ServiceResult<bool> {
    let given: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channel_bonuses WHERE client_id = $1 OR telegram_id = $2)",
    )
    .bind(client_id.0)
    .bind(telegram_id)
    .fetch_one(db.conn())
    .await?;
    Ok(given
        || db
            .account_marks()
            .bonus_taken(BonusMark::Channel, telegram_id)
            .await?)
}

pub struct ChannelBonusOps<'a> {
    services: &'a Services,
}

impl<'a> ChannelBonusOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        ChannelBonusOps { services }
    }

    pub fn current(&self) -> Option<(Money, Gate)> {
        let settings = self.services.settings();
        let amount = settings.bot_channel.bonus_in(settings.currency)?;
        self.services.primary_bot_token()?;
        Some((amount, Gate::of(&settings.bot_channel)?))
    }

    pub async fn pending(
        &self,
        client_id: ClientId,
        telegram_id: i64,
    ) -> ServiceResult<Option<Money>> {
        let Some((amount, _)) = self.current() else {
            return Ok(None);
        };
        let mut conn = self.services.store().conn().await?;
        Ok((!received(&mut conn, client_id, telegram_id).await?).then_some(amount))
    }

    pub async fn offer(
        &self,
        client: &Client,
        identities: &[Identity],
    ) -> ServiceResult<Option<BonusOffer>> {
        let Some((amount, gate)) = self.current() else {
            return Ok(None);
        };
        if client.status == ClientStatus::Blocked {
            return Ok(None);
        }
        let Some(telegram_id) = telegram_of(identities) else {
            return Ok(None);
        };
        let mut conn = self.services.store().conn().await?;
        let hidden: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM channel_bonus_hidden WHERE client_id = $1 AND hidden_until > $2)",
        )
        .bind(client.id.0)
        .bind(self.services.now())
        .fetch_one(conn.conn())
        .await?;
        if hidden || received(&mut conn, client.id, telegram_id).await? {
            return Ok(None);
        }
        let member = conn
            .channel()
            .known(telegram_id, gate.chat_id)
            .await?
            .is_some_and(|known| known.member);
        Ok(Some(BonusOffer {
            amount,
            name: gate.name,
            url: gate.url,
            member,
        }))
    }

    pub async fn hide(&self, client_id: ClientId) -> ServiceResult<()> {
        let days = self
            .services
            .settings()
            .bot_channel
            .remind_days
            .clamp(REMIND_DAYS.0, REMIND_DAYS.1);
        let until = self.services.now() + Duration::days(i64::from(days));
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "INSERT INTO channel_bonus_hidden (client_id, hidden_until) VALUES ($1, $2) \
             ON CONFLICT (client_id) DO UPDATE SET hidden_until = EXCLUDED.hidden_until",
        )
        .bind(client_id.0)
        .bind(until)
        .execute(conn.conn())
        .await?;
        Ok(())
    }

    pub async fn claim(
        &self,
        client_id: ClientId,
        telegram_id: i64,
        channel: ClientChannel,
    ) -> ServiceResult<Claim> {
        let Some((amount, gate)) = self.current() else {
            return Ok(Claim::Unavailable);
        };
        {
            let mut conn = self.services.store().conn().await?;
            if received(&mut conn, client_id, telegram_id).await? {
                return Ok(Claim::Received);
            }
        }
        self.services
            .limits()
            .hit(rules::CHANNEL_BONUS_CLIENT, &client_id.0.to_string())
            .await?;
        match self
            .services
            .channel()
            .membership(gate.chat_id, telegram_id)
            .await?
        {
            Membership::Member => {}
            Membership::Outside => return Ok(Claim::Outside),
            Membership::Unknown => return Ok(Claim::Unknown),
        }
        self.grant(client_id, telegram_id, gate.chat_id, amount, channel)
            .await
    }

    pub async fn claim_as(
        &self,
        client_id: ClientId,
        channel: ClientChannel,
    ) -> ServiceResult<Claim> {
        let identities = {
            let mut conn = self.services.store().conn().await?;
            conn.clients().identities(client_id).await?
        };
        match telegram_of(&identities) {
            Some(telegram_id) => self.claim(client_id, telegram_id, channel).await,
            None => Ok(Claim::Unavailable),
        }
    }

    pub async fn welcome(
        &self,
        client_id: ClientId,
        telegram_id: i64,
        channel: ClientChannel,
    ) -> ServiceResult<Option<Money>> {
        let Some((amount, gate)) = self.current() else {
            return Ok(None);
        };
        {
            let mut conn = self.services.store().conn().await?;
            if received(&mut conn, client_id, telegram_id).await? {
                return Ok(None);
            }
            let known = conn.channel().known(telegram_id, gate.chat_id).await?;
            if !known.as_ref().is_some_and(fresh_member) {
                return Ok(None);
            }
        }
        Ok(
            match self
                .grant(client_id, telegram_id, gate.chat_id, amount, channel)
                .await?
            {
                Claim::Granted { amount } => Some(amount),
                _ => None,
            },
        )
    }

    pub async fn received(&self, client_id: ClientId) -> ServiceResult<Option<Money>> {
        let mut conn = self.services.store().conn().await?;
        let row: Option<(i64, String)> = sqlx::query_as(
            "SELECT amount_minor, currency FROM channel_bonuses WHERE client_id = $1",
        )
        .bind(client_id.0)
        .fetch_optional(conn.conn())
        .await?;
        Ok(row.and_then(|(minor, code)| {
            Currency::parse(&code)
                .ok()
                .map(|currency| Money::new(minor, currency))
        }))
    }

    pub async fn given(&self) -> ServiceResult<BonusGiven> {
        let currency = self.services.settings().currency;
        let mut conn = self.services.store().conn().await?;
        let (clients, minor): (i64, i64) = sqlx::query_as(
            "SELECT count(*), COALESCE(sum(amount_minor), 0)::bigint FROM channel_bonuses WHERE currency = $1",
        )
        .bind(currency.code())
        .fetch_one(conn.conn())
        .await?;
        Ok(BonusGiven {
            clients,
            amount: Money::new(minor, currency),
        })
    }

    async fn grant(
        &self,
        client_id: ClientId,
        telegram_id: i64,
        chat_id: i64,
        amount: Money,
        channel: ClientChannel,
    ) -> ServiceResult<Claim> {
        let mut tx = self.services.store().begin().await?;
        let client = tx.clients().lock(client_id).await?;
        if client.status == ClientStatus::Blocked {
            return Ok(Claim::Unavailable);
        }
        if tx
            .account_marks()
            .bonus_taken(BonusMark::Channel, telegram_id)
            .await?
        {
            return Ok(Claim::Received);
        }
        let taken: Option<i64> = sqlx::query_scalar(
            "INSERT INTO channel_bonuses (client_id, telegram_id, chat_id, amount_minor, currency, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(client_id.0)
        .bind(telegram_id)
        .bind(chat_id)
        .bind(amount.minor)
        .bind(amount.currency.code())
        .bind(self.services.now())
        .fetch_optional(tx.conn())
        .await?;
        if taken.is_none() {
            return Ok(Claim::Received);
        }
        let kind = LedgerKind::ChannelBonus;
        let appended = tx
            .ledger()
            .append(&NewLedgerEntry {
                client_id,
                wallet: Wallet::Main,
                amount,
                kind,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: Some(COMMENT.into()),
                idempotency_key: Some(format!("channel_bonus:client:{}", client_id.0)),
            })
            .await?;
        if appended.duplicate {
            return Ok(Claim::Received);
        }
        tx.events()
            .push(&DomainEvent::BalanceChanged {
                client_id,
                wallet: Wallet::Main,
                kind,
                delta: amount,
            })
            .await?;
        let settings = self.services.settings();
        tx.audit()
            .record(&Actor::Client(client_id).audit(
                AUDIT,
                "client",
                Some(client_id.0),
                serde_json::json!({
                    "amount": amount,
                    "chat": settings.bot_channel.chat_label(),
                    "telegram_id": telegram_id,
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
                        params: serde_json::json!({ "amount": amount }),
                    },
                    None,
                )
                .await?;
        }
        tx.commit().await?;
        Ok(Claim::Granted { amount })
    }
}
