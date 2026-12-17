use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::ids::SubscriptionId;
use sn_domain::paging::PageRequest;
use sn_services::subscriptions::SubscriptionDeletePreview;
use sn_store::{SubscriptionCursor, SubscriptionFilter, SubscriptionListItem, SubscriptionOrder};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/subscriptions", get(list))
        .route("/subscriptions/bulk-delete", post(bulk_delete))
        .route("/subscriptions/bulk-delete/preview", post(preview))
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    after: Option<String>,
}

fn given(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn row(item: &SubscriptionListItem) -> serde_json::Value {
    let sub = &item.subscription;
    serde_json::json!({
        "id": sub.id,
        "client": {
            "id": item.client_id,
            "name": item.name,
            "telegram_id": item.telegram_id,
            "telegram_username": item.telegram_username,
            "email": item.email,
        },
        "remna_username": sub.remna.as_ref().map(|link| &link.username),
        "tariff_id": sub.tariff_id,
        "tariff_name": item.tariff_name,
        "kind": sub.kind,
        "status": item.state,
        "expire_at": sub.mirror.expire_at,
        "traffic_used_bytes": sub.mirror.traffic_used_bytes,
        "traffic_limit_bytes": sub.mirror.traffic_limit_bytes,
        "devices_count": sub.mirror.devices_count,
        "hwid_limit": sub.mirror.hwid_limit,
        "created_at": sub.created_at,
        "autorenew": {
            "enabled": sub.autorenew.enabled || item.renewal_provider.is_some(),
            "provider": item.renewal_provider,
            "cancelling": item.renewal_cancelling,
        },
    })
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsRead)?;
    let filter =
        SubscriptionFilter::from_query(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .map_err(|message| ApiError::bad_request("validation.filter", message))?;
    let order = match given(query.sort.as_deref()) {
        Some(raw) => SubscriptionOrder::parse(raw).ok_or_else(|| {
            ApiError::bad_request("validation.sort", "Неизвестный порядок списка")
        })?,
        None => SubscriptionOrder::default(),
    };
    let after = match given(query.after.as_deref()) {
        Some(raw) => Some(SubscriptionCursor::parse(raw).ok_or_else(|| {
            ApiError::bad_request(
                "validation.cursor",
                "Для следующей страницы нужен next из прошлого ответа",
            )
        })?),
        None => None,
    };
    let limit = PageRequest::new(query.limit, None).limit;
    let page = state
        .services
        .subscriptions()
        .list_all(&filter, order, after, limit)
        .await?;
    Ok(Json(serde_json::json!({
        "items": page.items.iter().map(row).collect::<Vec<_>>(),
        "next": page.next.map(|cursor| cursor.to_string()),
    })))
}

#[derive(Deserialize)]
struct BulkRequest {
    ids: Vec<i64>,
}

impl BulkRequest {
    fn ids(&self) -> Vec<SubscriptionId> {
        self.ids.iter().copied().map(SubscriptionId).collect()
    }
}

fn may_delete(admin: &CurrentAdmin) -> ApiResult<()> {
    admin.require(Permission::ClientsWrite)?;
    admin.require(Permission::ClientsDelete)
}

async fn preview(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<BulkRequest>,
) -> ApiResult<Json<SubscriptionDeletePreview>> {
    may_delete(&admin)?;
    Ok(Json(
        state
            .services
            .subscriptions()
            .delete_preview(&body.ids())
            .await?,
    ))
}

async fn bulk_delete(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<BulkRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    may_delete(&admin)?;
    let outcome = state
        .services
        .subscriptions()
        .delete_many(&body.ids(), admin.actor())
        .await?;
    let failed: Vec<serde_json::Value> = outcome
        .failed
        .into_iter()
        .map(|(id, err)| {
            let err = ApiError::from(err);
            serde_json::json!({ "id": id, "code": err.code, "message": err.message })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "deleted": outcome.deleted,
        "already": outcome.already,
        "failed": failed,
        "stopped": outcome.stopped.is_some(),
    })))
}
