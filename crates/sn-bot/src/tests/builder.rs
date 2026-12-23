use super::reference::{
    Bench, Tape, bench, extra_ctx, person, play, press, public_site, put_setting, support,
    with_subscriptions,
};
use super::*;
use serde_json::{Value, json};
use sn_domain::bot_screens::{Action, ButtonDef, Entries, Schema, ScreenDef, Show};
use sn_domain::channel::ChannelMode;
use sn_domain::settings::SupportMode;
use sn_domain::subscription::SubscriptionStatus;
use sn_services::bot_content::{CONSENT_KEY, DOCUMENTS_KEY};
use sn_services::bot_screens::{DraftUpdate, PublishRequest};
use sn_services::channel::ChannelUpdate;
use sn_services::settings::BotUpdate;

const PRIMARY_ID: i64 = 123_456;

fn check(name: &str, actual: &str) {
    let path = format!(
        "{}/src/tests/builder/{name}.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var("SN_BOT_REFERENCE").is_ok_and(|v| v == "write") {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("нет снимка {path}: запустите с SN_BOT_REFERENCE=write"));
    assert!(
        expected == actual,
        "ответы бота разошлись со снимком {name}\n--- ожидалось ---\n{expected}\n--- получилось ---\n{actual}"
    );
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

fn help() -> Schema {
    let mut write = button("b1", "Связаться с поддержкой", Action::SupportContact);
    write.emoji_id = Some("5368324170671202286".into());
    let mut subscribed = button("b9", "Только для подписчиков", Action::Menu);
    subscribed.show = Show::Active;
    Schema {
        screens: vec![
            ScreenDef {
                id: "s1".into(),
                name: "Помощь".into(),
                text: "Помощь по сервису\n\nНомер: {telegram_id}\nНик: @{telegram_username}\nДействующих подписок: {active_subscriptions_count}\nВсего в боте: {visible_subscriptions_count}".into(),
                text_en: "Service help\n\nNumber: {telegram_id}\nName: @{telegram_username}".into(),
                image: None,
                rows: vec![
                    vec![write],
                    vec![button("b2", "Новое обращение", Action::SupportTicket)],
                    vec![button(
                        "b3",
                        "Правила и документы",
                        Action::Screen { screen: "s2".into() },
                    )],
                    vec![subscribed],
                    vec![button("b4", "В главное меню", Action::Menu)],
                ],
            },
            ScreenDef {
                id: "s2".into(),
                name: "Документы".into(),
                text: "Правила и документы".into(),
                text_en: String::new(),
                image: None,
                rows: vec![
                    vec![button(
                        "b5",
                        "",
                        Action::Document {
                            document: "d1".into(),
                        },
                    )],
                    vec![button(
                        "b6",
                        "Правила сервиса",
                        Action::Url {
                            url: "https://example.com/rules".into(),
                        },
                    )],
                    vec![
                        button("b7", "Назад", Action::Back),
                        button("b8", "В главное меню", Action::Menu),
                    ],
                ],
            },
            ScreenDef {
                id: "s3".into(),
                name: "Отдельный".into(),
                text: "Экран вне помощи".into(),
                text_en: String::new(),
                image: None,
                rows: vec![vec![button("b10", "В главное меню", Action::Menu)]],
            },
        ],
        entries: Entries {
            support: Some("s1".into()),
        },
    }
}

async fn documents(bench: &Bench) {
    put_setting(
        &bench.services,
        DOCUMENTS_KEY,
        json!([
            {"title": "Публичная оферта", "title_en": "Terms of service", "url": "https://example.com/offer"},
            {"title": "Политика", "url": "https://example.com/policy"}
        ]),
    )
    .await;
    put_setting(&bench.services, CONSENT_KEY, json!(false)).await;
}

async fn publish(bench: &Bench, bot_id: i64, schema: Schema) -> u64 {
    let ops = bench.services.bot_screens();
    let view = ops.view(Some(bot_id)).await.unwrap();
    let saved = ops
        .save_draft(
            bot_id,
            &DraftUpdate {
                version: view.draft.version,
                schema,
            },
            bench.admin,
        )
        .await
        .unwrap();
    let live = ops
        .publish(
            bot_id,
            &PublishRequest {
                version: saved.draft.version,
                rev: saved.live.as_ref().map_or(0, |l| l.rev),
            },
            bench.admin,
        )
        .await
        .unwrap();
    live.live.unwrap().rev
}

async fn prepared() -> Option<Bench> {
    let bench = bench().await?;
    public_site(&bench.services).await;
    documents(&bench).await;
    support(
        &bench.services,
        bench.admin,
        SupportMode::Both,
        Some("https://t.me/help_desk_example"),
    )
    .await;
    Some(bench)
}

#[tokio::test]
async fn конструктор_помощь_документы_и_возврат() {
    let Some(bench) = prepared().await else {
        return;
    };
    assert_eq!(publish(&bench, PRIMARY_ID, help()).await, 1);
    let mut tape = Tape::new();
    tape.skip(&bench.server).await;
    let user = person(3201, "ru", Some("builder_user"));
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &user,
        &[
            "/start",
            "cb scr:sup",
            "cb scr:1:s2:s1",
            "cb scr:1:s1",
            "/support",
            "cb sup",
            "cb scr:1:s2:s1",
            "Не открывается сайт",
            "cb scr:0:s1",
            "cb scr:1:s404",
            "cb scr",
            "cb scr:1:s3",
            "/paysupport",
            "/start support",
            "/menu",
        ],
        1,
    )
    .await;
    let quiet = person(3202, "ru", None);
    play(&bench, &bench.ctx, &mut tape, &quiet, &["/start"], 40).await;
    with_subscriptions(
        &bench,
        3202,
        &[SubscriptionStatus::Active, SubscriptionStatus::Expired],
    )
    .await;
    play(&bench, &bench.ctx, &mut tape, &quiet, &["/support"], 41).await;
    super::reference::english(&bench.services, bench.admin).await;
    let english = person(3203, "en", Some("english_user"));
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &english,
        &["/start", "/support", "cb scr:1:s2:s1"],
        50,
    )
    .await;
    check("help_flow", tape.text());
}

#[tokio::test]
async fn конструктор_выключенный_возвращает_штатный_путь() {
    let Some(bench) = prepared().await else {
        return;
    };
    publish(&bench, PRIMARY_ID, help()).await;
    let user = person(3211, "ru", Some("builder_user"));
    let mut tape = Tape::new();
    play(&bench, &bench.ctx, &mut tape, &user, &["/start"], 1).await;
    bench
        .services
        .bot_screens()
        .set_enabled(PRIMARY_ID, false, bench.admin)
        .await
        .unwrap();
    tape = Tape::new();
    tape.skip(&bench.server).await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &user,
        &["/start", "/support", "cb scr:sup", "cb m", "cb scr:1:s2:s1"],
        10,
    )
    .await;
    check("switched_off", tape.text());
}

#[tokio::test]
async fn конструктор_только_у_своего_бота_и_команды() {
    let Some(bench) = prepared().await else {
        return;
    };
    let extra = extra_ctx(&bench).await;
    let extra_id = extra.services.current_bot_id().unwrap();
    publish(&bench, extra_id, help()).await;
    let mut tape = Tape::new();
    tape.skip(&bench.server).await;
    let api = TelegramApi::new(&bench.server.uri(), TOKEN, None);
    let extra_api = TelegramApi::new(
        &bench.server.uri(),
        "777001:EXTRA-secret-token-abcdefgh",
        None,
    );
    let mut applied = None;
    let mut refused = None;
    crate::sync_commands(&api, &bench.services, &mut applied, &mut refused).await;
    tape.commands(&bench.server, "основной без экранов").await;
    let mut extra_applied = None;
    let mut extra_refused = None;
    crate::sync_commands(
        &extra_api,
        &extra.services,
        &mut extra_applied,
        &mut extra_refused,
    )
    .await;
    tape.commands(&bench.server, "дополнительный с «Помощью»")
        .await;
    crate::sync_commands(
        &extra_api,
        &extra.services,
        &mut extra_applied,
        &mut extra_refused,
    )
    .await;
    tape.commands(&bench.server, "дополнительный, повтор без изменений")
        .await;
    bench
        .services
        .bot_screens()
        .set_off(Some(extra_id), true, bench.admin)
        .await
        .unwrap();
    crate::sync_commands(
        &extra_api,
        &extra.services,
        &mut extra_applied,
        &mut extra_refused,
    )
    .await;
    tape.commands(&bench.server, "дополнительный после аварийного выключателя")
        .await;
    bench
        .services
        .bot_screens()
        .set_off(Some(extra_id), false, bench.admin)
        .await
        .unwrap();
    let user = person(3221, "ru", Some("builder_user"));
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &user,
        &["/start", "/support"],
        1,
    )
    .await;
    play(
        &bench,
        &extra,
        &mut tape,
        &user,
        &["/start", "/support"],
        10,
    )
    .await;
    check("own_bot_only", tape.text());
}

async fn channel_mocks(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path_regex(r"/getChat$"))
        .respond_with(ok(json!({
            "id": -1_001_234_567_890i64, "type": "channel", "title": "Новости сервиса", "username": "service_news"
        })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/getChatMember$"))
        .respond_with(|request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let user = body["user_id"].as_i64().unwrap_or_default();
            let status = if user == PRIMARY_ID {
                "administrator"
            } else {
                "left"
            };
            ok(json!({ "status": status, "user": { "id": user, "is_bot": user == PRIMARY_ID, "first_name": "Алексей" } }))
        })
        .mount(server)
        .await;
}

#[tokio::test]
async fn помощь_из_конструктора_открывается_без_подписки_на_канал() {
    let Some(bench) = prepared().await else {
        return;
    };
    channel_mocks(&bench.server).await;
    publish(&bench, PRIMARY_ID, help()).await;
    let user = person(3231, "ru", Some("builder_user"));
    handle_update(&bench.ctx, super::reference::say(1, &user, "/start")).await;
    bench
        .services
        .settings_ops()
        .update_bot(
            &BotUpdate {
                channel: Some(ChannelUpdate {
                    mode: ChannelMode::Require,
                    chat: Some("@service_news".into()),
                    link: None,
                    remind_days: Some(7),
                    bonus_minor: None,
                }),
                ..BotUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let mut tape = Tape::new();
    tape.skip(&bench.server).await;
    play(
        &bench,
        &bench.ctx,
        &mut tape,
        &user,
        &[
            "cb subs",
            "cb scr:sup",
            "cb scr:1:s2:s1",
            "/support",
            "cb scr:1:s3",
        ],
        10,
    )
    .await;
    check("channel_gate", tape.text());
}

#[tokio::test]
async fn нажатие_в_старом_сообщении_не_сбрасывает_чужой_ввод() {
    let Some(bench) = prepared().await else {
        return;
    };
    publish(&bench, PRIMARY_ID, help()).await;
    let user = person(3241, "ru", Some("builder_user"));
    handle_update(&bench.ctx, super::reference::say(1, &user, "/start")).await;
    handle_update(&bench.ctx, press(2, &user, "x:promo")).await;
    let before = crate::session::Session::load(&bench.services, 3241)
        .await
        .unwrap();
    assert!(before.awaiting.is_some());
    handle_update(&bench.ctx, press(3, &user, "scr:1:s2:s1")).await;
    let after = crate::session::Session::load(&bench.services, 3241)
        .await
        .unwrap();
    assert_eq!(before.awaiting, after.awaiting);
    handle_update(&bench.ctx, press(4, &user, "m")).await;
    let reset = crate::session::Session::load(&bench.services, 3241)
        .await
        .unwrap();
    assert_eq!(reset.awaiting, None);
}

fn literal_heads(source: &str) -> std::collections::BTreeSet<String> {
    let start = source
        .find("pub(crate) async fn callback(")
        .expect("нет разбора нажатий в handler.rs");
    let body = &source[start..];
    let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
    let mut heads = std::collections::BTreeSet::new();
    for line in body.lines() {
        let line = line.trim_start();
        if !line.starts_with('"') {
            continue;
        }
        let arm = line.split("=>").next().unwrap_or_default();
        for part in arm.split('|') {
            if let Some(rest) = part.trim().strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                heads.insert(rest[..end].to_string());
            }
        }
    }
    heads
}

#[test]
fn префикс_конструктора_не_занят_другими_кнопками() {
    use sn_domain::bot_screens::{PREFIX, Press, SUPPORT_PRESS, parse};
    let mut heads = literal_heads(include_str!("../handler.rs"));
    assert!(heads.len() > 40, "разбор нашёл мало кнопок: {heads:?}");
    for head in [
        crate::extras::DAYS_PICK,
        crate::extras::DAYS_PICK_CHECKOUT,
        crate::contests::OPEN,
        crate::contests::JOIN,
        crate::contests::CONFIRM,
        crate::gifts::PROMO_CONFIRM,
        crate::email::CALLBACK,
        sn_services::ext_modules::bot::CALLBACK_PREFIX,
        "m",
        "terms",
        "chan",
        "tl",
        "n",
        "x",
    ] {
        heads.insert(head.to_string());
    }
    assert!(!heads.contains(PREFIX), "префикс {PREFIX} уже занят");
    for head in &heads {
        assert_eq!(parse(head), None, "{head}");
        assert_eq!(parse(&format!("{head}:1")), None, "{head}");
        assert!(!head.starts_with("scr:"), "{head}");
    }
    for ours in [SUPPORT_PRESS, "scr:1:s1", "scr:12:s3:s1.s2"] {
        assert!(!ours.starts_with(sn_modules::catalog::broadcast::CALLBACK_PREFIX));
        assert!(crate::link::decision(ours).is_none());
        assert_ne!(ours, crate::channel::CHECK);
        assert_ne!(ours, crate::channel::BONUS);
        assert!(matches!(
            parse(ours),
            Some(Press::Support | Press::Open { .. })
        ));
    }
}

#[tokio::test]
async fn свой_экран_из_меню_и_рассылки_учитывает_публикацию_и_бота() {
    use sn_modules::catalog::broadcast::{self, Draft};
    use sn_services::bot_layout::LayoutUpdate;
    let Some(bench) = prepared().await else {
        return;
    };
    let services = &bench.services;
    let modules = services.module_context();
    let target = format!("scr:go:{PRIMARY_ID}:s3");
    let update: LayoutUpdate = serde_json::from_value(json!({
        "links": [{"key":"link.event", "screen":"menu", "text":"🎁 Розыгрыш", "open_screen":target}]
    }))
    .unwrap();
    let draft: Draft = serde_json::from_value(json!({
        "text":"Новости", "audience":{"kind":"all"},
        "buttons":[{"text":"Правила","section":target}]
    }))
    .unwrap();
    assert!(
        services
            .bot_layout()
            .update(&update, bench.admin)
            .await
            .is_err()
    );
    assert!(
        broadcast::create(&modules, &draft, Some(bench.admin))
            .await
            .is_err()
    );
    let mut schema = help();
    schema.entries.support = None;
    publish(&bench, PRIMARY_ID, schema.clone()).await;
    let user = person(3250, "ru", None);
    handle_update(&bench.ctx, super::reference::say(1, &user, "/start")).await;
    let before = super::layout::keyboard(&bench.server).await;
    assert!(!before.concat().contains(&target));
    services
        .bot_layout()
        .update(&update, bench.admin)
        .await
        .unwrap();
    handle_update(&bench.ctx, super::reference::say(2, &user, "/start")).await;
    assert!(
        super::layout::keyboard(&bench.server)
            .await
            .concat()
            .contains(&target)
    );
    handle_update(&bench.ctx, press(3, &user, &target)).await;
    assert_eq!(
        sent(&bench.server).await.last().unwrap()["text"],
        "Экран вне помощи"
    );
    let options = broadcast::options(&modules).await.unwrap();
    assert!(
        options
            .sections
            .iter()
            .any(|s| s.key.as_str() == target && s.title == "Отдельный")
    );
    let saved = broadcast::create(&modules, &draft, Some(bench.admin))
        .await
        .unwrap();
    let callback = saved.buttons[0].out().callback.unwrap();
    assert_eq!(callback, format!("n:{target}"));
    schema.screens[2].text = "<b>Новые правила</b>".into();
    publish(&bench, PRIMARY_ID, schema).await;
    handle_update(&bench.ctx, press(4, &user, &callback)).await;
    let response = sent(&bench.server).await.pop().unwrap();
    assert_eq!(response["text"], "<b>Новые правила</b>");
    assert!(response.get("message_id").is_none());
    assert_eq!(
        response["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
        "m"
    );
    handle_update(&bench.ctx, press(5, &user, "scr:go:777001:s3")).await;
    let stale = sent(&bench.server).await.pop().unwrap();
    assert_ne!(stale["text"], response["text"]);
    services
        .bot_screens()
        .set_enabled(PRIMARY_ID, false, bench.admin)
        .await
        .unwrap();
    assert!(
        broadcast::start(&modules, saved.id, None, Some(bench.admin))
            .await
            .is_err()
    );
    handle_update(&bench.ctx, press(6, &user, &callback)).await;
    assert_eq!(
        sent(&bench.server).await.last().unwrap()["text"],
        stale["text"]
    );
    handle_update(&bench.ctx, super::reference::say(7, &user, "/start")).await;
    assert_eq!(super::layout::keyboard(&bench.server).await, before);
    bench.db.cleanup().await;
}

fn native(id: &str, text: &str, key: &str) -> ButtonDef {
    button(id, text, Action::Standard { button: key.into() })
}

fn more() -> Schema {
    let screen = |id: &str, name: &str, rows| ScreenDef {
        id: id.into(),
        name: name.into(),
        text: name.into(),
        text_en: String::new(),
        image: None,
        rows,
    };
    let open =
        |id: &str, text: &str, to: &str| button(id, text, Action::Screen { screen: to.into() });
    Schema {
        screens: vec![
            screen(
                "s1",
                "Кабинет",
                vec![
                    vec![
                        native("b1", "Устройства", "sub.btn.devices"),
                        native("b2", "", "menu.btn.balance"),
                    ],
                    vec![
                        native("b3", "Тарифы", "menu.btn.buy"),
                        native("b4", "Тарифы", "menu.btn.extend"),
                    ],
                    vec![open("b5", "Ещё", "s2")],
                    vec![button("b6", "Главное меню", Action::Menu)],
                ],
            ),
            screen(
                "s2",
                "Ещё",
                vec![
                    vec![
                        native("b7", "Сменить язык", "menu.btn.language"),
                        native("b8", "", "menu.btn.promo"),
                    ],
                    vec![native("b9", "", "menu.btn.options")],
                    vec![native("b10", "", "menu.btn.support")],
                    vec![open("b12", "Кабинет", "s1")],
                    vec![button("b11", "Назад", Action::Back)],
                ],
            ),
        ],
        entries: Entries { support: None },
    }
}

async fn tap(bench: &Bench, ctx: &BotCtx, step: i64, user: &Value, data: &str) -> Vec<Vec<String>> {
    handle_update(ctx, press(step, user, data)).await;
    let rows = super::layout::keyboard(&bench.server).await;
    for data in rows.iter().flatten().filter(|d| !d.starts_with("http")) {
        assert!(data.len() <= 64, "{data}");
    }
    rows
}

fn flat(rows: &[Vec<String>]) -> Vec<&str> {
    rows.iter().flatten().map(String::as_str).collect()
}

#[tokio::test]
async fn штатная_кнопка_возвращает_на_свой_экран_а_меню_на_первый() {
    use super::reference::modules;
    use sn_domain::module::ModuleId;
    let Some(bench) = prepared().await else {
        return;
    };
    super::reference::english(&bench.services, bench.admin).await;
    modules(&bench.services, &[ModuleId::Promo, ModuleId::Options], true).await;
    let rev = publish(&bench, PRIMARY_ID, more()).await;
    let ctx = &bench.ctx;
    let user = person(3301, "ru", Some("builder_user"));
    handle_update(ctx, super::reference::say(1, &user, "/start")).await;
    let own = tap(&bench, ctx, 2, &user, &format!("scr:{rev}:s2:s1")).await;
    let language = format!("scr:n:{rev}:language:s1.s2");
    assert_eq!(
        own[0],
        [language.clone(), format!("scr:n:{rev}:promo:s1.s2")]
    );
    let back = format!("scr:{rev}:s2:s1");
    let screen = tap(&bench, ctx, 3, &user, &language).await;
    assert_eq!(screen.last().unwrap(), &[back.clone(), "m".to_string()]);
    assert_eq!(tap(&bench, ctx, 4, &user, &back).await, own);

    let promo = tap(&bench, ctx, 5, &user, &format!("scr:n:{rev}:promo:s1.s2")).await;
    assert_eq!(promo, [[back.clone(), "m".to_string()]]);
    assert!(
        crate::session::Session::load(&bench.services, 3301)
            .await
            .unwrap()
            .awaiting
            .is_some()
    );
    handle_update(ctx, super::reference::say(6, &user, "НЕТТАКОГО")).await;
    let refused = super::layout::keyboard(&bench.server).await;
    assert!(flat(&refused).contains(&"x:promo"), "{refused:?}");
    assert!(flat(&refused).contains(&"m"), "{refused:?}");

    tap(&bench, ctx, 7, &user, &language).await;
    tap(&bench, ctx, 8, &user, "m").await;
    let plain = tap(&bench, ctx, 9, &user, "lang").await;
    assert_eq!(plain.last().unwrap(), &["m".to_string()]);

    let next = publish(&bench, PRIMARY_ID, more()).await;
    assert_ne!(next, rev);
    let old = tap(&bench, ctx, 10, &user, &language).await;
    assert_eq!(old, plain);

    modules(&bench.services, &[ModuleId::Promo], false).await;
    let less = tap(&bench, ctx, 11, &user, &format!("scr:{next}:s2:s1")).await;
    assert_eq!(less[0], [format!("scr:n:{next}:language:s1.s2")]);
    bench
        .services
        .bot_screens()
        .set_enabled(PRIMARY_ID, false, bench.admin)
        .await
        .unwrap();
    assert_eq!(tap(&bench, ctx, 12, &user, &language).await, plain);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn штатная_кнопка_видна_хотя_скрыта_в_главном_меню() {
    use sn_services::bot_layout::LayoutUpdate;
    let Some(bench) = prepared().await else {
        return;
    };
    super::reference::english(&bench.services, bench.admin).await;
    let update: LayoutUpdate =
        serde_json::from_value(json!({ "hidden": { "menu.btn.language": true } })).unwrap();
    bench
        .services
        .bot_layout()
        .update(&update, bench.admin)
        .await
        .unwrap();
    let mut schema = more();
    schema.screens[1].rows[0][0].text = String::new();
    let rev = publish(&bench, PRIMARY_ID, schema).await;
    let user = person(3302, "ru", None);
    handle_update(&bench.ctx, super::reference::say(1, &user, "/start")).await;
    let menu = super::layout::keyboard(&bench.server).await;
    assert!(!flat(&menu).contains(&"lang"));
    let own = tap(&bench, &bench.ctx, 2, &user, &format!("scr:{rev}:s2")).await;
    assert_eq!(own[0][0], format!("scr:n:{rev}:language:s2"));
    let body = sent(&bench.server).await.pop().unwrap();
    let label = body["reply_markup"]["inline_keyboard"][0][0]["text"].as_str();
    assert!(label.is_some_and(|l| l.contains("Язык")), "{label:?}");
    bench.db.cleanup().await;
}

#[tokio::test]
async fn устройства_и_тарифы_на_своём_экране_зависят_от_подписок() {
    let Some(bench) = prepared().await else {
        return;
    };
    let rev = publish(&bench, PRIMARY_ID, more()).await;
    let ctx = &bench.ctx;
    let user = person(3303, "ru", None);
    handle_update(ctx, super::reference::say(1, &user, "/start")).await;
    let home = format!("scr:{rev}:s1");
    let devices = format!("scr:n:{rev}:devices:s1");
    let fresh = tap(&bench, ctx, 2, &user, &home).await;
    assert!(!flat(&fresh).contains(&devices.as_str()));
    assert!(flat(&fresh).contains(&format!("scr:n:{rev}:buy:s1").as_str()));
    let client = super::client_of(&bench.services, 3303).await.unwrap();
    super::layout::subscribe(&bench.db, client.id).await;
    let one = tap(&bench, ctx, 3, &user, &home).await;
    assert!(flat(&one).contains(&devices.as_str()), "{one:?}");
    assert!(flat(&one).contains(&format!("scr:n:{rev}:extend:s1").as_str()));
    assert!(!flat(&one).contains(&format!("scr:n:{rev}:buy:s1").as_str()));
    let list = tap(&bench, ctx, 4, &user, &devices).await;
    assert_eq!(list.last().unwrap(), &[home, "m".to_string()]);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn штатная_кнопка_другого_бота_и_закрытый_канал() {
    let Some(bench) = prepared().await else {
        return;
    };
    super::reference::english(&bench.services, bench.admin).await;
    let extra = extra_ctx(&bench).await;
    let extra_id = extra.services.current_bot_id().unwrap();
    let rev = publish(&bench, extra_id, more()).await;
    let user = person(3304, "ru", None);
    handle_update(&bench.ctx, super::reference::say(1, &user, "/start")).await;
    let data = format!("scr:n:{rev}:language:s2");
    let own = tap(&bench, &extra, 2, &user, &data).await;
    assert_eq!(
        own.last().unwrap(),
        &[format!("scr:{rev}:s2"), "m".to_string()]
    );
    let foreign = tap(&bench, &bench.ctx, 3, &user, &data).await;
    assert_eq!(foreign.last().unwrap(), &["m".to_string()]);
    channel_mocks(&bench.server).await;
    bench
        .services
        .settings_ops()
        .update_bot(
            &BotUpdate {
                channel: Some(ChannelUpdate {
                    mode: ChannelMode::Require,
                    chat: Some("@service_news".into()),
                    link: None,
                    remind_days: Some(7),
                    bonus_minor: None,
                }),
                ..BotUpdate::default()
            },
            bench.admin,
        )
        .await
        .unwrap();
    let gated = tap(&bench, &bench.ctx, 4, &user, &data).await;
    assert!(flat(&gated).contains(&crate::channel::CHECK), "{gated:?}");
    let help = tap(
        &bench,
        &bench.ctx,
        5,
        &user,
        &format!("scr:n:{rev}:support:s2"),
    )
    .await;
    assert!(!flat(&help).contains(&crate::channel::CHECK), "{help:?}");
    bench.db.cleanup().await;
}
