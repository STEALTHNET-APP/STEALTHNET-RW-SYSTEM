use super::clients::{client_filter, client_sort};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, Uri};
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_services::client_views::{ClientViews, clean_query};
use sn_store::ClientView;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients/views", get(list).post(create))
        .route("/clients/views/{id}", put(update).delete(remove))
}

#[derive(Serialize)]
struct Views {
    items: Vec<ClientView>,
}

#[derive(Deserialize)]
struct NewView {
    name: String,
    query: String,
}

#[derive(Deserialize)]
struct ViewChange {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    query: Option<String>,
}

fn allowed(admin: &CurrentAdmin) -> ApiResult<()> {
    admin.require(Permission::ClientsRead)?;
    admin.require_session()
}

fn checked(admin: &CurrentAdmin, raw: &str) -> ApiResult<String> {
    let query = clean_query(raw)?;
    let uri: Uri = format!("/?{query}")
        .parse()
        .map_err(|_| ApiError::bad_request("validation.view", "Набор записан неверно"))?;
    let Ok(Query(pairs)) = Query::<Vec<(String, String)>>::try_from_uri(&uri) else {
        return Err(ApiError::bad_request(
            "validation.view",
            "Набор записан неверно",
        ));
    };
    let pairs: Vec<(String, String)> = pairs
        .into_iter()
        .map(|(key, value)| match key.as_str() {
            "from" | "to" if NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").is_ok() => {
                let at = format!("{}T00:00:00Z", value.trim());
                (key, at)
            }
            _ => (key, value),
        })
        .collect();
    let value = |key: &str| {
        pairs
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    client_filter(admin, &pairs, value("q"))?;
    client_sort(admin, value("sort"))?;
    Ok(query)
}

async fn list(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Json<Views>> {
    allowed(&admin)?;
    let items = ClientViews::new(&state.services)
        .list(admin.0.admin_id)
        .await?;
    Ok(Json(Views { items }))
}

async fn create(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<NewView>,
) -> ApiResult<Json<ClientView>> {
    allowed(&admin)?;
    let query = checked(&admin, &body.query)?;
    Ok(Json(
        ClientViews::new(&state.services)
            .create(admin.0.admin_id, &body.name, &query)
            .await?,
    ))
}

async fn update(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ViewChange>,
) -> ApiResult<Json<ClientView>> {
    allowed(&admin)?;
    let query = body
        .query
        .as_deref()
        .map(|raw| checked(&admin, raw))
        .transpose()?;
    Ok(Json(
        ClientViews::new(&state.services)
            .update(admin.0.admin_id, id, body.name.as_deref(), query.as_deref())
            .await?,
    ))
}

async fn remove(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    allowed(&admin)?;
    ClientViews::new(&state.services)
        .delete(admin.0.admin_id, id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
