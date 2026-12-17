use crate::error::ApiResult;
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::faq::Faq;
use sn_services::faq::FaqView;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings/faq", get(view).put(update))
        .route("/settings/faq/clean", post(clean))
}

async fn current(state: &AppState) -> FaqView {
    let landing = state.static_landing.questions(state).await;
    state.services.faq().view(landing)
}

async fn view(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<FaqView>> {
    admin.require(Permission::Settings)?;
    Ok(Json(current(&state).await))
}

async fn update(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Faq>,
) -> ApiResult<Json<FaqView>> {
    admin.require(Permission::Settings)?;
    state.services.faq().update(body, admin.0.admin_id).await?;
    Ok(Json(current(&state).await))
}

#[derive(Deserialize)]
struct Pasted {
    html: String,
}

async fn clean(
    admin: CurrentAdmin,
    ApiJson(body): ApiJson<Pasted>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::Settings)?;
    Ok(Json(serde_json::json!({
        "html": sn_domain::documents::clean_paste(&body.html)
    })))
}
