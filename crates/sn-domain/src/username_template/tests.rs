use super::*;

fn source<'a>(
    telegram_username: Option<&'a str>,
    email: Option<&'a str>,
    telegram_id: Option<i64>,
    client_id: i64,
) -> NameSource<'a> {
    NameSource {
        telegram_username,
        email,
        telegram_id,
        client_id: ClientId(client_id),
    }
}

fn template(raw: &str) -> UsernameTemplate {
    UsernameTemplate::parse(raw).unwrap()
}

fn error(raw: &str) -> String {
    UsernameTemplate::parse(raw).unwrap_err()
}

fn valid(name: &str) -> bool {
    (REMNA_USERNAME_MIN..=REMNA_USERNAME_MAX).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[test]
fn пустой_шаблон_оставляет_прежние_имена() {
    let empty = template("   ");
    assert!(empty.is_empty());
    assert_eq!(empty, UsernameTemplate::default());
    for client in [
        source(Some("Ivan_Petrov"), None, Some(5_093_118_422), 1),
        source(None, Some("anna.k@mail.ru"), None, 2),
        source(None, None, Some(5_093_118_422), 3),
        source(None, None, None, 4),
    ] {
        assert_eq!(empty.render(&client), None);
        assert_eq!(empty.name_base(&client), remna_name_base(&client));
    }
}

#[test]
fn имя_по_telegram_id() {
    let id = template("ID_{telegram_id}");
    assert_eq!(
        id.name_base(&source(Some("ivan"), None, Some(5_093_118_422), 7)),
        "ID_5093118422"
    );
    assert_eq!(
        id.name_base(&source(None, Some("anna@mail.ru"), Some(42), 7)),
        "ID_42"
    );
}

#[test]
fn имя_по_нику_telegram() {
    let nick = template("USER_{telegram_username}");
    assert_eq!(
        nick.name_base(&source(Some("ivan_petrov"), None, Some(1), 7)),
        "USER_ivan_petrov"
    );
    assert_eq!(
        nick.name_base(&source(Some("@durov"), None, Some(1), 7)),
        "USER_durov"
    );
}

#[test]
fn имя_по_номеру_клиента_и_нескольким_подстановкам() {
    assert_eq!(
        template("sn-{client_id}").name_base(&source(None, None, None, 1024)),
        "sn-1024"
    );
    assert_eq!(
        template("{telegram_username}_{telegram_id}").name_base(&source(
            Some("ivan"),
            None,
            Some(5_093_118_422),
            1
        )),
        "ivan_5093118422"
    );
}

#[test]
fn пустая_подстановка_возвращает_прежнее_правило() {
    let nick = template("USER_{telegram_username}");
    let no_nick = source(None, Some("anna.k@mail.ru"), Some(5_093_118_422), 9);
    assert_eq!(nick.render(&no_nick), None);
    assert_eq!(nick.name_base(&no_nick), "anna_k");
    let only_telegram = source(None, None, Some(5_093_118_422), 9);
    assert_eq!(nick.name_base(&only_telegram), "tg5093118422");
    let id = template("ID_{telegram_id}");
    let site = source(None, Some("anna.k@mail.ru"), None, 9);
    assert_eq!(id.render(&site), None);
    assert_eq!(id.name_base(&site), "anna_k");
    assert_eq!(id.name_base(&source(None, None, None, 9)), "id9");
    let cyrillic = source(Some("Иван"), None, Some(5), 9);
    assert_eq!(nick.render(&cyrillic), None);
    assert_eq!(nick.name_base(&cyrillic), "tg5");
}

#[test]
fn слишком_короткое_имя_возвращает_прежнее_правило() {
    let number = template("{client_id}");
    assert_eq!(
        number.name_base(&source(Some("ivan"), None, Some(5), 7)),
        "ivan"
    );
    assert_eq!(
        number.name_base(&source(Some("ivan"), None, Some(5), 777)),
        "777"
    );
}

#[test]
fn итог_чистится_как_прежние_имена() {
    let client = source(Some("ivan"), None, Some(5_093_118_422), 1024);
    assert_eq!(
        template("ID__{telegram_id}").name_base(&client),
        "ID_5093118422"
    );
    assert_eq!(template("{telegram_id}_").name_base(&client), "5093118422");
    assert_eq!(template("-{client_id}-").name_base(&client), "1024");
    let long = "a".repeat(32);
    let name = template("{telegram_username}_{telegram_id}").name_base(&source(
        Some(&long),
        None,
        Some(5_093_118_422),
        1,
    ));
    assert_eq!(name, format!("{long}_509"));
}

#[test]
fn имена_по_шаблону_допустимы_в_remnawave() {
    let long = "b".repeat(32);
    let clients = [
        source(Some("ivan_petrov"), None, Some(5_093_118_422), 1),
        source(Some(&long), None, Some(9_999_999_999_999), 123_456_789),
        source(None, Some("anna.k@mail.ru"), None, 2),
        source(None, None, Some(7), 3),
        source(None, None, None, 4),
    ];
    for raw in [
        "ID_{telegram_id}",
        "USER_{telegram_username}",
        "{client_id}",
        "{telegram_username}-{telegram_id}-{client_id}",
        &format!("{}{{client_id}}", "x".repeat(TEMPLATE_TEXT_MAX)),
    ] {
        let template = template(raw);
        for client in &clients {
            let base = template.name_base(client);
            assert!(valid(&base), "{raw} → {base}");
            for ordinal in [1, 2, 12, 125] {
                let name = remna_name(&base, ordinal);
                assert!(valid(&name), "{raw} → {name}");
            }
        }
    }
}

#[test]
fn в_шаблоне_только_допустимые_символы() {
    assert!(error("ID {telegram_id}").starts_with("Пробелы нельзя"));
    assert_eq!(
        error("ид_{telegram_id}"),
        "Символ «и» нельзя: в имени Remnawave только латиница, цифры, «_» и «-»"
    );
    assert!(error("ID.{telegram_id}").starts_with("Символ «.» нельзя"));
    assert!(error("@{telegram_username}").starts_with("Символ «@» нельзя"));
    assert_eq!(
        template("  Vpn-1_{telegram_id}  ").as_str(),
        "Vpn-1_{telegram_id}"
    );
}

#[test]
fn в_шаблоне_только_известные_подстановки() {
    assert_eq!(
        error("ID_{telegram}"),
        "Подстановки {telegram} нет, можно: {telegram_id}, {telegram_username}, {email}, {client_id}"
    );
    assert!(error("{Telegram_ID}").starts_with("Подстановки {Telegram_ID} нет"));
    assert!(error("x{}").starts_with("Подстановки {} нет"));
    assert_eq!(error("ID_{telegram_id"), "Скобка «{» не закрыта");
    assert_eq!(error("{{telegram_id}}"), "Скобка «{» не закрыта");
    assert_eq!(error("ID_telegram_id}"), "Лишняя скобка «}»");
    assert_eq!(error("{client_id}}"), "Лишняя скобка «}»");
}

#[test]
fn без_подстановки_шаблон_не_сохраняется() {
    assert!(error("vpn_user").starts_with("Добавьте подстановку"));
}

#[test]
fn длина_шаблона_ограничена() {
    let room = "a".repeat(TEMPLATE_TEXT_MAX);
    assert!(UsernameTemplate::parse(&format!("{room}{{client_id}}")).is_ok());
    assert!(
        error(&format!("{room}a{{client_id}}")).starts_with(&format!(
            "Без подстановок шаблон длиннее {TEMPLATE_TEXT_MAX} символов"
        ))
    );
    let long = "{telegram_username}".repeat(4);
    assert_eq!(
        error(&long),
        format!("Шаблон длиннее {VARIANT_MAX} символов")
    );
    assert_eq!(
        error(&format!("{long} | {{client_id}}")),
        format!("Вариант «{long}» длиннее {VARIANT_MAX} символов")
    );
    assert!(UsernameTemplate::parse(&"{telegram_username}".repeat(3)).is_ok());
    let variant = "{telegram_username}".repeat(3);
    assert_eq!(
        error(&[variant.as_str(); 3].join("|")),
        format!("Шаблон длиннее {TEMPLATE_MAX} символов")
    );
}

#[test]
fn сохранённый_шаблон_читается_из_настроек_таким_же() {
    let variant = |text: usize| format!("{}{{telegram_username}}", "a".repeat(text));
    let fits = [variant(19), variant(19), variant(19), variant(18)].join("|");
    let saved = template(&fits);
    assert_eq!(saved.as_str().chars().count(), TEMPLATE_MAX);
    let read: UsernameTemplate =
        serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
    assert_eq!(read, saved);
    let over = [variant(19), variant(19), variant(19), variant(19)].join("|");
    assert!(over.chars().count() < TEMPLATE_MAX);
    assert_eq!(
        error(&over),
        format!("Шаблон длиннее {TEMPLATE_MAX} символов")
    );
}

#[test]
fn шаблон_хранится_строкой_и_проверяется_при_чтении() {
    let saved = serde_json::to_value(template("ID_{telegram_id}")).unwrap();
    assert_eq!(saved, serde_json::json!("ID_{telegram_id}"));
    let read: UsernameTemplate = serde_json::from_value(saved).unwrap();
    assert_eq!(read.as_str(), "ID_{telegram_id}");
    assert!(serde_json::from_value::<UsernameTemplate>(serde_json::json!("ID {x}")).is_err());
    let empty: UsernameTemplate = serde_json::from_value(serde_json::json!("")).unwrap();
    assert!(empty.is_empty());
}

#[test]
fn примеры_показывают_имена_и_возврат_к_прежнему_правилу() {
    let names = |raw: &str| -> Vec<(String, String, bool)> {
        template(raw)
            .examples()
            .into_iter()
            .map(|e| (e.name, e.second, e.fallback))
            .collect()
    };
    let owned =
        |name: &str, second: &str, fallback: bool| (name.to_string(), second.to_string(), fallback);
    assert_eq!(
        names(""),
        [
            owned("ivan_petrov", "ivan_petrov_2", false),
            owned("tg5093118423", "tg5093118423_2", false),
            owned("anna_k", "anna_k_2", false),
            owned("id1027", "id1027_2", false),
        ]
    );
    assert_eq!(
        names("ID_{telegram_id}"),
        [
            owned("ID_5093118422", "ID_5093118422_2", false),
            owned("ID_5093118423", "ID_5093118423_2", false),
            owned("anna_k", "anna_k_2", true),
            owned("id1027", "id1027_2", true),
        ]
    );
    assert_eq!(
        names("USER_{telegram_username}"),
        [
            owned("USER_ivan_petrov", "USER_ivan_petrov_2", false),
            owned("tg5093118423", "tg5093118423_2", true),
            owned("anna_k", "anna_k_2", true),
            owned("id1027", "id1027_2", true),
        ]
    );
    assert_eq!(
        names(
            "user_{telegram_username} | user_{telegram_id} | user_email_{email} | user_{client_id}"
        ),
        [
            owned("user_ivan_petrov", "user_ivan_petrov_2", false),
            owned("user_5093118423", "user_5093118423_2", false),
            owned("user_email_anna_k", "user_email_anna_k_2", false),
            owned("user_1027", "user_1027_2", false),
        ]
    );
    let examples = template("{client_id}").examples();
    assert_eq!(
        examples.iter().map(|e| e.client).collect::<Vec<_>>(),
        ExampleClient::ALL
    );
    assert_eq!(
        examples[0].telegram_username.as_deref(),
        Some("ivan_petrov")
    );
    assert_eq!(examples[2].email.as_deref(), Some("anna.k@mail.ru"));
    assert_eq!(
        examples.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["1024", "1025", "1026", "1027"]
    );
}

#[test]
fn имя_по_почте() {
    let mail = template("mail_{email}");
    assert_eq!(
        mail.name_base(&source(None, Some("anna.k@mail.ru"), None, 7)),
        "mail_anna_k"
    );
    assert_eq!(
        mail.name_base(&source(
            Some("ivan"),
            Some("Ivan.Petrov+vpn@gmail.com"),
            Some(5),
            7
        )),
        "mail_Ivan_Petrov_vpn"
    );
    let no_mail = source(Some("ivan"), None, Some(5), 7);
    assert_eq!(mail.render(&no_mail), None);
    assert_eq!(mail.name_base(&no_mail), "ivan");
    let cyrillic = source(None, Some("иван@почта.рф"), None, 7);
    assert_eq!(mail.render(&cyrillic), None);
    assert_eq!(mail.name_base(&cyrillic), "id7");
}

#[test]
fn варианты_пробуются_по_порядку() {
    let chain = template(
        "user_{telegram_username} | user_{telegram_id} | user_email_{email} | user_{client_id}",
    );
    assert_eq!(
        chain.as_str(),
        "user_{telegram_username} | user_{telegram_id} | user_email_{email} | user_{client_id}"
    );
    assert_eq!(
        chain.name_base(&source(
            Some("ivan"),
            Some("i@x.ru"),
            Some(5_093_118_422),
            1
        )),
        "user_ivan"
    );
    assert_eq!(
        chain.name_base(&source(None, Some("i@x.ru"), Some(5_093_118_422), 1)),
        "user_5093118422"
    );
    assert_eq!(
        chain.name_base(&source(None, Some("anna.k@mail.ru"), None, 1)),
        "user_email_anna_k"
    );
    assert_eq!(chain.name_base(&source(None, None, None, 140)), "user_140");
    let short = template("{telegram_username}|{client_id}");
    assert_eq!(short.as_str(), "{telegram_username} | {client_id}");
    assert_eq!(
        short.name_base(&source(Some("ab"), None, Some(1), 4096)),
        "4096"
    );
}

#[test]
fn если_ни_один_вариант_не_подошёл_действует_прежнее_правило() {
    let chain = template("USER_{telegram_username}|MAIL_{email}");
    let only_telegram = source(None, None, Some(5_093_118_422), 9);
    assert_eq!(chain.render(&only_telegram), None);
    assert_eq!(chain.name_base(&only_telegram), "tg5093118422");
}

#[test]
fn каждый_вариант_проверяется_отдельно() {
    assert_eq!(
        error("user_{telegram_username} | vpn"),
        "В варианте «vpn»: Добавьте подстановку, можно: {telegram_id}, {telegram_username}, {email}, {client_id}. Без неё у всех клиентов будет одно имя"
    );
    assert!(
        error("ID_{telegram_id} | ID {client_id}")
            .starts_with("В варианте «ID {client_id}»: Пробелы нельзя")
    );
    assert_eq!(
        error("ID_{telegram_id} || {client_id}"),
        "Пустой вариант: между «|» нужен шаблон"
    );
    assert_eq!(
        error("| {client_id}"),
        "Пустой вариант: между «|» нужен шаблон"
    );
    assert_eq!(
        error("{telegram_username|telegram_id}"),
        "«|» ставится между вариантами целиком, не внутри скобок: USER_{telegram_username} | ID_{telegram_id}"
    );
    assert_eq!(
        error("a{client_id}|b{client_id}|c{client_id}|d{client_id}|e{client_id}"),
        format!("Вариантов через «|» больше {VARIANTS_MAX}")
    );
    assert!(
        serde_json::from_value::<UsernameTemplate>(serde_json::json!("a{client_id}||b")).is_err()
    );
}

#[test]
fn имена_по_вариантам_допустимы_в_remnawave() {
    let long = "c".repeat(40);
    let mail = format!("{long}@mail.ru");
    let chain = template(
        "user_{telegram_username} | user_{telegram_id} | user_email_{email} | user_{client_id}",
    );
    for client in [
        source(Some(&long), None, Some(1), 1),
        source(None, None, Some(9_999_999_999_999), 1),
        source(None, Some(&mail), None, 1),
        source(None, None, None, 123_456_789),
    ] {
        let base = chain.name_base(&client);
        assert!(valid(&base), "{base}");
        for ordinal in [1, 2, 125] {
            assert!(valid(&remna_name(&base, ordinal)));
        }
    }
}
