use super::{
    Activation, ListFilter, NewPromo, PromoCode, PromoError, PromoListItem, PromoRejection,
    PromoScope, Purpose,
};
use crate::catalog::installation_currency;
use crate::catalog::web::{Admin, ClientAddr, Customer, WebError};
use crate::context::ModuleContext;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::{SubscriptionId, TariffId};
use sn_domain::module::ModuleId;
use sn_domain::paging::{Page, PageRequest};

impl From<PromoError> for WebError {
    fn from(err: PromoError) -> Self {
        match err {
            PromoError::Rejected(PromoRejection::TooManyAttempts) => WebError::new(
                StatusCode::TOO_MANY_REQUESTS,
                PromoRejection::TooManyAttempts.code(),
                PromoRejection::TooManyAttempts.message(),
            ),
            PromoError::Rejected(rejection) => {
                WebError::rejected(rejection.code(), rejection.message())
            }
            PromoError::Grant(refusal) => WebError::rejected(refusal.code, refusal.message),
            PromoError::Module(err) => err.into(),
        }
    }
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/codes", get(list).post(create))
        .route("/codes/{id}/disable", post(disable))
        .route("/codes/{id}/enable", post(enable))
        .with_state(ctx)
}

pub fn client(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/check", post(check))
        .route("/activate", post(activate))
        .route("/mine", get(mine))
        .with_state(ctx)
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn list(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<PromoListItem>>, WebError> {
    admin.require(Permission::Promo)?;
    let filter = ListFilter::parse(query.status.as_deref()).ok_or_else(|| {
        WebError::rejected(
            "validation.invalid_value",
            "фильтр: active, disabled, all или auto",
        )
    })?;
    Ok(Json(
        super::list(&ctx, filter, PageRequest::new(query.limit, query.after)).await?,
    ))
}

async fn create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<NewPromo>,
) -> Result<Json<PromoCode>, WebError> {
    admin.require(Permission::Promo)?;
    Ok(Json(
        super::create(&ctx, &body, Some(admin.0.admin_id)).await?,
    ))
}

async fn disable(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<PromoCode>, WebError> {
    admin.require(Permission::Promo)?;
    Ok(Json(super::set_active(&ctx, id, false).await?))
}

async fn enable(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<PromoCode>, WebError> {
    admin.require(Permission::Promo)?;
    Ok(Json(super::set_active(&ctx, id, true).await?))
}

#[derive(Deserialize)]
struct CheckRequest {
    code: String,
    #[serde(default)]
    tariff_id: Option<TariffId>,
    #[serde(default)]
    gifts: bool,
}

#[derive(Serialize)]
struct CheckResponse {
    code: String,
    label: String,
    discount: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    first_subscription: bool,
    #[serde(skip_serializing_if = "PromoScope::is_own")]
    scope: PromoScope,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    others_only: bool,
    #[serde(flatten)]
    promo: super::PromoKind,
}

impl From<PromoCode> for CheckResponse {
    fn from(promo: PromoCode) -> Self {
        CheckResponse {
            label: promo.label(),
            discount: promo.is_discount(),
            first_subscription: promo.first_tariff_id.is_some(),
            scope: promo.scope,
            others_only: promo.others_only,
            code: promo.code,
            promo: promo.kind,
        }
    }
}

async fn check(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    address: ClientAddr,
    Json(body): Json<CheckRequest>,
) -> Result<Json<CheckResponse>, WebError> {
    if super::normalize_code(&body.code).is_none() {
        return Err(PromoError::Rejected(PromoRejection::NotFound).into());
    }
    let currency = {
        let mut conn = ctx.store.conn().await?;
        installation_currency(&mut conn).await?
    };
    let gifts = body.gifts && ctx.core.module_enabled(ModuleId::Gifts);
    let purpose = match (gifts, body.tariff_id) {
        (true, Some(tariff)) => Purpose::Gift { tariff, currency },
        (true, None) => Purpose::Enter { currency },
        (false, tariff) => Purpose::Check { tariff, currency },
    };
    let promo =
        super::check_from(&ctx, customer.0.client_id, address.0, &body.code, purpose).await?;
    Ok(Json(promo.into()))
}

#[derive(Deserialize)]
struct MineQuery {
    #[serde(default)]
    tariff_id: Option<TariffId>,
}

#[derive(Serialize)]
struct MineResponse {
    found: Option<CheckResponse>,
}

async fn mine(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Query(query): Query<MineQuery>,
) -> Result<Json<MineResponse>, WebError> {
    let found = super::mine(&ctx, customer.0.client_id, query.tariff_id).await?;
    Ok(Json(MineResponse {
        found: found.map(CheckResponse::from),
    }))
}

#[derive(Deserialize)]
struct ActivateRequest {
    code: String,
    #[serde(default)]
    subscription_id: Option<SubscriptionId>,
}

async fn activate(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    address: ClientAddr,
    Json(body): Json<ActivateRequest>,
) -> Result<Json<Activation>, WebError> {
    customer.require_full()?;
    let client_id = customer.0.client_id;
    let done = match body.subscription_id {
        Some(id) => super::activate_from(&ctx, client_id, address.0, &body.code, id).await?,
        None => super::activate_first_from(&ctx, client_id, address.0, &body.code).await?,
    };
    Ok(Json(done))
}
