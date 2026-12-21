use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::{AdminRole, Permission};
use sn_domain::ids::AdminId;
use sn_modules::catalog::utm::sources::KnownSource;
use sn_services::admins::{
    AccessRequest, AdminView, IssuedPassword, ModulePagesRequest, NewAdminRequest, UtmLinkBrief,
};
use sn_services::ext_modules::StaffPage;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admins", get(list).post(create))
        .route("/admins/utm-links", get(utm_links))
        .route("/admins/utm-sources", get(utm_sources))
        .route("/admins/module-pages", get(module_pages))
        .route("/admins/{id}/role", post(set_role))
        .route("/admins/{id}/access", put(set_access))
        .route("/admins/{id}/module-pages", post(set_module_pages))
        .route("/admins/{id}/remna-sync", post(set_remna_sync))
        .route("/admins/{id}/backups", post(set_backups))
        .route("/admins/{id}/audit-log", post(set_audit_log))
        .route("/admins/{id}/bot-management", post(set_bot_management))
        .route("/admins/{id}/disable", post(disable))
        .route("/admins/{id}/enable", post(enable))
        .route("/admins/{id}/password", post(reset_password))
        .route("/admins/{id}/2fa/reset", post(reset_two_factor))
        .route("/admins/{id}/clients-export", post(set_clients_export))
        .route("/admins/{id}/discounts", post(set_discounts))
        .route("/admins/{id}/balance", post(set_balance))
        .route("/admins/{id}/withdrawals", post(set_withdrawals))
}

#[derive(Debug, Deserialize)]
struct RoleBody {
    role: AdminRole,
}

#[derive(Debug, Deserialize)]
struct GrantBody {
    on: bool,
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<AdminView>>> {
    admin.require(Permission::Admins)?;
    Ok(Json(state.services.admins().list().await?))
}

async fn utm_links(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<UtmLinkBrief>>> {
    admin.require(Permission::Admins)?;
    Ok(Json(state.services.admins().utm_links().await?))
}

async fn utm_sources(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<KnownSource>>> {
    admin.require(Permission::Admins)?;
    Ok(Json(state.services.admins().utm_sources().await?))
}

async fn module_pages(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<StaffPage>>> {
    admin.require(Permission::Admins)?;
    Ok(Json(state.services.ext_modules().pages().await?))
}

async fn set_module_pages(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ModulePagesRequest>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_module_pages(admin.0.admin_id, AdminId(id), &body)
            .await?,
    ))
}

async fn set_access(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<AccessRequest>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_access(admin.0.admin_id, AdminId(id), &body)
            .await?,
    ))
}

async fn create(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<NewAdminRequest>,
) -> ApiResult<Json<IssuedPassword>> {
    admin.require(Permission::Admins)?;
    Ok(Json(
        state
            .services
            .admins()
            .create(admin.0.admin_id, &body)
            .await?,
    ))
}

async fn set_role(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<RoleBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    Ok(Json(
        state
            .services
            .admins()
            .set_role(admin.0.admin_id, AdminId(id), body.role)
            .await?,
    ))
}

async fn set_remna_sync(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_remna_sync(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_backups(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_backups(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_audit_log(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_audit_log(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_bot_management(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_bot_management(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_clients_export(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_clients_export(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_discounts(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_discounts(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_balance(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_balance(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn set_withdrawals(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GrantBody>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .admins()
            .set_withdrawals(admin.0.admin_id, AdminId(id), body.on)
            .await?,
    ))
}

async fn disable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    Ok(Json(
        state
            .services
            .admins()
            .disable(admin.0.admin_id, AdminId(id))
            .await?,
    ))
}

async fn enable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    Ok(Json(
        state
            .services
            .admins()
            .enable(admin.0.admin_id, AdminId(id))
            .await?,
    ))
}

async fn reset_password(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<IssuedPassword>> {
    admin.require(Permission::Admins)?;
    Ok(Json(
        state
            .services
            .admins()
            .reset_password(admin.0.admin_id, AdminId(id))
            .await?,
    ))
}

async fn reset_two_factor(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<AdminView>> {
    admin.require(Permission::Admins)?;
    Ok(Json(
        state
            .services
            .admins()
            .reset_two_factor(admin.0.admin_id, AdminId(id))
            .await?,
    ))
}
