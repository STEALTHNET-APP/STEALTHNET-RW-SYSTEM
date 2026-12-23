use super::*;
use sn_domain::module::ModuleId;
use sn_modules::catalog::leaving::surveys::{Occasion, body::templates, store};

async fn survey(services: &Services) -> i64 {
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Leaving, true, None)
        .await
        .unwrap();
    let body = templates().remove(0).body;
    let mut conn = services.store().conn().await.unwrap();
    let id = store::create(&mut conn, "Опрос", Occasion::Manual, 30, &body)
        .await
        .unwrap();
    store::enable(&mut conn, id).await.unwrap();
    id
}

async fn invite(services: &Services) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT id FROM survey_invites")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn written(services: &Services) -> Vec<(String, Vec<String>, Option<String>)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as("SELECT question, options, words FROM survey_answers ORDER BY question")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn опрос_проходится_в_боте_до_конца_и_слова_не_становятся_обращением() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 811, "/start")).await;
    let id = survey(&services).await;
    handle_update(&ctx, callback_update(2, 811, &format!("sv:s{id}:g"))).await;
    let i = invite(&services).await;
    assert!(last_text(&server).await.contains("Как вам сервис"));
    assert_eq!(
        last_buttons(&server).await,
        [
            format!("sv:i{i}:a:service:s1"),
            format!("sv:i{i}:a:service:s2"),
            format!("sv:i{i}:a:service:s3"),
            format!("sv:i{i}:a:service:s4"),
            format!("sv:i{i}:a:service:s5"),
            format!("sv:i{i}:n"),
            format!("sv:i{i}:x"),
        ]
    );
    handle_update(
        &ctx,
        callback_update(3, 811, &format!("sv:i{i}:a:service:s4")),
    )
    .await;
    assert!(last_text(&server).await.contains("Можно выбрать несколько"));
    handle_update(
        &ctx,
        callback_update(4, 811, &format!("sv:i{i}:a:likes:speed")),
    )
    .await;
    handle_update(&ctx, callback_update(5, 811, &format!("sv:i{i}:d:likes"))).await;
    assert!(
        last_text(&server)
            .await
            .contains("Напишите одним сообщением")
    );
    assert_eq!(
        Session::load(&services, 811).await.unwrap().awaiting,
        Some(Awaiting::SurveyWords)
    );
    handle_update(&ctx, text_update(6, 811, "Больше стран")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Спасибо, ответы записаны")
    );
    assert_eq!(
        written(&services).await,
        [
            ("improve".into(), vec![], Some("Больше стран".into())),
            ("likes".into(), vec!["speed".into()], None),
            ("service".into(), vec!["s4".into()], None),
        ]
    );
    assert_eq!(
        Session::load(&services, 811).await.unwrap(),
        Session::default()
    );
    let mut conn = services.store().conn().await.unwrap();
    let tickets: i64 = sqlx::query_scalar("SELECT count(*) FROM tickets")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(tickets, 0);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn от_опроса_можно_отказаться_а_чужая_и_испорченная_кнопка_ничего_не_пишет() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 812, "/start")).await;
    handle_update(&ctx, text_update(2, 813, "/start")).await;
    let id = survey(&services).await;
    handle_update(&ctx, callback_update(3, 812, &format!("sv:s{id}:g"))).await;
    let i = invite(&services).await;
    for (number, data) in [
        (4, format!("sv:i{i}:a:service:s4")),
        (5, "sv:".to_string()),
        (6, "sv:i0:a".to_string()),
    ] {
        handle_update(&ctx, callback_update(number, 813, &data)).await;
        assert!(last_text(&server).await.contains("Опрос закончен"));
    }
    assert!(written(&services).await.is_empty());
    handle_update(&ctx, callback_update(7, 812, &format!("sv:i{i}:x"))).await;
    assert!(
        last_text(&server)
            .await
            .contains("Больше не будем присылать опросы")
    );
    let mut conn = services.store().conn().await.unwrap();
    let state: String = sqlx::query_scalar("SELECT state FROM survey_invites")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(state, "declined");
    drop(conn);
    db.cleanup().await;
}
