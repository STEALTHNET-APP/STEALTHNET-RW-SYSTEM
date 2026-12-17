use super::admin_link::refused;
use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use sn_services::admin_bot::{AdminBotStart, AdminBotState};
use sn_services::admin_link::LinkConfirm;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/bot", get(read).delete(unlink))
        .route("/auth/bot/link", post(start))
}

async fn read(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<AdminBotState>> {
    admin.require_session()?;
    Ok(Json(
        state.services.admin_bot().state(admin.0.admin_id).await?,
    ))
}

async fn start(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<LinkConfirm>,
) -> ApiResult<Json<AdminBotStart>> {
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admin_bot()
            .start(&admin.0, &body)
            .await
            .map_err(refused)?,
    ))
}

async fn unlink(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<AdminBotState>> {
    admin.require_session()?;
    Ok(Json(
        state.services.admin_bot().unlink(admin.0.admin_id).await?,
    ))
}
