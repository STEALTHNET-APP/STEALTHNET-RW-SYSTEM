use super::judge::{self, Assessment, Details, Episode, Found, Kind, Mark, Reason, Watch};
use super::measures::Step;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::Serialize;
use sn_domain::ids::{AdminId, ClientId};
use sn_store::{Db, StoreError, StoreResult, effective_status};
use sqlx::types::Json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use uuid::Uuid;

pub const EPISODE_DAYS: i64 = 30;
pub const STRONG: &str =
    "(e.kind = 'networks' OR (e.kind = 'countries' AND e.details ->> 'over' = 'true'))";
pub const DEVICE_HOURS: i64 = 6;
pub const WARNED_HOURS: i64 = 24;
pub const THRESHOLD_STEP: i32 = 5;
const CLAIM_SLACK_SECONDS: i64 = 20;
const BATCH: usize = 5_000;

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct RoundState {
    pub since: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub nodes: i32,
    pub nodes_silent: i32,
    pub online: i32,
    pub problem: Option<String>,
    pub devices_at: Option<DateTime<Utc>>,
    pub devices_problem: Option<String>,
}

pub async fn round_state(db: &mut impl Db) -> StoreResult<RoundState> {
    Ok(sqlx::query_as(
        "SELECT since, started_at, finished_at, nodes, nodes_silent, online, problem, devices_at, \
             devices_problem FROM antishare_state WHERE id = 1",
    )
    .fetch_optional(db.conn())
    .await?
    .unwrap_or_default())
}

async fn ensure_state(db: &mut impl Db) -> StoreResult<()> {
    sqlx::query("INSERT INTO antishare_state (id) VALUES (1) ON CONFLICT (id) DO NOTHING")
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn claim(db: &mut impl Db, now: DateTime<Utc>, interval: Duration) -> StoreResult<bool> {
    ensure_state(db).await?;
    Ok(sqlx::query(
        "UPDATE antishare_state SET started_at = $1, \
             since = CASE WHEN since IS NULL OR finished_at < $1 - interval '2 days' THEN $1 ELSE since END \
         WHERE id = 1 AND (started_at IS NULL OR started_at <= $2 OR started_at > $1)",
    )
    .bind(now)
    .bind(now - interval + Duration::seconds(CLAIM_SLACK_SECONDS))
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn finish(
    db: &mut impl Db,
    now: DateTime<Utc>,
    nodes: usize,
    silent: usize,
    online: usize,
    problem: Option<&str>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_state SET finished_at = $1, nodes = $2, nodes_silent = $3, online = $4, \
             problem = $5 WHERE id = 1",
    )
    .bind(now)
    .bind(i32::try_from(nodes).unwrap_or(i32::MAX))
    .bind(i32::try_from(silent).unwrap_or(i32::MAX))
    .bind(i32::try_from(online).unwrap_or(i32::MAX))
    .bind(problem)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn fail(db: &mut impl Db, problem: &str) -> StoreResult<()> {
    sqlx::query("UPDATE antishare_state SET problem = $1 WHERE id = 1")
        .bind(problem)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn claim_devices(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<bool> {
    ensure_state(db).await?;
    Ok(sqlx::query(
        "UPDATE antishare_state SET devices_at = $1 WHERE id = 1 \
         AND (devices_at IS NULL OR devices_at <= $2 OR devices_at > $1)",
    )
    .bind(now)
    .bind(now - Duration::hours(DEVICE_HOURS))
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn devices_checked(db: &mut impl Db, problem: Option<&str>) -> StoreResult<()> {
    sqlx::query("UPDATE antishare_state SET devices_problem = $1 WHERE id = 1")
        .bind(problem)
        .execute(db.conn())
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct SubscriberRow {
    id: i64,
    client_id: i64,
    remna_user_id: i64,
    status: Option<String>,
    hwid_limit: Option<i32>,
    device_limit: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subscriber {
    pub id: i64,
    pub client_id: i64,
    pub user: i64,
    pub active: bool,
    pub limit: Option<u32>,
}

pub fn device_limit(remna: Option<i32>, own: Option<i32>) -> Option<u32> {
    let limit = remna.filter(|limit| *limit > 0)?;
    u32::try_from(limit.max(own.unwrap_or(0))).ok()
}

pub async fn subscribers(db: &mut impl Db, users: &[i64]) -> StoreResult<Vec<Subscriber>> {
    let rows: Vec<SubscriberRow> = sqlx::query_as(&format!(
        "SELECT s.id, s.client_id, s.remna_user_id, {status} AS status, s.hwid_limit, s.device_limit \
         FROM subscriptions s JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL \
         WHERE s.remna_user_id = ANY($1) AND s.ended_at IS NULL",
        status = effective_status("s", "now()")
    ))
    .bind(users)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Subscriber {
            id: row.id,
            client_id: row.client_id,
            user: row.remna_user_id,
            active: matches!(row.status.as_deref(), Some("active" | "limited")),
            limit: device_limit(row.hwid_limit, row.device_limit),
        })
        .collect())
}

pub async fn skipped_clients(db: &mut impl Db) -> StoreResult<HashSet<i64>> {
    Ok(sqlx::query_scalar("SELECT client_id FROM antishare_skips")
        .fetch_all(db.conn())
        .await?
        .into_iter()
        .collect())
}

pub async fn quiet(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<HashSet<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT subscription_id FROM antishare_cases WHERE decision = 'dismissed' AND quiet_until > $1",
    )
    .bind(now)
    .fetch_all(db.conn())
    .await?
    .into_iter()
    .collect())
}

pub async fn suspects(db: &mut impl Db) -> StoreResult<HashSet<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT subscription_id FROM antishare_cases \
         WHERE score >= $1 AND (decision IS NULL OR decision IN ('warned', 'measured'))",
    )
    .bind(judge::SUSPECT)
    .fetch_all(db.conn())
    .await?
    .into_iter()
    .collect())
}

pub async fn watches(db: &mut impl Db, fresh: DateTime<Utc>) -> StoreResult<HashMap<i64, Watch>> {
    let rows: Vec<(i64, Json<Watch>)> =
        sqlx::query_as("SELECT subscription_id, state FROM antishare_watch WHERE seen_at >= $1")
            .bind(fresh)
            .fetch_all(db.conn())
            .await?;
    Ok(rows.into_iter().map(|(id, state)| (id, state.0)).collect())
}

fn json_text<T: Serialize>(value: &T) -> StoreResult<String> {
    serde_json::to_string(value).map_err(|err| StoreError::Decode(err.to_string()))
}

pub async fn save_watches(
    db: &mut impl Db,
    watches: &[(i64, Watch)],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    for part in watches.chunks(BATCH) {
        let ids: Vec<i64> = part.iter().map(|(id, _)| *id).collect();
        let states: Vec<String> = part
            .iter()
            .map(|(_, watch)| json_text(watch))
            .collect::<StoreResult<_>>()?;
        sqlx::query(
            "INSERT INTO antishare_watch (subscription_id, state, seen_at) \
             SELECT x.id, x.state::jsonb, $3 FROM unnest($1::bigint[], $2::text[]) AS x (id, state) \
             JOIN subscriptions s ON s.id = x.id \
             ON CONFLICT (subscription_id) DO UPDATE SET state = EXCLUDED.state, seen_at = EXCLUDED.seen_at",
        )
        .bind(&ids)
        .bind(&states)
        .bind(now)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn drop_watches(db: &mut impl Db, ids: &[i64]) -> StoreResult<()> {
    for part in ids.chunks(BATCH) {
        sqlx::query("DELETE FROM antishare_watch WHERE subscription_id = ANY($1)")
            .bind(part)
            .execute(db.conn())
            .await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct EpisodeRow {
    id: i64,
    subscription_id: i64,
    kind: String,
    details: Json<Details>,
    started_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
}

impl EpisodeRow {
    fn read(self) -> Option<(i64, i64, Episode)> {
        Some((
            self.id,
            self.subscription_id,
            Episode {
                kind: Kind::parse(&self.kind)?,
                details: self.details.0,
                started_at: self.started_at,
                ended_at: self.ended_at,
            },
        ))
    }
}

const EPISODE_COLUMNS: &str =
    "e.id, e.subscription_id, e.kind, e.details, e.started_at, e.ended_at";

pub async fn record_episodes(
    db: &mut impl Db,
    found: &[(i64, Found)],
    now: DateTime<Utc>,
    merge: Duration,
) -> StoreResult<()> {
    if found.is_empty() {
        return Ok(());
    }
    let mut ids: Vec<i64> = found.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut latest: HashMap<(i64, Kind), (i64, Episode)> = HashMap::new();
    for part in ids.chunks(BATCH) {
        let rows: Vec<EpisodeRow> = sqlx::query_as(&format!(
            "SELECT DISTINCT ON (e.subscription_id, e.kind) {EPISODE_COLUMNS} FROM antishare_episodes e \
             WHERE e.subscription_id = ANY($1) ORDER BY e.subscription_id, e.kind, e.ended_at DESC, e.id DESC"
        ))
        .bind(part)
        .fetch_all(db.conn())
        .await?;
        for (id, subscription, episode) in rows.into_iter().filter_map(EpisodeRow::read) {
            latest.insert((subscription, episode.kind), (id, episode));
        }
    }
    let (mut kept_ids, mut kept_details) = (Vec::new(), Vec::new());
    let (mut new_ids, mut new_kinds, mut new_details, mut new_starts) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (subscription, item) in found {
        match latest.get(&(*subscription, item.kind)) {
            Some((id, last)) if last.ended_at >= item.since - merge => {
                kept_ids.push(*id);
                kept_details.push(json_text(
                    &last
                        .details
                        .clone()
                        .stronger(item.kind, item.details.clone()),
                )?);
            }
            _ => {
                new_ids.push(*subscription);
                new_kinds.push(item.kind.as_str().to_string());
                new_details.push(json_text(&item.details)?);
                new_starts.push(item.since);
            }
        }
    }
    sqlx::query(
        "UPDATE antishare_episodes e SET ended_at = GREATEST(e.ended_at, $3), details = x.details::jsonb \
         FROM unnest($1::bigint[], $2::text[]) AS x (id, details) WHERE e.id = x.id",
    )
    .bind(&kept_ids)
    .bind(&kept_details)
    .bind(now)
    .execute(db.conn())
    .await?;
    sqlx::query(
        "INSERT INTO antishare_episodes (subscription_id, kind, details, started_at, ended_at) \
         SELECT x.id, x.kind, x.details::jsonb, LEAST(x.since, $5), $5 \
         FROM unnest($1::bigint[], $2::text[], $3::text[], $4::timestamptz[]) AS x (id, kind, details, since) \
         JOIN subscriptions s ON s.id = x.id",
    )
    .bind(&new_ids)
    .bind(&new_kinds)
    .bind(&new_details)
    .bind(&new_starts)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn episodes(
    db: &mut impl Db,
    subscription: i64,
    since: DateTime<Utc>,
) -> StoreResult<Vec<Episode>> {
    Ok(episodes_of(db, &[subscription], since)
        .await?
        .remove(&subscription)
        .unwrap_or_default())
}

async fn episodes_of(
    db: &mut impl Db,
    ids: &[i64],
    since: DateTime<Utc>,
) -> StoreResult<HashMap<i64, Vec<Episode>>> {
    let mut out: HashMap<i64, Vec<Episode>> = HashMap::new();
    for part in ids.chunks(BATCH) {
        let rows: Vec<EpisodeRow> = sqlx::query_as(&format!(
            "SELECT {EPISODE_COLUMNS} FROM antishare_episodes e \
             WHERE e.subscription_id = ANY($1) AND e.ended_at >= $2 ORDER BY e.started_at, e.id"
        ))
        .bind(part)
        .bind(since)
        .fetch_all(db.conn())
        .await?;
        for (_, subscription, episode) in rows.into_iter().filter_map(EpisodeRow::read) {
            out.entry(subscription).or_default().push(episode);
        }
    }
    Ok(out)
}

#[derive(Clone)]
pub struct SeenNow {
    pub subscription_id: i64,
    pub ip: IpAddr,
    pub nodes: Vec<Uuid>,
    pub mark: Mark,
    pub clients: u32,
}

pub async fn record_seen(
    db: &mut impl Db,
    seen: &[SeenNow],
    now: DateTime<Utc>,
    gap: Duration,
) -> StoreResult<()> {
    for part in seen.chunks(BATCH) {
        let ids: Vec<i64> = part.iter().map(|s| s.subscription_id).collect();
        let ips: Vec<String> = part.iter().map(|s| s.ip.to_string()).collect();
        let nodes: Vec<String> = part
            .iter()
            .map(|s| {
                let list: Vec<String> = s.nodes.iter().map(Uuid::to_string).collect();
                format!("{{{}}}", list.join(","))
            })
            .collect();
        let marks: Vec<&str> = part.iter().map(|s| s.mark.as_str()).collect();
        let clients: Vec<i32> = part
            .iter()
            .map(|s| i32::try_from(s.clients).unwrap_or(i32::MAX))
            .collect();
        sqlx::query(
            "WITH x AS ( \
                 SELECT t.id, t.ip::inet AS ip, t.nodes::uuid[] AS nodes, t.mark, t.clients \
                 FROM unnest($1::bigint[], $2::text[], $3::text[], $4::text[], $5::int[]) \
                     AS t (id, ip, nodes, mark, clients) JOIN subscriptions s ON s.id = t.id \
                     JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL), \
             kept AS ( \
                 UPDATE antishare_seen s SET ended_at = $6, mark = x.mark, clients = x.clients, \
                     nodes = CASE WHEN s.nodes @> x.nodes THEN s.nodes ELSE ( \
                         SELECT array_agg(DISTINCT u ORDER BY u) FROM unnest(s.nodes || x.nodes) u) END \
                 FROM x WHERE s.subscription_id = x.id AND s.ip = x.ip AND s.ended_at >= $7 \
                 RETURNING s.subscription_id, s.ip) \
             INSERT INTO antishare_seen (subscription_id, ip, started_at, ended_at, nodes, mark, clients) \
             SELECT x.id, x.ip, $6, $6, x.nodes, x.mark, x.clients FROM x \
             WHERE NOT EXISTS (SELECT 1 FROM kept k WHERE k.subscription_id = x.id AND k.ip = x.ip) \
             ON CONFLICT (subscription_id, ip, started_at) DO NOTHING",
        )
        .bind(&ids)
        .bind(&ips)
        .bind(&nodes)
        .bind(&marks)
        .bind(&clients)
        .bind(now)
        .bind(now - gap)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Warned,
    Dismissed,
    Skipped,
    Measured,
}

impl Decision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Decision::Warned => "warned",
            Decision::Dismissed => "dismissed",
            Decision::Skipped => "skipped",
            Decision::Measured => "measured",
        }
    }

    fn parse(raw: &str) -> Option<Decision> {
        [
            Decision::Warned,
            Decision::Dismissed,
            Decision::Skipped,
            Decision::Measured,
        ]
        .into_iter()
        .find(|d| d.as_str() == raw)
    }
}

#[derive(sqlx::FromRow)]
struct StoredCase {
    subscription_id: i64,
    score: i32,
    first_at: DateTime<Utc>,
    last_at: DateTime<Utc>,
    decision: Option<String>,
    quiet_until: Option<DateTime<Utc>>,
    counted_from: Option<DateTime<Utc>>,
}

fn counted(episodes: &[Episode], from: Option<DateTime<Utc>>) -> Vec<Episode> {
    episodes
        .iter()
        .filter(|e| from.is_none_or(|from| e.ended_at > from))
        .map(|e| Episode {
            started_at: from.map_or(e.started_at, |from| e.started_at.max(from)),
            ..e.clone()
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub struct Refresh {
    pub now: DateTime<Utc>,
    pub current_after: DateTime<Utc>,
    pub offset: FixedOffset,
    pub threshold: i32,
}

struct Update {
    id: i64,
    found: Assessment,
    first_at: DateTime<Utc>,
    last_at: DateTime<Utc>,
    again: bool,
    notice: bool,
}

impl Refresh {
    fn update(&self, id: i64, episodes: &[Episode], case: Option<&StoredCase>) -> Option<Update> {
        let Some(case) = case else {
            let found = judge::assess(episodes, self.now, self.current_after, self.offset);
            return (found.score >= judge::SUSPECT).then(|| Update {
                id,
                first_at: found.first_at.unwrap_or(self.now),
                last_at: found.last_at.unwrap_or(self.now),
                again: false,
                notice: found.score >= self.threshold,
                found,
            });
        };
        let found = judge::assess(
            &counted(episodes, case.counted_from),
            self.now,
            self.current_after,
            self.offset,
        );
        let decision = case.decision.as_deref().and_then(Decision::parse);
        let again = match decision {
            None | Some(Decision::Skipped) => false,
            Some(Decision::Warned | Decision::Dismissed | Decision::Measured) => {
                found.score >= judge::SUSPECT
                    && case.quiet_until.is_none_or(|until| {
                        until <= self.now && found.last_at.is_some_and(|at| at > until)
                    })
            }
        };
        if decision.is_some() && !again {
            return None;
        }
        let before = if again { 0 } else { case.score };
        Some(Update {
            id,
            first_at: found
                .first_at
                .map_or(case.first_at, |at| at.min(case.first_at)),
            last_at: found.last_at.unwrap_or(case.last_at),
            again,
            notice: before < self.threshold && found.score >= self.threshold,
            found,
        })
    }
}

pub async fn refresh_cases(db: &mut impl Db, ids: &[i64], refresh: &Refresh) -> StoreResult<()> {
    for part in ids.chunks(BATCH) {
        let episodes = episodes_of(db, part, refresh.now - Duration::days(EPISODE_DAYS)).await?;
        let stored: Vec<StoredCase> = sqlx::query_as(
            "SELECT subscription_id, score, first_at, last_at, decision, quiet_until, counted_from \
             FROM antishare_cases WHERE subscription_id = ANY($1) FOR UPDATE",
        )
        .bind(part)
        .fetch_all(db.conn())
        .await?;
        let stored: HashMap<i64, StoredCase> =
            stored.into_iter().map(|c| (c.subscription_id, c)).collect();
        let updates: Vec<Update> = part
            .iter()
            .filter_map(|id| {
                let list = episodes.get(id).map(Vec::as_slice).unwrap_or_default();
                refresh.update(*id, list, stored.get(id))
            })
            .collect();
        write_cases(db, &updates, refresh.now).await?;
    }
    Ok(())
}

async fn write_cases(db: &mut impl Db, updates: &[Update], now: DateTime<Utc>) -> StoreResult<()> {
    if updates.is_empty() {
        return Ok(());
    }
    let again: Vec<i64> = updates.iter().filter(|u| u.again).map(|u| u.id).collect();
    if !again.is_empty() {
        sqlx::query(
            "UPDATE antishare_cases SET decision = NULL, decided_at = NULL, decided_by = NULL, \
                 quiet_until = NULL WHERE subscription_id = ANY($1)",
        )
        .bind(&again)
        .execute(db.conn())
        .await?;
    }
    let ids: Vec<i64> = updates.iter().map(|u| u.id).collect();
    let scores: Vec<i32> = updates.iter().map(|u| u.found.score).collect();
    let reasons: Vec<String> = updates
        .iter()
        .map(|u| json_text(&u.found.reasons))
        .collect::<StoreResult<_>>()?;
    let first: Vec<DateTime<Utc>> = updates.iter().map(|u| u.first_at).collect();
    let last: Vec<DateTime<Utc>> = updates.iter().map(|u| u.last_at).collect();
    let current: Vec<Option<DateTime<Utc>>> =
        updates.iter().map(|u| u.found.current_since).collect();
    let times: Vec<i32> = updates.iter().map(|u| u.found.times).collect();
    let notices: Vec<bool> = updates.iter().map(|u| u.notice).collect();
    sqlx::query(
        "INSERT INTO antishare_cases AS c (subscription_id, score, reasons, first_at, last_at, \
             current_since, times, notice_at) \
         SELECT x.id, x.score, x.reasons::jsonb, x.first_at, x.last_at, x.current_since, x.times, \
             CASE WHEN x.notice THEN $9::timestamptz END \
         FROM unnest($1::bigint[], $2::int[], $3::text[], $4::timestamptz[], $5::timestamptz[], \
             $6::timestamptz[], $7::int[], $8::bool[]) \
             AS x (id, score, reasons, first_at, last_at, current_since, times, notice) \
         JOIN subscriptions s ON s.id = x.id \
         ON CONFLICT (subscription_id) DO UPDATE SET score = EXCLUDED.score, reasons = EXCLUDED.reasons, \
             first_at = EXCLUDED.first_at, last_at = EXCLUDED.last_at, \
             current_since = EXCLUDED.current_since, times = EXCLUDED.times, \
             notice_at = COALESCE(EXCLUDED.notice_at, c.notice_at) \
         WHERE (c.score, c.reasons, c.first_at, c.last_at, c.current_since, c.times) IS DISTINCT FROM \
             (EXCLUDED.score, EXCLUDED.reasons, EXCLUDED.first_at, EXCLUDED.last_at, \
              EXCLUDED.current_since, EXCLUDED.times) OR EXCLUDED.notice_at IS NOT NULL",
    )
    .bind(&ids)
    .bind(&scores)
    .bind(&reasons)
    .bind(&first)
    .bind(&last)
    .bind(&current)
    .bind(&times)
    .bind(&notices)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn unfinished(db: &mut impl Db) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT subscription_id FROM antishare_cases \
         WHERE current_since IS NOT NULL AND decision IS NULL",
    )
    .fetch_all(db.conn())
    .await?)
}

pub async fn all_cases(db: &mut impl Db) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT subscription_id FROM antishare_cases WHERE score > 0 AND decision IS NULL",
    )
    .fetch_all(db.conn())
    .await?)
}

pub async fn device_cases(db: &mut impl Db) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT subscription_id FROM antishare_cases \
         WHERE decision IS NULL AND reasons @> '[{\"kind\": \"device\"}]'",
    )
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub subscription_id: i64,
    pub client_id: i64,
    pub score: i32,
    pub reason: Option<String>,
    pub measure: Option<Step>,
    pub until: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct NoticeRow {
    subscription_id: i64,
    client_id: i64,
    score: i32,
    reasons: Json<Vec<Reason>>,
    decision: Option<String>,
    notice_at: DateTime<Utc>,
    step: Option<String>,
    due_at: Option<DateTime<Utc>>,
}

pub async fn take_notices(
    db: &mut impl Db,
    send: bool,
    threshold: i32,
    now: DateTime<Utc>,
) -> StoreResult<Vec<Notice>> {
    let rows: Vec<NoticeRow> = sqlx::query_as(
        "SELECT c.subscription_id, s.client_id, c.score, c.reasons, c.decision, c.notice_at, m.step, m.due_at \
         FROM antishare_cases c JOIN subscriptions s ON s.id = c.subscription_id \
         LEFT JOIN LATERAL (SELECT x.step, x.due_at FROM antishare_measures x \
             WHERE x.subscription_id = c.subscription_id AND x.done_at >= c.notice_at \
             ORDER BY x.id DESC LIMIT 1) m ON true \
         WHERE c.notice_at IS NOT NULL ORDER BY c.score DESC, c.subscription_id \
         LIMIT 500 FOR UPDATE OF c SKIP LOCKED",
    )
    .fetch_all(db.conn())
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.subscription_id).collect();
    sqlx::query("UPDATE antishare_cases SET notice_at = NULL WHERE subscription_id = ANY($1)")
        .bind(&ids)
        .execute(db.conn())
        .await?;
    if !send {
        return Ok(Vec::new());
    }
    let fresh = now - Duration::hours(24);
    Ok(rows
        .into_iter()
        .filter(|r| {
            let decision = r.decision.as_deref().and_then(Decision::parse);
            matches!(decision, None | Some(Decision::Measured))
                && r.score >= threshold
                && r.notice_at >= fresh
        })
        .map(|r| Notice {
            subscription_id: r.subscription_id,
            client_id: r.client_id,
            score: r.score,
            reason: judge::headline(&r.reasons.0).map(|reason| reason.text.clone()),
            measure: r.step.as_deref().and_then(Step::parse),
            until: r.due_at,
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct CaseRow {
    subscription_id: i64,
    client_id: i64,
    score: i32,
    reasons: Json<Vec<Reason>>,
    first_at: DateTime<Utc>,
    last_at: DateTime<Utc>,
    last_from: Option<DateTime<Utc>>,
    current_since: Option<DateTime<Utc>>,
    times: i32,
    decision: Option<String>,
    decided_at: Option<DateTime<Utc>>,
    quiet_until: Option<DateTime<Utc>>,
    warned_at: Option<DateTime<Utc>>,
    dropped_at: Option<DateTime<Utc>>,
    kind: String,
    status: Option<String>,
    expire_at: Option<DateTime<Utc>>,
    tariff: Option<String>,
    hwid_limit: Option<i32>,
    device_limit: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Case {
    pub subscription_id: i64,
    pub client_id: i64,
    pub score: i32,
    pub reasons: Vec<Reason>,
    pub first_at: DateTime<Utc>,
    pub last_at: DateTime<Utc>,
    pub last_from: Option<DateTime<Utc>>,
    pub current_since: Option<DateTime<Utc>>,
    pub times: i32,
    pub decision: Option<Decision>,
    pub decided_at: Option<DateTime<Utc>>,
    pub quiet_until: Option<DateTime<Utc>>,
    pub warned_at: Option<DateTime<Utc>>,
    pub dropped_at: Option<DateTime<Utc>>,
    pub kind: String,
    pub status: Option<String>,
    pub expire_at: Option<DateTime<Utc>>,
    pub tariff: Option<String>,
    pub limit: Option<u32>,
}

impl From<CaseRow> for Case {
    fn from(row: CaseRow) -> Self {
        Case {
            subscription_id: row.subscription_id,
            client_id: row.client_id,
            score: row.score,
            reasons: row.reasons.0,
            first_at: row.first_at,
            last_at: row.last_at,
            last_from: row.last_from,
            current_since: row.current_since,
            times: row.times,
            decision: row.decision.as_deref().and_then(Decision::parse),
            decided_at: row.decided_at,
            quiet_until: row.quiet_until,
            warned_at: row.warned_at,
            dropped_at: row.dropped_at,
            kind: row.kind,
            status: row.status,
            expire_at: row.expire_at,
            tariff: row.tariff,
            limit: device_limit(row.hwid_limit, row.device_limit),
        }
    }
}

fn case_sql(tail: &str) -> String {
    format!(
        "SELECT c.subscription_id, s.client_id, c.score, c.reasons, c.first_at, c.last_at, c.current_since, \
             (SELECT e.started_at FROM antishare_episodes e WHERE e.subscription_id = c.subscription_id \
                 AND e.ended_at <= c.last_at ORDER BY e.ended_at DESC, e.started_at LIMIT 1) AS last_from, \
             c.times, c.decision, c.decided_at, c.quiet_until, c.warned_at, c.dropped_at, s.kind, \
             {status} AS status, s.expire_at, t.name AS tariff, s.hwid_limit, s.device_limit \
         FROM antishare_cases c JOIN subscriptions s ON s.id = c.subscription_id AND s.ended_at IS NULL \
         JOIN clients k ON k.id = s.client_id AND k.deleted_at IS NULL \
         LEFT JOIN tariffs t ON t.id = s.tariff_id {tail}",
        status = effective_status("s", "now()")
    )
}

const OPEN: &str = "c.decision IS NULL AND c.score >= $1";
const DONE: &str = "c.decision IS NOT NULL AND $1 IS NOT NULL";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Open,
    Done,
}

pub async fn cases(
    db: &mut impl Db,
    filter: Filter,
    threshold: i32,
    limit: i64,
    offset: i64,
) -> StoreResult<Vec<Case>> {
    let tail = match filter {
        Filter::Open => format!(
            "WHERE {OPEN} ORDER BY c.score DESC, c.last_at DESC, c.subscription_id LIMIT $2 OFFSET $3"
        ),
        Filter::Done => format!(
            "WHERE {DONE} ORDER BY c.decided_at DESC NULLS LAST, c.subscription_id LIMIT $2 OFFSET $3"
        ),
    };
    let rows: Vec<CaseRow> = sqlx::query_as(&case_sql(&tail))
        .bind(threshold)
        .bind(limit)
        .bind(offset)
        .fetch_all(db.conn())
        .await?;
    Ok(rows.into_iter().map(Case::from).collect())
}

pub async fn case_counts(db: &mut impl Db, threshold: i32) -> StoreResult<(i64, i64)> {
    Ok(sqlx::query_as(&format!(
        "SELECT count(*) FILTER (WHERE {OPEN}), count(*) FILTER (WHERE {DONE}) \
         FROM antishare_cases c JOIN subscriptions s ON s.id = c.subscription_id AND s.ended_at IS NULL \
         JOIN clients k ON k.id = s.client_id AND k.deleted_at IS NULL"
    ))
    .bind(threshold)
    .fetch_one(db.conn())
    .await?)
}

pub async fn case(db: &mut impl Db, subscription: i64) -> StoreResult<Option<Case>> {
    let row: Option<CaseRow> = sqlx::query_as(&case_sql("WHERE c.subscription_id = $1"))
        .bind(subscription)
        .fetch_optional(db.conn())
        .await?;
    Ok(row.map(Case::from))
}

pub async fn client_cases(
    db: &mut impl Db,
    client: ClientId,
    threshold: i32,
) -> StoreResult<Vec<Case>> {
    let rows: Vec<CaseRow> = sqlx::query_as(&case_sql(&format!(
        "WHERE {OPEN} AND s.client_id = $2 ORDER BY c.score DESC, c.subscription_id"
    )))
    .bind(threshold)
    .bind(client.0)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(Case::from).collect())
}

pub async fn cases_of(db: &mut impl Db, client: i64) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT c.subscription_id FROM antishare_cases c \
         JOIN subscriptions s ON s.id = c.subscription_id \
         WHERE s.client_id = $1 ORDER BY c.subscription_id",
    )
    .bind(client)
    .fetch_all(db.conn())
    .await?)
}

pub async fn settle(
    db: &mut impl Db,
    subscription: i64,
    step: Step,
    quiet_until: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_cases SET decision = 'measured', decided_at = $3, decided_by = NULL, \
             quiet_until = $4, current_since = NULL, \
             warned_at = CASE WHEN $2 = 'warn' THEN $3 ELSE warned_at END, \
             dropped_at = CASE WHEN $2 = 'drop' THEN $3 ELSE dropped_at END, \
             notice_at = COALESCE(notice_at, $3) \
         WHERE subscription_id = $1 AND (decision IS NULL OR decision = 'measured')",
    )
    .bind(subscription)
    .bind(step.as_str())
    .bind(now)
    .bind(quiet_until)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn decide(
    db: &mut impl Db,
    subscription: i64,
    decision: Decision,
    quiet_until: Option<DateTime<Utc>>,
    admin: AdminId,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_cases SET decision = $2, decided_at = $3, decided_by = $4, quiet_until = $5, \
             counted_from = CASE WHEN $2 = 'dismissed' THEN $5 ELSE counted_from END, \
             warned_at = CASE WHEN $2 = 'warned' THEN $3 ELSE warned_at END, notice_at = NULL, \
             current_since = NULL \
         WHERE subscription_id = $1",
    )
    .bind(subscription)
    .bind(decision.as_str())
    .bind(now)
    .bind(admin.0)
    .bind(quiet_until)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn reopen(db: &mut impl Db, subscription: i64) -> StoreResult<()> {
    sqlx::query(
        "UPDATE antishare_cases SET decision = NULL, decided_at = NULL, decided_by = NULL, \
             quiet_until = NULL, counted_from = NULL WHERE subscription_id = $1",
    )
    .bind(subscription)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn dropped(db: &mut impl Db, subscription: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query("UPDATE antishare_cases SET dropped_at = $2 WHERE subscription_id = $1")
        .bind(subscription)
        .bind(now)
        .execute(db.conn())
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct SeenRow {
    ip: String,
    started_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
    nodes: Vec<Uuid>,
    mark: String,
    clients: i32,
}

#[derive(Clone)]
pub struct Seen {
    pub ip: IpAddr,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub nodes: Vec<Uuid>,
    pub mark: Mark,
    pub clients: u32,
}

pub async fn seen(
    db: &mut impl Db,
    subscription: i64,
    since: DateTime<Utc>,
) -> StoreResult<Vec<Seen>> {
    let rows: Vec<SeenRow> = sqlx::query_as(
        "SELECT host(ip) AS ip, GREATEST(started_at, $2) AS started_at, ended_at, nodes, mark, clients \
         FROM antishare_seen WHERE subscription_id = $1 AND ended_at >= $2 \
         ORDER BY ended_at DESC, ip LIMIT 5000",
    )
    .bind(subscription)
    .bind(since)
    .fetch_all(db.conn())
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(Seen {
                ip: row.ip.parse().map_err(|_| {
                    StoreError::Decode("antishare_seen.ip: адрес не читается".into())
                })?,
                started_at: row.started_at,
                ended_at: row.ended_at,
                nodes: row.nodes,
                mark: Mark::parse(&row.mark),
                clients: u32::try_from(row.clients).unwrap_or(0),
            })
        })
        .collect()
}

pub async fn node_names(db: &mut impl Db) -> StoreResult<HashMap<Uuid, String>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as("SELECT node_uuid, name FROM remna_node_states")
        .fetch_all(db.conn())
        .await?;
    Ok(rows.into_iter().collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedDevice {
    pub device: String,
    pub hwid: String,
    pub subscription_id: i64,
    pub client_id: i64,
    pub platform: Option<String>,
    pub model: Option<String>,
}

pub async fn replace_devices(db: &mut impl Db, shared: &[SharedDevice]) -> StoreResult<()> {
    sqlx::query("DELETE FROM antishare_devices")
        .execute(db.conn())
        .await?;
    for part in shared.chunks(BATCH) {
        let devices: Vec<&str> = part.iter().map(|d| d.device.as_str()).collect();
        let hwids: Vec<&str> = part.iter().map(|d| d.hwid.as_str()).collect();
        let ids: Vec<i64> = part.iter().map(|d| d.subscription_id).collect();
        let platforms: Vec<Option<&str>> = part.iter().map(|d| d.platform.as_deref()).collect();
        let models: Vec<Option<&str>> = part.iter().map(|d| d.model.as_deref()).collect();
        sqlx::query(
            "INSERT INTO antishare_devices (device, subscription_id, platform, model, hwid) \
             SELECT x.device, x.id, x.platform, x.model, x.hwid \
             FROM unnest($1::text[], $2::bigint[], $3::text[], $4::text[], $5::text[]) \
                 AS x (device, id, platform, model, hwid) \
             JOIN subscriptions s ON s.id = x.id ON CONFLICT (device, subscription_id) DO NOTHING",
        )
        .bind(&devices)
        .bind(&ids)
        .bind(&platforms)
        .bind(&models)
        .bind(&hwids)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DeviceOwner {
    pub device: String,
    pub hwid: Option<String>,
    pub platform: Option<String>,
    pub model: Option<String>,
    pub client_id: i64,
    pub kind: String,
    pub status: Option<String>,
}

pub async fn device_owners(db: &mut impl Db, subscription: i64) -> StoreResult<Vec<DeviceOwner>> {
    Ok(sqlx::query_as(&format!(
        "SELECT DISTINCT ON (d.device, o.client_id) d.device, d.hwid, d.platform, d.model, o.client_id, \
             o.kind, {status} AS status \
         FROM antishare_devices d JOIN antishare_devices x ON x.device = d.device \
             AND x.subscription_id <> d.subscription_id \
         JOIN subscriptions me ON me.id = d.subscription_id \
         JOIN subscriptions o ON o.id = x.subscription_id AND o.client_id <> me.client_id \
         JOIN clients k ON k.id = o.client_id AND k.deleted_at IS NULL \
         WHERE d.subscription_id = $1 ORDER BY d.device, o.client_id, o.id DESC LIMIT 100",
        status = effective_status("o", "now()")
    ))
    .bind(subscription)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Skip {
    pub client_id: i64,
    pub created_at: DateTime<Utc>,
}

pub async fn skips(db: &mut impl Db) -> StoreResult<Vec<Skip>> {
    Ok(sqlx::query_as(
        "SELECT k.client_id, k.created_at FROM antishare_skips k \
         JOIN clients c ON c.id = k.client_id AND c.deleted_at IS NULL \
         ORDER BY k.created_at DESC, k.client_id LIMIT 500",
    )
    .fetch_all(db.conn())
    .await?)
}

pub async fn is_skipped(db: &mut impl Db, client: i64) -> StoreResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM antishare_skips WHERE client_id = $1)")
            .bind(client)
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn skip(
    db: &mut impl Db,
    client: i64,
    admin: AdminId,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "INSERT INTO antishare_skips (client_id, created_at, created_by) VALUES ($1, $2, $3) \
         ON CONFLICT (client_id) DO NOTHING",
    )
    .bind(client)
    .bind(now)
    .bind(admin.0)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn unskip(db: &mut impl Db, client: i64) -> StoreResult<bool> {
    let removed = sqlx::query("DELETE FROM antishare_skips WHERE client_id = $1")
        .bind(client)
        .execute(db.conn())
        .await?
        .rows_affected();
    sqlx::query(
        "UPDATE antishare_cases c SET decision = NULL, decided_at = NULL, decided_by = NULL, \
             quiet_until = NULL FROM subscriptions s \
         WHERE s.id = c.subscription_id AND s.client_id = $1 AND c.decision = 'skipped'",
    )
    .bind(client)
    .execute(db.conn())
    .await?;
    Ok(removed > 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Forecast {
    pub threshold: i32,
    pub clients: u32,
    pub paying: u32,
}

#[derive(sqlx::FromRow)]
struct ForecastRow {
    id: i64,
    subscription_id: i64,
    kind: String,
    details: Json<Details>,
    started_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
    client_id: i64,
    paying: bool,
}

pub struct Forecasts {
    pub week: Vec<Forecast>,
    pub month: Vec<Forecast>,
}

struct Recorded {
    client: i64,
    paying: bool,
    episodes: Vec<Episode>,
}

async fn recorded(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<Vec<Recorded>> {
    let rows: Vec<ForecastRow> = sqlx::query_as(&format!(
        "SELECT {EPISODE_COLUMNS}, s.client_id, \
             (s.kind <> 'trial' AND COALESCE({status}, '') IN ('active', 'limited')) AS paying \
         FROM antishare_episodes e JOIN subscriptions s ON s.id = e.subscription_id AND s.ended_at IS NULL \
         JOIN clients k ON k.id = s.client_id AND k.deleted_at IS NULL \
         LEFT JOIN antishare_cases c ON c.subscription_id = e.subscription_id \
         WHERE e.ended_at >= $1 AND (c.counted_from IS NULL OR e.ended_at > c.counted_from) \
             AND NOT EXISTS (SELECT 1 FROM antishare_skips x WHERE x.client_id = s.client_id) \
         ORDER BY e.subscription_id, e.started_at",
        status = effective_status("s", "now()")
    ))
    .bind(now - Duration::days(EPISODE_DAYS))
    .fetch_all(db.conn())
    .await?;
    let mut grouped: BTreeMap<i64, Recorded> = BTreeMap::new();
    for row in rows {
        let entry = grouped
            .entry(row.subscription_id)
            .or_insert_with(|| Recorded {
                client: row.client_id,
                paying: row.paying,
                episodes: Vec::new(),
            });
        if let Some((_, _, episode)) = (EpisodeRow {
            id: row.id,
            subscription_id: row.subscription_id,
            kind: row.kind,
            details: row.details,
            started_at: row.started_at,
            ended_at: row.ended_at,
        })
        .read()
        {
            entry.episodes.push(episode);
        }
    }
    Ok(grouped.into_values().collect())
}

fn forecast(
    recorded: &[Recorded],
    range: (i32, i32),
    score: impl Fn(&[Episode]) -> i32,
) -> Vec<Forecast> {
    let mut clients: HashMap<i64, (i32, bool)> = HashMap::new();
    for record in recorded {
        let entry = clients.entry(record.client).or_insert((0, false));
        entry.0 = entry.0.max(score(&record.episodes));
        entry.1 |= record.paying;
    }
    (range.0..=range.1)
        .step_by(THRESHOLD_STEP as usize)
        .map(|threshold| {
            let shown: Vec<bool> = clients
                .values()
                .filter(|(score, _)| *score >= threshold)
                .map(|(_, paying)| *paying)
                .collect();
            Forecast {
                threshold,
                clients: u32::try_from(shown.len()).unwrap_or(u32::MAX),
                paying: u32::try_from(shown.iter().filter(|p| **p).count()).unwrap_or(u32::MAX),
            }
        })
        .collect()
}

pub async fn forecasts(
    db: &mut impl Db,
    now: DateTime<Utc>,
    offset: FixedOffset,
    range: (i32, i32),
) -> StoreResult<Forecasts> {
    let recorded = recorded(db, now).await?;
    let within = |days: i64| {
        let from = now - Duration::days(days);
        forecast(&recorded, range, |list| {
            judge::best_score(list, from, now, offset)
        })
    };
    Ok(Forecasts {
        week: within(7),
        month: within(EPISODE_DAYS),
    })
}

pub async fn measure_forecast(
    db: &mut impl Db,
    now: DateTime<Utc>,
    offset: FixedOffset,
    range: (i32, i32),
) -> StoreResult<Vec<Forecast>> {
    let from = now - Duration::days(EPISODE_DAYS);
    Ok(forecast(&recorded(db, now).await?, range, |list| {
        judge::best_score_when(list, Episode::strong, from, now, offset)
    }))
}

pub async fn prune(db: &mut impl Db, now: DateTime<Utc>, keep: Duration) -> StoreResult<()> {
    let before = now - keep;
    sqlx::query("DELETE FROM antishare_seen WHERE ended_at < $1")
        .bind(before)
        .execute(db.conn())
        .await?;
    sqlx::query(
        "DELETE FROM antishare_seen s WHERE s.ended_at < $1 \
         AND NOT EXISTS (SELECT 1 FROM antishare_cases c WHERE c.subscription_id = s.subscription_id) \
         AND NOT EXISTS (SELECT 1 FROM antishare_watch w WHERE w.subscription_id = s.subscription_id)",
    )
    .bind(now - Duration::hours(1))
    .execute(db.conn())
    .await?;
    sqlx::query("UPDATE antishare_seen SET started_at = $1 WHERE started_at < $1")
        .bind(before)
        .execute(db.conn())
        .await?;
    sqlx::query("DELETE FROM antishare_episodes WHERE ended_at < $1")
        .bind(now - Duration::days(EPISODE_DAYS))
        .execute(db.conn())
        .await?;
    sqlx::query("DELETE FROM antishare_watch WHERE seen_at < $1")
        .bind(now - Duration::days(1))
        .execute(db.conn())
        .await?;
    sqlx::query(
        "DELETE FROM antishare_cases c WHERE c.last_at < $1 AND CASE \
             WHEN c.decision IS NULL THEN true \
             WHEN c.decision = 'skipped' THEN NOT EXISTS ( \
                 SELECT 1 FROM antishare_skips k JOIN subscriptions s ON s.client_id = k.client_id \
                 WHERE s.id = c.subscription_id) \
             ELSE COALESCE(c.quiet_until, c.decided_at, c.last_at) < $1 END",
    )
    .bind(now - Duration::days(EPISODE_DAYS))
    .execute(db.conn())
    .await?;
    sqlx::query(
        "DELETE FROM antishare_devices WHERE EXISTS ( \
             SELECT 1 FROM antishare_state WHERE id = 1 AND (devices_at IS NULL OR devices_at < $1))",
    )
    .bind(now - Duration::days(EPISODE_DAYS))
    .execute(db.conn())
    .await?;
    Ok(())
}
