use super::*;
use sn_domain::settings::keys;

async fn put(services: &Services, key: &str, value: serde_json::Value) {
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings().set(key, &value, None).await.unwrap();
    }
    services.reload().await.unwrap();
}

async fn amounts(server: &MockServer) -> Vec<String> {
    let buttons = last_buttons(server).await;
    assert!(buttons.contains(&"topx".to_string()), "{buttons:?}");
    buttons
        .into_iter()
        .filter(|b| b.starts_with("top:"))
        .collect()
}

#[tokio::test]
async fn бот_показывает_суммы_оператора_по_порядку_и_для_каждой_валюты_свои() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 612, "/start")).await;
    handle_update(&ctx, callback_update(2, 612, "bal")).await;
    assert_eq!(
        amounts(&server).await,
        ["top:500", "top:1000", "top:2000", "top:5000"]
    );

    put(
        &services,
        keys::TOPUP_AMOUNTS,
        serde_json::json!({"USD": [1_500, 300, 99_999_999]}),
    )
    .await;
    handle_update(&ctx, callback_update(3, 612, "bal")).await;
    assert_eq!(amounts(&server).await, ["top:1500", "top:300"]);
    let labels = last_labels(&server).await;
    assert!(labels.iter().any(|l| l.contains("$15")), "{labels:?}");

    put(&services, keys::CURRENCY, serde_json::json!("RUB")).await;
    handle_update(&ctx, callback_update(4, 612, "bal")).await;
    assert_eq!(
        amounts(&server).await,
        ["top:30000", "top:50000", "top:100000", "top:200000"]
    );

    put(
        &services,
        keys::TOPUP_AMOUNTS,
        serde_json::json!({"USD": [1_500, 300], "RUB": [15_000, 70_000]}),
    )
    .await;
    handle_update(&ctx, callback_update(5, 612, "bal")).await;
    assert_eq!(amounts(&server).await, ["top:15000", "top:70000"]);
    let labels = last_labels(&server).await;
    assert!(
        labels.iter().any(|l| l.contains("150\u{a0}₽")),
        "{labels:?}"
    );
    db.cleanup().await;
}
