use super::*;
use sn_domain::module::ModuleId;
use sn_modules::catalog::leaving;

async fn enable(services: &Services, module: ModuleId, on: bool) {
    services
        .modules()
        .set_enabled(services.store(), module, on, None)
        .await
        .unwrap();
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE leaving_switch SET enabled = true, since = '2020-01-01'")
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn ask(services: &Services, chat: i64) -> i64 {
    let client = client_of(services, chat).await.unwrap();
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO subscriptions (client_id, kind, expire_at) VALUES ($1, 'paid', now() - interval '25 hours')",
    )
    .bind(client.id.0)
    .execute(conn.conn())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE module_states SET updated_at = now() - interval '2 days' WHERE module = 'leaving'",
    )
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    let report = leaving::run(&services.module_context()).await.unwrap();
    assert_eq!(report.asked, 1);
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT broadcast_id FROM leaving_asks WHERE client_id = $1")
        .bind(client.id.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn saved(services: &Services) -> (Option<String>, Option<String>) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as("SELECT answer, words FROM leaving_asks")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn ответ_словами_не_становится_обращением_в_поддержку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 801, "/start")).await;
    enable(&services, ModuleId::Leaving, true).await;
    let batch = ask(&services, 801).await;

    handle_update(&ctx, callback_update(2, 801, &format!("lv:{batch}:other"))).await;
    assert!(
        last_text(&server)
            .await
            .contains("Напишите одним сообщением")
    );
    assert_eq!(last_buttons(&server).await, [format!("lvs:{batch}")]);
    let session = Session::load(&services, 801).await.unwrap();
    assert_eq!(session.awaiting, Some(Awaiting::LeavingWords));

    handle_update(&ctx, text_update(3, 801, "Переезжаю, вернусь летом")).await;
    assert!(last_text(&server).await.contains("Спасибо за ответ"));
    assert_eq!(
        saved(&services).await,
        (
            Some("other".into()),
            Some("Переезжаю, вернусь летом".into())
        )
    );
    assert_eq!(
        Session::load(&services, 801).await.unwrap(),
        Session::default()
    );
    let mut conn = services.store().conn().await.unwrap();
    let tickets: i64 = sqlx::query_scalar("SELECT count(*) FROM tickets")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(tickets, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn после_ответа_есть_кнопка_продлить_а_выключенный_опрос_закончен() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 802, "/start")).await;
    enable(&services, ModuleId::Leaving, true).await;
    let batch = ask(&services, 802).await;
    let price = format!("lv:{batch}:price");

    enable(&services, ModuleId::Leaving, false).await;
    handle_update(&ctx, callback_update(2, 802, &price)).await;
    assert!(last_text(&server).await.contains("опрос закончен"));
    assert_eq!(saved(&services).await, (None, None));

    enable(&services, ModuleId::Leaving, true).await;
    handle_update(&ctx, callback_update(3, 802, &price)).await;
    assert!(last_text(&server).await.contains("Спасибо за ответ"));
    assert!(
        last_buttons(&server)
            .await
            .iter()
            .any(|b| b.starts_with("buy:"))
    );
    assert_eq!(saved(&services).await, (Some("price".into()), None));

    handle_update(
        &ctx,
        callback_update(4, 802, &format!("lv:{batch}:quality")),
    )
    .await;
    assert_eq!(saved(&services).await, (Some("price".into()), None));
    db.cleanup().await;
}

#[tokio::test]
async fn просьбу_написать_можно_пропустить() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 803, "/start")).await;
    enable(&services, ModuleId::Leaving, true).await;
    let batch = ask(&services, 803).await;
    handle_update(&ctx, callback_update(2, 803, &format!("lv:{batch}:other"))).await;
    handle_update(&ctx, callback_update(3, 803, &format!("lvs:{batch}"))).await;
    assert!(last_text(&server).await.contains("Спасибо за ответ"));
    assert_eq!(saved(&services).await, (Some("other".into()), None));
    assert_eq!(
        Session::load(&services, 803).await.unwrap(),
        Session::default()
    );
    handle_update(
        &ctx,
        callback_update(4, 803, &format!("lv:{batch}:quality")),
    )
    .await;
    assert_eq!(saved(&services).await, (Some("other".into()), None));
    db.cleanup().await;
}
