use super::*;
use crate::broadcast::TelegramSender;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::settings::keys;
use sn_modules::catalog::broadcast::telegram_video::{self, RequestNote, RequestState};
use sn_modules::catalog::broadcast::{self, Audience, Draft, MediaKind};
use wiremock::matchers::{body_partial_json, path};

const BOT: i64 = 123_456;

async fn ready() -> Option<(TestDb, Services, MockServer, BotCtx, AdminId)> {
    let (db, services, server, ctx) = setup().await?;
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-рассылок")
        .await
        .unwrap()
        .0;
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
    services.reload().await.unwrap();
    services.set_bot_sender(Some(Arc::new(TelegramSender::new(
        services.clone(),
        &server.uri(),
    ))));
    Some((db, services, server, ctx, admin))
}

fn start_of(link: &str) -> String {
    format!("/start {}", link.split_once("?start=").unwrap().1)
}

fn media_update(update_id: i64, from: i64, media: serde_json::Value) -> Update {
    let mut message = serde_json::json!({
        "message_id": update_id, "from": user(from),
        "chat": {"id": from, "type": "private"}, "date": 1
    });
    for (key, value) in media.as_object().unwrap() {
        message[key] = value.clone();
    }
    serde_json::from_value(serde_json::json!({ "update_id": update_id, "message": message }))
        .unwrap()
}

fn clip(file_id: &str, duration: i64) -> serde_json::Value {
    serde_json::json!({ "video": {
        "file_id": file_id, "file_unique_id": format!("u-{file_id}"),
        "width": 1920, "height": 1080, "duration": duration,
        "mime_type": "video/mp4", "file_size": 734_003_200i64,
        "thumbnail": {
            "file_id": "cover-1", "file_unique_id": "u-cover-1",
            "width": 320, "height": 180, "file_size": 64
        }
    }})
}

fn png() -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&320u32.to_be_bytes());
    bytes.extend_from_slice(&180u32.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

async fn cover(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path_regex(r"/getFile$"))
        .and(body_partial_json(
            serde_json::json!({ "file_id": "cover-1" }),
        ))
        .respond_with(ok(serde_json::json!({
            "file_id": "cover-1", "file_unique_id": "u-cover-1", "file_path": "thumbnails/file_1.png"
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/file/bot{TOKEN}/thumbnails/file_1.png")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(png()))
        .mount(server)
        .await;
}

async fn last(server: &MockServer) -> String {
    sent(server).await.last().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn ролик_по_ссылке_из_панели_становится_вложением_рассылки() {
    let Some((db, services, server, ctx, admin)) = ready().await else {
        return;
    };
    cover(&server).await;
    let module = services.module_context();
    let asked = telegram_video::ask(&module, None, None, admin)
        .await
        .unwrap();
    handle_update(&ctx, text_update(1, 801, &start_of(&asked.link))).await;
    let text = last(&server).await;
    assert!(
        text.starts_with("Пришлите сюда видео для рассылки."),
        "{text}"
    );
    assert!(text.contains("до 2 ГБ"), "{text}");
    assert!(client_of(&services, 801).await.is_none());

    handle_update(
        &ctx,
        media_update(
            2,
            801,
            serde_json::json!({ "document": {
                "file_id": "doc-1", "file_unique_id": "d", "file_name": "promo.mp4", "mime_type": "video/mp4"
            }}),
        ),
    )
    .await;
    assert!(last(&server).await.starts_with("Это файл, а не видео"));
    let status = async || {
        telegram_video::status(&module, asked.id, admin)
            .await
            .unwrap()
    };
    assert_eq!(
        (status().await.state, status().await.note),
        (RequestState::Opened, Some(RequestNote::File))
    );
    handle_update(
        &ctx,
        media_update(
            3,
            801,
            serde_json::json!({
                "animation": { "file_id": "gif-1", "file_unique_id": "g", "width": 320, "height": 180, "duration": 3 },
                "document": { "file_id": "gif-1", "file_unique_id": "g", "mime_type": "video/mp4" }
            }),
        ),
    )
    .await;
    assert!(last(&server).await.contains("сделал из ролика GIF"));
    assert_eq!(status().await.note, Some(RequestNote::Gif));

    handle_update(&ctx, media_update(4, 801, clip("big-1", 312))).await;
    assert!(last(&server).await.starts_with("Видео получено."));
    let done = status().await;
    assert_eq!((done.state, done.note), (RequestState::Done, None));
    let image = done.image.unwrap();
    assert_eq!((image.kind, image.duration), (MediaKind::Video, Some(312)));
    assert_eq!(
        (image.telegram, image.poster, image.size, image.bots),
        (true, true, 734_003_200, vec![BOT])
    );
    assert_eq!(
        telegram_video::poster(&module, image.id).await.unwrap(),
        ("image/png", png())
    );

    let before = sent(&server).await.len();
    handle_update(&ctx, media_update(5, 801, clip("big-2", 10))).await;
    assert_eq!(sent(&server).await.len(), before);
    handle_update(&ctx, text_update(6, 801, &start_of(&asked.link))).await;
    assert!(
        last(&server)
            .await
            .starts_with("Ссылка больше не действует")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn второй_ролик_другой_длины_для_той_же_рассылки_не_подходит() {
    let Some((db, services, server, ctx, admin)) = ready().await else {
        return;
    };
    let module = services.module_context();
    let first = telegram_video::ask(&module, None, None, admin)
        .await
        .unwrap();
    handle_update(&ctx, text_update(1, 802, &start_of(&first.link))).await;
    handle_update(&ctx, media_update(2, 802, clip("big-1", 3_725))).await;
    let image = telegram_video::status(&module, first.id, admin)
        .await
        .unwrap()
        .image
        .unwrap();
    assert!(!image.poster);
    let again = telegram_video::ask(&module, Some(BOT), Some(image.id), admin)
        .await
        .unwrap();
    handle_update(&ctx, text_update(3, 802, &start_of(&again.link))).await;
    assert!(last(&server).await.starts_with("Пришлите сюда то же видео"));
    handle_update(&ctx, media_update(4, 802, clip("big-2", 75))).await;
    assert_eq!(
        last(&server).await,
        "Это другой ролик: в рассылке видео на 1:02:05, а здесь 1:15. Перешлите то же видео."
    );
    handle_update(&ctx, media_update(5, 802, clip("big-3", 3_725))).await;
    assert!(last(&server).await.starts_with("Видео получено."));
    db.cleanup().await;
}

#[tokio::test]
async fn без_ссылки_и_с_выключенным_модулем_бот_отвечает_как_раньше() {
    let Some((db, services, server, ctx, admin)) = ready().await else {
        return;
    };
    let module = services.module_context();
    handle_update(&ctx, media_update(1, 803, clip("any", 5))).await;
    assert!(sent(&server).await.is_empty());
    let asked = telegram_video::ask(&module, None, None, admin)
        .await
        .unwrap();
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Broadcast, false, None)
        .await
        .unwrap();
    services.reload().await.unwrap();
    handle_update(&ctx, text_update(2, 803, &start_of(&asked.link))).await;
    assert!(!last(&server).await.contains("видео"));
    assert!(client_of(&services, 803).await.is_some());
    assert_eq!(
        telegram_video::status(&module, asked.id, admin)
            .await
            .unwrap()
            .state,
        RequestState::Waiting
    );
    db.cleanup().await;
}

#[tokio::test]
async fn рассылка_с_таким_роликом_уходит_по_коду_без_загрузки_файла() {
    let Some((db, services, server, ctx, admin)) = ready().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path_regex(r"/sendVideo$"))
        .respond_with(ok(serde_json::json!({
            "message_id": 7, "chat": {"id": 804, "type": "private"}, "date": 0,
            "video": {"file_id": "big-1", "file_unique_id": "u", "width": 1920, "height": 1080, "duration": 40}
        })))
        .mount(&server)
        .await;
    let module = services.module_context();
    let asked = telegram_video::ask(&module, None, None, admin)
        .await
        .unwrap();
    handle_update(&ctx, text_update(1, 804, &start_of(&asked.link))).await;
    handle_update(&ctx, media_update(2, 804, clip("big-1", 40))).await;
    handle_update(&ctx, text_update(3, 804, "/start")).await;
    let client = client_of(&services, 804).await.unwrap();
    let image = telegram_video::status(&module, asked.id, admin)
        .await
        .unwrap()
        .image
        .unwrap();
    let draft = Draft {
        channel: broadcast::Channel::Bot,
        subject: None,
        text: "Большое видео".into(),
        image_id: Some(image.id),
        poster_id: None,
        buttons: Vec::new(),
        audience: Audience::All,
        site: None,
    };
    broadcast::send_test(
        &module,
        &draft,
        broadcast::TestTarget::Client(client.id),
        None,
    )
    .await
    .unwrap();
    let request = server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.url.path().ends_with("/sendVideo"))
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["video"], "big-1");
    assert_eq!(body["caption"], "Большое видео");
    db.cleanup().await;
}
