use super::body::{Body, Occasion};
use crate::catalog::analytics::lists::{NAME, NAME_JOIN};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use sn_domain::client::Locale;
use sn_domain::ids::ClientId;
use sn_store::{Db, StoreError, StoreResult};
use std::collections::HashMap;

pub const PAUSE_KEY: &str = "surveys.pause_days";
pub const PAUSE_DAYS: i32 = 30;
pub const PAUSE_MAX: i32 = 365;
pub const ANSWER_DAYS: i64 = 14;
const LATE_HOURS: i64 = 72;

const RECEIVED: &str = "i.opened_at IS NOT NULL AND (i.shown_at IS NOT NULL OR EXISTS (SELECT 1 \
     FROM broadcast_recipients r WHERE r.broadcast_id = i.broadcast_id AND r.channel IN ('bot', 'email') \
     AND r.client_id = i.client_id AND r.state = 'sent'))";

const ANSWERED: &str = "EXISTS (SELECT 1 FROM survey_answers a WHERE a.invite_id = i.id \
     AND (cardinality(a.options) > 0 OR a.words IS NOT NULL))";

pub async fn pause_days(db: &mut impl Db) -> StoreResult<i32> {
    Ok(db
        .settings()
        .get(PAUSE_KEY)
        .await?
        .and_then(|value| value.as_i64())
        .and_then(|days| i32::try_from(days).ok())
        .filter(|days| (0..=PAUSE_MAX).contains(days))
        .unwrap_or(PAUSE_DAYS))
}

fn willing(client: &str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM survey_optouts o WHERE o.client_id = {client})")
}

fn free(client: &str, survey: &str) -> String {
    format!(
        "{} AND NOT EXISTS (SELECT 1 FROM survey_invites p WHERE p.client_id = {client} \
         AND (p.state = 'open' OR (p.state = 'declined' AND p.survey_id = {survey})))",
        willing(client)
    )
}

fn rested(client: &str, days: i32) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM survey_invites p WHERE p.client_id = {client} \
             AND p.opened_at > now() - make_interval(days => {days})) \
         AND NOT EXISTS (SELECT 1 FROM leaving_asks l WHERE l.client_id = {client} \
             AND l.queued_at > now() - make_interval(days => {days}))"
    )
}

pub fn ready(client: &str, survey: i64, days: i32) -> String {
    format!(
        "{} AND {}",
        free(client, &survey.to_string()),
        rested(client, days)
    )
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct SurveyRow {
    id: i64,
    title: String,
    occasion: String,
    days: i32,
    enabled: bool,
    version: i32,
    body: serde_json::Value,
    received: i64,
    answered: i64,
    locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Survey {
    pub id: i64,
    pub title: String,
    pub occasion: Occasion,
    pub days: i32,
    pub enabled: bool,
    pub version: i32,
    pub body: Body,
    pub received: i64,
    pub answered: i64,
    pub locked: bool,
}

fn body_of(value: serde_json::Value) -> StoreResult<Body> {
    serde_json::from_value(value).map_err(|e| StoreError::Decode(format!("вопросы опроса: {e}")))
}

fn body_json(body: &Body) -> StoreResult<serde_json::Value> {
    serde_json::to_value(body).map_err(|e| StoreError::Invalid(e.to_string()))
}

impl SurveyRow {
    fn view(self) -> StoreResult<Survey> {
        Ok(Survey {
            id: self.id,
            title: self.title,
            occasion: Occasion::parse(&self.occasion)
                .ok_or_else(|| StoreError::Decode("повод опроса".into()))?,
            days: self.days,
            enabled: self.enabled,
            version: self.version,
            body: body_of(self.body)?,
            received: self.received,
            answered: self.answered,
            locked: self.locked,
        })
    }
}

fn survey_sql(tail: &str) -> String {
    format!(
        "SELECT s.id, s.title, s.occasion, s.days, s.enabled, s.version, v.body, \
             k.received, k.answered, k.locked \
         FROM surveys s JOIN survey_versions v ON v.survey_id = s.id AND v.version = s.version \
         CROSS JOIN LATERAL (SELECT count(*) FILTER (WHERE {RECEIVED} OR {ANSWERED}) AS received, \
             count(*) FILTER (WHERE {ANSWERED}) AS answered, \
             COALESCE(bool_or(i.expires_at > now() OR {ANSWERED}), false) AS locked \
             FROM survey_invites i WHERE i.survey_id = s.id) k {tail}"
    )
}

pub async fn list(db: &mut impl Db) -> StoreResult<Vec<Survey>> {
    let rows: Vec<SurveyRow> = sqlx::query_as(&survey_sql("ORDER BY s.enabled DESC, s.id DESC"))
        .fetch_all(db.conn())
        .await?;
    rows.into_iter().map(SurveyRow::view).collect()
}

pub async fn get(db: &mut impl Db, id: i64) -> StoreResult<Survey> {
    let row: Option<SurveyRow> = sqlx::query_as(&survey_sql("WHERE s.id = $1"))
        .bind(id)
        .fetch_optional(db.conn())
        .await?;
    row.ok_or(StoreError::NotFound("опрос"))?.view()
}

pub async fn lock(db: &mut impl Db, id: i64) -> StoreResult<()> {
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM surveys WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(db.conn())
        .await?;
    found.map(|_| ()).ok_or(StoreError::NotFound("опрос"))
}

pub async fn total(db: &mut impl Db) -> StoreResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM surveys")
        .fetch_one(db.conn())
        .await?)
}

pub async fn versions(db: &mut impl Db, id: i64) -> StoreResult<Vec<Body>> {
    let rows: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT body FROM survey_versions WHERE survey_id = $1 ORDER BY version",
    )
    .bind(id)
    .fetch_all(db.conn())
    .await?;
    rows.into_iter().map(body_of).collect()
}

pub async fn create(
    db: &mut impl Db,
    title: &str,
    occasion: Occasion,
    days: i32,
    body: &Body,
) -> StoreResult<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO surveys (title, occasion, days) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(title)
    .bind(occasion.as_str())
    .bind(days)
    .fetch_one(db.conn())
    .await?;
    add_version(db, id, 1, body).await?;
    Ok(id)
}

async fn add_version(db: &mut impl Db, id: i64, version: i32, body: &Body) -> StoreResult<()> {
    sqlx::query("INSERT INTO survey_versions (survey_id, version, body) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(version)
        .bind(body_json(body)?)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn update(
    db: &mut impl Db,
    current: &Survey,
    title: &str,
    occasion: Occasion,
    days: i32,
    body: &Body,
) -> StoreResult<()> {
    let version = if *body == current.body {
        current.version
    } else {
        add_version(db, current.id, current.version + 1, body).await?;
        current.version + 1
    };
    sqlx::query(
        "UPDATE surveys SET title = $2, occasion = $3, days = $4, version = $5 WHERE id = $1",
    )
    .bind(current.id)
    .bind(title)
    .bind(occasion.as_str())
    .bind(days)
    .bind(version)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn rival(db: &mut impl Db, id: i64, occasion: Occasion) -> StoreResult<Option<String>> {
    if matches!(occasion, Occasion::Manual | Occasion::FirstPurchase) {
        return Ok(None);
    }
    Ok(sqlx::query_scalar(
        "SELECT title FROM surveys WHERE enabled AND occasion = $1 AND id <> $2 LIMIT 1",
    )
    .bind(occasion.as_str())
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn enable(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query("UPDATE surveys SET enabled = true, enabled_at = now() WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn disable(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query("UPDATE surveys SET enabled = false WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    drop_waiting(db, id).await?;
    drop_stale(db).await
}

pub async fn drop_waiting(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query(
        "UPDATE survey_invites SET state = 'skipped' WHERE survey_id = $1 AND state = 'waiting'",
    )
    .bind(id)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn drop_stale(db: &mut impl Db) -> StoreResult<()> {
    sqlx::query(
        "WITH gone AS (UPDATE broadcast_recipients r SET state = 'skipped', error = 'опрос был выключен', \
             done_at = now() FROM survey_batches b JOIN question_batches q ON q.broadcast_id = b.broadcast_id \
             JOIN broadcasts k ON k.id = b.broadcast_id AND k.status = 'sending' \
             WHERE r.broadcast_id = b.broadcast_id AND NOT q.open AND r.state = 'pending' \
             RETURNING r.broadcast_id, r.client_id) \
         DELETE FROM survey_invites i USING gone g WHERE i.broadcast_id = g.broadcast_id \
             AND i.client_id = g.client_id AND i.shown_at IS NULL \
             AND NOT EXISTS (SELECT 1 FROM survey_answers a WHERE a.invite_id = i.id)",
    )
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn delete(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query(
        "DELETE FROM broadcasts WHERE id IN (SELECT broadcast_id FROM survey_batches WHERE survey_id = $1)",
    )
    .bind(id)
    .execute(db.conn())
    .await?;
    sqlx::query("DELETE FROM surveys WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn mailing(db: &mut impl Db, id: i64) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM broadcasts b, jsonb_array_elements(b.buttons) k \
             WHERE b.status IN ('sending', 'scheduled') AND k ->> 'section' = 'survey:' || $1::text)",
    )
    .bind(id)
    .fetch_one(db.conn())
    .await?)
}

pub async fn sending(db: &mut impl Db, id: i64) -> StoreResult<bool> {
    if mailing(db, id).await? {
        return Ok(true);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM survey_batches b JOIN broadcast_recipients r \
             ON r.broadcast_id = b.broadcast_id WHERE b.survey_id = $1 AND r.state = 'sending')",
    )
    .bind(id)
    .fetch_one(db.conn())
    .await?)
}

pub async fn note(
    db: &mut impl Db,
    client: ClientId,
    occasion: Occasion,
    case: &str,
    delay: Duration,
) -> StoreResult<bool> {
    Ok(sqlx::query(&format!(
        "INSERT INTO survey_invites (survey_id, version, client_id, case_key, state, due_at) \
         SELECT s.id, s.version, $1, $3, 'waiting', now() + make_interval(secs => $4) \
         FROM surveys s JOIN module_states m ON m.module = 'leaving' AND m.enabled \
         WHERE s.enabled AND s.occasion = $2 AND {} \
         ON CONFLICT (survey_id, client_id, case_key) DO UPDATE SET state = 'waiting', \
             due_at = EXCLUDED.due_at, created_at = now() \
         WHERE survey_invites.state IN ('waiting', 'skipped')",
        willing("$1")
    ))
    .bind(client.0)
    .bind(occasion.as_str())
    .bind(case)
    .bind(delay.num_seconds() as f64)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn note_purchases(db: &mut impl Db) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "INSERT INTO survey_invites (survey_id, version, client_id, case_key, state, due_at) \
         SELECT s.id, s.version, o.client_id, 'first', 'waiting', now() \
         FROM surveys s JOIN module_states m ON m.module = 'leaving' AND m.enabled \
         JOIN orders o ON o.paid_at >= GREATEST(s.enabled_at, \
                 now() - make_interval(days => s.days, hours => {LATE_HOURS})) \
             AND o.paid_at <= now() - make_interval(days => s.days) \
             AND o.kind IN ('new', 'renewal', 'change') \
         JOIN clients c ON c.id = o.client_id AND c.deleted_at IS NULL \
             AND c.registration_source NOT IN ('import', 'migration') \
         WHERE s.enabled AND s.occasion = 'first_purchase' \
           AND NOT EXISTS (SELECT 1 FROM orders e WHERE e.client_id = o.client_id \
               AND e.kind IN ('new', 'renewal', 'change') AND e.paid_at IS NOT NULL \
               AND (e.paid_at, e.id) < (o.paid_at, o.id)) \
           AND NOT EXISTS (SELECT 1 FROM subscriptions p WHERE p.client_id = o.client_id \
               AND p.kind = 'paid' AND p.created_at < o.created_at) \
           AND NOT EXISTS (SELECT 1 FROM survey_invites i WHERE i.survey_id = s.id \
               AND i.client_id = o.client_id AND i.case_key = 'first') \
         ON CONFLICT DO NOTHING"
    ))
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn expire(db: &mut impl Db) -> StoreResult<u64> {
    Ok(sqlx::query(
        "UPDATE survey_invites SET state = 'expired' WHERE state = 'open' AND expires_at <= now()",
    )
    .execute(db.conn())
    .await?
    .rows_affected())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Opened {
    pub id: i64,
    pub survey_id: i64,
    pub client_id: i64,
    pub version: i32,
    pub since: DateTime<Utc>,
    pub chat: Option<i64>,
    pub locale: String,
    pub ok: bool,
}

pub async fn due(
    db: &mut impl Db,
    client: Option<ClientId>,
    limit: i64,
) -> StoreResult<Vec<Opened>> {
    let days = pause_days(db).await?;
    Ok(sqlx::query_as(&format!(
        "SELECT i.id, i.survey_id, i.client_id, s.version, GREATEST(COALESCE(m.updated_at, s.created_at), \
             COALESCE(s.enabled_at, s.created_at)) AS since, \
             CASE WHEN c.bot_unreachable THEN NULL ELSE (SELECT t.value::bigint FROM client_identities t \
                 WHERE t.client_id = c.id AND t.kind = 'telegram' AND t.value ~ '^[0-9]{{1,15}}$' \
                 ORDER BY t.id LIMIT 1) END AS chat, \
             CASE WHEN c.locale = 'en' AND EXISTS (SELECT 1 FROM settings e WHERE e.key = 'core.languages' \
                 AND e.value ->> 'english' = 'true') THEN 'en' ELSE 'ru' END AS locale, \
             (s.enabled AND COALESCE(m.enabled, false) AND i.created_at >= m.updated_at \
              AND i.due_at > now() - make_interval(hours => {LATE_HOURS}) \
              AND c.deleted_at IS NULL AND c.status = 'active' AND NOT c.awaiting_payment \
              AND {free} AND (s.occasion = 'leaving' OR ({rested})) \
              AND (s.occasion <> 'ticket_closed' OR EXISTS (SELECT 1 FROM tickets k \
                  WHERE 't:' || k.id = i.case_key AND k.status = 'closed' \
                  AND EXISTS (SELECT 1 FROM ticket_messages w WHERE w.ticket_id = k.id \
                      AND w.author = 'support')))) AS ok \
         FROM survey_invites i JOIN surveys s ON s.id = i.survey_id \
         JOIN clients c ON c.id = i.client_id \
         LEFT JOIN module_states m ON m.module = 'leaving' \
         WHERE i.state = 'waiting' AND i.due_at <= now() AND ($1::bigint IS NULL OR i.client_id = $1) \
         ORDER BY i.due_at, i.id LIMIT $2 FOR UPDATE OF i SKIP LOCKED",
        free = free("i.client_id", "i.survey_id"),
        rested = rested("i.client_id", days),
    ))
    .bind(client.map(|c| c.0))
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn skip(db: &mut impl Db, ids: &[i64]) -> StoreResult<()> {
    sqlx::query("UPDATE survey_invites SET state = 'skipped' WHERE id = ANY($1)")
        .bind(ids)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn open(db: &mut impl Db, people: &[Opened]) -> StoreResult<()> {
    let ids: Vec<i64> = people.iter().map(|p| p.id).collect();
    let versions: Vec<i32> = people.iter().map(|p| p.version).collect();
    sqlx::query(&format!(
        "UPDATE survey_invites i SET state = 'open', version = t.v, opened_at = now(), \
             expires_at = now() + make_interval(days => {ANSWER_DAYS}) \
         FROM unnest($1::bigint[], $2::integer[]) AS t(id, v) WHERE i.id = t.id"
    ))
    .bind(&ids)
    .bind(&versions)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub struct BatchKey<'a> {
    pub survey: i64,
    pub version: i32,
    pub day: NaiveDate,
    pub locale: Locale,
    pub since: DateTime<Utc>,
    pub text: &'a str,
}

pub async fn batch(db: &mut impl Db, key: &BatchKey<'_>) -> StoreResult<i64> {
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT broadcast_id FROM survey_batches WHERE survey_id = $1 AND version = $2 AND day = $3 \
         AND locale = $4 AND since = $5",
    )
    .bind(key.survey)
    .bind(key.version)
    .bind(key.day)
    .bind(key.locale.as_str())
    .bind(key.since)
    .fetch_optional(db.conn())
    .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO broadcasts (text, audience, channel, status) \
         VALUES ($1, '{\"kind\": \"all\"}'::jsonb, 'bot', 'done') RETURNING id",
    )
    .bind(key.text)
    .fetch_one(db.conn())
    .await?;
    sqlx::query(
        "INSERT INTO survey_batches (broadcast_id, survey_id, version, day, locale, since) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(key.survey)
    .bind(key.version)
    .bind(key.day)
    .bind(key.locale.as_str())
    .bind(key.since)
    .execute(db.conn())
    .await?;
    Ok(id)
}

pub async fn tie(db: &mut impl Db, batch: i64, ids: &[i64]) -> StoreResult<()> {
    sqlx::query("UPDATE survey_invites SET broadcast_id = $1 WHERE id = ANY($2)")
        .bind(batch)
        .bind(ids)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn batch_body(db: &mut impl Db, batch: i64) -> StoreResult<Option<(Body, Locale)>> {
    let row: Option<(serde_json::Value, String)> = sqlx::query_as(
        "SELECT v.body, b.locale FROM survey_batches b JOIN survey_versions v \
         ON v.survey_id = b.survey_id AND v.version = b.version WHERE b.broadcast_id = $1",
    )
    .bind(batch)
    .fetch_optional(db.conn())
    .await?;
    row.map(|(body, locale)| Ok((body_of(body)?, Locale::parse(&locale).unwrap_or_default())))
        .transpose()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Batch(i64),
    Invite(i64),
    Survey(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct InviteRow {
    id: i64,
    state: String,
    survey_id: i64,
    live: bool,
    fresh: bool,
    draft: Vec<String>,
    body: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub id: i64,
    pub state: String,
    pub survey: i64,
    pub live: bool,
    pub fresh: bool,
    pub draft: Vec<String>,
    pub body: Body,
}

pub async fn invite(
    db: &mut impl Db,
    client: ClientId,
    target: Target,
) -> StoreResult<Option<Invite>> {
    let (condition, id) = match target {
        Target::Batch(id) => ("i.broadcast_id = $2", id),
        Target::Invite(id) => ("i.id = $2", id),
        Target::Survey(id) => ("i.survey_id = $2", id),
    };
    let row: Option<InviteRow> = sqlx::query_as(&format!(
        "SELECT i.id, i.state, i.survey_id, s.enabled AS live, i.expires_at > now() AS fresh, i.draft, v.body \
         FROM survey_invites i JOIN surveys s ON s.id = i.survey_id \
         JOIN survey_versions v ON v.survey_id = i.survey_id AND v.version = i.version \
         WHERE i.client_id = $1 AND {condition} AND i.opened_at IS NOT NULL \
         ORDER BY i.opened_at DESC, i.id DESC LIMIT 1 FOR UPDATE OF i"
    ))
    .bind(client.0)
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    row.map(|row| {
        Ok(Invite {
            id: row.id,
            state: row.state,
            survey: row.survey_id,
            live: row.live,
            fresh: row.fresh,
            draft: row.draft,
            body: body_of(row.body)?,
        })
    })
    .transpose()
}

pub async fn come(db: &mut impl Db, client: ClientId, survey: i64) -> StoreResult<bool> {
    Ok(sqlx::query(&format!(
        "INSERT INTO survey_invites (survey_id, version, client_id, case_key, state, due_at, opened_at, expires_at) \
         SELECT s.id, s.version, c.id, 'own:' || to_char(now(), 'YYYY-MM-DD'), 'open', now(), now(), \
             now() + make_interval(days => {ANSWER_DAYS}) \
         FROM surveys s JOIN clients c ON c.id = $1 AND c.deleted_at IS NULL AND c.status = 'active' \
             AND NOT c.awaiting_payment \
         WHERE s.id = $2 AND s.enabled AND s.occasion = 'manual' ON CONFLICT DO NOTHING"
    ))
    .bind(client.0)
    .bind(survey)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn pending(db: &mut impl Db, client: ClientId) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT i.id FROM survey_invites i JOIN surveys s ON s.id = i.survey_id AND s.enabled \
         JOIN clients c ON c.id = i.client_id AND c.status = 'active' AND c.deleted_at IS NULL \
             AND NOT c.awaiting_payment \
         WHERE i.client_id = $1 AND i.state = 'open' AND i.expires_at > now() \
         ORDER BY i.opened_at, i.id LIMIT 1",
    )
    .bind(client.0)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn answered(db: &mut impl Db, invite: i64) -> StoreResult<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT question FROM survey_answers WHERE invite_id = $1")
            .bind(invite)
            .fetch_all(db.conn())
            .await?,
    )
}

pub async fn answer(
    db: &mut impl Db,
    invite: i64,
    question: &str,
    options: &[String],
    words: Option<&str>,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO survey_answers (invite_id, question, options, words) VALUES ($1, $2, $3, $4) \
         ON CONFLICT DO NOTHING",
    )
    .bind(invite)
    .bind(question)
    .bind(options)
    .bind(words)
    .execute(db.conn())
    .await?;
    set_draft(db, invite, &[]).await
}

pub async fn set_draft(db: &mut impl Db, invite: i64, draft: &[String]) -> StoreResult<()> {
    sqlx::query("UPDATE survey_invites SET draft = $2 WHERE id = $1")
        .bind(invite)
        .bind(draft)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn shown(db: &mut impl Db, invite: i64) -> StoreResult<()> {
    sqlx::query("UPDATE survey_invites SET shown_at = now() WHERE id = $1 AND shown_at IS NULL")
        .bind(invite)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn finish(db: &mut impl Db, invite: i64, state: &str) -> StoreResult<()> {
    sqlx::query(
        "UPDATE survey_invites SET state = $2, draft = '{}', \
             finished_at = CASE WHEN $2 = 'done' THEN now() END WHERE id = $1",
    )
    .bind(invite)
    .bind(state)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn opted_out(db: &mut impl Db, client: ClientId) -> StoreResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM survey_optouts WHERE client_id = $1)")
            .bind(client.0)
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn opt_out(db: &mut impl Db, client: ClientId) -> StoreResult<()> {
    sqlx::query("INSERT INTO survey_optouts (client_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(client.0)
        .execute(db.conn())
        .await?;
    sqlx::query(
        "UPDATE survey_invites SET state = CASE state WHEN 'open' THEN 'declined' ELSE 'skipped' END, \
             draft = '{}' WHERE client_id = $1 AND state IN ('open', 'waiting')",
    )
    .bind(client.0)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn of_broadcast(db: &mut impl Db, broadcast: i64) -> StoreResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT substring(k ->> 'section' FROM '^survey:([0-9]{1,18})$')::bigint \
         FROM broadcasts b, jsonb_array_elements(b.buttons) k \
         WHERE b.id = $1 AND k ->> 'section' ~ '^survey:[0-9]{1,18}$' LIMIT 1",
    )
    .bind(broadcast)
    .fetch_optional(db.conn())
    .await?)
}

const TURN: &str = "hashtextextended('surveys:' || current_schema(), 0)";

pub async fn hold(db: &mut impl Db) -> StoreResult<()> {
    sqlx::query(&format!("SELECT pg_advisory_xact_lock({TURN})"))
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn try_hold(db: &mut impl Db) -> StoreResult<bool> {
    Ok(
        sqlx::query_scalar(&format!("SELECT pg_try_advisory_xact_lock({TURN})"))
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn has_due(db: &mut impl Db, client: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM survey_invites WHERE client_id = $1 AND state = 'waiting' \
         AND due_at <= now())",
    )
    .bind(client.0)
    .fetch_one(db.conn())
    .await?)
}

fn asked_here(client: &str, broadcast: &str) -> String {
    format!(
        "({} AND EXISTS (SELECT 1 FROM survey_invites i WHERE i.broadcast_id = {broadcast} \
             AND i.client_id = {client} AND i.state = 'open' AND i.expires_at > now() \
             AND NOT EXISTS (SELECT 1 FROM survey_answers a WHERE a.invite_id = i.id)))",
        willing(client)
    )
}

pub async fn fits(db: &mut impl Db, broadcast: i64, client: &str) -> StoreResult<Option<String>> {
    let Some(survey) = of_broadcast(db, broadcast).await? else {
        return Ok(None);
    };
    let days = pause_days(db).await?;
    Ok(Some(format!(
        "(({}) OR {})",
        ready(client, survey, days),
        asked_here(client, &broadcast.to_string())
    )))
}

pub async fn outdated(db: &mut impl Db, broadcast: i64, clients: &[i64]) -> StoreResult<Vec<i64>> {
    let survey: Option<i64> =
        sqlx::query_scalar("SELECT survey_id FROM survey_batches WHERE broadcast_id = $1")
            .bind(broadcast)
            .fetch_optional(db.conn())
            .await?;
    let survey = match survey {
        Some(survey) => survey,
        None => match of_broadcast(db, broadcast).await? {
            Some(survey) => survey,
            None => return Ok(Vec::new()),
        },
    };
    Ok(sqlx::query_scalar(&format!(
        "SELECT c.id FROM unnest($1::bigint[]) AS c(id) WHERE NOT (EXISTS (SELECT 1 FROM surveys s \
             JOIN module_states m ON m.module = 'leaving' AND m.enabled WHERE s.id = $3 AND s.enabled) \
             AND {})",
        asked_here("c.id", "$2")
    ))
    .bind(clients)
    .bind(broadcast)
    .bind(survey)
    .fetch_all(db.conn())
    .await?)
}

pub async fn launch(db: &mut impl Db, broadcast: i64) -> StoreResult<u64> {
    let Some(survey) = of_broadcast(db, broadcast).await? else {
        return Ok(0);
    };
    hold(db).await?;
    let days = pause_days(db).await?;
    let removed = sqlx::query(&format!(
        "DELETE FROM broadcast_recipients r WHERE r.broadcast_id = $1 AND NOT ({})",
        ready("r.client_id", survey, days)
    ))
    .bind(broadcast)
    .execute(db.conn())
    .await?
    .rows_affected();
    invite_all(db, broadcast, survey).await?;
    Ok(removed)
}

async fn invite_all(db: &mut impl Db, broadcast: i64, survey: i64) -> StoreResult<()> {
    sqlx::query(&format!(
        "INSERT INTO survey_invites (survey_id, version, client_id, case_key, state, due_at, opened_at, \
             expires_at, broadcast_id) \
         SELECT DISTINCT s.id, s.version, r.client_id, 'bc:' || $1::text, 'open', now(), now(), \
             now() + make_interval(days => {ANSWER_DAYS}), $1::bigint \
         FROM broadcast_recipients r JOIN surveys s ON s.id = $2 AND s.enabled \
         WHERE r.broadcast_id = $1 AND r.state = 'pending' ON CONFLICT DO NOTHING"
    ))
    .bind(broadcast)
    .bind(survey)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn resume(db: &mut impl Db, broadcast: i64) -> StoreResult<()> {
    match of_broadcast(db, broadcast).await? {
        Some(survey) => invite_all(db, broadcast, survey).await,
        None => Ok(()),
    }
}

pub async fn stopped(db: &mut impl Db, broadcast: i64) -> StoreResult<()> {
    sqlx::query(
        "DELETE FROM survey_invites i WHERE i.broadcast_id = $1 AND i.shown_at IS NULL \
         AND NOT EXISTS (SELECT 1 FROM survey_answers a WHERE a.invite_id = i.id) \
         AND NOT EXISTS (SELECT 1 FROM broadcast_recipients r WHERE r.broadcast_id = $1 \
             AND r.channel IN ('bot', 'email') AND r.client_id = i.client_id AND r.state <> 'skipped')",
    )
    .bind(broadcast)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow, serde::Serialize)]
pub struct ManualSurvey {
    pub id: i64,
    pub title: String,
}

pub async fn manual(db: &mut impl Db) -> StoreResult<Vec<ManualSurvey>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.title FROM surveys s JOIN module_states m ON m.module = 'leaving' AND m.enabled \
         WHERE s.enabled AND s.occasion = 'manual' ORDER BY s.id DESC",
    )
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, sqlx::FromRow, serde::Serialize)]
pub struct Totals {
    pub received: i64,
    pub answered: i64,
    pub finished: i64,
    pub declined: i64,
}

pub async fn totals(db: &mut impl Db, id: i64, from: Option<DateTime<Utc>>) -> StoreResult<Totals> {
    Ok(sqlx::query_as(&format!(
        "SELECT count(*) FILTER (WHERE {RECEIVED} OR {ANSWERED}) AS received, \
             count(*) FILTER (WHERE {ANSWERED}) AS answered, \
             count(*) FILTER (WHERE i.state = 'done' AND {ANSWERED}) AS finished, \
             count(*) FILTER (WHERE i.state = 'declined' AND NOT {ANSWERED}) AS declined \
         FROM survey_invites i WHERE i.survey_id = $1 AND ($2::timestamptz IS NULL OR i.opened_at >= $2)"
    ))
    .bind(id)
    .bind(from)
    .fetch_one(db.conn())
    .await?)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub answered: HashMap<String, i64>,
    pub options: HashMap<(String, String), i64>,
}

pub async fn counts(db: &mut impl Db, id: i64, from: Option<DateTime<Utc>>) -> StoreResult<Counts> {
    let answered: Vec<(String, i64)> = sqlx::query_as(
        "SELECT a.question, count(*) FROM survey_answers a JOIN survey_invites i ON i.id = a.invite_id \
         WHERE i.survey_id = $1 AND ($2::timestamptz IS NULL OR i.opened_at >= $2) \
           AND (cardinality(a.options) > 0 OR a.words IS NOT NULL) GROUP BY a.question",
    )
    .bind(id)
    .bind(from)
    .fetch_all(db.conn())
    .await?;
    let options: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT a.question, k.key, count(*) FROM survey_answers a \
         JOIN survey_invites i ON i.id = a.invite_id CROSS JOIN LATERAL unnest(a.options) AS k(key) \
         WHERE i.survey_id = $1 AND ($2::timestamptz IS NULL OR i.opened_at >= $2) \
         GROUP BY a.question, k.key",
    )
    .bind(id)
    .bind(from)
    .fetch_all(db.conn())
    .await?;
    Ok(Counts {
        answered: answered.into_iter().collect(),
        options: options
            .into_iter()
            .map(|(question, option, count)| ((question, option), count))
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow, serde::Serialize)]
pub struct Person {
    pub client_id: i64,
    pub name: String,
    pub options: Vec<String>,
    pub words: Option<String>,
    pub at: DateTime<Utc>,
    #[serde(skip)]
    pub total: i64,
}

pub struct PeopleFilter<'a> {
    pub question: &'a str,
    pub option: Option<&'a str>,
    pub from: Option<DateTime<Utc>>,
}

pub async fn people(
    db: &mut impl Db,
    id: i64,
    filter: &PeopleFilter<'_>,
    page: i64,
    limit: i64,
) -> StoreResult<Vec<Person>> {
    Ok(sqlx::query_as(&format!(
        "WITH x AS (SELECT i.client_id, a.options, a.words, a.answered_at AS at, i.id \
             FROM survey_answers a JOIN survey_invites i ON i.id = a.invite_id \
             WHERE i.survey_id = $1 AND a.question = $2 AND ($3::text IS NULL OR $3 = ANY(a.options)) \
               AND ($4::timestamptz IS NULL OR i.opened_at >= $4) \
               AND (cardinality(a.options) > 0 OR a.words IS NOT NULL)) \
         SELECT x.client_id, {NAME} AS name, x.options, x.words, x.at, count(*) OVER ()::bigint AS total \
         FROM x {NAME_JOIN} ORDER BY x.at DESC, x.id DESC LIMIT $5 OFFSET $6"
    ))
    .bind(id)
    .bind(filter.question)
    .bind(filter.option)
    .bind(filter.from)
    .bind(limit)
    .bind(page * limit)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Sheet {
    pub id: i64,
    pub client_id: i64,
    pub name: String,
    pub state: String,
    pub opened_at: DateTime<Utc>,
    pub question: String,
    pub options: Vec<String>,
    pub words: Option<String>,
}

pub async fn sheets(
    db: &mut impl Db,
    id: i64,
    from: Option<DateTime<Utc>>,
) -> StoreResult<Vec<Sheet>> {
    Ok(sqlx::query_as(&format!(
        "WITH x AS (SELECT i.id, i.client_id, i.state, i.opened_at, a.question, a.options, a.words \
             FROM survey_invites i JOIN survey_answers a ON a.invite_id = i.id \
             WHERE i.survey_id = $1 AND ($2::timestamptz IS NULL OR i.opened_at >= $2) AND {ANSWERED}) \
         SELECT x.id, x.client_id, {NAME} AS name, x.state, x.opened_at, x.question, x.options, x.words \
         FROM x {NAME_JOIN} ORDER BY x.opened_at DESC, x.id DESC"
    ))
    .bind(id)
    .bind(from)
    .fetch_all(db.conn())
    .await?)
}
