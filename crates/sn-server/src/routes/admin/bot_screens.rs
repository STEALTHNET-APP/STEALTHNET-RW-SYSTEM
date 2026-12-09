use crate::error::ApiResult;
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_services::bot_screens::{
    DraftUpdate, PreviewRequest, PreviewView, PublishRequest, RollbackRequest, ScreensView,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/bot/screens", get(view))
        .route("/bot/screens/off", put(off))
        .route("/bot/screens/{bot}/draft", put(draft))
        .route("/bot/screens/{bot}/publish", post(publish))
        .route("/bot/screens/{bot}/rollback", post(rollback))
        .route("/bot/screens/{bot}/enabled", put(enabled))
        .route("/bot/screens/{bot}/preview", post(preview))
}

#[derive(Debug, Default, Deserialize)]
struct BotQuery {
    #[serde(default)]
    bot: Option<i64>,
}

async fn view(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<BotQuery>,
) -> ApiResult<Json<ScreensView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.bot_screens().view(query.bot).await?))
}

async fn draft(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(bot): Path<i64>,
    ApiJson(body): ApiJson<DraftUpdate>,
) -> ApiResult<Json<ScreensView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .bot_screens()
            .save_draft(bot, &body, admin.0.admin_id)
            .await?,
    ))
}

async fn publish(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(bot): Path<i64>,
    ApiJson(body): ApiJson<PublishRequest>,
) -> ApiResult<Json<ScreensView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .bot_screens()
            .publish(bot, &body, admin.0.admin_id)
            .await?,
    ))
}

async fn rollback(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(bot): Path<i64>,
    ApiJson(body): ApiJson<RollbackRequest>,
) -> ApiResult<Json<ScreensView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .bot_screens()
            .rollback(bot, &body, admin.0.admin_id)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct EnabledBody {
    enabled: bool,
}

async fn enabled(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(bot): Path<i64>,
    ApiJson(body): ApiJson<EnabledBody>,
) -> ApiResult<Json<ScreensView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .bot_screens()
            .set_enabled(bot, body.enabled, admin.0.admin_id)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct OffBody {
    off: bool,
    #[serde(default)]
    bot: Option<i64>,
}

async fn off(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<OffBody>,
) -> ApiResult<Json<ScreensView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .bot_screens()
            .set_off(body.bot, body.off, admin.0.admin_id)
            .await?,
    ))
}

async fn preview(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(bot): Path<i64>,
    ApiJson(body): ApiJson<PreviewRequest>,
) -> ApiResult<Json<PreviewView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state.services.bot_screens().preview(bot, &body).await?,
    ))
}
