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
        let _ = scan("a.html", source);
        let _ = unsafe_places("a.html", source.as_bytes());
        let _ = html::decode(source);
    }
}
