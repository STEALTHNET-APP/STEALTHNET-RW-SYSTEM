use super::Presence;
use super::store::{self, Claim, Claimed};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::{AdminId, TicketId};
use sn_store::{ActorKind, AuditEntry, Db, audit_entity};
use std::sync::Arc;
use std::time::Instant;

pub const TAKEN_OVER_AUDIT: &str = "ticket.taken_over";

#[derive(Clone)]
struct Shared {
    ctx: ModuleContext,
    presence: Arc<Presence>,
}

pub fn admin(ctx: ModuleContext, presence: Arc<Presence>) -> Router {
    Router::new()
        .route("/tickets/{id}/claim", post(claim))
        .route("/tickets/{id}/release", post(release))
        .route("/tickets/{id}/presence", post(touch).delete(leave))
        .with_state(Shared { ctx, presence })
}

fn person(admin: &Admin) -> Result<AdminId, WebError> {
    admin.require(Permission::Support)?;
    if admin.0.api_key.is_some() {
        return Err(WebError::forbidden());
    }
    Ok(admin.0.admin_id)
}

#[derive(Deserialize, Default)]
struct ClaimBody {
    #[serde(default)]
    takeover: bool,
}

#[derive(Serialize)]
struct ClaimView {
    claim: Option<Claim>,
}

async fn claim(
    State(shared): State<Shared>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Option<Json<ClaimBody>>,
) -> Result<Json<ClaimView>, WebError> {
    let me = person(&admin)?;
    let takeover = body.map(|Json(body)| body.takeover).unwrap_or_default();
    let ticket = TicketId(id);
    let mut tx = shared.ctx.store.begin().await?;
    match store::claim(&mut tx, ticket, me, takeover).await? {
        Claimed::Busy(claim) => {
            return Err(WebError::new(
                StatusCode::CONFLICT,
                "support.claimed",
                format!("Обращение уже в работе у {}", claim.email),
            ));
        }
        Claimed::TakenOver(previous) => {
            tx.audit()
                .record(&AuditEntry {
                    actor_kind: ActorKind::Admin,
                    actor_id: Some(me.0),
                    action: TAKEN_OVER_AUDIT.into(),
                    entity_kind: Some(audit_entity::TICKET.into()),
                    entity_id: Some(ticket.0),
                    details: serde_json::json!({ "from": previous.email }),
                    ip: None,
                })
                .await?;
        }
        Claimed::Taken | Claimed::Already => {}
    }
    let claim = store::claim_of(&mut tx, ticket).await?;
    tx.commit().await?;
    Ok(Json(ClaimView { claim }))
}

async fn release(
    State(shared): State<Shared>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<ClaimView>, WebError> {
    let me = person(&admin)?;
    let ticket = TicketId(id);
    let mut conn = shared.ctx.store.conn().await?;
    store::release(&mut conn, ticket, me).await?;
    Ok(Json(ClaimView {
        claim: store::claim_of(&mut conn, ticket).await?,
    }))
}

#[derive(Serialize)]
struct Viewer {
    id: AdminId,
    email: String,
}

#[derive(Serialize)]
struct PresenceView {
    viewers: Vec<Viewer>,
}

async fn touch(
    State(shared): State<Shared>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<PresenceView>, WebError> {
    let me = person(&admin)?;
    let others = shared.presence.touch(TicketId(id), me, Instant::now());
    if others.is_empty() {
        return Ok(Json(PresenceView {
            viewers: Vec::new(),
        }));
    }
    let mut conn = shared.ctx.store.conn().await?;
    let ids: Vec<i64> = others.iter().map(|id| id.0).collect();
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, email FROM admins WHERE id = ANY($1) AND disabled_at IS NULL ORDER BY id",
    )
    .bind(&ids)
    .fetch_all(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(Json(PresenceView {
        viewers: rows
            .into_iter()
            .map(|(id, email)| Viewer {
                id: AdminId(id),
                email,
            })
            .collect(),
    }))
}

async fn leave(
    State(shared): State<Shared>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<PresenceView>, WebError> {
    let me = person(&admin)?;
    shared.presence.leave(TicketId(id), me);
    Ok(Json(PresenceView {
        viewers: Vec::new(),
    }))
}
