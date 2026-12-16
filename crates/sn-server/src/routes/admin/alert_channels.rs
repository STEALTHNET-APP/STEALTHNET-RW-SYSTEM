use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use sn_domain::access::Permission;
use sn_services::alert_channels::{
    AlertChannels, ChannelInput, ChannelView, Checked, GroupLink, GroupSearch, Overview, Preview,
    ReportsView, Schedule,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/alert-channels", get(overview).post(create))
        .route("/alert-channels/{id}", put(update).delete(remove))
        .route("/alert-channels/{id}/enable", post(enable))
        .route("/alert-channels/{id}/disable", post(disable))
        .route("/alert-channels/{id}/test", post(test))
        .route("/alert-channels/{id}/group-link", post(group_link))
        .route("/alert-channels/{id}/find-group", post(find_group))
        .route("/alert-channels/reports", put(save_reports))
        .route("/alert-channels/reports/send", post(send_report))
        .route("/alert-channels/reports/preview", get(preview_report))
}

async fn overview(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<Overview>> {
    admin.require(Permission::Settings)?;
    Ok(Json(AlertChannels::new(&state.services).overview().await?))
}

async fn create(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<ChannelInput>,
) -> ApiResult<Json<ChannelView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services)
            .create(&admin.0, &body)
            .await?,
    ))
}

async fn update(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ChannelInput>,
) -> ApiResult<Json<ChannelView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services)
            .update(&admin.0, id, &body)
            .await?,
    ))
}

async fn remove(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::Settings)?;
    AlertChannels::new(&state.services)
        .delete(&admin.0, id)
        .await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

async fn enable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<ChannelView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services)
            .set_active(&admin.0, id, true)
            .await?,
    ))
}

async fn disable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<ChannelView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services)
            .set_active(&admin.0, id, false)
            .await?,
    ))
}

async fn test(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Checked>> {
    admin.require(Permission::Settings)?;
    Ok(Json(AlertChannels::new(&state.services).test(id).await?))
}

async fn group_link(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<GroupLink>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services).group_link(id).await?,
    ))
}

async fn find_group(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<GroupSearch>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services)
            .find_group(&admin.0, id)
            .await?,
    ))
}

async fn save_reports(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Schedule>,
) -> ApiResult<Json<ReportsView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        AlertChannels::new(&state.services)
            .save_reports(&admin.0, body)
            .await?,
    ))
}

async fn send_report(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::Settings)?;
    let period = AlertChannels::new(&state.services)
        .send_report(&admin.0)
        .await?;
    Ok(Json(serde_json::json!({ "period": period })))
}

async fn preview_report(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Preview>> {
    admin.require(Permission::Settings)?;
    admin.require(Permission::Money)?;
    Ok(Json(
        AlertChannels::new(&state.services).preview_report().await?,
    ))
}
