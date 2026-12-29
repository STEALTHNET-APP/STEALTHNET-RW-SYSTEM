use super::Paging;
use crate::error::ApiResult;
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::ids::ClientId;
use sn_domain::paging::Page;
use sn_services::referral_links::{
    BalanceAdjust, BalanceAdjusted, Bonus, Candidate, FromMain, FromMainDone, Invited,
    ReferralLinks, ReferralSection, ReferrerChange, SectionSees,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients/{id}/referrals", get(section))
        .route("/clients/{id}/referrals/invited", get(invited))
        .route("/clients/{id}/referrals/links", get(links))
        .route("/clients/{id}/referrals/balance", post(adjust_balance))
        .route("/clients/{id}/referrals/from-main", post(from_main))
        .route("/clients/{id}/referrals/invited/{invitee}", delete(unlink))
        .route(
            "/clients/{id}/referrals/invited/{invitee}/bonuses",
            get(bonuses),
        )
        .route(
            "/clients/{id}/referrer",
            put(set_referrer).delete(remove_referrer),
        )
        .route("/clients/{id}/referrer/candidates", get(candidates))
}

#[derive(Deserialize)]
struct SectionQuery {
    #[serde(default)]
    limit: Option<u32>,
}

async fn section(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiQuery(query): ApiQuery<SectionQuery>,
) -> ApiResult<Json<ReferralSection>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .section(
                ClientId(id),
                SectionSees {
                    money: super::clients::sees_card_finances(&admin),
                    wallet: admin.can(Permission::Balance),
                },
                query.limit,
            )
            .await?,
    ))
}

async fn adjust_balance(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<BalanceAdjust>,
) -> ApiResult<Json<BalanceAdjusted>> {
    admin.require(Permission::Balance)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .adjust_balance(ClientId(id), &body, admin.0.admin_id)
            .await?,
    ))
}

async fn from_main(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<FromMain>,
) -> ApiResult<Json<FromMainDone>> {
    admin.require(Permission::Balance)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .transfer_from_main(ClientId(id), &body, admin.0.admin_id)
            .await?,
    ))
}

async fn links(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<ReferralLinks>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state.services.referral_links().links(ClientId(id)).await?,
    ))
}

async fn invited(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiQuery(paging): ApiQuery<Paging>,
) -> ApiResult<Json<Page<Invited>>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .invited(
                ClientId(id),
                paging.request(),
                super::clients::sees_card_finances(&admin),
            )
            .await?,
    ))
}

async fn bonuses(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, invitee)): Path<(i64, i64)>,
    ApiQuery(paging): ApiQuery<Paging>,
) -> ApiResult<Json<Page<Bonus>>> {
    admin.require(Permission::ClientsRead)?;
    if !super::clients::sees_card_finances(&admin) {
        admin.require(Permission::ClientsFinance)?;
    }
    Ok(Json(
        state
            .services
            .referral_links()
            .bonuses(ClientId(id), ClientId(invitee), paging.request())
            .await?,
    ))
}

#[derive(Deserialize)]
struct CandidatesQuery {
    #[serde(default)]
    q: Option<String>,
}

async fn candidates(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiQuery(query): ApiQuery<CandidatesQuery>,
) -> ApiResult<Json<Vec<Candidate>>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .candidates(ClientId(id), query.q.as_deref().unwrap_or(""))
            .await?,
    ))
}

#[derive(Deserialize)]
struct ReferrerRequest {
    referrer_id: i64,
}

async fn set_referrer(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<ReferrerRequest>,
) -> ApiResult<Json<ReferrerChange>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .set_referrer(ClientId(id), ClientId(body.referrer_id), admin.actor())
            .await?,
    ))
}

async fn remove_referrer(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<ReferrerChange>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .remove_referrer(ClientId(id), None, admin.actor())
            .await?,
    ))
}

async fn unlink(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, invitee)): Path<(i64, i64)>,
) -> ApiResult<Json<ReferrerChange>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .referral_links()
            .remove_referrer(ClientId(invitee), Some(ClientId(id)), admin.actor())
            .await?,
    ))
}
