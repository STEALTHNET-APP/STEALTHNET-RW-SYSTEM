use super::judge::{Change, State, Track, Verdict};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_store::{Db, StoreResult};
use std::collections::HashMap;
use uuid::Uuid;

pub const STALL_AFTER: i32 = 3;

const COLUMNS: &str = "node_uuid, name, state, fails, passes, since, checked_at, first_fail_at, \
                       blocked_at, problem, target, notice, alerted";

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    node_uuid: Uuid,
    name: String,
    state: String,
    fails: i32,
    passes: i32,
    since: DateTime<Utc>,
    checked_at: Option<DateTime<Utc>>,
    first_fail_at: Option<DateTime<Utc>>,
    blocked_at: Option<DateTime<Utc>>,
    problem: Option<String>,
    target: Option<String>,
    notice: Option<String>,
    alerted: bool,
}

impl Row {
    fn track(&self) -> Track {
        Track {
            state: State::parse(&self.state),
            fails: self.fails,
            passes: self.passes,
            since: self.since,
            checked_at: self.checked_at,
            first_fail_at: self.first_fail_at,
            blocked_at: self.blocked_at,
            problem: self.problem.clone(),
            target: self.target.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeView {
    pub uuid: Uuid,
    pub name: String,
    pub state: State,
    pub since: DateTime<Utc>,
    pub checked_at: Option<DateTime<Utc>>,
    pub blocked_at: Option<DateTime<Utc>>,
    pub fails: i32,
    pub problem: Option<String>,
    pub target: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Point {
    pub checked_at: Option<DateTime<Utc>>,
    pub passed_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
    pub since: Option<DateTime<Utc>>,
    pub fails: i32,
}

#[derive(Debug, sqlx::FromRow)]
struct PointNotice {
    notice: Option<String>,
    since: Option<DateTime<Utc>>,
    passed_at: Option<DateTime<Utc>>,
    problem: Option<String>,
    alerted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReachNotice {
    Blocked {
        name: String,
        since: DateTime<Utc>,
        problem: Option<String>,
    },
    Opened {
        name: String,
        blocked_at: DateTime<Utc>,
        opened_at: DateTime<Utc>,
    },
    Stalled {
        since: DateTime<Utc>,
        problem: Option<String>,
    },
    Resumed {
        since: DateTime<Utc>,
        resumed_at: DateTime<Utc>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Block {
    pub node_uuid: Uuid,
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
}

async fn close(db: &mut impl Db, node: Uuid, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_reach_blocks SET ended_at = greatest($2, started_at) \
         WHERE node_uuid = $1 AND ended_at IS NULL",
    )
    .bind(node)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

async fn save(
    db: &mut impl Db,
    node: Uuid,
    name: &str,
    track: &Track,
    notice: Option<&str>,
    alerted: bool,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO node_reach_states (node_uuid, name, state, fails, passes, since, checked_at, \
         first_fail_at, blocked_at, problem, target, notice, alerted) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
         ON CONFLICT (node_uuid) DO UPDATE SET name = EXCLUDED.name, state = EXCLUDED.state, \
         fails = EXCLUDED.fails, passes = EXCLUDED.passes, since = EXCLUDED.since, \
         checked_at = EXCLUDED.checked_at, first_fail_at = EXCLUDED.first_fail_at, \
         blocked_at = EXCLUDED.blocked_at, problem = EXCLUDED.problem, target = EXCLUDED.target, \
         notice = EXCLUDED.notice, alerted = EXCLUDED.alerted",
    )
    .bind(node)
    .bind(name)
    .bind(track.state.as_str())
    .bind(track.fails)
    .bind(track.passes)
    .bind(track.since)
    .bind(track.checked_at)
    .bind(track.first_fail_at)
    .bind(track.blocked_at)
    .bind(&track.problem)
    .bind(&track.target)
    .bind(notice)
    .bind(alerted)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn apply(
    db: &mut impl Db,
    verdicts: &[(Uuid, String, Verdict)],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM node_reach_states ORDER BY node_uuid FOR UPDATE"
    ))
    .fetch_all(db.conn())
    .await?;
    let mut known: HashMap<Uuid, Row> = rows.into_iter().map(|r| (r.node_uuid, r)).collect();
    for (node, name, verdict) in verdicts {
        let row = known.remove(node);
        let mut track = row.as_ref().map_or_else(|| Track::new(now), Row::track);
        let mut notice = row.as_ref().and_then(|r| r.notice.clone());
        let mut alerted = row.as_ref().is_some_and(|r| r.alerted);
        match track.step(verdict.clone(), now) {
            Change::Same => {}
            Change::Blocked => {
                sqlx::query(
                    "INSERT INTO node_reach_blocks (node_uuid, name, started_at, problem) \
                     VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (node_uuid) WHERE ended_at IS NULL DO NOTHING",
                )
                .bind(node)
                .bind(name)
                .bind(track.blocked_at.unwrap_or(now))
                .bind(&track.problem)
                .execute(db.conn())
                .await?;
                notice = Some("blocked".into());
            }
            change @ (Change::Opened | Change::Dropped) => {
                close(db, *node, now).await?;
                if change == Change::Opened && notice.as_deref() != Some("blocked") {
                    notice = Some("open".into());
                } else {
                    notice = None;
                    alerted = false;
                }
            }
        }
        save(db, *node, name, &track, notice.as_deref(), alerted).await?;
    }
    for gone in known.into_keys() {
        close(db, gone, now).await?;
        sqlx::query("DELETE FROM node_reach_states WHERE node_uuid = $1")
            .bind(gone)
            .execute(db.conn())
            .await?;
    }
    Ok(())
}

pub async fn point(db: &mut impl Db) -> StoreResult<Option<Point>> {
    Ok(sqlx::query_as(
        "SELECT checked_at, passed_at, problem, since, fails FROM node_reach_point WHERE id = 1",
    )
    .fetch_optional(db.conn())
    .await?)
}

pub async fn point_done(
    db: &mut impl Db,
    problem: Option<&str>,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query("INSERT INTO node_reach_point (id) VALUES (1) ON CONFLICT (id) DO NOTHING")
        .execute(db.conn())
        .await?;
    let (fails, since, notice, alerted): (i32, Option<DateTime<Utc>>, Option<String>, bool) =
        sqlx::query_as(
            "SELECT fails, since, notice, alerted FROM node_reach_point WHERE id = 1 FOR UPDATE",
        )
        .fetch_one(db.conn())
        .await?;
    let (fails, since, notice, alerted, passed) = match problem {
        None if fails < STALL_AFTER => (0, since, notice, alerted, true),
        None if notice.as_deref() == Some("stalled") => (0, since, None, false, true),
        None => (0, since, Some("resumed".to_string()), alerted, true),
        Some(_) => {
            let fails = fails.saturating_add(1);
            let since = if fails == 1 {
                Some(now)
            } else {
                since.or(Some(now))
            };
            let notice = if fails == STALL_AFTER {
                Some("stalled".to_string())
            } else {
                notice
            };
            (fails, since, notice, alerted, false)
        }
    };
    sqlx::query(
        "UPDATE node_reach_point SET checked_at = $1, \
         passed_at = CASE WHEN $2 THEN $1 ELSE passed_at END, \
         problem = $3, since = $4, fails = $5, notice = $6, alerted = $7 WHERE id = 1",
    )
    .bind(now)
    .bind(passed)
    .bind(problem)
    .bind(since)
    .bind(fails)
    .bind(notice)
    .bind(alerted)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn take_notices(
    db: &mut impl Db,
    send: bool,
    now: DateTime<Utc>,
) -> StoreResult<Vec<ReachNotice>> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM node_reach_states WHERE notice IS NOT NULL \
         ORDER BY since, name FOR UPDATE SKIP LOCKED"
    ))
    .fetch_all(db.conn())
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let alerted = match row.notice.as_deref() {
            Some("blocked") => {
                if send {
                    out.push(ReachNotice::Blocked {
                        name: row.name.clone(),
                        since: row.blocked_at.unwrap_or(row.since),
                        problem: row.problem.clone(),
                    });
                }
                send
            }
            Some("open") => {
                if send && row.alerted {
                    out.push(ReachNotice::Opened {
                        name: row.name.clone(),
                        blocked_at: row.blocked_at.unwrap_or(row.since),
                        opened_at: row.since,
                    });
                }
                false
            }
            _ => row.alerted,
        };
        sqlx::query(
            "UPDATE node_reach_states SET notice = NULL, alerted = $2 WHERE node_uuid = $1",
        )
        .bind(row.node_uuid)
        .bind(alerted)
        .execute(db.conn())
        .await?;
    }
    let point: Option<PointNotice> = sqlx::query_as(
        "SELECT notice, since, passed_at, problem, alerted FROM node_reach_point \
         WHERE id = 1 AND notice IS NOT NULL FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(db.conn())
    .await?;
    if let Some(PointNotice {
        notice,
        since,
        passed_at,
        problem,
        alerted: was_alerted,
    }) = point
    {
        let since = since.unwrap_or(now);
        let alerted = match notice.as_deref() {
            Some("stalled") => {
                if send {
                    out.push(ReachNotice::Stalled { since, problem });
                }
                send
            }
            Some("resumed") => {
                if send && was_alerted {
                    out.push(ReachNotice::Resumed {
                        since,
                        resumed_at: passed_at.unwrap_or(now),
                    });
                }
                false
            }
            _ => was_alerted,
        };
        sqlx::query("UPDATE node_reach_point SET notice = NULL, alerted = $1 WHERE id = 1")
            .bind(alerted)
            .execute(db.conn())
            .await?;
    }
    Ok(out)
}

pub async fn nodes(db: &mut impl Db) -> StoreResult<Vec<NodeView>> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM node_reach_states ORDER BY name, node_uuid"
    ))
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| NodeView {
            uuid: row.node_uuid,
            state: State::parse(&row.state),
            since: row.since,
            checked_at: row.checked_at,
            blocked_at: row.blocked_at,
            fails: row.fails,
            problem: row.problem,
            target: row.target,
            name: row.name,
        })
        .collect())
}

pub async fn blocks(
    db: &mut impl Db,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> StoreResult<Vec<Block>> {
    Ok(sqlx::query_as(
        "SELECT node_uuid, name, started_at, ended_at, problem FROM node_reach_blocks \
         WHERE started_at < $2 AND (ended_at IS NULL OR ended_at > $1) \
         ORDER BY started_at, id",
    )
    .bind(from)
    .bind(to)
    .fetch_all(db.conn())
    .await?)
}
