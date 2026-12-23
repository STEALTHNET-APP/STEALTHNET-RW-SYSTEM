use super::*;

fn values(username: Option<&str>) -> Values {
    Values {
        telegram_id: 4242,
        username: username.map(str::to_string),
        active: Some(1),
        visible: Some(3),
        unavailable: "недоступно".into(),
    }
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

fn screen(id: &str, name: &str, text: &str, rows: Vec<Vec<ButtonDef>>) -> ScreenDef {
    ScreenDef {
        id: id.into(),
        name: name.into(),
        text: text.into(),
        text_en: String::new(),
        image: None,
        rows,
    }
}

fn sample() -> Schema {
    Schema {
        screens: vec![
            screen(
                "s1",
                "Помощь",
                "Пишите нам\n\nНомер: {telegram_id}\nНик: @{telegram_username}\nДействующих: {active_subscriptions_count}",
                vec![
                    vec![button("b1", "Написать", Action::SupportContact)],
                    vec![button(
                        "b2",
                        "Документы",
                        Action::Screen {
                            screen: "s2".into(),
                        },
                    )],
                    vec![button("b3", "Главное меню", Action::Menu)],
                ],
            ),
            screen(
                "s2",
                "Документы",
                "Документы",
                vec![
                    vec![button(
                        "b4",
                        "",
                        Action::Document {
                            document: "d1".into(),
                        },
                    )],
                    vec![button(
                        "b5",
                        "Своя ссылка",
                        Action::Url {
                            url: "https://example.com/terms".into(),
                        },
                    )],
                    vec![button("b6", "Назад", Action::Back)],
                ],
            ),
        ],
        entries: Entries {
            support: Some("s1".into()),
        },
    }
}

fn facts() -> Facts {
    Facts {
        standard: None,
        subscribed: Some(true),
        active: Some(true),
        trial: Some(false),
        modules: BTreeSet::new(),
        support_link: Some("https://t.me/help_example".into()),
        tickets: true,
        documents: BTreeMap::from([(
            "d1".to_string(),
            Doc {
                title: "Оферта".into(),
                url: Some("https://example.com/offer".into()),
            },
        )]),
        documents_listed: true,
    }
}

fn context() -> Context {
    Context {
        documents: facts().documents,
        images: BTreeSet::new(),
        english: false,
        support_link: true,
        tickets: true,
        modules: BTreeSet::new(),
        taken_commands: Vec::new(),
        standard_off: BTreeMap::new(),
    }
}

#[test]
fn переменные_помощи_подставляются() {
    let text = "ID: {telegram_id}\nНик: @{telegram_username}\nАктивных: {active_subscriptions_count}\nВсего: {visible_subscriptions_count}";
    assert_eq!(
        fill(text, &values(Some("nick"))),
        "ID: <code>4242</code>\nНик: @nick\nАктивных: 1\nВсего: 3"
    );
}

#[test]
fn без_ника_строка_пропадает_без_пустого_промежутка() {
    let text = "Первая\nНик: @{telegram_username}\nПоследняя";
    assert_eq!(fill(text, &values(None)), "Первая\nПоследняя");
    assert_eq!(fill(text, &values(Some("  "))), "Первая\nПоследняя");
    assert_eq!(fill("Ник: @{telegram_username}", &values(None)), "");
}

#[test]
fn ник_с_одной_собакой_и_экранированием() {
    assert_eq!(
        fill("@{telegram_username}", &values(Some("@nick"))),
        "@nick"
    );
    assert_eq!(fill("{telegram_username}", &values(Some("a<b"))), "a&lt;b");
}

#[test]
fn без_данных_о_подписках_пишется_недоступно_а_не_ноль() {
    let mut v = values(Some("nick"));
    v.active = None;
    v.visible = None;
    assert_eq!(
        fill(
            "{active_subscriptions_count}/{visible_subscriptions_count}",
            &v
        ),
        "недоступно/недоступно"
    );
}

#[test]
fn чужие_фигурные_скобки_не_трогаются() {
    assert_eq!(
        fill("{name} и {не переменная} {", &values(Some("n"))),
        "{name} и {не переменная} {"
    );
}

#[test]
fn callback_разбирается_и_собирается() {
    assert_eq!(parse("m"), None);
    assert_eq!(parse("scrx"), None);
    assert_eq!(parse("sup"), None);
    assert_eq!(parse(SUPPORT_PRESS), Some(Press::Support));
    assert_eq!(parse("scr"), Some(Press::Broken));
    assert_eq!(parse("scr:"), Some(Press::Broken));
    assert_eq!(parse("scr:x:s1"), Some(Press::Broken));
    assert_eq!(parse("scr:1:s01"), Some(Press::Broken));
    assert_eq!(parse("scr:1:s1:b2"), Some(Press::Broken));
    assert_eq!(parse("scr:1:s1:s2:s3"), Some(Press::Broken));
    let data = open_data(7, "s3", &["s1".to_string(), "s2".to_string()]);
    assert_eq!(data, "scr:7:s3:s1.s2");
    assert_eq!(
        parse(&data),
        Some(Press::Open {
            rev: 7,
            screen: "s3".into(),
            back: vec!["s1".into(), "s2".into()],
        })
    );
    assert_eq!(
        parse("scr:12:s9"),
        Some(Press::Open {
            rev: 12,
            screen: "s9".into(),
            back: Vec::new(),
        })
    );
}

#[test]
fn история_возврата_ограничена_и_влезает_в_64_байта() {
    let back: Vec<String> = (1..=9).map(|n| format!("s99999{n}")).collect();
    let data = open_data(u64::MAX, "s999999", &back);
    assert!(data.len() <= CALLBACK_MAX, "{data}");
    match parse(&data) {
        Some(Press::Open { back: kept, .. }) => {
            assert!(kept.len() <= DEPTH_MAX);
            assert_eq!(kept.last().map(String::as_str), Some("s999999"));
        }
        other => panic!("не разобрано: {other:?}"),
    }
}

#[test]
fn экран_рисуется_с_переходами_и_возвратом() {
    let schema = sample();
    let help = schema.screen("s1").unwrap();
    let shown = render(&schema, 3, help, &[], Locale::Ru, &facts(), &values(None));
    assert_eq!(
        shown.text,
        "Пишите нам\n\nНомер: <code>4242</code>\nДействующих: 1"
    );
    let targets: Vec<Target> = shown.rows.iter().map(|row| row[0].target.clone()).collect();
    assert_eq!(
        targets,
        vec![
            Target::Url("https://t.me/help_example".into()),
            Target::Callback("scr:3:s2:s1".into()),
            Target::Callback("m".into()),
        ]
    );
    let docs = schema.screen("s2").unwrap();
    let shown = render(
        &schema,
        3,
        docs,
        &["s1".to_string()],
        Locale::Ru,
        &facts(),
        &values(None),
    );
    assert_eq!(shown.rows[0][0].text, "Оферта");
    assert_eq!(
        shown.rows[0][0].target,
        Target::Url("https://example.com/offer".into())
    );
    assert_eq!(shown.rows[2][0].target, Target::Callback("scr:3:s1".into()));
    let alone = render(&schema, 3, docs, &[], Locale::Ru, &facts(), &values(None));
    assert_eq!(alone.rows[2][0].target, Target::Callback("m".into()));
}

#[test]
fn скрытые_кнопки_объясняются_и_пустые_ряды_убираются() {
    let mut schema = sample();
    let mut subscribed = button("b7", "Только с подпиской", Action::Menu);
    subscribed.show = Show::Subscribed;
    let mut trial = button("b8", "Пробный", Action::Menu);
    trial.show = Show::Trial;
    let mut module = button("b9", "Модуль", Action::Menu);
    module.show = Show::Module {
        module: ModuleId::Gifts,
    };
    schema.screens[0].rows.push(vec![subscribed, trial, module]);
    schema.screens[0]
        .rows
        .push(vec![button("b10", "Обращение", Action::SupportTicket)]);
    let mut f = facts();
    f.subscribed = Some(false);
    f.support_link = None;
    f.tickets = false;
    let shown = render(
        &schema,
        1,
        &schema.screens[0],
        &[],
        Locale::Ru,
        &f,
        &values(Some("n")),
    );
    assert_eq!(shown.rows.len(), 2);
    let reasons: Vec<(String, Hide)> = shown
        .hidden
        .iter()
        .map(|h| (h.button.clone(), h.reason))
        .collect();
    assert_eq!(
        reasons,
        vec![
            ("b1".to_string(), Hide::NoSupportLink),
            ("b7".to_string(), Hide::NoSubscription),
            ("b8".to_string(), Hide::NoTrial),
            ("b9".to_string(), Hide::ModuleOff),
            ("b10".to_string(), Hide::NoTickets),
        ]
    );
    f.subscribed = None;
    let unknown = render(
        &schema,
        1,
        &schema.screens[0],
        &[],
        Locale::Ru,
        &f,
        &values(Some("n")),
    );
    assert!(
        unknown
            .hidden
            .iter()
            .any(|h| h.button == "b7" && h.reason == Hide::Unknown)
    );
}

#[test]
fn английский_текст_и_подписи_берутся_если_заполнены() {
    let mut schema = sample();
    schema.screens[1].text_en = "Documents".into();
    schema.screens[1].rows[2][0].text_en = "Back".into();
    let mut f = facts();
    f.documents.get_mut("d1").unwrap().title = "Offer".into();
    let shown = render(
        &schema,
        1,
        &schema.screens[1],
        &[],
        Locale::En,
        &f,
        &values(None),
    );
    assert_eq!(shown.text, "Documents");
    assert_eq!(shown.rows[0][0].text, "Offer");
    assert_eq!(shown.rows[1][0].text, "Своя ссылка");
    assert_eq!(shown.rows[2][0].text, "Back");
    let help = render(
        &schema,
        1,
        &schema.screens[0],
        &[],
        Locale::En,
        &f,
        &values(None),
    );
    assert!(help.text.starts_with("Пишите нам"));
}

#[test]
fn достижимость_считается_от_помощи() {
    let mut schema = sample();
    schema.screens.push(screen(
        "s3",
        "Отдельный",
        "Текст",
        vec![vec![button("b11", "Меню", Action::Menu)]],
    ));
    assert_eq!(
        schema.help(),
        BTreeSet::from(["s1".to_string(), "s2".to_string()])
    );
    assert_eq!(schema.top_number(), 11);
    schema.entries.support = None;
    assert!(schema.help().is_empty());
}

#[test]
fn проверка_пропускает_правильную_схему() {
    let (cleaned, problems) = prepare(&sample(), &context());
    assert!(!blocked(&problems), "{problems:#?}");
    assert_eq!(cleaned.screens.len(), 2);
}

#[test]
fn проверка_находит_тупик_и_пропавшие_цели() {
    let mut schema = sample();
    schema.screens[1].rows.pop();
    schema.screens[0].rows[1][0].action = Action::Screen {
        screen: "s404".into(),
    };
    schema.screens[0].rows.push(vec![button(
        "b12",
        "",
        Action::Document {
            document: "d9".into(),
        },
    )]);
    let (_, problems) = prepare(&schema, &context());
    let messages: Vec<(Option<String>, String)> = problems
        .iter()
        .filter(|p| p.blocking)
        .map(|p| (p.screen.clone(), p.message.clone()))
        .collect();
    assert!(
        messages
            .iter()
            .any(|(s, m)| s.as_deref() == Some("s2") && m.starts_with("Тупик")),
        "{messages:#?}"
    );
    assert!(
        messages
            .iter()
            .any(|(_, m)| m == "Кнопка ведёт на экран, которого нет")
    );
    assert!(messages.iter().any(|(_, m)| m.starts_with("Документа нет")));
}

#[test]
fn проверка_текста_и_ссылок() {
    let mut schema = sample();
    schema.screens[0].text = "Привет, {name}".into();
    let (_, problems) = prepare(&schema, &context());
    assert!(problems.iter().any(|p| p.message.contains("{name}")));
    schema.screens[0].text = "<a href=\"https://t.me/x\">{telegram_id}</a>".into();
    let (_, problems) = prepare(&schema, &context());
    assert!(!blocked(&problems), "{problems:#?}");
    schema.screens[0].text = "<b>Ник: {telegram_username}\nдальше</b>".into();
    let (_, problems) = prepare(&schema, &context());
    assert!(
        problems
            .iter()
            .any(|p| p.blocking && p.message.contains("разрывает оформление"))
    );
    schema.screens[0].text = "Текст".into();
    schema.screens[1].rows[1][0].action = Action::Url {
        url: "@help_example".into(),
    };
    let (cleaned, problems) = prepare(&schema, &context());
    assert!(!blocked(&problems), "{problems:#?}");
    assert_eq!(
        cleaned.screens[1].rows[1][0].action,
        Action::Url {
            url: "https://t.me/help_example".into()
        }
    );
    schema.screens[1].rows[1][0].action = Action::Url {
        url: "javascript:alert(1)".into(),
    };
    let (_, problems) = prepare(&schema, &context());
    assert!(
        problems
            .iter()
            .any(|p| p.blocking && p.message.starts_with("Ссылка"))
    );
}

#[test]
fn переменная_внутри_тега_запрещена() {
    let mut schema = sample();
    schema.screens[0].text = "<a href=\"https://t.me/{telegram_username}\">ник</a>".into();
    let (_, problems) = prepare(&schema, &context());
    assert!(
        problems
            .iter()
            .any(|p| p.blocking && p.message.contains("внутрь тега"))
    );
}

#[test]
fn привязка_к_удалённому_экрану_и_занятая_команда() {
    let mut schema = sample();
    schema.entries.support = Some("s7".into());
    let (_, problems) = prepare(&schema, &context());
    assert!(
        problems
            .iter()
            .any(|p| p.blocking && p.message.contains("«Поддержка» удалён"))
    );
    let mut ctx = context();
    ctx.taken_commands = vec!["support".into()];
    let (_, problems) = prepare(&sample(), &ctx);
    assert!(
        problems
            .iter()
            .any(|p| p.blocking && p.message.contains("/support"))
    );
}

#[test]
fn черновик_проверяется_только_на_устройство() {
    let mut schema = sample();
    schema.screens[0].text = String::new();
    assert!(check_draft(&schema).is_ok());
    schema.screens[1].id = "s1".into();
    assert!(check_draft(&schema).is_err());
    let mut schema = sample();
    schema.screens[0].rows[0][0].id = "b4".into();
    assert!(check_draft(&schema).is_err());
}

#[test]
fn сохранённая_схема_первой_версии_читается() {
    let stored = serde_json::json!({
        "screens": [{
            "id": "s1",
            "name": "Помощь",
            "text": "Текст {telegram_id}",
            "text_en": "Text {telegram_id}",
            "image": "support",
            "rows": [
                [{"id": "b1", "text": "Связаться", "emoji_id": "5368324170671202286", "style": "primary", "action": {"kind": "support_contact"}}],
                [{"id": "b2", "text": "Обращение", "show": {"when": "subscribed"}, "action": {"kind": "support_ticket"}}],
                [{"id": "b3", "text": "Документ", "show": {"when": "module", "module": "gifts"}, "action": {"kind": "document", "document": "d2"}}],
                [{"id": "b4", "text": "Сайт", "action": {"kind": "url", "url": "https://example.com"}}],
                [{"id": "b5", "text": "Ещё", "action": {"kind": "screen", "screen": "s1"}}],
                [{"id": "b6", "text": "Все документы", "action": {"kind": "documents"}}],
                [{"id": "b7", "text": "Назад", "action": {"kind": "back"}}, {"id": "b8", "text": "Меню", "action": {"kind": "menu"}}]
            ]
        }],
        "entries": {"support": "s1"},
        "future_field": true
    });
    let schema: Schema = serde_json::from_value(stored).unwrap();
    assert_eq!(schema.screens[0].image, Some(ImageSlot::Support));
    assert_eq!(schema.screens[0].rows.len(), 7);
    assert_eq!(schema.screens[0].rows[1][0].show, Show::Subscribed);
    assert_eq!(
        schema.screens[0].rows[2][0].show,
        Show::Module {
            module: ModuleId::Gifts
        }
    );
    assert_eq!(schema.entries.support.as_deref(), Some("s1"));
    let again: Schema = serde_json::from_value(serde_json::to_value(&schema).unwrap()).unwrap();
    assert_eq!(again, schema);
}

#[test]
fn прямая_кнопка_привязана_к_боту_и_отвергает_лишние_команды() {
    let target = ScreenRef::new(i64::MAX, "s1").unwrap();
    assert_eq!(target.screen_for(i64::MAX), Some("s1"));
    assert_eq!(target.screen_for(1), None);
    assert!(target.as_str().len() + 2 <= CALLBACK_MAX);
    assert_eq!(parse(target.as_str()), Some(Press::Direct(target.clone())));
    for bad in [
        "scr:go:0:s1",
        "scr:go:-1:s1",
        "scr:go:01:s1",
        "scr:go:1:s0",
        "scr:go:1:s1:m",
        "scr:go:1:sup",
    ] {
        assert_eq!(parse(bad), Some(Press::Broken));
    }
}

fn native(key: &str) -> Action {
    Action::Standard { button: key.into() }
}

#[test]
fn штатная_кнопка_влезает_в_64_байта_и_разбирается_обратно() {
    let trail: Vec<String> = (1..=9).map(|n| format!("s99999{n}")).collect();
    for key in standard_keys() {
        for rev in [1, 4_000_000, u64::MAX] {
            let data = standard_data(rev, key, &trail);
            assert!(data.len() <= CALLBACK_MAX, "{data}");
            match parse(&data) {
                Some(Press::Standard {
                    rev: read,
                    key: found,
                    trail: kept,
                }) => {
                    assert_eq!((read, found), (rev, key));
                    assert_eq!(kept.last(), trail.last());
                }
                other => panic!("не разобрано: {data} {other:?}"),
            }
        }
    }
    for broken in [
        "scr:n",
        "scr:n:1",
        "scr:n:1:language",
        "scr:n:1:language:",
        "scr:n:x:language:s1",
        "scr:n:1:modules:s1",
        "scr:n:1:language:s1:s2",
        "scr:n:1:language:s1.b2",
    ] {
        assert_eq!(parse(broken), Some(Press::Broken), "{broken}");
    }
}

#[test]
fn штатная_кнопка_рисуется_по_доступности() {
    let mut schema = sample();
    schema.screens[1].rows = vec![
        vec![
            button("b10", "", native("menu.btn.language")),
            button("b11", "Моя почта", native("menu.btn.email")),
        ],
        vec![button("b12", "", native("menu.btn.app"))],
        vec![button("b13", "Помощь", native("menu.btn.support"))],
        vec![button("b14", "Нет такой", native("menu.btn.modules"))],
        vec![button("b6", "Назад", Action::Back)],
    ];
    let mut facts = facts();
    let docs = schema.screen("s2").unwrap();
    let back = ["s1".to_string()];
    let unknown = render(&schema, 3, docs, &back, Locale::Ru, &facts, &values(None));
    assert_eq!(unknown.hidden[0].reason, Hide::Unknown);
    let item = |caption: &str, opens| Standard {
        caption: caption.into(),
        opens,
    };
    facts.standard = Some(BTreeMap::from([
        ("menu.btn.language", item("Язык", Ok(Opens::Chat))),
        ("menu.btn.email", item("Почта", Err(Hide::StandardOff))),
        (
            "menu.btn.app",
            item(
                "Приложение",
                Ok(Opens::App("https://example.com/app".into())),
            ),
        ),
    ]));
    let shown = render(&schema, 3, docs, &back, Locale::Ru, &facts, &values(None));
    assert_eq!(shown.rows[0].len(), 1);
    assert_eq!(shown.rows[0][0].text, "Язык");
    assert_eq!(
        shown.rows[0][0].target,
        Target::Callback("scr:n:3:language:s1.s2".into())
    );
    assert_eq!(
        shown.rows[1][0].target,
        Target::WebApp("https://example.com/app".into())
    );
    assert_eq!(
        shown.rows[2][0].target,
        Target::Callback("scr:3:s1:s1.s2".into())
    );
    let hidden: Vec<&str> = shown.hidden.iter().map(|h| h.button.as_str()).collect();
    assert_eq!(hidden, ["b11", "b14"]);
    assert!(needs(docs).standard && needs(docs).subscriptions);
}

#[test]
fn проверка_черновика_знает_штатные_кнопки() {
    let mut schema = sample();
    schema.screens[0].rows = vec![
        vec![button("b10", "", native("menu.btn.language"))],
        vec![button("b11", "", native(""))],
        vec![button("b12", "", native("menu.btn.support"))],
        vec![button("b13", "", native("menu.btn.promo"))],
    ];
    let mut ctx = context();
    ctx.standard_off
        .insert("menu.btn.promo", "Модуль «Промокоды» выключен".into());
    let (_, problems) = prepare(&schema, &ctx);
    let of = |id: &str| {
        problems
            .iter()
            .find(|p| p.button.as_deref() == Some(id))
            .map(|p| (p.blocking, p.message.as_str()))
    };
    assert_eq!(of("b10"), None);
    assert_eq!(
        of("b11"),
        Some((true, "Выберите, какую кнопку бота показать"))
    );
    assert_eq!(of("b12"), Some((false, "Кнопка открывает этот же экран")));
    assert_eq!(
        of("b13"),
        Some((false, "Кнопка скрыта. Модуль «Промокоды» выключен"))
    );
    assert!(
        problems
            .iter()
            .any(|p| p.blocking && p.message.starts_with("Тупик"))
    );
}
