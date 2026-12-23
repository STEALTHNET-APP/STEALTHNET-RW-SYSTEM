use super::friend_discount::{self, Applied, FriendView, TermsChange};
use super::invited;
use super::rewards::{self, AdminReward, Reward, RewardCounts, RewardFilter};
use super::store::{self, AdminWithdrawal, Referrer, Totals, Withdrawal, WithdrawalFilter};
use super::terms::{self, Model, Terms, TermsDraft};
use super::{
    Decision, LEVELS, PayoutOption, ReferralError, ReferralOverview, ReferralRejection,
    TransferDone, TransferRequest, WithdrawalRequest,
};
use crate::catalog::web::{Admin, Customer, WebError};
use crate::catalog::{antibot, db_now, installation_currency, module_config};
use crate::context::ModuleContext;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::bot_content::{
    Content, ContentConfig, REFERRAL_CREDIT, REFERRAL_JOINED, REFERRAL_LEVEL1, REFERRAL_LEVEL2,
    entry, markup_plain,
};
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, TariffId};
use sn_domain::ledger::Wallet;
use sn_domain::module::ModuleId;
use sn_domain::money::Money;
use sn_domain::paging::{Page, PageRequest};
use sn_domain::settings::keys;
use sn_store::{Db, StoreError};
use std::collections::BTreeSet;

const REWARD_TEXT: &str = "notify.referral_reward";
const REWARD_WAITING_TEXT: &str = "notify.referral_reward_waiting";

impl From<ReferralError> for WebError {
    fn from(err: ReferralError) -> Self {
        match err {
            ReferralError::Rejected(rejection @ ReferralRejection::Blocked) => {
                WebError::new(StatusCode::FORBIDDEN, rejection.code(), rejection.message())
            }
            ReferralError::Rejected(rejection) => {
                WebError::rejected(rejection.code(), rejection.message())
            }
            ReferralError::Module(err) => err.into(),
        }
    }
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/summary", get(summary))
        .route("/referrers", get(referrers))
        .route("/withdrawals", get(withdrawals))
        .route("/withdrawals/{id}/decision", post(decide))
        .route("/clients/{client_id}", get(client_stats))
        .route("/clients/{client_id}/percent", put(set_percent))
        .route("/clients/{client_id}/terms", put(set_terms))
        .route("/model", get(model).put(save_model))
        .route("/notices", get(notices))
        .route("/rewards", get(list_rewards))
        .route("/rewards/{id}/retry", post(retry_reward))
        .merge(invited::admin())
        .with_state(ctx)
}

pub fn client(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/me", get(me))
        .route("/withdrawals", post(request_withdrawal))
        .route("/withdrawals/{id}/cancel", post(cancel))
        .route("/transfers", post(transfer))
        .merge(invited::client())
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

#[derive(Serialize)]
struct Summary {
    levels: [u8; LEVELS],
    withdraw_min: Option<Money>,
    withdrawals_enabled: bool,
    payout_methods: Vec<PayoutOption>,
    #[serde(flatten)]
    totals: Totals,
    model: Model,
    rewards: RewardCounts,
}

async fn summary(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Summary>, WebError> {
    admin.require(Permission::Money)?;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let settings = super::settings(&mut conn, currency).await?;
    let payout_methods = settings.payout_options();
    Ok(Json(Summary {
        levels: settings.levels,
        withdraw_min: settings.withdraw_min,
        withdrawals_enabled: settings.withdrawals && !payout_methods.is_empty(),
        payout_methods,
        totals: store::totals(&mut conn, currency).await?,
        model: terms::current(&mut conn).await?.model,
        rewards: rewards::counts(&mut conn, None).await?,
    }))
}

#[derive(Serialize)]
struct TariffOption {
    id: TariffId,
    name: String,
    on_sale: bool,
    days: Vec<u32>,
    ready: bool,
}

#[derive(Serialize)]
struct ModelView {
    #[serde(flatten)]
    terms: Terms,
    tariff_missing: bool,
    several: bool,
    levels: [u8; LEVELS],
    antibot: bool,
    tariffs: Vec<TariffOption>,
}

async fn model_view(ctx: &ModuleContext, db: &mut impl Db) -> Result<ModelView, WebError> {
    let mut terms = terms::current(db).await?;
    terms.since = terms::enabled_at(db).await?;
    let tariffs: Vec<TariffOption> = db
        .tariffs()
        .list(true)
        .await?
        .into_iter()
        .map(|tariff| {
            let days: BTreeSet<u32> = tariff
                .periods
                .iter()
                .filter(|p| p.active)
                .map(|p| p.days)
                .collect();
            TariffOption {
                id: tariff.id,
                ready: !tariff.squads.is_empty() && !tariff.periods.is_empty(),
                name: tariff.name,
                on_sale: tariff.on_sale,
                days: days.into_iter().collect(),
            }
        })
        .collect();
    let currency = installation_currency(db).await?;
    let levels = super::settings(db, currency).await?.levels;
    let antibot = antibot::active(db).await?.is_some();
    let found = terms::refresh_name(db, &mut terms.gift).await?;
    Ok(ModelView {
        terms,
        tariff_missing: !found,
        levels,
        antibot,
        several: ctx.core.core_settings().multi_subscriptions,
        tariffs,
    })
}

async fn model(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<ModelView>, WebError> {
    admin.require(Permission::Money)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(model_view(&ctx, &mut conn).await?))
}

async fn save_model(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(draft): Json<TermsDraft>,
) -> Result<Json<ModelView>, WebError> {
    admin.require(Permission::Money)?;
    let mut tx = ctx.store.begin().await?;
    terms::save(&mut tx, &draft, Some(admin.0.admin_id)).await?;
    let view = model_view(&ctx, &mut tx).await?;
    tx.commit().await?;
    Ok(Json(view))
}

#[derive(Serialize)]
struct Notice {
    key: &'static str,
    title: &'static str,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_en: Option<String>,
    own: bool,
}

#[derive(Serialize)]
struct Notices {
    joined_on: bool,
    joined: Notice,
    levels: Vec<Notice>,
    common: Notice,
}

async fn contents(
    ctx: &ModuleContext,
    db: &mut impl Db,
) -> Result<(Content, Option<Content>), StoreError> {
    let config: ContentConfig = db
        .settings()
        .get(keys::BOT_CONTENT)
        .await?
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let russian = Content::new(config);
    let english = ctx
        .core
        .core_settings()
        .languages
        .english
        .then(|| russian.clone().in_locale(Locale::En));
    Ok((russian, english))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Reveal {
    pub(super) title: &'static str,
    pub(super) on: bool,
}

pub(super) async fn reveals(
    ctx: &ModuleContext,
    db: &mut impl Db,
) -> Result<Vec<Reveal>, StoreError> {
    let (russian, english) = contents(ctx, db).await?;
    let joined_on = super::joined_notice(&module_config(db, ModuleId::Referral).await?);
    let named = |key: &str| {
        [Some(&russian), english.as_ref()]
            .into_iter()
            .flatten()
            .any(|content| content.template(key).contains("{referral}"))
    };
    Ok([
        REFERRAL_JOINED,
        REFERRAL_LEVEL1,
        REFERRAL_LEVEL2,
        REFERRAL_CREDIT,
        REWARD_TEXT,
        REWARD_WAITING_TEXT,
    ]
    .into_iter()
    .filter(|key| named(key))
    .map(|key| Reveal {
        title: entry(key).map(|e| e.label).unwrap_or_default(),
        on: key != REFERRAL_JOINED || joined_on,
    })
    .collect())
}

async fn notices(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Notices>, WebError> {
    admin.require(Permission::Money)?;
    let mut conn = ctx.store.conn().await?;
    let (russian, english) = contents(&ctx, &mut conn).await?;
    let joined_on = super::joined_notice(&module_config(&mut conn, ModuleId::Referral).await?);
    let notice = |key: &'static str| Notice {
        key,
        title: entry(key).map(|e| e.label).unwrap_or_default(),
        text: markup_plain(russian.template(key)),
        text_en: english.as_ref().map(|en| markup_plain(en.template(key))),
        own: russian.has_own_text(key) || english.as_ref().is_some_and(|en| en.has_own_text(key)),
    };
    Ok(Json(Notices {
        joined_on,
        joined: notice(REFERRAL_JOINED),
        levels: vec![notice(REFERRAL_LEVEL1), notice(REFERRAL_LEVEL2)],
        common: notice(REFERRAL_CREDIT),
    }))
}

#[derive(Deserialize)]
struct RewardsQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    client_id: Option<ClientId>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn list_rewards(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<RewardsQuery>,
) -> Result<Json<Page<AdminReward>>, WebError> {
    admin.require(Permission::Money)?;
    let filter = RewardFilter::parse(query.status.as_deref()).ok_or_else(|| {
        WebError::rejected(
            "validation.invalid_value",
            "фильтр: waiting, issuing, issued, canceled, failed или all",
        )
    })?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(
        rewards::list(
            &mut conn,
            filter,
            query.client_id,
            PageRequest::new(query.limit, query.after),
        )
        .await?,
    ))
}

async fn retry_reward(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Reward>, WebError> {
    admin.require(Permission::Money)?;
    Ok(Json(
        rewards::retry(&ctx, id, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn referrers(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<Referrer>>, WebError> {
    admin.require(Permission::Money)?;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let by_gifts = terms::current(&mut conn).await?.model == Model::Gift;
    Ok(Json(
        store::referrers(
            &mut conn,
            currency,
            by_gifts,
            ctx.core.core_settings().remna_offset(),
            PageRequest::new(query.limit, query.after),
        )
        .await?,
    ))
}

async fn withdrawals(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<AdminWithdrawal>>, WebError> {
    admin.require(Permission::Withdrawals)?;
    let filter = WithdrawalFilter::parse(query.status.as_deref()).ok_or_else(|| {
        WebError::rejected(
            "validation.invalid_value",
            "фильтр: pending, decided, paid, rejected, canceled или all",
        )
    })?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(
        store::list_withdrawals(
            &mut conn,
            filter,
            PageRequest::new(query.limit, query.after),
        )
        .await?,
    ))
}

async fn decide(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(decision): Json<Decision>,
) -> Result<Json<Withdrawal>, WebError> {
    admin.require(Permission::Withdrawals)?;
    Ok(Json(
        super::decide(&ctx, id, &decision, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(Serialize)]
struct ClientStats {
    code: Option<String>,
    personal_percent: Option<u8>,
    general_percent: Option<u8>,
    friend: Option<FriendView>,
    offset_minutes: i32,
    now: DateTime<Utc>,
    referrer_id: Option<ClientId>,
    invited: u32,
    earned: Money,
    transferred: Money,
    balance: Money,
}

async fn client_stats(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client_id): Path<ClientId>,
) -> Result<Json<ClientStats>, WebError> {
    admin.require(Permission::Money)?;
    let mut conn = ctx.store.conn().await?;
    conn.clients().get(client_id).await?;
    let currency = installation_currency(&mut conn).await?;
    let now = db_now(&mut conn).await?;
    let offset = ctx.core.core_settings().remna_offset();
    Ok(Json(ClientStats {
        code: store::code_of(&mut conn, client_id).await?,
        personal_percent: store::personal_percent(&mut conn, client_id).await?,
        general_percent: super::percent_of(&mut conn, client_id)
            .await?
            .map(|percent| percent.general),
        friend: friend_discount::friend_discount(&mut conn, client_id)
            .await?
            .map(|terms| terms.view(offset, now)),
        offset_minutes: offset.local_minus_utc() / 60,
        now,
        referrer_id: store::referrer_of(&mut conn, client_id).await?,
        invited: store::invited_count(&mut conn, client_id).await?,
        earned: store::earned(&mut conn, client_id, currency).await?,
        transferred: store::transferred(&mut conn, client_id, currency).await?,
        balance: conn
            .ledger()
            .balance(client_id, Wallet::Referral, currency)
            .await?,
    }))
}

#[derive(Deserialize)]
struct PercentBody {
    percent: Option<u8>,
}

#[derive(Serialize)]
struct PercentSaved {
    personal_percent: Option<u8>,
    referrer: Option<Referrer>,
}

async fn set_percent(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client_id): Path<ClientId>,
    Json(body): Json<PercentBody>,
) -> Result<Json<PercentSaved>, WebError> {
    admin.require(Permission::Money)?;
    if body.percent.is_some_and(|p| p > 100) {
        return Err(WebError::rejected(
            "validation.invalid_value",
            "процент от 0 до 100",
        ));
    }
    let referrer = super::set_percent(&ctx, client_id, body.percent, admin.0.admin_id).await?;
    Ok(Json(PercentSaved {
        personal_percent: body.percent,
        referrer,
    }))
}

#[derive(Serialize)]
struct TermsSaved {
    referrer: Option<Referrer>,
    applied: Applied,
}

async fn set_terms(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client_id): Path<ClientId>,
    Json(body): Json<TermsChange>,
) -> Result<Json<TermsSaved>, WebError> {
    admin.require(Permission::Money)?;
    if body
        .percent
        .and_then(|choice| choice.personal)
        .is_some_and(|p| p > 100)
    {
        return Err(WebError::rejected(
            "validation.invalid_value",
            "процент от 0 до 100",
        ));
    }
    let (referrer, applied) =
        friend_discount::set_terms(&ctx, client_id, &body, admin.0.admin_id).await?;
    Ok(Json(TermsSaved { referrer, applied }))
}

async fn me(
    State(ctx): State<ModuleContext>,
    customer: Customer,
) -> Result<Json<ReferralOverview>, WebError> {
    Ok(Json(super::overview(&ctx, customer.0.client_id).await?))
}

async fn request_withdrawal(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<WithdrawalRequest>,
) -> Result<Json<Withdrawal>, WebError> {
    customer.require_full()?;
    Ok(Json(
        super::request_withdrawal(&ctx, customer.0.client_id, &body).await?,
    ))
}

async fn cancel(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Path(id): Path<i64>,
) -> Result<Json<Withdrawal>, WebError> {
    customer.require_full()?;
    Ok(Json(
        super::cancel_withdrawal(&ctx, customer.0.client_id, id).await?,
    ))
}

async fn transfer(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<TransferRequest>,
) -> Result<Json<TransferDone>, WebError> {
    customer.require_full()?;
    Ok(Json(
        super::transfer_to_balance(&ctx, customer.0.client_id, &body).await?,
    ))
}
