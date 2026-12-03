use super::subscriptions::PAID_LIKE;
use crate::error::StoreResult;
use sn_domain::ids::ClientId;
use sqlx::PgConnection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownMember {
    pub member: bool,
    pub age_seconds: i64,
}

pub struct ChannelRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ChannelRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ChannelRepo { conn }
    }

    pub async fn known(
        &mut self,
        telegram_id: i64,
        chat_id: i64,
    ) -> StoreResult<Option<KnownMember>> {
        let row: Option<(bool, i64)> = sqlx::query_as(
            "SELECT member, GREATEST(EXTRACT(EPOCH FROM clock_timestamp() - checked_at), 0)::bigint \
             FROM channel_members WHERE telegram_id = $1 AND chat_id = $2",
        )
        .bind(telegram_id)
        .bind(chat_id)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(|(member, age_seconds)| KnownMember {
            member,
            age_seconds,
        }))
    }

    pub async fn remember(
        &mut self,
        telegram_id: i64,
        chat_id: i64,
        member: bool,
    ) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO channel_members (telegram_id, chat_id, member) VALUES ($1, $2, $3) \
             ON CONFLICT (telegram_id) DO UPDATE SET chat_id = EXCLUDED.chat_id, \
             member = EXCLUDED.member, checked_at = clock_timestamp()",
        )
        .bind(telegram_id)
        .bind(chat_id)
        .bind(member)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn reminder_due(&mut self, telegram_id: i64, days: i32) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM channel_reminders WHERE telegram_id = $1 \
             AND sent_at > clock_timestamp() - make_interval(days => $2))",
        )
        .bind(telegram_id)
        .bind(days)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn claim_reminder(&mut self, telegram_id: i64, days: i32) -> StoreResult<bool> {
        let claimed: Option<bool> = sqlx::query_scalar(
            "INSERT INTO channel_reminders AS r (telegram_id) VALUES ($1) \
             ON CONFLICT (telegram_id) DO UPDATE SET sent_at = clock_timestamp() \
             WHERE r.sent_at <= clock_timestamp() - make_interval(days => $2) \
             RETURNING true",
        )
        .bind(telegram_id)
        .bind(days)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(claimed.unwrap_or(false))
    }

    pub async fn customer(&mut self, client: ClientId) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(&format!(
            "SELECT EXISTS (SELECT 1 FROM payments WHERE client_id = $1 \
             AND status IN {PAID_LIKE} AND provider <> 'balance') \
             OR EXISTS (SELECT 1 FROM subscriptions WHERE client_id = $1 \
             AND kind IN ('paid', 'gift', 'manual', 'custom'))"
        ))
        .bind(client.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }
}
