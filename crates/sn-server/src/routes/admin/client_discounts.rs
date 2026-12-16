use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{delete, get};
use axum::{Json, Router};
use sn_domain::access::Permission;
use sn_domain::ids::ClientId;
use sn_services::client_discounts::{DiscountInput, DiscountsView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients/{id}/discounts", get(list).post(grant))
        .route("/clients/{id}/discounts/{discount_id}", delete(revoke))
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<DiscountsView>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state.services.client_discounts().view(ClientId(id)).await?,
    ))
}

async fn grant(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<DiscountInput>,
) -> ApiResult<Json<DiscountsView>> {
    admin.require(Permission::Discounts)?;
    Ok(Json(
        state
            .services
            .client_discounts()
            .grant(ClientId(id), &body, admin.0.admin_id)
            .await?,
    ))
}

async fn revoke(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, discount_id)): Path<(i64, i64)>,
) -> ApiResult<Json<DiscountsView>> {
    admin.require(Permission::Discounts)?;
    Ok(Json(
        state
            .services
            .client_discounts()
            .revoke(ClientId(id), discount_id, admin.0.admin_id)
            .await?,
    ))
}
