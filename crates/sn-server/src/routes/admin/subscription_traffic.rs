use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::paging::PageRequest;
use sn_services::ServiceError;
use sn_store::{Db, TrafficClient, TrafficPeriod, TrafficQuery, TrafficSort};

const OFFSET_MAX: i64 = 1_000_000;

pub fn routes() -> Router<AppState> {
    Router::new().route("/traffic", get(list))
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    period: Option<String>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    after: Option<i64>,
    #[serde(default)]
    limit: Option<u32>,
}

fn given(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn row(item: &TrafficClient) -> serde_json::Value {
    serde_json::json!({
        "client": {
            "id": item.client_id,
            "name": item.name,
            "telegram_id": item.telegram_id,
            "telegram_username": item.telegram_username,
            "email": item.email,
        },
        "tariff_name": item.tariff_name,
        "subscriptions": item.subscriptions,
        "period_bytes": item.period_bytes,
        "total_bytes": item.total_bytes,
        "total_partial": item.total_partial,
        "used_bytes": item.used_bytes,
        "limit_bytes": item.limit_bytes,
        "read_at": item.read_at,
    })
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsRead)?;
    let now = state.services.now();
    let mut conn = state
        .services
        .store()
        .conn()
        .await
        .map_err(ServiceError::from)?;
    let known = conn
        .subscription_traffic()
        .state()
        .await
        .map_err(ServiceError::from)?;
    let period = match given(query.period.as_deref()) {
        Some(raw) => TrafficPeriod::parse(raw)
            .ok_or_else(|| ApiError::bad_request("validation.period", "Неизвестный период"))?,
        None if known
            .since
            .is_some_and(|at| now - at >= chrono::Duration::days(1)) =>
        {
            TrafficPeriod::Month
        }
        None => TrafficPeriod::All,
    };
    let (sort, ascending) = match given(query.sort.as_deref()) {
        Some(raw) => {
            let name = raw.strip_prefix('-');
            let sort = TrafficSort::parse(name.unwrap_or(raw)).ok_or_else(|| {
                ApiError::bad_request("validation.sort", "Неизвестный порядок списка")
            })?;
            (sort, name.is_none())
        }
        None => (TrafficSort::Period, false),
    };
    let offset = query.after.unwrap_or(0).clamp(0, OFFSET_MAX);
    let limit = i64::from(PageRequest::new(query.limit, None).limit);
    let page = conn
        .subscription_traffic()
        .page(
            &TrafficQuery {
                period,
                sort,
                ascending,
                search: given(query.q.as_deref()).map(str::to_string),
                offset,
                limit,
            },
            now,
        )
        .await
        .map_err(ServiceError::from)?;
    let shown = offset + i64::try_from(page.items.len()).unwrap_or(0);
    Ok(Json(serde_json::json!({
        "period": period.as_str(),
        "items": page.items.iter().map(row).collect::<Vec<_>>(),
        "clients": page.clients,
        "bytes": page.bytes,
        "top_bytes": page.top_bytes,
        "since": known.since,
        "fresh_at": known.fresh_at,
        "live": known.live,
        "waiting": known.waiting,
        "next": (shown < page.clients && !page.items.is_empty()).then_some(shown),
    })))
}
