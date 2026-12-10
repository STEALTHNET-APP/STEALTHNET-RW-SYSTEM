use super::links::first_day;
use super::sources::Scope;
use crate::catalog::analytics::labels;
use crate::catalog::analytics::lists::{ListItem, ListPage, NAME, NAME_JOIN};
use crate::catalog::analytics::offset;
use crate::catalog::analytics::query::{Sql, bound_after, local_day, midnight, rows};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::Json;
use axum::extract::{Query, State};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::Deserialize;
use sn_domain::access::{Permission, same_source};

const PAGE: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Arrived,
    Trials,
    Connected,
    Paid,
}

impl Step {
    const fn at(self) -> &'static str {
        match self {
            Step::Arrived => "ac.created_at",
            Step::Trials => "ac.trial_at",
            Step::Connected => "ac.connected_at",
            Step::Paid => "ac.first_paid_at",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct StepQuery {
    pub step: Step,
    pub source: String,
    #[serde(default)]
    pub medium: Option<String>,
    #[serde(default)]
    pub campaign: Option<String>,
    #[serde(default)]
    pub from: Option<NaiveDate>,
    #[serde(default)]
    pub to: Option<NaiveDate>,
    #[serde(default)]
    pub page: Option<i64>,
}

type StepRow = (
    i64,
    String,
    DateTime<Utc>,
    String,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    i64,
    i64,
    i64,
);

fn after(from: DateTime<Utc>, to: DateTime<Utc>, offset: FixedOffset) -> String {
    let days = (local_day(to, offset) - local_day(from, offset))
        .num_days()
        .max(0);
    if days == 0 {
        "в день регистрации".into()
    } else {
        format!(
            "через {} после регистрации",
            labels::count(days, "день", "дня", "дней")
        )
    }
}

fn status(
    trial: Option<DateTime<Utc>>,
    connected: Option<DateTime<Utc>>,
    paid: Option<DateTime<Utc>>,
) -> &'static str {
    match (trial, connected, paid) {
        (_, _, Some(_)) => "есть оплата",
        (_, Some(_), None) => "подключение без оплаты",
        (Some(_), None, None) => "пробный период без подключения",
        _ => "без подключения",
    }
}

fn what(step: Step, r: &StepRow, offset: FixedOffset) -> String {
    let (_, _, _, channel, created, trial, connected, paid, _, payments, _) = r;
    match step {
        Step::Arrived => format!(
            "Регистрация · {} · {}",
            labels::registration(channel).to_lowercase(),
            status(*trial, *connected, *paid)
        ),
        Step::Trials => format!(
            "Пробный период · {}",
            match (connected, paid) {
                (_, Some(_)) => "потом оплата",
                (Some(_), None) => "подключение без оплаты",
                _ => "без подключения",
            }
        ),
        Step::Connected => format!(
            "Первое подключение · {}",
            connected.map_or_else(String::new, |at| after(*created, at, offset))
        ),
        Step::Paid => {
            let first = paid.map_or_else(String::new, |at| after(*created, at, offset));
            if *payments > 1 {
                format!(
                    "Первая оплата · {first} · всего {}",
                    labels::count(*payments, "оплата", "оплаты", "оплат")
                )
            } else {
                format!("Первая оплата · {first}")
            }
        }
    }
}

fn clean(value: &Option<String>) -> String {
    value
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

pub async fn page(
    ctx: &ModuleContext,
    q: &StepQuery,
    now: DateTime<Utc>,
    with_money: bool,
) -> Result<ListPage, WebError> {
    let offset = {
        let mut conn = ctx.store.conn().await?;
        offset(&mut conn).await?
    };
    let today = local_day(now, offset);
    let to = q.to.unwrap_or(today).min(today);
    let from = q.from.unwrap_or_else(first_day).max(first_day());
    if from > to {
        return Err(WebError::rejected(
            "utm.period",
            "Начало периода позже конца".to_string(),
        ));
    }
    let page = q.page.unwrap_or(0).max(0);
    let mut sql = Sql::default();
    let s = sql.time(midnight(from, offset));
    let e = sql.time(bound_after(to, offset));
    let source = sql.text(q.source.trim());
    let medium = sql.text(&clean(&q.medium));
    let campaign = sql.text(&clean(&q.campaign));
    let limit = sql.int(PAGE);
    let skip = sql.int(page * PAGE);
    let at = q.step.at();
    let text = format!(
        "WITH x AS ( \
           SELECT ac.client_id, {at} AS at, ac.reg_channel, ac.created_at, ac.trial_at, ac.connected_at, \
             ac.first_paid_at, count(*) OVER ()::bigint AS total \
           FROM analytics_clients ac \
           WHERE ac.source_type = 'utm' AND ac.source_key = {source} AND ac.utm_medium = {medium} \
             AND ac.utm_campaign = {campaign} AND ac.created_at >= {s} AND ac.created_at < {e} \
             AND NOT ac.deleted AND {at} IS NOT NULL \
           ORDER BY {at} DESC, ac.client_id DESC LIMIT {limit} OFFSET {skip}) \
         SELECT x.client_id, {NAME}, x.at, x.reg_channel, x.created_at, x.trial_at, x.connected_at, \
           x.first_paid_at, COALESCE(m.paid, 0)::bigint, COALESCE(m.payments, 0)::bigint, x.total \
         FROM x {NAME_JOIN} \
         LEFT JOIN LATERAL (SELECT sum(p.amount_minor - p.refunded_minor) AS paid, count(*) AS payments \
           FROM analytics_payments p WHERE p.client_id = x.client_id AND NOT p.stars \
             AND p.provider <> 'balance' AND p.kind <> 'trial' AND p.amount_minor > 0) m ON true \
         ORDER BY x.at DESC, x.client_id DESC"
    );
    let mut conn = ctx.store.conn().await?;
    let found: Vec<StepRow> = rows(&mut conn, &sql, &text).await?;
    let total = found.first().map_or(0, |r| r.10);
    Ok(ListPage {
        kind: "clients",
        total,
        page,
        more: (page + 1) * PAGE < total,
        items: found
            .iter()
            .map(|r| ListItem {
                client_id: r.0,
                name: r.1.clone(),
                what: what(q.step, r, offset),
                amount: (with_money && q.step == Step::Paid && r.8 > 0).then_some(r.8),
                stars: false,
                at: Some(r.2),
                devices: None,
            })
            .collect(),
    })
}

pub async fn list_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(q): Query<StepQuery>,
) -> Result<Json<ListPage>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require(Permission::ClientsRead)?;
    let scope = admin.utm_scope();
    let open = match scope {
        Scope::All => true,
        Scope::Sources(sources) => sources.iter().any(|own| same_source(own, &q.source)),
        Scope::Links(_) => {
            let mut conn = ctx.store.conn().await?;
            super::links::list(&mut conn)
                .await?
                .into_iter()
                .any(|link| {
                    scope.link(&link)
                        && link.source == q.source.trim()
                        && link.medium.unwrap_or_default() == clean(&q.medium)
                        && link.campaign.unwrap_or_default() == clean(&q.campaign)
                })
        }
    };
    if !open {
        return Err(WebError::forbidden());
    }
    let now = {
        let mut conn = ctx.store.conn().await?;
        crate::catalog::db_now(&mut conn).await?
    };
    Ok(Json(page(&ctx, &q, now, admin.sees_money()).await?))
}
