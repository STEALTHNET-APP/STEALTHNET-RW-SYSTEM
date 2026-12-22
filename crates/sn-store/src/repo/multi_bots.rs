use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::{AdminId, ClientId, PaymentId};
use sqlx::PgConnection;

#[derive(Debug, Clone, PartialEq)]
pub struct MultiBotRecord {
    pub bot_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub enabled: bool,
    pub status: serde_json::Value,
    pub last_error: Option<String>,
    pub clients: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct MultiBotRow {
    bot_id: i64,
    name: String,
    username: Option<String>,
    enabled: bool,
    status: serde_json::Value,
    last_error: Option<String>,
    clients: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<MultiBotRow> for MultiBotRecord {
    fn from(row: MultiBotRow) -> Self {
        MultiBotRecord {
            bot_id: row.bot_id,
            name: row.name,
            username: row.username,
            enabled: row.enabled,
            status: row.status,
            last_error: row.last_error,
            clients: row.clients,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientBot {
    pub bot_id: i64,
    pub unreachable: bool,
}

pub const MAIN_BOT: i64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstBot {
    pub bot_id: i64,
    pub recorded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct BotName {
    pub bot_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub created_at: DateTime<Utc>,
    pub removed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotObligations {
    pub star_events: i64,
    pub invoices: i64,
}

impl BotObligations {
    pub const fn any(&self) -> bool {
        self.star_events > 0 || self.invoices > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryState {
    Pending,
    Sending,
    Sent,
    Blocked,
    Failed,
    Unknown,
    Skipped,
}

impl DeliveryState {
    pub const fn as_str(self) -> &'static str {
        match self {
            DeliveryState::Pending => "pending",
            DeliveryState::Sending => "sending",
            DeliveryState::Sent => "sent",
            DeliveryState::Blocked => "blocked",
            DeliveryState::Failed => "failed",
            DeliveryState::Unknown => "unknown",
            DeliveryState::Skipped => "skipped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "pending" => DeliveryState::Pending,
            "sending" => DeliveryState::Sending,
            "sent" => DeliveryState::Sent,
            "blocked" => DeliveryState::Blocked,
            "failed" => DeliveryState::Failed,
            "unknown" => DeliveryState::Unknown,
            "skipped" => DeliveryState::Skipped,
            _ => return None,
        })
    }
}

const COLUMNS: &str = "b.bot_id, b.name, b.username, b.enabled, b.status, b.last_error, \
     (SELECT count(*) FROM client_bots cb JOIN clients c ON c.id = cb.client_id AND c.deleted_at IS NULL \
      WHERE cb.bot_id = b.bot_id AND NOT cb.unreachable) AS clients, \
     b.created_at, b.updated_at";

pub struct MultiBotsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> MultiBotsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        MultiBotsRepo { conn }
    }

    pub async fn list(&mut self) -> StoreResult<Vec<MultiBotRecord>> {
        let rows: Vec<MultiBotRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM multi_bots b ORDER BY b.created_at, b.bot_id"
        ))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn get(&mut self, bot_id: i64) -> StoreResult<Option<MultiBotRecord>> {
        let row: Option<MultiBotRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM multi_bots b WHERE b.bot_id = $1"
        ))
        .bind(bot_id)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn enabled_ids(&mut self) -> StoreResult<Vec<i64>> {
        Ok(
            sqlx::query_scalar("SELECT bot_id FROM multi_bots WHERE enabled ORDER BY bot_id")
                .fetch_all(&mut *self.conn)
                .await?,
        )
    }

    pub async fn insert(&mut self, bot_id: i64, name: &str, admin: AdminId) -> StoreResult<bool> {
        let done = sqlx::query(
            "INSERT INTO multi_bots (bot_id, name, enabled, status, created_by, updated_by) \
             VALUES ($1, $2, true, '{\"state\":\"starting\"}'::jsonb, $3, $3) \
             ON CONFLICT (bot_id) DO NOTHING",
        )
        .bind(bot_id)
        .bind(name)
        .bind(admin.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn lock(&mut self, bot_id: i64) -> StoreResult<Option<(String, bool)>> {
        Ok(
            sqlx::query_as("SELECT name, enabled FROM multi_bots WHERE bot_id = $1 FOR UPDATE")
                .bind(bot_id)
                .fetch_optional(&mut *self.conn)
                .await?,
        )
    }

    pub async fn set_enabled(
        &mut self,
        bot_id: i64,
        enabled: bool,
        admin: AdminId,
    ) -> StoreResult<bool> {
        let status = if enabled {
            serde_json::json!({ "state": "starting" })
        } else {
            serde_json::json!({ "state": "off" })
        };
        let done = sqlx::query(
            "UPDATE multi_bots SET enabled = $2, status = $3, last_error = NULL, updated_by = $4 \
             WHERE bot_id = $1",
        )
        .bind(bot_id)
        .bind(enabled)
        .bind(status)
        .bind(admin.0)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn delete(&mut self, bot_id: i64) -> StoreResult<bool> {
        sqlx::query(
            "INSERT INTO multi_bot_removed (bot_id, name, username) \
             SELECT bot_id, name, username FROM multi_bots WHERE bot_id = $1 \
             ON CONFLICT (bot_id) DO UPDATE SET name = EXCLUDED.name, username = EXCLUDED.username, removed_at = now()",
        )
        .bind(bot_id)
        .execute(&mut *self.conn)
        .await?;
        let done = sqlx::query("DELETE FROM multi_bots WHERE bot_id = $1")
            .bind(bot_id)
            .execute(&mut *self.conn)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn set_status(
        &mut self,
        bot_id: i64,
        status: &serde_json::Value,
        username: Option<&str>,
        last_error: Option<&str>,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE multi_bots SET status = $2, username = COALESCE($3, username), last_error = $4 \
             WHERE bot_id = $1 AND enabled AND (status IS DISTINCT FROM $2 \
               OR username IS DISTINCT FROM COALESCE($3, username) OR last_error IS DISTINCT FROM $4)",
        )
        .bind(bot_id)
        .bind(status)
        .bind(username)
        .bind(last_error)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn obligations(&mut self, bot_id: i64) -> StoreResult<BotObligations> {
        let (star_events, invoices): (i64, i64) = sqlx::query_as(
            "SELECT \
               (SELECT count(*) FROM bot_star_events \
                WHERE status IN ('pending', 'review') AND payload ->> 'bot_id' = $1::text), \
               (SELECT count(*) FROM payments \
                WHERE provider = 'stars' AND status = 'pending' AND provider_payload ->> 'bot_id' = $1::text \
                  AND (expires_at IS NULL OR expires_at > now()))",
        )
        .bind(bot_id)
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(BotObligations {
            star_events,
            invoices,
        })
    }

    pub async fn payment_bot(&mut self, payment: PaymentId) -> StoreResult<Option<i64>> {
        let bot: Option<Option<i64>> = sqlx::query_scalar(
            "SELECT CASE WHEN jsonb_typeof(provider_payload -> 'bot_id') = 'number' \
                    THEN (provider_payload ->> 'bot_id')::bigint END \
             FROM payments WHERE id = $1",
        )
        .bind(payment.0)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(bot.flatten())
    }

    pub async fn seen(&mut self, client: ClientId, bot_id: i64) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO client_bots (client_id, bot_id, seen_at, unreachable) VALUES ($1, $2, now(), false) \
             ON CONFLICT (client_id, bot_id) DO UPDATE SET seen_at = EXCLUDED.seen_at, unreachable = false \
             WHERE client_bots.unreachable OR client_bots.seen_at < EXCLUDED.seen_at - interval '5 minutes'",
        )
        .bind(client.0)
        .bind(bot_id)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn record_first(&mut self, client: ClientId, extra: Option<i64>) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO client_first_bots (client_id, bot_id) VALUES ($1, $2) ON CONFLICT (client_id) DO NOTHING",
        )
        .bind(client.0)
        .bind(extra.unwrap_or(MAIN_BOT))
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn first_of(&mut self, client: ClientId) -> StoreResult<Option<FirstBot>> {
        let row: Option<(i64, bool)> =
            sqlx::query_as("SELECT bot_id, recorded FROM client_first_bots WHERE client_id = $1")
                .bind(client.0)
                .fetch_optional(&mut *self.conn)
                .await?;
        Ok(row.map(|(bot_id, recorded)| FirstBot { bot_id, recorded }))
    }

    pub async fn names(&mut self) -> StoreResult<Vec<BotName>> {
        Ok(sqlx::query_as(
            "SELECT b.bot_id, b.name, b.username, b.created_at, NULL::timestamptz AS removed_at FROM multi_bots b \
             UNION ALL \
             SELECT r.bot_id, r.name, r.username, r.removed_at, r.removed_at FROM multi_bot_removed r \
             WHERE NOT EXISTS (SELECT 1 FROM multi_bots b WHERE b.bot_id = r.bot_id) \
             ORDER BY 5 NULLS FIRST, 4, 1",
        )
        .fetch_all(&mut *self.conn)
        .await?)
    }

    pub async fn mark(
        &mut self,
        client: ClientId,
        bot_id: i64,
        unreachable: bool,
    ) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO client_bots (client_id, bot_id, unreachable) VALUES ($1, $2, $3) \
             ON CONFLICT (client_id, bot_id) DO UPDATE SET unreachable = EXCLUDED.unreachable \
             WHERE client_bots.unreachable IS DISTINCT FROM EXCLUDED.unreachable",
        )
        .bind(client.0)
        .bind(bot_id)
        .bind(unreachable)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn of_client(&mut self, client: ClientId) -> StoreResult<Vec<ClientBot>> {
        let rows: Vec<(i64, bool)> = sqlx::query_as(
            "SELECT bot_id, unreachable FROM client_bots WHERE client_id = $1 \
             ORDER BY seen_at DESC, bot_id",
        )
        .bind(client.0)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(bot_id, unreachable)| ClientBot {
                bot_id,
                unreachable,
            })
            .collect())
    }

    pub async fn of_clients(
        &mut self,
        clients: &[ClientId],
    ) -> StoreResult<Vec<(ClientId, ClientBot)>> {
        let ids: Vec<i64> = clients.iter().map(|c| c.0).collect();
        let rows: Vec<(i64, i64, bool)> = sqlx::query_as(
            "SELECT client_id, bot_id, unreachable FROM client_bots WHERE client_id = ANY($1) \
             ORDER BY client_id, seen_at DESC, bot_id",
        )
        .bind(&ids)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(client, bot_id, unreachable)| {
                (
                    ClientId(client),
                    ClientBot {
                        bot_id,
                        unreachable,
                    },
                )
            })
            .collect())
    }

    pub async fn session_bot(
        &mut self,
        session_id: i64,
        client: ClientId,
        now: DateTime<Utc>,
    ) -> StoreResult<Option<Option<i64>>> {
        Ok(sqlx::query_scalar(
            "SELECT bot_id FROM client_sessions WHERE id = $1 AND client_id = $2 \
             AND revoked_at IS NULL AND expires_at > $3",
        )
        .bind(session_id)
        .bind(client.0)
        .bind(now)
        .fetch_optional(&mut *self.conn)
        .await?)
    }

    pub async fn dialog(
        &mut self,
        bot_id: i64,
        chat_id: i64,
    ) -> StoreResult<Option<serde_json::Value>> {
        Ok(sqlx::query_scalar(
            "SELECT state FROM multi_bot_dialogs WHERE bot_id = $1 AND chat_id = $2 AND expires_at > now()",
        )
        .bind(bot_id)
        .bind(chat_id)
        .fetch_optional(&mut *self.conn)
        .await?)
    }

    pub async fn set_dialog(
        &mut self,
        bot_id: i64,
        chat_id: i64,
        state: &serde_json::Value,
        expires_at: DateTime<Utc>,
    ) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO multi_bot_dialogs (bot_id, chat_id, state, expires_at) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (bot_id, chat_id) DO UPDATE SET state = EXCLUDED.state, expires_at = EXCLUDED.expires_at",
        )
        .bind(bot_id)
        .bind(chat_id)
        .bind(state)
        .bind(expires_at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn clear_dialog(&mut self, bot_id: i64, chat_id: i64) -> StoreResult<()> {
        sqlx::query("DELETE FROM multi_bot_dialogs WHERE bot_id = $1 AND chat_id = $2")
            .bind(bot_id)
            .bind(chat_id)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn plan_delivery(
        &mut self,
        broadcast_id: i64,
        client: ClientId,
        bots: &[i64],
    ) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO multi_bot_broadcast_delivery (broadcast_id, client_id, bot_id) \
             SELECT $1, $2, x FROM unnest($3::bigint[]) AS x \
             WHERE EXISTS (SELECT 1 FROM broadcast_recipients r \
                  WHERE r.broadcast_id = $1 AND r.client_id = $2 AND r.channel = 'bot' AND r.state = 'sending') \
               AND NOT EXISTS (SELECT 1 FROM multi_bot_broadcast_delivery d \
                  WHERE d.broadcast_id = $1 AND d.client_id = $2) \
             ON CONFLICT DO NOTHING",
        )
        .bind(broadcast_id)
        .bind(client.0)
        .bind(bots)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn delivery(
        &mut self,
        broadcast_id: i64,
        client: ClientId,
    ) -> StoreResult<Vec<(i64, DeliveryState)>> {
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT bot_id, state FROM multi_bot_broadcast_delivery \
             WHERE broadcast_id = $1 AND client_id = $2 ORDER BY bot_id",
        )
        .bind(broadcast_id)
        .bind(client.0)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(bot, state)| DeliveryState::parse(&state).map(|state| (bot, state)))
            .collect())
    }

    pub async fn claim_delivery(
        &mut self,
        broadcast_id: i64,
        client: ClientId,
        bot_id: i64,
    ) -> StoreResult<bool> {
        let done = sqlx::query(
            "UPDATE multi_bot_broadcast_delivery SET state = 'sending', updated_at = now() \
             WHERE broadcast_id = $1 AND client_id = $2 AND bot_id = $3 AND state = 'pending' \
               AND EXISTS (SELECT 1 FROM broadcast_recipients r JOIN broadcasts b ON b.id = r.broadcast_id \
                   WHERE r.broadcast_id = $1 AND r.client_id = $2 AND r.channel = 'bot' \
                     AND r.state = 'sending' AND b.status = 'sending')",
        )
        .bind(broadcast_id)
        .bind(client.0)
        .bind(bot_id)
        .execute(&mut *self.conn)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn release_delivery(
        &mut self,
        broadcast_id: i64,
        client: ClientId,
        bot_id: i64,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE multi_bot_broadcast_delivery SET state = 'pending', updated_at = now() \
             WHERE broadcast_id = $1 AND client_id = $2 AND bot_id = $3 AND state = 'sending'",
        )
        .bind(broadcast_id)
        .bind(client.0)
        .bind(bot_id)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn finish_delivery(
        &mut self,
        broadcast_id: i64,
        client: ClientId,
        bot_id: i64,
        state: DeliveryState,
        error: Option<&str>,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE multi_bot_broadcast_delivery SET state = $4, error = $5, updated_at = now() \
             WHERE broadcast_id = $1 AND client_id = $2 AND bot_id = $3 AND state = 'sending'",
        )
        .bind(broadcast_id)
        .bind(client.0)
        .bind(bot_id)
        .bind(state.as_str())
        .bind(error)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }
}
