use super::*;
use crate::bot_layout::LayoutUpdate;
use crate::{EnvFallbacks, ServiceDeps, SystemClock};
use sn_domain::bot_content::{ButtonOverride, ButtonStyle, ContentConfig};
use sn_domain::bot_layout::{Audience, LinkButton, MenuMode, Screen as LayoutScreen};
use sn_domain::bot_screens::{Action, ButtonDef, Entries, ScreenDef, Show};
use sn_modules::ModuleRegistry;
use sn_payments::ProviderRegistry;
use sn_store::SecretBox;
use sn_store::testing::{TestDb, test_store};

const PRIMARY: &str = "424201:PRIMARY-token-abcdefghijk";
const EXTRA: &str = "424202:EXTRA-token-abcdefghijklm";

async fn setup() -> Option<(TestDb, Services, AdminId)> {
    let db = test_store().await?;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(SystemClock),
        env: EnvFallbacks {
            bot_token: Some(PRIMARY.into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-экранов")
        .await
        .unwrap()
        .0;
    Some((db, services, admin))
}

fn button(id: &str, text: &str, action: Action) -> ButtonDef {
    ButtonDef {
        id: id.into(),
        text: text.into(),
        text_en: String::new(),
        emoji_id: None,
        style: None,
        show: Show::Always,
        action,
    }
}

fn help_schema() -> Schema {
    Schema {
        screens: vec![
            ScreenDef {
                id: "s1".into(),
                name: "Помощь".into(),
                text: "Пишите нам\nНомер: {telegram_id}".into(),
                rows: vec![
                    vec![button(
                        "b1",
                        "Документы",
                        Action::Screen {
                            screen: "s2".into(),
                        },
                    )],
                    vec![button("b2", "Главное меню", Action::Menu)],
                ],
                ..ScreenDef::default()
            },
            ScreenDef {
                id: "s2".into(),
                name: "Документы".into(),
                text: "Документы".into(),
                rows: vec![
                    vec![button(
                        "b3",
                        "",
                        Action::Document {
                            document: "d1".into(),
                        },
                    )],
                    vec![button("b4", "Назад", Action::Back)],
                ],
                ..ScreenDef::default()
            },
        ],
        entries: Entries {
            support: Some("s1".into()),
        },
    }
}

async fn put(services: &Services, key: &str, value: serde_json::Value) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings().set(key, &value, None).await.unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

async fn raw(services: &Services, key: &str) -> Option<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings().get(key).await.unwrap()
}

async fn documents(services: &Services) {
    put(
        services,
        DOCUMENTS_KEY,
        json!([
            {"title": "Оферта", "url": "https://example.com/offer"},
            {"title": "Политика", "url": "https://example.com/policy"}
        ]),
    )
    .await;
}

async fn publish_help(services: &Services, admin: AdminId, bot_id: i64) -> ScreensView {
    let ops = services.bot_screens();
    let view = ops.view(Some(bot_id)).await.unwrap();
    let view = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: view.draft.version,
                schema: help_schema(),
            },
            admin,
        )
        .await
        .unwrap();
    ops.publish(
        bot_id,
        &PublishRequest {
            version: view.draft.version,
            rev: view.live.as_ref().map_or(0, |l| l.rev),
        },
        admin,
    )
    .await
    .unwrap()
}

fn code(err: ServiceError) -> &'static str {
    err.code()
}

#[tokio::test]
async fn без_публикации_бот_работает_как_раньше() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let bot_id = services.primary_bot_id().unwrap();
    let ops = services.bot_screens();
    let view = ops.view(None).await.unwrap();
    assert_eq!(view.bot_id, bot_id);
    assert!(view.live.is_none());
    assert!(view.draft.schema.screens.is_empty());
    assert_eq!(view.next_number, 1);
    ops.save_draft(
        bot_id,
        &DraftUpdate {
            version: 0,
            schema: help_schema(),
        },
        admin,
    )
    .await
    .unwrap();
    assert!(services.screens_live().is_none());
    assert!(raw(&services, &live_key(bot_id)).await.is_none());
    let view = ops.view(Some(bot_id)).await.unwrap();
    assert!(view.draft.changed);
    assert_eq!(view.next_number, 5);
}

#[tokio::test]
async fn публикация_проверяет_весь_черновик_и_сохраняет_прежнюю_версию() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let bot_id = services.primary_bot_id().unwrap();
    let first = publish_help(&services, admin, bot_id).await;
    assert_eq!(first.live.as_ref().unwrap().rev, 1);
    let ops = services.bot_screens();
    let mut broken = help_schema();
    broken.screens[1].rows.pop();
    let saved = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: first.draft.version,
                schema: broken,
            },
            admin,
        )
        .await
        .unwrap();
    let err = ops
        .publish(
            bot_id,
            &PublishRequest {
                version: saved.draft.version,
                rev: 1,
            },
            admin,
        )
        .await
        .unwrap_err();
    assert_eq!(code(err), INVALID);
    let live = services.screens_live().unwrap();
    assert_eq!(live.rev, 1);
    assert_eq!(live.schema.screens[1].rows.len(), 2);
}

#[tokio::test]
async fn публикация_и_черновик_защищены_от_чужих_правок() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let bot_id = services.primary_bot_id().unwrap();
    let ops = services.bot_screens();
    let saved = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: 0,
                schema: help_schema(),
            },
            admin,
        )
        .await
        .unwrap();
    let stale = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: 0,
                schema: help_schema(),
            },
            admin,
        )
        .await
        .unwrap_err();
    assert_eq!(code(stale), CONFLICT);
    let wrong_rev = ops
        .publish(
            bot_id,
            &PublishRequest {
                version: saved.draft.version,
                rev: 7,
            },
            admin,
        )
        .await
        .unwrap_err();
    assert_eq!(code(wrong_rev), CONFLICT);
    assert!(services.screens_live().is_none());
}

#[tokio::test]
async fn откат_возвращает_прошлую_версию_и_не_трогает_черновик() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let bot_id = services.primary_bot_id().unwrap();
    let first = publish_help(&services, admin, bot_id).await;
    let ops = services.bot_screens();
    let mut second = help_schema();
    second.screens[0].text = "Новая версия".into();
    let saved = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: first.draft.version,
                schema: second.clone(),
            },
            admin,
        )
        .await
        .unwrap();
    let published = ops
        .publish(
            bot_id,
            &PublishRequest {
                version: saved.draft.version,
                rev: 1,
            },
            admin,
        )
        .await
        .unwrap();
    assert_eq!(published.live.as_ref().unwrap().rev, 2);
    assert_eq!(published.history.len(), 1);
    let mut third = second.clone();
    third.screens[0].text = "Черновик после публикации".into();
    let drafted = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: published.draft.version,
                schema: third.clone(),
            },
            admin,
        )
        .await
        .unwrap();
    let rolled = ops
        .rollback(bot_id, &RollbackRequest { rev: 2 }, admin)
        .await
        .unwrap();
    assert_eq!(rolled.live.as_ref().unwrap().rev, 1);
    assert!(rolled.history.is_empty());
    assert_eq!(rolled.draft.version, drafted.draft.version);
    assert_eq!(
        rolled.draft.schema.screens[0].text,
        "Черновик после публикации"
    );
    assert_eq!(services.screens_live().unwrap().rev, 1);
    assert_eq!(
        services.screens_live().unwrap().schema.screens[0].text,
        "Пишите нам\nНомер: {telegram_id}"
    );
    let again = ops
        .publish(
            bot_id,
            &PublishRequest {
                version: rolled.draft.version,
                rev: 1,
            },
            admin,
        )
        .await
        .unwrap();
    assert_eq!(again.live.as_ref().unwrap().rev, 3);
    let none_left = ops
        .rollback(bot_id, &RollbackRequest { rev: 3 }, admin)
        .await
        .unwrap();
    assert_eq!(none_left.live.as_ref().unwrap().rev, 1);
    let err = ops
        .rollback(bot_id, &RollbackRequest { rev: 1 }, admin)
        .await
        .unwrap_err();
    assert_eq!(code(err), INVALID);
    let mut conn = services.store().conn().await.unwrap();
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE 'settings.bot_screens%' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert!(actions.contains(&"settings.bot_screens_published".to_string()));
    assert!(actions.contains(&"settings.bot_screens_rolled_back".to_string()));
    assert!(actions.contains(&"settings.bot_screens_draft".to_string()));
}

#[tokio::test]
async fn выключатели_бота_и_аварийный() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let bot_id = services.primary_bot_id().unwrap();
    publish_help(&services, admin, bot_id).await;
    let ops = services.bot_screens();
    assert!(services.screens_live().is_some());
    ops.set_enabled(bot_id, false, admin).await.unwrap();
    assert!(services.screens_live().is_none());
    ops.set_enabled(bot_id, true, admin).await.unwrap();
    assert!(services.screens_live().is_some());
    let view = ops.set_off(Some(bot_id), true, admin).await.unwrap();
    assert!(view.off);
    assert!(services.screens_live().is_none());
    ops.set_off(Some(bot_id), false, admin).await.unwrap();
    assert!(services.screens_live().is_some());
}

#[tokio::test]
async fn экраны_у_каждого_бота_свои() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let extra = services
        .multi_bots()
        .add("Резерв", EXTRA, admin)
        .await
        .unwrap();
    let view = services.bot_screens().view(None).await.unwrap();
    assert_eq!(view.bots.len(), 2);
    assert!(view.bots[0].primary);
    publish_help(&services, admin, extra.bot_id).await;
    assert!(services.screens_live().is_none());
    let bots = services.extra_bots();
    let scoped = services.scoped_to(&bots[0]);
    let live = scoped.screens_live().unwrap();
    assert_eq!(live.bot_id, extra.bot_id);
    assert_eq!(live.help.len(), 2);
    let unknown = services.bot_screens().view(Some(99)).await.unwrap_err();
    assert!(matches!(unknown, ServiceError::NotFound(_)));
}

#[tokio::test]
async fn удалённый_номер_экрана_не_занимается_заново() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let bot_id = services.primary_bot_id().unwrap();
    let first = publish_help(&services, admin, bot_id).await;
    let ops = services.bot_screens();
    let mut without = help_schema();
    without.screens.pop();
    without.screens[0].rows.remove(0);
    let saved = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: first.draft.version,
                schema: without.clone(),
            },
            admin,
        )
        .await
        .unwrap();
    let mut reused = without.clone();
    reused.screens.push(ScreenDef {
        id: "s3".into(),
        name: "Новый".into(),
        text: "Текст".into(),
        rows: vec![vec![button("b9", "Меню", Action::Menu)]],
        ..ScreenDef::default()
    });
    let ok = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: saved.draft.version,
                schema: reused.clone(),
            },
            admin,
        )
        .await;
    assert!(
        ok.is_err(),
        "номер s3 не больше занятых — его нельзя выдать"
    );
    reused.screens[1].id = format!("s{}", saved.next_number);
    let fine = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: saved.draft.version,
                schema: reused,
            },
            admin,
        )
        .await
        .unwrap();
    assert!(fine.next_number > saved.next_number);
    let mut back = without;
    back.screens.push(help_schema().screens[1].clone());
    assert!(
        ops.save_draft(
            bot_id,
            &DraftUpdate {
                version: fine.draft.version,
                schema: back,
            },
            admin,
        )
        .await
        .is_ok(),
        "опубликованный раньше экран возвращается под своим номером"
    );
}

#[tokio::test]
async fn ссылки_на_документы_закрепляются_при_публикации() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let before = raw(&services, DOCUMENTS_KEY).await.unwrap();
    assert!(before[0].get("id").is_none());
    let bot_id = services.primary_bot_id().unwrap();
    publish_help(&services, admin, bot_id).await;
    let after = raw(&services, DOCUMENTS_KEY).await.unwrap();
    assert_eq!(after[0]["id"], "d1");
    assert_eq!(after[1]["id"], "d2");
    assert_eq!(after[0]["title"], "Оферта");
}

#[tokio::test]
async fn запись_другого_формата_не_ломает_бота() {
    let Some((_db, services, _admin)) = setup().await else {
        return;
    };
    let bot_id = services.primary_bot_id().unwrap();
    put(
        &services,
        &live_key(bot_id),
        json!({"format": 99, "rev": 5, "rev_max": 5, "enabled": true, "schema": {"screens": []}, "at": "2031-01-01T00:00:00Z"}),
    )
    .await;
    assert!(services.screens_live().is_none());
    put(&services, &live_key(bot_id), json!("мусор")).await;
    assert!(services.screens_live().is_none());
    let stored = json!({
        "format": 1,
        "rev": 4,
        "rev_max": 6,
        "enabled": true,
        "at": "2031-01-01T00:00:00Z",
        "schema": {
            "screens": [{
                "id": "s1",
                "name": "Помощь",
                "text": "Текст",
                "rows": [[{"id": "b1", "text": "Меню", "action": {"kind": "menu"}}]]
            }],
            "entries": {"support": "s1"}
        }
    });
    put(&services, &live_key(bot_id), stored).await;
    let live = services.screens_live().unwrap();
    assert_eq!(live.rev, 4);
    assert_eq!(live.support(), Some("s1"));
}

#[tokio::test]
async fn заполненная_старая_запись_бота_читается_так_же_и_редактор_раскладки_не_стирает_экраны() {
    let Some((_db, services, admin)) = setup().await else {
        return;
    };
    documents(&services).await;
    let mut config = ContentConfig::default();
    config
        .texts
        .insert("menu.greeting".into(), "Привет, {name}!".into());
    config.buttons.insert(
        "menu.btn.support".into(),
        ButtonOverride {
            text: Some("Помощь".into()),
            emoji_id: Some("5368324170671202286".into()),
            style: Some(ButtonStyle::Danger),
            hidden: false,
        },
    );
    config.menu_columns = Some(2);
    config.layouts.insert(
        "menu".into(),
        vec![vec!["menu.btn.support".into(), "link.news".into()]],
    );
    config.links.push(LinkButton {
        open_screen: None,
        key: "link.news".into(),
        screen: LayoutScreen::Menu,
        text: "Новости".into(),
        text_en: "News".into(),
        url: "https://t.me/news_example".into(),
        style: Some(ButtonStyle::Success),
        hidden: false,
        show: Audience::Unsubscribed,
    });
    config
        .show
        .insert("menu.btn.referral".into(), Audience::Subscribed);
    config.menu_mode = MenuMode::Web;
    config
        .en
        .texts
        .insert("menu.greeting".into(), "Hi, {name}!".into());
    let stored = serde_json::to_value(&config).unwrap();
    put(&services, crate::bot_content::CONTENT_KEY, stored.clone()).await;
    let before = services.bot_content();
    let bot_id = services.primary_bot_id().unwrap();
    publish_help(&services, admin, bot_id).await;
    assert_eq!(
        raw(&services, crate::bot_content::CONTENT_KEY)
            .await
            .unwrap(),
        stored
    );
    assert_eq!(*services.bot_content(), *before);
    services
        .bot_layout()
        .update(
            &LayoutUpdate {
                hidden: BTreeMap::from([("menu.btn.promo".to_string(), true)]),
                ..LayoutUpdate::default()
            },
            admin,
        )
        .await
        .unwrap();
    let live = services.screens_live().unwrap();
    assert_eq!(live.schema.screens.len(), 2);
    assert!(raw(&services, &draft_key(bot_id)).await.is_some());
    assert!(raw(&services, &history_key(bot_id)).await.is_some());
}

#[tokio::test]
async fn предпросмотр_объясняет_скрытые_кнопки() {
    let Some((_db, services, _admin)) = setup().await else {
        return;
    };
    let bot_id = services.primary_bot_id().unwrap();
    let mut schema = help_schema();
    let mut only = button("b5", "Только с подпиской", Action::Menu);
    only.show = Show::Subscribed;
    schema.screens[0].rows.push(vec![only]);
    schema.screens[0]
        .rows
        .push(vec![button("b6", "Связаться", Action::SupportContact)]);
    let ops = services.bot_screens();
    let view = ops
        .preview(
            bot_id,
            &PreviewRequest {
                schema: schema.clone(),
                variant: Variant::New,
                locale: Locale::Ru,
            },
        )
        .await
        .unwrap();
    let help = &view.screens[0];
    let why: Vec<(&str, screens::Hide)> = help
        .rendered
        .hidden
        .iter()
        .map(|h| (h.button.as_str(), h.reason))
        .collect();
    assert_eq!(
        why,
        vec![
            ("b5", screens::Hide::NoSubscription),
            ("b6", screens::Hide::NoSupportLink)
        ]
    );
    assert!(help.rendered.text.contains("<code>123456789</code>"));
    assert_eq!(view.screens[1].back, vec!["s1".to_string()]);
    let docs = &view.screens[1].rendered.hidden;
    assert_eq!(docs[0].reason, screens::Hide::DocumentMissing);
    assert!(view.problems.iter().any(|p| p.blocking));
    let one = ops
        .preview(
            bot_id,
            &PreviewRequest {
                schema,
                variant: Variant::One,
                locale: Locale::Ru,
            },
        )
        .await
        .unwrap();
    assert!(
        one.screens[0]
            .rendered
            .rows
            .iter()
            .flatten()
            .any(|b| b.button == "b5")
    );
}

#[tokio::test]
async fn штатные_кнопки_в_предпросмотре_и_списке() {
    let Some((_db, services, _admin)) = setup().await else {
        return;
    };
    let bot_id = services.primary_bot_id().unwrap();
    let ops = services.bot_screens();
    let options = ops.view(None).await.unwrap().environment.standard;
    assert!(options.iter().all(|o| !o.text.is_empty()));
    assert!(options.iter().any(|o| o.key == screens::DEVICES_KEY));
    assert!(options.iter().all(|o| o.key != "menu.btn.modules"));
    let native = |id: &str, key: &str| button(id, "", Action::Standard { button: key.into() });
    let mut schema = help_schema();
    schema.screens[0].rows.push(vec![
        native("b20", "menu.btn.buy"),
        native("b21", "menu.btn.subscription"),
    ]);
    schema.screens[0]
        .rows
        .push(vec![native("b22", "sub.btn.devices")]);
    let mut seen = Vec::new();
    for variant in [Variant::New, Variant::One] {
        let view = ops
            .preview(
                bot_id,
                &PreviewRequest {
                    schema: schema.clone(),
                    variant,
                    locale: Locale::Ru,
                },
            )
            .await
            .unwrap();
        let shown: Vec<String> = view.screens[0]
            .rendered
            .rows
            .iter()
            .flatten()
            .filter(|b| b.button.starts_with("b2") && b.button.len() == 3)
            .map(|b| b.button.clone())
            .collect();
        seen.push(shown);
    }
    assert_eq!(seen, [vec!["b20"], vec!["b21", "b22"]]);
}
