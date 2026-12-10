use super::sources::Scope;
use super::spend::Spent;
use crate::catalog::analytics::query::{Filters, bound_after, local_day, midnight};
use crate::catalog::analytics::sources::{SourceStat, stats};
use crate::catalog::analytics::{self, campaigns, offset};
use crate::catalog::installation_currency;
use crate::catalog::start_param::{MAX_LEN, Utm};
use crate::catalog::web::{Admin, WebError, drop_fields, json_value};
use crate::context::ModuleContext;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use sn_domain::access::Permission;
use sn_domain::money::{Currency, Money};
use sn_domain::settings::keys;
use sn_store::{Db, StoreResult};

pub const MAX_BUDGET_MINOR: i64 = 100_000_000_000;

pub fn first_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2015, 1, 1).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UtmLink {
    pub id: i64,
    pub title: String,
    pub source: String,
    pub medium: Option<String>,
    pub campaign: Option<String>,
    pub content: Option<String>,
    pub term: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget: Option<Money>,
}

#[derive(sqlx::FromRow)]
struct Record {
    id: i64,
    title: String,
    source: String,
    medium: Option<String>,
    campaign: Option<String>,
    content: Option<String>,
    term: Option<String>,
    created_at: DateTime<Utc>,
    archived_at: Option<DateTime<Utc>>,
    budget_minor: Option<i64>,
    budget_currency: Option<String>,
}

impl From<Record> for UtmLink {
    fn from(r: Record) -> Self {
        let budget = match (r.budget_minor, r.budget_currency) {
            (Some(minor), Some(code)) => Currency::parse(&code)
                .ok()
                .map(|currency| Money::new(minor, currency)),
            _ => None,
        };
        UtmLink {
            id: r.id,
            title: r.title,
            source: r.source,
            medium: r.medium,
            campaign: r.campaign,
            content: r.content,
            term: r.term,
            created_at: r.created_at,
            archived_at: r.archived_at,
            budget,
        }
    }
}

const COLUMNS: &str = "id, title, source, medium, campaign, content, term, created_at, archived_at, \
                       budget_minor, budget_currency";

impl UtmLink {
    pub fn utm(&self) -> Utm {
        Utm {
            source: Some(self.source.clone()),
            medium: self.medium.clone(),
            campaign: self.campaign.clone(),
            content: self.content.clone(),
            term: self.term.clone(),
        }
    }

    fn matches(&self, s: &SourceStat) -> bool {
        s.source_type == "utm"
            && s.source_key == self.source
            && s.medium == self.medium.clone().unwrap_or_default()
            && s.campaign == self.campaign.clone().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRow {
    pub link: UtmLink,
    pub param: String,
    pub stats: SourceStat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch: Option<SourceStat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spent: Option<Spent>,
}

impl LinkRow {
    fn costs(&self) -> bool {
        self.link.budget.is_some() || self.spent.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinksPage {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub all: bool,
    pub bot: Option<String>,
    pub site: Option<String>,
    pub preparing: bool,
    pub trials: bool,
    pub links: Vec<LinkRow>,
    pub archived: Vec<LinkRow>,
    pub stray: Vec<SourceStat>,
}

#[derive(Debug, Default, Deserialize)]
pub struct LinksQuery {
    #[serde(default)]
    pub from: Option<NaiveDate>,
    #[serde(default)]
    pub to: Option<NaiveDate>,
}

fn present<'de, D>(d: D) -> Result<Option<Option<i64>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<i64>::deserialize(d).map(Some)
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct LinkInput {
    pub title: String,
    pub source: String,
    #[serde(default)]
    pub medium: Option<String>,
    #[serde(default)]
    pub campaign: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub term: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub budget: Option<Option<i64>>,
}

fn bad(code: &'static str, text: &str) -> WebError {
    WebError::rejected(code, text.to_string())
}

pub fn check(input: &LinkInput) -> Result<(String, Utm), WebError> {
    let title = input.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 100 {
        return Err(bad("utm.title", "Название — от 1 до 100 знаков"));
    }
    if let Some(Some(minor)) = input.budget
        && !(1..=MAX_BUDGET_MINOR).contains(&minor)
    {
        return Err(bad(
            "utm.budget",
            "Бюджет — сумма больше нуля и не больше миллиарда",
        ));
    }
    let field = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let parts = [
        (
            "источник",
            Some(input.source.trim().to_string()).filter(|v| !v.is_empty()),
        ),
        ("канал", field(&input.medium)),
        ("кампания", field(&input.campaign)),
        ("объявление", field(&input.content)),
        ("ключевое слово", field(&input.term)),
    ];
    if parts[0].1.is_none() {
        return Err(bad("utm.source", "Укажите источник"));
    }
    for (name, value) in &parts {
        if let Some(v) = value
            && !crate::catalog::start_param::tag_value(v)
        {
            return Err(bad(
                "utm.value",
                &format!(
                    "В поле «{name}» можно латиницу, цифры, «-» и «_», без двух «_» подряд, до 64 знаков"
                ),
            ));
        }
    }
    let utm = Utm {
        source: parts[0].1.clone(),
        medium: parts[1].1.clone(),
        campaign: parts[2].1.clone(),
        content: parts[3].1.clone(),
        term: parts[4].1.clone(),
    };
    if utm.to_param().len() > MAX_LEN {
        return Err(bad(
            "utm.length",
            "Ссылка для Telegram получится длиннее 64 знаков: сократите кампанию или уберите объявление",
        ));
    }
    Ok((title, utm))
}

pub async fn list(db: &mut impl Db) -> StoreResult<Vec<UtmLink>> {
    let found: Vec<Record> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM utm_links ORDER BY archived_at DESC NULLS FIRST, id DESC"
    ))
    .fetch_all(db.conn())
    .await?;
    Ok(found.into_iter().map(UtmLink::from).collect())
}

async fn one(db: &mut impl Db, id: i64) -> StoreResult<Option<UtmLink>> {
    let found: Option<Record> =
        sqlx::query_as(&format!("SELECT {COLUMNS} FROM utm_links WHERE id = $1"))
            .bind(id)
            .fetch_optional(db.conn())
            .await?;
    Ok(found.map(UtmLink::from))
}

async fn find_by_tags(
    db: &mut impl Db,
    utm: &Utm,
    with_archived: bool,
) -> StoreResult<Option<UtmLink>> {
    let found: Option<Record> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM utm_links \
         WHERE (archived_at IS NULL OR $6) AND source = $1 AND COALESCE(medium, '') = $2 AND COALESCE(campaign, '') = $3 \
         ORDER BY archived_at IS NULL DESC, (COALESCE(content, '') = $4 AND COALESCE(term, '') = $5) DESC, \
                  archived_at DESC, id DESC LIMIT 1"
    ))
    .bind(utm.source.clone().unwrap_or_default())
    .bind(utm.medium.clone().unwrap_or_default())
    .bind(utm.campaign.clone().unwrap_or_default())
    .bind(utm.content.clone().unwrap_or_default())
    .bind(utm.term.clone().unwrap_or_default())
    .bind(with_archived)
    .fetch_optional(db.conn())
    .await?;
    Ok(found.map(UtmLink::from))
}

pub async fn by_tags(db: &mut impl Db, utm: &Utm) -> StoreResult<Option<UtmLink>> {
    find_by_tags(db, utm, false).await
}

pub async fn by_tags_with_archived(db: &mut impl Db, utm: &Utm) -> StoreResult<Option<UtmLink>> {
    find_by_tags(db, utm, true).await
}

fn clean_text(value: &str) -> Option<String> {
    Some(
        value
            .trim()
            .trim_start_matches('@')
            .trim_end_matches('/')
            .to_string(),
    )
    .filter(|v| !v.is_empty())
}

async fn setting_text(db: &mut impl Db, key: &str) -> StoreResult<Option<String>> {
    Ok(db
        .settings()
        .get(key)
        .await?
        .and_then(|v| v.as_str().and_then(clean_text)))
}

fn merge(rows: &mut [LinkRow], found: Vec<SourceStat>) -> Vec<SourceStat> {
    let mut stray = Vec::new();
    for s in found.into_iter().filter(|s| s.source_type == "utm") {
        match rows.iter_mut().find(|r| r.link.matches(&s)) {
            Some(r) => r.stats = s,
            None => stray.push(s),
        }
    }
    stray
}

pub async fn page(
    ctx: &ModuleContext,
    q: &LinksQuery,
    now: DateTime<Utc>,
    with_budget: bool,
) -> Result<LinksPage, WebError> {
    page_for(ctx, q, now, with_budget, Scope::All).await
}

pub async fn page_for(
    ctx: &ModuleContext,
    q: &LinksQuery,
    now: DateTime<Utc>,
    with_budget: bool,
    scope: Scope<'_>,
) -> Result<LinksPage, WebError> {
    let (currency, offset, links, bot, site) = {
        let mut conn = ctx.store.conn().await?;
        let currency = installation_currency(&mut conn).await?;
        let offset = offset(&mut conn).await?;
        let mut links = list(&mut conn).await?;
        links.retain(|link| scope.link(link));
        let bot = setting_text(&mut conn, keys::BOT_USERNAME).await?;
        let site = match setting_text(&mut conn, keys::PUBLIC_URL).await? {
            Some(site) => Some(site),
            None => ctx
                .core
                .core_settings()
                .public_url
                .as_deref()
                .and_then(clean_text),
        };
        (currency, offset, links, bot, site)
    };
    let today = local_day(now, offset);
    let to = q.to.unwrap_or(today).min(today);
    let all = q.from.is_none_or(|from| from <= first_day());
    let from = if all {
        first_day()
    } else {
        q.from.unwrap_or(to).min(to)
    };
    let (ready, trial_on) = {
        let mut conn = ctx.store.conn().await?;
        (
            analytics::ready(&mut conn, currency).await?,
            analytics::sources::trial_on(&mut conn).await?,
        )
    };
    let mut rows: Vec<LinkRow> = links
        .into_iter()
        .map(|mut link| {
            if !with_budget {
                link.budget = None;
            }
            LinkRow {
                param: link.utm().to_param(),
                stats: SourceStat {
                    source_type: "utm".into(),
                    source_key: link.source.clone(),
                    medium: link.medium.clone().unwrap_or_default(),
                    campaign: link.campaign.clone().unwrap_or_default(),
                    ..SourceStat::default()
                },
                launch: None,
                spent: None,
                link,
            }
        })
        .collect();
    if with_budget {
        super::spend::attach(&ctx.store, &mut rows, currency).await?;
    }
    if !ready {
        analytics::build_in_background(ctx.store.clone(), currency);
        let (links, archived) = split(rows);
        return Ok(LinksPage {
            from,
            to,
            all,
            bot,
            site,
            preparing: true,
            trials: trial_on,
            links,
            archived,
            stray: Vec::new(),
        });
    }
    analytics::spans::refresh_if_stale(&ctx.store, currency).await?;
    let blank = rows.clone();
    let found = stats(
        &ctx.store,
        midnight(from, offset),
        bound_after(to, offset),
        now,
        &Filters::default(),
    )
    .await?;
    let mut stray = merge(&mut rows, found);
    stray.retain(|stat| scope.stray(stat));
    if rows.iter().any(LinkRow::costs) {
        let launch = if all {
            rows.clone()
        } else {
            let mut whole = blank;
            let found = stats(
                &ctx.store,
                midnight(first_day(), offset),
                bound_after(today, offset),
                now,
                &Filters::default(),
            )
            .await?;
            merge(&mut whole, found);
            whole
        };
        for (row, whole) in rows.iter_mut().zip(launch) {
            if row.costs() {
                row.launch = Some(whole.stats);
            }
        }
    }
    let trials =
        trial_on || rows.iter().any(|r| r.stats.trials > 0) || stray.iter().any(|s| s.trials > 0);
    let (links, archived) = split(rows);
    Ok(LinksPage {
        from,
        to,
        all,
        bot,
        site,
        preparing: false,
        trials,
        links,
        archived,
        stray,
    })
}

fn split(rows: Vec<LinkRow>) -> (Vec<LinkRow>, Vec<LinkRow>) {
    rows.into_iter().partition(|r| r.link.archived_at.is_none())
}

pub const MONEY_FIELDS: [&str; 2] = ["revenue", "revenue_all"];

pub async fn links_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(q): Query<LinksQuery>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Utm)?;
    let now = {
        let mut conn = ctx.store.conn().await?;
        crate::catalog::db_now(&mut conn).await?
    };
    let sums = admin.sees_utm_sums();
    let mut value = json_value(&page_for(&ctx, &q, now, sums, admin.utm_scope()).await?)?;
    if !sums {
        for key in ["links", "archived"] {
            if let Some(links) = value.get_mut(key).and_then(|l| l.as_array_mut()) {
                for link in links {
                    drop_fields(link.get_mut("stats"), &MONEY_FIELDS);
                    drop_fields(Some(link), &["launch", "spent"]);
                    drop_fields(link.get_mut("link"), &["budget"]);
                }
            }
        }
        drop_fields(value.get_mut("stray"), &MONEY_FIELDS);
    }
    Ok(Json(value))
}

pub async fn campaigns_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(q): Query<LinksQuery>,
) -> Result<Response, WebError> {
    admin.require(Permission::Utm)?;
    let now = {
        let mut conn = ctx.store.conn().await?;
        crate::catalog::db_now(&mut conn).await?
    };
    let page = page_for(&ctx, &q, now, false, admin.utm_scope()).await?;
    if page.preparing {
        return Err(bad("analytics.preparing", analytics::PREPARING));
    }
    let name = if page.all {
        format!("utm-{}.xlsx", page.to)
    } else {
        format!("utm-{}-{}.xlsx", page.from, page.to)
    };
    let found: Vec<SourceStat> = page
        .links
        .into_iter()
        .chain(page.archived)
        .map(|row| row.stats)
        .chain(page.stray)
        .collect();
    analytics::workbook_response(&campaigns::rows(&found), &name)
}

fn budget_of(admin: &Admin, input: &LinkInput, currency: Currency) -> Option<Option<Money>> {
    if !admin.sees_money() {
        return None;
    }
    input
        .budget
        .map(|minor| minor.map(|m| Money::new(m, currency)))
}

fn hide_budget(admin: &Admin, mut link: UtmLink) -> UtmLink {
    if !admin.sees_money() {
        link.budget = None;
    }
    link
}

pub async fn create_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(input): Json<LinkInput>,
) -> Result<Json<UtmLink>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()?;
    let (title, utm) = check(&input)?;
    let mut conn = ctx.store.conn().await?;
    if by_tags(&mut conn, &utm)
        .await?
        .is_some_and(|l| l.content == utm.content && l.term == utm.term)
    {
        return Err(bad("utm.exists", "Ссылка с такими метками уже есть"));
    }
    let currency = installation_currency(&mut conn).await?;
    let budget = budget_of(&admin, &input, currency).flatten();
    let link: Record = sqlx::query_as(&format!(
        "INSERT INTO utm_links (title, source, medium, campaign, content, term, created_by, budget_minor, budget_currency) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING {COLUMNS}"
    ))
    .bind(&title)
    .bind(&utm.source)
    .bind(&utm.medium)
    .bind(&utm.campaign)
    .bind(&utm.content)
    .bind(&utm.term)
    .bind(admin.0.admin_id.0)
    .bind(budget.map(|b| b.minor))
    .bind(budget.map(|b| b.currency.code()))
    .fetch_one(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(Json(hide_budget(&admin, link.into())))
}

pub async fn update_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(input): Json<LinkInput>,
) -> Result<Json<UtmLink>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()?;
    let (title, utm) = check(&input)?;
    let mut conn = ctx.store.conn().await?;
    if let Some(other) = by_tags(&mut conn, &utm).await?
        && other.id != id
        && other.content == utm.content
        && other.term == utm.term
    {
        return Err(bad("utm.exists", "Ссылка с такими метками уже есть"));
    }
    let currency = installation_currency(&mut conn).await?;
    let budget = budget_of(&admin, &input, currency);
    let link: Option<Record> = sqlx::query_as(&format!(
        "UPDATE utm_links SET title = $2, source = $3, medium = $4, campaign = $5, content = $6, term = $7, \
           budget_minor = CASE WHEN $8 THEN $9 ELSE budget_minor END, \
           budget_currency = CASE WHEN $8 THEN $10 ELSE budget_currency END \
         WHERE id = $1 AND archived_at IS NULL RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(&title)
    .bind(&utm.source)
    .bind(&utm.medium)
    .bind(&utm.campaign)
    .bind(&utm.content)
    .bind(&utm.term)
    .bind(budget.is_some())
    .bind(budget.flatten().map(|b| b.minor))
    .bind(budget.flatten().map(|b| b.currency.code()))
    .fetch_optional(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    link.map(|l| Json(hide_budget(&admin, l.into())))
        .ok_or_else(|| {
            WebError::new(
                axum::http::StatusCode::NOT_FOUND,
                "utm.not_found",
                "Ссылки нет",
            )
        })
}

pub async fn archive_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()?;
    let mut conn = ctx.store.conn().await?;
    let done = sqlx::query(
        "UPDATE utm_links SET archived_at = now() WHERE id = $1 AND archived_at IS NULL",
    )
    .bind(id)
    .execute(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(Json(
        serde_json::json!({ "archived": done.rows_affected() > 0 }),
    ))
}

fn not_found() -> WebError {
    WebError::new(
        axum::http::StatusCode::NOT_FOUND,
        "utm.not_found",
        "Ссылки нет",
    )
}

pub async fn restore_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()?;
    let mut conn = ctx.store.conn().await?;
    let link = one(&mut conn, id).await?.ok_or_else(not_found)?;
    if link.archived_at.is_none() {
        return Ok(Json(serde_json::json!({ "restored": false })));
    }
    if let Some(other) = by_tags(&mut conn, &link.utm()).await?
        && other.content == link.content
        && other.term == link.term
    {
        return Err(bad(
            "utm.exists",
            &format!(
                "Ссылка с такими метками уже есть: «{}». Уберите её в архив или измените метки, потом верните эту",
                other.title
            ),
        ));
    }
    let done = sqlx::query(
        "UPDATE utm_links SET archived_at = NULL WHERE id = $1 AND archived_at IS NOT NULL",
    )
    .bind(id)
    .execute(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(Json(
        serde_json::json!({ "restored": done.rows_affected() > 0 }),
    ))
}

pub async fn purge_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()?;
    let mut tx = ctx.store.begin().await?;
    let link = one(&mut tx, id).await?.ok_or_else(not_found)?;
    if link.archived_at.is_none() {
        return Err(bad(
            "utm.active",
            "Удалить совсем можно только ссылку из архива",
        ));
    }
    let done = sqlx::query("DELETE FROM utm_links WHERE id = $1 AND archived_at IS NOT NULL")
        .bind(id)
        .execute(tx.conn())
        .await
        .map_err(sn_store::StoreError::from)?;
    sqlx::query(
        "UPDATE admins SET utm_links = array_remove(utm_links, $1) WHERE $1 = ANY (utm_links)",
    )
    .bind(id)
    .execute(tx.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({ "deleted": done.rows_affected() > 0 }),
    ))
}
