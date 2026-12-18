use super::auto::{self, Trigger};
use super::auto_promo_tests::plain_draft;
use super::disk::{self, FREE, UploadAsk};
use super::site::{self};
use super::site_tests::feed;
use super::site_video_tests::{body, fetch, head, key_of, publish, site_draft};
use super::tests::{code, disk_context};
use super::*;
use crate::catalog::testing;
use crate::context::MediaRoot;
use axum::http::{StatusCode, header};
use futures_util::TryStreamExt;
use sha2::{Digest, Sha256};
use sn_domain::video::sample;
use sn_store::Store;
use sn_store::testing::test_store;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sn-media-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn root(&self) -> Option<MediaRoot> {
        Some(MediaRoot {
            path: self.0.clone(),
            need_mount: false,
        })
    }

    fn videos(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.0.join("videos"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn part(&self, key: Uuid) -> PathBuf {
        self.0
            .join("uploads")
            .join(format!("{}.part", key.simple()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ask(name: &str, size: usize) -> UploadAsk {
    UploadAsk {
        name: name.into(),
        size: u64::try_from(size).unwrap(),
        modified: 1_766_000_000_000,
    }
}

async fn send_all(ctx: &ModuleContext, key: Uuid, bytes: &[u8], from: usize, step: usize) {
    let mut at = from;
    while at < bytes.len() {
        let end = (at + step).min(bytes.len());
        let got = disk::put(ctx, key, at as u64, &bytes[at..end])
            .await
            .unwrap();
        assert_eq!(got.received, end as i64);
        at = end;
    }
}

async fn upload(ctx: &ModuleContext, bytes: &[u8]) -> ImageMeta {
    let started = disk::begin(ctx, &ask("clip.mp4", bytes.len()), None)
        .await
        .unwrap();
    send_all(ctx, started.key, bytes, 0, 4096).await;
    disk::finish(ctx, started.key, None).await.unwrap()
}

fn clip(width: u32, height: u32, seconds: u32) -> Vec<u8> {
    let mut bytes = sample::mp4(width, height, seconds, true);
    bytes.extend(sample::boxed(b"free", &vec![7u8; 20_000]));
    bytes
}

fn age(path: &Path, hours: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(hours * 3600))
        .unwrap();
}

async fn uploads(store: &Store) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM broadcast_uploads")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn большой_ролик_загружается_частями_с_докачкой_и_отдаётся_из_файла() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let folder = Folder::new();
    let ctx = disk_context(store, folder.root());
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let bytes = clip(1920, 1080, 75);
    let total = bytes.len();
    assert!(total > 20_000);

    let state = options(&ctx).await.unwrap().disk;
    assert!(state.ready, "{state:?}");
    assert_eq!(
        (state.max, state.part, state.small, state.hint),
        (disk::DISK_VIDEO_MAX, disk::UPLOAD_PART, 50_000_000, None)
    );

    let started = disk::begin(&ctx, &ask("Обзор.mp4", total), None)
        .await
        .unwrap();
    assert_eq!((started.size, started.received), (total as i64, 0));
    let first = disk::put(&ctx, started.key, 0, &bytes[..1000])
        .await
        .unwrap();
    assert_eq!(first.received, 1000);
    let again = disk::put(&ctx, started.key, 0, &bytes[..1000])
        .await
        .unwrap();
    assert_eq!(again.received, 1000);
    let ahead = disk::put(&ctx, started.key, 5000, &bytes[5000..6000])
        .await
        .unwrap();
    assert_eq!(ahead.received, 1000);
    let overflow = [&bytes[1000..], b"extra".as_slice()].concat();
    assert_eq!(
        code(
            disk::put(&ctx, started.key, 1000, &overflow)
                .await
                .unwrap_err()
        ),
        "broadcast.invalid"
    );

    let mut part = std::fs::OpenOptions::new()
        .append(true)
        .open(folder.part(started.key))
        .unwrap();
    std::io::Write::write_all(&mut part, b"half-written tail").unwrap();
    drop(part);
    let resumed = disk::begin(&ctx, &ask("Обзор.mp4", total), None)
        .await
        .unwrap();
    assert_eq!((resumed.key, resumed.received), (started.key, 1000));
    std::fs::File::options()
        .write(true)
        .open(folder.part(started.key))
        .unwrap()
        .set_len(600)
        .unwrap();
    let shorter = disk::begin(&ctx, &ask("Обзор.mp4", total), None)
        .await
        .unwrap();
    assert_eq!((shorter.key, shorter.received), (started.key, 600));
    assert_eq!(disk::status(&ctx, started.key).await.unwrap().received, 600);
    let other = disk::begin(&ctx, &ask("Другой.mp4", total), None)
        .await
        .unwrap();
    assert_ne!(other.key, started.key);
    disk::cancel(&ctx, other.key).await.unwrap();
    assert!(!folder.part(other.key).exists());

    assert_eq!(
        code(disk::finish(&ctx, started.key, None).await.unwrap_err()),
        "broadcast.invalid"
    );
    send_all(&ctx, started.key, &bytes, 600, 1500).await;
    let video = disk::finish(&ctx, started.key, None).await.unwrap();
    assert_eq!(
        (video.kind, video.width, video.height, video.duration),
        (MediaKind::Video, 1920, 1080, Some(75))
    );
    assert_eq!(
        (video.size, video.disk, video.missing),
        (total as i64, true, false)
    );
    assert_eq!(uploads(store).await, 0);
    assert!(!folder.part(started.key).exists());
    let names = folder.videos();
    assert_eq!(names.len(), 1);
    assert_eq!(
        std::fs::read(folder.0.join("videos").join(&names[0])).unwrap(),
        bytes
    );
    let mut conn = store.conn().await.unwrap();
    let (stored, sum): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT bytes, disk_sha256 FROM broadcast_images WHERE id = $1")
            .bind(video.id)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    drop(conn);
    assert!(stored.is_empty());
    assert_eq!(sum, Sha256::digest(&bytes).to_vec());

    let mut bot = super::tests::draft("В бот", Audience::All);
    bot.image_id = Some(video.id);
    assert_eq!(
        create(&ctx, &bot, None).await.unwrap_err().to_string(),
        disk::SITE_ONLY
    );
    let refused = create_rule(
        &ctx,
        &auto::RuleDraft {
            image_id: Some(video.id),
            ..plain_draft(Trigger::Lapsed, 30)
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.to_string(), disk::SITE_ONLY);

    let sent = publish(&ctx, &site_draft("Большой ролик", video.id)).await;
    let item = feed(&ctx, client).await.items.remove(0);
    assert_eq!(item.id, sent.id);
    let key = key_of(store, video.id).await;
    assert_eq!(
        item.video.as_ref().map(|clip| clip.url.clone()),
        Some(format!("/api/public/m/broadcast/videos/{key}"))
    );

    let part = fetch(&ctx, &format!("/videos/{key}"), Some("bytes=10-19")).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        head(&part, header::CONTENT_RANGE),
        format!("bytes 10-19/{total}")
    );
    assert_eq!(head(&part, header::CONTENT_TYPE), "video/mp4");
    assert_eq!(body(part).await, bytes[10..20].to_vec());
    let tail = fetch(&ctx, &format!("/videos/{key}"), Some("bytes=-7")).await;
    assert_eq!(tail.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(body(tail).await, bytes[total - 7..].to_vec());
    assert_eq!(
        fetch(
            &ctx,
            &format!("/videos/{key}"),
            Some(&format!("bytes={total}-"))
        )
        .await
        .status(),
        StatusCode::RANGE_NOT_SATISFIABLE
    );
    let whole = fetch(&ctx, &format!("/videos/{key}"), None).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(head(&whole, header::CONTENT_LENGTH), total.to_string());
    assert_eq!(
        head(&whole, header::CACHE_CONTROL),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(body(whole).await, bytes);

    let MediaPart::Whole {
        source: MediaSource::Disk(path),
        total: size,
        ..
    } = media_part(&ctx, video.id, None).await.unwrap()
    else {
        panic!("ролик должен отдаваться из файла");
    };
    let pieces: Vec<Vec<u8>> = disk_chunks(path, size, 999).try_collect().await.unwrap();
    assert_eq!(pieces.len(), total.div_ceil(999));
    assert_eq!(pieces.concat(), bytes);
    db.cleanup().await;
}

#[tokio::test]
async fn без_папки_битый_файл_и_нехватка_места_дают_понятный_ответ() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let bytes = sample::mp4(1280, 720, 12, false);

    let bare = disk_context(store, None);
    let state = options(&bare).await.unwrap().disk;
    assert_eq!((state.ready, state.hint), (false, Some(disk::NO_FOLDER)));
    let refused = disk::begin(&bare, &ask("clip.mp4", bytes.len()), None)
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), disk::NO_FOLDER);
    assert_eq!(code(refused), "broadcast.disk");
    let small = upload_media(&bare, &bytes, None).await.unwrap();
    assert!(!small.disk);

    let folder = Folder::new();
    let unmounted = disk_context(
        store,
        Some(MediaRoot {
            path: folder.0.clone(),
            need_mount: true,
        }),
    );
    assert_eq!(disk::state(&unmounted).hint, Some(disk::NO_FOLDER));
    let blocked = folder.0.join("taken");
    std::fs::write(&blocked, b"not a folder").unwrap();
    let locked = disk_context(
        store,
        Some(MediaRoot {
            path: blocked,
            need_mount: false,
        }),
    );
    assert_eq!(disk::state(&locked).hint, Some(disk::FOLDER_LOCKED));

    let ctx = disk_context(store, folder.root());
    assert_eq!(
        code(
            disk::begin(&ctx, &ask("huge.mp4", 0), None)
                .await
                .unwrap_err()
        ),
        "broadcast.image"
    );
    let too_big = UploadAsk {
        size: disk::DISK_VIDEO_MAX + 1,
        ..ask("huge.mp4", 1)
    };
    assert_eq!(
        code(disk::begin(&ctx, &too_big, None).await.unwrap_err()),
        "broadcast.image"
    );

    FREE.with(|free| free.set(Some(300 * 1024 * 1024)));
    let full = disk::begin(&ctx, &ask("clip.mp4", 400 * 1024 * 1024), None)
        .await
        .unwrap_err();
    assert_eq!(
        full.to_string(),
        "На диске панели не хватает места: нужно 912 МБ, свободно 300 МБ"
    );
    assert_eq!(code(full), "broadcast.disk_full");
    FREE.with(|free| free.set(None));
    let started = disk::begin(&ctx, &ask("clip.mp4", bytes.len()), None)
        .await
        .unwrap();
    disk::put(&ctx, started.key, 0, &bytes[..100])
        .await
        .unwrap();
    FREE.with(|free| free.set(Some(1024)));
    let midway = disk::put(&ctx, started.key, 100, &bytes[100..200])
        .await
        .unwrap_err();
    assert!(midway.to_string().contains("свободно 1 МБ"), "{midway}");
    assert_eq!(code(midway), "broadcast.disk_full");
    FREE.with(|free| free.set(None));
    assert_eq!(disk::status(&ctx, started.key).await.unwrap().received, 100);

    let junk = b"this is definitely not an mp4 file".repeat(40);
    let bad = disk::begin(&ctx, &ask("junk.mp4", junk.len()), None)
        .await
        .unwrap();
    send_all(&ctx, bad.key, &junk, 0, 500).await;
    let refused = disk::finish(&ctx, bad.key, None).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        video_problem(sn_domain::video::VideoProblem::NotMp4)
    );
    assert_eq!(code(refused), "broadcast.image");
    assert!(!folder.part(bad.key).exists());
    assert!(disk::status(&ctx, bad.key).await.is_err());
    assert!(folder.videos().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn пропавший_файл_виден_в_админке_а_уборка_не_трогает_живое() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let folder = Folder::new();
    let ctx = disk_context(store, folder.root());
    site::switch(&ctx, true, None).await.unwrap();
    let reader = testing::client(store).await;
    let bytes = clip(1280, 720, 30);
    let kept = upload(&ctx, &bytes).await;
    let lost = upload(&ctx, &bytes).await;
    let shown = publish(&ctx, &site_draft("Ролик на месте", kept.id)).await;
    let gone = publish(&ctx, &site_draft("Ролик пропал", lost.id)).await;
    let names = folder.videos();
    assert_eq!(names.len(), 2);

    let mut conn = store.conn().await.unwrap();
    let lost_name: String =
        sqlx::query_scalar("SELECT disk_name FROM broadcast_images WHERE id = $1")
            .bind(lost.id)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    drop(conn);
    std::fs::remove_file(folder.0.join("videos").join(&lost_name)).unwrap();
    let viewed = view(&ctx, gone.id).await.unwrap();
    let image = viewed.image.unwrap();
    assert_eq!((image.disk, image.missing), (true, true));
    let fine = view(&ctx, shown.id).await.unwrap().image.unwrap();
    assert_eq!((fine.disk, fine.missing), (true, false));
    let items = feed(&ctx, reader).await.items;
    let clips: Vec<(i64, bool)> = items
        .iter()
        .map(|item| (item.id, item.video.as_ref().unwrap().missing))
        .collect();
    assert_eq!(clips, vec![(gone.id, true), (shown.id, false)]);
    let card = site::news(&ctx, reader)
        .await
        .unwrap()
        .unwrap()
        .card
        .unwrap();
    assert_eq!((card.id, card.video.unwrap().missing), (gone.id, true));
    let json = serde_json::to_value(&items[0]).unwrap();
    assert_eq!(json["video"]["missing"], true);
    assert!(json["video"].get("disk").is_none());
    assert!(media_part(&ctx, lost.id, None).await.is_err());
    let key = key_of(store, lost.id).await;
    assert_eq!(
        fetch(&ctx, &format!("/videos/{key}"), Some("bytes=0-9"))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&ctx, &format!("/videos/{key}"), None).await.status(),
        StatusCode::NOT_FOUND
    );

    for name in folder.videos() {
        age(&folder.0.join("videos").join(name), 48);
    }
    let stray_old = folder
        .0
        .join("videos")
        .join(format!("{}.mp4", Uuid::new_v4().simple()));
    std::fs::write(&stray_old, b"old").unwrap();
    age(&stray_old, 2);
    let stray_new = folder
        .0
        .join("videos")
        .join(format!("{}.mp4", Uuid::new_v4().simple()));
    std::fs::write(&stray_new, b"new").unwrap();
    let going = disk::begin(&ctx, &ask("live.mp4", bytes.len()), None)
        .await
        .unwrap();
    disk::put(&ctx, going.key, 0, &bytes[..500]).await.unwrap();
    age(&folder.part(going.key), 5);
    let stale = disk::begin(&ctx, &ask("stale.mp4", bytes.len()), None)
        .await
        .unwrap();
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "UPDATE broadcast_uploads SET touched_at = now() - interval '25 hours' WHERE key = $1",
    )
    .bind(stale.key)
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let orphan_part = folder
        .0
        .join("uploads")
        .join(format!("{}.part", Uuid::new_v4().simple()));
    std::fs::write(&orphan_part, b"part").unwrap();
    age(&orphan_part, 2);

    disk::prune(&ctx).await.unwrap();
    let left = folder.videos();
    assert!(left.contains(&names.iter().find(|n| **n != lost_name).unwrap().clone()));
    assert!(
        left.contains(
            &stray_new
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        )
    );
    assert!(!stray_old.exists());
    assert!(folder.part(going.key).exists());
    assert!(!folder.part(stale.key).exists());
    assert!(disk::status(&ctx, stale.key).await.is_err());
    assert_eq!(disk::status(&ctx, going.key).await.unwrap().received, 500);
    assert!(!orphan_part.exists());
    db.cleanup().await;
}
