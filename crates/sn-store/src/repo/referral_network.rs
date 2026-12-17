use super::subscriptions::{PAID_LIKE, effective_status};
use crate::error::StoreResult;
use chrono::{DateTime, Utc};
use sn_domain::ids::ClientId;
use sn_domain::money::Currency;
use sqlx::PgConnection;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkChild {
    pub parent: ClientId,
    pub client: ClientId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkState {
    Active,
    Ended,
    Empty,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkFacts {
    pub invited: i64,
    pub referrer: Option<ClientId>,
    pub joined_at: DateTime<Utc>,
    pub paid: bool,
    pub state: NetworkState,
    pub deleted: bool,
}

#[derive(sqlx::FromRow)]
struct FactsRow {
    id: i64,
    invited: i64,
    referrer_id: Option<i64>,
    joined_at: DateTime<Utc>,
    paid: bool,
    blocked: bool,
    active: bool,
    had: bool,
    deleted: bool,
}

pub struct ReferralNetworkRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ReferralNetworkRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ReferralNetworkRepo { conn }
    }

    pub async fn most_active(&mut self, offset: i64, limit: i64) -> StoreResult<Vec<ClientId>> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT l.referrer_id FROM (SELECT referrer_id, count(*) AS invited FROM referral_links \
                 GROUP BY referrer_id) l JOIN clients c ON c.id = l.referrer_id AND c.deleted_at IS NULL \
             ORDER BY l.invited DESC, l.referrer_id OFFSET $1 LIMIT $2",
        )
        .bind(offset.max(0))
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(ids.into_iter().map(ClientId).collect())
    }

    pub async fn children(
        &mut self,
        parents: &[ClientId],
        offset: i64,
        limit: i64,
    ) -> StoreResult<Vec<NetworkChild>> {
        if parents.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = parents.iter().map(|id| id.0).collect();
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT p.id, n.client_id FROM unnest($1::bigint[]) WITH ORDINALITY p(id, place) \
             CROSS JOIN LATERAL ( \
                 SELECT l.client_id, (SELECT count(*) FROM referral_links x WHERE x.referrer_id = l.client_id) AS invited \
                 FROM referral_links l WHERE l.referrer_id = p.id \
                 ORDER BY invited DESC, l.client_id DESC OFFSET $2 LIMIT $3) n \
             ORDER BY p.place, n.invited DESC, n.client_id DESC",
        )
        .bind(&ids)
        .bind(offset.max(0))
        .bind(limit.max(1))
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(parent, client)| NetworkChild {
                parent: ClientId(parent),
                client: ClientId(client),
            })
            .collect())
    }

    pub async fn above(&mut self, client: ClientId, depth: i32) -> StoreResult<Vec<ClientId>> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "WITH RECURSIVE up (id, seen, level) AS ( \
                 SELECT l.referrer_id, ARRAY[l.client_id, l.referrer_id], 1 FROM referral_links l \
                 WHERE l.client_id = $1 AND l.referrer_id <> $1 \
                 UNION ALL \
                 SELECT l.referrer_id, up.seen || l.referrer_id, up.level + 1 \
                 FROM up JOIN referral_links l ON l.client_id = up.id \
                 WHERE up.level < $2 AND l.referrer_id <> ALL (up.seen) \
             ) SELECT id FROM up ORDER BY level DESC",
        )
        .bind(client.0)
        .bind(depth)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(ids.into_iter().map(ClientId).collect())
    }

    pub async fn branch(&mut self, client: ClientId, limit: i64) -> StoreResult<i64> {
        let count: i64 = sqlx::query_scalar(
            "WITH RECURSIVE down (id) AS ( \
                 SELECT client_id FROM referral_links WHERE referrer_id = $1 \
                 UNION \
                 SELECT l.client_id FROM down JOIN referral_links l ON l.referrer_id = down.id \
             ) SELECT count(*) FILTER (WHERE id <> $1) FROM (SELECT id FROM down LIMIT $2) d",
        )
        .bind(client.0)
        .bind(limit.max(1))
        .fetch_one(&mut *self.conn)
        .await?;
        Ok(count)
    }

    pub async fn facts(
        &mut self,
        clients: &[ClientId],
    ) -> StoreResult<HashMap<ClientId, NetworkFacts>> {
        let ids: Vec<i64> = clients.iter().map(|id| id.0).collect();
        let rows: Vec<FactsRow> = sqlx::query_as(&format!(
            "SELECT c.id, (SELECT count(*) FROM referral_links x WHERE x.referrer_id = c.id) AS invited, \
             l.referrer_id, c.created_at AS joined_at, \
             EXISTS (SELECT 1 FROM payments p WHERE p.client_id = c.id \
                 AND p.status IN {PAID_LIKE} AND p.provider <> 'balance') AS paid, \
             EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = c.id AND s.ended_at IS NULL \
                 AND {active} IN ('active', 'limited')) AS active, \
             EXISTS (SELECT 1 FROM subscriptions s WHERE s.client_id = c.id) AS had, \
             c.status = 'blocked' AS blocked, c.deleted_at IS NOT NULL AS deleted \
             FROM clients c LEFT JOIN referral_links l ON l.client_id = c.id WHERE c.id = ANY($1)",
            active = effective_status("s", "now()"),
        ))
        .bind(&ids)
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                (
                    ClientId(row.id),
                    NetworkFacts {
                        invited: row.invited,
                        referrer: row.referrer_id.map(ClientId),
                        joined_at: row.joined_at,
                        paid: row.paid,
                        state: match row {
                            FactsRow { blocked: true, .. } => NetworkState::Blocked,
                            FactsRow { active: true, .. } => NetworkState::Active,
                            FactsRow { had: true, .. } => NetworkState::Ended,
                            _ => NetworkState::Empty,
                        },
                        deleted: row.deleted,
                    },
                )
            })
            .collect())
    }

    pub async fn earned(
        &mut self,
        clients: &[ClientId],
        currency: Currency,
    ) -> StoreResult<HashMap<ClientId, i64>> {
        let ids: Vec<i64> = clients.iter().map(|id| id.0).collect();
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT e.id, sum(e.minor)::bigint FROM ( \
                 SELECT r.referrer_id AS id, r.amount_minor - r.reversed_minor AS minor FROM referral_credits r \
                 WHERE r.referrer_id = ANY($1) AND r.currency = $2 AND r.credited_at IS NOT NULL \
                 UNION ALL \
                 SELECT g.referrer_id, g.amount_minor FROM legacy_referral_credits g \
                 WHERE g.referrer_id = ANY($1) AND g.currency = $2) e GROUP BY e.id",
        )
        .bind(&ids)
        .bind(currency.code())
        .fetch_all(&mut *self.conn)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, minor)| (ClientId(id), minor))
            .collect())
    }
}
