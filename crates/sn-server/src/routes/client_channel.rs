use crate::error::ApiResult;
use crate::extract::CurrentClient;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use sn_services::channel_bonus::Claim;

pub fn routes() -> Router<AppState> {
    Router::new().route("/channel/bonus", post(claim).delete(hide))
}

async fn claim(client: CurrentClient, State(state): State<AppState>) -> ApiResult<Json<Claim>> {
    client.require_full()?;
    Ok(Json(
        state
            .services
            .channel_bonus()
            .claim_as(client.0.client_id, client.0.channel)
            .await?,
    ))
}

async fn hide(client: CurrentClient, State(state): State<AppState>) -> ApiResult<StatusCode> {
    client.require_full()?;
    state
        .services
        .channel_bonus()
        .hide(client.0.client_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
