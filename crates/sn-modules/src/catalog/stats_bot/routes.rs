use super::request::Quick;
use super::store::{self, Person, Waiting};
use super::{NAME_MAX, PEOPLE_MAX, SOURCE_MAX, STATUS_KEY, has_own_bot, zone_text};
use crate::catalog::analytics::offset;
use crate::catalog::analytics::query::local_day;
use crate::catalog::db_now;
use crate::catalog::utm::sources::{KnownSource, known};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use axum::extract::{Path, State};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sn_domain::access::{Permission, same_source};
use sn_domain::settings::keys;
use sn_store::{ActorKind, AuditEntry, Db, StoreResult};

const SOURCES_MAX: usize = 50;
const STATUS_FRESH_SECONDS: i64 = 15 * 60;
const TELEGRAM_ID_MAX: i64 = 1 << 52;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BotView {
    pub own: bool,
    pub username: Option<String>,
    pub status: serde_json::Value,
    pub panel: Option<String>,
    pub can_change: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub bot: BotView,
    pub zone: String,
    pub example: String,
    pub people: Vec<Person>,
    pub waiting: Vec<Waiting>,
    pub sources: Vec<KnownSource>,
}

#[derive(Debug, Deserialize)]
struct TokenInput {
    #[serde(default)]
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PersonInput {
    #[serde(default)]
    telegram_id: Option<i64>,
    name: String,
    sources: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PauseInput {
    paused: bool,
}

fn rejected(code: &'static str, message: impl Into<String>) -> WebError {
    WebError::rejected(code, message)
}

fn gone() -> WebError {
    ModuleError::NotFound("человек в списке бота статистики").into()
}

fn allowed(admin: &Admin) -> Result<(), WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()
}

fn entry(admin: &Admin, action: &str, details: serde_json::Value) -> AuditEntry {
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0.admin_id.0),
        action: action.into(),
        entity_kind: Some("stats_bot".into()),
        entity_id: None,
        details,
        ip: None,
    }
}

async fn bot_view(ctx: &ModuleContext, admin: &Admin) -> Result<BotView, WebError> {
    let own = has_own_bot(ctx).await?;
    let mut conn = ctx.store.conn().await?;
    let saved = if own {
        conn.bot_state()
            .get_aged(STATUS_KEY)
            .await?
            .filter(|(_, age)| age.num_seconds() < STATUS_FRESH_SECONDS)
            .map(|(value, _)| value)
            .unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    let panel = conn
        .settings()
        .get(keys::BOT_USERNAME)
        .await?
        .and_then(|v| v.as_str().map(|s| s.trim_start_matches('@').to_string()))
        .filter(|s| !s.is_empty());
    Ok(BotView {
        own,
        username: saved
            .get("username")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        status: saved.get("status").cloned().unwrap_or_default(),
        panel,
        can_change: admin.0.can(Permission::Modules),
    })
}

async fn page(ctx: &ModuleContext, admin: &Admin) -> Result<Page, WebError> {
    let bot = bot_view(ctx, admin).await?;
    let mut conn = ctx.store.conn().await?;
    let (now, offset) = (db_now(&mut conn).await?, offset(&mut conn).await?);
    let people = store::people(&mut conn).await?;
    let sources = known(&mut conn).await?;
    let sample = people
        .first()
        .and_then(|p| p.sources.first())
        .or_else(|| sources.first().map(|s| &s.name))
        .map_or("источник", String::as_str);
    Ok(Page {
        bot,
        zone: zone_text(offset),
        example: Quick::Month.span(local_day(now, offset)).request(sample),
        waiting: store::waiting(&mut conn).await?,
        people,
        sources,
    })
}

async fn page_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    Ok(Json(page(&ctx, &admin).await?))
}

async fn token_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(input): Json<TokenInput>,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    admin.require(Permission::Modules)?;
    let token = input
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    ctx.core.connect_stats_bot(token, admin.0.admin_id).await?;
    Ok(Json(page(&ctx, &admin).await?))
}

fn clean_name(raw: &str) -> Result<String, WebError> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return Err(rejected(
            "stats_bot.name",
            format!("Имя — от 1 до {NAME_MAX} знаков"),
        ));
    }
    Ok(name)
}

async fn clean_sources(
    db: &mut impl Db,
    wanted: &[String],
    had: &[String],
) -> StoreResult<Result<Vec<String>, WebError>> {
    let listed = known(db).await?;
    let mut out: Vec<String> = Vec::new();
    for raw in wanted {
        let raw = raw.trim();
        let Some(name) = listed
            .iter()
            .map(|s| &s.name)
            .chain(had)
            .find(|name| same_source(name, raw))
        else {
            return Ok(Err(rejected(
                "stats_bot.source",
                "Такого источника нет: обновите страницу",
            )));
        };
        if name.chars().count() > SOURCE_MAX {
            return Ok(Err(rejected(
                "stats_bot.source",
                format!("Источник длиннее {SOURCE_MAX} знаков открыть нельзя"),
            )));
        }
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    Ok(match out.len() {
        0 => Err(rejected(
            "stats_bot.sources",
            "Отметьте хотя бы один источник",
        )),
        n if n > SOURCES_MAX => Err(rejected(
            "stats_bot.sources",
            format!("Источников одному человеку — не больше {SOURCES_MAX}"),
        )),
        _ => Ok(out),
    })
}

async fn add_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(input): Json<PersonInput>,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    let telegram_id = input
        .telegram_id
        .filter(|id| (1..TELEGRAM_ID_MAX).contains(id))
        .ok_or_else(|| {
            rejected(
                "stats_bot.telegram_id",
                "Telegram ID — число, человек видит его в боте после «Старт»",
            )
        })?;
    let name = clean_name(&input.name)?;
    let mut tx = ctx.store.begin().await?;
    if store::count(&mut tx).await? >= PEOPLE_MAX {
        return Err(rejected(
            "stats_bot.people",
            format!("В списке не больше {PEOPLE_MAX} человек"),
        ));
    }
    let sources = clean_sources(&mut tx, &input.sources, &[]).await??;
    if !store::add(&mut tx, telegram_id, &name, &sources, admin.0.admin_id).await? {
        return Err(rejected(
            "stats_bot.exists",
            "Этот человек уже есть в списке",
        ));
    }
    tx.audit()
        .record(&entry(
            &admin,
            "stats_bot.person_added",
            json!({
                "person": name,
                "telegram_id": telegram_id.to_string(),
                "sources": sources,
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(page(&ctx, &admin).await?))
}

async fn change_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(telegram_id): Path<i64>,
    Json(input): Json<PersonInput>,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    let name = clean_name(&input.name)?;
    let mut tx = ctx.store.begin().await?;
    let before = store::lock(&mut tx, telegram_id).await?.ok_or_else(gone)?;
    let sources = clean_sources(&mut tx, &input.sources, &before.sources).await??;
    if before.name != name || before.sources != sources {
        store::change(&mut tx, telegram_id, &name, &sources).await?;
        tx.audit()
            .record(&entry(
                &admin,
                "stats_bot.person_changed",
                json!({
                    "person": before.name,
                    "telegram_id": telegram_id.to_string(),
                    "from": { "name": before.name, "sources": before.sources },
                    "to": { "name": name, "sources": sources },
                }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(Json(page(&ctx, &admin).await?))
}

async fn pause_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(telegram_id): Path<i64>,
    Json(input): Json<PauseInput>,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let person = store::lock(&mut tx, telegram_id).await?.ok_or_else(gone)?;
    if person.paused != input.paused {
        store::pause(&mut tx, telegram_id, input.paused).await?;
        tx.audit()
            .record(&entry(
                &admin,
                if input.paused {
                    "stats_bot.person_paused"
                } else {
                    "stats_bot.person_resumed"
                },
                json!({ "person": person.name, "telegram_id": telegram_id.to_string() }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(Json(page(&ctx, &admin).await?))
}

async fn remove_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(telegram_id): Path<i64>,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let person = store::lock(&mut tx, telegram_id).await?.ok_or_else(gone)?;
    store::remove(&mut tx, telegram_id).await?;
    tx.audit()
        .record(&entry(
            &admin,
            "stats_bot.person_removed",
            json!({
                "person": person.name,
                "telegram_id": telegram_id.to_string(),
                "sources": person.sources,
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(page(&ctx, &admin).await?))
}

async fn forget_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(telegram_id): Path<i64>,
) -> Result<Json<Page>, WebError> {
    allowed(&admin)?;
    {
        let mut conn = ctx.store.conn().await?;
        store::forget_waiting(&mut conn, telegram_id).await?;
    }
    Ok(Json(page(&ctx, &admin).await?))
}

pub fn router(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/page", get(page_route))
        .route("/token", put(token_route))
        .route("/people", post(add_route))
        .route("/people/{id}", put(change_route).delete(remove_route))
        .route("/people/{id}/pause", post(pause_route))
        .route("/waiting/{id}", delete(forget_route))
        .with_state(ctx)
}
