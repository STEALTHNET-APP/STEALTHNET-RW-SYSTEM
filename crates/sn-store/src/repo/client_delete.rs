use super::clients::ClientsRepo;
use super::subscriptions::{PAID_LIKE, effective_status};
use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::ClientId;
use sn_domain::money::Currency;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeleteSummary {
    pub found: Vec<ClientId>,
    pub remna_users: i64,
    pub active: i64,
    pub active_trial: i64,
    pub balance_clients: i64,
    pub balance_minor: i64,
    pub paid_clients: i64,
    pub paid_minor: i64,
    pub autorenew: i64,
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    found: Vec<i64>,
    remna_users: i64,
    active: i64,
    active_trial: i64,
    balance_clients: i64,
    balance_minor: i64,
    paid_clients: i64,
    paid_minor: i64,
    autorenew: i64,
}

fn raw(ids: &[ClientId]) -> Vec<i64> {
    ids.iter().map(|id| id.0).collect()
}

impl<'c> ClientsRepo<'c> {
    pub async fn delete_summary(
        &mut self,
        ids: &[ClientId],
        now: DateTime<Utc>,
        currency: Currency,
    ) -> StoreResult<DeleteSummary> {
        let est = effective_status("s", "$1");
        let row: SummaryRow = sqlx::query_as(&format!(
            "WITH picked AS (SELECT c.id FROM clients c WHERE c.id = ANY($2) AND c.deleted_at IS NULL), \
             per AS (SELECT p.id, sub.remna, sub.active, sub.paid_active, \
                 COALESCE(bal.amount, 0)::bigint AS balance, COALESCE(pay.amount, 0)::bigint AS paid, \
                 ren.autorenew \
                 FROM picked p \
                 LEFT JOIN LATERAL (SELECT \
                     count(*) FILTER (WHERE s.remna_user_id IS NOT NULL AND s.remna_missing_at IS NULL) AS remna, \
                     bool_or({est} IN ('active', 'limited')) AS active, \
                     bool_or({est} IN ('active', 'limited') AND s.kind <> 'trial') AS paid_active \
                     FROM subscriptions s WHERE s.client_id = p.id AND s.ended_at IS NULL) sub ON true \
                 LEFT JOIN LATERAL (SELECT sum(b.amount_minor) AS amount FROM client_balances b \
                     WHERE b.client_id = p.id AND b.currency = $3) bal ON true \
                 LEFT JOIN LATERAL (SELECT sum(x.amount_minor - x.refunded_minor) AS amount FROM payments x \
                     WHERE x.client_id = p.id AND x.currency = $3 AND x.status IN {PAID_LIKE} \
                     AND x.provider <> 'balance') pay ON true \
                 LEFT JOIN LATERAL (SELECT true AS autorenew FROM provider_subscriptions r \
                     JOIN subscriptions s ON s.id = r.subscription_id \
                     WHERE r.client_id = p.id AND s.ended_at IS NULL \
                     AND r.status IN ('active', 'cancelling') LIMIT 1) ren ON true) \
             SELECT COALESCE(array_agg(id ORDER BY id), '{{}}') AS found, \
                 COALESCE(sum(remna), 0)::bigint AS remna_users, \
                 count(*) FILTER (WHERE active) AS active, \
                 count(*) FILTER (WHERE active AND NOT paid_active) AS active_trial, \
                 count(*) FILTER (WHERE balance > 0) AS balance_clients, \
                 COALESCE(sum(balance), 0)::bigint AS balance_minor, \
                 count(*) FILTER (WHERE paid > 0) AS paid_clients, \
                 COALESCE(sum(paid), 0)::bigint AS paid_minor, \
                 count(*) FILTER (WHERE autorenew) AS autorenew \
             FROM per"
        ))
        .bind(now)
        .bind(raw(ids))
        .bind(currency.code())
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(DeleteSummary {
            found: row.found.into_iter().map(ClientId).collect(),
            remna_users: row.remna_users,
            active: row.active,
            active_trial: row.active_trial,
            balance_clients: row.balance_clients,
            balance_minor: row.balance_minor,
            paid_clients: row.paid_clients,
            paid_minor: row.paid_minor,
            autorenew: row.autorenew,
        })
    }

    pub async fn with_remna_users(&mut self, ids: &[ClientId]) -> StoreResult<Vec<ClientId>> {
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT s.client_id FROM subscriptions s WHERE s.client_id = ANY($1) \
             AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL ORDER BY s.client_id",
        )
        .bind(raw(ids))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows.into_iter().map(ClientId).collect())
    }

    pub async fn live_subscriptions(&mut self, id: ClientId) -> StoreResult<i64> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM subscriptions WHERE client_id = $1 AND ended_at IS NULL",
        )
        .bind(id.0)
        .fetch_one(&mut *self.conn)
        .await?)
    }
}
