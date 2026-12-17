use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::ids::ClientId;
use sn_services::subscriptions::{LinkOutcome, LinkRow, LinkTarget};

pub fn routes() -> Router<AppState> {
    Router::new().route("/clients/{id}/reissue-links", get(list).post(reissue))
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<LinkRow>>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .subscriptions()
            .links_for_reissue(ClientId(id))
            .await?,
    ))
}

#[derive(Deserialize)]
struct ReissueRequest {
    subscriptions: Vec<LinkTarget>,
    #[serde(default)]
    notify: bool,
}

async fn reissue(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ReissueRequest>,
) -> ApiResult<Json<Vec<LinkOutcome>>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .subscriptions()
            .reissue_links(
                ClientId(id),
                &body.subscriptions,
                body.notify,
                admin.actor(),
            )
            .await?,
    ))
}
