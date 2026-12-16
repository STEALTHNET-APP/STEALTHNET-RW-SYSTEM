use super::*;

fn look() -> Look {
    let mut look = Look::plain("STEALTHNET", Some("https://vpn.example.com/"));
    look.support = Some("https://t.me/help_bot".into());
    look
}

fn page<'a>(buttons: &'a [(String, String)], unsubscribe: Option<&'a str>) -> Page<'a> {
    Page {
        subject: "Новые серверы",
        body: "<b>Новые серверы</b>\nСкорость <a href=\"https://example.com/news?a=1&amp;b=2\">выше</a>",
        image: None,
        buttons,
        unsubscribe,
    }
}

#[test]
fn цвет_приводится_к_виду_с_решёткой_и_шестью_знаками() {
    assert_eq!(normalize_color("#FF4D79").as_deref(), Some("#ff4d79"));
    assert_eq!(normalize_color(" abc ").as_deref(), Some("#aabbcc"));
    assert_eq!(normalize_color("#12345"), None);
    assert_eq!(normalize_color("красный"), None);
    assert_eq!(normalize_color("#ggffee"), None);
}

#[test]
fn надпись_на_кнопке_темнеет_на_светлом_и_белеет_на_тёмном() {
    assert_eq!(ink_on(ACCENT), DARK_INK);
    assert_eq!(ink_on(Rgb::parse("#ffd400").unwrap()), DARK_INK);
    assert_eq!(ink_on(Rgb::parse("#0f766e").unwrap()), WHITE);
    assert_eq!(ink_on(INK), WHITE);
    for color in ["#ff4d79", "#ffd400", "#0f766e", "#2b5bf0", "#808080"] {
        let fill = Rgb::parse(color).unwrap();
        assert!(contrast(ink_on(fill), fill) >= 4.5, "{color}");
    }
}

#[test]
fn ссылки_затемняются_до_читаемых_на_белом_и_светлеют_на_тёмном() {
    for color in ["#ff4d79", "#ffd400", "#2b5bf0", "#0b0b0c"] {
        let tone = Rgb::parse(color).unwrap();
        assert!(contrast(readable_on(tone, CARD), CARD) >= 4.5, "{color}");
        assert!(
            contrast(readable_on(tone, NIGHT_CARD), NIGHT_CARD) >= 4.5,
            "{color}"
        );
    }
    assert_eq!(readable_on(MONO_LINK, CARD), MONO_LINK);
}

#[test]
fn свой_цвет_без_значения_или_с_ошибкой_не_сохраняется() {
    let custom = MailLayout {
        button: ButtonColor::Custom,
        ..MailLayout::default()
    };
    assert_eq!(
        custom.cleaned().unwrap_err(),
        "Цвет кнопок: укажите цвет в виде #RRGGBB"
    );
    let broken = MailLayout {
        backdrop_color: Some("серый".into()),
        ..MailLayout::default()
    };
    assert_eq!(
        broken.cleaned().unwrap_err(),
        "Фон вокруг письма записан неверно: нужен вид #RRGGBB"
    );
    let fine = MailLayout {
        button: ButtonColor::Custom,
        button_color: Some("#0F766E".into()),
        backdrop: Backdrop::Custom,
        backdrop_color: Some(" e8eef5".into()),
        ..MailLayout::default()
    }
    .cleaned()
    .unwrap();
    assert_eq!(fine.button_color.as_deref(), Some("#0f766e"));
    assert_eq!(fine.backdrop_color.as_deref(), Some("#e8eef5"));
    let kept = MailLayout {
        button_color: Some("#0f766e".into()),
        ..MailLayout::default()
    }
    .cleaned()
    .unwrap();
    assert_eq!(kept.button, ButtonColor::Brand);
    assert_eq!(kept.button_color.as_deref(), Some("#0f766e"));
}

#[test]
fn письмо_по_умолчанию_с_шапкой_кнопками_цвета_кабинета_и_подписью() {
    let mut look = look();
    look.logo = Some(Logo {
        url: "https://vpn.example.com/api/public/logo/1.png".into(),
        width: 128,
        height: 128,
    });
    let buttons = vec![(
        "Продлить".to_string(),
        "https://vpn.example.com/cabinet/pay?a=1&b=2".to_string(),
    )];
    let html = look.html(Locale::Ru, &page(&buttons, None));
    assert!(
        html.starts_with("<!doctype html><html lang=\"ru\">"),
        "{html}"
    );
    assert!(html.contains("<title>Новые серверы</title>"));
    assert!(html.contains("<meta name=\"color-scheme\" content=\"light dark\">"));
    assert!(html.contains("@media (prefers-color-scheme: dark)"));
    assert!(html.contains(
        "<img src=\"https://vpn.example.com/api/public/logo/1.png\" width=\"32\" height=\"32\" alt=\"STEALTHNET\""
    ));
    assert!(html.contains(">STEALTHNET</td>"));
    assert!(html.contains("bgcolor=\"#ff4d79\""));
    assert!(html.contains("color:#101114;text-decoration:none;"));
    assert!(html.contains("href=\"https://vpn.example.com/cabinet/pay?a=1&amp;b=2\""));
    assert!(html.contains(">Продлить</a>"));
    assert!(html.contains("border-radius:16px"));
    assert!(html.contains("background:#f2f4f7"));
    assert!(html.contains("Команда STEALTHNET</div>"));
    assert!(html.contains("Это письмо о вашем аккаунте в STEALTHNET."));
    assert!(!html.contains("Отписаться"));
    assert!(html.contains("display:none;max-height:0;"));
    assert!(
        html.contains(">Новые серверы Скорость выше (https://example.com/news?a=1&amp;b=2)&#847;")
    );
    assert!(html.contains(
        "<a href=\"https://example.com/news?a=1&amp;b=2\" class=\"sn-link\" style=\"color:#cc3e61;"
    ));
    assert!(html.contains("<!--[if mso]><table role=\"presentation\" width=\"600\""));
    assert!(html.ends_with("</body></html>"));
}

#[test]
fn без_логотипа_первая_буква_названия_а_без_шапки_ничего() {
    let html = look().html(Locale::Ru, &page(&[], None));
    assert!(html.contains("bgcolor=\"#0b0b0c\" style=\"width:32px;height:32px;border-radius:8px;"));
    assert!(html.contains("line-height:32px;text-align:center;\">S</td>"));
    assert!(!html.contains("<img"));
    let mut bare = look();
    bare.layout.header = Header::None;
    let html = bare.html(Locale::Ru, &page(&[], None));
    assert!(!html.contains(">S</td>"));
    assert!(!html.contains(">STEALTHNET</td>"));
    assert!(html.contains("padding:30px 32px 0;"));
    let mut logo_only = look();
    logo_only.layout.header = Header::Logo;
    logo_only.logo = Some(Logo {
        url: "https://vpn.example.com/logo.png".into(),
        width: 300,
        height: 100,
    });
    let html = logo_only.html(Locale::Ru, &page(&[], None));
    assert!(html.contains("width=\"120\" height=\"40\""), "{html}");
    assert!(html.contains("border-radius:0px;"));
    assert!(!html.contains(">STEALTHNET</td>"));
}

#[test]
fn прямые_углы_шрифт_с_засечками_и_свой_тёмный_фон() {
    let mut look = look();
    look.layout = MailLayout {
        corners: Corners::Square,
        font: Font::Serif,
        backdrop: Backdrop::Custom,
        backdrop_color: Some("#101820".into()),
        button: ButtonColor::Custom,
        button_color: Some("#0f766e".into()),
        ..MailLayout::default()
    };
    let buttons = vec![("Открыть".to_string(), "https://vpn.example.com".to_string())];
    let html = look.html(
        Locale::En,
        &page(&buttons, Some("https://vpn.example.com/u/1")),
    );
    assert!(html.contains("<html lang=\"en\">"));
    assert!(html.contains("border-radius:0px;font-family:Georgia,"));
    assert!(!html.contains("border-radius:16px"));
    assert!(html.contains("background:#101820"));
    assert!(html.contains("bgcolor=\"#0f766e\""));
    assert!(html.contains("color:#ffffff;text-decoration:none;"));
    assert!(html.contains("The STEALTHNET team"));
    assert!(html.contains(
        "You're getting this email because you have an account at STEALTHNET. <a href=\"https://vpn.example.com/u/1\""
    ));
    assert!(html.contains(">Unsubscribe</a>"));
    let note = readable_on(MUTED, Rgb::parse("#101820").unwrap());
    assert!(contrast(note, Rgb::parse("#101820").unwrap()) >= 4.5);
    assert!(html.contains(&format!("color:{};text-align:center;", note.hex())));
}

#[test]
fn монохромные_кнопки_светлеют_в_тёмной_теме() {
    let mut look = look();
    look.design = ClientDesign::Mono;
    let buttons = vec![("Открыть".to_string(), "https://vpn.example.com".to_string())];
    let html = look.html(Locale::Ru, &page(&buttons, None));
    assert!(html.contains("bgcolor=\"#151a22\" class=\"sn-mono\""));
    assert!(html.contains(".sn-mono{background:#e9ecf1 !important;}"));
    assert!(html.contains("class=\"sn-link\" style=\"color:#2b5bf0;"));
    assert_eq!(
        look.button_fill(),
        ("#151a22".to_string(), "#ffffff".to_string())
    );
}

#[test]
fn янтарные_кнопки_с_тёмной_надписью_и_читаемые_ссылки() {
    let mut look = look();
    look.design = ClientDesign::Amber;
    let buttons = vec![("Открыть".to_string(), "https://vpn.example.com".to_string())];
    let html = look.html(Locale::Ru, &page(&buttons, None));
    assert!(html.contains("bgcolor=\"#ffb547\""));
    assert!(!html.contains("class=\"sn-mono\""));
    assert_eq!(
        look.button_fill(),
        ("#ffb547".to_string(), "#101114".to_string())
    );
    let link = readable_on(AMBER, CARD);
    assert!(contrast(link, CARD) >= 4.5);
    assert!(html.contains(&format!("class=\"sn-link\" style=\"color:{};", link.hex())));
}

#[test]
fn картинка_с_подписью_темы_и_отступом_от_края() {
    let mut look = look();
    look.layout.header = Header::None;
    let html = look.html(
        Locale::Ru,
        &Page {
            image: Some("https://vpn.example.com/api/public/m/broadcast/images/1"),
            ..page(&[], None)
        },
    );
    assert!(html.contains(
        "<td class=\"sn-x\" style=\"padding:32px 32px 0;\"><img src=\"https://vpn.example.com/api/public/m/broadcast/images/1\" width=\"536\" alt=\"Новые серверы\""
    ));
    assert!(html.contains("padding:22px 32px 0;font-family:"));
}

#[test]
fn подпись_из_настроек_с_подстановками_и_запасной_вариант() {
    let mut look = look();
    look.signs.set(
        Locale::Ru,
        Some("Поддержка — {support}\nСайт — {site}".into()),
    );
    look.signs.set(Locale::En, Some("   ".into()));
    assert_eq!(
        look.sign(Locale::Ru),
        "Поддержка — https://t.me/help_bot\nСайт — https://vpn.example.com"
    );
    assert_eq!(look.sign(Locale::En), "The STEALTHNET team");
    look.support = None;
    assert_eq!(look.sign(Locale::Ru), "Команда STEALTHNET");
    let html = look.html(Locale::Ru, &page(&[], None));
    assert!(html.contains("Команда STEALTHNET</div>"));
    look.signs
        .set(Locale::Ru, Some("<b>{brand}</b> & друзья".into()));
    let html = look.html(Locale::Ru, &page(&[], None));
    assert!(html.contains("<b>STEALTHNET</b> & друзья</div>"), "{html}");
}

#[test]
fn текстовая_часть_с_кнопками_подписью_и_отпиской() {
    let buttons = vec![
        (
            "Продлить".to_string(),
            "https://vpn.example.com/cabinet/pay".to_string(),
        ),
        ("Канал".to_string(), "https://t.me/news".to_string()),
    ];
    let text = look().text(
        Locale::Ru,
        &page(&buttons, Some("https://vpn.example.com/u/1")),
    );
    assert_eq!(
        text,
        "Новые серверы\nСкорость выше (https://example.com/news?a=1&b=2)\n\
         \nПродлить: https://vpn.example.com/cabinet/pay\
         \nКанал: https://t.me/news\
         \n\nКоманда STEALTHNET\
         \n\n—\nЭто письмо пришло, потому что у вас есть аккаунт в STEALTHNET.\
         \nОтписаться от рассылок: https://vpn.example.com/u/1\n"
    );
    let notice = look().text(Locale::En, &page(&[], None));
    assert!(notice.ends_with(
        "\n\nThe STEALTHNET team\n\n—\nThis email is about your account at STEALTHNET.\n"
    ));
}

#[test]
fn код_из_письма_крупно_в_html_и_без_меток_в_тексте() {
    let body = format!("Код для входа:\n{CODE_OPEN}482913{CODE_CLOSE}\nДействует 15 минут.");
    let page = Page {
        subject: "Код для входа",
        body: &body,
        image: None,
        buttons: &[],
        unsubscribe: None,
    };
    let html = look().html(Locale::Ru, &page);
    assert!(html.contains("font-size:30px;font-weight:700;"));
    assert!(html.contains(">482913</span>"));
    assert!(!html.contains(CODE_OPEN) && !html.contains(CODE_CLOSE));
    let text = look().text(Locale::Ru, &page);
    assert!(text.starts_with("Код для входа:\n482913\nДействует 15 минут."));
}

#[test]
fn разметка_телеграма_превращается_в_html_письма() {
    let palette = look().palette();
    let html = markup(
        "<b>Жирный</b>\n<tg-emoji emoji-id=\"1\">🔥</tg-emoji> <span class=\"tg-spoiler\">секрет</span>\n\
         <pre>строка 1\nстрока 2</pre><blockquote>цитата</blockquote> <code>x</code> 1 < 2",
        &palette,
    );
    assert!(html.starts_with("<b>Жирный</b><br>🔥 <span>секрет</span><br><pre "));
    assert!(html.contains(">строка 1\nстрока 2</pre>"));
    assert!(html.contains("<blockquote class=\"sn-soft sn-line\""));
    assert!(html.contains("<code style=\"font-family:ui-monospace"));
    assert!(html.ends_with("1 &lt; 2"));
    assert_eq!(
        body_text(
            "<a href=\"https://a.example/?x=1&amp;y=2\">ссылка</a> &amp; <a href=\"https://b.example\">https://b.example</a>"
        ),
        "ссылка (https://a.example/?x=1&y=2) & https://b.example"
    );
}
