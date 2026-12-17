use super::store::{
    self, Counts, Exceed, ExceedFilter, ExceedItem, Hold, TariffChoice, TariffName,
};
use super::{
    CLIENTS_MAX, HOLD_HOURS_MAX, MESSAGE_MAX, Restriction, Rule, RuleInput, TariffNames,
    lift_by_admin, save, skip,
};
use crate::catalog::broadcast::english_on;
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::bot_content::{Content, ContentConfig, Var, entry};
use sn_domain::client::Locale;
use sn_domain::ids::ClientId;
use sn_domain::paging::{Page, PageRequest};
use sn_domain::settings::keys;
use sn_store::{ClientPerson, Db};
use std::collections::HashMap;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/summary", get(summary))
        .route("/options", get(options))
        .route("/rules", get(rules).post(create))
        .route("/rules/{id}", put(update).delete(remove))
        .route("/skips", get(skips))
        .route("/exceeds", get(exceeds))
        .route("/exceeds/{id}/lift", post(lift))
        .merge(super::quotas::routes::admin())
        .with_state(ctx)
}

#[derive(Serialize)]
struct SummaryView {
    #[serde(flatten)]
    counts: Counts,
    offset_minutes: i32,
    last_scan: Option<serde_json::Value>,
}

async fn summary(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<SummaryView>, WebError> {
    admin.require_client_module()?;
    let mut conn = ctx.store.conn().await?;
    let now = ctx.core.now();
    Ok(Json(SummaryView {
        counts: store::counts(&mut conn, now).await?,
        offset_minutes: store::offset_minutes(&mut conn).await?,
        last_scan: store::last_scan(&mut conn).await?,
    }))
}

#[derive(Serialize)]
pub(super) struct CommonText {
    title: &'static str,
    ru: String,
    en: String,
    vars: Vec<&'static Var>,
}

fn common(russian: &Content, english: &Content, restriction: Restriction) -> CommonText {
    common_text(russian, english, restriction.text_key())
}

pub(super) fn common_text(russian: &Content, english: &Content, key: &'static str) -> CommonText {
    let found = entry(key);
    CommonText {
        title: found.map(|e| e.label).unwrap_or_default(),
        ru: russian.template(key).to_string(),
        en: english.template(key).to_string(),
        vars: found.into_iter().flat_map(|e| e.all_vars()).collect(),
    }
}

#[derive(Serialize)]
struct CommonTexts {
    warning: CommonText,
    restricted: CommonText,
}

#[derive(Serialize)]
struct Options {
    tariffs: Vec<TariffChoice>,
    texts: CommonTexts,
    english: bool,
    message_max: usize,
    hold_hours_max: u32,
    clients_max: usize,
}

async fn options(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Options>, WebError> {
    admin.require_client_module()?;
    let mut conn = ctx.store.conn().await?;
    let config: ContentConfig = conn
        .settings()
        .get(keys::BOT_CONTENT)
        .await?
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let russian = Content::new(config);
    let english = russian.clone().in_locale(Locale::En);
    Ok(Json(Options {
        tariffs: store::tariff_choices(&mut conn).await?,
        texts: CommonTexts {
            warning: common(&russian, &english, Restriction::None),
            restricted: common(&russian, &english, Restriction::Disable),
        },
        english: english_on(&mut conn).await?,
        message_max: MESSAGE_MAX,
        hold_hours_max: HOLD_HOURS_MAX,
        clients_max: CLIENTS_MAX,
    }))
}

#[derive(Serialize)]
struct PickedClient {
    id: ClientId,
    client: Option<ClientPerson>,
}

type People = HashMap<ClientId, ClientPerson>;

fn picked(ids: &[ClientId], people: &People) -> Vec<PickedClient> {
    ids.iter()
        .map(|id| PickedClient {
            id: *id,
            client: people.get(id).cloned(),
        })
        .collect()
}

#[derive(Serialize)]
struct RuleView {
    #[serde(flatten)]
    rule: Rule,
    tariffs: Vec<TariffName>,
    clients: Vec<PickedClient>,
    group: String,
    description: String,
}

fn view(rule: Rule, names: &TariffNames, people: &People) -> RuleView {
    RuleView {
        clients: picked(&rule.client_ids, people),
        tariffs: rule
            .tariff_ids
            .iter()
            .filter_map(|id| names.get(id).cloned())
            .collect(),
        group: rule.group(names),
        description: rule.describe(names),
        rule,
    }
}

async fn view_one(ctx: &ModuleContext, rule: Rule) -> Result<RuleView, WebError> {
    let mut conn = ctx.store.conn().await?;
    let names = store::tariff_names(&mut conn, &rule.tariff_ids).await?;
    let people = conn.clients().people(&rule.client_ids).await?;
    Ok(view(rule, &names, &people))
}

async fn rules(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Vec<RuleView>>, WebError> {
    admin.require_client_module()?;
    let mut conn = ctx.store.conn().await?;
    let rules = store::rules(&mut conn, false).await?;
    let names = store::rule_names(&mut conn, &rules).await?;
    let chosen: Vec<ClientId> = rules.iter().flat_map(|r| r.client_ids.clone()).collect();
    let people = conn.clients().people(&chosen).await?;
    Ok(Json(
        rules
            .into_iter()
            .map(|r| view(r, &names, &people))
            .collect(),
    ))
}

async fn create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<RuleInput>,
) -> Result<Json<RuleView>, WebError> {
    admin.require_client_module()?;
    let saved = save(&ctx, None, &body, Some(admin.0.admin_id)).await?;
    Ok(Json(view_one(&ctx, saved).await?))
}

async fn update(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<RuleInput>,
) -> Result<Json<RuleView>, WebError> {
    admin.require_client_module()?;
    let saved = save(&ctx, Some(id), &body, Some(admin.0.admin_id)).await?;
    Ok(Json(view_one(&ctx, saved).await?))
}

async fn remove(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require_client_module()?;
    let mut conn = ctx.store.conn().await?;
    if !store::delete_rule(&mut conn, id).await? {
        return Err(ModuleError::NotFound("правило").into());
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Serialize)]
struct SkippedClient {
    #[serde(flatten)]
    who: PickedClient,
    holds: Vec<Hold>,
}

async fn skips(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Vec<SkippedClient>>, WebError> {
    admin.require_client_module()?;
    let ids: Vec<ClientId> = skip::of(&ctx).into_iter().map(ClientId).collect();
    let mut conn = ctx.store.conn().await?;
    let people = conn.clients().people(&ids).await?;
    let mut holds = store::holds_of(&mut conn, &ids).await?;
    Ok(Json(
        picked(&ids, &people)
            .into_iter()
            .map(|who| SkippedClient {
                holds: holds.remove(&who.id).unwrap_or_default(),
                who,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
struct ExceedQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    client: Option<i64>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

#[derive(Serialize)]
struct ExceedPage {
    #[serde(flatten)]
    page: Page<ExceedItem>,
    offset_minutes: i32,
}

async fn exceeds(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ExceedQuery>,
) -> Result<Json<ExceedPage>, WebError> {
    match query.client {
        Some(_) => admin.require(Permission::ClientsRead)?,
        None => admin.require_client_module()?,
    }
    let filter = ExceedFilter::parse(query.state.as_deref()).ok_or_else(|| {
        WebError::rejected("validation.invalid_value", "state: current или history")
    })?;
    let mut conn = ctx.store.conn().await?;
    let offset_minutes = store::offset_minutes(&mut conn).await?;
    let page = store::list(
        &mut conn,
        filter,
        query.client.map(ClientId),
        ctx.core.now(),
        PageRequest::new(query.limit, query.after),
    )
    .await?;
    Ok(Json(ExceedPage {
        page,
        offset_minutes,
    }))
}

async fn lift(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Exceed>, WebError> {
    admin.require_client_module()?;
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(lift_by_admin(&ctx, id, admin.0.admin_id).await?))
}
