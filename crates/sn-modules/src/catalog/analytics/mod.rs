pub mod ads;
pub mod bots;
pub mod broadcasts;
pub mod campaigns;
pub mod clients;
pub mod days;
pub mod economy;
pub mod facts;
pub mod infra;
pub mod labels;
pub mod leaving;
pub mod lists;
pub mod marks;
pub mod metric;
pub mod money;
pub mod nodes;
pub mod path;
pub mod payments;
pub mod profit;
pub mod query;
pub mod referrals;
pub mod retention;
pub mod snapshots;
pub mod sources;
pub mod spans;
pub mod steps;
pub mod support;
pub mod tab;
pub mod tariffs;

#[cfg(test)]
pub(crate) mod tests;

use crate::catalog::installation_currency;
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ScheduledTask};
use crate::xlsx;
use async_trait::async_trait;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Offset, Utc};
use metric::{RangeInfo, TabReport};
use query::{Compare, Dates, Filters, Range, SourceFilter, Step, fit_step, local_day, previous};
use serde::Deserialize;
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use sn_domain::money::Currency;
use sn_domain::settings::keys;
use sn_store::{Db, Store, StoreResult};
use sources::Parts;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tab::Ctx;

const REFRESH_TASK: &str = "refresh";
const NODES_TASK: &str = "nodes";
const REFRESH_EVERY_SECS: u64 = 600;
const REBUILD_HOURS: i64 = 24;
pub const PREPARING: &str = "Аналитика ещё считается в первый раз. Скачайте файл через пару минут";

static BUILDING: AtomicBool = AtomicBool::new(false);

pub const TABS: [&str; 12] = [
    "money",
    "days",
    "clients",
    "path",
    "retention",
    "payments",
    "sources",
    "bots",
    "tariffs",
    "economy",
    "infra",
    "support",
];

pub const DAYS_TAB: &str = "days";
pub const PATH_TAB: &str = "path";
pub const INFRA_TAB: &str = "infra";

pub fn tab_permission(tab: &str) -> Permission {
    if tab == INFRA_TAB {
        Permission::Infrastructure
    } else {
        Permission::Money
    }
}

pub async fn offset(db: &mut impl Db) -> StoreResult<FixedOffset> {
    let minutes = db
        .settings()
        .get(keys::REMNA_UTC_OFFSET)
        .await?
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .clamp(-1439, 1439);
    let seconds = i32::try_from(minutes * 60).unwrap_or(0);
    Ok(FixedOffset::east_opt(seconds).unwrap_or(Utc.fix()))
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct TabQuery {
    #[serde(default)]
    pub from: Option<NaiveDate>,
    #[serde(default)]
    pub to: Option<NaiveDate>,
    #[serde(default)]
    pub step: Option<Step>,
    #[serde(default)]
    pub compare: Option<Compare>,
    #[serde(default)]
    pub rolling: Option<bool>,
    #[serde(default)]
    pub tariff: Option<i64>,
    #[serde(default)]
    pub category: Option<i64>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub method: Option<String>,
}

fn clean(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

impl TabQuery {
    pub fn filters(&self) -> Filters {
        Filters {
            tariff: self.tariff,
            category: self.category,
            channel: clean(&self.channel),
            source: self.source.as_deref().and_then(SourceFilter::parse),
            provider: clean(&self.provider),
            method: clean(&self.method),
        }
    }
}

pub fn range(query: &TabQuery, offset: FixedOffset, now: DateTime<Utc>) -> Result<Range, WebError> {
    let bad = |text: &str| WebError::rejected("analytics.period", text.to_string());
    let today = local_day(now, offset);
    let to = query.to.unwrap_or(today).min(today);
    let from = query
        .from
        .unwrap_or_else(|| to.with_day(1).unwrap_or(to))
        .min(today);
    if from > to {
        return Err(bad("Начало периода позже конца"));
    }
    let dates = Dates { from, to };
    if dates.days() > query::MAX_DAYS {
        return Err(bad("Период — не больше десяти лет"));
    }
    let step = fit_step(dates, query.step);
    Ok(Range {
        offset,
        dates,
        step,
        prev: previous(
            dates,
            query.compare.unwrap_or_default(),
            query.rolling.unwrap_or(false),
        ),
        today,
        now,
    })
}

pub async fn ready(db: &mut impl Db, currency: Currency) -> StoreResult<bool> {
    let row: Option<(String, i32)> =
        sqlx::query_as("SELECT currency, version FROM analytics_state WHERE id")
            .fetch_optional(db.conn())
            .await?;
    Ok(matches!(row, Some((code, version)) if code == currency.code() && version == spans::VERSION))
}

struct Building;

impl Drop for Building {
    fn drop(&mut self) {
        BUILDING.store(false, Ordering::SeqCst);
    }
}

pub fn build_in_background(store: Store, currency: Currency) {
    if BUILDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let building = Building;
    tokio::spawn(async move {
        let _building = building;
        if let Err(e) = spans::refresh(&store, currency, None).await {
            tracing::warn!(error = %e, "аналитика: первый расчёт не удался");
        }
    });
}

pub async fn report(
    ctx: &ModuleContext,
    tab: &str,
    query: &TabQuery,
    now: DateTime<Utc>,
) -> Result<TabReport, WebError> {
    let tab: &'static str = TABS
        .iter()
        .find(|t| **t == tab)
        .copied()
        .ok_or_else(|| WebError::rejected("analytics.tab", "Такого раздела нет"))?;
    let (currency, offset, names, is_ready) = {
        let mut conn = ctx.store.conn().await?;
        let currency = installation_currency(&mut conn).await?;
        let offset = offset(&mut conn).await?;
        let names = labels::names(&mut conn).await?;
        let is_ready = ready(&mut conn, currency).await?;
        (currency, offset, names, is_ready)
    };
    let mut range = range(query, offset, now)?;
    if tab == DAYS_TAB {
        range = days::rows_range(range, query.step);
    }
    let infra = tab == INFRA_TAB;
    if !is_ready && !infra {
        build_in_background(ctx.store.clone(), currency);
        return Ok(TabReport {
            tab,
            currency,
            range: RangeInfo::of(&range, None),
            groups: Vec::new(),
            notes: Vec::new(),
            path: None,
            preparing: true,
        });
    }
    if !infra {
        spans::refresh_if_stale(&ctx.store, currency).await?;
    }
    let first = {
        let mut conn = ctx.store.conn().await?;
        data_since(&mut conn, offset).await?
    };
    let c = Ctx {
        store: &ctx.store,
        range,
        filters: if infra {
            Filters::default()
        } else {
            query.filters()
        },
        currency,
        titles: ctx.core.payment_titles(),
        names,
    };
    let found = if tab == PATH_TAB {
        Some(path::build(&c).await?)
    } else {
        None
    };
    let groups = match tab {
        PATH_TAB => Vec::new(),
        "money" => money::build(&c).await?,
        DAYS_TAB => days::build(&c).await?,
        "clients" => clients::build(&c).await?,
        "retention" => retention::build(&c).await?,
        "payments" => payments::build(&c).await?,
        "sources" => sources::build(&c, Parts::of(ctx.core.as_ref())).await?,
        "bots" => bots::build(&c, ctx.core.primary_bot_id()).await?,
        "tariffs" => tariffs::build(&c).await?,
        "economy" => economy::build(&c, ctx.core.as_ref()).await?,
        "infra" => infra::build(&c, ctx.core.as_ref()).await?,
        _ => support::build(&c).await?,
    };
    let mut notes = Vec::new();
    if let Some(since) = channel_since(&ctx.store).await?
        && c.range.dates.from < local_day(since, offset)
        && matches!(tab, "money" | "tariffs")
    {
        notes.push(format!(
            "Канал покупки записывается с {}: у более ранних оплат он «не записан».",
            labels::date_text(local_day(since, offset))
        ));
    }
    Ok(TabReport {
        tab,
        currency,
        range: RangeInfo::of(&c.range, first),
        groups,
        notes,
        path: found,
        preparing: false,
    })
}

pub async fn data_since(db: &mut impl Db, offset: FixedOffset) -> StoreResult<Option<NaiveDate>> {
    let (moment, spent): (Option<DateTime<Utc>>, Option<NaiveDate>) = sqlx::query_as(
        "SELECT LEAST((SELECT min(created_at) FROM analytics_clients), \
                (SELECT min(paid_at) FROM analytics_payments), \
                (SELECT min(paid_at) FROM server_finance_payments)), \
                (SELECT min(spent_on) FROM utm_spends)",
    )
    .fetch_one(db.conn())
    .await?;
    Ok(moment
        .map(|at| local_day(at, offset))
        .into_iter()
        .chain(spent)
        .min())
}

async fn channel_since(store: &Store) -> StoreResult<Option<DateTime<Utc>>> {
    let mut conn = store.conn().await?;
    Ok(
        sqlx::query_scalar(
            "SELECT m.installed_on FROM _sqlx_migrations m WHERE m.version = 410 AND m.success \
             AND m.installed_on > (SELECT min(f.installed_on) FROM _sqlx_migrations f WHERE f.success) + interval '1 hour'",
        )
        .fetch_optional(conn.conn())
        .await?,
    )
}

async fn db_now(ctx: &ModuleContext) -> Result<DateTime<Utc>, WebError> {
    let mut conn = ctx.store.conn().await?;
    Ok(crate::catalog::db_now(&mut conn).await?)
}

async fn tab_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(tab): Path<String>,
    Query(query): Query<TabQuery>,
) -> Result<Json<TabReport>, WebError> {
    admin.require(tab_permission(&tab))?;
    let now = db_now(&ctx).await?;
    let mut found = report(&ctx, &tab, &query, now).await?;
    if !admin.0.can(Permission::ClientsRead) {
        found.hide_people();
        found.hide_lists(|list| lists::needs_clients(&list.set));
        if let Some(path) = &mut found.path {
            path.hide_lists();
        }
    }
    if let Some(path) = &mut found.path
        && !admin.0.can(Permission::Broadcast)
    {
        path.hide_write();
    }
    Ok(Json(found))
}

async fn list_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<lists::ListQuery>,
) -> Result<Json<lists::ListPage>, WebError> {
    admin.require(Permission::Money)?;
    if lists::needs_clients(&query.set) {
        admin.require(Permission::ClientsRead)?;
    }
    let now = db_now(&ctx).await?;
    Ok(Json(lists::page(&ctx, &admin.0, &query, now).await?))
}

async fn options_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<lists::Options>, WebError> {
    admin.require(Permission::Money)?;
    Ok(Json(lists::options(&ctx).await?))
}

async fn campaigns_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<TabQuery>,
) -> Result<Response, WebError> {
    admin.require(Permission::Money)?;
    let now = db_now(&ctx).await?;
    let offset = {
        let mut conn = ctx.store.conn().await?;
        offset(&mut conn).await?
    };
    let range = range(&query, offset, now)?;
    let filter = query.filters().source;
    let Some(found) =
        campaigns::collect(&ctx.store, range.start(), range.end(), now, filter.as_ref()).await?
    else {
        return Err(WebError::rejected("analytics.preparing", PREPARING));
    };
    let name = format!("sources-{}-{}.xlsx", range.dates.from, range.dates.to);
    workbook_response(&found, &name)
}

pub fn workbook_response(
    rows: &[campaigns::CampaignRow],
    name: &str,
) -> Result<Response, WebError> {
    let body = campaigns::workbook(rows).map_err(broken_file)?;
    Ok(excel(body, name))
}

fn excel(body: Vec<u8>, name: &str) -> Response {
    (
        [
            (header::CONTENT_TYPE, xlsx::CONTENT_TYPE.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        body,
    )
        .into_response()
}

fn broken_file(err: std::io::Error) -> WebError {
    tracing::error!(error = %err, "аналитика: файл Excel не собрался");
    WebError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "analytics.file",
        "Не получилось собрать файл",
    )
}

async fn days_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<TabQuery>,
) -> Result<Response, WebError> {
    admin.require(tab_permission(DAYS_TAB))?;
    let now = db_now(&ctx).await?;
    let found = report(&ctx, DAYS_TAB, &query, now).await?;
    if found.preparing {
        return Err(WebError::rejected("analytics.preparing", PREPARING));
    }
    let body = days::workbook(&found).map_err(broken_file)?;
    Ok(excel(
        body,
        &format!("days-{}-{}.xlsx", found.range.from, found.range.to),
    ))
}

pub struct AnalyticsModule;

#[async_trait]
impl Module for AnalyticsModule {
    fn id(&self) -> ModuleId {
        ModuleId::Analytics
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(
            Router::new()
                .route("/tab/{tab}", get(tab_route))
                .route("/list", get(list_route))
                .route("/options", get(options_route))
                .route("/sources.xlsx", get(campaigns_route))
                .route("/days.xlsx", get(days_route))
                .merge(marks::routes())
                .with_state(ctx),
        )
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: REFRESH_TASK,
                every: Duration::from_secs(REFRESH_EVERY_SECS),
            },
            ScheduledTask {
                name: NODES_TASK,
                every: Duration::from_secs(REFRESH_EVERY_SECS),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            REFRESH_TASK => {
                let currency = {
                    let mut conn = ctx.store.conn().await?;
                    installation_currency(&mut conn).await?
                };
                let done = spans::refresh(
                    &ctx.store,
                    currency,
                    Some(chrono::Duration::hours(REBUILD_HOURS)),
                )
                .await?;
                if done.full {
                    tracing::info!(
                        clients = done.clients,
                        "аналитика: предрасчёт собран заново"
                    );
                }
                let mut conn = ctx.store.conn().await?;
                let offset = offset(&mut conn).await?;
                let now = crate::catalog::db_now(&mut conn).await?;
                snapshots::daily(&mut conn, local_day(now, offset), currency).await?;
                steps::sweep(&mut conn).await?;
                Ok(())
            }
            NODES_TASK => {
                let now = {
                    let mut conn = ctx.store.conn().await?;
                    crate::catalog::db_now(&mut conn).await?
                };
                snapshots::sample_nodes(&ctx.store, ctx.core.as_ref(), now).await
            }
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
