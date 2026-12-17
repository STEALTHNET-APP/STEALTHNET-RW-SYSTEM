use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentClient, Meta};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

pub const ACCEPT_PATH: &str = "/api/client/consent";
pub const OPEN_PATHS: [&str; 4] = [
    ACCEPT_PATH,
    "/api/client/me",
    "/api/client/locale",
    "/api/client/auth/logout",
];

pub fn routes() -> Router<AppState> {
    Router::new().route("/consent", post(accept))
}

#[derive(Deserialize)]
struct Accepted {
    version: String,
}

async fn accept(
    client: CurrentClient,
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<Accepted>,
) -> ApiResult<Json<serde_json::Value>> {
    state
        .services
        .consents()
        .accept(&client.0, &body.version, &meta)
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
