use super::store::{self, ClientQuota, Event, EventItem};
use super::{
    KEY_CUT, KEY_EARLY, KEY_WARNING, QuotaInput, QuotaRule, interval, lift_by_admin, save,
};
use crate::catalog::limits::TariffNames;
use crate::catalog::limits::routes::{CommonText, common_text};
use crate::catalog::limits::store::{ExceedFilter, TariffName, offset_minutes, tariff_names};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::bot_content::{Content, ContentConfig};
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, TariffId};
use sn_domain::paging::{Page, PageRequest};
use sn_domain::settings::keys;
use sn_store::Db;
use uuid::Uuid;

pub fn admin() -> Router<ModuleContext> {
    Router::new()
        .route("/quotas", get(rules).post(create))
        .route("/quotas/options", get(options))
        .route("/quotas/events", get(events))
        .route("/quotas/events/{id}/lift", post(lift))
        .route("/quotas/clients/{id}", get(of_client))
        .route("/quotas/{id}", put(update).delete(remove))
}

#[derive(Serialize)]
struct NodeChoice {
    uuid: Uuid,
    name: String,
}

#[derive(Serialize)]
struct QuotaOptions {
    nodes: Option<Vec<NodeChoice>>,
    counting: Option<bool>,
    minutes: u32,
    warning: CommonText,
    cut: CommonText,
    early: CommonText,
}

async fn options(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<QuotaOptions>, WebError> {
    admin.require_client_module()?;
    let config: ContentConfig = {
        let mut conn = ctx.store.conn().await?;
        conn.settings()
            .get(keys::BOT_CONTENT)
            .await?
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    };
    let russian = Content::new(config);
    let english = russian.clone().in_locale(Locale::En);
    let nodes = match ctx.core.nodes_online().await {
        Ok(nodes) => Some(
            nodes
                .into_iter()
                .map(|node| NodeChoice {
                    uuid: node.uuid,
                    name: node.name,
                })
                .collect(),
        ),
        Err(err) => {
            tracing::warn!(error = %err, "квоты на серверы: список нод не получен");
            None
        }
    };
    let counting = ctx.core.node_traffic_kept().await.ok();
    Ok(Json(QuotaOptions {
        nodes,
        counting,
        minutes: interval(&ctx),
        warning: common_text(&russian, &english, KEY_WARNING),
        cut: common_text(&russian, &english, KEY_CUT),
        early: common_text(&russian, &english, KEY_EARLY),
    }))
}

#[derive(Serialize)]
struct RuleView {
    #[serde(flatten)]
    rule: QuotaRule,
    tariffs: Vec<TariffName>,
    group: String,
    description: String,
}

fn view(rule: QuotaRule, names: &TariffNames) -> RuleView {
    RuleView {
        tariffs: rule
            .tariff_ids
            .iter()
            .filter_map(|id| names.get(id).cloned())
            .collect(),
        group: rule.scope().group(names),
        description: rule.describe(names),
        rule,
    }
}

async fn views(ctx: &ModuleContext, rules: Vec<QuotaRule>) -> Result<Vec<RuleView>, WebError> {
    let ids: Vec<TariffId> = rules.iter().flat_map(|r| r.tariff_ids.clone()).collect();
    let mut conn = ctx.store.conn().await?;
    let names = tariff_names(&mut conn, &ids).await?;
    Ok(rules.into_iter().map(|rule| view(rule, &names)).collect())
}

async fn rules(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Vec<RuleView>>, WebError> {
    admin.require_client_module()?;
    let rules = {
        let mut conn = ctx.store.conn().await?;
        store::rules(&mut conn, false).await?
    };
    Ok(Json(views(&ctx, rules).await?))
}

async fn saved(
    ctx: &ModuleContext,
    id: Option<i64>,
    body: &QuotaInput,
    admin: &Admin,
) -> Result<Json<RuleView>, WebError> {
    let rule = save(ctx, id, body, Some(admin.0.admin_id)).await?;
    views(ctx, vec![rule])
        .await?
        .pop()
        .map(Json)
        .ok_or_else(|| ModuleError::NotFound("правило").into())
}

async fn create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<QuotaInput>,
) -> Result<Json<RuleView>, WebError> {
    admin.require_client_module()?;
    saved(&ctx, None, &body, &admin).await
}

async fn update(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<QuotaInput>,
) -> Result<Json<RuleView>, WebError> {
    admin.require_client_module()?;
    saved(&ctx, Some(id), &body, &admin).await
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

#[derive(Deserialize)]
struct EventQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn events(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<EventQuery>,
) -> Result<Json<Page<EventItem>>, WebError> {
    admin.require_client_module()?;
    let filter = ExceedFilter::parse(query.state.as_deref()).ok_or_else(|| {
        WebError::rejected("validation.invalid_value", "state: current или history")
    })?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(
        store::events(
            &mut conn,
            filter,
            None,
            ctx.core.now(),
            PageRequest::new(query.limit, query.after),
        )
        .await?,
    ))
}

#[derive(Serialize)]
struct ClientQuotas {
    quotas: Vec<ClientQuota>,
    offset_minutes: i32,
}

async fn of_client(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<ClientQuotas>, WebError> {
    admin.require(Permission::ClientsRead)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(ClientQuotas {
        quotas: store::client_quotas(&mut conn, ClientId(id), ctx.core.now()).await?,
        offset_minutes: offset_minutes(&mut conn).await?,
    }))
}

async fn lift(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Event>, WebError> {
    admin.require_client_module()?;
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(lift_by_admin(&ctx, id, admin.0.admin_id).await?))
}
