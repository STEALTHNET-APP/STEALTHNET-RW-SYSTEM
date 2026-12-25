use super::labels;
use super::nodes::Outage;
use super::query::local_day;
use crate::catalog::broadcast::auto::Trigger;
use crate::catalog::broadcast::{Audience, AudienceNames};
use crate::catalog::installation_currency;
use crate::catalog::web::{Admin, WebError};
use crate::context::{ModuleContext, PaymentTitle};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Json, Router};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sn_domain::access::Permission;
use sn_domain::format::{group_digits, plural_ru};
use sn_domain::ids::{CategoryId, TariffId};
use sn_domain::till::Shop;
use sn_store::{ActorKind, AuditEntry, Db, StoreResult};
use std::collections::{BTreeMap, HashMap};

pub const TEXT_MAX: usize = 120;
pub const ENTITY: &str = "analytics_mark";
const MARKS_MAX: usize = 400;
const OWN_MAX: i64 = 1000;
const NODE_MINUTES: i64 = 15;
const NODES_SHOWN: usize = 3;
const AUDIENCE_MAX: usize = 70;
const STAMP: &str = "%d.%m.%Y %H:%M";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    Own,
    Broadcast,
    Price,
    Promotion,
    Payments,
    Nodes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mark {
    pub day: NaiveDate,
    pub kind: MarkKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Marks {
    pub marks: Vec<Mark>,
    pub can_edit: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Dates {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MarkInput {
    pub day: NaiveDate,
    pub text: String,
}

fn mark(day: NaiveDate, kind: MarkKind, text: String) -> Mark {
    Mark {
        day,
        kind,
        text,
        id: None,
    }
}

fn cut(raw: &str, max: usize) -> String {
    if raw.chars().count() <= max {
        return raw.to_string();
    }
    let short: String = raw.chars().take(max).collect();
    format!("{}…", short.trim_end())
}

fn span(span: Duration) -> String {
    let minutes = ((span.num_seconds() + 30) / 60).max(1);
    let (days, hours, left) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    match (days, hours, left) {
        (0, 0, m) => format!("{m}\u{a0}мин"),
        (0, h, 0) => format!("{h}\u{a0}ч"),
        (0, h, m) => format!("{h}\u{a0}ч\u{a0}{m}\u{a0}мин"),
        (d, 0, _) => format!("{d}\u{a0}дн"),
        (d, h, _) => format!("{d}\u{a0}дн\u{a0}{h}\u{a0}ч"),
    }
}

pub fn node_marks(outages: &[Outage], offset: FixedOffset, now: DateTime<Utc>) -> Vec<Mark> {
    let mut days: BTreeMap<NaiveDate, BTreeMap<&str, (Duration, bool)>> = BTreeMap::new();
    for outage in outages {
        let lasted = outage.ended_at.unwrap_or(now) - outage.started_at;
        if lasted < Duration::minutes(NODE_MINUTES) {
            continue;
        }
        let node = days
            .entry(local_day(outage.started_at, offset))
            .or_default()
            .entry(outage.name.as_str())
            .or_insert((Duration::zero(), false));
        node.0 += lasted;
        node.1 |= outage.ended_at.is_none();
    }
    days.into_iter()
        .map(|(day, nodes)| {
            let longest = nodes
                .values()
                .map(|n| n.0)
                .max()
                .unwrap_or(Duration::zero());
            let going = nodes.values().any(|n| n.1);
            let text = match nodes.keys().collect::<Vec<_>>().as_slice() {
                [name] if going => format!("Нода {name} не работает, уже {}", span(longest)),
                [name] => format!("Нода {name} не работала {}", span(longest)),
                names => {
                    let shown: Vec<&str> = names.iter().take(NODES_SHOWN).map(|n| **n).collect();
                    let more = match names.len().saturating_sub(NODES_SHOWN) {
                        0 => String::new(),
                        n => format!(" и ещё {n}"),
                    };
                    format!(
                        "Не работали {}\u{a0}{}: {}{more}. Дольше всего — {}",
                        names.len(),
                        plural_ru(names.len() as u64, "нода", "ноды", "нод"),
                        shown.join(", "),
                        span(longest)
                    )
                }
            };
            mark(day, MarkKind::Nodes, text)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub percent: i64,
    pub starts: NaiveDateTime,
    pub ends: NaiveDateTime,
    pub enabled: bool,
}

pub type Change = (NaiveDateTime, Option<Spec>);

pub fn promotion_marks(changes: &[Change], now: NaiveDateTime) -> Vec<Mark> {
    let mut windows: Vec<(NaiveDateTime, NaiveDateTime, &Spec)> = Vec::new();
    for (i, (since, spec)) in changes.iter().enumerate() {
        let Some(spec) = spec.as_ref().filter(|s| s.enabled) else {
            continue;
        };
        let until = changes.get(i + 1).map_or(NaiveDateTime::MAX, |c| c.0);
        let (start, end) = (spec.starts.max(*since), spec.ends.min(until));
        if start >= end {
            continue;
        }
        match windows.last_mut() {
            Some(last) if last.1 == start => {
                last.1 = end;
                last.2 = spec;
            }
            _ => windows.push((start, end, spec)),
        }
    }
    let mut out = Vec::new();
    for (start, end, spec) in windows {
        if start <= now {
            out.push(mark(
                start.date(),
                MarkKind::Promotion,
                format!("Началась акция «{}»: −{}\u{a0}%", spec.name, spec.percent),
            ));
        }
        if end <= now {
            out.push(mark(
                end.date(),
                MarkKind::Promotion,
                format!("Закончилась акция «{}»", spec.name),
            ));
        }
    }
    out
}

fn stamp(raw: &Value, key: &str) -> Option<NaiveDateTime> {
    let text = raw.get(key)?.as_str()?;
    NaiveDateTime::parse_from_str(text.split(" (").next()?, STAMP).ok()
}

fn spec(details: &Value) -> Option<Spec> {
    Some(Spec {
        name: details.get("name")?.as_str()?.to_string(),
        percent: details.get("percent")?.as_i64()?,
        starts: stamp(details, "starts_at")?,
        ends: stamp(details, "ends_at")?,
        enabled: details.get("enabled")?.as_bool()?,
    })
}

pub fn promotion_change(action: &str, at: NaiveDateTime, details: &Value) -> Option<Change> {
    match action {
        "tariff.promotion_deleted" => Some((at, None)),
        "tariff.promotion_updated" => spec(details.get("to")?).map(|s| (at, Some(s))),
        _ => spec(details).map(|s| (at, Some(s))),
    }
}

pub fn price_text(details: &Value) -> Option<String> {
    let side = |key: &str| details.get(key)?.get("prices")?.as_str();
    let (from, to) = (side("from")?, side("to")?);
    let name = details.get("name")?.as_str()?;
    Some(format!("Цена тарифа «{name}»: было {from}, стало {to}"))
}

pub type RuleEvent = (i64, String, DateTime<Utc>, Value);

pub fn rule_marks(
    events: &[RuleEvent],
    titles: &HashMap<i64, String>,
    offset: FixedOffset,
) -> Vec<Mark> {
    let mut on: HashMap<i64, bool> = HashMap::new();
    let mut out = Vec::new();
    for (id, action, at, details) in events {
        let next = match action.as_str() {
            "broadcast.auto_enabled" => true,
            "broadcast.auto_disabled" | "broadcast.auto_deleted" => false,
            _ => match details.get("enabled").and_then(Value::as_bool) {
                Some(enabled) => enabled,
                None => continue,
            },
        };
        let known = on.insert(*id, next);
        let before = known.unwrap_or(matches!(
            action.as_str(),
            "broadcast.auto_disabled" | "broadcast.auto_deleted"
        ));
        let guessed = known.is_none() && action == "broadcast.auto_updated";
        let silent = known.is_none() && action == "broadcast.auto_deleted";
        if before == next || guessed || silent {
            continue;
        }
        let title = titles
            .get(id)
            .map_or_else(|| format!("№{id}"), |t| format!("«{t}»"));
        out.push(mark(
            local_day(*at, offset),
            MarkKind::Broadcast,
            match next {
                true => format!("Включена авторассылка {title}"),
                false => format!("Выключена авторассылка {title}"),
            },
        ));
    }
    out
}

struct Frame {
    offset: FixedOffset,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    now: DateTime<Utc>,
}

impl Frame {
    fn new(dates: Dates, offset: FixedOffset, now: DateTime<Utc>) -> Frame {
        let at = |day: NaiveDate| {
            day.and_hms_opt(0, 0, 0)
                .and_then(|naive| offset.from_local_datetime(&naive).single())
                .map_or(now, |t| t.with_timezone(&Utc))
        };
        Frame {
            offset,
            start: at(dates.from),
            end: at(dates.to.succ_opt().unwrap_or(dates.to)),
            now,
        }
    }

    fn naive(&self, at: DateTime<Utc>) -> NaiveDateTime {
        at.with_timezone(&self.offset).naive_local()
    }
}

async fn broadcasts(db: &mut impl Db, f: &Frame) -> StoreResult<Vec<Mark>> {
    type Row = (DateTime<Utc>, Value, i32, i32);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT started_at, audience, total, site_total FROM broadcasts \
         WHERE rule_id IS NULL AND started_at >= $1 AND started_at < $2 AND (total > 0 OR site_total > 0) \
         ORDER BY started_at",
    )
    .bind(f.start)
    .bind(f.end)
    .fetch_all(db.conn())
    .await?;
    let mut out = Vec::new();
    if !rows.is_empty() {
        let names = labels::names(db).await?;
        let currency = installation_currency(db).await?;
        let full = AudienceNames {
            tariffs: names
                .tariffs
                .iter()
                .map(|(id, name)| (TariffId(*id), name.clone()))
                .collect(),
            categories: names
                .categories
                .iter()
                .map(|(id, name)| (CategoryId(*id), name.clone()))
                .collect(),
            currency,
        };
        for (at, audience, total, site) in rows {
            let who = serde_json::from_value::<Audience>(audience)
                .map(|a| {
                    let tariff = a.tariff().and_then(|id| names.tariffs.get(&id.0));
                    a.describe(tariff.map(String::as_str), Some(&full))
                })
                .unwrap_or_else(|_| "Клиенты".into());
            let who = lower_first(&cut(&who, AUDIENCE_MAX));
            let text = if total > 0 {
                let n = u64::try_from(total).unwrap_or(0);
                format!(
                    "Рассылка на {}\u{a0}{}: {who}",
                    group_digits(n),
                    plural_ru(n, "получателя", "получателей", "получателей"),
                )
            } else {
                let n = u64::try_from(site).unwrap_or(0);
                format!(
                    "Рассылка на сайте, {}\u{a0}{}: {who}",
                    group_digits(n),
                    plural_ru(n, "клиент", "клиента", "клиентов"),
                )
            };
            out.push(mark(local_day(at, f.offset), MarkKind::Broadcast, text));
        }
    }
    let events: Vec<RuleEvent> = sqlx::query_as(
        "SELECT entity_id, action, created_at, details FROM audit_log \
         WHERE action IN ('broadcast.auto_created', 'broadcast.auto_updated', 'broadcast.auto_enabled', \
           'broadcast.auto_disabled', 'broadcast.auto_deleted') AND entity_id IS NOT NULL AND created_at < $1 ORDER BY id",
    )
    .bind(f.end)
    .fetch_all(db.conn())
    .await?;
    if !events.is_empty() {
        let rules: Vec<(i64, String)> = sqlx::query_as("SELECT id, trigger FROM auto_broadcasts")
            .fetch_all(db.conn())
            .await?;
        let titles = rules
            .into_iter()
            .map(|(id, raw)| {
                let title = Trigger::parse(&raw).map(|t| t.title().to_string());
                (id, title.unwrap_or(raw))
            })
            .collect();
        out.extend(rule_marks(&events, &titles, f.offset));
    }
    Ok(out)
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

async fn prices(db: &mut impl Db, f: &Frame) -> StoreResult<Vec<Mark>> {
    let rows: Vec<(DateTime<Utc>, Value)> = sqlx::query_as(
        "SELECT created_at, details FROM audit_log WHERE action = 'tariff.update' \
         AND created_at >= $1 AND created_at < $2 AND details ? 'from' ORDER BY id",
    )
    .bind(f.start)
    .bind(f.end)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .iter()
        .filter_map(|(at, details)| {
            let text = price_text(details)?;
            Some(mark(local_day(*at, f.offset), MarkKind::Price, text))
        })
        .collect())
}

async fn promotions(db: &mut impl Db, f: &Frame) -> StoreResult<Vec<Mark>> {
    let events: Vec<RuleEvent> = sqlx::query_as(
        "SELECT entity_id, action, created_at, details FROM audit_log \
         WHERE action IN ('tariff.promotion_created', 'tariff.promotion_updated', 'tariff.promotion_enabled', \
           'tariff.promotion_disabled', 'tariff.promotion_deleted') AND entity_id IS NOT NULL ORDER BY id",
    )
    .fetch_all(db.conn())
    .await?;
    type Kept = (i64, String, i16, DateTime<Utc>, DateTime<Utc>, bool);
    let kept: Vec<Kept> = sqlx::query_as(
        "SELECT id, name, percent, starts_at, ends_at, enabled FROM tariff_promotions ORDER BY id",
    )
    .fetch_all(db.conn())
    .await?;
    let mut by_id: BTreeMap<i64, Vec<Change>> = BTreeMap::new();
    for (id, action, at, details) in &events {
        if let Some((at, spec)) = promotion_change(action, f.naive(*at), details) {
            let changes = by_id.entry(*id).or_default();
            let cleared = changes.is_empty() && action == "tariff.promotion_updated";
            changes.push((if cleared { NaiveDateTime::MIN } else { at }, spec));
        }
    }
    for (id, name, percent, starts, ends, enabled) in kept {
        by_id.entry(id).or_insert_with(|| {
            vec![(
                NaiveDateTime::MIN,
                Some(Spec {
                    name,
                    percent: i64::from(percent),
                    starts: f.naive(starts),
                    ends: f.naive(ends),
                    enabled,
                }),
            )]
        });
    }
    Ok(by_id
        .values()
        .flat_map(|changes| promotion_marks(changes, f.naive(f.now)))
        .collect())
}

async fn payment_outages(
    db: &mut impl Db,
    f: &Frame,
    titles: &[PaymentTitle],
) -> StoreResult<Vec<Mark>> {
    type Row = (String, DateTime<Utc>, Option<DateTime<Utc>>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT provider, started_at, ended_at FROM payment_outages \
         WHERE started_at >= $1 AND started_at < $2 ORDER BY started_at",
    )
    .bind(f.start)
    .bind(f.end)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(provider, start, end)| {
            let shop = Shop::parse_key(&provider);
            let name = shop.till.named(&labels::provider(titles, shop.provider));
            let text = match end {
                Some(end) => format!("Сбой оплат через {name}: {}", span(end - start)),
                None => format!("Сбой оплат через {name}, идёт {}", span(f.now - start)),
            };
            mark(local_day(start, f.offset), MarkKind::Payments, text)
        })
        .collect())
}

async fn nodes(db: &mut impl Db, f: &Frame) -> StoreResult<Vec<Mark>> {
    let events = super::nodes::events_between(db, f.start, f.now).await?;
    let found: Vec<Outage> = super::nodes::pair(HashMap::new(), events)
        .into_iter()
        .filter(|o| o.started_at < f.end)
        .collect();
    Ok(node_marks(&found, f.offset, f.now))
}

async fn own(db: &mut impl Db, dates: Dates) -> StoreResult<Vec<Mark>> {
    let rows: Vec<(i64, NaiveDate, String)> = sqlx::query_as(
        "SELECT id, day, text FROM analytics_marks WHERE day >= $1 AND day <= $2 ORDER BY day, id",
    )
    .bind(dates.from)
    .bind(dates.to)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, day, text)| Mark {
            day,
            kind: MarkKind::Own,
            text,
            id: Some(id),
        })
        .collect())
}

pub async fn marks(
    db: &mut impl Db,
    titles: &[PaymentTitle],
    can: impl Fn(Permission) -> bool,
    dates: Dates,
    now: DateTime<Utc>,
) -> StoreResult<Marks> {
    let offset = super::offset(db).await?;
    let f = Frame::new(dates, offset, now);
    let mut out = Vec::new();
    if can(Permission::Money) {
        out.extend(own(db, dates).await?);
        out.extend(payment_outages(db, &f, titles).await?);
    }
    if can(Permission::Broadcast) {
        out.extend(broadcasts(db, &f).await?);
    }
    if can(Permission::Tariffs) {
        out.extend(prices(db, &f).await?);
        out.extend(promotions(db, &f).await?);
    }
    if can(Permission::Infrastructure) {
        out.extend(nodes(db, &f).await?);
    }
    out.retain(|m| m.day >= dates.from && m.day <= dates.to);
    out.sort_by(|a, b| (b.day, a.kind).cmp(&(a.day, b.kind)));
    out.truncate(MARKS_MAX);
    Ok(Marks {
        marks: out,
        can_edit: can(Permission::Money),
    })
}

fn checked(input: &MarkInput) -> Result<String, WebError> {
    let text = input.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(WebError::rejected(
            "analytics.mark",
            "Напишите, что произошло",
        ));
    }
    if text.chars().count() > TEXT_MAX {
        return Err(WebError::rejected(
            "analytics.mark",
            format!("Отметка — не длиннее {TEXT_MAX} символов"),
        ));
    }
    Ok(text)
}

fn missing() -> WebError {
    WebError::new(
        StatusCode::NOT_FOUND,
        "analytics.mark",
        "Этой отметки уже нет",
    )
}

fn entry(admin: &Admin, action: &str, id: i64, details: Value) -> AuditEntry {
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0.admin_id.0),
        action: action.into(),
        entity_kind: Some(ENTITY.into()),
        entity_id: Some(id),
        details,
        ip: None,
    }
}

async fn list_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(dates): Query<Dates>,
) -> Result<Json<Marks>, WebError> {
    if !admin.0.can(Permission::Money) && !admin.0.can(Permission::Infrastructure) {
        return Err(WebError::forbidden());
    }
    if dates.from > dates.to || (dates.to - dates.from).num_days() >= super::query::MAX_DAYS {
        return Err(WebError::rejected(
            "analytics.period",
            "Период указан неверно",
        ));
    }
    let now = super::db_now(&ctx).await?;
    let mut conn = ctx.store.conn().await?;
    let titles = ctx.core.payment_titles();
    Ok(Json(
        marks(&mut conn, &titles, |p| admin.0.can(p), dates, now).await?,
    ))
}

async fn create_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(input): Json<MarkInput>,
) -> Result<Json<Mark>, WebError> {
    admin.require(Permission::Money)?;
    let text = checked(&input)?;
    let mut tx = ctx.store.begin().await?;
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM analytics_marks")
        .fetch_one(tx.conn())
        .await
        .map_err(sn_store::StoreError::from)?;
    if total >= OWN_MAX {
        return Err(WebError::rejected(
            "analytics.mark",
            format!("Отметок не больше {OWN_MAX}: удалите ненужные"),
        ));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO analytics_marks (day, text, created_by) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(input.day)
    .bind(&text)
    .bind(admin.0.admin_id.0)
    .fetch_one(tx.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    tx.audit()
        .record(&entry(
            &admin,
            "analytics.mark_added",
            id,
            serde_json::json!({ "day": input.day, "text": text }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(Mark {
        day: input.day,
        kind: MarkKind::Own,
        text,
        id: Some(id),
    }))
}

async fn update_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(input): Json<MarkInput>,
) -> Result<Json<Mark>, WebError> {
    admin.require(Permission::Money)?;
    let text = checked(&input)?;
    let mut tx = ctx.store.begin().await?;
    let before: Option<(NaiveDate, String)> =
        sqlx::query_as("SELECT day, text FROM analytics_marks WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(tx.conn())
            .await
            .map_err(sn_store::StoreError::from)?;
    let (day, was) = before.ok_or_else(missing)?;
    sqlx::query("UPDATE analytics_marks SET day = $2, text = $3 WHERE id = $1")
        .bind(id)
        .bind(input.day)
        .bind(&text)
        .execute(tx.conn())
        .await
        .map_err(sn_store::StoreError::from)?;
    tx.audit()
        .record(&entry(
            &admin,
            "analytics.mark_changed",
            id,
            serde_json::json!({
                "from": { "day": day, "text": was },
                "to": { "day": input.day, "text": text },
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(Mark {
        day: input.day,
        kind: MarkKind::Own,
        text,
        id: Some(id),
    }))
}

async fn delete_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<StatusCode, WebError> {
    admin.require(Permission::Money)?;
    let mut tx = ctx.store.begin().await?;
    let gone: Option<(NaiveDate, String)> =
        sqlx::query_as("DELETE FROM analytics_marks WHERE id = $1 RETURNING day, text")
            .bind(id)
            .fetch_optional(tx.conn())
            .await
            .map_err(sn_store::StoreError::from)?;
    let (day, text) = gone.ok_or_else(missing)?;
    tx.audit()
        .record(&entry(
            &admin,
            "analytics.mark_removed",
            id,
            serde_json::json!({ "day": day, "text": text }),
        ))
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub fn routes() -> Router<ModuleContext> {
    use axum::routing::{get, put};
    Router::new()
        .route("/marks", get(list_route).post(create_route))
        .route("/marks/{id}", put(update_route).delete(delete_route))
}
