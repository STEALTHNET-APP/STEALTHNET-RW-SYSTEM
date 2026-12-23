use super::form::{Form, Shown};
use super::{AGAIN_DAYS, LATE_HOURS};
use crate::sender::OutButton;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_store::{Db, StoreError, StoreResult};

const OPEN: &str =
    "EXISTS (SELECT 1 FROM question_batches q WHERE q.broadcast_id = l.broadcast_id AND q.open)";

const SENT: &str = "EXISTS (SELECT 1 FROM broadcast_recipients r WHERE r.broadcast_id = a.broadcast_id \
     AND r.channel = 'bot' AND r.client_id = a.client_id AND r.state = 'sent')";

pub async fn since(db: &mut impl Db) -> StoreResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT GREATEST(m.updated_at, w.since) FROM module_states m CROSS JOIN leaving_switch w \
         WHERE m.module = 'leaving' AND m.enabled AND w.enabled",
    )
    .fetch_optional(db.conn())
    .await?)
}

pub async fn switched_on(db: &mut impl Db) -> StoreResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT enabled FROM leaving_switch WHERE one")
            .fetch_optional(db.conn())
            .await?
            .unwrap_or(false),
    )
}

pub async fn switch(db: &mut impl Db, enabled: bool) -> StoreResult<bool> {
    Ok(sqlx::query(
        "INSERT INTO leaving_switch (enabled, since) VALUES ($1, now()) ON CONFLICT (one) DO UPDATE \
         SET enabled = EXCLUDED.enabled, since = EXCLUDED.since WHERE leaving_switch.enabled <> EXCLUDED.enabled",
    )
    .bind(enabled)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn drop_stale(db: &mut impl Db, since: DateTime<Utc>) -> StoreResult<u64> {
    let dropped: Vec<(i64, i64)> = sqlx::query_as(
        "UPDATE broadcast_recipients r SET state = 'skipped', error = 'модуль был выключен', done_at = now() \
         FROM leaving_batches l JOIN broadcasts b ON b.id = l.broadcast_id AND b.status = 'sending' \
         WHERE r.broadcast_id = l.broadcast_id AND l.since <> $1 AND r.state = 'pending' \
         RETURNING r.broadcast_id, r.client_id",
    )
    .bind(since)
    .fetch_all(db.conn())
    .await?;
    if dropped.is_empty() {
        return Ok(0);
    }
    let (batches, clients): (Vec<i64>, Vec<i64>) = dropped.into_iter().unzip();
    Ok(sqlx::query(
        "DELETE FROM leaving_asks a USING unnest($1::bigint[], $2::bigint[]) AS t(b, c) \
         WHERE a.broadcast_id = t.b AND a.client_id = t.c",
    )
    .bind(&batches)
    .bind(&clients)
    .execute(db.conn())
    .await?
    .rows_affected())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Left {
    pub client_id: i64,
    pub subscription_id: i64,
    pub tariff_id: Option<i64>,
    pub ended_at: DateTime<Utc>,
    pub chat: i64,
    pub locale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub after: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub below: Option<i64>,
}

impl Window {
    pub fn fresh(since: DateTime<Utc>, days: u16, now: DateTime<Utc>) -> Self {
        let until = now - Duration::days(i64::from(days));
        Window {
            after: since.max(until - Duration::hours(LATE_HOURS)),
            until,
            below: None,
        }
    }

    pub fn earlier(
        after: DateTime<Utc>,
        since: DateTime<Utc>,
        days: u16,
        now: DateTime<Utc>,
        below: Option<i64>,
    ) -> Self {
        Window {
            after,
            until: since.min(now - Duration::days(i64::from(days))),
            below,
        }
    }
}

fn left_sql(what: &str, tail: &str) -> String {
    format!(
        "WITH found AS (SELECT DISTINCT ON (s.client_id) s.client_id, s.id AS subscription_id, s.tariff_id, \
                 s.expire_at AS ended_at \
             FROM subscriptions s \
             WHERE s.expire_at > $2 AND s.expire_at <= $3 AND (s.kind = 'paid' OR ($4 AND s.kind = 'trial')) \
               AND (s.ended_at IS NULL OR s.ended_at >= s.expire_at) \
               AND (s.remna_missing_at IS NULL OR s.remna_missing_at >= s.expire_at) \
               AND (s.status IS NULL OR s.status <> 'disabled') \
             ORDER BY s.client_id, s.expire_at DESC, s.id DESC) \
         SELECT {what} FROM found f \
         JOIN clients c ON c.id = f.client_id AND c.deleted_at IS NULL AND c.status = 'active' \
             AND NOT c.bot_unreachable \
         JOIN LATERAL (SELECT i.value FROM client_identities i WHERE i.client_id = c.id \
             AND i.kind = 'telegram' AND i.value ~ '^[0-9]{{1,15}}$' ORDER BY i.id LIMIT 1) tg ON true \
         WHERE ($5::bigint IS NULL OR f.client_id < $5) \
           AND NOT EXISTS (SELECT 1 FROM subscriptions y WHERE y.client_id = f.client_id \
               AND y.ended_at IS NULL AND y.remna_missing_at IS NULL AND y.expire_at > $1 \
               AND (y.status IS NULL OR y.status IN ('active', 'limited'))) \
           AND NOT EXISTS (SELECT 1 FROM subscriptions z WHERE z.client_id = f.client_id \
               AND z.expire_at > f.ended_at AND z.kind = 'paid') \
           AND NOT EXISTS (SELECT 1 FROM survey_optouts o WHERE o.client_id = f.client_id) \
           AND NOT EXISTS (SELECT 1 FROM leaving_asks a WHERE a.client_id = f.client_id \
               AND (a.queued_at > $1 - make_interval(days => {AGAIN_DAYS}) \
                   OR (a.subscription_id = f.subscription_id AND a.ended_at = f.ended_at))){tail}"
    )
}

pub async fn left(
    db: &mut impl Db,
    window: Window,
    trials: bool,
    now: DateTime<Utc>,
    limit: i64,
) -> StoreResult<Vec<Left>> {
    Ok(sqlx::query_as(&left_sql(
        "f.client_id, f.subscription_id, f.tariff_id, f.ended_at, tg.value::bigint AS chat, \
         CASE WHEN c.locale = 'en' THEN 'en' ELSE 'ru' END AS locale",
        " ORDER BY f.client_id DESC LIMIT $6",
    ))
    .bind(now)
    .bind(window.after)
    .bind(window.until)
    .bind(trials)
    .bind(window.below)
    .bind(limit)
    .fetch_all(db.conn())
    .await?)
}

pub async fn left_count(
    db: &mut impl Db,
    window: Window,
    trials: bool,
    now: DateTime<Utc>,
) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(&left_sql("count(*)", ""))
        .bind(now)
        .bind(window.after)
        .bind(window.until)
        .bind(trials)
        .bind(window.below)
        .fetch_one(db.conn())
        .await?)
}

pub struct BatchKey {
    pub day: NaiveDate,
    pub locale: Locale,
    pub since: DateTime<Utc>,
}

pub async fn batch(db: &mut impl Db, key: &BatchKey, form: &Form) -> StoreResult<i64> {
    let text = form.question.of(key.locale);
    let answers = serde_json::to_value(form.shown(key.locale))
        .map_err(|e| StoreError::Invalid(e.to_string()))?;
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT l.broadcast_id FROM leaving_batches l WHERE l.day = $1 AND l.locale = $2 \
         AND l.stamp = md5($3 || $4::jsonb::text) AND l.since = $5",
    )
    .bind(key.day)
    .bind(key.locale.as_str())
    .bind(text)
    .bind(&answers)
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
    .bind(text)
    .fetch_one(db.conn())
    .await?;
    sqlx::query(
        "INSERT INTO leaving_batches (broadcast_id, day, locale, stamp, since, answers) \
         VALUES ($1, $2, $3, md5($4 || $5::jsonb::text), $6, $5)",
    )
    .bind(id)
    .bind(key.day)
    .bind(key.locale.as_str())
    .bind(text)
    .bind(&answers)
    .bind(key.since)
    .execute(db.conn())
    .await?;
    Ok(id)
}

pub async fn ask(
    db: &mut impl Db,
    batch: i64,
    people: &[&Left],
    now: DateTime<Utc>,
) -> StoreResult<Vec<i64>> {
    let clients: Vec<i64> = people.iter().map(|p| p.client_id).collect();
    let subscriptions: Vec<i64> = people.iter().map(|p| p.subscription_id).collect();
    let tariffs: Vec<Option<i64>> = people.iter().map(|p| p.tariff_id).collect();
    let ended: Vec<DateTime<Utc>> = people.iter().map(|p| p.ended_at).collect();
    Ok(sqlx::query_scalar(
        "INSERT INTO leaving_asks (client_id, subscription_id, tariff_id, broadcast_id, ended_at, queued_at) \
         SELECT t.c, t.s, t.t, $1, t.e, $2 \
         FROM unnest($3::bigint[], $4::bigint[], $5::bigint[], $6::timestamptz[]) AS t(c, s, t, e) \
         ON CONFLICT DO NOTHING RETURNING client_id",
    )
    .bind(batch)
    .bind(now)
    .bind(&clients)
    .bind(&subscriptions)
    .bind(&tariffs)
    .bind(&ended)
    .fetch_all(db.conn())
    .await?)
}

pub async fn shown(db: &mut impl Db, broadcast: i64) -> StoreResult<Option<Shown>> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT answers FROM leaving_batches WHERE broadcast_id = $1")
            .bind(broadcast)
            .fetch_optional(db.conn())
            .await?;
    value
        .map(|value| {
            serde_json::from_value(value)
                .map_err(|e| StoreError::Decode(format!("варианты ответа: {e}")))
        })
        .transpose()
}

pub async fn buttons(db: &mut impl Db, broadcast: i64) -> StoreResult<Vec<OutButton>> {
    Ok(shown(db, broadcast)
        .await?
        .map(|shown| shown.options)
        .unwrap_or_default()
        .into_iter()
        .map(|option| OutButton {
            text: option.button,
            url: None,
            callback: Some(format!("{}:{broadcast}:{}", super::PRESS, option.key)),
            section: None,
            style: None,
            emoji_id: None,
            beside: false,
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct AskRow {
    subscription_id: i64,
    answer: Option<String>,
    words: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub subscription: SubscriptionId,
    pub answer: Option<String>,
    pub words: Option<String>,
}

pub async fn find(db: &mut impl Db, broadcast: i64, client: ClientId) -> StoreResult<Option<Ask>> {
    let row: Option<AskRow> = sqlx::query_as(
        "SELECT subscription_id, answer, words FROM leaving_asks \
         WHERE broadcast_id = $1 AND client_id = $2 FOR UPDATE",
    )
    .bind(broadcast)
    .bind(client.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(|row| Ask {
        subscription: SubscriptionId(row.subscription_id),
        answer: row.answer,
        words: row.words,
    }))
}

pub async fn answer(
    db: &mut impl Db,
    broadcast: i64,
    client: ClientId,
    key: &str,
    title: &str,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE leaving_asks SET answer = $3, answer_title = $4, answered_at = now() \
         WHERE broadcast_id = $1 AND client_id = $2 AND answer IS NULL",
    )
    .bind(broadcast)
    .bind(client.0)
    .bind(key)
    .bind(title)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn words(
    db: &mut impl Db,
    broadcast: i64,
    client: ClientId,
    words: &str,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE leaving_asks SET words = $3 \
         WHERE broadcast_id = $1 AND client_id = $2 AND answer IS NOT NULL AND words IS NULL",
    )
    .bind(broadcast)
    .bind(client.0)
    .bind(words)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CountRow {
    pub month: NaiveDate,
    pub tariff_id: Option<i64>,
    pub tariff: Option<String>,
    pub answer: Option<String>,
    pub title: Option<String>,
    pub asked: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub offset_seconds: i32,
}

pub async fn counts(db: &mut impl Db, span: Span) -> StoreResult<Vec<CountRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT date_trunc('month', a.queued_at AT TIME ZONE 'UTC' + make_interval(secs => $3))::date AS month, \
             a.tariff_id, t.name AS tariff, a.answer, \
             (array_agg(a.answer_title ORDER BY a.id DESC))[1] AS title, count(*) AS asked \
         FROM leaving_asks a LEFT JOIN tariffs t ON t.id = a.tariff_id \
         WHERE ($1::timestamptz IS NULL OR a.queued_at >= $1) AND ($2::timestamptz IS NULL OR a.queued_at < $2) \
           AND (a.answer IS NOT NULL OR {SENT}) \
         GROUP BY 1, 2, 3, 4"
    ))
    .bind(span.from)
    .bind(span.to)
    .bind(f64::from(span.offset_seconds))
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow, serde::Serialize)]
pub struct Person {
    pub client_id: i64,
    pub name: String,
    pub tariff: Option<String>,
    pub answer: String,
    pub title: String,
    pub words: Option<String>,
    pub at: DateTime<Utc>,
    #[serde(skip)]
    pub total: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeopleFilter {
    pub answer: Option<String>,
    pub tariff: Option<i64>,
    pub month: Option<NaiveDate>,
    pub words: bool,
}

pub async fn people(
    db: &mut impl Db,
    span: Span,
    filter: &PeopleFilter,
    page: i64,
    limit: i64,
) -> StoreResult<Vec<Person>> {
    use crate::catalog::analytics::lists::{NAME, NAME_JOIN};
    Ok(sqlx::query_as(&format!(
        "WITH x AS (SELECT a.client_id, t.name AS tariff, a.answer, a.answer_title AS title, a.words, \
               a.answered_at AS at, a.id \
             FROM leaving_asks a LEFT JOIN tariffs t ON t.id = a.tariff_id \
             WHERE a.answer IS NOT NULL \
               AND ($1::timestamptz IS NULL OR a.queued_at >= $1) AND ($2::timestamptz IS NULL OR a.queued_at < $2) \
               AND ($3::text IS NULL OR a.answer = $3) \
               AND ($4::bigint IS NULL OR COALESCE(a.tariff_id, 0) = $4) \
               AND ($5::date IS NULL OR date_trunc('month', a.queued_at AT TIME ZONE 'UTC' \
                   + make_interval(secs => $6))::date = $5) \
               AND (NOT $7 OR a.words IS NOT NULL)) \
         SELECT x.client_id, {NAME} AS name, x.tariff, x.answer, x.title, x.words, x.at, \
             count(*) OVER ()::bigint AS total \
         FROM x {NAME_JOIN} ORDER BY x.at DESC, x.id DESC LIMIT $8 OFFSET $9"
    ))
    .bind(span.from)
    .bind(span.to)
    .bind(filter.answer.as_deref())
    .bind(filter.tariff)
    .bind(filter.month)
    .bind(f64::from(span.offset_seconds))
    .bind(filter.words)
    .bind(limit)
    .bind(page * limit)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow, serde::Serialize)]
pub struct CatchUp {
    pub state: String,
    #[serde(skip)]
    pub after: DateTime<Utc>,
    #[serde(skip)]
    pub last_client_id: i64,
    pub total: i64,
    pub queued: i64,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

const CATCH_UP: &str = "SELECT state, after, last_client_id, total, queued, started_at, finished_at \
     FROM leaving_catch_up";

pub async fn catch_up(db: &mut impl Db) -> StoreResult<Option<CatchUp>> {
    Ok(sqlx::query_as(CATCH_UP).fetch_optional(db.conn()).await?)
}

pub async fn running(db: &mut impl Db) -> StoreResult<Option<CatchUp>> {
    Ok(
        sqlx::query_as(&format!("{CATCH_UP} WHERE state = 'running' FOR UPDATE"))
            .fetch_optional(db.conn())
            .await?,
    )
}

pub async fn start_catch_up(
    db: &mut impl Db,
    after: DateTime<Utc>,
    total: i64,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO leaving_catch_up (state, after, last_client_id, total, started_at) \
         SELECT 'running', $1, COALESCE(max(c.id), 0) + 1, $2, $3 FROM clients c \
         ON CONFLICT (one) DO UPDATE SET state = 'running', after = EXCLUDED.after, \
         last_client_id = EXCLUDED.last_client_id, total = EXCLUDED.total, queued = 0, \
         started_at = EXCLUDED.started_at, finished_at = NULL",
    )
    .bind(after)
    .bind(total)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn advance_catch_up(
    db: &mut impl Db,
    last_client: Option<i64>,
    queued: i64,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE leaving_catch_up SET last_client_id = COALESCE($1, last_client_id), queued = queued + $2, \
         state = CASE WHEN $1 IS NULL THEN 'done' ELSE state END, \
         finished_at = CASE WHEN $1 IS NULL THEN now() END WHERE state = 'running'",
    )
    .bind(last_client)
    .bind(queued)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn stop_catch_up(db: &mut impl Db) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE leaving_catch_up SET state = 'stopped', finished_at = now() WHERE state = 'running'",
    )
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

const EARLIER: &str = "leaving_catch_up c JOIN leaving_asks a ON a.queued_at >= c.started_at \
     JOIN leaving_batches l ON l.broadcast_id = a.broadcast_id AND a.ended_at <= l.since \
     JOIN broadcast_recipients r ON r.broadcast_id = a.broadcast_id AND r.channel = 'bot' \
         AND r.client_id = a.client_id";

#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow, serde::Serialize)]
pub struct Sending {
    pub sent: i64,
    pub blocked: i64,
    pub failed: i64,
    pub waiting: i64,
    pub error: Option<String>,
    pub last_at: Option<DateTime<Utc>>,
}

pub async fn sending(db: &mut impl Db) -> StoreResult<Sending> {
    Ok(sqlx::query_as(&format!(
        "SELECT count(*) FILTER (WHERE r.state = 'sent') AS sent, \
             count(*) FILTER (WHERE r.state = 'blocked') AS blocked, \
             count(*) FILTER (WHERE r.state IN ('failed', 'skipped')) AS failed, \
             count(*) FILTER (WHERE r.state IN ('pending', 'sending') AND {OPEN}) AS waiting, \
             (array_agg(r.error ORDER BY r.claimed_at DESC) FILTER (WHERE r.error IS NOT NULL \
                 AND r.state NOT IN ('sent', 'blocked')))[1] AS error, \
             max(r.done_at) AS last_at \
         FROM {EARLIER}"
    ))
    .fetch_one(db.conn())
    .await?)
}

pub async fn cancel_waiting(db: &mut impl Db) -> StoreResult<u64> {
    let canceled = sqlx::query(&format!(
        "WITH gone AS (DELETE FROM broadcast_recipients q USING ( \
                 SELECT r.broadcast_id, r.client_id FROM {EARLIER} WHERE r.state = 'pending') w \
             WHERE q.broadcast_id = w.broadcast_id AND q.client_id = w.client_id AND q.channel = 'bot' \
               AND q.state = 'pending' RETURNING q.broadcast_id, q.client_id) \
         DELETE FROM leaving_asks a USING gone g \
         WHERE a.broadcast_id = g.broadcast_id AND a.client_id = g.client_id"
    ))
    .execute(db.conn())
    .await?
    .rows_affected();
    if canceled > 0 {
        sqlx::query(
            "UPDATE leaving_catch_up SET state = 'stopped', finished_at = now(), \
             queued = GREATEST(queued - $1, 0)",
        )
        .bind(i64::try_from(canceled).unwrap_or(i64::MAX))
        .execute(db.conn())
        .await?;
    }
    Ok(canceled)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct Obstacle {
    pub notice: Option<String>,
    pub behind: bool,
}

pub async fn obstacle(db: &mut impl Db) -> StoreResult<Option<Obstacle>> {
    Ok(sqlx::query_as(&format!(
        "SELECT b.notice, EXISTS (SELECT 1 FROM broadcasts e WHERE e.status = 'sending' \
             AND NOT EXISTS (SELECT 1 FROM question_batches x WHERE x.broadcast_id = e.id) \
             AND EXISTS (SELECT 1 FROM broadcast_recipients r WHERE r.broadcast_id = e.id \
                 AND r.channel = 'bot' AND r.state IN ('pending', 'sending'))) \
             AND NOT EXISTS (SELECT 1 FROM broadcast_recipients o WHERE o.broadcast_id = b.id \
                 AND o.channel = 'bot' AND o.claimed_at > now() - interval '10 seconds') AS behind \
         FROM broadcasts b JOIN leaving_batches l ON l.broadcast_id = b.id \
         WHERE b.status = 'sending' AND {OPEN} ORDER BY b.started_at, b.id LIMIT 1"
    ))
    .fetch_optional(db.conn())
    .await?)
}
