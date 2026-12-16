use super::auto::AUTO_EVERY_SECS;
use super::auto_store::bought;
use super::{Channel, Lane};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_store::{Db, StoreResult};
use std::collections::HashMap;

const BOT_PORTION: i64 = 500;
const MAIL_PORTION: i64 = 200;
const GROWTH_MIN: i64 = 100;
const EVERY_MINUTES: i64 = (AUTO_EVERY_SECS / 60) as i64;

pub const fn portion(channel: Channel) -> i64 {
    match channel {
        Channel::Bot | Channel::Site => BOT_PORTION,
        Channel::Email | Channel::Both => MAIL_PORTION,
    }
}

pub fn minutes(clients: i64, channel: Channel) -> i64 {
    let portion = portion(channel);
    (clients.max(1) + portion - 1) / portion * EVERY_MINUTES
}

pub fn grew(found: i64, expected: i64) -> bool {
    let expected = expected.max(0);
    found > expected.saturating_add(GROWTH_MIN.max(expected / 10))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatchUpState {
    Running,
    Done,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatchUp {
    pub state: CatchUpState,
    pub total: i64,
    pub queued: i64,
    pub minutes_left: i64,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct Row {
    rule_id: i64,
    state: String,
    total: i64,
    queued: i64,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

impl Row {
    fn view(self, channel: Channel) -> CatchUp {
        let state = match self.state.as_str() {
            "running" => CatchUpState::Running,
            "done" => CatchUpState::Done,
            _ => CatchUpState::Stopped,
        };
        CatchUp {
            state,
            total: self.total,
            queued: self.queued,
            minutes_left: match state {
                CatchUpState::Running => minutes(self.total - self.queued, channel),
                CatchUpState::Done | CatchUpState::Stopped => 0,
            },
            started_at: self.started_at,
            finished_at: self.finished_at,
        }
    }
}

pub async fn views(
    db: &mut impl Db,
    rules: &HashMap<i64, Channel>,
) -> StoreResult<HashMap<i64, CatchUp>> {
    let ids: Vec<i64> = rules.keys().copied().collect();
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT rule_id, state, total, queued, started_at, finished_at FROM auto_broadcast_catch_ups \
         WHERE rule_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let channel = *rules.get(&row.rule_id)?;
            Some((row.rule_id, row.view(channel)))
        })
        .collect())
}

pub async fn running(db: &mut impl Db) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT rule_id FROM auto_broadcast_catch_ups WHERE state = 'running' ORDER BY started_at, rule_id",
    )
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Run {
    pub last_client_id: i64,
    pub started_at: DateTime<Utc>,
}

pub async fn lock(db: &mut impl Db, rule: i64) -> StoreResult<Option<Run>> {
    Ok(sqlx::query_as(
        "SELECT last_client_id, started_at FROM auto_broadcast_catch_ups \
         WHERE rule_id = $1 AND state = 'running' FOR UPDATE",
    )
    .bind(rule)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn start(db: &mut impl Db, rule: i64, total: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO auto_broadcast_catch_ups (rule_id, last_client_id, total, started_at) \
         SELECT $1, COALESCE(max(c.id), 0), $2, $3 FROM clients c \
         ON CONFLICT (rule_id) DO UPDATE SET state = 'running', last_client_id = EXCLUDED.last_client_id, \
         total = EXCLUDED.total, queued = 0, started_at = EXCLUDED.started_at, finished_at = NULL",
    )
    .bind(rule)
    .bind(total)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn advance(
    db: &mut impl Db,
    rule: i64,
    queued: i64,
    done: bool,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE auto_broadcast_catch_ups SET queued = queued + $2, \
         state = CASE WHEN $3 THEN 'done' ELSE state END, finished_at = CASE WHEN $3 THEN $4 END \
         WHERE rule_id = $1 AND state = 'running'",
    )
    .bind(rule)
    .bind(queued)
    .bind(done)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn cancel(db: &mut impl Db, rule: i64) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "UPDATE auto_broadcast_catch_ups SET state = 'stopped', finished_at = now() \
         WHERE rule_id = $1 AND state = 'running' RETURNING queued",
    )
    .bind(rule)
    .fetch_optional(db.conn())
    .await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Earlier {
    pub last_client_id: i64,
    pub bot: bool,
    pub mail: bool,
}

impl Earlier {
    pub fn everyone(channel: Channel) -> Self {
        Earlier {
            last_client_id: i64::MAX,
            bot: channel.has(Lane::Bot),
            mail: channel.has(Lane::Email),
        }
    }

    pub fn tail(self) -> String {
        let mut ways = Vec::new();
        if self.bot {
            ways.push("(tg.value IS NOT NULL AND NOT c.bot_unreachable)");
        }
        if self.mail {
            ways.push(
                "(em.value IS NOT NULL AND NOT EXISTS (SELECT 1 FROM broadcast_unsubscribes eu \
                 WHERE eu.email = em.value))",
            );
        }
        let reachable = if ways.is_empty() {
            "false".to_string()
        } else {
            ways.join(" OR ")
        };
        format!(
            " AND f.client_id <= {last} AND ({reachable}) \
             AND (c.registration_source NOT IN ('import', 'migration') OR {bought}) \
             AND NOT EXISTS (SELECT 1 FROM auto_broadcast_cases d WHERE d.client_id = f.client_id \
                 AND d.rule_id = $6 AND d.queued AND d.created_at >= f.due_at)",
            last = self.last_client_id,
            bought = bought("f.client_id")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn отправка_делится_на_порции_и_время_считается_по_ним() {
        assert_eq!(minutes(0, Channel::Bot), 5);
        assert_eq!(minutes(1, Channel::Bot), 5);
        assert_eq!(minutes(500, Channel::Bot), 5);
        assert_eq!(minutes(501, Channel::Bot), 10);
        assert_eq!(minutes(501, Channel::Email), 15);
        assert_eq!(minutes(501, Channel::Both), 15);
        assert_eq!(minutes(71_288, Channel::Bot), 715);
    }

    #[test]
    fn заметно_выросшее_число_требует_нового_подтверждения() {
        assert!(!grew(100, 100));
        assert!(!grew(200, 100));
        assert!(grew(201, 100));
        assert!(!grew(110_000, 100_000));
        assert!(grew(110_001, 100_000));
        assert!(!grew(100, -5));
        assert!(grew(101, -5));
        assert!(!grew(10, 1_000));
    }
}
