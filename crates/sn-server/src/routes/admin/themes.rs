use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::theme::{ARCHIVE_MAX_BYTES, Scope};
use sn_services::themes::{INVALID, Rejected, ThemeArchive, ThemesView, Uploaded};

const UPLOAD_LIMIT: usize = ARCHIVE_MAX_BYTES as usize + 64 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/theme", get(view).delete(reset))
        .route("/settings/theme/apply", post(apply))
        .route("/settings/theme/scope", post(scope))
        .route("/settings/theme/restore", post(restore))
        .route("/settings/theme/draft", axum::routing::delete(discard))
        .route("/settings/theme/sample", get(sample))
        .route("/settings/theme/present", get(present))
        .route(
            "/settings/theme/archive",
            get(download)
                .post(upload)
                .layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
}

#[derive(Debug, Default, Deserialize)]
struct Upload {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Placed {
    id: String,
    scope: Scope,
}

#[derive(Debug, Deserialize)]
struct Chosen {
    id: String,
}

async fn view(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<ThemesView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.themes().view()))
}

pub(super) fn rejection(code: &'static str, rejected: Rejected) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(serde_json::json!({
            "error": {
                "code": code,
                "message": format!("{} не загружен", rejected.archive),
                "problems": rejected.problems,
                "total": rejected.total,
            }
        })),
    )
        .into_response()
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
        .themes()
        .upload(&name, body, admin.0.admin_id)
        .await?;
    Ok(match uploaded {
        Uploaded::Ready(view) => Json(view).into_response(),
        Uploaded::Rejected(rejected) => rejection(INVALID, rejected),
    })
}

async fn apply(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Placed>,
) -> ApiResult<Json<ThemesView>> {
    admin.require(Permission::Settings)?;
    let themes = state.services.themes();
    Ok(Json(
        themes.apply(&body.id, body.scope, admin.0.admin_id).await?,
    ))
}

async fn scope(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Placed>,
) -> ApiResult<Json<ThemesView>> {
    admin.require(Permission::Settings)?;
    let themes = state.services.themes();
    Ok(Json(
        themes
            .set_scope(&body.id, body.scope, admin.0.admin_id)
            .await?,
    ))
}

async fn restore(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Chosen>,
) -> ApiResult<Json<ThemesView>> {
    admin.require(Permission::Settings)?;
    let themes = state.services.themes();
    Ok(Json(themes.restore(&body.id, admin.0.admin_id).await?))
}

async fn discard(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<Chosen>,
) -> ApiResult<Json<ThemesView>> {
    admin.require(Permission::Settings)?;
    let themes = state.services.themes();
    Ok(Json(themes.discard(&query.id, admin.0.admin_id).await?))
}

async fn reset(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<ThemesView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.themes().reset(admin.0.admin_id).await?))
}

const NO_SNIFF: HeaderName = header::X_CONTENT_TYPE_OPTIONS;

pub(super) fn zip_response(archive: ThemeArchive) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/zip"),
            (header::CONTENT_DISPOSITION, "attachment"),
            (header::CACHE_CONTROL, "no-store"),
            (NO_SNIFF, "nosniff"),
        ],
        archive.bytes,
    )
        .into_response()
}

async fn download(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<Chosen>,
) -> ApiResult<Response> {
    admin.require(Permission::Settings)?;
    Ok(zip_response(
        state.services.themes().archive(&query.id).await?,
    ))
}

async fn sample(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Response> {
    admin.require(Permission::Settings)?;
    state
        .services
        .themes()
        .sample()
        .map(zip_response)
        .map_err(ApiError::from)
}

async fn present(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Response> {
    admin.require(Permission::Settings)?;
    Ok(zip_response(state.services.themes().present().await?))
}
