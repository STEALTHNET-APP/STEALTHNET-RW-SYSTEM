use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Utc};
use sn_domain::ids::{ClientId, OrderId, SubscriptionId};
use sqlx::PgConnection;
use uuid::Uuid;

const COLUMNS: &str = "g.id, g.public_id, g.secret_hash, g.client_id, g.order_id, g.email, g.start_param, \
     g.referral, g.created_at, g.paid_at, g.delivered_at, g.email_changes, g.letter_sent_at, \
     g.letter_error, g.login_expires_at, g.entered_at, g.owner_id, g.joined_at, g.joined_days, g.days_added_at";

const LETTER_ERROR_MAX: usize = 200;

#[derive(Clone, PartialEq, Eq, sqlx::FromRow)]
struct GuestPurchaseRow {
    id: i64,
    public_id: Uuid,
    secret_hash: Option<Vec<u8>>,
    client_id: i64,
    order_id: Option<i64>,
    email: Option<String>,
    start_param: Option<String>,
    referral: Option<String>,
    created_at: DateTime<Utc>,
    paid_at: Option<DateTime<Utc>>,
    delivered_at: Option<DateTime<Utc>>,
    email_changes: i32,
    letter_sent_at: Option<DateTime<Utc>>,
    letter_error: Option<String>,
    login_expires_at: Option<DateTime<Utc>>,
    entered_at: Option<DateTime<Utc>>,
    owner_id: Option<i64>,
    joined_at: Option<DateTime<Utc>>,
    joined_days: Option<i32>,
    days_added_at: Option<DateTime<Utc>>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct GuestPurchase {
    pub id: i64,
    pub public_id: Uuid,
    pub secret_hash: Option<Vec<u8>>,
    pub client_id: ClientId,
    pub order_id: Option<OrderId>,
    pub email: Option<String>,
    pub start_param: Option<String>,
    pub referral: Option<String>,
    pub created_at: DateTime<Utc>,
    pub paid_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub email_changes: i32,
    pub letter_sent_at: Option<DateTime<Utc>>,
    pub letter_error: Option<String>,
    pub login_expires_at: Option<DateTime<Utc>>,
    pub entered_at: Option<DateTime<Utc>>,
    pub owner_id: Option<ClientId>,
    pub joined_at: Option<DateTime<Utc>>,
    pub joined_days: Option<u32>,
    pub days_added_at: Option<DateTime<Utc>>,
}

impl GuestPurchase {
    pub fn is_open(&self) -> bool {
        self.paid_at.is_some() && self.entered_at.is_none() && self.owner_id.is_none()
    }
}

impl std::fmt::Debug for GuestPurchase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestPurchase")
            .field("id", &self.id)
            .field("public_id", &self.public_id)
            .field("client_id", &self.client_id)
            .field("order_id", &self.order_id)
            .field("paid_at", &self.paid_at)
            .field("delivered_at", &self.delivered_at)
            .field("entered_at", &self.entered_at)
            .field("owner_id", &self.owner_id)
            .finish_non_exhaustive()
    }
}

impl From<GuestPurchaseRow> for GuestPurchase {
    fn from(row: GuestPurchaseRow) -> Self {
        GuestPurchase {
            id: row.id,
            public_id: row.public_id,
            secret_hash: row.secret_hash,
            client_id: ClientId(row.client_id),
            order_id: row.order_id.map(OrderId),
            email: row.email,
            start_param: row.start_param,
            referral: row.referral,
            created_at: row.created_at,
            paid_at: row.paid_at,
            delivered_at: row.delivered_at,
            email_changes: row.email_changes,
            letter_sent_at: row.letter_sent_at,
            letter_error: row.letter_error,
            login_expires_at: row.login_expires_at,
            entered_at: row.entered_at,
            owner_id: row.owner_id.map(ClientId),
            joined_at: row.joined_at,
            joined_days: row.joined_days.and_then(|days| u32::try_from(days).ok()),
            days_added_at: row.days_added_at,
        }
    }
}

pub struct GuestDraft<'a> {
    pub email: Option<&'a str>,
    pub start_param: Option<&'a str>,
    pub referral: Option<&'a str>,
    pub accepted: &'a [String],
}

pub struct GuestPurchasesRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> GuestPurchasesRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        GuestPurchasesRepo { conn }
    }

    async fn one(&mut self, sql: &str, id: i64) -> StoreResult<Option<GuestPurchase>> {
        let row: Option<GuestPurchaseRow> = sqlx::query_as(sql)
            .bind(id)
            .fetch_optional(&mut *self.conn)
            .await?;
        Ok(row.map(Into::into))
    }

    pub async fn create(
        &mut self,
        client_id: ClientId,
        secret_hash: &[u8],
        at: DateTime<Utc>,
    ) -> StoreResult<GuestPurchase> {
        sqlx::query("UPDATE clients SET awaiting_payment = true WHERE id = $1")
            .bind(client_id.0)
            .execute(&mut *self.conn)
            .await?;
        let row: GuestPurchaseRow = sqlx::query_as(&format!(
            "INSERT INTO guest_purchases AS g (client_id, secret_hash, created_at) \
             VALUES ($1, $2, $3) RETURNING {COLUMNS}"
        ))
        .bind(client_id.0)
        .bind(secret_hash)
        .bind(at)
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(row.into())
    }

    pub async fn fill(&mut self, id: i64, draft: &GuestDraft<'_>) -> StoreResult<()> {
        sqlx::query(
            "UPDATE guest_purchases SET email = $2, start_param = $3, referral = $4, accepted = $5 \
             WHERE id = $1 AND paid_at IS NULL",
        )
        .bind(id)
        .bind(draft.email)
        .bind(draft.start_param)
        .bind(draft.referral)
        .bind(serde_json::json!(draft.accepted))
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn attach_order(&mut self, id: i64, order: OrderId) -> StoreResult<()> {
        sqlx::query("UPDATE guest_purchases SET order_id = $2 WHERE id = $1 AND paid_at IS NULL")
            .bind(id)
            .bind(order.0)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn by_client(&mut self, id: ClientId) -> StoreResult<Option<GuestPurchase>> {
        self.one(
            &format!("SELECT {COLUMNS} FROM guest_purchases g WHERE g.client_id = $1"),
            id.0,
        )
        .await
    }

    pub async fn by_order(&mut self, id: OrderId) -> StoreResult<Option<GuestPurchase>> {
        self.one(
            &format!("SELECT {COLUMNS} FROM guest_purchases g WHERE g.order_id = $1"),
            id.0,
        )
        .await
    }

    pub async fn get(&mut self, id: i64) -> StoreResult<GuestPurchase> {
        self.one(
            &format!("SELECT {COLUMNS} FROM guest_purchases g WHERE g.id = $1"),
            id,
        )
        .await?
        .ok_or(StoreError::NotFound("покупка"))
    }

    pub async fn lock(&mut self, id: i64) -> StoreResult<GuestPurchase> {
        self.one(
            &format!("SELECT {COLUMNS} FROM guest_purchases g WHERE g.id = $1 FOR UPDATE"),
            id,
        )
        .await?
        .ok_or(StoreError::NotFound("покупка"))
    }

    pub async fn draft(&mut self, secret_hash: &[u8]) -> StoreResult<Option<GuestPurchase>> {
        let row: Option<GuestPurchaseRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM guest_purchases g JOIN clients c ON c.id = g.client_id \
             AND c.deleted_at IS NULL WHERE g.secret_hash = $1 AND g.paid_at IS NULL \
             ORDER BY g.id DESC LIMIT 1"
        ))
        .bind(secret_hash)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn by_secret(
        &mut self,
        secret_hash: &[u8],
        order: Uuid,
    ) -> StoreResult<Option<GuestPurchase>> {
        let row: Option<GuestPurchaseRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM guest_purchases g JOIN orders o \
             ON o.client_id = g.client_id OR o.id = g.order_id \
             WHERE g.secret_hash = $1 AND o.public_id = $2 ORDER BY g.id DESC LIMIT 1"
        ))
        .bind(secret_hash)
        .bind(order)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn by_login(&mut self, login_hash: &[u8]) -> StoreResult<Option<GuestPurchase>> {
        let row: Option<GuestPurchaseRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM guest_purchases g JOIN clients c ON c.id = g.client_id \
             AND c.deleted_at IS NULL WHERE g.login_hash = $1 FOR UPDATE OF g"
        ))
        .bind(login_hash)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn open_by_email(&mut self, email: &str) -> StoreResult<Vec<GuestPurchase>> {
        let rows: Vec<GuestPurchaseRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM guest_purchases g JOIN clients c ON c.id = g.client_id \
             AND c.deleted_at IS NULL AND c.status = 'active' \
             JOIN orders o ON o.id = g.order_id AND o.status <> 'refunded' \
             WHERE g.email = $1 AND g.paid_at IS NOT NULL AND g.entered_at IS NULL \
             AND g.days_added_at IS NULL AND (g.owner_id IS NULL OR g.joined_days IS NOT NULL) \
             ORDER BY g.id DESC LIMIT 20"
        ))
        .bind(email)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn delivery_email(&mut self, client_id: ClientId) -> StoreResult<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT email FROM guest_purchases WHERE client_id = $1 AND paid_at IS NOT NULL \
             AND entered_at IS NULL AND owner_id IS NULL",
        )
        .bind(client_id.0)
        .fetch_optional(&mut *self.conn)
        .await?
        .flatten())
    }

    pub async fn email(&mut self, client_id: ClientId) -> StoreResult<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT email FROM guest_purchases WHERE client_id = $1")
                .bind(client_id.0)
                .fetch_optional(&mut *self.conn)
                .await?
                .flatten(),
        )
    }

    pub async fn is_open(&mut self, client_id: ClientId) -> StoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM guest_purchases WHERE client_id = $1 \
             AND entered_at IS NULL AND owner_id IS NULL)",
        )
        .bind(client_id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }

    pub async fn paid(
        &mut self,
        purchase: &GuestPurchase,
        order: OrderId,
        at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let marked = sqlx::query(
            "UPDATE guest_purchases SET paid_at = $2, order_id = $3 WHERE id = $1 AND paid_at IS NULL",
        )
        .bind(purchase.id)
        .bind(at)
        .bind(order.0)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0;
        if marked {
            sqlx::query(
                "UPDATE clients SET awaiting_payment = false, created_at = $2 WHERE id = $1",
            )
            .bind(purchase.client_id.0)
            .bind(at)
            .execute(&mut *self.conn)
            .await?;
        }
        Ok(marked)
    }

    pub async fn delivered(&mut self, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query(
            "UPDATE guest_purchases SET delivered_at = COALESCE(delivered_at, $2) WHERE id = $1",
        )
        .bind(id)
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn set_login(
        &mut self,
        id: i64,
        login_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        Ok(sqlx::query(
            "UPDATE guest_purchases SET login_hash = $2, login_expires_at = $3 \
             WHERE id = $1 AND entered_at IS NULL AND owner_id IS NULL",
        )
        .bind(id)
        .bind(login_hash)
        .bind(expires_at)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0)
    }

    pub async fn letter_done(
        &mut self,
        id: i64,
        email: &str,
        outcome: Result<DateTime<Utc>, &str>,
    ) -> StoreResult<()> {
        let (sent, error) = match outcome {
            Ok(at) => (Some(at), None),
            Err(reason) => (
                None,
                Some(reason.chars().take(LETTER_ERROR_MAX).collect::<String>()),
            ),
        };
        sqlx::query(
            "UPDATE guest_purchases SET letter_sent_at = COALESCE($3, letter_sent_at), \
             letter_error = $4 WHERE id = $1 AND email = $2",
        )
        .bind(id)
        .bind(email)
        .bind(sent)
        .bind(error)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn change_email(&mut self, id: i64, email: &str) -> StoreResult<bool> {
        Ok(sqlx::query(
            "UPDATE guest_purchases SET email = $2, email_changes = email_changes + 1, \
             login_hash = NULL, login_expires_at = NULL, letter_sent_at = NULL, letter_error = NULL \
             WHERE id = $1 AND entered_at IS NULL AND owner_id IS NULL",
        )
        .bind(id)
        .bind(email)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0)
    }

    pub async fn entered(&mut self, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query(
            "UPDATE guest_purchases SET entered_at = $2, login_hash = NULL, login_expires_at = NULL \
             WHERE id = $1",
        )
        .bind(id)
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn join(
        &mut self,
        id: i64,
        owner: ClientId,
        days: Option<u32>,
        at: DateTime<Utc>,
    ) -> StoreResult<()> {
        sqlx::query(
            "UPDATE guest_purchases SET owner_id = $2, joined_days = $3, joined_at = $4, \
             login_hash = NULL, login_expires_at = NULL WHERE id = $1",
        )
        .bind(id)
        .bind(owner.0)
        .bind(days.and_then(|days| i32::try_from(days).ok()))
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn days_added(&mut self, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
        sqlx::query("UPDATE guest_purchases SET days_added_at = $2 WHERE id = $1")
            .bind(id)
            .bind(at)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }

    pub async fn hand_over(
        &mut self,
        guest: ClientId,
        owner: ClientId,
        merged_into: Option<SubscriptionId>,
        at: DateTime<Utc>,
    ) -> StoreResult<()> {
        if let Some(target) = merged_into {
            sqlx::query("UPDATE orders SET subscription_id = $2 WHERE client_id = $1 AND subscription_id IS NOT NULL")
                .bind(guest.0)
                .bind(target.0)
                .execute(&mut *self.conn)
                .await?;
        }
        for table in [
            "subscriptions",
            "device_links",
            "payments",
            "orders",
            "promo_redemptions",
            "balance_entries",
            "client_consents",
            "analytics_payments",
        ] {
            let sql = if table == "client_consents" {
                "UPDATE client_consents t SET client_id = $2 WHERE t.client_id = $1 \
                 AND NOT EXISTS (SELECT 1 FROM client_consents o WHERE o.client_id = $2 AND o.version = t.version)"
                    .to_string()
            } else {
                format!("UPDATE {table} SET client_id = $2 WHERE client_id = $1")
            };
            sqlx::query(&sql)
                .bind(guest.0)
                .bind(owner.0)
                .execute(&mut *self.conn)
                .await?;
        }
        sqlx::query(
            "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) \
             SELECT $2, wallet, currency, amount_minor FROM client_balances WHERE client_id = $1 AND amount_minor <> 0 \
             ON CONFLICT (client_id, wallet, currency) DO UPDATE \
             SET amount_minor = client_balances.amount_minor + EXCLUDED.amount_minor, updated_at = now()",
        )
        .bind(guest.0)
        .bind(owner.0)
        .execute(&mut *self.conn)
        .await?;
        sqlx::query("DELETE FROM client_balances WHERE client_id = $1")
            .bind(guest.0)
            .execute(&mut *self.conn)
            .await?;
        sqlx::query("DELETE FROM analytics_clients WHERE client_id = $1")
            .bind(guest.0)
            .execute(&mut *self.conn)
            .await?;
        sqlx::query(
            "UPDATE clients SET awaiting_payment = true, deleted_at = $2, receipt_email = NULL, note = NULL \
             WHERE id = $1",
        )
        .bind(guest.0)
        .bind(at)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn forget_unpaid(&mut self, before: DateTime<Utc>) -> StoreResult<u64> {
        let forgotten: Vec<i64> = sqlx::query_scalar(
            "UPDATE guest_purchases SET email = NULL, secret_hash = NULL, start_param = NULL, referral = NULL \
             WHERE paid_at IS NULL AND created_at < $1 AND secret_hash IS NOT NULL RETURNING client_id",
        )
        .bind(before)
        .fetch_all(&mut *self.conn)
        .await?;
        sqlx::query("UPDATE clients SET receipt_email = NULL WHERE id = ANY($1)")
            .bind(&forgotten)
            .execute(&mut *self.conn)
            .await?;
        Ok(forgotten.len() as u64)
    }
}
