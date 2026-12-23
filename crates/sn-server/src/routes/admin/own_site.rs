use super::themes::{rejection, zip_response};
use crate::error::ApiResult;
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::own_site_cards::{Shelf, shelf_of};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::image::LANDING_MAX_BYTES;
use sn_domain::own_site::ARCHIVE_MAX_BYTES;
use sn_domain::site_template::{Look, VALUES_MAX_BYTES};
use sn_domain::theme::FONT_MAX_BYTES;
use sn_services::own_site::{INVALID, OwnSiteView, Uploaded};
use sn_services::own_site_fields::{FieldImage, FieldsView};
use std::collections::BTreeMap;

const UPLOAD_LIMIT: usize = ARCHIVE_MAX_BYTES as usize + 64 * 1024;
const IMAGE_LIMIT: usize = LANDING_MAX_BYTES + 64 * 1024;
const FONT_LIMIT: usize = FONT_MAX_BYTES + 64 * 1024;
const FIELDS_LIMIT: usize = VALUES_MAX_BYTES * 4;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/own-site", get(view).patch(switch))
        .route("/settings/own-site/sample", get(sample))
        .route(
            "/settings/own-site/fields",
            put(save_fields)
                .get(fields)
                .layer(DefaultBodyLimit::max(FIELDS_LIMIT)),
        )
        .route("/settings/own-site/tariffs", get(tariffs))
        .route(
            "/settings/own-site/font",
            post(upload_font).layer(DefaultBodyLimit::max(FONT_LIMIT)),
        )
        .route(
            "/settings/own-site/image",
            post(upload_image).layer(DefaultBodyLimit::max(IMAGE_LIMIT)),
        )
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

#[derive(Debug, Deserialize)]
struct SavedFields {
    version: String,
    values: BTreeMap<String, String>,
    #[serde(default)]
    look: Option<Look>,
    #[serde(default)]
    forget_lost: bool,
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
) -> ApiResult<Response> {
    admin.require(Permission::Settings)?;
    let name = query.name.unwrap_or_default();
    let uploaded = state
        .services
        .own_site()
        .upload(&name, body, admin.0.admin_id)
        .await?;
    Ok(match uploaded {
        Uploaded::Ready(view) => Json(*view).into_response(),
        Uploaded::Rejected(rejected) => rejection(INVALID, rejected),
    })
}

async fn fields(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<FieldsView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.own_site().fields().await?))
}

async fn save_fields(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<SavedFields>,
) -> ApiResult<Json<FieldsView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .own_site()
            .save_fields(
                &body.version,
                body.values,
                body.look,
                body.forget_lost,
                admin.0.admin_id,
            )
            .await?,
    ))
}

async fn tariffs(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Option<Shelf>>> {
    admin.require(Permission::Settings)?;
    Ok(Json(match state.services.own_site().files().await? {
        Some(files) => Some(shelf_of(&state, &files).await),
        None => None,
    }))
}

async fn upload_font(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<Json<FieldImage>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .own_site()
            .upload_font(&body, admin.0.admin_id)
            .await?,
    ))
}

async fn upload_image(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<Json<FieldImage>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .own_site()
            .upload_image(&body, admin.0.admin_id)
            .await?,
    ))
}

async fn sample(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Response> {
    admin.require(Permission::Settings)?;
    Ok(zip_response(state.services.own_site().sample()?))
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
