use super::site_tests::rows;
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, draft, fast, fast_mail, json_of, mail_client,
    owner, spawn_engine, spawn_mail, tg_client, wait_status,
};
use super::*;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_store::Store;
use sn_store::testing::test_store;
use std::collections::HashSet;
use std::time::{Duration as Wait, Instant};
use tower::ServiceExt;

async fn run(store: &Store, sql: &str, id: i64) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(sql)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn state(store: &Store, broadcast: i64, client: ClientId, lane: &str) -> String {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT state FROM broadcast_recipients WHERE broadcast_id = $1 AND client_id = $2 AND channel = $3",
    )
    .bind(broadcast)
    .bind(client.0)
    .bind(lane)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn остановленная_продолжается_и_никому_не_уходит_дважды() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::slow(Wait::from_millis(20));
    let ctx = context_with(store, Some(sender.clone()), None);
    for chat in 72_001..72_041 {
        tg_client(store, chat).await;
    }
    let made = create(&ctx, &draft("Продолжим", Audience::All), None)
        .await
        .unwrap();
    let started_at = start(&ctx, made.id, None, None).await.unwrap().started_at;
    let config = EngineConfig {
        per_second: 60,
        in_flight: 3,
        ..fast()
    };
    let engine = spawn_engine(&ctx, &sender, config);
    let started = Instant::now();
    while sender.sent().len() < 8 {
        assert!(started.elapsed() < Wait::from_secs(10));
        tokio::time::sleep(Wait::from_millis(5)).await;
    }
    cancel(&ctx, made.id, None).await.unwrap();
    tokio::time::sleep(Wait::from_millis(300)).await;
    let stopped = view(&ctx, made.id).await.unwrap();
    let sent = sender.sent().len();
    assert!(sent < 40);
    let left = stopped.left.expect("есть кому отправить");
    assert_eq!(left.clients, 40 - i64::try_from(sent).unwrap());
    assert_eq!((left.recipients, left.emails), (left.clients, 0));
    run(
        store,
        "INSERT INTO broadcast_sales (broadcast_id, reached, before_buyers, settled, counted_at) \
         VALUES ($1, 1, 0, true, now())",
        made.id,
    )
    .await;

    let back = resume(&ctx, made.id, None).await.unwrap();
    assert_eq!(back.status, Status::Sending);
    assert_eq!(back.started_at, started_at);
    assert_eq!(
        (back.finished_at, back.notice, back.left),
        (None, None, None)
    );
    assert_eq!(
        code(resume(&ctx, made.id, None).await.unwrap_err()),
        "broadcast.state"
    );
    let done = wait_status(store, made.id, Status::Done).await;
    engine.stop().await;
    let chats = sender.chats();
    assert_eq!(chats.len(), 40);
    assert_eq!(chats.iter().collect::<HashSet<_>>().len(), 40);
    assert_eq!((done.progress.sent, done.progress.skipped), (40, 0));
    assert_eq!(
        code(resume(&ctx, made.id, None).await.unwrap_err()),
        "broadcast.state"
    );
    let mut conn = store.conn().await.unwrap();
    let settled: bool =
        sqlx::query_scalar("SELECT settled FROM broadcast_sales WHERE broadcast_id = $1")
            .bind(made.id)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert!(!settled, "продажи после продолжения считаются заново");
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'broadcast.resumed'")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(logged, 1);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn продолжение_пропускает_тех_кому_уже_нельзя_или_судьба_неизвестна() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    let both = mail_client(store, Some(72_101), Some("both@example.com")).await;
    let stopped_bot = mail_client(store, Some(72_102), None).await;
    let unsubscribed = mail_client(store, None, Some("quiet@example.com")).await;
    let blocked = mail_client(store, Some(72_103), None).await;
    let unknown = mail_client(store, Some(72_104), None).await;
    let moved = mail_client(store, Some(72_105), None).await;
    let made = create(
        &ctx,
        &Draft {
            channel: Channel::Both,
            subject: Some("Новости".into()),
            ..draft("Оставшимся", Audience::All)
        },
        None,
    )
    .await
    .unwrap();
    start(&ctx, made.id, None, None).await.unwrap();
    let stopped = cancel(&ctx, made.id, None).await.unwrap();
    assert_eq!(
        stopped.left,
        Some(Left {
            clients: 6,
            recipients: 5,
            emails: 2
        })
    );
    run(
        store,
        "UPDATE clients SET bot_unreachable = true WHERE id = $1",
        stopped_bot.0,
    )
    .await;
    run(
        store,
        "INSERT INTO broadcast_unsubscribes (email) SELECT value FROM client_identities \
         WHERE client_id = $1 AND kind = 'email'",
        unsubscribed.0,
    )
    .await;
    run(
        store,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        blocked.0,
    )
    .await;
    run(
        store,
        "UPDATE broadcast_recipients SET attempts = 1 WHERE client_id = $1",
        unknown.0,
    )
    .await;
    run(
        store,
        "UPDATE client_identities SET value = '72999' WHERE client_id = $1",
        moved.0,
    )
    .await;
    assert_eq!(
        view(&ctx, made.id).await.unwrap().left,
        Some(Left {
            clients: 1,
            recipients: 1,
            emails: 1
        })
    );
    resume(&ctx, made.id, None).await.unwrap();
    let bot = spawn_engine(&ctx, &sender, fast());
    let post = spawn_mail(&ctx, &mail, fast_mail());
    wait_status(store, made.id, Status::Done).await;
    bot.stop().await;
    post.stop().await;
    assert_eq!(sender.chats(), vec![72_101]);
    let to: Vec<String> = mail.mailed().into_iter().map(|m| m.to).collect();
    assert_eq!(to, vec!["both@example.com".to_string()]);
    assert_eq!(state(store, made.id, both, "email").await, "sent");
    for client in [stopped_bot, blocked, unknown, moved] {
        assert_eq!(state(store, made.id, client, "bot").await, "skipped");
    }
    db.cleanup().await;
}

#[tokio::test]
async fn продолжать_нечего_если_получателей_не_осталось() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(FakeSender::new()), Some(mail.clone()));
    let only = mail_client(store, None, Some("one@example.com")).await;
    let made = create(
        &ctx,
        &Draft {
            channel: Channel::Email,
            subject: Some("Новости".into()),
            ..draft("Письмо", Audience::All)
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        code(resume(&ctx, made.id, None).await.unwrap_err()),
        "broadcast.state"
    );
    start(&ctx, made.id, None, None).await.unwrap();
    cancel(&ctx, made.id, None).await.unwrap();
    *mail.ready.lock().unwrap() = Err("почта не настроена".into());
    assert!(resume(&ctx, made.id, None).await.is_err());
    assert_eq!(
        view(&ctx, made.id).await.unwrap().status,
        Status::Canceled,
        "без почты рассылка остаётся остановленной"
    );
    run(
        store,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        only.0,
    )
    .await;
    assert_eq!(view(&ctx, made.id).await.unwrap().left, None);
    assert_eq!(
        code(resume(&ctx, made.id, None).await.unwrap_err()),
        "broadcast.empty"
    );
    assert_eq!(rows(store, "broadcast_recipients").await, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn продолжить_может_только_тот_у_кого_есть_право_на_рассылки() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let ctx = context_with(&db.store, Some(FakeSender::new()), None);
    tg_client(&db.store, 72_201).await;
    let made = create(&ctx, &draft("По праву", Audience::All), None)
        .await
        .unwrap();
    start(&ctx, made.id, None, None).await.unwrap();
    cancel(&ctx, made.id, None).await.unwrap();
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = |role| {
        Request::post(format!("/broadcast/broadcasts/{}/resume", made.id))
            .extension(admin(role))
            .body(Body::empty())
            .unwrap()
    };
    let denied = router
        .clone()
        .oneshot(call(AdminRole::Support))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let resumed = router.oneshot(call(AdminRole::Admin)).await.unwrap();
    assert_eq!(resumed.status(), StatusCode::OK);
    let resumed = json_of(resumed).await;
    assert_eq!(resumed["status"], "sending");
    assert_eq!(resumed["left"], serde_json::Value::Null);
    db.cleanup().await;
}
