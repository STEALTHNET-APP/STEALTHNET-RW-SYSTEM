use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::{AdminId, TicketId};
use sn_store::{Db, StoreError, StoreResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Claim {
    pub admin_id: AdminId,
    pub email: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claimed {
    Taken,
    Already,
    Busy(Claim),
    TakenOver(Claim),
}

type ClaimRow = (i64, i64, String, DateTime<Utc>);

fn claim_of_row((_, admin, email, at): ClaimRow) -> Claim {
    Claim {
        admin_id: AdminId(admin),
        email,
        at,
    }
}

pub async fn claims(db: &mut impl Db, tickets: &[TicketId]) -> StoreResult<Vec<(TicketId, Claim)>> {
    if tickets.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = tickets.iter().map(|id| id.0).collect();
    let rows: Vec<ClaimRow> = sqlx::query_as(
        "SELECT c.ticket_id, c.admin_id, a.email, c.claimed_at FROM support_claims c \
         JOIN admins a ON a.id = c.admin_id WHERE c.ticket_id = ANY($1) ORDER BY c.ticket_id",
    )
    .bind(&ids)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (TicketId(row.0), claim_of_row(row)))
        .collect())
}

pub async fn claim_of(db: &mut impl Db, ticket: TicketId) -> StoreResult<Option<Claim>> {
    Ok(claims(db, &[ticket])
        .await?
        .into_iter()
        .next()
        .map(|(_, claim)| claim))
}

pub async fn mine(db: &mut impl Db, admin: AdminId) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM support_claims c JOIN tickets t ON t.id = c.ticket_id \
         WHERE c.admin_id = $1 AND t.status = 'open'",
    )
    .bind(admin.0)
    .fetch_one(db.conn())
    .await?)
}

pub async fn claim(
    db: &mut impl Db,
    ticket: TicketId,
    admin: AdminId,
    takeover: bool,
) -> StoreResult<Claimed> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM tickets WHERE id = $1 FOR UPDATE")
            .bind(ticket.0)
            .fetch_optional(db.conn())
            .await?;
    match status.as_deref() {
        None => return Err(StoreError::NotFound("обращение")),
        Some("open") => {}
        Some(_) => {
            return Err(StoreError::Invalid(
                "Обращение закрыто: взять можно только открытое".into(),
            ));
        }
    }
    let current = claim_of(db, ticket).await?;
    match current {
        None => {
            sqlx::query("INSERT INTO support_claims (ticket_id, admin_id) VALUES ($1, $2)")
                .bind(ticket.0)
                .bind(admin.0)
                .execute(db.conn())
                .await?;
            Ok(Claimed::Taken)
        }
        Some(claim) if claim.admin_id == admin => Ok(Claimed::Already),
        Some(claim) if !takeover => Ok(Claimed::Busy(claim)),
        Some(claim) => {
            sqlx::query(
                "UPDATE support_claims SET admin_id = $2, claimed_at = now() WHERE ticket_id = $1",
            )
            .bind(ticket.0)
            .bind(admin.0)
            .execute(db.conn())
            .await?;
            Ok(Claimed::TakenOver(claim))
        }
    }
}

pub async fn release(db: &mut impl Db, ticket: TicketId, admin: AdminId) -> StoreResult<bool> {
    Ok(
        sqlx::query("DELETE FROM support_claims WHERE ticket_id = $1 AND admin_id = $2")
            .bind(ticket.0)
            .bind(admin.0)
            .execute(db.conn())
            .await?
            .rows_affected()
            > 0,
    )
}

pub async fn waiting_since(
    db: &mut impl Db,
    ticket: TicketId,
) -> StoreResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(wm.created_at, lm.created_at, t.created_at) FROM tickets t \
         LEFT JOIN ticket_messages wm ON wm.id = t.waiting_message_id \
         LEFT JOIN ticket_messages lm ON lm.id = t.last_message_id \
         WHERE t.id = $1 AND t.status = 'open' AND t.last_author = 'client'",
    )
    .bind(ticket.0)
    .fetch_optional(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Waiting {
    pub ticket_id: i64,
    pub client_id: i64,
    pub subject: Option<String>,
    pub waiting_key: i64,
    pub waiting_since: DateTime<Utc>,
    pub body: String,
    pub claimed_by: Option<String>,
}

pub async fn unmarked(
    db: &mut impl Db,
    skip_ai: bool,
    waited_before: DateTime<Utc>,
    limit: i64,
) -> StoreResult<Vec<Waiting>> {
    Ok(sqlx::query_as(
        "SELECT t.id AS ticket_id, t.client_id, t.subject, \
                COALESCE(t.waiting_message_id, t.last_message_id, 0) AS waiting_key, \
                COALESCE(wm.created_at, lm.created_at, t.created_at) AS waiting_since, \
                COALESCE(NULLIF(left(lm.body, 300), ''), (SELECT 'Файл: ' || f.name FROM ticket_files f \
                    WHERE f.message_id = lm.id ORDER BY f.id LIMIT 1), '') AS body, \
                (SELECT a.email FROM support_claims c JOIN admins a ON a.id = c.admin_id \
                    WHERE c.ticket_id = t.id) AS claimed_by \
         FROM tickets t \
         LEFT JOIN ticket_messages wm ON wm.id = t.waiting_message_id \
         LEFT JOIN ticket_messages lm ON lm.id = t.last_message_id \
         LEFT JOIN support_sla_alerts s ON s.ticket_id = t.id \
         WHERE t.status = 'open' AND t.last_author = 'client' \
           AND NOT ($1 AND t.ai_state IS NOT DISTINCT FROM 'active') \
           AND COALESCE(wm.created_at, lm.created_at, t.created_at) <= $2 \
           AND (s.ticket_id IS NULL \
                OR s.waiting_message_id <> COALESCE(t.waiting_message_id, t.last_message_id, 0)) \
         ORDER BY COALESCE(wm.created_at, lm.created_at, t.created_at), t.id LIMIT $3",
    )
    .bind(skip_ai)
    .bind(waited_before)
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn mark(
    db: &mut impl Db,
    ticket: i64,
    waiting_key: i64,
    alerted: bool,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO support_sla_alerts (ticket_id, waiting_message_id, alerted) VALUES ($1, $2, $3) \
         ON CONFLICT (ticket_id) DO UPDATE SET waiting_message_id = EXCLUDED.waiting_message_id, \
             alerted = EXCLUDED.alerted, marked_at = now()",
    )
    .bind(ticket)
    .bind(waiting_key)
    .bind(alerted)
    .execute(db.conn())
    .await?;
    Ok(())
}
