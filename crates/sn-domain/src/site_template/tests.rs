use super::*;

const PAGE: &str = "<!doctype html>\n<html><head><title data-edit=\"page.title\">Мой сайт</title></head><body>\n<section data-block=\"hero\">\n<h1 data-edit=\"hero.title\">Связь&nbsp;без\n помех<br>дома</h1>\n<a class=b href=/cabinet data-edit=\"hero.button\" data-edit-link>Войти</a>\n<img src=\"img/a.png\" srcset=\"img/a.png 1x, img/b.png 2x\" sizes=100vw alt=\"\" data-edit-image='hero.image'>\n</section>\n<footer><p data-edit=\"footer.text\">© 2026 &laquo;Сайт&raquo;</p></footer>\n</body></html>";

fn read_one(source: &str) -> Read {
    read([("index.html", source.as_bytes())]).unwrap()
}

fn values(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter()
        .map(|(id, value)| (id.to_string(), value.to_string()))
        .collect()
}

#[test]
fn поля_собираются_по_блокам() {
    let read = read_one(PAGE);
    assert_eq!(read.problems, []);
    let shape: Vec<_> = read
        .template
        .blocks
        .iter()
        .map(|block| {
            (
                block.key.as_str(),
                block.name.as_str(),
                block
                    .fields
                    .iter()
                    .map(|f| (f.id.as_str(), f.name.as_str(), f.original.as_str()))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            (
                "page",
                "Страница",
                vec![("text:page.title", "Заголовок", "Мой сайт")]
            ),
            (
                "hero",
                "Первый экран",
                vec![
                    ("text:hero.title", "Заголовок", "Связь\u{a0}без помех\nдома"),
                    ("text:hero.button", "Кнопка", "Войти"),
                    ("link:hero.button", "Кнопка", "/cabinet"),
                    ("image:hero.image", "Картинка", "img/a.png"),
                ]
            ),
            (
                "footer",
                "Подвал",
                vec![("text:footer.text", "Текст", "© 2026 «Сайт»")]
            ),
        ]
    );
}

#[test]
fn без_разметки_шаблона_нет() {
    for source in [
        "<h1>data-edit</h1>",
        "<!-- <h1 data-edit=\"a\">x</h1> -->",
        "<script>var a='<b data-edit=\"x\">'</script>",
        "<p data-editor=\"x\">1</p>",
    ] {
        assert!(!marked(source), "{source}");
        assert!(read([("index.html", source.as_bytes())]).is_none());
    }
}

#[test]
fn значения_подставляются_текстом_а_остальное_не_меняется() {
    assert_eq!(render("index.html", PAGE, &values(&[])), None);
    assert_eq!(
        render("index.html", PAGE, &values(&[("text:gone", "x")])),
        None
    );
    let out = render(
        "index.html",
        PAGE,
        &values(&[
            ("text:page.title", "Новый\nсайт"),
            ("text:hero.title", "<script>alert(1)</script>\n& дома"),
            ("link:hero.button", "https://example.com/?a=1&b=2"),
            ("image:hero.image", "0123456789abcdef.webp"),
        ]),
    )
    .unwrap();
    let expected = PAGE
        .replace("Мой сайт", "Новый сайт")
        .replace(
            "Связь&nbsp;без\n помех<br>дома",
            "&lt;script&gt;alert(1)&lt;/script&gt;<br>&amp; дома",
        )
        .replace("href=/cabinet", "href=\"https://example.com/?a=1&amp;b=2\"")
        .replace(
            "src=\"img/a.png\" srcset=\"img/a.png 1x, img/b.png 2x\" sizes=100vw",
            "src=\"/api/public/own-site-image/0123456789abcdef.webp\"  ",
        );
    assert_eq!(out, expected);
    let missing = "<a data-edit-link=\"x\">y</a>";
    assert_eq!(
        render("a.html", missing, &values(&[("link:x", "/buy")])).unwrap(),
        "<a href=\"/buy\" data-edit-link=\"x\">y</a>"
    );
}

#[test]
fn ошибки_разметки_с_номером_строки() {
    let read = read_one(
        "<h1 data-edit=\"a\">x\n<b>y</b></h1>\n<p data-edit=\"плохо\">1</p>\n<div data-edit-link=\"c\">1</div>\n<input data-edit=\"d\">\n<picture><img data-edit-image=\"e\" src=a></picture>\n<p data-edit=\"f\">без конца",
    );
    let places: Vec<&str> = read
        .problems
        .iter()
        .map(|p| p.place.as_deref().unwrap())
        .collect();
    assert_eq!(
        places,
        [
            "строка 2",
            "строка 3",
            "строка 4",
            "строка 5",
            "строка 6",
            "строка 7"
        ]
    );
    assert!(read.template.blocks.is_empty());
}

#[test]
fn названия_берутся_из_template_json() {
    let names = "{\"blocks\":{\"hero\":\"Обложка\"},\"fields\":{\"hero.title\":\"Крупный текст\"}}";
    let read = read([
        ("template.json", names.as_bytes()),
        (
            "about.html",
            "<p data-edit=\"hero.title\">2</p><p data-edit=\"team.lead3\">3</p>".as_bytes(),
        ),
        ("index.html", "<p data-edit=\"hero.title\">1</p>".as_bytes()),
    ])
    .unwrap();
    assert_eq!(read.problems, []);
    let blocks = &read.template.blocks;
    assert_eq!(
        (blocks[0].name.as_str(), blocks[0].page.as_str()),
        ("Обложка", "index.html")
    );
    assert_eq!(blocks[0].fields[0].name, "Крупный текст");
    assert_eq!(blocks[0].fields[0].original, "1");
    assert_eq!(
        (blocks[1].name.as_str(), blocks[1].page.as_str()),
        ("team", "about.html")
    );
    assert_eq!(blocks[1].fields[0].name, "team.lead3");
    let page = ("index.html", "<p data-edit=\"a\">1</p>".as_bytes());
    for bad in ["{", "[]", "{\"blocks\":[]}", "{\"fields\":{\"a\":\"\"}}"] {
        let found = super::read([page, ("template.json", bad.as_bytes())]).unwrap();
        assert_eq!(found.problems.len(), 1, "{bad}");
    }
}

#[test]
fn скрипты_и_чужие_адреса_находятся() {
    let bad = "<script src=a.js></script>\n<script type=\"application/ld+json\">{}</script>\n<img src=\"https://example.com/a.png\" onerror=x>\n<a href=\"java\tscript:alert(1)\">1</a>\n<a href=\"https://t.me/bot\">2</a>\n<iframe src=\"/x\"></iframe>\n<link rel=stylesheet href=//example.com/a.css>\n<link rel=canonical href=https://example.com/>\n<div style=\"background:url(https://example.com/x.png)\"></div>\n<style>\n/* url(https://a.example) */ @import 'https://example.com/b.css'; a{background:url(data:image/png;base64,AA)} b{background:url(img/a.png)}\n</style>\n<form action=\"https://example.com\"></form>\n<meta http-equiv=Refresh content=0>\n<img srcset=\"a.png 1x, https://example.com/b.png 2x\">\n<base href=/>";
    let lines: Vec<String> = unsafe_places("index.html", bad.as_bytes())
        .into_iter()
        .map(|p| p.place.unwrap().replace("строка ", ""))
        .collect();
    assert_eq!(
        lines,
        [
            "1", "3", "3", "4", "6", "7", "9", "11", "13", "14", "15", "16"
        ]
    );
    assert_eq!(unsafe_places("a.js", b"1").len(), 1);
    assert_eq!(
        unsafe_places("a.css", b"a{}\n@import url(//example.com/x);").len(),
        1
    );
    assert_eq!(
        unsafe_places("a.svg", b"<svg onload=1><use href='#a'/></svg>").len(),
        1
    );
    assert_eq!(unsafe_places("index.html", PAGE.as_bytes()), []);
    assert_eq!(unsafe_places("a.txt", b"<script>"), []);
}

#[test]
fn ссылки_и_значения_проверяются() {
    for good in [
        "https://t.me/bot?start=1",
        "tg://resolve?domain=bot",
        "mailto:help@example.com",
        "/cabinet/pay",
        "/buy",
        "#plans",
    ] {
        assert_eq!(link_problem(good), None, "{good}");
    }
    for bad in [
        "",
        "//example.com",
        "/\\example.com",
        "javascript:alert(1)",
        "data:text/html,1",
        "http://example.com",
        "https://",
        "https:///x",
        "cabinet",
        "https://example.com/a b",
        "/a\"b",
    ] {
        assert!(link_problem(bad).is_some(), "{bad}");
    }
    assert_eq!(
        check_value(FieldKind::Text, " a\r\nb\u{7} "),
        Ok("a\nb".to_string())
    );
    assert!(check_value(FieldKind::Text, &"я".repeat(TEXT_MAX + 1)).is_err());
    assert!(check_value(FieldKind::Image, "0123456789abcdef.png").is_ok());
    assert!(check_value(FieldKind::Image, "../x.png").is_err());
    assert!(check_value(FieldKind::Image, "0123456789abcdef.html").is_err());
}

#[test]
fn обрывки_разметки_не_роняют_разбор() {
    for source in [
        "<",
        "</",
        "<a",
        "<a b",
        "<a b=",
        "<a b=\"",
        "<!--",
        "<!-->",
        "<title>",
        "<p data-edit=a",
        "&",
        "&#xffffffff;",
        "<я>",
        "<a/ / b=1>",
        "<script></scrip",
    ] {
        let _ = html::tokens(source);
        let _ = scan("a.html", source, &page_of("a.html", source));
        let _ = unsafe_places("a.html", source.as_bytes());
        let _ = html::decode(source);
    }
}

const SITE: &str = "<html lang=\"en\"><head><style>:root{--main:#1F6B57;--font:serif}@media (prefers-color-scheme: dark){:root{--main:#6fc}}</style></head><body>\n<header data-block=\"header\"><img src=\"l.svg\" srcset=\"l.svg 1x\" data-logo></header>\n<main>\n<section data-block=\"hero\"><h1 data-edit=\"hero.title\">А</h1></section>\n<section data-block=\"plans\"><h2 data-edit=\"plans.title\">Т</h2><div data-tariffs>\n<a data-tariff=\"link\" href=\"/x\"><b data-tariff=\"name\">x</b><s data-tariff=\"old\">9</s><i data-tariff=\"price\">1</i><u data-edit=\"plans.button\">Взять</u></a>\n<a href=\"/y\"><u data-edit=\"plans.second\">лишняя</u></a></div></section>\n<section data-block=\"faq\">В</section>\n</main><footer data-block=\"footer\"><p data-edit=\"footer.a\">П</p></footer></body></html>";
const NAMED: &str = "{\"colors\":{\"--main\":\"Главный\"},\"font\":\"--font\"}";

fn site() -> Template {
    let read = read([
        ("index.html", SITE.as_bytes()),
        ("template.json", NAMED.as_bytes()),
    ])
    .unwrap();
    assert_eq!(read.problems, []);
    read.template
}

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|key| key.to_string()).collect()
}

fn places(source: &str, words: &[&str]) -> Vec<usize> {
    words
        .iter()
        .map(|word| {
            source
                .find(word)
                .unwrap_or_else(|| panic!("{word}: {source}"))
        })
        .collect()
}

#[test]
fn блоки_тарифы_и_цвета_видны_в_разборе() {
    let site = site();
    let shape: Vec<_> = site
        .blocks
        .iter()
        .map(|b| {
            (
                b.key.as_str(),
                b.group.is_some(),
                b.tariffs.len(),
                b.fields.len(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("header", false, 0, 0),
            ("hero", true, 0, 1),
            ("plans", true, 1, 2),
            ("faq", true, 0, 0),
            ("footer", false, 0, 1),
        ]
        .into_iter()
        .filter(|block| block.0 != "header")
        .collect::<Vec<_>>()
    );
    assert_eq!(site.language.as_deref(), Some("en"));
    assert!(site.appearance.logo);
    assert_eq!(site.appearance.font.as_deref(), Some("--font"));
    let color = &site.appearance.colors[0];
    assert_eq!(color.label, "Главный");
    assert_eq!(color.light.as_deref(), Some("#1f6b57"));
    assert_eq!(color.dark.as_deref(), Some("#66ffcc"));
}

#[test]
fn порядок_переживает_новые_и_пропавшие_блоки() {
    let order = keys(&["c", "gone", "a"]);
    assert_eq!(arrange(&["a", "b", "c"], &order), [2, 0, 1]);
    assert_eq!(arrange(&["n", "a", "c"], &order), [0, 2, 1]);
    assert_eq!(arrange(&["a", "b", "c"], &[]), [0, 1, 2]);
}

#[test]
fn блоки_переставляются_и_скрываются() {
    let none = Appearance::default();
    assert_eq!(
        restyle("index.html", SITE, &Look::default(), &none, None),
        None
    );
    let look = Look {
        order: keys(&["faq", "plans", "hero"]),
        hidden: ["plans".to_string(), "header".to_string()].into(),
        ..Look::default()
    };
    let out = restyle("index.html", SITE, &look, &none, None).unwrap();
    let at = places(&out, &["\"header\"", "\"faq\"", "\"hero\"", "\"footer\""]);
    assert!(at.is_sorted(), "{out}");
    assert!(!out.contains("plans"), "{out}");
    assert!(restyle("a.css", SITE, &look, &none, None).is_none());
}

#[test]
fn логотип_цвета_и_шрифт_подставляются() {
    let site = site();
    let look = Look {
        colors: [(
            "--main".to_string(),
            Shade {
                light: Some("#2C5FA8".into()),
                dark: None,
            },
        )]
        .into(),
        logo: Some(BRAND_LOGO.into()),
        font: Some(FONT_SYSTEM.into()),
        ..Look::default()
    };
    let look = look.checked(&site, &Look::default()).unwrap();
    let out = restyle(
        "index.html",
        SITE,
        &look,
        &site.appearance,
        Some("/logo.png"),
    )
    .unwrap();
    assert!(out.contains("<img src=\"/logo.png\"  data-logo>"), "{out}");
    assert!(
        out.contains(
            "<style>:root:root{--main:#2c5fa8;--font:system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif;}@media (prefers-color-scheme:dark){:root:root{--main:#66ffcc;}}</style></head>"
        ),
        "{out}"
    );
    let out = restyle("index.html", SITE, &look, &site.appearance, None).unwrap();
    assert!(out.contains("src=\"l.svg\""), "{out}");
}

#[test]
fn карточки_собираются_из_каталога() {
    let card = |name: &str, old: Option<&str>| {
        let mut card = Card::from([
            ("name", name.to_string()),
            ("price", "$2".to_string()),
            ("link", "/cabinet/pay?tariff=1&period=2".to_string()),
        ]);
        card.extend(old.map(|old| ("old", old.to_string())));
        card
    };
    let out = fill_cards(SITE, |id| {
        assert_eq!(id, "plans");
        vec![card("<b>", Some("$3")), card("Два", None)]
    })
    .unwrap();
    assert_eq!(out.matches("Взять").count(), 2, "{out}");
    assert_eq!(out.matches("data-tariff=\"old\"").count(), 1, "{out}");
    assert!(!out.contains("лишняя"), "{out}");
    assert!(out.contains(">&lt;b&gt;</b>"), "{out}");
    assert!(
        out.contains("href=\"/cabinet/pay?tariff=1&amp;period=2\""),
        "{out}"
    );
    let empty = fill_cards(SITE, |_| Vec::new()).unwrap();
    assert!(!empty.contains("data-block=\"plans\""), "{empty}");
    assert!(empty.contains("data-block=\"faq\""), "{empty}");
    assert!(has_cards(SITE) && !has_cards(PAGE));
}

#[test]
fn настройки_вида_проверяются() {
    let site = site();
    let saved = Look::default();
    let bad = [
        Look {
            order: keys(&["hero", "hero"]),
            ..Look::default()
        },
        Look {
            order: keys(&["footer"]),
            ..Look::default()
        },
        Look {
            hidden: ["footer".to_string()].into(),
            ..Look::default()
        },
        Look {
            tariffs: [("other".to_string(), 1)].into(),
            ..Look::default()
        },
        Look {
            colors: [("--x".to_string(), Shade::default())].into(),
            ..Look::default()
        },
        Look {
            colors: [(
                "--main".to_string(),
                Shade {
                    light: Some("red;}body{display:none".into()),
                    dark: None,
                },
            )]
            .into(),
            ..Look::default()
        },
        Look {
            logo: Some("https://example.com/a.png".into()),
            ..Look::default()
        },
        Look {
            font: Some("x\";}".into()),
            ..Look::default()
        },
    ];
    for look in bad {
        assert!(look.clone().checked(&site, &saved).is_err(), "{look:?}");
    }
    let old = Look {
        order: keys(&["gone", "hero"]),
        ..Look::default()
    };
    assert!(old.clone().checked(&site, &old).is_ok());
}

#[test]
fn ошибки_разметки_тарифов_и_логотипа() {
    for bad in [
        "<div data-tariffs></div>",
        "<div data-tariffs><p>нет частей</p></div>",
        "<div data-tariffs><p><b data-tariff=\"cost\">1</b><i data-tariff=\"price\">1</i></p></div>",
        "<div data-tariffs><p><b data-tariff=\"price\">1<i>2</i></b></p></div>",
        "<div data-tariffs><p><b data-tariff=\"link\">1</b></p></div>",
        "<div data-tariffs><p><b data-tariff=\"price\" data-edit=\"a\">1</b></p></div>",
        "<b data-tariff=\"price\">1</b>",
        "<i data-logo></i>",
        "<img data-logo data-edit-image=\"a\" src=\"a\">",
    ] {
        let source = format!("<p data-edit=\"x\">1</p>{bad}");
        assert_eq!(
            read_one(&source).problems.len(),
            1,
            "{bad}: {:?}",
            read_one(&source).problems
        );
    }
    let named = |css: &str| {
        super::read([
            ("index.html", "<p data-edit=\"x\">1</p>".as_bytes()),
            ("a.css", css.as_bytes()),
            ("template.json", NAMED.as_bytes()),
        ])
        .unwrap()
        .problems
        .len()
    };
    assert_eq!(named(":root{--main:#fff;--font:x}"), 0);
    assert_eq!(named("/* :root{--main:#fff} */ html{--font:x}"), 1);
    assert_eq!(named(":root{--main:red;--font:x}"), 1);
}
