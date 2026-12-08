use crate::error::ApiResult;
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::own_site::ARCHIVE_MAX_BYTES;
use sn_services::own_site::OwnSiteView;

const UPLOAD_LIMIT: usize = ARCHIVE_MAX_BYTES as usize + 64 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/own-site", get(view).patch(switch))
        .route(
            "/settings/own-site/archive",
            post(upload)
                .delete(remove)
                .layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
}

#[derive(Debug, Deserialize)]
struct Switch {
    enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
struct Upload {
    #[serde(default)]
    name: Option<String>,
}

async fn view(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<OwnSiteView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.own_site().view()))
}

async fn switch(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Switch>,
) -> ApiResult<Json<OwnSiteView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .own_site()
            .set_enabled(body.enabled, admin.0.admin_id)
            .await?,
    ))
}

async fn upload(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<Upload>,
    body: Bytes,
) -> ApiResult<Json<OwnSiteView>> {
    admin.require(Permission::Settings)?;
    let name = query.name.unwrap_or_default();
    Ok(Json(
        state
            .services
            .own_site()
            .upload(&name, body, admin.0.admin_id)
            .await?,
    ))
}

async fn remove(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<OwnSiteView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state.services.own_site().remove(admin.0.admin_id).await?,
    ))
}
