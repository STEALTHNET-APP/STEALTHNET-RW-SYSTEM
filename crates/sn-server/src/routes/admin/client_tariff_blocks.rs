use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{delete, get};
use axum::{Json, Router};
use sn_domain::access::Permission;
use sn_domain::ids::{ClientId, TariffId};
use sn_services::client_tariff_blocks::{BlockInput, BlocksView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients/{id}/tariff-blocks", get(list).post(put))
        .route("/clients/{id}/tariff-blocks/{tariff_id}", delete(remove))
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<BlocksView>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .client_tariff_blocks()
            .view(ClientId(id))
            .await?,
    ))
}

async fn put(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<BlockInput>,
) -> ApiResult<Json<BlocksView>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .client_tariff_blocks()
            .put(ClientId(id), &body, admin.0.admin_id)
            .await?,
    ))
}

async fn remove(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, tariff_id)): Path<(i64, i64)>,
) -> ApiResult<Json<BlocksView>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .client_tariff_blocks()
            .remove(ClientId(id), TariffId(tariff_id), admin.0.admin_id)
            .await?,
    ))
}
