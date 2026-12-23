use super::settings::IMAGE_UPLOAD_LIMIT;
use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use sn_domain::access::Permission;
use sn_domain::highlights::Highlights;
use sn_services::highlights::{HighlightsView, Place, StoredPicture};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/highlights", get(view).put(update))
        .route(
            "/settings/highlights/images/{place}",
            post(upload).layer(DefaultBodyLimit::max(IMAGE_UPLOAD_LIMIT)),
        )
}

async fn view(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<HighlightsView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(state.services.highlights().view().await?))
}

async fn update(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Highlights>,
) -> ApiResult<Json<HighlightsView>> {
    admin.require(Permission::Settings)?;
    let highlights = state.services.highlights();
    highlights.update(body, admin.0.admin_id).await?;
    Ok(Json(highlights.view().await?))
}

async fn upload(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(place): Path<Place>,
    body: Bytes,
) -> ApiResult<Json<StoredPicture>> {
    admin.require(Permission::Settings)?;
    Ok(Json(
        state
            .services
            .highlights()
            .upload(place, &body, admin.0.admin_id)
            .await?,
    ))
}
