use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::ids::AdminId;
use sn_store::{Db, StoreResult};

const WAITING_MAX: i64 = 200;
const WAITING_DAYS: i32 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Person {
    pub telegram_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub sources: Vec<String>,
    pub paused: bool,
    pub last_at: Option<DateTime<Utc>>,
    pub last_request: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Waiting {
    pub telegram_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub asked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visitor {
    pub telegram_id: i64,
    pub name: String,
    pub username: Option<String>,
}

const PERSON: &str = "telegram_id, name, username, sources, paused, last_at, last_request";

pub async fn people(db: &mut impl Db) -> StoreResult<Vec<Person>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {PERSON} FROM stats_bot_people ORDER BY paused, created_at, telegram_id"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn person(db: &mut impl Db, telegram_id: i64) -> StoreResult<Option<Person>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {PERSON} FROM stats_bot_people WHERE telegram_id = $1"
    ))
    .bind(telegram_id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn lock(db: &mut impl Db, telegram_id: i64) -> StoreResult<Option<Person>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {PERSON} FROM stats_bot_people WHERE telegram_id = $1 FOR UPDATE"
    ))
    .bind(telegram_id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn count(db: &mut impl Db) -> StoreResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM stats_bot_people")
        .fetch_one(db.conn())
        .await?)
}

pub async fn add(
    db: &mut impl Db,
    telegram_id: i64,
    name: &str,
    sources: &[String],
    admin: AdminId,
) -> StoreResult<bool> {
    let done = sqlx::query(
        "INSERT INTO stats_bot_people (telegram_id, name, username, sources, created_by) \
         VALUES ($1, $2, (SELECT username FROM stats_bot_waiting WHERE telegram_id = $1), $3, $4) \
         ON CONFLICT (telegram_id) DO NOTHING",
    )
    .bind(telegram_id)
    .bind(name)
    .bind(sources)
    .bind(admin.0)
    .execute(db.conn())
    .await?;
    let added = done.rows_affected() > 0;
    if added {
        forget_waiting(db, telegram_id).await?;
    }
    Ok(added)
}

pub async fn change(
    db: &mut impl Db,
    telegram_id: i64,
    name: &str,
    sources: &[String],
) -> StoreResult<()> {
    sqlx::query("UPDATE stats_bot_people SET name = $2, sources = $3 WHERE telegram_id = $1")
        .bind(telegram_id)
        .bind(name)
        .bind(sources)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn pause(db: &mut impl Db, telegram_id: i64, paused: bool) -> StoreResult<()> {
    sqlx::query("UPDATE stats_bot_people SET paused = $2 WHERE telegram_id = $1")
        .bind(telegram_id)
        .bind(paused)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn remove(db: &mut impl Db, telegram_id: i64) -> StoreResult<()> {
    sqlx::query("DELETE FROM stats_bot_people WHERE telegram_id = $1")
        .bind(telegram_id)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn answered(
    db: &mut impl Db,
    telegram_id: i64,
    username: Option<&str>,
    what: &str,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE stats_bot_people SET last_at = now(), last_request = $3, \
         username = COALESCE($2, username) WHERE telegram_id = $1",
    )
    .bind(telegram_id)
    .bind(username)
    .bind(what)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn waiting(db: &mut impl Db) -> StoreResult<Vec<Waiting>> {
    Ok(sqlx::query_as(
        "SELECT telegram_id, name, username, asked_at FROM stats_bot_waiting w \
         WHERE asked_at > now() - make_interval(days => $1) \
           AND NOT EXISTS (SELECT 1 FROM stats_bot_people p WHERE p.telegram_id = w.telegram_id) \
         ORDER BY asked_at DESC, telegram_id LIMIT $2",
    )
    .bind(WAITING_DAYS)
    .bind(WAITING_MAX)
    .fetch_all(db.conn())
    .await?)
}

pub async fn wait(db: &mut impl Db, visitor: &Visitor) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO stats_bot_waiting (telegram_id, name, username) VALUES ($1, $2, $3) \
         ON CONFLICT (telegram_id) DO UPDATE \
         SET name = EXCLUDED.name, username = EXCLUDED.username, asked_at = now()",
    )
    .bind(visitor.telegram_id)
    .bind(&visitor.name)
    .bind(&visitor.username)
    .execute(db.conn())
    .await?;
    sqlx::query(
        "DELETE FROM stats_bot_waiting WHERE asked_at < now() - make_interval(days => $1) \
         OR telegram_id IN (SELECT telegram_id FROM stats_bot_waiting \
           ORDER BY asked_at DESC, telegram_id OFFSET $2)",
    )
    .bind(WAITING_DAYS)
    .bind(WAITING_MAX)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn forget_waiting(db: &mut impl Db, telegram_id: i64) -> StoreResult<bool> {
    let done = sqlx::query("DELETE FROM stats_bot_waiting WHERE telegram_id = $1")
        .bind(telegram_id)
        .execute(db.conn())
        .await?;
    Ok(done.rows_affected() > 0)
}
