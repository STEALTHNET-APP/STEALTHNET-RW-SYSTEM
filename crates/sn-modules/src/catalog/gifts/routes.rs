use super::{
    AdminGift, CancelOrder, Counts, GiftCanceled, GiftError, GiftLinks, GiftOffer, GiftStatus,
    ListFilter, MyGift, RedeemPreview, Redeemed, SettingsUpdate, SettingsView,
};
use crate::catalog::installation_currency;
use crate::catalog::promo::gifts_accept_codes;
use crate::catalog::web::{Admin, Customer, WebError, drop_fields, json_value};
use crate::context::{GrantTarget, ModuleContext};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::{ClientId, PeriodId, SubscriptionId, TariffId};
use sn_domain::landing::Term;
use sn_domain::module::ModuleId;
use sn_domain::money::Amount;
use sn_domain::paging::{Page, PageRequest};
use uuid::Uuid;

impl From<GiftError> for WebError {
    fn from(err: GiftError) -> Self {
        match err {
            GiftError::Rejected(rejection) => {
                WebError::rejected(rejection.code(), rejection.message())
            }
            GiftError::Module(err) => err.into(),
        }
    }
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/gifts", get(list))
        .route("/gifts/{id}/cancel", post(admin_cancel))
        .route("/summary", get(summary))
        .route("/settings", get(settings).put(save_settings))
        .with_state(ctx)
}

pub fn client(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/offers", get(offers))
        .route("/mine", get(mine))
        .route("/preview", post(preview))
        .route("/redeem", post(redeem))
        .route("/cancel", post(cancel))
        .with_state(ctx)
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn list(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Gifts)?;
    let filter = ListFilter::parse(query.status.as_deref()).ok_or_else(|| {
        WebError::rejected(
            "validation.invalid_value",
            "фильтр: all, active, redeemed, expired или canceled",
        )
    })?;
    let page: Page<AdminGift> = super::admin_list(
        &ctx,
        filter,
        query.q.as_deref(),
        PageRequest::new(query.limit, query.after),
    )
    .await?;
    let mut value = json_value(&page)?;
    if !admin.sees_money() {
        drop_fields(value.get_mut("items"), &["paid"]);
    }
    if admin.require(Permission::Refunds).is_err() {
        drop_fields(value.get_mut("items"), &["cancel"]);
    }
    Ok(Json(value))
}

async fn admin_cancel(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<CancelOrder>,
) -> Result<Json<GiftCanceled>, WebError> {
    admin.require(Permission::Gifts)?;
    admin.require(Permission::Refunds)?;
    let admin_id = admin.0.admin_id;
    Ok(Json(
        finished(async move { super::cancel_by_admin(&ctx, admin_id, id, &body).await }).await?,
    ))
}

async fn summary(State(ctx): State<ModuleContext>, admin: Admin) -> Result<Json<Counts>, WebError> {
    admin.require(Permission::Gifts)?;
    Ok(Json(super::counts(&ctx).await?))
}

async fn settings(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<SettingsView>, WebError> {
    admin.require(Permission::Gifts)?;
    Ok(Json(super::settings_view(&ctx).await?))
}

async fn save_settings(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<SettingsUpdate>,
) -> Result<Json<SettingsView>, WebError> {
    admin.require(Permission::Gifts)?;
    Ok(Json(
        super::save_settings(&ctx, &body, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(Serialize)]
struct OffersView {
    offers: Vec<GiftOffer>,
    code_days: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    separate_redeem: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    promo: bool,
    featured: Option<Term>,
}

async fn offers(
    State(ctx): State<ModuleContext>,
    _customer: Customer,
) -> Result<Json<OffersView>, WebError> {
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let settings = super::settings(&mut conn).await?;
    let core = ctx.core.core_settings();
    Ok(Json(OffersView {
        offers: super::offers(&mut conn, currency, ctx.core.now(), core.remna_offset()).await?,
        code_days: settings.code_days,
        separate_redeem: settings.separate_redeem,
        promo: ctx.core.module_enabled(ModuleId::Promo)
            && gifts_accept_codes(&mut conn, ctx.core.now()).await?,
        featured: core.landing.featured(),
    }))
}

#[derive(Serialize)]
struct OwnGift {
    id: i64,
    public_id: Uuid,
    code: String,
    giver_id: ClientId,
    tariff_id: TariffId,
    period_id: PeriodId,
    days: u32,
    tariff_name: String,
    status: GiftStatus,
    expires_at: Option<DateTime<Utc>>,
    redeemed_at: Option<DateTime<Utc>>,
    canceled_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    term: String,
    links: GiftLinks,
    #[serde(skip_serializing_if = "Option::is_none")]
    refund: Option<Amount>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    withdrawn: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    others_only: bool,
}

impl From<MyGift> for OwnGift {
    fn from(mine: MyGift) -> Self {
        let MyGift {
            gift,
            term,
            links,
            refund,
        } = mine;
        Self {
            id: gift.id,
            public_id: gift.public_id,
            code: gift.code,
            giver_id: gift.giver_id,
            tariff_id: gift.tariff_id,
            period_id: gift.period_id,
            days: gift.days,
            tariff_name: gift.tariff_name,
            status: gift.status,
            expires_at: gift.expires_at,
            redeemed_at: gift.redeemed_at,
            canceled_at: gift.canceled_at,
            created_at: gift.created_at,
            term,
            links,
            refund,
            others_only: gift.others_only,
            withdrawn: gift.status == GiftStatus::Canceled && !gift.returned,
        }
    }
}

async fn mine(
    State(ctx): State<ModuleContext>,
    customer: Customer,
) -> Result<Json<Vec<OwnGift>>, WebError> {
    let gifts = super::mine(&ctx, customer.0.client_id).await?;
    Ok(Json(gifts.into_iter().map(OwnGift::from).collect()))
}

#[derive(Deserialize)]
struct CodeRequest {
    code: String,
    #[serde(default)]
    subscription_id: Option<SubscriptionId>,
    #[serde(default)]
    new: bool,
}

impl CodeRequest {
    fn target(&self) -> GrantTarget {
        match (self.subscription_id, self.new) {
            (Some(id), _) => GrantTarget::Subscription(id),
            (None, true) => GrantTarget::New,
            (None, false) => GrantTarget::Auto,
        }
    }
}

async fn preview(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<CodeRequest>,
) -> Result<Json<RedeemPreview>, WebError> {
    Ok(Json(
        super::preview(&ctx, customer.0.client_id, &body.code, body.target()).await?,
    ))
}

async fn redeem(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<CodeRequest>,
) -> Result<Json<Redeemed>, WebError> {
    customer.require_full()?;
    let ctx_for_task = ctx.clone();
    let client_id = customer.0.client_id;
    let target = body.target();
    let code = body.code;
    let result =
        tokio::spawn(async move { super::redeem(&ctx_for_task, client_id, &code, target).await })
            .await
            .map_err(|_| {
                WebError::from(crate::error::ModuleError::Core(
                    "активация прервалась".into(),
                ))
            })?;
    Ok(Json(result?))
}

async fn finished<T: Send + 'static>(
    work: impl Future<Output = Result<T, GiftError>> + Send + 'static,
) -> Result<T, WebError> {
    let result = tokio::spawn(work)
        .await
        .map_err(|_| WebError::from(crate::error::ModuleError::Core("отмена прервалась".into())))?;
    Ok(result?)
}

#[derive(Deserialize)]
struct CancelRequest {
    code: String,
    amount: Amount,
}

async fn cancel(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<CancelRequest>,
) -> Result<Json<GiftCanceled>, WebError> {
    customer.require_full()?;
    let client_id = customer.0.client_id;
    Ok(Json(
        finished(async move { super::cancel_own(&ctx, client_id, &body.code, body.amount).await })
            .await?,
    ))
}
