use super::store::{self, ImageMeta};
use super::{BroadcastError, VIDEO_MAX_BYTES, invalid, rejected, video_problem};
use crate::context::{MediaRoot, ModuleContext};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sn_domain::ids::AdminId;
use sn_domain::video::{self, VideoInfo};
use sn_store::{Db, StoreError};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

pub const DISK_VIDEO_MAX: u64 = 2 * 1024 * 1024 * 1024;
pub const UPLOAD_PART: u64 = 8 * 1024 * 1024;
pub const RESERVE: u64 = 512 * 1024 * 1024;
pub const UPLOAD_KEEP_HOURS: i32 = 24;
pub const STRAY_AFTER: Duration = Duration::from_secs(3600);
const VIDEOS: &str = "videos";
const PARTS: &str = "uploads";
const NAME_MAX: usize = 255;

pub const NO_FOLDER: &str = "Ролики больше 50 МБ панель хранит в папке на диске сервера, а в этой установке её пока нет. Обновите панель на сервере командой sudo stealthnet update, и можно будет загружать ролики до 2 ГБ";
pub const FOLDER_LOCKED: &str = "Папка для роликов на сервере недоступна для записи. Выполните на сервере sudo stealthnet update: установщик создаст её с нужными правами";
pub const SITE_ONLY: &str = "Ролик больше 50 МБ показывается только на сайте: выберите «Только на сайте». Для бота загрузите ролик до 50 МБ или добавьте его через «Видео через Telegram»";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiskState {
    pub ready: bool,
    pub max: u64,
    pub part: u64,
    pub small: u64,
    pub hint: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Upload {
    pub key: Uuid,
    pub size: i64,
    pub received: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UploadAsk {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub modified: i64,
}

pub fn shelf(root: Option<MediaRoot>) -> Result<PathBuf, &'static str> {
    let root = root.ok_or(NO_FOLDER)?;
    if root.need_mount && !mounted(&root.path) {
        return Err(NO_FOLDER);
    }
    for sub in [VIDEOS, PARTS] {
        std::fs::create_dir_all(root.path.join(sub)).map_err(|_| FOLDER_LOCKED)?;
    }
    let probe = root
        .path
        .join(PARTS)
        .join(format!(".probe-{}", Uuid::new_v4().simple()));
    std::fs::write(&probe, b"").map_err(|_| FOLDER_LOCKED)?;
    let _ = std::fs::remove_file(&probe);
    Ok(root.path)
}

fn mounted(path: &Path) -> bool {
    let Ok(table) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    let wanted = path.to_string_lossy();
    let wanted = wanted.trim_end_matches('/');
    table
        .lines()
        .filter_map(|line| line.split(' ').nth(4))
        .any(|point| point.replace("\\040", " ") == wanted)
}

pub fn state(ctx: &ModuleContext) -> DiskState {
    let ready = shelf(ctx.core.media_dir());
    DiskState {
        ready: ready.is_ok(),
        max: DISK_VIDEO_MAX,
        part: UPLOAD_PART,
        small: VIDEO_MAX_BYTES as u64,
        hint: ready.err(),
    }
}

fn ready(ctx: &ModuleContext) -> Result<PathBuf, BroadcastError> {
    shelf(ctx.core.media_dir()).map_err(|hint| rejected("broadcast.disk", hint))
}

pub fn video_path(root: &Path, name: &str) -> Option<PathBuf> {
    valid_name(name).then(|| root.join(VIDEOS).join(name))
}

pub fn located(ctx: &ModuleContext, name: &str) -> Option<PathBuf> {
    let root = ctx.core.media_dir()?;
    video_path(&root.path, name)
}

fn valid_name(name: &str) -> bool {
    name.len() == 36
        && name.ends_with(".mp4")
        && name[..32]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn part_path(root: &Path, key: Uuid) -> PathBuf {
    root.join(PARTS).join(format!("{}.part", key.simple()))
}

#[cfg(test)]
thread_local! {
    pub static FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn free_space(path: &Path) -> Option<u64> {
    #[cfg(test)]
    if let Some(free) = FREE.with(std::cell::Cell::get) {
        return Some(free);
    }
    let stat = rustix::fs::statvfs(path).ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

pub fn size_text(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = bytes as f64 / MB;
    if mb >= 1024.0 {
        format!("{:.1} ГБ", mb / 1024.0).replace('.', ",")
    } else {
        format!("{} МБ", mb.ceil() as u64)
    }
}

fn room_for(root: &Path, left: u64) -> Result<(), BroadcastError> {
    let need = left.saturating_add(RESERVE);
    match free_space(root) {
        Some(free) if free < need => Err(rejected(
            "broadcast.disk_full",
            format!(
                "На диске панели не хватает места: нужно {}, свободно {}",
                size_text(need),
                size_text(free)
            ),
        )),
        _ => Ok(()),
    }
}

fn clean_name(raw: &str) -> String {
    let name: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "video.mp4".into()
    } else {
        name.into()
    }
}

fn not_found() -> BroadcastError {
    StoreError::NotFound("загрузка ролика: начните её заново").into()
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub async fn begin(
    ctx: &ModuleContext,
    ask: &UploadAsk,
    admin: Option<AdminId>,
) -> Result<Upload, BroadcastError> {
    let root = ready(ctx)?;
    if ask.size == 0 {
        return Err(rejected("broadcast.image", "Файл пустой"));
    }
    if ask.size > DISK_VIDEO_MAX {
        return Err(rejected(
            "broadcast.image",
            format!(
                "Ролик больше {}: панель принимает ролики до 2 ГБ",
                size_text(DISK_VIDEO_MAX)
            ),
        ));
    }
    let name = clean_name(&ask.name);
    let mut conn = ctx.store.conn().await?;
    let found: Option<Upload> = sqlx::query_as(
        "SELECT key, size, received FROM broadcast_uploads \
         WHERE admin_id IS NOT DISTINCT FROM $1 AND name = $2 AND size = $3 AND modified = $4 \
         ORDER BY touched_at DESC LIMIT 1",
    )
    .bind(admin.map(|a| a.0))
    .bind(&name)
    .bind(signed(ask.size))
    .bind(ask.modified)
    .fetch_optional(conn.conn())
    .await
    .map_err(StoreError::from)?;
    if let Some(found) = found {
        let on_disk = tokio::fs::metadata(part_path(&root, found.key))
            .await
            .map(|meta| meta.len())
            .unwrap_or(0);
        let received = unsigned(found.received).min(on_disk);
        room_for(&root, ask.size - received)?;
        let upload: Upload = sqlx::query_as(
            "UPDATE broadcast_uploads SET received = $2, touched_at = now() WHERE key = $1 \
             RETURNING key, size, received",
        )
        .bind(found.key)
        .bind(signed(received))
        .fetch_one(conn.conn())
        .await
        .map_err(StoreError::from)?;
        return Ok(upload);
    }
    room_for(&root, ask.size)?;
    let upload: Upload = sqlx::query_as(
        "INSERT INTO broadcast_uploads (admin_id, name, modified, size) VALUES ($1, $2, $3, $4) \
         RETURNING key, size, received",
    )
    .bind(admin.map(|a| a.0))
    .bind(&name)
    .bind(ask.modified)
    .bind(signed(ask.size))
    .fetch_one(conn.conn())
    .await
    .map_err(StoreError::from)?;
    tokio::fs::File::create(part_path(&root, upload.key))
        .await
        .map_err(|_| rejected("broadcast.disk", FOLDER_LOCKED))?;
    Ok(upload)
}

pub async fn status(ctx: &ModuleContext, key: Uuid) -> Result<Upload, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    sqlx::query_as("SELECT key, size, received FROM broadcast_uploads WHERE key = $1")
        .bind(key)
        .fetch_optional(conn.conn())
        .await
        .map_err(StoreError::from)?
        .ok_or_else(not_found)
}

pub async fn put(
    ctx: &ModuleContext,
    key: Uuid,
    at: u64,
    bytes: &[u8],
) -> Result<Upload, BroadcastError> {
    let root = ready(ctx)?;
    let mut tx = ctx.store.begin().await?;
    let upload: Upload = sqlx::query_as(
        "SELECT key, size, received FROM broadcast_uploads WHERE key = $1 FOR UPDATE",
    )
    .bind(key)
    .fetch_optional(tx.conn())
    .await
    .map_err(StoreError::from)?
    .ok_or_else(not_found)?;
    let received = unsigned(upload.received);
    let size = unsigned(upload.size);
    if at != received || bytes.is_empty() {
        return Ok(upload);
    }
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if length > UPLOAD_PART || received + length > size {
        return Err(invalid(
            "Часть ролика не того размера: начните загрузку заново",
        ));
    }
    room_for(&root, size - received)?;
    let path = part_path(&root, key);
    let written: std::io::Result<()> = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .await?;
        file.set_len(received).await?;
        file.seek(SeekFrom::Start(received)).await?;
        file.write_all(bytes).await?;
        file.sync_data().await
    }
    .await;
    if let Err(err) = written {
        tracing::warn!(error = %err, "часть ролика не записана");
        return Err(match free_space(&root) {
            Some(free) if free < length.saturating_add(RESERVE) => rejected(
                "broadcast.disk_full",
                format!(
                    "На диске панели не хватает места: нужно {}, свободно {}",
                    size_text((size - received).saturating_add(RESERVE)),
                    size_text(free)
                ),
            ),
            _ => rejected("broadcast.disk", FOLDER_LOCKED),
        });
    }
    let upload: Upload = sqlx::query_as(
        "UPDATE broadcast_uploads SET received = received + $2, touched_at = now() WHERE key = $1 \
         RETURNING key, size, received",
    )
    .bind(key)
    .bind(signed(length))
    .fetch_one(tx.conn())
    .await
    .map_err(StoreError::from)?;
    tx.commit().await?;
    Ok(upload)
}

pub async fn cancel(ctx: &ModuleContext, key: Uuid) -> Result<(), BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    sqlx::query("DELETE FROM broadcast_uploads WHERE key = $1")
        .bind(key)
        .execute(conn.conn())
        .await
        .map_err(StoreError::from)?;
    if let Some(root) = ctx.core.media_dir() {
        let _ = tokio::fs::remove_file(part_path(&root.path, key)).await;
    }
    Ok(())
}

fn examine(path: &Path) -> std::io::Result<(Result<VideoInfo, video::VideoProblem>, Vec<u8>)> {
    let mut file = std::fs::File::open(path)?;
    let total = file.metadata()?.len();
    let info = video::inspect_file(&mut file, total);
    if info.is_err() {
        return Ok((info, Vec::new()));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let got = file.read(&mut buf)?;
        if got == 0 {
            break;
        }
        hash.update(&buf[..got]);
    }
    Ok((info, hash.finalize().to_vec()))
}

pub async fn finish(
    ctx: &ModuleContext,
    key: Uuid,
    admin: Option<AdminId>,
) -> Result<ImageMeta, BroadcastError> {
    let root = ready(ctx)?;
    let mut tx = ctx.store.begin().await?;
    let upload: Upload = sqlx::query_as(
        "SELECT key, size, received FROM broadcast_uploads WHERE key = $1 FOR UPDATE",
    )
    .bind(key)
    .fetch_optional(tx.conn())
    .await
    .map_err(StoreError::from)?
    .ok_or_else(not_found)?;
    if upload.received != upload.size {
        return Err(invalid("Ролик загружен не до конца: продолжите загрузку"));
    }
    let part = part_path(&root, key);
    let checked = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || examine(&part))
            .await
            .map_err(|err| StoreError::Invalid(format!("проверка ролика: {err}")))?
    };
    let (info, sha256) = match checked {
        Ok((Ok(info), sha256)) => (info, sha256),
        Ok((Err(problem), _)) => {
            forget(&mut tx, key).await?;
            tx.commit().await?;
            let _ = tokio::fs::remove_file(&part).await;
            return Err(rejected("broadcast.image", video_problem(problem)));
        }
        Err(_) => {
            forget(&mut tx, key).await?;
            tx.commit().await?;
            let _ = tokio::fs::remove_file(&part).await;
            return Err(invalid(
                "Загруженный файл пропал с диска: загрузите ролик заново",
            ));
        }
    };
    let name = format!("{}.mp4", Uuid::new_v4().simple());
    let target = root.join(VIDEOS).join(&name);
    tokio::fs::rename(&part, &target)
        .await
        .map_err(|_| rejected("broadcast.disk", FOLDER_LOCKED))?;
    let inserted: Result<i64, StoreError> = async {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO broadcast_images (kind, content_type, bytes, width, height, duration, streaming, \
                                           created_by, disk_name, disk_size, disk_sha256) \
             VALUES ('video', $1, ''::bytea, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        )
        .bind(video::MP4_TYPE)
        .bind(i32::try_from(info.width).unwrap_or(i32::MAX))
        .bind(i32::try_from(info.height).unwrap_or(i32::MAX))
        .bind(i32::try_from(info.duration).unwrap_or(i32::MAX))
        .bind(info.streaming)
        .bind(admin.map(|a| a.0))
        .bind(&name)
        .bind(upload.size)
        .bind(&sha256)
        .fetch_one(tx.conn())
        .await?;
        sqlx::query("DELETE FROM broadcast_uploads WHERE key = $1")
            .bind(key)
            .execute(tx.conn())
            .await?;
        Ok(id)
    }
    .await;
    let id = match inserted {
        Ok(id) => id,
        Err(err) => {
            let _ = tokio::fs::remove_file(&target).await;
            return Err(err.into());
        }
    };
    if let Err(err) = tx.commit().await {
        let _ = tokio::fs::remove_file(&target).await;
        return Err(err.into());
    }
    let mut conn = ctx.store.conn().await?;
    Ok(store::image_meta(&mut conn, id)
        .await?
        .ok_or(StoreError::NotFound("видео рассылки"))?)
}

async fn forget(tx: &mut sn_store::Tx, key: Uuid) -> Result<(), StoreError> {
    sqlx::query("DELETE FROM broadcast_uploads WHERE key = $1")
        .bind(key)
        .execute(tx.conn())
        .await?;
    Ok(())
}

pub async fn on_disk(db: &mut impl Db, id: i64) -> Result<Option<(String, u64)>, StoreError> {
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT disk_name, disk_size FROM broadcast_images WHERE id = $1 AND disk_name IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(|(name, size)| (name, unsigned(size))))
}

pub async fn check_channel(
    db: &mut impl Db,
    image: Option<i64>,
    site_only: bool,
) -> Result<(), BroadcastError> {
    if let Some(id) = image
        && !site_only
        && on_disk(db, id).await?.is_some()
    {
        return Err(invalid(SITE_ONLY));
    }
    Ok(())
}

pub fn mark(ctx: &ModuleContext, image: &mut Option<ImageMeta>) {
    if let Some(meta) = image.as_mut() {
        mark_one(ctx, meta);
    }
}

pub fn mark_one(ctx: &ModuleContext, meta: &mut ImageMeta) {
    if let Some(name) = meta.disk_name.as_deref() {
        meta.missing = located(ctx, name).is_none_or(|path| !path.is_file());
    }
}

fn older_than(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_some_and(|passed| passed >= age)
}

pub async fn prune(ctx: &ModuleContext) -> Result<u64, StoreError> {
    let mut conn = ctx.store.conn().await?;
    let stale: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM broadcast_uploads WHERE touched_at < now() - make_interval(hours => $1) RETURNING key",
    )
    .bind(UPLOAD_KEEP_HOURS)
    .fetch_all(conn.conn())
    .await?;
    let Ok(root) = shelf(ctx.core.media_dir()) else {
        return Ok(0);
    };
    let mut removed = 0u64;
    for key in &stale {
        if tokio::fs::remove_file(part_path(&root, *key)).await.is_ok() {
            removed += 1;
        }
    }
    let live: Vec<Uuid> = sqlx::query_scalar("SELECT key FROM broadcast_uploads")
        .fetch_all(conn.conn())
        .await?;
    let kept: Vec<String> =
        sqlx::query_scalar("SELECT disk_name FROM broadcast_images WHERE disk_name IS NOT NULL")
            .fetch_all(conn.conn())
            .await?;
    drop(conn);
    let parts: Vec<String> = live
        .iter()
        .map(|key| format!("{}.part", key.simple()))
        .collect();
    for (sub, wanted) in [(PARTS, &parts), (VIDEOS, &kept)] {
        let Ok(entries) = std::fs::read_dir(root.join(sub)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if wanted.contains(&name) || !path.is_file() || !older_than(&path, STRAY_AFTER) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

pub async fn count(db: &mut impl Db) -> Result<i64, StoreError> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM broadcast_images WHERE disk_name IS NOT NULL")
            .fetch_one(db.conn())
            .await?,
    )
}
