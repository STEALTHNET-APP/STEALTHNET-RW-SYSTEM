use super::judge::{self, Notice, State};
use super::names;
use crate::context::{DomainOrigin, DomainSighting};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_store::{Db, StoreResult};
use sqlx::types::Json;
use std::collections::BTreeMap;

pub const RUNNING_MAX_MINUTES: i64 = 15;
pub const NOTICE_TTL_HOURS: i64 = 48;
const DAY_SLACK_SECONDS: i64 = 60;
const DETAIL_MAX: usize = 120;
const PROBLEM_MAX: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Source {
    pub origin: DomainOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub name: String,
    pub address: String,
    pub port: u16,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TargetRow {
    pub name: String,
    pub address: String,
    pub port: i32,
    pub manual: bool,
    pub tls: bool,
    pub sources: Json<Vec<Source>>,
    pub seen_at: Option<DateTime<Utc>>,
    pub added_at: DateTime<Utc>,
    pub checked_at: Option<DateTime<Utc>>,
    pub state: String,
    pub not_before: Option<DateTime<Utc>>,
    pub not_after: Option<DateTime<Utc>>,
    pub issuer: Option<String>,
    pub names: Json<Vec<String>>,
    pub problem: Option<String>,
    pub alerted: i16,
    pub notice: Option<String>,
    pub notice_at: Option<DateTime<Utc>>,
}

impl TargetRow {
    pub fn key(&self) -> Key {
        Key {
            name: self.name.clone(),
            address: self.address.clone(),
            port: u16::try_from(self.port).unwrap_or(443),
        }
    }

    pub fn state(&self) -> State {
        State::parse(&self.state)
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RegistrationRow {
    pub domain: String,
    pub checked_at: Option<DateTime<Utc>>,
    pub state: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub registrar: Option<String>,
    pub source: Option<String>,
    pub problem: Option<String>,
    pub alerted: i16,
    pub notice: Option<String>,
    pub notice_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Round {
    pub started_at: Option<DateTime<Utc>>,
    pub checked_at: Option<DateTime<Utc>>,
    pub requested_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
}

impl Round {
    pub fn running(&self, now: DateTime<Utc>) -> bool {
        self.started_at.is_some_and(|started| {
            self.checked_at.is_none_or(|checked| started > checked)
                && now - started < Duration::minutes(RUNNING_MAX_MINUTES)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Hidden {
    pub name: String,
    pub hidden_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub key: Key,
    pub state: State,
    pub not_before: Option<DateTime<Utc>>,
    pub not_after: Option<DateTime<Utc>>,
    pub issuer: Option<String>,
    pub names: Vec<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Looked {
    pub domain: String,
    pub state: State,
    pub expires_at: Option<DateTime<Utc>>,
    pub registrar: Option<String>,
    pub source: Option<&'static str>,
    pub problem: Option<String>,
}

fn short(raw: &str, max: usize) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(max).collect()
}

pub fn merge(found: &[DomainSighting]) -> BTreeMap<Key, (bool, Vec<Source>)> {
    let mut out: BTreeMap<Key, (bool, Vec<Source>)> = BTreeMap::new();
    for sighting in found {
        let address = sighting
            .address
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .filter(|a| !a.is_empty() && *a != sighting.name)
            .unwrap_or_default();
        let key = Key {
            name: sighting.name.clone(),
            address,
            port: sighting.port,
        };
        let source = Source {
            origin: sighting.origin,
            detail: sighting
                .detail
                .as_deref()
                .map(|d| short(d, DETAIL_MAX))
                .filter(|d| !d.is_empty()),
        };
        let entry = out.entry(key).or_insert((false, Vec::new()));
        entry.0 |= sighting.tls;
        if !entry.1.contains(&source) {
            entry.1.push(source);
        }
    }
    for (_, sources) in out.values_mut() {
        sources.sort();
    }
    out
}

pub async fn round(db: &mut impl Db) -> StoreResult<Round> {
    Ok(sqlx::query_as(
        "SELECT started_at, checked_at, requested_at, problem FROM domain_round WHERE id = 1",
    )
    .fetch_optional(db.conn())
    .await?
    .unwrap_or_default())
}

pub async fn claim(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<bool> {
    sqlx::query("INSERT INTO domain_round (id) VALUES (1) ON CONFLICT (id) DO NOTHING")
        .execute(db.conn())
        .await?;
    let due = now - Duration::days(1) + Duration::seconds(DAY_SLACK_SECONDS);
    let stale = now - Duration::minutes(RUNNING_MAX_MINUTES);
    let claimed: Option<i16> = sqlx::query_scalar(
        "UPDATE domain_round SET started_at = $1 WHERE id = 1 \
         AND (started_at IS NULL OR checked_at >= started_at OR started_at < $3) \
         AND (checked_at IS NULL OR checked_at <= $2 OR requested_at > checked_at) \
         RETURNING id",
    )
    .bind(now)
    .bind(due)
    .bind(stale)
    .fetch_optional(db.conn())
    .await?;
    Ok(claimed.is_some())
}

pub async fn request(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO domain_round (id, requested_at) VALUES (1, $1) \
         ON CONFLICT (id) DO UPDATE SET requested_at = $1",
    )
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn finish(
    db: &mut impl Db,
    started: DateTime<Utc>,
    problem: Option<&str>,
) -> StoreResult<()> {
    sqlx::query("UPDATE domain_round SET checked_at = $1, problem = $2 WHERE id = 1")
        .bind(started)
        .bind(problem.map(|p| short(p, PROBLEM_MAX * 2)))
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn sync(
    db: &mut impl Db,
    found: &[DomainSighting],
    complete: bool,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    for (key, (tls, sources)) in merge(found) {
        sqlx::query(
            "INSERT INTO domain_targets (name, address, port, tls, sources, seen_at) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (name, address, port) DO UPDATE SET \
             tls = EXCLUDED.tls OR domain_targets.manual, sources = EXCLUDED.sources, \
             seen_at = EXCLUDED.seen_at",
        )
        .bind(&key.name)
        .bind(&key.address)
        .bind(i32::from(key.port))
        .bind(tls)
        .bind(Json(&sources))
        .bind(now)
        .execute(db.conn())
        .await?;
    }
    if complete {
        sqlx::query(
            "DELETE FROM domain_targets WHERE NOT manual AND (seen_at IS NULL OR seen_at < $1)",
        )
        .bind(now)
        .execute(db.conn())
        .await?;
        sqlx::query(
            "UPDATE domain_targets SET sources = '[]'::jsonb, seen_at = NULL \
             WHERE manual AND seen_at IS NOT NULL AND seen_at < $1",
        )
        .bind(now)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

const TARGET_COLUMNS: &str = "t.name, t.address, t.port, t.manual, t.tls, t.sources, t.seen_at, \
     t.added_at, t.checked_at, t.state, t.not_before, t.not_after, t.issuer, t.names, t.problem, \
     t.alerted, t.notice, t.notice_at";

const HIDDEN: &str = "EXISTS (SELECT 1 FROM domain_hidden h \
     WHERE t.name = h.name OR t.name LIKE '%.' || h.name)";

pub async fn targets(db: &mut impl Db) -> StoreResult<Vec<TargetRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {TARGET_COLUMNS} FROM domain_targets t WHERE NOT {HIDDEN} \
         ORDER BY t.name, t.port, t.address"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn hidden_cover(db: &mut impl Db, name: &str) -> StoreResult<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT name FROM domain_hidden WHERE $1 = name OR $1 LIKE '%.' || name \
         ORDER BY length(name) LIMIT 1",
    )
    .bind(name)
    .fetch_optional(db.conn())
    .await?)
}

const REGISTRATION_COLUMNS: &str = "domain, checked_at, state, expires_at, registrar, source, \
     problem, alerted, notice, notice_at";

pub async fn registrations(db: &mut impl Db) -> StoreResult<Vec<RegistrationRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {REGISTRATION_COLUMNS} FROM domain_registrations ORDER BY domain"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn hidden(db: &mut impl Db) -> StoreResult<Vec<Hidden>> {
    Ok(
        sqlx::query_as("SELECT name, hidden_at FROM domain_hidden ORDER BY name")
            .fetch_all(db.conn())
            .await?,
    )
}

fn fresh_notice(
    state: State,
    alerted: i16,
    pending: Option<&str>,
) -> (Option<&'static str>, i16, bool) {
    let (notice, alerted) = judge::decide(state, alerted);
    let pending = pending.and_then(Notice::parse);
    match (notice, pending) {
        (Some(Notice::Fixed), Some(Notice::Worse)) => (None, alerted, false),
        (Some(notice), _) => (Some(notice.as_str()), alerted, true),
        (None, pending) => (pending.map(Notice::as_str), alerted, false),
    }
}

pub async fn save_checks(
    db: &mut impl Db,
    checked: &[Checked],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    for check in checked {
        let row: Option<(i16, Option<String>)> = sqlx::query_as(
            "SELECT alerted, notice FROM domain_targets \
             WHERE name = $1 AND address = $2 AND port = $3 FOR UPDATE",
        )
        .bind(&check.key.name)
        .bind(&check.key.address)
        .bind(i32::from(check.key.port))
        .fetch_optional(db.conn())
        .await?;
        let Some((alerted, pending)) = row else {
            continue;
        };
        let (notice, alerted, fresh) = fresh_notice(check.state, alerted, pending.as_deref());
        let keep = check.state.level().is_none();
        sqlx::query(
            "UPDATE domain_targets SET checked_at = $4, state = $5, \
             not_before = CASE WHEN $11 THEN not_before ELSE $6 END, \
             not_after = CASE WHEN $11 THEN not_after ELSE $7 END, \
             issuer = CASE WHEN $11 THEN issuer ELSE $8 END, \
             names = CASE WHEN $11 THEN names ELSE $9 END, \
             problem = $10, alerted = $12, notice = $13, \
             notice_at = CASE WHEN $14 THEN $4 ELSE notice_at END \
             WHERE name = $1 AND address = $2 AND port = $3",
        )
        .bind(&check.key.name)
        .bind(&check.key.address)
        .bind(i32::from(check.key.port))
        .bind(now)
        .bind(check.state.as_str())
        .bind(check.not_before)
        .bind(check.not_after)
        .bind(check.issuer.as_deref())
        .bind(Json(&check.names))
        .bind(check.problem.as_deref().map(|p| short(p, PROBLEM_MAX)))
        .bind(keep && check.not_after.is_none())
        .bind(alerted)
        .bind(notice)
        .bind(fresh)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn save_registrations(
    db: &mut impl Db,
    looked: &[Looked],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    let domains: Vec<&str> = looked.iter().map(|l| l.domain.as_str()).collect();
    sqlx::query("DELETE FROM domain_registrations WHERE NOT (domain = ANY($1))")
        .bind(&domains)
        .execute(db.conn())
        .await?;
    for item in looked {
        let row: Option<(i16, Option<String>)> = sqlx::query_as(
            "SELECT alerted, notice FROM domain_registrations WHERE domain = $1 FOR UPDATE",
        )
        .bind(&item.domain)
        .fetch_optional(db.conn())
        .await?;
        let (alerted, pending) = row.unwrap_or((0, None));
        let (notice, alerted, fresh) = fresh_notice(item.state, alerted, pending.as_deref());
        let keep = item.state == State::Failed;
        sqlx::query(
            "INSERT INTO domain_registrations \
             (domain, checked_at, state, expires_at, registrar, source, problem, alerted, notice, notice_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, CASE WHEN $10 THEN $2 END) \
             ON CONFLICT (domain) DO UPDATE SET checked_at = EXCLUDED.checked_at, \
             state = EXCLUDED.state, \
             expires_at = CASE WHEN $11 THEN domain_registrations.expires_at ELSE EXCLUDED.expires_at END, \
             registrar = CASE WHEN $11 THEN domain_registrations.registrar ELSE EXCLUDED.registrar END, \
             source = CASE WHEN $11 THEN domain_registrations.source ELSE EXCLUDED.source END, \
             problem = EXCLUDED.problem, alerted = EXCLUDED.alerted, notice = EXCLUDED.notice, \
             notice_at = CASE WHEN $10 THEN EXCLUDED.notice_at ELSE domain_registrations.notice_at END",
        )
        .bind(&item.domain)
        .bind(now)
        .bind(item.state.as_str())
        .bind(item.expires_at)
        .bind(item.registrar.as_deref())
        .bind(item.source)
        .bind(item.problem.as_deref().map(|p| short(p, PROBLEM_MAX)))
        .bind(alerted)
        .bind(notice)
        .bind(fresh)
        .bind(keep)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn add(db: &mut impl Db, name: &str, port: u16, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO domain_targets (name, address, port, manual, tls, added_at) \
         VALUES ($1, '', $2, true, true, $3) \
         ON CONFLICT (name, address, port) DO UPDATE SET manual = true, tls = true",
    )
    .bind(name)
    .bind(i32::from(port))
    .bind(now)
    .execute(db.conn())
    .await?;
    sqlx::query("DELETE FROM domain_hidden WHERE name = $1")
        .bind(name)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn manual_count(db: &mut impl Db) -> StoreResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM domain_targets WHERE manual")
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn remove(db: &mut impl Db, name: &str, port: u16) -> StoreResult<bool> {
    let done = sqlx::query(
        "DELETE FROM domain_targets WHERE name = $1 AND address = '' AND port = $2 \
         AND manual AND seen_at IS NULL",
    )
    .bind(name)
    .bind(i32::from(port))
    .execute(db.conn())
    .await?
    .rows_affected();
    let kept = sqlx::query(
        "UPDATE domain_targets SET manual = false \
         WHERE name = $1 AND address = '' AND port = $2 AND manual",
    )
    .bind(name)
    .bind(i32::from(port))
    .execute(db.conn())
    .await?
    .rows_affected();
    Ok(done + kept > 0)
}

pub async fn hide(
    db: &mut impl Db,
    name: &str,
    by: Option<i64>,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    let added = sqlx::query(
        "INSERT INTO domain_hidden (name, hidden_at, hidden_by) VALUES ($1, $2, $3) \
         ON CONFLICT (name) DO NOTHING",
    )
    .bind(name)
    .bind(now)
    .bind(by)
    .execute(db.conn())
    .await?
    .rows_affected();
    sqlx::query("UPDATE domain_targets SET notice = NULL WHERE name = $1 OR name LIKE '%.' || $1")
        .bind(name)
        .execute(db.conn())
        .await?;
    sqlx::query("DELETE FROM domain_registrations WHERE domain = $1 OR domain LIKE '%.' || $1")
        .bind(name)
        .execute(db.conn())
        .await?;
    Ok(added > 0)
}

pub async fn hidden_count(db: &mut impl Db) -> StoreResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM domain_hidden")
        .fetch_one(db.conn())
        .await?)
}

pub async fn show(db: &mut impl Db, name: &str) -> StoreResult<bool> {
    Ok(sqlx::query("DELETE FROM domain_hidden WHERE name = $1")
        .bind(name)
        .execute(db.conn())
        .await?
        .rows_affected()
        > 0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    Certificate,
    Registration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainNotice {
    pub kind: NoticeKind,
    pub notice: Notice,
    pub name: String,
    pub target: Option<String>,
    pub state: State,
    pub until: Option<DateTime<Utc>>,
    pub by: Option<String>,
    pub problem: Option<String>,
    pub sources: Vec<Source>,
}

fn target_label(row: &TargetRow) -> Option<String> {
    let host = if row.address.is_empty() {
        None
    } else if row.address.contains(':') {
        Some(format!("[{}]", row.address))
    } else {
        Some(names::shown(&row.address))
    };
    match (host, row.port) {
        (None, 443) => None,
        (None, port) => Some(format!("{}:{port}", names::shown(&row.name))),
        (Some(host), port) => Some(format!("{host}:{port}")),
    }
}

pub async fn take_notices(
    db: &mut impl Db,
    send: bool,
    now: DateTime<Utc>,
) -> StoreResult<Vec<DomainNotice>> {
    let fresh_since = now - Duration::hours(NOTICE_TTL_HOURS);
    sqlx::query(&format!(
        "UPDATE domain_targets t SET notice = NULL WHERE t.notice IS NOT NULL AND {HIDDEN}"
    ))
    .execute(db.conn())
    .await?;
    let rows: Vec<TargetRow> = sqlx::query_as(&format!(
        "SELECT {TARGET_COLUMNS} FROM domain_targets t WHERE t.notice IS NOT NULL \
         ORDER BY t.name, t.port, t.address FOR UPDATE SKIP LOCKED"
    ))
    .fetch_all(db.conn())
    .await?;
    let mut out = Vec::new();
    for row in &rows {
        if send
            && row.notice_at.is_some_and(|at| at >= fresh_since)
            && let Some(notice) = row.notice.as_deref().and_then(Notice::parse)
        {
            out.push(DomainNotice {
                kind: NoticeKind::Certificate,
                notice,
                name: names::shown(&row.name),
                target: target_label(row),
                state: row.state(),
                until: row.not_after,
                by: row.issuer.clone(),
                problem: row.problem.clone(),
                sources: row.sources.0.clone(),
            });
        }
        sqlx::query(
            "UPDATE domain_targets SET notice = NULL \
             WHERE name = $1 AND address = $2 AND port = $3",
        )
        .bind(&row.name)
        .bind(&row.address)
        .bind(row.port)
        .execute(db.conn())
        .await?;
    }
    let rows: Vec<RegistrationRow> = sqlx::query_as(&format!(
        "SELECT {REGISTRATION_COLUMNS} FROM domain_registrations \
         WHERE notice IS NOT NULL ORDER BY domain FOR UPDATE SKIP LOCKED"
    ))
    .fetch_all(db.conn())
    .await?;
    for row in &rows {
        if send
            && row.notice_at.is_some_and(|at| at >= fresh_since)
            && let Some(notice) = row.notice.as_deref().and_then(Notice::parse)
        {
            out.push(DomainNotice {
                kind: NoticeKind::Registration,
                notice,
                name: names::shown(&row.domain),
                target: None,
                state: State::parse(&row.state),
                until: row.expires_at,
                by: row.registrar.clone(),
                problem: row.problem.clone(),
                sources: Vec::new(),
            });
        }
        sqlx::query("UPDATE domain_registrations SET notice = NULL WHERE domain = $1")
            .bind(&row.domain)
            .execute(db.conn())
            .await?;
    }
    out.sort_by_key(|n| {
        (
            n.notice == Notice::Fixed,
            -judge::rank(n.state),
            n.until,
            n.name.clone(),
        )
    });
    Ok(out)
}
