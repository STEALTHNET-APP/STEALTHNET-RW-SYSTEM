use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_services::multi_bots::{MultiBotView, MultiBotsView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/multi-bots", get(list).post(add))
        .route("/multi-bots/{id}", patch(toggle).delete(remove))
        .route("/multi-bots/{id}/take-over", post(take_over))
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<MultiBotsView>> {
    admin.require(Permission::BotManagement)?;
    Ok(Json(state.services.multi_bots().list().await?))
}

#[derive(Deserialize)]
struct AddRequest {
    name: String,
    token: String,
}

async fn add(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<AddRequest>,
) -> ApiResult<(StatusCode, Json<MultiBotView>)> {
    admin.require(Permission::BotManagement)?;
    let created = state
        .services
        .multi_bots()
        .add(&body.name, &body.token, admin.0.admin_id)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[derive(Deserialize)]
struct ToggleRequest {
    enabled: bool,
}

async fn toggle(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ToggleRequest>,
) -> ApiResult<Json<MultiBotView>> {
    admin.require(Permission::BotManagement)?;
    Ok(Json(
        state
            .services
            .multi_bots()
            .set_enabled(id, body.enabled, admin.0.admin_id)
            .await?,
    ))
}

async fn remove(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::BotManagement)?;
    state
        .services
        .multi_bots()
        .remove(id, admin.0.admin_id)
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn take_over(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<MultiBotView>> {
    admin.require(Permission::BotManagement)?;
    Ok(Json(
        state
            .services
            .multi_bots()
            .take_over(id, admin.0.admin_id)
            .await?,
    ))
}
