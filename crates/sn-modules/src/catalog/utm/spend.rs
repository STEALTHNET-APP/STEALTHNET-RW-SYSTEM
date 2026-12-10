use super::links::{LinkRow, MAX_BUDGET_MINOR, first_day};
use crate::catalog::analytics::offset;
use crate::catalog::analytics::query::{bound_after, local_day, midnight};
use crate::catalog::installation_currency;
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::money::{Currency, Money};
use sn_store::{ActorKind, AuditEntry, Db, Store, StoreError, StoreResult, Tx};
use std::collections::HashMap;

pub const NOTE_MAX: usize = 200;
pub const PER_LINK: i64 = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spend {
    pub id: i64,
    pub spent_on: NaiveDate,
    pub amount: Money,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spent {
    pub amount: Money,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSpend {
    pub source: String,
    pub medium: String,
    pub campaign: String,
    pub minor: i64,
}

type SpendRow = (i64, NaiveDate, i64, String, Option<String>);

fn spend_of(row: SpendRow) -> StoreResult<Spend> {
    let (id, spent_on, minor, code, note) = row;
    let currency = Currency::parse(&code).map_err(|e| StoreError::Decode(e.to_string()))?;
    Ok(Spend {
        id,
        spent_on,
        amount: Money::new(minor, currency),
        note,
    })
}

const COLUMNS: &str = "id, spent_on, amount_minor, currency, note";

pub async fn list(db: &mut impl Db, link: i64) -> StoreResult<Vec<Spend>> {
    let found: Vec<SpendRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM utm_spends WHERE link_id = $1 ORDER BY spent_on DESC, id DESC LIMIT $2"
    ))
    .bind(link)
    .bind(PER_LINK)
    .fetch_all(db.conn())
    .await?;
    found.into_iter().map(spend_of).collect()
}

pub async fn by_tags(
    db: &mut impl Db,
    from: NaiveDate,
    to: NaiveDate,
    offset: FixedOffset,
    currency: Currency,
) -> StoreResult<Vec<TagSpend>> {
    let found: Vec<(String, String, String, i64)> = sqlx::query_as(
        "WITH own AS (SELECT link_id, sum(amount_minor) AS minor FROM utm_spends \
             WHERE currency = $1 AND spent_on BETWEEN $2 AND $3 GROUP BY link_id), \
         spent AS ( \
             SELECT link_id, minor FROM own \
             UNION ALL \
             SELECT l.id, l.budget_minor FROM utm_links l \
             WHERE l.budget_currency = $1 AND l.created_at >= $4 AND l.created_at < $5 \
               AND NOT EXISTS (SELECT 1 FROM utm_spends s WHERE s.link_id = l.id)) \
         SELECT l.source, COALESCE(l.medium, ''), COALESCE(l.campaign, ''), sum(s.minor)::bigint \
         FROM spent s JOIN utm_links l ON l.id = s.link_id GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
    )
    .bind(currency.code())
    .bind(from)
    .bind(to)
    .bind(midnight(from, offset))
    .bind(bound_after(to, offset))
    .fetch_all(db.conn())
    .await?;
    Ok(found
        .into_iter()
        .map(|(source, medium, campaign, minor)| TagSpend {
            source,
            medium,
            campaign,
            minor,
        })
        .collect())
}

pub async fn events(
    db: &mut impl Db,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    offset: FixedOffset,
    currency: Currency,
) -> StoreResult<Vec<(DateTime<Utc>, i64)>> {
    let own: Vec<(NaiveDate, i64)> = sqlx::query_as(
        "SELECT spent_on, sum(amount_minor)::bigint FROM utm_spends \
         WHERE currency = $1 AND spent_on BETWEEN $2 AND $3 GROUP BY spent_on",
    )
    .bind(currency.code())
    .bind(local_day(start, offset))
    .bind(local_day(end, offset))
    .fetch_all(db.conn())
    .await?;
    let budgets: Vec<(DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT l.created_at, l.budget_minor FROM utm_links l \
         WHERE l.budget_currency = $1 AND l.created_at >= $2 AND l.created_at < $3 \
           AND NOT EXISTS (SELECT 1 FROM utm_spends s WHERE s.link_id = l.id)",
    )
    .bind(currency.code())
    .bind(start)
    .bind(end)
    .fetch_all(db.conn())
    .await?;
    Ok(own
        .into_iter()
        .map(|(day, minor)| (midnight(day, offset), minor))
        .chain(budgets)
        .filter(|(at, _)| *at >= start && *at < end)
        .collect())
}

pub async fn attach(store: &Store, rows: &mut [LinkRow], currency: Currency) -> StoreResult<()> {
    let found: Vec<(i64, i64, i64)> = {
        let mut conn = store.conn().await?;
        sqlx::query_as(
            "SELECT link_id, COALESCE(sum(amount_minor) FILTER (WHERE currency = $1), 0)::bigint, \
               count(*) FILTER (WHERE currency = $1)::bigint \
             FROM utm_spends GROUP BY link_id",
        )
        .bind(currency.code())
        .fetch_all(conn.conn())
        .await?
    };
    let sums: HashMap<i64, (i64, i64)> = found.into_iter().map(|(l, m, n)| (l, (m, n))).collect();
    for row in rows {
        row.spent = sums.get(&row.link.id).map(|(minor, count)| Spent {
            amount: Money::new(*minor, currency),
            count: *count,
        });
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpendInput {
    pub spent_on: NaiveDate,
    pub amount_minor: i64,
    #[serde(default)]
    pub note: Option<String>,
}

struct Checked {
    spent_on: NaiveDate,
    minor: i64,
    note: Option<String>,
}

fn bad(code: &'static str, text: &str) -> WebError {
    WebError::rejected(code, text.to_string())
}

fn check(input: SpendInput, today: NaiveDate) -> Result<Checked, WebError> {
    if !(1..=MAX_BUDGET_MINOR).contains(&input.amount_minor) {
        return Err(bad(
            "utm.spend_amount",
            "Сумма расхода — больше нуля и не больше миллиарда",
        ));
    }
    if input.spent_on < first_day() {
        return Err(bad("utm.spend_day", "Дата расхода — не раньше 2015 года"));
    }
    if input.spent_on > today {
        return Err(bad(
            "utm.spend_day",
            "Дата расхода — не позже сегодняшнего дня",
        ));
    }
    let note = input
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if note.as_ref().is_some_and(|n| n.chars().count() > NOTE_MAX) {
        return Err(bad("utm.spend_note", "Заметка — не длиннее 200 знаков"));
    }
    Ok(Checked {
        spent_on: input.spent_on,
        minor: input.amount_minor,
        note,
    })
}

fn missing(text: &str) -> WebError {
    WebError::new(StatusCode::NOT_FOUND, "utm.not_found", text)
}

fn allow(admin: &Admin) -> Result<(), WebError> {
    admin.require(Permission::Utm)?;
    admin.require(Permission::Money)?;
    admin.require_all_utm_links()
}

async fn link_title(db: &mut impl Db, link: i64) -> Result<String, WebError> {
    let found: Option<String> =
        sqlx::query_scalar("SELECT title FROM utm_links WHERE id = $1 FOR UPDATE")
            .bind(link)
            .fetch_optional(db.conn())
            .await
            .map_err(StoreError::from)?;
    found.ok_or_else(|| missing("Ссылки нет"))
}

fn facts(title: &str, spend: &Spend) -> serde_json::Value {
    let mut value = serde_json::json!({
        "title": title,
        "spent_on": spend.spent_on,
        "amount": spend.amount,
    });
    if let Some(note) = &spend.note {
        value["note"] = note.as_str().into();
    }
    value
}

async fn journal(
    tx: &mut Tx,
    admin: &Admin,
    link: i64,
    action: &str,
    details: serde_json::Value,
) -> StoreResult<()> {
    tx.audit()
        .record(&AuditEntry {
            actor_kind: ActorKind::Admin,
            actor_id: Some(admin.0.admin_id.0),
            action: action.into(),
            entity_kind: Some("utm_link".into()),
            entity_id: Some(link),
            details,
            ip: None,
        })
        .await?;
    Ok(())
}

async fn today(tx: &mut Tx, ctx: &ModuleContext) -> StoreResult<NaiveDate> {
    let now: DateTime<Utc> = ctx.core.now();
    Ok(local_day(now, offset(tx).await?))
}

async fn list_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(link): Path<i64>,
) -> Result<Json<Vec<Spend>>, WebError> {
    allow(&admin)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(list(&mut conn, link).await?))
}

async fn add_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(link): Path<i64>,
    Json(input): Json<SpendInput>,
) -> Result<Json<Spend>, WebError> {
    allow(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let today = today(&mut tx, &ctx).await?;
    let input = check(input, today)?;
    let title = link_title(&mut tx, link).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM utm_spends WHERE link_id = $1")
        .bind(link)
        .fetch_one(tx.conn())
        .await
        .map_err(StoreError::from)?;
    if count >= PER_LINK {
        return Err(bad(
            "utm.spend_many",
            "У ссылки уже тысяча расходов: объедините старые записи",
        ));
    }
    let currency = installation_currency(&mut tx).await?;
    let row: SpendRow = sqlx::query_as(&format!(
        "INSERT INTO utm_spends (link_id, spent_on, amount_minor, currency, note, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING {COLUMNS}"
    ))
    .bind(link)
    .bind(input.spent_on)
    .bind(input.minor)
    .bind(currency.code())
    .bind(&input.note)
    .bind(admin.0.admin_id.0)
    .fetch_one(tx.conn())
    .await
    .map_err(StoreError::from)?;
    let spend = spend_of(row)?;
    journal(
        &mut tx,
        &admin,
        link,
        "utm.spend_added",
        facts(&title, &spend),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(spend))
}

async fn locked(tx: &mut Tx, link: i64, id: i64) -> Result<Spend, WebError> {
    let found: Option<SpendRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM utm_spends WHERE id = $1 AND link_id = $2 FOR UPDATE"
    ))
    .bind(id)
    .bind(link)
    .fetch_optional(tx.conn())
    .await
    .map_err(StoreError::from)?;
    match found {
        Some(row) => Ok(spend_of(row)?),
        None => Err(missing("Расхода уже нет")),
    }
}

async fn change_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path((link, id)): Path<(i64, i64)>,
    Json(input): Json<SpendInput>,
) -> Result<Json<Spend>, WebError> {
    allow(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let today = today(&mut tx, &ctx).await?;
    let input = check(input, today)?;
    let title = link_title(&mut tx, link).await?;
    let before = locked(&mut tx, link, id).await?;
    let currency = installation_currency(&mut tx).await?;
    let row: SpendRow = sqlx::query_as(&format!(
        "UPDATE utm_spends SET spent_on = $2, amount_minor = $3, currency = $4, note = $5 \
         WHERE id = $1 RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(input.spent_on)
    .bind(input.minor)
    .bind(currency.code())
    .bind(&input.note)
    .fetch_one(tx.conn())
    .await
    .map_err(StoreError::from)?;
    let spend = spend_of(row)?;
    if spend != before {
        let details = serde_json::json!({
            "from": facts(&title, &before),
            "to": facts(&title, &spend),
        });
        journal(&mut tx, &admin, link, "utm.spend_changed", details).await?;
    }
    tx.commit().await?;
    Ok(Json(spend))
}

async fn remove_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path((link, id)): Path<(i64, i64)>,
) -> Result<Json<serde_json::Value>, WebError> {
    allow(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let title = link_title(&mut tx, link).await?;
    let before = locked(&mut tx, link, id).await?;
    sqlx::query("DELETE FROM utm_spends WHERE id = $1")
        .bind(id)
        .execute(tx.conn())
        .await
        .map_err(StoreError::from)?;
    journal(
        &mut tx,
        &admin,
        link,
        "utm.spend_removed",
        facts(&title, &before),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub fn routes() -> Router<ModuleContext> {
    Router::new()
        .route("/links/{id}/spends", get(list_route).post(add_route))
        .route(
            "/links/{id}/spends/{spend}",
            put(change_route).delete(remove_route),
        )
}
