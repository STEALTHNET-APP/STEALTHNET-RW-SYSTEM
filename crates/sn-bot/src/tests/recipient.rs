use super::reference::{Bench, bench, person, press, say};
use super::*;
use crate::notify::templates;
use sn_domain::bot_content::ButtonOverride;
use sn_services::bot_content::ContentUpdate;

async fn texts(bench: &Bench, list: &[(&str, &str)]) {
    bench
        .services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                texts: list
                    .iter()
                    .map(|(key, text)| (key.to_string(), Some(text.to_string())))
                    .collect(),
                ..ContentUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn номер_и_ник_подставляются_каждому_клиенту_свои() {
    let Some(bench) = bench().await else { return };
    texts(
        &bench,
        &[
            (
                "menu.greeting",
                "Профиль: {user}\nЧат id: <code>{id}</code>",
            ),
            ("sub.none", "{user}, подписки нет"),
        ],
    )
    .await;
    let anna = person(4301, "ru", Some("anna_k"));
    let mut plain = person(4302, "ru", None);
    plain["first_name"] = serde_json::json!("Аня <3");

    handle_update(&bench.ctx, say(1, &anna, "/start")).await;
    let menu = last_text(&bench.server).await;
    assert!(
        menu.contains("Профиль: @anna_k\nЧат id: <code>4301</code>"),
        "{menu}"
    );
    handle_update(&bench.ctx, say(2, &plain, "/start")).await;
    let menu = last_text(&bench.server).await;
    assert!(
        menu.contains("Профиль: Аня &lt;3\nЧат id: <code>4302</code>"),
        "{menu}"
    );
    handle_update(&bench.ctx, press(3, &anna, "subs")).await;
    assert_eq!(last_text(&bench.server).await, "@anna_k, подписки нет");

    let renamed = person(4301, "ru", Some("anna_new"));
    handle_update(&bench.ctx, press(4, &renamed, "m")).await;
    let menu = last_text(&bench.server).await;
    assert!(menu.contains("Профиль: @anna_new\n"), "{menu}");
    bench.db.cleanup().await;
}

#[tokio::test]
async fn номер_и_ник_есть_и_в_уведомлениях() {
    let Some(bench) = bench().await else { return };
    texts(
        &bench,
        &[(
            "notify.subscription_renewed_plain",
            "{user}, подписка продлена. Ваш номер {id}",
        )],
    )
    .await;
    let handler = NotifyHandler::new(&BotConfig {
        api_base: bench.server.uri(),
        ..BotConfig::default()
    });
    for (chat, username, wanted) in [(4303, Some("anna_k"), "@anna_k"), (4304, None, "Алексей")]
    {
        handle_update(
            &bench.ctx,
            say(chat, &person(chat, "ru", username), "/start"),
        )
        .await;
        let client = client_of(&bench.services, chat).await.unwrap();
        let done = notify(
            &bench.services,
            &handler,
            client.id,
            templates::SUBSCRIPTION_RENEWED,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(done, JobResult::Done);
        assert_eq!(
            last_text(&bench.server).await,
            format!("{wanted}, подписка продлена. Ваш номер {chat}")
        );
    }
    bench.db.cleanup().await;
}

#[tokio::test]
async fn на_кнопках_номера_и_ника_нет() {
    let Some(bench) = bench().await else { return };
    let err = bench
        .services
        .bot_content_ops()
        .update_content(
            &ContentUpdate {
                buttons: [(
                    "menu.btn.buy".to_string(),
                    Some(ButtonOverride {
                        text: Some("Купить, {user}".into()),
                        ..ButtonOverride::default()
                    }),
                )]
                .into_iter()
                .collect(),
                ..ContentUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("{user}"), "{err}");
    bench.db.cleanup().await;
}
