use crate::error::ApiResult;
use crate::extract::{ApiJson, Meta};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use sn_services::app_links::OpenedApp;
use sn_services::bot_connect::ConnectPage;
use sn_services::device_links::DevicePage;
use sn_services::limits::rules;

pub const PATH: &str = "/api/public/app-link";
pub const CONNECT_PATH: &str = "/api/public/connect-link";
pub const DEVICE_PATH: &str = "/api/public/device-link";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(PATH, post(open))
        .route(CONNECT_PATH, post(connect))
        .route(DEVICE_PATH, post(device))
}

#[derive(Deserialize)]
struct Open {
    token: String,
    holder: String,
}

async fn open(
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<Open>,
) -> ApiResult<Json<OpenedApp>> {
    state
        .services
        .limits()
        .hit_ip(rules::APP_LINK_IP, meta.ip.as_deref())
        .await?;
    Ok(Json(
        state
            .services
            .app_links()
            .open(&body.token, &body.holder)
            .await?,
    ))
}

#[derive(Deserialize)]
struct Connect {
    key: String,
}

async fn connect(
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<Connect>,
) -> ApiResult<Json<ConnectPage>> {
    state
        .services
        .limits()
        .hit_ip(rules::CONNECT_LINK_IP, meta.ip.as_deref())
        .await?;
    Ok(Json(state.services.bot_connect().open(&body.key).await?))
}

#[derive(Deserialize)]
struct Device {
    token: String,
}

async fn device(
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<Device>,
) -> ApiResult<Json<DevicePage>> {
    state
        .services
        .limits()
        .hit_ip(rules::DEVICE_LINK_IP, meta.ip.as_deref())
        .await?;
    Ok(Json(state.services.device_links().open(&body.token).await?))
}
