use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use sn_domain::access::Permission;
use sn_domain::counters::Counters;
use sn_services::counters::CountersView;

pub fn routes() -> Router<AppState> {
    Router::new().route("/settings/counters", get(view).put(update))
}

async fn view(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<CountersView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.counters().view()))
}

async fn update(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Counters>,
) -> ApiResult<Json<CountersView>> {
    admin.require(Permission::Settings)?;
    state
        .services
        .counters()
        .update(body, admin.0.admin_id)
        .await?;
    Ok(Json(state.services.counters().view()))
}
