use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::{AdminId, ClientId, TariffId};
use sqlx::PgConnection;

pub const BLOCK_REASON_MAX: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TariffBlock {
    pub tariff_id: TariffId,
    pub tariff: String,
    pub reason: Option<String>,
    pub admin: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct BlockRow {
    tariff_id: i64,
    tariff: String,
    reason: Option<String>,
    admin: Option<String>,
    created_at: DateTime<Utc>,
}

impl From<BlockRow> for TariffBlock {
    fn from(row: BlockRow) -> Self {
        TariffBlock {
            tariff_id: TariffId(row.tariff_id),
            tariff: row.tariff,
            reason: row.reason,
            admin: row.admin,
            created_at: row.created_at,
        }
    }
}

pub struct ClientTariffBlocksRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ClientTariffBlocksRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ClientTariffBlocksRepo { conn }
    }

    pub async fn list(&mut self, client: ClientId) -> StoreResult<Vec<TariffBlock>> {
        let rows: Vec<BlockRow> = sqlx::query_as(
            "SELECT b.tariff_id, t.name AS tariff, b.reason, a.email AS admin, b.created_at \
             FROM client_tariff_blocks b JOIN tariffs t ON t.id = b.tariff_id \
             LEFT JOIN admins a ON a.id = b.created_by \
             WHERE b.client_id = $1 ORDER BY b.created_at DESC, b.id DESC",
        )
        .bind(client.0)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn find(
        &mut self,
        client: ClientId,
        tariff: TariffId,
    ) -> StoreResult<Option<TariffBlock>> {
        let row: Option<BlockRow> = sqlx::query_as(
            "SELECT b.tariff_id, t.name AS tariff, b.reason, a.email AS admin, b.created_at \
             FROM client_tariff_blocks b JOIN tariffs t ON t.id = b.tariff_id \
             LEFT JOIN admins a ON a.id = b.created_by \
             WHERE b.client_id = $1 AND b.tariff_id = $2",
        )
        .bind(client.0)
        .bind(tariff.0)
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn invoices(&mut self, client: ClientId) -> StoreResult<Vec<(TariffId, i64)>> {
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT b.tariff_id, count(DISTINCT o.id) FROM client_tariff_blocks b \
             JOIN orders o ON o.client_id = b.client_id AND o.status = 'pending' \
                 AND (o.snapshot ->> 'tariff_id')::bigint = b.tariff_id \
             JOIN payments p ON p.order_id = o.id AND p.status = 'pending' \
                 AND (p.expires_at IS NULL OR p.expires_at > now()) \
             WHERE b.client_id = $1 GROUP BY b.tariff_id",
        )
        .bind(client.0)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(tariff, count)| (TariffId(tariff), count))
            .collect())
    }

    pub async fn put(
        &mut self,
        client: ClientId,
        tariff: TariffId,
        reason: Option<&str>,
        admin: Option<AdminId>,
    ) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO client_tariff_blocks (client_id, tariff_id, reason, created_by) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (client_id, tariff_id) DO UPDATE SET reason = EXCLUDED.reason, \
             created_by = EXCLUDED.created_by, created_at = now()",
        )
        .bind(client.0)
        .bind(tariff.0)
        .bind(reason)
        .bind(admin.map(|a| a.0))
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn remove(&mut self, client: ClientId, tariff: TariffId) -> StoreResult<bool> {
        let done =
            sqlx::query("DELETE FROM client_tariff_blocks WHERE client_id = $1 AND tariff_id = $2")
                .bind(client.0)
                .bind(tariff.0)
                .execute(&mut *self.conn)
                .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn carry(&mut self, from: ClientId, into: ClientId) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO client_tariff_blocks (client_id, tariff_id, reason, created_by, created_at) \
             SELECT $2, tariff_id, reason, created_by, created_at FROM client_tariff_blocks \
             WHERE client_id = $1 ON CONFLICT (client_id, tariff_id) DO NOTHING",
        )
        .bind(from.0)
        .bind(into.0)
        .execute(&mut *self.conn)
        .await?;
        sqlx::query("DELETE FROM client_tariff_blocks WHERE client_id = $1")
            .bind(from.0)
            .execute(&mut *self.conn)
            .await?;
        Ok(())
    }
}
