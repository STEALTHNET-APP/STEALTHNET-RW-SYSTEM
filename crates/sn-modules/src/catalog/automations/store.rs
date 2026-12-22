use super::model::{Action, Facts, RuleInput, TORRENT_DAYS, Trigger};
use crate::catalog::antishare::store::STRONG;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::ids::ClientId;
use sn_domain::paging::{Page, PageRequest};
use sn_domain::subscription::SubscriptionStatus;
use sn_store::{ClientPerson, Db, StoreResult};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const RULE_COLUMNS: &str = "id, name, enabled, trigger, conditions, steps, cooldown_hours, run_limit, \
     stop_if_paid, stop_if_support, template, armed_at, paused_at, paused_reason, created_at, updated_at";

const LIVE: &str = "s.ended_at IS NULL AND s.remna_missing_at IS NULL \
                    AND (s.status IS NULL OR s.status IN ('active', 'limited'))";

const ACTING: &str = "action ->> 'type' NOT IN ('enable', 'unsquad')";

const ENDED_BY_TIME: &str = "(s.ended_at IS NULL OR s.ended_at >= s.expire_at) \
                             AND (s.remna_missing_at IS NULL OR s.remna_missing_at >= s.expire_at) \
                             AND (s.status IS NULL OR s.status <> 'disabled')";

#[derive(sqlx::FromRow)]
struct RuleRow {
    id: i64,
    name: String,
    enabled: bool,
    trigger: serde_json::Value,
    conditions: serde_json::Value,
    steps: serde_json::Value,
    cooldown_hours: i32,
    run_limit: i32,
    stop_if_paid: bool,
    stop_if_support: bool,
    template: Option<String>,
    armed_at: Option<DateTime<Utc>>,
    paused_at: Option<DateTime<Utc>>,
    paused_reason: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rule {
    pub id: i64,
    pub enabled: bool,
    #[serde(flatten)]
    pub input: RuleInput,
    pub template: Option<String>,
    pub armed_at: Option<DateTime<Utc>>,
    pub paused_at: Option<DateTime<Utc>>,
    pub paused_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Rule {
    pub fn active(&self) -> bool {
        self.enabled && self.paused_at.is_none()
    }
}

fn rule_of(row: RuleRow) -> Option<Rule> {
    let parsed = (|| {
        Some(RuleInput {
            name: row.name.clone(),
            trigger: serde_json::from_value(row.trigger.clone()).ok()?,
            conditions: serde_json::from_value(row.conditions.clone()).ok()?,
            steps: serde_json::from_value(row.steps.clone()).ok()?,
            cooldown_hours: u32::try_from(row.cooldown_hours).ok()?,
            run_limit: u32::try_from(row.run_limit).ok()?,
            stop_if_paid: row.stop_if_paid,
            stop_if_support: row.stop_if_support,
        })
    })();
    let Some(input) = parsed else {
        tracing::warn!(
            rule = row.id,
            "автоматизации: правило не читается, пропускаем"
        );
        return None;
    };
    Some(Rule {
        id: row.id,
        enabled: row.enabled,
        input,
        template: row.template,
        armed_at: row.armed_at,
        paused_at: row.paused_at,
        paused_reason: row.paused_reason,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

fn json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

pub async fn rules(db: &mut impl Db) -> StoreResult<Vec<Rule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM automation_rules ORDER BY id"
    ))
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().filter_map(rule_of).collect())
}

pub async fn active_rules(db: &mut impl Db) -> StoreResult<Vec<Rule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM automation_rules WHERE enabled AND paused_at IS NULL ORDER BY id"
    ))
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().filter_map(rule_of).collect())
}

pub async fn rule(db: &mut impl Db, id: i64) -> StoreResult<Option<Rule>> {
    let row: Option<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM automation_rules WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.and_then(rule_of))
}

pub async fn rule_locked(db: &mut impl Db, id: i64) -> StoreResult<Option<Rule>> {
    let row: Option<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM automation_rules WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.and_then(rule_of))
}

pub async fn insert_rule(
    db: &mut impl Db,
    input: &RuleInput,
    template: Option<&str>,
    admin: Option<i64>,
) -> StoreResult<Option<Rule>> {
    let row: Option<RuleRow> = sqlx::query_as(&format!(
        "INSERT INTO automation_rules (name, enabled, trigger, conditions, steps, cooldown_hours, run_limit, \
             stop_if_paid, stop_if_support, template, created_by) \
         VALUES ($1, false, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING {RULE_COLUMNS}"
    ))
    .bind(&input.name)
    .bind(json(&input.trigger))
    .bind(json(&input.conditions))
    .bind(json(&input.steps))
    .bind(i32::try_from(input.cooldown_hours).unwrap_or(i32::MAX))
    .bind(i32::try_from(input.run_limit).unwrap_or(i32::MAX))
    .bind(input.stop_if_paid)
    .bind(input.stop_if_support)
    .bind(template)
    .bind(admin)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.and_then(rule_of))
}

pub async fn update_rule(
    db: &mut impl Db,
    id: i64,
    input: &RuleInput,
) -> StoreResult<Option<Rule>> {
    let row: Option<RuleRow> = sqlx::query_as(&format!(
        "UPDATE automation_rules SET name = $2, trigger = $3, conditions = $4, steps = $5, \
             cooldown_hours = $6, run_limit = $7, stop_if_paid = $8, stop_if_support = $9 \
         WHERE id = $1 RETURNING {RULE_COLUMNS}"
    ))
    .bind(id)
    .bind(&input.name)
    .bind(json(&input.trigger))
    .bind(json(&input.conditions))
    .bind(json(&input.steps))
    .bind(i32::try_from(input.cooldown_hours).unwrap_or(i32::MAX))
    .bind(i32::try_from(input.run_limit).unwrap_or(i32::MAX))
    .bind(input.stop_if_paid)
    .bind(input.stop_if_support)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.and_then(rule_of))
}

pub async fn delete_rule(db: &mut impl Db, id: i64) -> StoreResult<bool> {
    Ok(sqlx::query("DELETE FROM automation_rules WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?
        .rows_affected()
        > 0)
}

pub async fn switch_rule(
    db: &mut impl Db,
    id: i64,
    enabled: bool,
    armed: Option<(DateTime<Utc>, i64)>,
) -> StoreResult<Option<Rule>> {
    let row: Option<RuleRow> = if enabled {
        sqlx::query_as(&format!(
            "UPDATE automation_rules SET enabled = true, paused_at = NULL, paused_reason = NULL, \
                 armed_at = $2, armed_by = $3 \
             WHERE id = $1 RETURNING {RULE_COLUMNS}"
        ))
        .bind(id)
        .bind(armed.map(|(at, _)| at))
        .bind(armed.map(|(_, admin)| admin))
        .fetch_optional(db.conn())
        .await?
    } else {
        sqlx::query_as(&format!(
            "UPDATE automation_rules SET enabled = false WHERE id = $1 RETURNING {RULE_COLUMNS}"
        ))
        .bind(id)
        .fetch_optional(db.conn())
        .await?
    };
    Ok(row.and_then(rule_of))
}

pub async fn arm_rule(db: &mut impl Db, id: i64, at: DateTime<Utc>, admin: i64) -> StoreResult<()> {
    sqlx::query("UPDATE automation_rules SET armed_at = $2, armed_by = $3 WHERE id = $1")
        .bind(id)
        .bind(at)
        .bind(admin)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn pause_rule(
    db: &mut impl Db,
    id: i64,
    reason: &str,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE automation_rules SET paused_at = $3, paused_reason = $2 \
         WHERE id = $1 AND enabled AND paused_at IS NULL",
    )
    .bind(id)
    .bind(reason)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn cancel_rule_steps(
    db: &mut impl Db,
    rule_id: i64,
    note: &str,
    now: DateTime<Utc>,
) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "UPDATE automation_steps st SET state = 'canceled', note = $2, done_at = $3 \
         FROM automation_fires f WHERE f.id = st.fire_id AND f.rule_id = $1 AND st.state = 'waiting' \
           AND st.{ACTING}"
    ))
    .bind(rule_id)
    .bind(note)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn cancel_all_steps(
    db: &mut impl Db,
    note: &str,
    now: DateTime<Utc>,
) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "UPDATE automation_steps SET state = 'canceled', note = $1, done_at = $2 \
         WHERE state = 'waiting' AND {ACTING}"
    ))
    .bind(note)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn cancel_chain(
    db: &mut impl Db,
    fire_id: i64,
    after_position: i16,
    note: &str,
    now: DateTime<Utc>,
) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "UPDATE automation_steps SET state = 'canceled', note = $3, done_at = $4 \
         WHERE fire_id = $1 AND position > $2 AND state = 'waiting' AND {ACTING}"
    ))
    .bind(fire_id)
    .bind(after_position)
    .bind(note)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn chain_acted(db: &mut impl Db, fire_id: i64, position: i16) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM automation_steps WHERE fire_id = $1 AND position < $2 \
             AND state = 'done' AND action ->> 'type' IN ('disable', 'squad'))",
    )
    .bind(fire_id)
    .bind(position)
    .fetch_one(db.conn())
    .await?)
}

pub async fn chain_steps(
    db: &mut impl Db,
    fire_id: i64,
    position: i16,
) -> StoreResult<Vec<(i16, Action, String, Option<String>)>> {
    let rows: Vec<(i16, serde_json::Value, String, Option<String>)> = sqlx::query_as(
        "SELECT position, action, state, note FROM automation_steps \
         WHERE fire_id = $1 AND position < $2 ORDER BY position",
    )
    .bind(fire_id)
    .bind(position)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(position, action, state, note)| {
            serde_json::from_value(action)
                .ok()
                .map(|action| (position, action, state, note))
        })
        .collect())
}

pub struct NewFire<'a> {
    pub rule: &'a Rule,
    pub client_id: i64,
    pub subscription_id: Option<i64>,
    pub case_key: Option<String>,
    pub source: &'a str,
    pub facts: &'a Facts,
    pub at: DateTime<Utc>,
}

pub async fn insert_fire(db: &mut impl Db, fire: &NewFire<'_>) -> StoreResult<Option<i64>> {
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO automation_fires (rule_id, rule_name, client_id, subscription_id, case_key, source, facts, fired_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT ON CONSTRAINT automation_fires_case_key DO NOTHING RETURNING id",
    )
    .bind(fire.rule.id)
    .bind(&fire.rule.input.name)
    .bind(fire.client_id)
    .bind(fire.subscription_id)
    .bind(fire.case_key.as_deref())
    .bind(fire.source)
    .bind(json(fire.facts))
    .bind(fire.at)
    .fetch_optional(db.conn())
    .await?;
    let Some(id) = id else {
        return Ok(None);
    };
    for (i, step) in fire.rule.input.steps.iter().enumerate() {
        let due = fire.at + Duration::hours(i64::from(step.delay_hours));
        sqlx::query(
            "INSERT INTO automation_steps (fire_id, position, action, due_at, next_at) VALUES ($1, $2, $3, $4, $4)",
        )
        .bind(id)
        .bind(i16::try_from(i + 1).unwrap_or(i16::MAX))
        .bind(json(&step.action))
        .bind(due)
        .execute(db.conn())
        .await?;
    }
    Ok(Some(id))
}

pub async fn fired_since(
    db: &mut impl Db,
    rule_id: i64,
    clients: &[i64],
    since: DateTime<Utc>,
) -> StoreResult<HashSet<i64>> {
    if clients.is_empty() {
        return Ok(HashSet::new());
    }
    let found: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT client_id FROM automation_fires \
         WHERE rule_id = $1 AND client_id = ANY($2) AND fired_at > $3",
    )
    .bind(rule_id)
    .bind(clients)
    .bind(since)
    .fetch_all(db.conn())
    .await?;
    Ok(found.into_iter().collect())
}

pub async fn count_fires(
    db: &mut impl Db,
    rule_id: i64,
    source: &str,
    since: DateTime<Utc>,
) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM automation_fires WHERE rule_id = $1 AND source = $2 AND fired_at > $3",
    )
    .bind(rule_id)
    .bind(source)
    .bind(since)
    .fetch_one(db.conn())
    .await?)
}

pub async fn seen_keys(
    db: &mut impl Db,
    rule_id: i64,
    keys: &[String],
) -> StoreResult<HashSet<String>> {
    if keys.is_empty() {
        return Ok(HashSet::new());
    }
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT case_key FROM automation_fires WHERE rule_id = $1 AND case_key = ANY($2)",
    )
    .bind(rule_id)
    .bind(keys)
    .fetch_all(db.conn())
    .await?;
    Ok(found.into_iter().collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct DueStep {
    pub id: i64,
    pub fire_id: i64,
    pub position: i16,
    pub action: Action,
    pub due_at: DateTime<Utc>,
    pub attempts: i16,
    pub rule_id: Option<i64>,
    pub rule_name: String,
    pub client_id: i64,
    pub subscription_id: Option<i64>,
    pub fired_at: DateTime<Utc>,
    pub facts: Facts,
}

#[derive(sqlx::FromRow)]
struct DueRow {
    id: i64,
    fire_id: i64,
    position: i16,
    action: serde_json::Value,
    due_at: DateTime<Utc>,
    attempts: i16,
    rule_id: Option<i64>,
    rule_name: String,
    client_id: i64,
    subscription_id: Option<i64>,
    fired_at: DateTime<Utc>,
    facts: serde_json::Value,
}

pub enum Leased {
    Step(Box<DueStep>),
    Broken(i64),
    Nothing,
}

pub async fn lease_due(
    db: &mut impl Db,
    now: DateTime<Utc>,
    until: DateTime<Utc>,
) -> StoreResult<Leased> {
    let row: Option<DueRow> = sqlx::query_as(
        "WITH picked AS ( \
             SELECT st.id FROM automation_steps st \
             WHERE st.state = 'waiting' AND st.next_at <= $1 \
               AND NOT EXISTS (SELECT 1 FROM automation_steps p WHERE p.fire_id = st.fire_id \
                   AND p.position < st.position AND p.state = 'waiting') \
             ORDER BY st.next_at, st.id LIMIT 1 FOR UPDATE SKIP LOCKED), \
         leased AS ( \
             UPDATE automation_steps st SET next_at = $2, attempts = st.attempts + 1 \
             FROM picked WHERE st.id = picked.id \
             RETURNING st.id, st.fire_id, st.position, st.action, st.due_at, st.attempts) \
         SELECT l.id, l.fire_id, l.position, l.action, l.due_at, l.attempts, f.rule_id, f.rule_name, \
             f.client_id, f.subscription_id, f.fired_at, f.facts \
         FROM leased l JOIN automation_fires f ON f.id = l.fire_id",
    )
    .bind(now)
    .bind(until)
    .fetch_optional(db.conn())
    .await?;
    let Some(row) = row else {
        return Ok(Leased::Nothing);
    };
    let Ok(action) = serde_json::from_value::<Action>(row.action) else {
        return Ok(Leased::Broken(row.id));
    };
    Ok(Leased::Step(Box::new(DueStep {
        id: row.id,
        fire_id: row.fire_id,
        position: row.position,
        action,
        due_at: row.due_at,
        attempts: row.attempts,
        rule_id: row.rule_id,
        rule_name: row.rule_name,
        client_id: row.client_id,
        subscription_id: row.subscription_id,
        fired_at: row.fired_at,
        facts: serde_json::from_value(row.facts).unwrap_or_default(),
    })))
}

pub async fn finish_step(
    db: &mut impl Db,
    id: i64,
    state: &str,
    note: Option<&str>,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE automation_steps SET state = $2, note = $3, done_at = $4 WHERE id = $1 AND state = 'waiting'",
    )
    .bind(id)
    .bind(state)
    .bind(note)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn reschedule_step(
    db: &mut impl Db,
    id: i64,
    next_at: DateTime<Utc>,
    note: Option<&str>,
    keep_attempt: bool,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE automation_steps SET next_at = $2, note = $3, \
             attempts = CASE WHEN $4 THEN attempts ELSE greatest(attempts - 1, 0) END \
         WHERE id = $1 AND state = 'waiting'",
    )
    .bind(id)
    .bind(next_at)
    .bind(note)
    .bind(keep_attempt)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasureKind {
    Disable,
    Squad,
}

impl MeasureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            MeasureKind::Disable => "disable",
            MeasureKind::Squad => "squad",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Measure {
    pub id: i64,
    pub subscription_id: i64,
    pub client_id: i64,
    pub rule_id: Option<i64>,
    pub rule_name: String,
    pub kind: MeasureKind,
    pub squad: Option<Uuid>,
    pub previous_squads: Vec<Uuid>,
    pub applied_at: DateTime<Utc>,
    pub lifted_at: Option<DateTime<Utc>>,
    pub lift_note: Option<String>,
}

#[derive(sqlx::FromRow)]
struct MeasureRow {
    id: i64,
    subscription_id: i64,
    client_id: i64,
    rule_id: Option<i64>,
    rule_name: String,
    kind: String,
    squad_uuid: Option<Uuid>,
    previous_squads: serde_json::Value,
    applied_at: DateTime<Utc>,
    lifted_at: Option<DateTime<Utc>>,
    lift_note: Option<String>,
}

const MEASURE_COLUMNS: &str = "id, subscription_id, client_id, rule_id, rule_name, kind, squad_uuid, \
     previous_squads, applied_at, lifted_at, lift_note";

impl From<MeasureRow> for Measure {
    fn from(row: MeasureRow) -> Self {
        Measure {
            id: row.id,
            subscription_id: row.subscription_id,
            client_id: row.client_id,
            rule_id: row.rule_id,
            rule_name: row.rule_name,
            kind: if row.kind == "squad" {
                MeasureKind::Squad
            } else {
                MeasureKind::Disable
            },
            squad: row.squad_uuid,
            previous_squads: serde_json::from_value(row.previous_squads).unwrap_or_default(),
            applied_at: row.applied_at,
            lifted_at: row.lifted_at,
            lift_note: row.lift_note,
        }
    }
}

pub async fn active_measure(
    db: &mut impl Db,
    subscription_id: i64,
    kind: MeasureKind,
) -> StoreResult<Option<Measure>> {
    let row: Option<MeasureRow> = sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM automation_measures \
         WHERE subscription_id = $1 AND kind = $2 AND lifted_at IS NULL"
    ))
    .bind(subscription_id)
    .bind(kind.as_str())
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(Measure::from))
}

pub async fn measure(db: &mut impl Db, id: i64) -> StoreResult<Option<Measure>> {
    let row: Option<MeasureRow> = sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM automation_measures WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(Measure::from))
}

pub async fn active_measures(db: &mut impl Db, limit: i64) -> StoreResult<Vec<Measure>> {
    let rows: Vec<MeasureRow> = sqlx::query_as(&format!(
        "SELECT {MEASURE_COLUMNS} FROM automation_measures WHERE lifted_at IS NULL ORDER BY id LIMIT $1"
    ))
    .bind(limit)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(Measure::from).collect())
}

pub struct NewMeasure<'a> {
    pub step_id: i64,
    pub rule_id: Option<i64>,
    pub rule_name: &'a str,
    pub subscription_id: i64,
    pub client_id: i64,
    pub kind: MeasureKind,
    pub squad: Option<Uuid>,
    pub previous: &'a [Uuid],
    pub at: DateTime<Utc>,
}

pub async fn insert_measure(db: &mut impl Db, m: &NewMeasure<'_>) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "INSERT INTO automation_measures (subscription_id, client_id, step_id, rule_id, rule_name, kind, \
             squad_uuid, previous_squads, applied_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         ON CONFLICT (subscription_id, kind) WHERE lifted_at IS NULL DO NOTHING RETURNING id",
    )
    .bind(m.subscription_id)
    .bind(m.client_id)
    .bind(m.step_id)
    .bind(m.rule_id)
    .bind(m.rule_name)
    .bind(m.kind.as_str())
    .bind(m.squad)
    .bind(json(&m.previous))
    .bind(m.at)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn lift_measure(
    db: &mut impl Db,
    id: i64,
    note: &str,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE automation_measures SET lifted_at = $3, lift_note = $2 WHERE id = $1 AND lifted_at IS NULL",
    )
    .bind(id)
    .bind(note)
    .bind(now)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn lifted_recently(
    db: &mut impl Db,
    subscription_id: i64,
    since: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM automation_measures WHERE subscription_id = $1 \
             AND kind = 'disable' AND lifted_at > $2)",
    )
    .bind(subscription_id)
    .bind(since)
    .fetch_one(db.conn())
    .await?)
}

pub async fn other_holds(
    db: &mut impl Db,
    subscription_id: i64,
) -> StoreResult<Option<&'static str>> {
    let (limits, grace): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM traffic_exceeds WHERE subscription_id = $1 \
                    AND restricted_at IS NOT NULL AND lifted_at IS NULL), \
                EXISTS (SELECT 1 FROM subscription_grace WHERE subscription_id = $1 \
                    AND status IN ('pending', 'granted'))",
    )
    .bind(subscription_id)
    .fetch_one(db.conn())
    .await?;
    Ok(if limits {
        Some("действует ограничение «Лимитов трафика»")
    } else if grace {
        Some("идёт отсрочка после окончания подписки")
    } else {
        None
    })
}

pub async fn paid_after(
    db: &mut impl Db,
    client_id: i64,
    after: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM payments WHERE client_id = $1 AND paid_at > $2 \
             AND status IN ('paid', 'partially_refunded'))",
    )
    .bind(client_id)
    .bind(after)
    .fetch_one(db.conn())
    .await?)
}

pub async fn sharing_cleared(
    db: &mut impl Db,
    client_id: i64,
    subscription_id: Option<i64>,
    fired_at: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT NOT EXISTS (SELECT 1 FROM module_states WHERE module = 'antishare' AND enabled) \
             OR EXISTS (SELECT 1 FROM antishare_skips WHERE client_id = $1) \
             OR EXISTS (SELECT 1 FROM antishare_cases WHERE subscription_id = $2 \
                 AND decision IN ('dismissed', 'skipped')) \
             OR NOT EXISTS (SELECT 1 FROM antishare_episodes e WHERE e.subscription_id = $2 \
                 AND {STRONG} AND e.ended_at > $3 - interval '1 day')"
    ))
    .bind(client_id)
    .bind(subscription_id)
    .bind(fired_at)
    .fetch_one(db.conn())
    .await?)
}

pub async fn wrote_after(
    db: &mut impl Db,
    client_id: i64,
    after: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tickets WHERE client_id = $1 AND created_at > $2) \
             OR EXISTS (SELECT 1 FROM ticket_messages m JOIN tickets t ON t.id = m.ticket_id \
                 WHERE t.client_id = $1 AND m.author = 'client' AND m.created_at > $2)",
    )
    .bind(client_id)
    .bind(after)
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub kind: String,
    pub rule_id: Option<i64>,
    pub rule_name: String,
    pub client_id: Option<i64>,
    pub subscription_id: Option<i64>,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

pub struct NewNotice<'a> {
    pub kind: &'a str,
    pub rule_id: Option<i64>,
    pub rule_name: &'a str,
    pub client_id: Option<i64>,
    pub subscription_id: Option<i64>,
    pub note: Option<&'a str>,
    pub at: DateTime<Utc>,
}

pub async fn add_notice(db: &mut impl Db, n: &NewNotice<'_>) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO automation_notices (kind, rule_id, rule_name, client_id, subscription_id, note, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(n.kind)
    .bind(n.rule_id)
    .bind(n.rule_name)
    .bind(n.client_id)
    .bind(n.subscription_id)
    .bind(n.note)
    .bind(n.at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn noticed_since(
    db: &mut impl Db,
    rule_id: i64,
    kind: &str,
    since: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM automation_notices WHERE rule_id = $1 AND kind = $2 AND created_at > $3)",
    )
    .bind(rule_id)
    .bind(kind)
    .bind(since)
    .fetch_one(db.conn())
    .await?)
}

#[derive(sqlx::FromRow)]
struct NoticeRow {
    id: i64,
    kind: String,
    rule_id: Option<i64>,
    rule_name: String,
    client_id: Option<i64>,
    subscription_id: Option<i64>,
    note: Option<String>,
    created_at: DateTime<Utc>,
}

pub async fn take_notices(
    db: &mut impl Db,
    send: bool,
    now: DateTime<Utc>,
) -> StoreResult<Vec<Notice>> {
    let rows: Vec<NoticeRow> = sqlx::query_as(
        "SELECT id, kind, rule_id, rule_name, client_id, subscription_id, note, created_at \
         FROM automation_notices WHERE sent_at IS NULL ORDER BY id LIMIT 500 FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(db.conn())
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    sqlx::query("UPDATE automation_notices SET sent_at = $2 WHERE id = ANY($1)")
        .bind(&ids)
        .bind(now)
        .execute(db.conn())
        .await?;
    if !send {
        return Ok(Vec::new());
    }
    let fresh = now - Duration::hours(24);
    Ok(rows
        .into_iter()
        .filter(|r| r.created_at > fresh)
        .map(|r| Notice {
            kind: r.kind,
            rule_id: r.rule_id,
            rule_name: r.rule_name,
            client_id: r.client_id,
            subscription_id: r.subscription_id,
            note: r.note,
            created_at: r.created_at,
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub client_id: i64,
    pub subscription_id: Option<i64>,
    pub case_key: Option<String>,
    pub amount: Option<i64>,
    pub provider: Option<String>,
}

#[derive(sqlx::FromRow)]
struct CandidateRow {
    client_id: i64,
    subscription_id: Option<i64>,
    case_key: Option<String>,
    amount: Option<i64>,
    provider: Option<String>,
}

impl From<CandidateRow> for Candidate {
    fn from(row: CandidateRow) -> Self {
        Candidate {
            client_id: row.client_id,
            subscription_id: row.subscription_id,
            case_key: row.case_key,
            amount: row.amount,
            provider: row.provider,
        }
    }
}

fn hour_key(column: &str) -> String {
    format!("to_char({column} AT TIME ZONE 'UTC', 'YYYYMMDDHH24')")
}

const CLIENT_OK: &str =
    "JOIN clients c ON c.id = s.client_id AND c.deleted_at IS NULL AND c.status = 'active'";

pub fn scan_sql(trigger: Trigger) -> Option<String> {
    let days = "make_interval(days => $3::int)";
    let extra = "NULL::bigint AS amount, NULL::text AS provider";
    Some(match trigger {
        Trigger::Expiring { .. } => format!(
            "SELECT s.client_id, s.id AS subscription_id, \
                 'expiring:' || s.id || ':' || {key} AS case_key, {extra} \
             FROM subscriptions s {CLIENT_OK} \
             WHERE s.expire_at > $2 + {days} AND s.expire_at <= $1 + {days} AND s.expire_at > $1 AND {LIVE} \
             ORDER BY s.expire_at, s.id LIMIT $4",
            key = hour_key("s.expire_at")
        ),
        Trigger::Expired { .. } => format!(
            "SELECT s.client_id, s.id AS subscription_id, \
                 'expired:' || s.id || ':' || {key} AS case_key, {extra} \
             FROM subscriptions s {CLIENT_OK} \
             WHERE s.expire_at > $2 - {days} AND s.expire_at <= $1 - {days} AND {ENDED_BY_TIME} \
             ORDER BY s.expire_at, s.id LIMIT $4",
            key = hour_key("s.expire_at")
        ),
        Trigger::Idle { .. } => format!(
            "SELECT s.client_id, s.id AS subscription_id, \
                 'idle:' || s.id || ':' || {key} AS case_key, {extra} \
             FROM subscriptions s {CLIENT_OK} \
             WHERE coalesce(s.online_at, s.created_at) > $2 - {days} \
               AND coalesce(s.online_at, s.created_at) <= $1 - {days} \
               AND (s.online_at IS NOT NULL OR s.first_connected_at IS NULL) \
               AND s.ended_at IS NULL AND s.remna_missing_at IS NULL \
               AND (s.status IS NULL OR s.status = 'active') AND s.expire_at > $1 \
               AND s.synced_at >= coalesce(s.online_at, s.created_at) + {days} \
             ORDER BY coalesce(s.online_at, s.created_at), s.id LIMIT $4",
            key = hour_key("coalesce(s.online_at, s.created_at)")
        ),
        Trigger::Traffic { .. } => format!(
            "SELECT s.client_id, s.id AS subscription_id, \
                 'traffic:' || s.id || ':' || coalesce(last.id, 0) AS case_key, {extra} \
             FROM subscriptions s {CLIENT_OK} \
             LEFT JOIN LATERAL (SELECT f.id, f.facts FROM automation_fires f \
                 WHERE f.subscription_id = s.id AND f.rule_id = $4 ORDER BY f.id DESC LIMIT 1) last ON true \
             WHERE {LIVE} AND s.expire_at > $1 AND s.traffic_limit_bytes > 0 \
               AND s.traffic_used_bytes IS NOT NULL AND $2::timestamptz <= $1 \
               AND s.traffic_used_bytes::numeric * 100 >= s.traffic_limit_bytes::numeric * $3::int \
               AND (last.id IS NULL \
                    OR s.traffic_used_bytes < coalesce((last.facts ->> 'traffic_used')::bigint, 0) \
                    OR s.traffic_limit_bytes > coalesce((last.facts ->> 'traffic_limit')::bigint, 0)) \
             ORDER BY s.id LIMIT $5"
        ),
        Trigger::Torrents { .. } => format!(
            "SELECT s.client_id, s.id AS subscription_id, \
                 'torrents:' || s.id || ':' || coalesce(last.id, 0) AS case_key, {extra} \
             FROM (SELECT r.subscription_id, count(*) FROM torrent_reports r \
                   WHERE r.happened_at > $1 - interval '{TORRENT_DAYS} days' \
                   GROUP BY r.subscription_id HAVING count(*) >= $3::int) seen \
             JOIN subscriptions s ON s.id = seen.subscription_id {CLIENT_OK} \
             LEFT JOIN LATERAL (SELECT f.id, f.fired_at FROM automation_fires f \
                 WHERE f.subscription_id = s.id AND f.rule_id = $4 ORDER BY f.id DESC LIMIT 1) last ON true \
             WHERE {LIVE} AND s.expire_at > $1 AND $2::timestamptz <= $1 \
               AND EXISTS (SELECT 1 FROM module_states m WHERE m.module = 'torrents' AND m.enabled) \
               AND (last.id IS NULL \
                    OR (SELECT count(*) FROM torrent_reports r WHERE r.subscription_id = s.id \
                          AND r.happened_at > greatest(last.fired_at, $1 - interval '{TORRENT_DAYS} days')) >= $3::int) \
             ORDER BY s.id LIMIT $5"
        ),
        Trigger::Sharing { .. } => format!(
            "SELECT s.client_id, s.id AS subscription_id, \
                 'sharing:' || s.id || ':' || coalesce(last.id, 0) AS case_key, {extra} \
             FROM antishare_cases a JOIN subscriptions s ON s.id = a.subscription_id {CLIENT_OK} \
             LEFT JOIN LATERAL (SELECT f.id, f.fired_at FROM automation_fires f \
                 WHERE f.subscription_id = s.id AND f.rule_id = $4 ORDER BY f.id DESC LIMIT 1) last ON true \
             WHERE {LIVE} AND s.expire_at > $1 AND $2::timestamptz <= $1 \
               AND EXISTS (SELECT 1 FROM module_states m WHERE m.module = 'antishare' AND m.enabled) \
               AND a.score >= $3::int AND (a.decision IS NULL OR a.decision = 'measured') \
               AND NOT EXISTS (SELECT 1 FROM antishare_skips k WHERE k.client_id = s.client_id) \
               AND EXISTS (SELECT 1 FROM antishare_episodes e WHERE e.subscription_id = s.id \
                   AND {STRONG} AND e.ended_at > $1 - interval '1 day' \
                   AND (last.id IS NULL OR e.started_at > last.fired_at + interval '1 day')) \
             ORDER BY s.id LIMIT $5"
        ),
        _ => return None,
    })
}

pub fn scan_param(trigger: Trigger) -> i32 {
    let value = match trigger {
        Trigger::Expiring { days } | Trigger::Expired { days } | Trigger::Idle { days } => days,
        Trigger::Traffic { percent } => percent,
        Trigger::Torrents { reports } => reports,
        Trigger::Sharing { score } => score,
        _ => 0,
    };
    i32::try_from(value).unwrap_or(i32::MAX)
}

pub async fn scan_candidates(
    db: &mut impl Db,
    trigger: Trigger,
    rule_id: i64,
    now: DateTime<Utc>,
    from: DateTime<Utc>,
    limit: i64,
) -> StoreResult<Vec<Candidate>> {
    let Some(sql) = scan_sql(trigger) else {
        return Ok(Vec::new());
    };
    let query = sqlx::query_as::<_, CandidateRow>(&sql)
        .bind(now)
        .bind(from)
        .bind(scan_param(trigger));
    let query = if matches!(
        trigger,
        Trigger::Traffic { .. } | Trigger::Torrents { .. } | Trigger::Sharing { .. }
    ) {
        query.bind(rule_id).bind(limit)
    } else {
        query.bind(limit)
    };
    let rows = query.fetch_all(db.conn()).await?;
    Ok(rows.into_iter().map(Candidate::from).collect())
}

pub async fn recent_events(
    db: &mut impl Db,
    trigger: Trigger,
    currency: &str,
    now: DateTime<Utc>,
    since: DateTime<Utc>,
    limit: i64,
) -> StoreResult<Vec<Candidate>> {
    let live_sub = "(SELECT y.id FROM subscriptions y WHERE y.client_id = c.id AND y.ended_at IS NULL \
                    ORDER BY y.expire_at DESC NULLS LAST, y.id DESC LIMIT 1)";
    let sql = match trigger {
        Trigger::PaymentPaid => format!(
            "SELECT p.client_id, coalesce(o.subscription_id, {live_sub}) AS subscription_id, \
                 NULL::text AS case_key, \
                 CASE WHEN p.currency = $3 THEN p.amount_minor END AS amount, p.provider \
             FROM payments p JOIN clients c ON c.id = p.client_id AND c.deleted_at IS NULL AND c.status = 'active' \
             LEFT JOIN orders o ON o.id = p.order_id \
             WHERE p.paid_at > $1 AND p.paid_at <= $2 AND p.status IN ('paid', 'partially_refunded', 'refunded') \
             ORDER BY p.paid_at DESC LIMIT $4"
        ),
        Trigger::PaymentRefunded => format!(
            "SELECT p.client_id, coalesce(o.subscription_id, {live_sub}) AS subscription_id, \
                 NULL::text AS case_key, \
                 CASE WHEN p.currency = $3 THEN r.amount_minor END AS amount, p.provider \
             FROM refunds r JOIN payments p ON p.id = r.payment_id \
             JOIN clients c ON c.id = p.client_id AND c.deleted_at IS NULL AND c.status = 'active' \
             LEFT JOIN orders o ON o.id = p.order_id \
             WHERE r.created_at > $1 AND r.created_at <= $2 \
             ORDER BY r.created_at DESC LIMIT $4"
        ),
        Trigger::ClientRegistered => "SELECT c.id AS client_id, NULL::bigint AS subscription_id, \
                 NULL::text AS case_key, NULL::bigint AS amount, NULL::text AS provider \
             FROM clients c WHERE c.created_at > $1 AND c.created_at <= $2 AND c.deleted_at IS NULL \
                 AND NOT c.awaiting_payment AND c.status = 'active' AND length($3) > 0 \
             ORDER BY c.created_at DESC LIMIT $4"
            .to_string(),
        Trigger::TicketOpened => format!(
            "SELECT t.client_id, coalesce(t.subscription_id, {live_sub}) AS subscription_id, \
                 NULL::text AS case_key, NULL::bigint AS amount, NULL::text AS provider \
             FROM tickets t JOIN clients c ON c.id = t.client_id AND c.deleted_at IS NULL AND c.status = 'active' \
             WHERE t.created_at > $1 AND t.created_at <= $2 AND length($3) > 0 \
             ORDER BY t.created_at DESC LIMIT $4"
        ),
        Trigger::StatusChanged { status } => {
            let status = status.as_str();
            let rows: Vec<CandidateRow> = sqlx::query_as(&format!(
                "SELECT s.client_id, s.id AS subscription_id, NULL::text AS case_key, \
                     NULL::bigint AS amount, NULL::text AS provider \
                 FROM subscriptions s {CLIENT_OK} \
                 WHERE s.ended_at IS NULL AND s.remna_missing_at IS NULL AND {effective} = $2 \
                 ORDER BY s.id DESC LIMIT $3",
                effective = sn_store::effective_status("s", "$1")
            ))
            .bind(now)
            .bind(status)
            .bind(limit)
            .fetch_all(db.conn())
            .await?;
            return Ok(rows.into_iter().map(Candidate::from).collect());
        }
        _ => return Ok(Vec::new()),
    };
    let rows: Vec<CandidateRow> = sqlx::query_as(&sql)
        .bind(since)
        .bind(now)
        .bind(currency)
        .bind(limit)
        .fetch_all(db.conn())
        .await?;
    Ok(rows.into_iter().map(Candidate::from).collect())
}

pub async fn event_subscription(
    db: &mut impl Db,
    client_id: i64,
    hint: Option<i64>,
) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce( \
             (SELECT s.id FROM subscriptions s WHERE s.id = $2 AND s.client_id = $1), \
             (SELECT y.id FROM subscriptions y WHERE y.client_id = $1 AND y.ended_at IS NULL \
                 ORDER BY y.expire_at DESC NULLS LAST, y.id DESC LIMIT 1))",
    )
    .bind(client_id)
    .bind(hint)
    .fetch_one(db.conn())
    .await?)
}

pub async fn order_subscription(db: &mut impl Db, order_id: i64) -> StoreResult<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT subscription_id FROM orders WHERE id = $1")
            .bind(order_id)
            .fetch_optional(db.conn())
            .await?
            .flatten(),
    )
}

pub async fn ticket_subscription(db: &mut impl Db, ticket_id: i64) -> StoreResult<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT subscription_id FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_optional(db.conn())
            .await?
            .flatten(),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub facts: Facts,
    pub active: bool,
    pub live_subscription: bool,
    pub expire_at: Option<DateTime<Utc>>,
    pub online_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct FactsRow {
    client_id: i64,
    subscription_id: i64,
    source: String,
    locale: String,
    client_status: String,
    deleted: bool,
    has_telegram: bool,
    has_email: bool,
    paid_total: i64,
    paid_count: i64,
    balance: i64,
    days_registered: i64,
    tariff_id: Option<i64>,
    kind: Option<String>,
    status: Option<String>,
    expire_at: Option<DateTime<Utc>>,
    days_left: Option<i64>,
    autorenew: Option<bool>,
    traffic_used: Option<i64>,
    traffic_limit: Option<i64>,
    idle_days: Option<i64>,
    online_at: Option<DateTime<Utc>>,
    devices: Option<i32>,
    live: Option<bool>,
}

pub async fn load_facts(
    db: &mut impl Db,
    pairs: &[(i64, Option<i64>)],
    currency: &str,
    now: DateTime<Utc>,
) -> StoreResult<HashMap<(i64, Option<i64>), Loaded>> {
    if pairs.is_empty() {
        return Ok(HashMap::new());
    }
    let clients: Vec<i64> = pairs.iter().map(|(c, _)| *c).collect();
    let subs: Vec<i64> = pairs.iter().map(|(_, s)| s.unwrap_or(0)).collect();
    let rows: Vec<FactsRow> = sqlx::query_as(&format!(
        "SELECT x.client_id, x.subscription_id, c.registration_source AS source, c.locale, \
             c.status AS client_status, c.deleted_at IS NOT NULL AS deleted, \
             EXISTS (SELECT 1 FROM client_identities i WHERE i.client_id = c.id AND i.kind = 'telegram') AS has_telegram, \
             EXISTS (SELECT 1 FROM client_identities i WHERE i.client_id = c.id AND i.kind = 'email') AS has_email, \
             coalesce((SELECT sum(p.amount_minor - p.refunded_minor) FROM payments p WHERE p.client_id = c.id \
                 AND p.currency = $3 AND p.status IN ('paid', 'partially_refunded', 'refunded') \
                 AND p.provider <> 'balance'), 0)::bigint AS paid_total, \
             (SELECT count(*) FROM payments p WHERE p.client_id = c.id \
                 AND p.status IN ('paid', 'partially_refunded') AND p.provider <> 'balance') AS paid_count, \
             coalesce((SELECT b.amount_minor FROM client_balances b WHERE b.client_id = c.id \
                 AND b.wallet = 'main' AND b.currency = $3), 0) AS balance, \
             floor(extract(epoch FROM ($4 - c.created_at)) / 86400)::bigint AS days_registered, \
             s.tariff_id, s.kind, {status} AS status, s.expire_at, \
             CASE WHEN s.expire_at IS NOT NULL THEN ceil(extract(epoch FROM (s.expire_at - $4)) / 86400)::bigint END AS days_left, \
             s.autorenew_enabled AS autorenew, s.traffic_used_bytes AS traffic_used, \
             s.traffic_limit_bytes AS traffic_limit, \
             CASE WHEN s.online_at IS NOT NULL THEN floor(extract(epoch FROM ($4 - s.online_at)) / 86400)::bigint \
                  WHEN s.first_connected_at IS NULL THEN floor(extract(epoch FROM ($4 - s.created_at)) / 86400)::bigint \
             END AS idle_days, \
             s.online_at, s.devices_count AS devices, \
             (s.ended_at IS NULL AND s.remna_missing_at IS NULL) AS live \
         FROM unnest($1::bigint[], $2::bigint[]) AS x(client_id, subscription_id) \
         JOIN clients c ON c.id = x.client_id \
         LEFT JOIN subscriptions s ON s.id = x.subscription_id AND s.client_id = x.client_id",
        status = sn_store::effective_status("s", "$4")
    ))
    .bind(&clients)
    .bind(&subs)
    .bind(currency)
    .bind(now)
    .fetch_all(db.conn())
    .await?;
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        let sub = (row.subscription_id > 0).then_some(row.subscription_id);
        let percent = match (row.traffic_used, row.traffic_limit) {
            (Some(used), Some(limit)) if limit > 0 => Some(
                i64::try_from(i128::from(used.max(0)) * 100 / i128::from(limit))
                    .unwrap_or(i64::MAX),
            ),
            _ => None,
        };
        let has_sub = sub.is_some() && row.kind.is_some();
        let facts = Facts {
            subscription_id: sub.filter(|_| has_sub),
            tariff: row.tariff_id,
            kind: row.kind,
            status: row.status,
            days_left: row.days_left,
            autorenew: if has_sub { row.autorenew } else { None },
            traffic_percent: percent,
            traffic_used: row.traffic_used,
            traffic_limit: row.traffic_limit,
            idle_days: row.idle_days,
            devices: row.devices.map(i64::from),
            paid_total: row.paid_total,
            paid_count: row.paid_count,
            balance: row.balance,
            source: row.source,
            locale: row.locale,
            has_telegram: row.has_telegram,
            has_email: row.has_email,
            days_registered: row.days_registered,
            amount: None,
            provider: None,
        };
        out.insert(
            (row.client_id, sub),
            Loaded {
                facts,
                active: !row.deleted && row.client_status == "active",
                live_subscription: row.live.unwrap_or(false),
                expire_at: row.expire_at,
                online_at: row.online_at,
            },
        );
    }
    Ok(out)
}

pub fn status_of(raw: Option<&str>) -> Option<SubscriptionStatus> {
    SubscriptionStatus::ALL
        .into_iter()
        .find(|s| Some(s.as_str()) == raw)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JournalStep {
    pub position: i16,
    pub action: Action,
    pub due_at: DateTime<Utc>,
    pub state: String,
    pub note: Option<String>,
    pub done_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JournalItem {
    pub id: i64,
    pub rule_id: Option<i64>,
    pub rule_name: String,
    pub client_id: i64,
    pub client: Option<ClientPerson>,
    pub subscription_id: Option<i64>,
    pub source: String,
    pub fired_at: DateTime<Utc>,
    pub steps: Vec<JournalStep>,
}

#[derive(sqlx::FromRow)]
struct FireRow {
    id: i64,
    rule_id: Option<i64>,
    rule_name: String,
    client_id: i64,
    subscription_id: Option<i64>,
    source: String,
    fired_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct StepRow {
    fire_id: i64,
    position: i16,
    action: serde_json::Value,
    due_at: DateTime<Utc>,
    state: String,
    note: Option<String>,
    done_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct JournalFilter {
    pub rule: Option<i64>,
    pub client: Option<i64>,
    pub waiting: bool,
}

pub async fn journal(
    db: &mut impl Db,
    filter: JournalFilter,
    page: PageRequest,
) -> StoreResult<Page<JournalItem>> {
    let fires: Vec<FireRow> = sqlx::query_as(
        "SELECT f.id, f.rule_id, f.rule_name, f.client_id, f.subscription_id, f.source, f.fired_at \
         FROM automation_fires f \
         WHERE ($1::bigint IS NULL OR f.rule_id = $1) AND ($2::bigint IS NULL OR f.client_id = $2) \
           AND (NOT $3 OR EXISTS (SELECT 1 FROM automation_steps w WHERE w.fire_id = f.id AND w.state = 'waiting')) \
           AND ($4::bigint IS NULL OR f.id < $4) \
         ORDER BY f.id DESC LIMIT $5",
    )
    .bind(filter.rule)
    .bind(filter.client)
    .bind(filter.waiting)
    .bind(page.after)
    .bind(page.fetch_limit())
    .fetch_all(db.conn())
    .await?;
    let ids: Vec<i64> = fires.iter().map(|f| f.id).collect();
    let steps: Vec<StepRow> = if ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT fire_id, position, action, due_at, state, note, done_at FROM automation_steps \
             WHERE fire_id = ANY($1) ORDER BY fire_id, position",
        )
        .bind(&ids)
        .fetch_all(db.conn())
        .await?
    };
    let mut by_fire: HashMap<i64, Vec<JournalStep>> = HashMap::new();
    for step in steps {
        let Ok(action) = serde_json::from_value::<Action>(step.action) else {
            continue;
        };
        by_fire.entry(step.fire_id).or_default().push(JournalStep {
            position: step.position,
            action,
            due_at: step.due_at,
            state: step.state,
            note: step.note,
            done_at: step.done_at,
        });
    }
    let items: Vec<JournalItem> = fires
        .into_iter()
        .map(|f| JournalItem {
            steps: by_fire.remove(&f.id).unwrap_or_default(),
            id: f.id,
            rule_id: f.rule_id,
            rule_name: f.rule_name,
            client_id: f.client_id,
            client: None,
            subscription_id: f.subscription_id,
            source: f.source,
            fired_at: f.fired_at,
        })
        .collect();
    let mut page = Page::from_overfetch(items, page, |i| i.id);
    let people_ids: Vec<ClientId> = page.items.iter().map(|i| ClientId(i.client_id)).collect();
    let people = db.clients().people(&people_ids).await?;
    for item in &mut page.items {
        item.client = people.get(&ClientId(item.client_id)).cloned();
    }
    Ok(page)
}

#[derive(sqlx::FromRow)]
struct StatsRow {
    rule_id: i64,
    fires: i64,
    last_fired_at: Option<DateTime<Utc>>,
    waiting: i64,
    measures: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RuleCounts {
    pub fires: i64,
    pub last_fired_at: Option<DateTime<Utc>>,
    pub waiting: i64,
    pub measures: i64,
}

pub async fn rule_counts(db: &mut impl Db) -> StoreResult<HashMap<i64, RuleCounts>> {
    let rows: Vec<StatsRow> = sqlx::query_as(
        "SELECT r.id AS rule_id, \
             (SELECT count(*) FROM automation_fires f WHERE f.rule_id = r.id) AS fires, \
             (SELECT max(f.fired_at) FROM automation_fires f WHERE f.rule_id = r.id) AS last_fired_at, \
             (SELECT count(*) FROM automation_steps st JOIN automation_fires f ON f.id = st.fire_id \
                 WHERE f.rule_id = r.id AND st.state = 'waiting') AS waiting, \
             (SELECT count(*) FROM automation_measures m WHERE m.rule_id = r.id AND m.lifted_at IS NULL) AS measures \
         FROM automation_rules r",
    )
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.rule_id,
                RuleCounts {
                    fires: r.fires,
                    last_fired_at: r.last_fired_at,
                    waiting: r.waiting,
                    measures: r.measures,
                },
            )
        })
        .collect())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Totals {
    pub waiting: i64,
    pub measures: i64,
}

pub async fn totals(db: &mut impl Db) -> StoreResult<Totals> {
    Ok(sqlx::query_as(
        "SELECT (SELECT count(*) FROM automation_steps WHERE state = 'waiting') AS waiting, \
                (SELECT count(*) FROM automation_measures WHERE lifted_at IS NULL) AS measures",
    )
    .fetch_one(db.conn())
    .await?)
}

pub async fn fire_client(
    db: &mut impl Db,
    fire_id: i64,
) -> StoreResult<Option<(i64, Option<i64>)>> {
    Ok(
        sqlx::query_as("SELECT client_id, rule_id FROM automation_fires WHERE id = $1")
            .bind(fire_id)
            .fetch_optional(db.conn())
            .await?,
    )
}

pub async fn prune(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<u64> {
    let old = now - Duration::days(super::KEEP_DAYS);
    let mut removed = sqlx::query(
        "DELETE FROM automation_fires WHERE id IN (SELECT f.id FROM automation_fires f \
             WHERE f.fired_at < $1 AND NOT EXISTS (SELECT 1 FROM automation_steps st \
                 WHERE st.fire_id = f.id AND st.state = 'waiting') \
             ORDER BY f.id LIMIT 2000)",
    )
    .bind(old)
    .execute(db.conn())
    .await?
    .rows_affected();
    removed += sqlx::query(
        "DELETE FROM automation_measures WHERE id IN (SELECT id FROM automation_measures \
             WHERE lifted_at < $1 ORDER BY id LIMIT 2000)",
    )
    .bind(old)
    .execute(db.conn())
    .await?
    .rows_affected();
    removed += sqlx::query(
        "DELETE FROM automation_notices WHERE id IN (SELECT id FROM automation_notices \
             WHERE created_at < $1 ORDER BY id LIMIT 2000)",
    )
    .bind(now - Duration::days(30))
    .execute(db.conn())
    .await?
    .rows_affected();
    Ok(removed)
}
