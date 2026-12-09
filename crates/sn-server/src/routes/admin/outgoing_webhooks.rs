use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_services::webhooks::{
    Checked, Created, DeliveryDetails, DeliveryView, Endpoint, EndpointInput, Journal, Overview,
    Secret, Webhooks,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/outgoing-webhooks", get(overview).post(create))
        .route("/outgoing-webhooks/{id}", put(update).delete(remove))
        .route("/outgoing-webhooks/{id}/enable", post(enable))
        .route("/outgoing-webhooks/{id}/disable", post(disable))
        .route("/outgoing-webhooks/{id}/secret", post(rotate))
        .route("/outgoing-webhooks/{id}/test", post(test))
        .route("/outgoing-webhooks/{id}/deliveries", get(journal))
        .route(
            "/outgoing-webhooks/{id}/deliveries/{delivery}",
            get(delivery),
        )
        .route(
            "/outgoing-webhooks/{id}/deliveries/{delivery}/retry",
            post(retry),
        )
}

#[derive(Debug, Default, Deserialize)]
struct JournalQuery {
    #[serde(default)]
    failed: bool,
    before: Option<i64>,
}

async fn overview(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<Overview>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services).overview(&admin.0).await?,
    ))
}

async fn create(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<EndpointInput>,
) -> ApiResult<Json<Created>> {
    admin.require(Permission::Settings)?;
    admin.require_session()?;
    Ok(Json(
        Webhooks::new(&state.services)
            .create(&admin.0, &body)
            .await?,
    ))
}

async fn update(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<EndpointInput>,
) -> ApiResult<Json<Endpoint>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services)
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
    Webhooks::new(&state.services).delete(&admin.0, id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

async fn enable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Endpoint>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services)
            .set_active(&admin.0, id, true)
            .await?,
    ))
}

async fn disable(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Endpoint>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services)
            .set_active(&admin.0, id, false)
            .await?,
    ))
}

async fn rotate(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Secret>> {
    admin.require(Permission::Settings)?;
    admin.require_session()?;
    Ok(Json(
        Webhooks::new(&state.services)
            .rotate_secret(&admin.0, id)
            .await?,
    ))
}

async fn test(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Checked>> {
    admin.require(Permission::Settings)?;
    Ok(Json(Webhooks::new(&state.services).test(id).await?))
}

async fn journal(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<JournalQuery>,
) -> ApiResult<Json<Journal>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services)
            .journal(id, query.failed, query.before)
            .await?,
    ))
}

async fn delivery(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, delivery)): Path<(i64, i64)>,
) -> ApiResult<Json<DeliveryDetails>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services)
            .delivery(&admin.0, id, delivery)
            .await?,
    ))
}

async fn retry(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, delivery)): Path<(i64, i64)>,
) -> ApiResult<Json<DeliveryView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        Webhooks::new(&state.services)
            .redeliver(&admin.0, id, delivery)
            .await?,
    ))
}
