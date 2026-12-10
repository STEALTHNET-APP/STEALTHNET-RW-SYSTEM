use super::engine::{self, DryRun, LiftOutcome, Released, RunOutcome};
use super::model::{self, Field, RuleInput, Shape, TEMPLATES};
use super::store::{self, JournalFilter, JournalItem, Measure, Rule, RuleCounts, Totals};
use super::{RULE_ENTITY, State as ModuleState, state};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::ClientId;
use sn_domain::paging::{Page, PageRequest};
use sn_store::{ActorKind, AuditEntry, ClientPerson, Db};
use std::collections::HashMap;

const MEASURES_MAX: i64 = 500;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/summary", get(summary))
        .route("/options", get(options))
        .route("/rules", get(rules).post(create))
        .route("/rules/{id}", put(update).delete(remove))
        .route("/rules/{id}/switch", post(switch))
        .route("/rules/{id}/run", post(run))
        .route("/dry-run", post(dry_run))
        .route("/templates", get(templates))
        .route("/templates/{key}", post(from_template))
        .route("/journal", get(journal))
        .route("/chains/{id}/cancel", post(cancel_chain))
        .route("/measures", get(measures))
        .route("/measures/{id}/lift", post(lift))
        .with_state(ctx)
}

pub fn setup(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/release", get(release_info).post(release))
        .with_state(ctx)
}

fn entry(
    admin: &Admin,
    action: &str,
    entity: Option<(&str, i64)>,
    details: serde_json::Value,
) -> AuditEntry {
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0.admin_id.0),
        action: action.into(),
        entity_kind: entity.map(|(kind, _)| kind.to_string()),
        entity_id: entity.map(|(_, id)| id),
        details,
        ip: None,
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
struct Confirm {
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    measures: bool,
    #[serde(default)]
    release: bool,
}

impl Confirm {
    fn all(self) -> bool {
        self.dry_run && self.measures && self.release
    }
}

fn need_confirm() -> WebError {
    WebError::new(
        StatusCode::CONFLICT,
        "automation.confirm_required",
        "правило выключает подписки или переводит в сквад: подтвердите все три пункта",
    )
}

fn arm(admin: &Admin, confirm: Option<Confirm>) -> Result<(), WebError> {
    admin.require(Permission::ClientsWrite)?;
    if confirm.is_some_and(Confirm::all) {
        Ok(())
    } else {
        Err(need_confirm())
    }
}

#[derive(Serialize)]
struct Summary {
    rules: usize,
    working: usize,
    paused: usize,
    #[serde(flatten)]
    totals: Totals,
    quiet: Option<(u32, u32)>,
    skip: usize,
    offset_minutes: i32,
}

async fn summary(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Summary>, WebError> {
    admin.require(Permission::Modules)?;
    let mut conn = ctx.store.conn().await?;
    let ModuleState { settings, .. } = state(&mut conn).await?;
    let rules = store::rules(&mut conn).await?;
    Ok(Json(Summary {
        rules: rules.len(),
        working: rules.iter().filter(|r| r.active()).count(),
        paused: rules
            .iter()
            .filter(|r| r.enabled && r.paused_at.is_some())
            .count(),
        totals: store::totals(&mut conn).await?,
        quiet: settings.quiet,
        skip: settings.skip.len(),
        offset_minutes: crate::catalog::limits::store::offset_minutes(&mut conn).await?,
    }))
}

#[derive(Serialize)]
struct FieldView {
    key: &'static str,
    title: &'static str,
    shape: Shape,
    choices: Vec<Choice>,
    subscription: bool,
}

#[derive(Serialize)]
struct Choice {
    value: String,
    title: String,
}

#[derive(Serialize)]
struct Options {
    currency: &'static str,
    fields: Vec<FieldView>,
    tariffs: Vec<Choice>,
    providers: Vec<String>,
}

async fn options(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Options>, WebError> {
    admin.require(Permission::Modules)?;
    let mut conn = ctx.store.conn().await?;
    let tariffs = conn
        .tariffs()
        .list(true)
        .await?
        .into_iter()
        .map(|t| Choice {
            value: t.id.0.to_string(),
            title: t.name,
        })
        .collect();
    let providers: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT provider FROM payments WHERE provider <> 'balance' ORDER BY provider LIMIT 50",
    )
    .fetch_all(Db::conn(&mut conn))
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(Json(Options {
        currency: ctx.currency.code(),
        fields: Field::ALL
            .into_iter()
            .map(|f| FieldView {
                key: f.key(),
                title: f.title(),
                shape: f.shape(),
                choices: f
                    .choices()
                    .iter()
                    .map(|(value, title)| Choice {
                        value: (*value).to_string(),
                        title: (*title).to_string(),
                    })
                    .collect(),
                subscription: f.needs_subscription(),
            })
            .collect(),
        tariffs,
        providers,
    }))
}

#[derive(Serialize)]
struct RuleView {
    #[serde(flatten)]
    rule: Rule,
    trigger_text: String,
    conditions_text: String,
    steps_text: String,
    chain_text: Option<String>,
    measures_in_steps: bool,
    counts: RuleCounts,
}

async fn tariff_names(db: &mut impl Db) -> Result<HashMap<i64, String>, WebError> {
    Ok(db
        .tariffs()
        .list(true)
        .await?
        .into_iter()
        .map(|t| (t.id.0, t.name))
        .collect())
}

fn view(rule: Rule, counts: RuleCounts, tariffs: &HashMap<i64, String>) -> RuleView {
    let (steps_text, chain_text) = rule.input.describe_steps();
    RuleView {
        trigger_text: rule.input.trigger.describe(),
        conditions_text: rule
            .input
            .describe_conditions(&|id| tariffs.get(&id).cloned()),
        steps_text,
        chain_text,
        measures_in_steps: rule.input.has_measures(),
        counts,
        rule,
    }
}

async fn rule_view(db: &mut impl Db, rule: Rule) -> Result<RuleView, WebError> {
    let tariffs = tariff_names(db).await?;
    let counts = store::rule_counts(db)
        .await?
        .remove(&rule.id)
        .unwrap_or_default();
    Ok(view(rule, counts, &tariffs))
}

async fn rules(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Vec<RuleView>>, WebError> {
    admin.require(Permission::Modules)?;
    let mut conn = ctx.store.conn().await?;
    let tariffs = tariff_names(&mut conn).await?;
    let mut counts = store::rule_counts(&mut conn).await?;
    Ok(Json(
        store::rules(&mut conn)
            .await?
            .into_iter()
            .map(|rule| {
                let found = counts.remove(&rule.id).unwrap_or_default();
                view(rule, found, &tariffs)
            })
            .collect(),
    ))
}

async fn create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<RuleInput>,
) -> Result<Json<RuleView>, WebError> {
    admin.require(Permission::Modules)?;
    let input = model::validate(&body)?;
    let mut tx = ctx.store.begin().await?;
    let rule = store::insert_rule(&mut tx, &input, None, Some(admin.0.admin_id.0))
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
    tx.audit()
        .record(&entry(
            &admin,
            "automation.rule_created",
            Some((RULE_ENTITY, rule.id)),
            serde_json::json!({ "name": rule.input.name }),
        ))
        .await?;
    tx.commit().await?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(rule_view(&mut conn, rule).await?))
}

#[derive(Deserialize)]
struct UpdateBody {
    #[serde(flatten)]
    input: RuleInput,
    #[serde(default)]
    confirm: Option<Confirm>,
}

async fn update(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<UpdateBody>,
) -> Result<Json<RuleView>, WebError> {
    admin.require(Permission::Modules)?;
    let input = model::validate(&body.input)?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let old = store::rule_locked(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
    let renamed_only = RuleInput {
        name: input.name.clone(),
        ..old.input.clone()
    } == input;
    let rearm = old.enabled && input.has_measures() && !renamed_only;
    if rearm {
        arm(&admin, body.confirm)?;
    }
    let rule = store::update_rule(&mut tx, id, &input)
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
    if rearm {
        store::arm_rule(&mut tx, id, now, admin.0.admin_id.0).await?;
    }
    let canceled = if old.input.steps != input.steps {
        store::cancel_rule_steps(&mut tx, id, "цепочку правила изменили", now).await?
    } else {
        0
    };
    tx.audit()
        .record(&entry(
            &admin,
            "automation.rule_updated",
            Some((RULE_ENTITY, id)),
            serde_json::json!({
                "name": rule.input.name,
                "renamed_from": (old.input.name != rule.input.name).then_some(&old.input.name),
                "canceled": canceled,
            }),
        ))
        .await?;
    tx.commit().await?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(rule_view(&mut conn, rule).await?))
}

async fn remove(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Modules)?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let rule = store::rule_locked(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
    let canceled = store::cancel_rule_steps(&mut tx, id, "правило удалено", now).await?;
    store::delete_rule(&mut tx, id).await?;
    tx.audit()
        .record(&entry(
            &admin,
            "automation.rule_deleted",
            Some((RULE_ENTITY, id)),
            serde_json::json!({ "name": rule.input.name, "canceled": canceled }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({ "ok": true, "canceled": canceled }),
    ))
}

#[derive(Deserialize)]
struct SwitchBody {
    enabled: bool,
    #[serde(default)]
    confirm: Option<Confirm>,
}

async fn switch(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<SwitchBody>,
) -> Result<Json<RuleView>, WebError> {
    admin.require(Permission::Modules)?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let old = store::rule_locked(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
    let (rule, action, details) = if body.enabled {
        model::validate(&old.input)?;
        let measures = old.input.has_measures();
        if measures {
            arm(&admin, body.confirm)?;
        }
        let rule = store::switch_rule(
            &mut tx,
            id,
            true,
            measures.then_some((now, admin.0.admin_id.0)),
        )
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
        (
            rule,
            "automation.rule_enabled",
            serde_json::json!({
                "name": old.input.name,
                "measures": measures,
                "resumed": old.paused_at.is_some(),
            }),
        )
    } else {
        let rule = store::switch_rule(&mut tx, id, false, None)
            .await?
            .ok_or(ModuleError::NotFound("правило"))?;
        let canceled = store::cancel_rule_steps(&mut tx, id, "правило выключили", now).await?;
        (
            rule,
            "automation.rule_disabled",
            serde_json::json!({ "name": old.input.name, "canceled": canceled }),
        )
    };
    tx.audit()
        .record(&entry(&admin, action, Some((RULE_ENTITY, id)), details))
        .await?;
    tx.commit().await?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(rule_view(&mut conn, rule).await?))
}

async fn run(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<RunOutcome>, WebError> {
    admin.require(Permission::Modules)?;
    let rule = {
        let mut conn = ctx.store.conn().await?;
        store::rule(&mut conn, id)
            .await?
            .ok_or(ModuleError::NotFound("правило"))?
    };
    if rule.input.has_measures() {
        admin.require(Permission::ClientsWrite)?;
    }
    Ok(Json(engine::run_now(&ctx, id, admin.0.admin_id).await?))
}

#[derive(Deserialize)]
struct DryBody {
    rule: RuleInput,
    #[serde(default)]
    id: Option<i64>,
}

async fn dry_run(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<DryBody>,
) -> Result<Json<DryRun>, WebError> {
    admin.require(Permission::Modules)?;
    let input = model::validate(&body.rule)?;
    Ok(Json(engine::dry_run(&ctx, &input, body.id).await?))
}

#[derive(Serialize)]
struct TemplateView {
    key: &'static str,
    title: &'static str,
    description: &'static str,
    trigger_text: String,
    steps_text: String,
    chain_text: Option<String>,
    measures_in_steps: bool,
}

async fn templates(admin: Admin) -> Result<Json<Vec<TemplateView>>, WebError> {
    admin.require(Permission::Modules)?;
    Ok(Json(
        TEMPLATES
            .iter()
            .map(|t| {
                let input = (t.input)();
                let (steps_text, chain_text) = input.describe_steps();
                TemplateView {
                    key: t.key,
                    title: t.title,
                    description: t.description,
                    trigger_text: input.trigger.describe(),
                    steps_text,
                    chain_text,
                    measures_in_steps: input.has_measures(),
                }
            })
            .collect(),
    ))
}

async fn from_template(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(key): Path<String>,
) -> Result<Json<RuleView>, WebError> {
    admin.require(Permission::Modules)?;
    let template = model::template(&key).ok_or(ModuleError::NotFound("шаблон"))?;
    let input = model::validate(&(template.input)())?;
    let mut tx = ctx.store.begin().await?;
    let rule = store::insert_rule(
        &mut tx,
        &input,
        Some(template.key),
        Some(admin.0.admin_id.0),
    )
    .await?
    .ok_or(ModuleError::NotFound("правило"))?;
    tx.audit()
        .record(&entry(
            &admin,
            "automation.rule_created",
            Some((RULE_ENTITY, rule.id)),
            serde_json::json!({ "name": rule.input.name, "template": template.key }),
        ))
        .await?;
    tx.commit().await?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(rule_view(&mut conn, rule).await?))
}

#[derive(Deserialize)]
struct JournalQuery {
    #[serde(default)]
    rule: Option<i64>,
    #[serde(default)]
    client: Option<i64>,
    #[serde(default)]
    waiting: Option<bool>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn journal(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<JournalQuery>,
) -> Result<Json<Page<JournalItem>>, WebError> {
    admin.require(Permission::Modules)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(
        store::journal(
            &mut conn,
            JournalFilter {
                rule: query.rule,
                client: query.client,
                waiting: query.waiting.unwrap_or(false),
            },
            PageRequest::new(query.limit, query.after),
        )
        .await?,
    ))
}

async fn cancel_chain(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Modules)?;
    admin.require(Permission::ClientsWrite)?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let (client, rule) = store::fire_client(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("срабатывание"))?;
    let canceled = store::cancel_chain(&mut tx, id, 0, "шаги отменены вручную", now).await?;
    if canceled > 0 {
        tx.audit()
            .record(&entry(
                &admin,
                "automation.chain_canceled",
                Some(("client", client)),
                serde_json::json!({ "fire": id, "rule": rule, "canceled": canceled }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "canceled": canceled })))
}

#[derive(Serialize)]
struct MeasureView {
    #[serde(flatten)]
    measure: Measure,
    client: Option<ClientPerson>,
}

#[derive(Serialize)]
struct MeasureList {
    items: Vec<MeasureView>,
    total: i64,
}

async fn measures(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<MeasureList>, WebError> {
    admin.require(Permission::Modules)?;
    let mut conn = ctx.store.conn().await?;
    let list = store::active_measures(&mut conn, MEASURES_MAX).await?;
    let ids: Vec<ClientId> = list.iter().map(|m| ClientId(m.client_id)).collect();
    let people = conn.clients().people(&ids).await?;
    let total = store::totals(&mut conn).await?.measures;
    Ok(Json(MeasureList {
        items: list
            .into_iter()
            .map(|measure| MeasureView {
                client: people.get(&ClientId(measure.client_id)).cloned(),
                measure,
            })
            .collect(),
        total,
    }))
}

async fn lift(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<LiftOutcome>, WebError> {
    admin.require(Permission::Modules)?;
    admin.require(Permission::ClientsWrite)?;
    let measure = {
        let mut conn = ctx.store.conn().await?;
        store::measure(&mut conn, id)
            .await?
            .ok_or(ModuleError::NotFound("мера"))?
    };
    Ok(Json(
        engine::lift(&ctx, &measure, "снято вручную", Some(admin.0.admin_id)).await?,
    ))
}

async fn release_info(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Totals>, WebError> {
    admin.require(Permission::Modules)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(store::totals(&mut conn).await?))
}

async fn release(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Released>, WebError> {
    admin.require(Permission::Modules)?;
    admin.require(Permission::ClientsWrite)?;
    Ok(Json(engine::release(&ctx, admin.0.admin_id).await?))
}
