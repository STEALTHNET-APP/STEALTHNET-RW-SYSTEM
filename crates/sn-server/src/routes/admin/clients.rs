use super::{Paging, json};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, ApiQuery, CurrentAdmin};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::{Permission, same_source};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::money::Money;
use sn_domain::subscription::{admin_status, online_now};
use sn_services::client_export::{ExportFormat, ExportRequest, ExportSees};
use sn_services::clients::HistoryPage;
use sn_services::email_admin::{EMAIL_TAKEN, EmailRemoved, EmailSet};
use sn_services::guest_buy::GuestCard;
use sn_services::login_admin::{LoginOwner, TELEGRAM_TAKEN, TelegramRemoved, TelegramSet};
use sn_services::subscriptions::AutoRenewChange;
use sn_store::{ClientConditions, ClientFilter, ClientListItem, ClientSort, ClientSortKey};

pub(super) fn sees_card_finances(admin: &CurrentAdmin) -> bool {
    admin.can(Permission::Money) || admin.can(Permission::ClientsFinance)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients", get(list))
        .route("/clients/segments", get(segments))
        .route("/clients/filter-options", get(filter_options))
        .route("/clients/grant-options", get(grant_options))
        .route("/clients/bulk-delete", post(bulk_delete))
        .route("/clients/bulk-delete/preview", post(bulk_delete_preview))
        .route("/clients/export", get(export))
        .route("/clients/{id}", get(card))
        .route("/clients/{id}/history", get(history))
        .route("/clients/{id}/gifts", get(gift_history))
        .route("/clients/{id}/module-cards", get(module_cards))
        .route("/clients/{id}/note", put(note))
        .route("/clients/{id}/guest", get(guest).put(guest_email))
        .route("/clients/{id}/guest/letter", post(guest_letter))
        .route("/clients/{id}/balance", post(balance))
        .route("/clients/{id}/message", post(message))
        .route("/clients/{id}/grant", post(grant))
        .route("/clients/{id}/delete", post(delete_client))
        .route("/clients/{id}/block", post(block))
        .route("/clients/{id}/unblock", post(unblock))
        .route("/clients/{id}/totp/reset", post(reset_two_factor))
        .route("/clients/{id}/password", post(issue_password))
        .route("/clients/{id}/email", put(set_email).delete(remove_email))
        .route(
            "/clients/{id}/telegram",
            put(set_telegram).delete(remove_telegram),
        )
        .route("/subscriptions/{id}", get(subscription))
        .route("/subscriptions/{id}/connection-keys", get(connection_keys))
        .route("/subscriptions/{id}/autorenew", put(subscription_autorenew))
        .route(
            "/subscriptions/{id}/actions/{action}",
            post(subscription_action),
        )
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    after_key: Option<String>,
}

#[derive(Clone, Copy)]
struct Sees {
    balance: bool,
    money: bool,
}

impl Sees {
    fn of(admin: &CurrentAdmin) -> Self {
        Self {
            balance: admin.0.sees_client_balance(),
            money: admin.can(Permission::Money),
        }
    }
}

pub(super) fn client_filter(
    admin: &CurrentAdmin,
    pairs: &[(String, String)],
    query: Option<&str>,
) -> ApiResult<ClientFilter> {
    let conditions = ClientConditions::from_query(pairs.iter().map(|(k, v)| (k, v)))
        .map_err(|message| ApiError::bad_request("validation.filter", message))?;
    if conditions.uses_money() && !admin.can(Permission::Money) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "auth.forbidden",
            "Условия про оплаты и баланс доступны с правом «Деньги»",
        ));
    }
    if let (Some(sources), Some(asked)) = (&admin.0.utm_sources, &conditions.utm)
        && !sources.iter().any(|own| same_source(own, asked))
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "auth.forbidden",
            "Эта метка не из ваших источников",
        ));
    }
    if admin.0.own_sources_only()
        && conditions
            .path
            .as_ref()
            .is_some_and(|path| path.scope.source.is_some())
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "auth.forbidden",
            "Отбор по источнику из «Аналитики» вам не открыт",
        ));
    }
    Ok(ClientFilter {
        conditions,
        query: query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| q.chars().take(200).collect()),
    })
}

pub(super) fn client_sort(admin: &CurrentAdmin, raw: Option<&str>) -> ApiResult<ClientSort> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(ClientSort::default());
    };
    let sort = ClientSort::parse(raw)
        .ok_or_else(|| ApiError::bad_request("validation.sort", "Неизвестный порядок списка"))?;
    let forbidden = match sort.key {
        ClientSortKey::Balance if !admin.0.sees_client_balance() => {
            Some("Порядок по балансу доступен с правом «Деньги» или «Поддержка»")
        }
        ClientSortKey::Paid if !admin.can(Permission::Money) => {
            Some("Порядок по оплатам доступен с правом «Деньги»")
        }
        _ => None,
    };
    match forbidden {
        Some(message) => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "auth.forbidden",
            message,
        )),
        None => Ok(sort),
    }
}

fn sort_cursor(sort: ClientSort, after: Option<i64>, raw: Option<&str>) -> ApiResult<Option<i64>> {
    if !sort.keyed() || after.is_none() {
        return Ok(None);
    }
    raw.map(str::trim)
        .and_then(|value| value.parse::<i64>().ok())
        .map(Some)
        .ok_or_else(|| {
            ApiError::bad_request(
                "validation.cursor",
                "Для следующей страницы нужен after_key из прошлого ответа",
            )
        })
}

fn list_item(
    item: &ClientListItem,
    state: &AppState,
    sees: Sees,
    tariffs: &std::collections::HashMap<sn_domain::ids::TariffId, String>,
) -> serde_json::Value {
    let currency = state.services.settings().currency;
    let tariff_name = item
        .subscription
        .as_ref()
        .and_then(|s| s.tariff_id)
        .and_then(|id| tariffs.get(&id).cloned());
    serde_json::json!({
        "tariff_name": tariff_name,
        "client": item.client,
        "name": item.name,
        "telegram_id": item.telegram_id,
        "telegram_username": item.telegram_username,
        "email": item.email,
        "status": admin_status(item.subscription.as_ref(), item.client.is_blocked(), state.services.now()),
        "subscription": item.subscription,
        "balance": sees.balance.then(|| Money::new(item.balance_minor, currency)),
        "paid_total": sees.money.then(|| Money::new(item.paid_total_minor, currency)),
        "seen_at": item.seen_at,
        "online": online_now(item.seen_at, state.services.now()),
    })
}

async fn list(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsRead)?;
    let filter = client_filter(&admin, &pairs, query.q.as_deref())?;
    let sort = client_sort(&admin, query.sort.as_deref())?;
    let after_key = sort_cursor(sort, query.after, query.after_key.as_deref())?;
    let paging = Paging {
        limit: query.limit,
        after: query.after,
    };
    let found = state
        .services
        .clients()
        .search_sorted(&filter, sort, paging.request(), after_key)
        .await?;
    let sees = Sees::of(&admin);
    let tariffs = state.services.clients().tariff_names().await?;
    let items: Vec<serde_json::Value> = found
        .page
        .items
        .iter()
        .map(|item| list_item(item, &state, sees, &tariffs))
        .collect();
    Ok(Json(serde_json::json!({
        "items": items,
        "next": found.page.next,
        "next_key": found.next_key.map(|key| key.to_string()),
    })))
}

#[derive(Deserialize)]
struct ExportQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    format: Option<String>,
}

const NOT_FILTERS: [&str; 4] = ["format", "limit", "after", "after_key"];

fn shown_query(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .filter(|(key, value)| !NOT_FILTERS.contains(&key.as_str()) && !value.trim().is_empty())
        .map(|(key, value)| format!("{key}={}", value.trim()))
        .collect::<Vec<_>>()
        .join("&")
}

async fn export(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
    ApiQuery(query): ApiQuery<ExportQuery>,
) -> ApiResult<Response> {
    admin.require(Permission::ClientsRead)?;
    admin.require(Permission::ClientsExport)?;
    let format = ExportFormat::parse(query.format.as_deref()).ok_or_else(|| {
        ApiError::bad_request("validation.format", "Выгрузка бывает в CSV или JSON")
    })?;
    let filter = client_filter(&admin, &pairs, query.q.as_deref())?;
    let sort = client_sort(&admin, query.sort.as_deref())?;
    let sees = Sees::of(&admin);
    let shown = shown_query(&pairs);
    let file = state
        .services
        .clients()
        .export(ExportRequest {
            actor: admin.0.admin_id,
            filter: &filter,
            sort,
            format,
            sees: ExportSees {
                balance: sees.balance,
                money: sees.money,
            },
            query: &shown,
        })
        .await?;
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", file.name))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(file.content_type),
            ),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        file.bytes,
    )
        .into_response())
}

async fn segments(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> ApiResult<Json<sn_store::SegmentCounts>> {
    admin.require(Permission::ClientsRead)?;
    let filter = client_filter(&admin, &pairs, query.q.as_deref())?;
    let clients = state.services.clients();
    Ok(Json(if filter == ClientFilter::default() {
        clients.segment_counts().await?
    } else {
        clients.segment_counts_where(&filter).await?
    }))
}

async fn filter_options(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<sn_store::FilterOptions>> {
    admin.require(Permission::ClientsRead)?;
    let mut options = state.services.clients().filter_options().await?;
    if let Some(sources) = &admin.0.utm_sources {
        options
            .utm
            .retain(|tag| sources.iter().any(|own| same_source(own, tag)));
    }
    Ok(Json(options))
}

async fn card(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsRead)?;
    state.services.app_api().measure_free(ClientId(id)).await;
    let card = state.services.clients().card(ClientId(id)).await?;
    let consents = state.services.consents().history(ClientId(id)).await?;
    let mut value = json(&card)?;
    let money = sees_card_finances(&admin);
    if let Some(object) = value.as_object_mut() {
        if !consents.is_empty() {
            object.insert("consents".into(), json(&consents)?);
        }
        if !money && !admin.0.sees_client_balance() {
            object.remove("balance");
            object.remove("balance_held");
            object.remove("referral_balance");
        }
        if !money && let Some(stats) = object.get_mut("stats").and_then(|s| s.as_object_mut()) {
            stats.remove("paid_total");
            stats.remove("payments_count");
        }
    }
    Ok(Json(value))
}

async fn gift_history(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiQuery(paging): ApiQuery<Paging>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsRead)?;
    admin.require(Permission::ClientsFinance)?;
    admin.require_session()?;
    let gifts = state
        .services
        .clients()
        .gift_history(ClientId(id), paging.request())
        .await?;
    Ok(Json(json(&gifts)?))
}

async fn history(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiQuery(paging): ApiQuery<Paging>,
) -> ApiResult<Json<HistoryPage>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .clients()
            .history(ClientId(id), paging.request(), sees_card_finances(&admin))
            .await?,
    ))
}

#[derive(Deserialize)]
struct NoteRequest {
    note: Option<String>,
}

async fn note(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<NoteRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    state
        .services
        .clients()
        .set_note(ClientId(id), body.note.as_deref(), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn grant_options(
    admin: CurrentAdmin,
    State(state): State<AppState>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    let tariffs = state.services.clients().grant_options().await?;
    Ok(Json(serde_json::json!({
        "tariffs": tariffs,
        "multi_subscriptions": state.services.settings().multi_subscriptions,
    })))
}

async fn module_cards(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<sn_services::ext_modules::cards::CardFrame>>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(
        state
            .services
            .ext_modules()
            .client_cards(&admin.0, ClientId(id))
            .await?,
    ))
}

async fn grant(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<sn_services::clients::GrantRequest>,
) -> ApiResult<Json<sn_services::clients::GrantResult>> {
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(
        state
            .services
            .clients()
            .grant(ClientId(id), &body, admin.actor())
            .await?,
    ))
}

async fn delete_client(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    admin.require(Permission::ClientsDelete)?;
    state
        .services
        .clients()
        .delete(ClientId(id), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct BulkRequest {
    ids: Vec<i64>,
}

impl BulkRequest {
    fn ids(&self) -> Vec<ClientId> {
        self.ids.iter().copied().map(ClientId).collect()
    }
}

async fn bulk_delete_preview(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<BulkRequest>,
) -> ApiResult<Json<sn_services::clients::DeletePreview>> {
    admin.require(Permission::ClientsWrite)?;
    admin.require(Permission::ClientsDelete)?;
    let mut preview = state.services.clients().delete_preview(&body.ids()).await?;
    if !admin.can(Permission::Money) {
        preview.hide_payments();
    }
    if !admin.0.sees_client_balance() {
        preview.hide_balance();
    }
    Ok(Json(preview))
}

async fn bulk_delete(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<BulkRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    admin.require(Permission::ClientsDelete)?;
    let outcome = state
        .services
        .clients()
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
        "failed": failed,
    })))
}

#[derive(Deserialize)]
struct MessageRequest {
    text: String,
}

async fn guest(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Option<GuestCard>>> {
    admin.require(Permission::ClientsRead)?;
    Ok(Json(state.services.guest_buy().card(ClientId(id)).await?))
}

async fn guest_letter(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    state
        .services
        .guest_buy()
        .admin_resend(ClientId(id), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct GuestEmailRequest {
    email: String,
}

async fn guest_email(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<GuestEmailRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsLogin)?;
    admin.require_session()?;
    state
        .services
        .guest_buy()
        .admin_change_email(ClientId(id), &body.email, admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn message(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<MessageRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    state
        .services
        .clients()
        .send_message(ClientId(id), &body.text, admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct BalanceRequest {
    delta: Money,
    comment: String,
    idempotency_key: String,
}

async fn balance(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<BalanceRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::Balance)?;
    if body.comment.trim().is_empty() || body.idempotency_key.trim().is_empty() {
        return Err(ApiError::bad_request(
            "validation.balance",
            "укажите причину изменения баланса",
        ));
    }
    let balance = state
        .services
        .clients()
        .adjust_balance(
            ClientId(id),
            body.delta,
            body.comment.trim(),
            admin.0.admin_id,
            body.idempotency_key.trim(),
        )
        .await?;
    Ok(Json(serde_json::json!({ "balance": balance })))
}

#[derive(Deserialize, Default)]
struct BlockRequest {
    #[serde(default)]
    reason: Option<String>,
}

async fn block(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    body: Option<ApiJson<BlockRequest>>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    let body = body.map(|b| b.0).unwrap_or_default();
    state
        .services
        .clients()
        .block(ClientId(id), body.reason.as_deref(), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn unblock(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    state
        .services
        .clients()
        .unblock(ClientId(id), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn reset_two_factor(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsLogin)?;
    state
        .services
        .clients()
        .reset_two_factor(ClientId(id), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn issue_password(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsLogin)?;
    admin.require_session()?;
    let password = state
        .services
        .auth()
        .issue_client_password(ClientId(id), admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "password": password })))
}

#[derive(Deserialize)]
struct EmailRequest {
    email: String,
    #[serde(default)]
    from: Option<i64>,
}

fn login_taken(code: &str, message: &str, owner: &LoginOwner, sees: Sees) -> ApiResult<Response> {
    let mut summary = json(owner)?;
    if let Some(object) = summary.as_object_mut() {
        if !sees.balance {
            object.remove("balance");
        }
        if !sees.money {
            object.remove("paid_total");
            object.remove("payments_count");
        }
    }
    Ok((
        StatusCode::CONFLICT,
        Json(serde_json::json!({
            "error": {
                "code": code,
                "message": message,
                "client_id": owner.client_id,
                "owner": summary,
            }
        })),
    )
        .into_response())
}

async fn set_email(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<EmailRequest>,
) -> ApiResult<Response> {
    admin.require(Permission::ClientsLogin)?;
    admin.require_session()?;
    if body.from.is_some() {
        admin.require(Permission::ClientsWrite)?;
    }
    let result = state
        .services
        .clients()
        .set_email(
            ClientId(id),
            &body.email,
            body.from.map(ClientId),
            admin.actor(),
        )
        .await?;
    match result {
        EmailSet::Taken { owner } => login_taken(
            EMAIL_TAKEN,
            "Эта почта уже указана у другого клиента",
            &owner,
            Sees::of(&admin),
        ),
        saved @ EmailSet::Saved { .. } => Ok(Json(saved).into_response()),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TelegramValue {
    Number(i64),
    Text(String),
}

#[derive(Deserialize)]
struct TelegramRequest {
    telegram_id: TelegramValue,
    #[serde(default)]
    from: Option<i64>,
}

async fn set_telegram(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<TelegramRequest>,
) -> ApiResult<Response> {
    admin.require(Permission::ClientsWrite)?;
    admin.require(Permission::ClientsLogin)?;
    admin.require_session()?;
    let raw = match body.telegram_id {
        TelegramValue::Number(number) => number.to_string(),
        TelegramValue::Text(text) => text,
    };
    let result = state
        .services
        .clients()
        .set_telegram(ClientId(id), &raw, body.from.map(ClientId), admin.actor())
        .await?;
    match result {
        TelegramSet::Taken { owner } => login_taken(
            TELEGRAM_TAKEN,
            "Этот Telegram уже у другого клиента",
            &owner,
            Sees::of(&admin),
        ),
        saved @ TelegramSet::Saved { .. } => Ok(Json(saved).into_response()),
    }
}

async fn remove_telegram(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<TelegramRemoved>> {
    admin.require(Permission::ClientsWrite)?;
    admin.require(Permission::ClientsLogin)?;
    admin.require_session()?;
    Ok(Json(
        state
            .services
            .clients()
            .remove_telegram(ClientId(id), admin.actor())
            .await?,
    ))
}

async fn remove_email(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<EmailRemoved>> {
    admin.require(Permission::ClientsLogin)?;
    Ok(Json(
        state
            .services
            .clients()
            .remove_email(ClientId(id), admin.actor())
            .await?,
    ))
}

#[derive(Serialize)]
struct SubscriptionCard {
    #[serde(flatten)]
    details: sn_services::subscriptions::AdminSubscriptionView,
    #[serde(skip_serializing_if = "Option::is_none")]
    remna_page: Option<String>,
}

async fn subscription(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<SubscriptionCard>> {
    admin.require(Permission::ClientsRead)?;
    let details = state
        .services
        .subscriptions()
        .admin_view(SubscriptionId(id), admin.actor())
        .await?;
    let link = details
        .view
        .subscription
        .remna
        .as_ref()
        .filter(|_| details.remna_missing_at.is_none())
        .filter(|_| admin.can(Permission::Infrastructure) || admin.can(Permission::Settings));
    let remna_page = match link {
        Some(link) => state
            .services
            .settings_ops()
            .remna_panel()
            .await?
            .map(|panel| sn_services::remna_page::user(&panel, link.user_id)),
        None => None,
    };
    Ok(Json(SubscriptionCard {
        details,
        remna_page,
    }))
}

async fn connection_keys(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    admin.require(Permission::ClientsRead)?;
    admin.require_session()?;
    let keys = state
        .services
        .subscriptions()
        .connection_keys(SubscriptionId(id), admin.actor())
        .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(keys)).into_response())
}

async fn subscription_autorenew(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<AutoRenewChange>,
) -> ApiResult<Json<serde_json::Value>> {
    admin.require(Permission::ClientsWrite)?;
    let autorenew = state
        .services
        .subscriptions()
        .change_autorenew(SubscriptionId(id), body, admin.actor())
        .await?;
    Ok(Json(serde_json::json!({ "autorenew": autorenew })))
}

#[derive(Deserialize, Default)]
struct ActionRequest {
    #[serde(default)]
    days: Option<u32>,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default)]
    hwid: Option<String>,
    #[serde(default)]
    limits: Option<sn_services::subscriptions::LimitsChange>,
}

async fn subscription_action(
    admin: CurrentAdmin,
    State(state): State<AppState>,
    Path((id, action)): Path<(i64, String)>,
    body: Option<ApiJson<ActionRequest>>,
) -> ApiResult<Json<serde_json::Value>> {
    let reading = matches!(
        action.as_str(),
        "devices" | "connections" | "requests" | "removed-devices" | "app-links"
    );
    if reading {
        admin.require(Permission::ClientsRead)?;
    } else if action == "disconnect-device" && !admin.can(Permission::ClientsWrite) {
        admin.require(Permission::ClientsRead)?;
        admin.require(Permission::ClientsDisconnect)?;
        admin.require_session()?;
    } else {
        admin.require(Permission::ClientsWrite)?;
    }
    if action == "delete" {
        admin.require(Permission::ClientsDelete)?;
    }
    let body = body.map(|b| b.0).unwrap_or_default();
    let ops = state.services.subscriptions();
    let actor = admin.actor();
    let id = SubscriptionId(id);
    let result = match action.as_str() {
        "extend" => {
            let days = body.days.unwrap_or(7);
            if !(1..=3650).contains(&days) {
                return Err(ApiError::bad_request(
                    "validation.days",
                    "продлить можно на 1–3650 дней",
                ));
            }
            json(&ops.add_days(id, days, actor).await?)
        }
        "remove-days" => {
            let days = body.days.unwrap_or(0);
            if !(1..=3650).contains(&days) {
                return Err(ApiError::bad_request(
                    "validation.days",
                    "убрать можно 1–3650 дней",
                ));
            }
            json(&ops.remove_days(id, days, actor).await?)
        }
        "undo-extend" => json(
            &ops.undo_add_days(id, body.count.unwrap_or(1), actor)
                .await?,
        ),
        "delete" => {
            ops.end_by_admin(id, actor).await?;
            Ok(serde_json::json!({ "ok": true }))
        }
        "connections" => json(&ops.connections(id, body.job_id.as_deref(), actor).await?),
        "requests" => json(&ops.subscription_requests(id, actor).await?),
        "reset-traffic" => json(&ops.reset_traffic(id, actor).await?),
        "reissue-link" => json(&ops.reissue_link(id, actor).await?),
        "disconnect-devices" => json(&ops.disconnect_all_devices(id, actor).await?),
        "disconnect-device" => {
            let hwid = body
                .hwid
                .filter(|h| !h.trim().is_empty())
                .ok_or_else(|| ApiError::bad_request("validation.hwid", "не указано устройство"))?;
            json(&ops.disconnect_device(id, &hwid, actor).await?)
        }
        "devices" => json(&ops.admin_devices(id, actor).await?),
        "removed-devices" => json(&ops.removed_devices(id, actor).await?),
        "app-links" => json(&ops.import_links(id, actor).await?),
        "change-passwords" => json(&ops.change_passwords(id, actor).await?),
        "renewal-cancel" => {
            ops.view(id, actor, false).await?;
            json(
                &state
                    .services
                    .renewals()
                    .cancel_subscription(id, sn_services::renewals::CancelSource::Operator, actor)
                    .await?,
            )
        }
        "renewal-check" => {
            ops.view(id, actor, false).await?;
            json(&state.services.renewals().check_subscription(id).await?)
        }
        "limits" => {
            let change = body.limits.ok_or_else(|| {
                ApiError::bad_request("validation.limits", "не указаны новые лимиты")
            })?;
            if change.device_price.is_some() {
                admin.require(Permission::Money)?;
            }
            json(&ops.change_limits(id, &change, actor).await?)
        }
        _ => return Err(ApiError::not_found()),
    };
    result.map(Json)
}
