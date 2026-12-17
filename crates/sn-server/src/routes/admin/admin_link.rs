use crate::admin_gate::{dropped_cookie, link_cookie};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::SET_COOKIE;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use sn_domain::access::Permission;
use sn_services::ServiceError;
use sn_services::admin_link::{AdminLinkView, IssuedLink, LinkConfirm};
use sn_services::auth::{TOTP_INVALID, TOTP_REQUIRED};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/admin-link", get(read))
        .route("/settings/admin-link/enable", post(enable))
        .route("/settings/admin-link/rotate", post(rotate))
        .route("/settings/admin-link/disable", post(disable))
}

#[derive(Serialize)]
struct Issued {
    #[serde(flatten)]
    view: AdminLinkView,
    link: String,
}

fn owner_only(admin: &CurrentAdmin) -> ApiResult<()> {
    admin.require(Permission::Admins)?;
    admin.require_session()
}

pub(super) fn refused(err: ServiceError) -> ApiError {
    let code = err.code();
    let mut api = ApiError::from(err);
    if code == TOTP_REQUIRED || code == TOTP_INVALID {
        api.status = StatusCode::UNPROCESSABLE_ENTITY;
    }
    api
}

fn answer(state: &AppState, issued: IssuedLink) -> Response {
    let mut response = Json(Issued {
        link: issued.path(),
        view: issued.view.clone(),
    })
    .into_response();
    let headers = response.headers_mut();
    if let Some(old) = issued.replaced.as_deref()
        && let Some(cookie) = dropped_cookie(state, old)
    {
        headers.append(SET_COOKIE, cookie);
    }
    if let Some(cookie) = link_cookie(state, &issued.name, &issued.value) {
        headers.append(SET_COOKIE, cookie);
    }
    response
}

async fn read(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<AdminLinkView>> {
    owner_only(&admin)?;
    Ok(Json(state.services.admin_link().view()))
}

async fn enable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<LinkConfirm>,
) -> ApiResult<Response> {
    owner_only(&admin)?;
    let issued = state
        .services
        .admin_link()
        .enable(&admin.0, &body)
        .await
        .map_err(refused)?;
    Ok(answer(&state, issued))
}

async fn rotate(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<LinkConfirm>,
) -> ApiResult<Response> {
    owner_only(&admin)?;
    let issued = state
        .services
        .admin_link()
        .rotate(&admin.0, &body)
        .await
        .map_err(refused)?;
    Ok(answer(&state, issued))
}

async fn disable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<LinkConfirm>,
) -> ApiResult<Response> {
    owner_only(&admin)?;
    let closed = state
        .services
        .admin_link()
        .disable(&admin.0, &body)
        .await
        .map_err(refused)?;
    let mut response = Json(closed.view).into_response();
    if let Some(old) = closed.replaced.as_deref()
        && let Some(cookie) = dropped_cookie(&state, old)
    {
        response.headers_mut().append(SET_COOKIE, cookie);
    }
    Ok(response)
}
