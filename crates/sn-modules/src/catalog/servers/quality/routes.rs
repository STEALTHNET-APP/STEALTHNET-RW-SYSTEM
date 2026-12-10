use super::measure::Metrics;
use super::operators::{self, Cell, Operator};
use super::store::{self, Watched};
use super::{Span, on};
use crate::catalog::servers::intake::Intake;
use crate::catalog::servers::limits::Limits;
use crate::catalog::servers::routes::{State, state};
use crate::catalog::servers::store as servers;
use crate::catalog::web::{Admin, WebError};
use axum::extract::{Path, Query, State as Shared};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use uuid::Uuid;

const FIRST_AGENT: (u32, u32) = (1, 1);
const FRESH_MINUTES: i64 = 20;

pub fn admin() -> Router<Intake> {
    Router::new()
        .route("/quality", get(view))
        .route("/quality/{id}", get(hours))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineState {
    Ok,
    Lost,
    Soon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Agent,
    Ports,
    Kernel,
}

#[derive(Debug, Serialize)]
pub struct Line {
    pub id: i64,
    pub name: String,
    pub node: Option<Uuid>,
    pub state: LineState,
    pub cells: Vec<Option<Cell>>,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    pub id: i64,
    pub name: String,
    pub why: Why,
}

#[derive(Debug, Serialize)]
pub struct View {
    pub on: bool,
    pub now: DateTime<Utc>,
    pub ready: bool,
    pub problem: Option<String>,
    pub operators: Vec<Operator>,
    pub servers: Vec<Line>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SpanQuery {
    #[serde(default)]
    pub span: Span,
    #[serde(default)]
    pub operator: String,
}

fn able(agent: Option<&str>) -> bool {
    let mut parts = agent
        .unwrap_or_default()
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= FIRST_AGENT
}

fn hurdle(agent: Option<&str>, watched: &Watched, now: DateTime<Utc>) -> Option<Why> {
    if !able(agent) {
        Some(Why::Agent)
    } else if watched.ports().is_empty() {
        Some(Why::Ports)
    } else if watched.failed && fresh(watched, now) {
        Some(Why::Kernel)
    } else {
        None
    }
}

fn fresh(watched: &Watched, now: DateTime<Utc>) -> bool {
    watched
        .seen_at
        .is_some_and(|at| now - at < Duration::minutes(FRESH_MINUTES))
}

async fn view(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Query(query): Query<SpanQuery>,
) -> Result<Json<View>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let now = ctx.core.now();
    let config = ctx.core.module_config(ModuleId::Servers);
    let mut out = View {
        on: on(&config),
        now,
        ready: false,
        problem: None,
        operators: Vec::new(),
        servers: Vec::new(),
        skipped: Vec::new(),
    };
    if !out.on {
        return Ok(Json(out));
    }
    let book = ctx.core.ip_book().await?;
    out.ready = book.ready;
    out.problem = book.problem;
    let common = Limits::from_config(&config);
    let mut conn = ctx.store.conn().await?;
    let rows = servers::all(&mut conn).await?;
    let last = servers::latest(&mut conn).await?;
    let mut watched = store::all(&mut conn).await?;
    let slices = store::slices(&mut conn, &query.span.window(now)).await?;
    let networks = store::networks(&mut conn).await?;
    drop(conn);
    let mut table = operators::table(&slices, &networks);
    for row in rows {
        let state = state(&row, last.get(&row.id), &common.with(&row.limits), now);
        let cells = table.cells.remove(&row.id);
        let measured = cells.iter().flatten().any(Option::is_some);
        if !measured && matches!(state, State::Waiting | State::Revoked) {
            continue;
        }
        let found = watched.remove(&row.id);
        let aimed = found.is_some() || row.node.is_none();
        let watched = found.unwrap_or_default();
        let hurdle = hurdle(row.system.agent.as_deref(), &watched, now)
            .filter(|why| aimed || *why != Why::Ports);
        if let (Some(why), false) = (hurdle, measured) {
            out.skipped.push(Skipped {
                id: row.id,
                name: row.name,
                why,
            });
            continue;
        }
        out.servers.push(Line {
            id: row.id,
            name: row.name,
            node: row.node,
            state: match state {
                State::Lost | State::Revoked => LineState::Lost,
                _ if measured || fresh(&watched, now) => LineState::Ok,
                _ => LineState::Soon,
            },
            cells: cells.unwrap_or_else(|| vec![None; table.operators.len()]),
        });
    }
    out.operators = table.operators;
    Ok(Json(out))
}

#[derive(Debug, Serialize)]
pub struct Hours {
    pub from: DateTime<Utc>,
    pub step: i64,
    pub speed: Vec<Option<f64>>,
    pub stuck: Vec<Option<f64>>,
    pub loss: Vec<Option<f64>>,
    pub delay: Vec<Option<f64>>,
}

async fn hours(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Path(id): Path<i64>,
    Query(query): Query<SpanQuery>,
) -> Result<Json<Hours>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let now = ctx.core.now();
    let from = query.span.chart_from(now);
    let mut conn = ctx.store.conn().await?;
    let networks = store::networks(&mut conn).await?;
    let chosen = match operators::members(&query.operator, &networks) {
        Some(chosen) => chosen,
        None => {
            let slices = store::slices(&mut conn, &query.span.window(now)).await?;
            operators::table(&slices, &networks)
                .operators
                .into_iter()
                .find(|operator| operator.key == query.operator)
                .map(|operator| operator.networks)
                .unwrap_or_default()
        }
    };
    let found = store::hours(&mut conn, id, &chosen, from).await?;
    let mut slots: Vec<Metrics> = vec![Metrics::default(); query.span.slots()];
    for hour in found {
        let index = usize::try_from((hour.at - from).num_hours()).ok();
        if let Some(slot) = index.and_then(|index| slots.get_mut(index)) {
            *slot = Metrics::of(&hour.sum);
        }
    }
    let series = |value: fn(&Metrics) -> Option<f64>| slots.iter().map(value).collect();
    Ok(Json(Hours {
        from,
        step: 3600,
        speed: series(|m| m.speed),
        stuck: series(|m| m.stuck),
        loss: series(|m| m.loss),
        delay: series(|m| m.delay),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn старый_агент_узнаётся_по_версии() {
        for (version, expected) in [
            (None, false),
            (Some(""), false),
            (Some("1.0.0"), false),
            (Some("0.9.9"), false),
            (Some("что-то"), false),
            (Some("1.1.0"), true),
            (Some("1.10.2"), true),
            (Some("2.0.0"), true),
        ] {
            assert_eq!(able(version), expected, "{version:?}");
        }
    }
}
