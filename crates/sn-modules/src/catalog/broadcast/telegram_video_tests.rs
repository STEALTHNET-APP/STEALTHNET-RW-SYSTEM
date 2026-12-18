use super::auto::{self, RuleDraft, Trigger, Unit};
use super::telegram_video::{self as remote, Accepted, RequestNote, RequestState, TelegramVideo};
use super::tests::{
    FakeSender, admin, code, context_with, draft, fast, json_of, owner, png, spawn_engine,
    tg_client, wait_status,
};
use super::*;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_domain::settings::keys;
use sn_store::Store;
use sn_store::testing::{TestDb, test_store};
use std::time::Instant;
use tower::ServiceExt;

const BOT: i64 = 77;
const SECOND: i64 = 88;
const PERSON: i64 = 500;
const ADMIN: AdminId = AdminId(1);

fn clip(file_id: &str, duration: i64) -> TelegramVideo {
    TelegramVideo {
        file_id: file_id.into(),
        width: 1920,
        height: 1080,
        duration,
        size: Some(186_000_000),
    }
}

async fn prepared(sender: &Arc<FakeSender>) -> Option<(TestDb, ModuleContext)> {
    let db = test_store().await?;
    owner(&db).await;
    let mut conn = db.store.conn().await.unwrap();
    conn.settings()
        .set(
            keys::BOT_USERNAME,
            &serde_json::json!("stealth_test_bot"),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    let ctx = context_with(&db.store, Some(sender.clone()), None);
    Some((db, ctx))
}

async fn second_bot(store: &Store) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO multi_bots (bot_id, name, username, enabled, status) \
         VALUES ($1, 'Запасной', 'second_test_bot', true, '{}'::jsonb)",
    )
    .bind(SECOND)
    .execute(conn.conn())
    .await
    .unwrap();
}

fn param(link: &str) -> String {
    link.split_once("?start=").unwrap().1.to_string()
}

async fn delivered(
    ctx: &ModuleContext,
    bot: i64,
    image: Option<i64>,
    video: &TelegramVideo,
) -> i64 {
    let asked = remote::ask(ctx, Some(bot), image, ADMIN).await.unwrap();
    let opened = remote::open(ctx, bot, PERSON, &param(&asked.link))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.again, image.is_some());
    assert_eq!(
        remote::accept(ctx, opened.id, video, None).await.unwrap(),
        Accepted::Ready
    );
    remote::status(ctx, asked.id, ADMIN)
        .await
        .unwrap()
        .image
        .unwrap()
        .id
}

#[tokio::test]
async fn ссылка_ждёт_ролик_и_отдаёт_его_панели_один_раз() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    let asked = remote::ask(&ctx, None, None, ADMIN).await.unwrap();
    assert!(
        asked
            .link
            .starts_with("https://t.me/stealth_test_bot?start=bvideo_"),
        "{}",
        asked.link
    );
    let start = param(&asked.link);
    assert!(start.len() <= 64);
    let state = async |id| remote::status(&ctx, id, ADMIN).await.unwrap().state;
    assert_eq!(state(asked.id).await, RequestState::Waiting);
    assert_eq!(
        code(
            remote::status(&ctx, asked.id, AdminId(2))
                .await
                .unwrap_err()
        ),
        "broadcast.video_link"
    );
    assert_eq!(remote::waiting(&ctx, BOT, PERSON).await.unwrap(), None);
    assert_eq!(
        remote::open(&ctx, SECOND, PERSON, &start).await.unwrap(),
        None
    );
    assert_eq!(
        remote::open(&ctx, BOT, PERSON, "bvideo_0000")
            .await
            .unwrap(),
        None
    );
    let opened = remote::open(&ctx, BOT, PERSON, &start)
        .await
        .unwrap()
        .unwrap();
    assert!(!opened.again);
    assert_eq!(remote::open(&ctx, BOT, 501, &start).await.unwrap(), None);
    assert!(
        remote::open(&ctx, BOT, PERSON, &start)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(state(asked.id).await, RequestState::Opened);
    assert_eq!(remote::waiting(&ctx, BOT, 501).await.unwrap(), None);
    assert_eq!(
        remote::waiting(&ctx, BOT, PERSON).await.unwrap(),
        Some(opened)
    );
    remote::refuse(&ctx, opened.id, RequestNote::File)
        .await
        .unwrap();
    let view = remote::status(&ctx, asked.id, ADMIN).await.unwrap();
    assert_eq!(view.note, Some(RequestNote::File));
    assert_eq!(view.image, None);
    let cover = png(320, 180);
    assert_eq!(
        remote::accept(&ctx, opened.id, &clip("VID-1", 84), Some(&cover))
            .await
            .unwrap(),
        Accepted::Ready
    );
    assert_eq!(
        remote::accept(&ctx, opened.id, &clip("VID-2", 84), None)
            .await
            .unwrap(),
        Accepted::Gone
    );
    assert_eq!(remote::waiting(&ctx, BOT, PERSON).await.unwrap(), None);
    let view = remote::status(&ctx, asked.id, ADMIN).await.unwrap();
    assert_eq!((view.state, view.note), (RequestState::Done, None));
    let image = view.image.unwrap();
    assert_eq!(
        (image.kind, image.width, image.height, image.duration),
        (MediaKind::Video, 1920, 1080, Some(84))
    );
    assert_eq!(
        (image.size, image.telegram, image.poster, image.bots),
        (186_000_000, true, true, vec![BOT])
    );
    assert_eq!(
        remote::poster(&ctx, image.id).await.unwrap(),
        ("image/png", cover)
    );
    assert!(media_part(&ctx, image.id, None).await.is_err());
    db.cleanup().await;
}

#[tokio::test]
async fn устаревшая_и_отменённая_ссылка_ролик_не_примет() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    let late = remote::ask(&ctx, None, None, ADMIN).await.unwrap();
    let opened = remote::open(&ctx, BOT, PERSON, &param(&late.link))
        .await
        .unwrap()
        .unwrap();
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query("UPDATE broadcast_video_requests SET expires_at = now() - interval '2 days'")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert_eq!(
        remote::status(&ctx, late.id, ADMIN).await.unwrap().state,
        RequestState::Expired
    );
    assert_eq!(remote::waiting(&ctx, BOT, PERSON).await.unwrap(), None);
    assert_eq!(
        remote::accept(&ctx, opened.id, &clip("VID-1", 5), None)
            .await
            .unwrap(),
        Accepted::Gone
    );
    let fresh = remote::ask(&ctx, None, None, ADMIN).await.unwrap();
    remote::open(&ctx, BOT, PERSON, &param(&fresh.link))
        .await
        .unwrap()
        .unwrap();
    cleanup(&ctx).await.unwrap();
    assert!(remote::status(&ctx, late.id, ADMIN).await.is_err());
    assert_eq!(
        remote::status(&ctx, fresh.id, ADMIN).await.unwrap().state,
        RequestState::Opened
    );
    remote::withdraw(&ctx, fresh.id, AdminId(2)).await.unwrap();
    assert!(remote::waiting(&ctx, BOT, PERSON).await.unwrap().is_some());
    remote::withdraw(&ctx, fresh.id, ADMIN).await.unwrap();
    assert_eq!(remote::waiting(&ctx, BOT, PERSON).await.unwrap(), None);
    db.cleanup().await;
}

#[tokio::test]
async fn рассылка_ждёт_ролик_у_каждого_включённого_бота() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    second_bot(&db.store).await;
    tg_client(&db.store, 9901).await;
    let image = delivered(&ctx, BOT, None, &clip("MAIN", 84)).await;
    let mut message = draft("Смотрите видео", Audience::All);
    message.image_id = Some(image);
    let saved = create(&ctx, &message, None).await.unwrap();
    let refused = start(&ctx, saved.id, None, None).await.unwrap_err();
    assert!(
        refused.to_string().contains("нет у @second_test_bot"),
        "{refused}"
    );
    assert_eq!(code(refused), "broadcast.video_bots");

    let asked = remote::ask(&ctx, Some(SECOND), Some(image), ADMIN)
        .await
        .unwrap();
    assert!(
        asked
            .link
            .starts_with("https://t.me/second_test_bot?start=")
    );
    let opened = remote::open(&ctx, SECOND, PERSON, &param(&asked.link))
        .await
        .unwrap()
        .unwrap();
    assert!(opened.again);
    assert_eq!(
        remote::accept(&ctx, opened.id, &clip("SPARE", 15), None)
            .await
            .unwrap(),
        Accepted::Other { expected: 84 }
    );
    assert_eq!(
        remote::status(&ctx, asked.id, ADMIN).await.unwrap().note,
        Some(RequestNote::Other)
    );
    assert_eq!(
        remote::accept(&ctx, opened.id, &clip("SPARE", 85), None)
            .await
            .unwrap(),
        Accepted::Ready
    );
    let view = remote::status(&ctx, asked.id, ADMIN).await.unwrap();
    assert_eq!(
        view.image.map(|i| (i.id, i.bots)),
        Some((image, vec![BOT, SECOND]))
    );
    let mut conn = db.store.conn().await.unwrap();
    let data = media_data(&mut conn, image).await.unwrap();
    assert_eq!(data.file_for(Some(BOT)), Some("MAIN"));
    assert_eq!(data.file_for(Some(SECOND)), Some("SPARE"));
    assert_eq!(data.file_for(Some(99)), None);
    drop(conn);
    start(&ctx, saved.id, None, None).await.unwrap();

    let engine = spawn_engine(&ctx, &sender, fast());
    let done = wait_status(&db.store, saved.id, Status::Done).await;
    engine.stop().await;
    assert_eq!(done.progress.sent, 1);
    let sent = sender.sent();
    assert_eq!(
        sent[0].media.as_deref(),
        Some("video 1920x1080 84s cached:MAIN")
    );
    assert!(!sent[0].optional);
    db.cleanup().await;
}

#[tokio::test]
async fn видео_только_для_своих_роликов_и_проверка_на_себе_просит_прислать() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    let photo = upload_image(&ctx, &png(640, 480), None).await.unwrap();
    assert_eq!(
        code(
            remote::ask(&ctx, None, Some(photo.id), ADMIN)
                .await
                .unwrap_err()
        ),
        "broadcast.image"
    );
    assert_eq!(
        code(remote::ask(&ctx, Some(99), None, ADMIN).await.unwrap_err()),
        "broadcast.bot"
    );
    second_bot(&db.store).await;
    let client = tg_client(&db.store, 9911).await;
    let image = delivered(&ctx, SECOND, None, &clip("SPARE", 30)).await;
    let mut message = draft("Смотрите видео", Audience::All);
    message.image_id = Some(image);
    let refused = send_test(&ctx, &message, TestTarget::Client(client), None)
        .await
        .unwrap_err();
    assert_eq!(code(refused), "broadcast.video_bots");
    delivered(&ctx, BOT, Some(image), &clip("MAIN", 30)).await;
    sender.answer(9911, vec![Delivery::StaleFile]);
    send_test(&ctx, &message, TestTarget::Client(client), None)
        .await
        .unwrap();
    let media: Vec<Option<String>> = sender.sent().into_iter().map(|sent| sent.media).collect();
    assert_eq!(
        media,
        vec![
            Some("video 1920x1080 30s cached:MAIN".to_string()),
            Some("video 1920x1080 30s absent".to_string()),
        ]
    );
    let mut conn = db.store.conn().await.unwrap();
    let meta = store::image_meta(&mut conn, image).await.unwrap().unwrap();
    assert_eq!(meta.bots, vec![SECOND]);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn устаревший_код_файла_забывается_посреди_рассылки() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    tg_client(&db.store, 9921).await;
    let image = delivered(&ctx, BOT, None, &clip("OLD", 12)).await;
    let mut message = draft("Смотрите видео", Audience::All);
    message.image_id = Some(image);
    let saved = create(&ctx, &message, None).await.unwrap();
    start(&ctx, saved.id, None, None).await.unwrap();
    sender.answer(
        9921,
        vec![
            Delivery::StaleFile,
            Delivery::Failed {
                error: "У бота нет видео".into(),
                retry: false,
            },
        ],
    );
    let engine = spawn_engine(&ctx, &sender, fast());
    let done = wait_status(&db.store, saved.id, Status::Done).await;
    engine.stop().await;
    assert_eq!((done.progress.sent, done.progress.failed), (0, 1));
    let media: Vec<Option<String>> = sender.sent().into_iter().map(|sent| sent.media).collect();
    assert_eq!(
        media,
        vec![
            Some("video 1920x1080 12s cached:OLD".to_string()),
            Some("video 1920x1080 12s absent".to_string()),
        ]
    );
    assert_eq!(done.image.map(|image| image.bots), Some(Vec::new()));
    db.cleanup().await;
}

#[tokio::test]
async fn авторассылка_без_ролика_у_бота_предупреждает_и_шлёт_текст() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    let store = &db.store;
    second_bot(store).await;
    let image = delivered(&ctx, SECOND, None, &clip("SPARE", 20)).await;
    let client = tg_client(store, 9931).await;
    let mut conn = store.conn().await.unwrap();
    let now = crate::catalog::db_now(&mut conn).await.unwrap();
    sqlx::query(
        "INSERT INTO subscriptions (client_id, kind, expire_at, first_connected_at) VALUES ($1, 'paid', $2, now())",
    )
    .bind(client.0)
    .bind(now + Span::days(3) - Span::hours(1))
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let rule = RuleDraft {
        trigger: Trigger::Expiring,
        amount: 3,
        unit: Unit::Days,
        percent: None,
        with_autorenew: false,
        channel: Channel::Bot,
        subject: None,
        text: "Подписка скоро закончится".into(),
        image_id: Some(image),
        poster_id: None,
        buttons: Vec::new(),
        en: None,
        enabled: true,
        audience: None,
        promo: None,
        site: None,
    };
    let saved = create_rule(&ctx, &rule, None).await.unwrap();
    let listed = async || {
        rules(&ctx)
            .await
            .unwrap()
            .into_iter()
            .find(|item| item.id == saved.id)
            .unwrap()
            .notice
    };
    let notice = listed().await.unwrap();
    assert!(
        notice.starts_with("Видео нет у @stealth_test_bot:"),
        "{notice}"
    );
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    let engine = spawn_engine(&ctx, &sender, fast());
    let started = Instant::now();
    while sender.sent().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    engine.stop().await;
    let sent = sender.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].media.as_deref(), Some("video 1920x1080 20s absent"));
    assert!(sent[0].optional);
    delivered(&ctx, BOT, Some(image), &clip("MAIN", 20)).await;
    assert_eq!(listed().await, None);
    db.cleanup().await;
}

#[tokio::test]
async fn админка_просит_ссылку_следит_за_роликом_и_показывает_обложку() {
    let sender = FakeSender::new();
    let Some((db, ctx)) = prepared(&sender).await else {
        return;
    };
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = |method: &str, uri: &str, role: AdminRole, body: Option<serde_json::Value>| {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/broadcast{uri}"))
            .extension(admin(role));
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        router.clone().oneshot(
            request
                .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
                .unwrap(),
        )
    };
    let denied = call(
        "POST",
        "/video",
        AdminRole::Support,
        Some(serde_json::json!({})),
    )
    .await
    .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let options = json_of(
        call("GET", "/options", AdminRole::Admin, None)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        options["bots"],
        serde_json::json!([{ "id": BOT, "username": "stealth_test_bot", "name": null, "primary": true }])
    );
    let asked = json_of(
        call(
            "POST",
            "/video",
            AdminRole::Admin,
            Some(serde_json::json!({})),
        )
        .await
        .unwrap(),
    )
    .await;
    let id = asked["id"].as_str().unwrap().to_string();
    let opened = remote::open(&ctx, BOT, PERSON, &param(asked["link"].as_str().unwrap()))
        .await
        .unwrap()
        .unwrap();
    let cover = png(320, 180);
    remote::accept(&ctx, opened.id, &clip("VID", 84), Some(&cover))
        .await
        .unwrap();
    let view = json_of(
        call("GET", &format!("/video/{id}"), AdminRole::Admin, None)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(view["state"], "done");
    assert_eq!(view["image"]["telegram"], true);
    let image = view["image"]["id"].as_i64().unwrap();
    let shown = call(
        "GET",
        &format!("/images/{image}/poster"),
        AdminRole::Admin,
        None,
    )
    .await
    .unwrap();
    assert_eq!(shown.status(), StatusCode::OK);
    assert_eq!(shown.headers()["content-type"], "image/png");
    let file = call("GET", &format!("/images/{image}"), AdminRole::Admin, None)
        .await
        .unwrap();
    assert_eq!(file.status(), StatusCode::NOT_FOUND);
    let removed = call("DELETE", &format!("/video/{id}"), AdminRole::Admin, None)
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::OK);
    db.cleanup().await;
}
