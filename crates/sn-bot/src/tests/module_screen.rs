use super::*;
use sn_services::ext_modules::{secret_key, signing};
use sn_services::settings::write_secret;
use sn_services::updates::{BuildInfo, UpdateConfig};
use wiremock::matchers::path;

async fn install_module(services: &Services, port: u16) -> sn_domain::ids::AdminId {
    let owner = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-модуля")
        .await
        .unwrap()
        .0;
    let manifest = serde_json::json!({
        "format": 1,
        "id": "game",
        "name": "Бонус-игра",
        "version": "1.0.0",
        "author": "STEALTHNET",
        "description": null,
        "site": null,
        "webhook": null,
        "events": [],
        "permissions": ["clients_read"],
        "page": null,
        "bot": { "button": "🎮 Игра", "path": "/bot/screen" },
        "settings": [],
        "run": {
            "port": port,
            "health_path": "/healthz",
            "memory_mb": 128,
            "cpu_tenths": 5,
            "internet": true,
            "volumes": [],
            "images": []
        }
    });
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO ext_modules (id, manifest, events, installed_by, updated_by, managed, package, job) \
         VALUES ('game', $1, '{}', $2, $2, true, 'null', 'null')",
    )
    .bind(&manifest)
    .bind(owner.0)
    .execute(conn.conn())
    .await
    .unwrap();
    write_secret(
        &mut conn,
        services.secrets(),
        &secret_key("game"),
        Some(&signing::new_secret()),
        None,
    )
    .await
    .unwrap();
    let mut config = UpdateConfig::new(BuildInfo::new(None, None));
    config.modules_host = Some("127.0.0.1".into());
    services.set_update_config(Some(config));
    owner
}

fn module_port(server: &MockServer) -> u16 {
    server.address().port()
}

fn web_apps(body: &serde_json::Value) -> Vec<String> {
    body["reply_markup"]["inline_keyboard"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|row| row.as_array().cloned().unwrap_or_default())
        .filter_map(|b| b["web_app"]["url"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn своя_подпись_модуля_сохраняет_его_действие_и_сбрасывается() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let module = MockServer::start().await;
    let owner = install_module(&services, module_port(&module)).await;
    let labels = |id: &str, ru: &str, en: &str| sn_services::bot_layout::LayoutUpdate {
        module_labels: std::collections::BTreeMap::from([(
            id.to_string(),
            sn_domain::connect::Text::new(ru, en),
        )]),
        ..Default::default()
    };
    let ops = services.bot_layout();
    assert!(
        ops.update(&labels("missing", "Неизвестный", ""), owner)
            .await
            .is_err()
    );
    assert!(
        ops.update(&labels("game", "в две\nстроки", ""), owner)
            .await
            .is_err()
    );
    let view = ops
        .update(&labels("game", "🎁 Магазин", "Shop"), owner)
        .await
        .unwrap();
    assert_eq!(view.module_buttons[0].button, "🎮 Игра");
    let slot = view
        .screens
        .iter()
        .flat_map(|s| &s.slots)
        .find(|s| s.key == "menu.btn.modules")
        .unwrap();
    assert_eq!(slot.text, "🎁 Магазин");
    assert_eq!(slot.text_en, "Shop");
    handle_update(&ctx, text_update(1, 7103, "/start")).await;
    assert!(
        last_labels(&server)
            .await
            .contains(&"🎁 Магазин".to_string())
    );
    assert!(last_buttons(&server).await.contains(&"xm:game".to_string()));
    ops.update(&labels("game", "", ""), owner).await.unwrap();
    handle_update(&ctx, text_update(2, 7103, "/start")).await;
    assert!(last_labels(&server).await.contains(&"🎮 Игра".to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn кнопка_модуля_в_меню_открывает_его_экран() {
    let Some((_db, services, server, ctx)) = setup().await else {
        return;
    };
    let module = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot/screen"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": "🎮 <b>Игра</b>\n\n👉 Ваши попытки: 5",
            "buttons": [[{ "text": "🕹️ Играть", "web_app": "https://game.example/?v=1" }]]
        })))
        .mount(&module)
        .await;
    install_module(&services, module_port(&module)).await;
    handle_update(&ctx, text_update(1, 7101, "/start")).await;
    assert!(
        last_buttons(&server).await.contains(&"xm:game".to_string()),
        "{:?}",
        last_buttons(&server).await
    );
    assert!(last_labels(&server).await.contains(&"🎮 Игра".to_string()));
    handle_update(&ctx, callback_update(2, 7101, "xm:game")).await;
    let shown = sent(&server).await.last().cloned().unwrap();
    assert_eq!(shown["text"], "🎮 <b>Игра</b>\n\n👉 Ваши попытки: 5");
    assert_eq!(
        web_apps(&shown),
        vec!["https://game.example/?v=1".to_string()]
    );
    assert!(last_buttons(&server).await.contains(&"m".to_string()));
    let requests = module.received_requests().await.unwrap();
    let call = requests.last().unwrap();
    assert!(call.headers.get("webhook-signature").is_some());
    let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(body["type"], "bot_screen");
    assert_eq!(body["data"]["telegram_id"], 7101);
    assert_eq!(body["data"]["locale"], "ru");
}

#[tokio::test]
async fn недоступный_модуль_показывает_вежливый_экран() {
    let Some((_db, services, server, ctx)) = setup().await else {
        return;
    };
    let module = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot/screen"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&module)
        .await;
    install_module(&services, module_port(&module)).await;
    handle_update(&ctx, text_update(1, 7102, "/start")).await;
    handle_update(&ctx, callback_update(2, 7102, "xm:game")).await;
    assert_eq!(
        last_text(&server).await,
        "Раздел сейчас недоступен. Попробуйте через минуту."
    );
    assert!(last_buttons(&server).await.contains(&"m".to_string()));
    handle_update(&ctx, callback_update(3, 7102, "xm:nothing")).await;
    assert!(
        last_buttons(&server).await.contains(&"xm:game".to_string()),
        "незнакомый модуль ведёт в главное меню"
    );
}

#[tokio::test]
async fn broadcast_открывает_экран_модуля_и_проверяет_доступность_перед_стартом() {
    use sn_modules::catalog::broadcast::{self, BotSection, Draft};
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let modules = services.module_context();
    let options = broadcast::options(&modules).await.unwrap();
    assert_eq!(options.sections.len(), BotSection::ALL.len());
    let module = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot/screen"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": "Ваши попытки: 5",
            "buttons": [[{"text":"Играть","web_app":"https://game.example/"}]]
        })))
        .mount(&module)
        .await;
    let owner = install_module(&services, module_port(&module)).await;
    services
        .bot_layout()
        .update(
            &sn_services::bot_layout::LayoutUpdate {
                module_labels: std::collections::BTreeMap::from([(
                    "game".into(),
                    sn_domain::connect::Text::new("🎮 Сыграть", "Play"),
                )]),
                ..Default::default()
            },
            owner,
        )
        .await
        .unwrap();
    let options = broadcast::options(&modules).await.unwrap();
    let game = options
        .sections
        .iter()
        .find(|s| s.key.as_str() == "xm:game")
        .unwrap();
    assert_eq!(game.title, "🎮 Сыграть");
    let draft: Draft = serde_json::from_value(serde_json::json!({
        "text":"Новость", "audience":{"kind":"all"},
        "buttons":[{"text":game.title,"section":game.key}]
    }))
    .unwrap();
    let saved = broadcast::create(&modules, &draft, Some(owner))
        .await
        .unwrap();
    let callback = saved.buttons[0].out().callback.unwrap();
    assert_eq!(callback, "n:xm:game");
    handle_update(&ctx, text_update(1, 7104, "/start")).await;
    handle_update(&ctx, callback_update(2, 7104, &callback)).await;
    let shown = sent(&server).await.last().cloned().unwrap();
    assert_eq!(shown["text"], "Ваши попытки: 5");
    assert_eq!(web_apps(&shown), vec!["https://game.example/"]);
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE ext_modules SET enabled = false WHERE id = 'game'")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert_eq!(
        broadcast::options(&modules).await.unwrap().sections.len(),
        BotSection::ALL.len()
    );
    assert!(
        broadcast::create(&modules, &draft, Some(owner))
            .await
            .is_err()
    );
    assert!(
        broadcast::start(&modules, saved.id, None, Some(owner))
            .await
            .is_err()
    );
    db.cleanup().await;
}
