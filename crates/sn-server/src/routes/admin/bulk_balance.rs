use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::ids::ClientId;
use sn_domain::money::Money;
use sn_services::clients::{BalancePreview, BalanceReport, BulkBalance};
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients/bulk-balance", get(recent).post(start))
        .route("/clients/bulk-balance/preview", post(preview))
        .route("/clients/bulk-balance/{id}", get(report))
        .route("/clients/bulk-balance/{id}/undo", post(undo))
}

fn allowed(admin: &CurrentAdmin) -> ApiResult<()> {
    admin.require_session()?;
    admin.require(Permission::Money)
}

#[derive(Deserialize)]
struct PreviewRequest {
    ids: Vec<ClientId>,
    delta: Money,
}

async fn preview(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PreviewRequest>,
) -> ApiResult<Json<BalancePreview>> {
    allowed(&admin)?;
    Ok(Json(
        state
            .services
            .clients()
            .balance_preview(&body.ids, body.delta)
            .await?,
    ))
}

#[derive(Deserialize)]
struct StartRequest {
    operation_id: Uuid,
    ids: Vec<ClientId>,
    delta: Money,
    reason: String,
    #[serde(default)]
    notify: bool,
}

async fn start(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<StartRequest>,
) -> ApiResult<Json<BalanceReport>> {
    allowed(&admin)?;
    let request = BulkBalance {
        operation_id: body.operation_id,
        ids: body.ids,
        delta: body.delta,
        reason: body.reason,
        notify: body.notify,
    };
    Ok(Json(
        state
            .services
            .clients()
            .start_balance_operation(&request, admin.0.admin_id)
            .await?,
    ))
}

async fn recent(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<BalanceReport>>> {
    allowed(&admin)?;
    Ok(Json(state.services.clients().balance_operations().await?))
}

async fn report(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BalanceReport>> {
    allowed(&admin)?;
    Ok(Json(state.services.clients().balance_operation(id).await?))
}

async fn undo(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BalanceReport>> {
    allowed(&admin)?;
    Ok(Json(
        state
            .services
            .clients()
            .undo_balance_operation(id, admin.0.admin_id)
            .await?,
    ))
}
