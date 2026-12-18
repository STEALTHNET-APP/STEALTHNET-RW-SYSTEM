use super::auto::{self, Trigger};
use super::auto_promo_tests::{exec, lapse, now_of, plain_draft};
use super::site::{self, Show};
use super::site_tests::{feed, news};
use super::tests::{code, context_with, png};
use super::*;
use crate::catalog::testing;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use sn_domain::video::sample;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

const FOREVER: &str = "public, max-age=31536000, immutable";

const CARD: Show = Show {
    shown: true,
    card: true,
    until: None,
};

pub(super) fn site_draft(text: &str, image: i64) -> Draft {
    Draft {
        channel: Channel::Site,
        site: Some(CARD),
        image_id: Some(image),
        ..super::tests::draft(text, Audience::All)
    }
}

pub(super) async fn publish(ctx: &ModuleContext, body: &Draft) -> Broadcast {
    let made = create(ctx, body, None).await.unwrap();
    start(ctx, made.id, None, None).await.unwrap()
}

pub(super) async fn key_of(store: &Store, id: i64) -> Uuid {
    let mut conn = store.conn().await.unwrap();
    store::image_key(&mut conn, id).await.unwrap()
}

pub(super) async fn fetch(
    ctx: &ModuleContext,
    uri: &str,
    range: Option<&str>,
) -> axum::response::Response {
    let mut request = Request::builder().method("GET").uri(uri);
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    routes::public(ctx.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

pub(super) fn head(response: &axum::response::Response, name: header::HeaderName) -> &str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

pub(super) async fn body(response: axum::response::Response) -> Vec<u8> {
    to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

async fn as_telegram(store: &Store, id: i64, poster: Option<&[u8]>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "UPDATE broadcast_images SET in_telegram = true, bytes = ''::bytea, poster = $2, \
         poster_key = CASE WHEN $2::bytea IS NOT NULL THEN gen_random_uuid() END \
         WHERE id = $1",
    )
    .bind(id)
    .bind(poster)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn видео_с_компьютера_выходит_на_сайт_с_обложкой_и_отдаётся_частями() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let bytes = sample::mp4(1280, 720, 34, true);
    let video = upload_video(&ctx, &bytes, None).await.unwrap();
    assert!(!video.poster);
    let sent = publish(&ctx, &site_draft("Как подключиться", video.id)).await;
    let key = key_of(store, video.id).await;

    let item = feed(&ctx, client).await.items.remove(0);
    assert_eq!((item.id, item.image), (sent.id, None));
    let clip = item.video.unwrap();
    assert_eq!(clip.url, format!("/api/public/m/broadcast/videos/{key}"));
    assert_eq!(
        (clip.poster, clip.width, clip.height, clip.duration),
        (None, 1280, 720, 34)
    );
    assert!(news(&ctx, client).await.card.unwrap().video.is_some());

    let framed = add_poster(&ctx, video.id, &png(1280, 720), Some(12_000), None)
        .await
        .unwrap();
    assert_eq!(framed.at, Some(12_000));
    let with_cover = publish(
        &ctx,
        &Draft {
            poster_id: Some(framed.id),
            ..site_draft("С обложкой", video.id)
        },
    )
    .await;
    assert_eq!(with_cover.poster, Some(framed));
    let item = feed(&ctx, client).await.items.remove(0);
    assert_eq!(item.id, with_cover.id);
    assert_eq!(
        item.video.unwrap().poster,
        Some(format!("/api/public/m/broadcast/posters/{}", framed.key))
    );
    let poster = fetch(&ctx, &format!("/posters/{}", framed.key), None).await;
    assert_eq!(poster.status(), StatusCode::OK);
    assert_eq!(head(&poster, header::CONTENT_TYPE), "image/png");
    assert_eq!(head(&poster, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(head(&poster, header::CACHE_CONTROL), FOREVER);
    assert_eq!(body(poster).await, png(1280, 720));
    assert_eq!(
        fetch(&ctx, &format!("/posters/{}", Uuid::new_v4()), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(
            add_poster(&ctx, video.id, b"not a picture", None, None)
                .await
                .unwrap_err()
        ),
        "broadcast.image"
    );

    let part = fetch(&ctx, &format!("/videos/{key}"), Some("bytes=10-19")).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(head(&part, header::CONTENT_TYPE), "video/mp4");
    assert_eq!(head(&part, header::ACCEPT_RANGES), "bytes");
    assert_eq!(
        head(&part, header::CONTENT_RANGE),
        format!("bytes 10-19/{}", bytes.len())
    );
    assert_eq!(head(&part, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(
        head(&part, header::CONTENT_SECURITY_POLICY),
        "default-src 'none'; sandbox"
    );
    assert_eq!(head(&part, header::CACHE_CONTROL), FOREVER);
    assert!(part.headers().get(header::SET_COOKIE).is_none());
    assert_eq!(body(part).await, bytes[10..20].to_vec());
    let whole = fetch(&ctx, &format!("/videos/{key}"), None).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(head(&whole, header::CONTENT_TYPE), "video/mp4");
    assert_eq!(head(&whole, header::ACCEPT_RANGES), "bytes");
    assert_eq!(
        head(&whole, header::CONTENT_LENGTH),
        bytes.len().to_string()
    );
    assert_eq!(head(&whole, header::CACHE_CONTROL), FOREVER);
    assert_eq!(body(whole).await, bytes);
    assert_eq!(
        fetch(&ctx, &format!("/videos/{key}"), Some("bytes=99999999-"))
            .await
            .status(),
        StatusCode::RANGE_NOT_SATISFIABLE
    );

    let photo = upload_image(&ctx, &png(1200, 600), None).await.unwrap();
    let photo_key = key_of(store, photo.id).await;
    assert_eq!(
        fetch(&ctx, &format!("/videos/{photo_key}"), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&ctx, &format!("/videos/{}", Uuid::new_v4()), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&ctx, &format!("/images/{key}"), None).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn видео_через_telegram_на_сайте_только_обложкой_и_в_только_на_сайте_не_принимается() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let video = upload_video(&ctx, &sample::mp4(1280, 720, 20, false), None)
        .await
        .unwrap();
    let sent = publish(&ctx, &site_draft("Ролик", video.id)).await;
    let key = key_of(store, video.id).await;

    as_telegram(store, video.id, Some(&png(320, 180))).await;
    let item = feed(&ctx, client).await.items.remove(0);
    assert_eq!((item.id, item.video), (sent.id, None));
    let cover = item.image.unwrap();
    assert!(cover.url.starts_with("/api/public/m/broadcast/posters/"));
    assert_eq!((cover.width, cover.height), (1280, 720));
    assert_eq!(
        fetch(&ctx, &format!("/videos/{key}"), Some("bytes=0-9"))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(
            add_poster(&ctx, video.id, &png(640, 360), None, None)
                .await
                .unwrap_err()
        ),
        "broadcast.image"
    );

    as_telegram(store, video.id, None).await;
    let item = feed(&ctx, client).await.items.remove(0);
    assert_eq!((item.image, item.video), (None, None));

    let refused = create(&ctx, &site_draft("Только сайт", video.id), None)
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), SITE_TELEGRAM_VIDEO);
    assert_eq!(code(refused), "broadcast.invalid");

    let local = upload_video(&ctx, &sample::mp4(640, 360, 5, false), None)
        .await
        .unwrap();
    assert!(
        create(&ctx, &site_draft("С компьютера", local.id), None)
            .await
            .is_ok()
    );
    let mut letter = super::tests::draft("Письмо", Audience::All);
    letter.channel = Channel::Email;
    letter.subject = Some("Новости".into());
    letter.image_id = Some(local.id);
    assert_eq!(
        code(create(&ctx, &letter, None).await.unwrap_err()),
        "broadcast.invalid"
    );
}

#[tokio::test]
async fn рассылки_и_правила_до_обновления_остаются_без_видео_на_сайте() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let video = upload_video(&ctx, &sample::mp4(1280, 720, 20, false), None)
        .await
        .unwrap();

    let early = testing::client(store).await;
    let old = publish(&ctx, &site_draft("Старая рассылка", video.id)).await;
    exec(
        store,
        "UPDATE broadcasts SET site_video = false WHERE id = $1",
        old.id,
    )
    .await;
    let item = feed(&ctx, early).await.items.remove(0);
    assert_eq!((item.id, item.image, item.video), (old.id, None, None));

    lapse(store, early, 30, now).await;
    let rule = create_rule(
        &ctx,
        &auto::RuleDraft {
            image_id: Some(video.id),
            ..plain_draft(Trigger::Lapsed, 30)
        },
        None,
    )
    .await
    .unwrap();
    exec(
        store,
        "UPDATE auto_broadcasts SET site_video = false WHERE id = $1",
        rule.id,
    )
    .await;
    auto::check(&ctx, now).await.unwrap();
    let from_rule = feed(&ctx, early).await.items;
    let from_rule = from_rule
        .iter()
        .find(|item| item.text == "Возвращайтесь")
        .unwrap();
    assert_eq!((&from_rule.image, &from_rule.video), (&None, &None));

    let late = testing::client(store).await;
    lapse(store, late, 30, now).await;
    update_rule(
        &ctx,
        rule.id,
        &auto::RuleDraft {
            image_id: Some(video.id),
            ..plain_draft(Trigger::Lapsed, 30)
        },
        None,
    )
    .await
    .unwrap();
    auto::check(&ctx, now).await.unwrap();
    let fresh = feed(&ctx, late)
        .await
        .items
        .into_iter()
        .find(|item| item.text == "Возвращайтесь")
        .unwrap();
    assert!(fresh.video.is_some());
    let still = feed(&ctx, early).await.items;
    assert!(still.iter().all(|item| item.video.is_none()));

    let resaved = update(&ctx, old.id, &site_draft("Старая рассылка", video.id)).await;
    assert!(resaved.is_err());
    let item = feed(&ctx, early)
        .await
        .items
        .into_iter()
        .find(|item| item.id == old.id)
        .unwrap();
    assert_eq!(item.video, None);
}

#[tokio::test]
async fn у_копии_своя_обложка_а_ролик_тот_же() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, None, None);
    site::switch(&ctx, true, None).await.unwrap();
    let client = testing::client(store).await;
    let video = upload_video(&ctx, &sample::mp4(1280, 720, 20, false), None)
        .await
        .unwrap();
    let first = add_poster(&ctx, video.id, &png(1280, 720), Some(3_000), None)
        .await
        .unwrap();
    let original = publish(
        &ctx,
        &Draft {
            poster_id: Some(first.id),
            ..site_draft("Оригинал", video.id)
        },
    )
    .await;

    let copied = copy(&ctx, original.id, None).await.unwrap();
    assert_eq!(copied.image.as_ref().map(|image| image.id), Some(video.id));
    assert_eq!(copied.poster, Some(first));
    let second = add_poster(&ctx, video.id, &png(640, 360), None, None)
        .await
        .unwrap();
    assert_ne!(first.key, second.key);
    let changed = update(
        &ctx,
        copied.id,
        &Draft {
            poster_id: Some(second.id),
            ..site_draft("Копия", video.id)
        },
    )
    .await
    .unwrap();
    assert_eq!(changed.poster, Some(second));
    assert_eq!(changed.image.map(|image| image.id), Some(video.id));
    let mut conn = store.conn().await.unwrap();
    assert_eq!(
        store::view(&mut conn, original.id).await.unwrap().poster,
        Some(first)
    );
    drop(conn);
    start(&ctx, copied.id, None, None).await.unwrap();

    let items = feed(&ctx, client).await.items;
    let cover = |id: i64| {
        items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| item.video.clone())
            .and_then(|clip| clip.poster)
    };
    assert_eq!(
        cover(original.id),
        Some(format!("/api/public/m/broadcast/posters/{}", first.key))
    );
    assert_eq!(
        cover(copied.id),
        Some(format!("/api/public/m/broadcast/posters/{}", second.key))
    );
    for poster in [first, second] {
        assert_eq!(
            fetch(&ctx, &format!("/posters/{}", poster.key), None)
                .await
                .status(),
            StatusCode::OK
        );
    }

    let other = upload_video(&ctx, &sample::mp4(640, 360, 5, false), None)
        .await
        .unwrap();
    let refused = create(
        &ctx,
        &Draft {
            poster_id: Some(first.id),
            ..site_draft("Чужая обложка", other.id)
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.to_string(), POSTER_ELSEWHERE);

    let rule = create_rule(
        &ctx,
        &auto::RuleDraft {
            image_id: Some(video.id),
            poster_id: Some(first.id),
            ..plain_draft(Trigger::Lapsed, 30)
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rule.poster, Some(first));
    let rule = update_rule(
        &ctx,
        rule.id,
        &auto::RuleDraft {
            image_id: Some(video.id),
            poster_id: Some(second.id),
            ..plain_draft(Trigger::Lapsed, 30)
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rule.poster, Some(second));
    let mut conn = store.conn().await.unwrap();
    assert_eq!(
        store::view(&mut conn, original.id).await.unwrap().poster,
        Some(first)
    );
}
