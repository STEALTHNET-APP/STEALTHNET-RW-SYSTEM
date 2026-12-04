use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin, Meta};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_services::ServiceError;
use sn_services::audit_journal::clearing::{ClearDone, ClearPreview, ClearScope, RetentionView};
use sn_services::audit_journal::{
    ClientChoice, JournalItem, JournalMeta, JournalPage, JournalQuery,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/audit", get(list))
        .route("/audit/meta", get(meta))
        .route("/audit/clients", get(clients))
        .route("/audit/retention", get(retention).put(set_retention))
        .route("/audit/clear/preview", post(clear_preview))
        .route("/audit/clear", post(clear))
        .route("/audit/{id}", get(entry))
}

fn mapped(err: ServiceError) -> ApiError {
    let code = err.code();
    let mut api = ApiError::from(err);
    if code == sn_services::auth::TOTP_REQUIRED || code == sn_services::auth::TOTP_INVALID {
        api.status = StatusCode::UNPROCESSABLE_ENTITY;
    }
    api
}

#[derive(Debug, Deserialize)]
struct Confirm {
    password: String,
    #[serde(default)]
    code: Option<String>,
}

impl Confirm {
    fn pair(&self) -> (&str, Option<&str>) {
        (&self.password, self.code.as_deref())
    }
}

fn allowed(admin: &CurrentAdmin) -> ApiResult<()> {
    admin.require_session()?;
    admin.require(Permission::AuditLog)
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<JournalQuery>,
) -> ApiResult<Json<JournalPage>> {
    allowed(&admin)?;
    Ok(Json(state.services.audit_journal().page(&query).await?))
}

async fn meta(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<JournalMeta>> {
    allowed(&admin)?;
    Ok(Json(state.services.audit_journal().meta().await?))
}

async fn entry(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<JournalItem>> {
    allowed(&admin)?;
    Ok(Json(state.services.audit_journal().entry(id).await?))
}

#[derive(Debug, Default, Deserialize)]
struct ClientsQuery {
    #[serde(default)]
    q: String,
}

async fn clients(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ClientsQuery>,
) -> ApiResult<Json<Vec<ClientChoice>>> {
    allowed(&admin)?;
    Ok(Json(
        state.services.audit_journal().clients(&query.q).await?,
    ))
}

async fn retention(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<RetentionView>> {
    allowed(&admin)?;
    Ok(Json(
        state.services.audit_journal().retention(&admin.0).await?,
    ))
}

#[derive(Debug, Deserialize)]
struct RetentionBody {
    #[serde(default)]
    days: Option<u32>,
    confirm: Confirm,
}

async fn set_retention(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<RetentionBody>,
) -> ApiResult<Json<RetentionView>> {
    allowed(&admin)?;
    Ok(Json(
        state
            .services
            .audit_journal()
            .set_retention(&admin.0, body.days, body.confirm.pair(), meta.ip)
            .await
            .map_err(mapped)?,
    ))
}

async fn clear_preview(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(scope): ApiJson<ClearScope>,
) -> ApiResult<Json<ClearPreview>> {
    allowed(&admin)?;
    Ok(Json(
        state
            .services
            .audit_journal()
            .clear_preview(&admin.0, &scope)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct ClearBody {
    #[serde(flatten)]
    scope: ClearScope,
    confirm: Confirm,
}

async fn clear(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<ClearBody>,
) -> ApiResult<Json<ClearDone>> {
    allowed(&admin)?;
    Ok(Json(
        state
            .services
            .audit_journal()
            .clear(&admin.0, &body.scope, body.confirm.pair(), meta.ip)
            .await
            .map_err(mapped)?,
    ))
}
