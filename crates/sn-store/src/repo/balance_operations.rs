use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::money::{Currency, Money};
use sqlx::PgConnection;
use uuid::Uuid;

pub mod balance_audit {
    pub const CREDITED: &str = "client.balance_credited";
    pub const DEBITED: &str = "client.balance_debited";
    pub const CREDIT_UNDONE: &str = "client.balance_credit_undone";
    pub const DEBIT_UNDONE: &str = "client.balance_debit_undone";
    pub const ALL: [&str; 4] = [CREDITED, DEBITED, CREDIT_UNDONE, DEBIT_UNDONE];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BalanceItemStatus {
    Waiting,
    Done,
    Skipped,
    Cancelled,
    Undone,
    Stuck,
}

impl BalanceItemStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            BalanceItemStatus::Waiting => "waiting",
            BalanceItemStatus::Done => "done",
            BalanceItemStatus::Skipped => "skipped",
            BalanceItemStatus::Cancelled => "cancelled",
            BalanceItemStatus::Undone => "undone",
            BalanceItemStatus::Stuck => "stuck",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        Ok(match value {
            "waiting" => BalanceItemStatus::Waiting,
            "done" => BalanceItemStatus::Done,
            "skipped" => BalanceItemStatus::Skipped,
            "cancelled" => BalanceItemStatus::Cancelled,
            "undone" => BalanceItemStatus::Undone,
            "stuck" => BalanceItemStatus::Stuck,
            _ => {
                return Err(StoreError::Decode(
                    "операция с балансом: поле status".into(),
                ));
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BalanceProblem {
    NotEnough,
    Gone,
    Failed,
}

impl BalanceProblem {
    const fn as_str(self) -> &'static str {
        match self {
            BalanceProblem::NotEnough => "not_enough",
            BalanceProblem::Gone => "gone",
            BalanceProblem::Failed => "failed",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        Ok(match value {
            "not_enough" => BalanceProblem::NotEnough,
            "gone" => BalanceProblem::Gone,
            "failed" => BalanceProblem::Failed,
            _ => {
                return Err(StoreError::Decode(
                    "операция с балансом: поле problem".into(),
                ));
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBalanceOperation {
    pub id: Uuid,
    pub admin_id: AdminId,
    pub delta: Money,
    pub reason: String,
    pub notify: bool,
    pub requested: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct BalanceCounts {
    pub waiting: i64,
    pub done: i64,
    pub skipped: i64,
    pub cancelled: i64,
    pub undone: i64,
    pub stuck: i64,
}

impl BalanceCounts {
    pub const fn total(&self) -> i64 {
        self.waiting + self.done + self.skipped + self.cancelled + self.undone + self.stuck
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceOperation {
    pub id: Uuid,
    pub admin_id: Option<AdminId>,
    pub admin_email: Option<String>,
    pub delta: Money,
    pub reason: String,
    pub notify: bool,
    pub requested: i32,
    pub created_at: DateTime<Utc>,
    pub undone_at: Option<DateTime<Utc>>,
    pub undone_by: Option<AdminId>,
    pub undone_by_email: Option<String>,
    pub counts: BalanceCounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BalanceItem {
    pub client_id: ClientId,
    pub status: BalanceItemStatus,
    pub problem: Option<BalanceProblem>,
    pub balance_minor: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BalanceNow {
    pub client_id: ClientId,
    pub balance_minor: i64,
    pub in_bot: bool,
}

#[derive(sqlx::FromRow)]
struct OperationRow {
    id: Uuid,
    admin_id: Option<i64>,
    admin_email: Option<String>,
    currency: String,
    delta_minor: i64,
    reason: String,
    notify: bool,
    requested: i32,
    created_at: DateTime<Utc>,
    undone_at: Option<DateTime<Utc>>,
    undone_by: Option<i64>,
    undone_by_email: Option<String>,
    waiting: i64,
    done: i64,
    skipped: i64,
    cancelled: i64,
    undone: i64,
    stuck: i64,
}

impl TryFrom<OperationRow> for BalanceOperation {
    type Error = StoreError;

    fn try_from(row: OperationRow) -> Result<Self, Self::Error> {
        Ok(BalanceOperation {
            id: row.id,
            admin_id: row.admin_id.map(AdminId),
            admin_email: row.admin_email,
            delta: Money::new(row.delta_minor, Currency::parse(&row.currency)?),
            reason: row.reason,
            notify: row.notify,
            requested: row.requested,
            created_at: row.created_at,
            undone_at: row.undone_at,
            undone_by: row.undone_by.map(AdminId),
            undone_by_email: row.undone_by_email,
            counts: BalanceCounts {
                waiting: row.waiting,
                done: row.done,
                skipped: row.skipped,
                cancelled: row.cancelled,
                undone: row.undone,
                stuck: row.stuck,
            },
        })
    }
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    client_id: i64,
    status: String,
    problem: Option<String>,
    balance_minor: Option<i64>,
}

impl TryFrom<ItemRow> for BalanceItem {
    type Error = StoreError;

    fn try_from(row: ItemRow) -> Result<Self, Self::Error> {
        Ok(BalanceItem {
            client_id: ClientId(row.client_id),
            status: BalanceItemStatus::parse(&row.status)?,
            problem: row
                .problem
                .as_deref()
                .map(BalanceProblem::parse)
                .transpose()?,
            balance_minor: row.balance_minor,
        })
    }
}

const OPERATION: &str = "SELECT o.id, o.admin_id, a.email AS admin_email, o.currency, o.delta_minor, o.reason, \
     o.notify, o.requested, o.created_at, o.undone_at, o.undone_by, u.email AS undone_by_email, \
     n.waiting, n.done, n.skipped, n.cancelled, n.undone, n.stuck \
     FROM balance_operations o \
     LEFT JOIN admins a ON a.id = o.admin_id \
     LEFT JOIN admins u ON u.id = o.undone_by \
     CROSS JOIN LATERAL (SELECT \
         count(*) FILTER (WHERE i.status = 'waiting') AS waiting, \
         count(*) FILTER (WHERE i.status = 'done') AS done, \
         count(*) FILTER (WHERE i.status = 'skipped') AS skipped, \
         count(*) FILTER (WHERE i.status = 'cancelled') AS cancelled, \
         count(*) FILTER (WHERE i.status = 'undone') AS undone, \
         count(*) FILTER (WHERE i.status = 'stuck') AS stuck \
         FROM balance_operation_items i WHERE i.operation_id = o.id) n";

pub struct BalanceOperationsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> BalanceOperationsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        BalanceOperationsRepo { conn }
    }

    pub async fn now(
        &mut self,
        ids: &[ClientId],
        currency: Currency,
    ) -> StoreResult<Vec<BalanceNow>> {
        let ids: Vec<i64> = ids.iter().map(|id| id.0).collect();
        let rows: Vec<(i64, i64, bool)> = sqlx::query_as(
            "SELECT c.id, COALESCE(b.amount_minor, 0), \
             NOT c.bot_unreachable AND EXISTS (SELECT 1 FROM client_identities i \
                 WHERE i.client_id = c.id AND i.kind = 'telegram') \
             FROM clients c LEFT JOIN client_balances b \
                 ON b.client_id = c.id AND b.wallet = 'main' AND b.currency = $2 \
             WHERE c.id = ANY($1) AND c.deleted_at IS NULL ORDER BY c.id",
        )
        .bind(&ids)
        .bind(currency.code())
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, balance_minor, in_bot)| BalanceNow {
                client_id: ClientId(id),
                balance_minor,
                in_bot,
            })
            .collect())
    }

    pub async fn create(&mut self, operation: &NewBalanceOperation) -> StoreResult<bool> {
        let created = sqlx::query(
            "INSERT INTO balance_operations (id, admin_id, currency, delta_minor, reason, notify, requested) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (id) DO NOTHING",
        )
        .bind(operation.id)
        .bind(operation.admin_id.0)
        .bind(operation.delta.currency.code())
        .bind(operation.delta.minor)
        .bind(&operation.reason)
        .bind(operation.notify)
        .bind(operation.requested)
        .execute(&mut *self.conn)
        .await?;
        Ok(created.rows_affected() > 0)
    }

    pub async fn add_clients(&mut self, id: Uuid, clients: &[ClientId]) -> StoreResult<u64> {
        let clients: Vec<i64> = clients.iter().map(|id| id.0).collect();
        Ok(sqlx::query(
            "INSERT INTO balance_operation_items (operation_id, client_id) \
             SELECT $1, c.id FROM clients c WHERE c.id = ANY($2) AND c.deleted_at IS NULL",
        )
        .bind(id)
        .bind(&clients)
        .execute(&mut *self.conn)
        .await?
        .rows_affected())
    }

    pub async fn find(&mut self, id: Uuid) -> StoreResult<Option<BalanceOperation>> {
        let row: Option<OperationRow> = sqlx::query_as(&format!("{OPERATION} WHERE o.id = $1"))
            .bind(id)
            .fetch_optional(&mut *self.conn)
            .await?;
        row.map(TryInto::try_into).transpose()
    }

    pub async fn recent(&mut self, limit: i64) -> StoreResult<Vec<BalanceOperation>> {
        let rows: Vec<OperationRow> = sqlx::query_as(&format!(
            "{OPERATION} ORDER BY o.created_at DESC, o.id LIMIT $1"
        ))
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    pub async fn items(&mut self, id: Uuid) -> StoreResult<Vec<BalanceItem>> {
        let rows: Vec<ItemRow> = sqlx::query_as(
            "SELECT client_id, status, problem, balance_minor FROM balance_operation_items \
             WHERE operation_id = $1 ORDER BY client_id",
        )
        .bind(id)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    pub async fn hold(&mut self, id: Uuid) -> StoreResult<bool> {
        let held: Option<i32> =
            sqlx::query_scalar("SELECT 1 FROM balance_operations WHERE id = $1 FOR SHARE")
                .bind(id)
                .fetch_optional(&mut *self.conn)
                .await?;
        Ok(held.is_some())
    }

    pub async fn next(
        &mut self,
        id: Uuid,
        status: BalanceItemStatus,
    ) -> StoreResult<Option<ClientId>> {
        let next: Option<i64> = sqlx::query_scalar(
            "SELECT client_id FROM balance_operation_items WHERE operation_id = $1 AND status = $2 \
             ORDER BY client_id LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .bind(id)
        .bind(status.as_str())
        .fetch_optional(&mut *self.conn)
        .await?;
        Ok(next.map(ClientId))
    }

    pub async fn settle(&mut self, id: Uuid, item: BalanceItem) -> StoreResult<()> {
        sqlx::query(
            "UPDATE balance_operation_items SET status = $3, problem = $4, balance_minor = $5, updated_at = now() \
             WHERE operation_id = $1 AND client_id = $2",
        )
        .bind(id)
        .bind(item.client_id.0)
        .bind(item.status.as_str())
        .bind(item.problem.map(BalanceProblem::as_str))
        .bind(item.balance_minor)
        .execute(&mut *self.conn)
        .await?;
        Ok(())
    }

    pub async fn undo(&mut self, id: Uuid, admin: AdminId) -> StoreResult<bool> {
        let found = sqlx::query(
            "UPDATE balance_operations SET undone_at = COALESCE(undone_at, now()), \
             undone_by = CASE WHEN undone_at IS NULL THEN $2 ELSE undone_by END WHERE id = $1",
        )
        .bind(id)
        .bind(admin.0)
        .execute(&mut *self.conn)
        .await?
        .rows_affected()
            > 0;
        if found {
            sqlx::query(
                "UPDATE balance_operation_items SET \
                 status = CASE status WHEN 'waiting' THEN 'cancelled' ELSE 'done' END, \
                 problem = NULL, updated_at = now() \
                 WHERE operation_id = $1 AND status IN ('waiting', 'stuck')",
            )
            .bind(id)
            .execute(&mut *self.conn)
            .await?;
        }
        Ok(found)
    }
}
