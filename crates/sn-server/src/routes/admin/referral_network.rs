use crate::error::ApiResult;
use crate::extract::{ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::ids::ClientId;
use sn_services::referral_network::{Branch, Network, NetworkPage};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/referral-network", get(active))
        .route("/referral-network/{id}", get(around))
        .route("/referral-network/{id}/branch", get(branch))
        .route("/referral-network/{id}/invited", get(invited))
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: i64,
}

async fn active(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<After>,
) -> ApiResult<Json<NetworkPage>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .referral_network()
            .most_active(query.after, admin.can(Permission::Money))
            .await?,
    ))
}

async fn around(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Network>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .referral_network()
            .around(ClientId(id), admin.can(Permission::Money))
            .await?,
    ))
}

async fn branch(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Branch>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .referral_network()
            .branch(ClientId(id))
            .await?,
    ))
}

async fn invited(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiQuery(query): ApiQuery<After>,
) -> ApiResult<Json<NetworkPage>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .referral_network()
            .children(ClientId(id), query.after, admin.can(Permission::Money))
            .await?,
    ))
}
