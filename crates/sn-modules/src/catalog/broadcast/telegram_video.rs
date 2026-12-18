use super::store::{self, ImageMeta};
use super::{BroadcastError, rejected};
use crate::context::ModuleContext;
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sn_domain::ids::AdminId;
use sn_domain::image::{self, ImageKind};
use sn_domain::settings::keys;
use sn_domain::video::MP4_TYPE;
use sn_store::{Db, StoreResult};
use uuid::Uuid;

pub const START_PREFIX: &str = "bvideo_";
pub const POSTER_MAX_BYTES: usize = 1_000_000;
const OPEN_MINUTES: i32 = 60;
const SEND_HOURS: i32 = 12;
const KEEP_HOURS: i32 = 24;
const DURATION_SLACK: i64 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BotRef {
    pub id: i64,
    pub username: Option<String>,
    pub name: Option<String>,
    pub primary: bool,
}

impl BotRef {
    fn owner(&self) -> String {
        match (&self.username, &self.name) {
            (Some(username), _) => format!("@{username}"),
            (None, Some(name)) => format!("«{name}»"),
            (None, None) => "основного бота".into(),
        }
    }
}

fn owners(bots: &[BotRef]) -> String {
    bots.iter()
        .map(BotRef::owner)
        .collect::<Vec<_>>()
        .join(", ")
}

pub async fn bots(ctx: &ModuleContext, db: &mut impl Db) -> StoreResult<Vec<BotRef>> {
    let primary = ctx.core.bot_sender().and_then(|sender| sender.bot_id());
    let mut bots = Vec::new();
    if let Some(id) = primary {
        let username = db
            .settings()
            .get(keys::BOT_USERNAME)
            .await?
            .and_then(|value| value.as_str().map(str::to_string));
        bots.push(BotRef {
            id,
            username: clean_username(username),
            name: None,
            primary: true,
        });
    }
    let extra: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT bot_id, name, username FROM multi_bots WHERE enabled ORDER BY created_at, bot_id",
    )
    .fetch_all(db.conn())
    .await?;
    bots.extend(
        extra
            .into_iter()
            .filter(|(id, ..)| Some(*id) != primary)
            .map(|(id, name, username)| BotRef {
                id,
                username: clean_username(username),
                name: Some(name),
                primary: false,
            }),
    );
    Ok(bots)
}

fn clean_username(raw: Option<String>) -> Option<String> {
    raw.map(|name| name.trim().trim_start_matches('@').to_string())
        .filter(|name| !name.is_empty())
}

pub fn lacking(bots: &[BotRef], image: &ImageMeta) -> Vec<BotRef> {
    if !image.telegram {
        return Vec::new();
    }
    bots.iter()
        .filter(|bot| !image.bots.contains(&bot.id))
        .cloned()
        .collect()
}

pub fn text_only_notice(bots: &[BotRef], image: &ImageMeta) -> Option<String> {
    let lacking = lacking(bots, image);
    (!lacking.is_empty()).then(|| {
        let through = if lacking.len() > 1 { "них" } else { "него" };
        format!(
            "Видео нет у {}: через {through} уходит только текст с кнопками. Откройте правило и отправьте туда ролик",
            owners(&lacking)
        )
    })
}

pub async fn everywhere(
    ctx: &ModuleContext,
    db: &mut impl Db,
    image: &ImageMeta,
) -> Result<(), BroadcastError> {
    if !image.telegram {
        return Ok(());
    }
    let lacking = lacking(&bots(ctx, db).await?, image);
    if lacking.is_empty() {
        return Ok(());
    }
    Err(rejected(
        "broadcast.video_bots",
        format!(
            "Видео ещё нет у {}. Отправьте ролик и туда: у каждого бота свой доступ к файлам",
            owners(&lacking)
        ),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Asked {
    pub id: Uuid,
    pub bot: BotRef,
    pub link: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Waiting,
    Opened,
    Done,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestNote {
    File,
    Gif,
    Other,
}

impl RequestNote {
    const fn as_str(self) -> &'static str {
        match self {
            RequestNote::File => "file",
            RequestNote::Gif => "gif",
            RequestNote::Other => "other",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [RequestNote::File, RequestNote::Gif, RequestNote::Other]
            .into_iter()
            .find(|note| note.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestView {
    pub id: Uuid,
    pub state: RequestState,
    pub note: Option<RequestNote>,
    pub image: Option<ImageMeta>,
    pub expires_at: DateTime<Utc>,
}

fn hashed(code: &str) -> String {
    hex::encode(Sha256::digest(format!("broadcast-video:{code}").as_bytes()))
}

fn not_found() -> BroadcastError {
    rejected(
        "broadcast.video_link",
        "Ссылка для видео больше не действует: получите новую",
    )
}

pub async fn ask(
    ctx: &ModuleContext,
    bot: Option<i64>,
    image: Option<i64>,
    admin: AdminId,
) -> Result<Asked, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let known = bots(ctx, &mut tx).await?;
    let bot = match bot {
        Some(id) => known.into_iter().find(|bot| bot.id == id),
        None => known.into_iter().next(),
    }
    .ok_or_else(|| {
        rejected(
            "broadcast.bot",
            "Бот не подключён: проверьте токен в настройках бота",
        )
    })?;
    let username = bot.username.clone().ok_or_else(|| {
        rejected(
            "broadcast.bot",
            "Имя бота ещё неизвестно: панель узнает его, когда бот заработает",
        )
    })?;
    if let Some(image) = image
        && !store::image_meta(&mut tx, image)
            .await?
            .is_some_and(|meta| meta.telegram)
    {
        return Err(rejected(
            "broadcast.image",
            "Это видео не найдено: отправьте его боту заново",
        ));
    }
    let mut raw = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    let code = hex::encode(raw);
    let (id, expires_at): (Uuid, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO broadcast_video_requests (code_hash, bot_id, admin_id, image_id, expires_at) \
         VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5)) RETURNING id, expires_at",
    )
    .bind(hashed(&code))
    .bind(bot.id)
    .bind(admin.0)
    .bind(image)
    .bind(OPEN_MINUTES)
    .fetch_one(tx.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    tx.commit().await?;
    Ok(Asked {
        id,
        link: format!("https://t.me/{username}?start={START_PREFIX}{code}"),
        bot,
        expires_at,
    })
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    image_id: Option<i64>,
    opened: bool,
    note: Option<String>,
    done: bool,
    expired: bool,
    expires_at: DateTime<Utc>,
}

pub async fn status(
    ctx: &ModuleContext,
    id: Uuid,
    admin: AdminId,
) -> Result<RequestView, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let row: Option<RequestRow> = sqlx::query_as(
        "SELECT image_id, user_id IS NOT NULL AS opened, note, done, expires_at <= now() AS expired, expires_at \
         FROM broadcast_video_requests WHERE id = $1 AND admin_id = $2",
    )
    .bind(id)
    .bind(admin.0)
    .fetch_optional(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    let row = row.ok_or_else(not_found)?;
    let state = match (row.done, row.expired, row.opened) {
        (true, ..) => RequestState::Done,
        (false, true, _) => RequestState::Expired,
        (false, false, true) => RequestState::Opened,
        (false, false, false) => RequestState::Waiting,
    };
    let image = match row.image_id.filter(|_| row.done) {
        Some(image) => store::image_meta(&mut conn, image).await?,
        None => None,
    };
    Ok(RequestView {
        id,
        state,
        note: row.note.as_deref().and_then(RequestNote::parse),
        image,
        expires_at: row.expires_at,
    })
}

pub async fn withdraw(ctx: &ModuleContext, id: Uuid, admin: AdminId) -> Result<(), BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    sqlx::query(
        "DELETE FROM broadcast_video_requests WHERE id = $1 AND admin_id = $2 AND NOT done",
    )
    .bind(id)
    .bind(admin.0)
    .execute(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?;
    Ok(())
}

pub fn opens(param: &str) -> bool {
    param.starts_with(START_PREFIX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    pub id: Uuid,
    pub again: bool,
}

pub async fn open(
    ctx: &ModuleContext,
    bot: i64,
    user: i64,
    param: &str,
) -> StoreResult<Option<Waiting>> {
    let Some(code) = param.strip_prefix(START_PREFIX) else {
        return Ok(None);
    };
    let mut conn = ctx.store.conn().await?;
    let row: Option<(Uuid, bool)> = sqlx::query_as(
        "UPDATE broadcast_video_requests SET user_id = $3, \
         expires_at = CASE WHEN user_id IS NULL THEN now() + make_interval(hours => $4) ELSE expires_at END \
         WHERE code_hash = $1 AND bot_id = $2 AND NOT done AND expires_at > now() \
         AND (user_id IS NULL OR user_id = $3) RETURNING id, image_id IS NOT NULL",
    )
    .bind(hashed(code.trim()))
    .bind(bot)
    .bind(user)
    .bind(SEND_HOURS)
    .fetch_optional(conn.conn())
    .await?;
    Ok(row.map(|(id, again)| Waiting { id, again }))
}

pub async fn waiting(ctx: &ModuleContext, bot: i64, user: i64) -> StoreResult<Option<Waiting>> {
    let mut conn = ctx.store.conn().await?;
    let row: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT id, image_id IS NOT NULL FROM broadcast_video_requests \
         WHERE bot_id = $1 AND user_id = $2 AND NOT done AND expires_at > now() \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(bot)
    .bind(user)
    .fetch_optional(conn.conn())
    .await?;
    Ok(row.map(|(id, again)| Waiting { id, again }))
}

pub async fn refuse(ctx: &ModuleContext, request: Uuid, note: RequestNote) -> StoreResult<()> {
    let mut conn = ctx.store.conn().await?;
    sqlx::query("UPDATE broadcast_video_requests SET note = $2 WHERE id = $1 AND NOT done")
        .bind(request)
        .bind(note.as_str())
        .execute(conn.conn())
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramVideo {
    pub file_id: String,
    pub width: i64,
    pub height: i64,
    pub duration: i64,
    pub size: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepted {
    Ready,
    Other { expected: i64 },
    Gone,
}

fn whole(value: i64, min: i64) -> i32 {
    i32::try_from(value.max(min)).unwrap_or(i32::MAX)
}

fn poster_of(bytes: &[u8]) -> Option<&[u8]> {
    let fits = !bytes.is_empty() && bytes.len() <= POSTER_MAX_BYTES;
    let shown = image::inspect(bytes)
        .is_some_and(|info| matches!(info.kind, ImageKind::Jpeg | ImageKind::Png));
    (fits && shown).then_some(bytes)
}

pub async fn accept(
    ctx: &ModuleContext,
    request: Uuid,
    video: &TelegramVideo,
    poster: Option<&[u8]>,
) -> StoreResult<Accepted> {
    let mut tx = ctx.store.begin().await?;
    let row: Option<(i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT bot_id, admin_id, image_id FROM broadcast_video_requests \
         WHERE id = $1 AND NOT done AND expires_at > now() FOR UPDATE",
    )
    .bind(request)
    .fetch_optional(tx.conn())
    .await?;
    let Some((bot, admin, known)) = row else {
        return Ok(Accepted::Gone);
    };
    let image = match known {
        Some(image) => {
            let expected: Option<i32> = sqlx::query_scalar(
                "SELECT duration FROM broadcast_images WHERE id = $1 AND in_telegram",
            )
            .bind(image)
            .fetch_optional(tx.conn())
            .await?;
            let Some(expected) = expected.map(i64::from) else {
                return Ok(Accepted::Gone);
            };
            if (expected - video.duration).abs() > DURATION_SLACK {
                sqlx::query("UPDATE broadcast_video_requests SET note = $2 WHERE id = $1")
                    .bind(request)
                    .bind(RequestNote::Other.as_str())
                    .execute(tx.conn())
                    .await?;
                tx.commit().await?;
                return Ok(Accepted::Other { expected });
            }
            image
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO broadcast_images (kind, content_type, bytes, width, height, duration, streaming, \
                 in_telegram, telegram_size, poster, poster_key, created_by) \
                 VALUES ('video', $1, ''::bytea, $2, $3, $4, true, true, $5, $6, \
                     CASE WHEN $6::bytea IS NOT NULL THEN gen_random_uuid() END, $7) RETURNING id",
            )
            .bind(MP4_TYPE)
            .bind(whole(video.width, 1))
            .bind(whole(video.height, 1))
            .bind(whole(video.duration, 0))
            .bind(video.size.filter(|size| *size > 0))
            .bind(poster.and_then(poster_of))
            .bind(admin)
            .fetch_one(tx.conn())
            .await?
        }
    };
    sqlx::query(
        "INSERT INTO broadcast_video_files (image_id, bot_id, file_id) VALUES ($1, $2, $3) \
         ON CONFLICT (image_id, bot_id) DO UPDATE SET file_id = EXCLUDED.file_id, created_at = now()",
    )
    .bind(image)
    .bind(bot)
    .bind(&video.file_id)
    .execute(tx.conn())
    .await?;
    sqlx::query(
        "UPDATE broadcast_video_requests SET image_id = $2, done = true, note = NULL WHERE id = $1",
    )
    .bind(request)
    .bind(image)
    .execute(tx.conn())
    .await?;
    tx.commit().await?;
    Ok(Accepted::Ready)
}

pub async fn forget(db: &mut impl Db, image: i64, bot: i64) -> StoreResult<()> {
    sqlx::query("DELETE FROM broadcast_video_files WHERE image_id = $1 AND bot_id = $2")
        .bind(image)
        .bind(bot)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn poster(
    ctx: &ModuleContext,
    image: i64,
) -> Result<(&'static str, Vec<u8>), BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let bytes: Option<Vec<u8>> = sqlx::query_scalar::<_, Option<Vec<u8>>>(
        "SELECT poster FROM broadcast_images WHERE id = $1",
    )
    .bind(image)
    .fetch_optional(conn.conn())
    .await
    .map_err(sn_store::StoreError::from)?
    .flatten();
    let bytes = bytes.ok_or(sn_store::StoreError::NotFound("обложка видео"))?;
    let kind = image::ImageKind::sniff(&bytes).unwrap_or(ImageKind::Jpeg);
    Ok((kind.content_type(), bytes))
}

pub async fn prune(db: &mut impl Db) -> StoreResult<u64> {
    Ok(sqlx::query(
        "DELETE FROM broadcast_video_requests WHERE expires_at < now() - make_interval(hours => $1)",
    )
    .bind(KEEP_HOURS)
    .execute(db.conn())
    .await?
    .rows_affected())
}
