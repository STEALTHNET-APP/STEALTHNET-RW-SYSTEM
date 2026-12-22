use std::borrow::Cow;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const SAFE_ENCODINGS: [&str; 5] = ["utf-8", "utf8", "us-ascii", "iso-8859-1", "windows-1251"];
const RASTER_DATA: [&str; 5] = [
    "data:image/png",
    "data:image/jpeg",
    "data:image/jpg",
    "data:image/webp",
    "data:image/gif",
];
const UNSAFE_PARTS: [&str; 20] = [
    "<script",
    "<foreignobject",
    "<iframe",
    "<embed",
    "<object",
    "<audio",
    "<video",
    "<!doctype",
    "<!entity",
    "<handler",
    "<listener",
    "javascript:",
    "vbscript:",
    "@import",
    "image-set(",
    "image(",
    "src(",
    "-moz-binding",
    "expression(",
    "xml:base",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvgProblem {
    TooHeavy(usize),
    Format,
    Unsafe,
    Unsized,
}

impl SvgProblem {
    pub fn text(self) -> String {
        match self {
            SvgProblem::TooHeavy(max) => format!("файл SVG тяжелее {} КБ", max / 1024),
            SvgProblem::Format => "это не картинка SVG".to_string(),
            SvgProblem::Unsafe => "в SVG есть скрипты, внешние ссылки или служебные данные \
                 редактора. Сохраните картинку как обычный или оптимизированный SVG"
                .to_string(),
            SvgProblem::Unsized => {
                "в SVG не указан размер: нужен viewBox либо width и height".to_string()
            }
        }
    }

    pub fn sentence(self) -> String {
        let text = self.text();
        let mut chars = text.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    }
}

fn body(lower: &str) -> Option<&str> {
    let mut rest = lower.trim_start_matches('\u{feff}').trim_start();
    if let Some(after) = rest.strip_prefix("<?xml")
        && after.starts_with(|c: char| c.is_ascii_whitespace())
    {
        rest = after.split_once("?>")?.1.trim_start();
    }
    while let Some(after) = rest.strip_prefix("<!--") {
        rest = after.split_once("-->")?.1.trim_start();
    }
    let after = rest.strip_prefix("<svg")?;
    after
        .starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .then_some(rest)
}

fn encoding_is_safe(lower: &str) -> bool {
    let start = lower.trim_start_matches('\u{feff}').trim_start();
    let Some(declaration) = start
        .strip_prefix("<?xml")
        .and_then(|after| after.split_once("?>"))
        .map(|(declaration, _)| declaration)
    else {
        return true;
    };
    match attribute(declaration, "encoding") {
        Some(name) => SAFE_ENCODINGS.contains(&name.trim()),
        None => !declaration.contains("encoding"),
    }
}

pub fn looks_like_svg(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        let lower = text.to_ascii_lowercase();
        body(&lower).is_some() && lower.contains("</svg>")
    })
}

fn without_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = 1 + rest
            .bytes()
            .skip(1)
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
            .count();
        let decoded = rest[end..]
            .starts_with(';')
            .then(|| reference(&rest[1..end]))
            .flatten()
            .map(|c| (c, end));
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<char> {
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut code = 0u32;
        let mut digits = 0;
        while digits < 6
            && let Some(digit) = chars.peek().and_then(|c| c.to_digit(16))
        {
            code = code * 16 + digit;
            digits += 1;
            chars.next();
        }
        if digits == 0 {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            continue;
        }
        if chars.peek().is_some_and(char::is_ascii_whitespace) {
            chars.next();
        }
        out.push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    out
}

fn event_attribute(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    (1..bytes.len().saturating_sub(2)).any(|i| {
        if bytes[i] != b'o' || bytes[i + 1] != b'n' {
            return false;
        }
        if !(bytes[i - 1].is_ascii_whitespace() || matches!(bytes[i - 1], b'"' | b'\'' | b'/')) {
            return false;
        }
        let mut at = i + 2;
        while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
            at += 1;
        }
        if at == i + 2 {
            return false;
        }
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        bytes.get(at) == Some(&b'=')
    })
}

fn values<'a>(lower: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    lower.match_indices(name).filter_map(move |(at, _)| {
        lower[at + name.len()..]
            .trim_start()
            .strip_prefix('=')
            .map(|value| {
                value
                    .trim_start()
                    .trim_start_matches(['"', '\''])
                    .trim_start()
            })
    })
}

fn outside_reference(lower: &str) -> bool {
    let local = |value: &str| {
        value.starts_with('#')
            || RASTER_DATA.iter().any(|kind| {
                value
                    .strip_prefix(kind)
                    .is_some_and(|rest| rest.starts_with([';', ',']))
            })
    };
    values(lower, "href").any(|value| !local(value))
        || lower.match_indices("url(").any(|(at, _)| {
            let value = lower[at + 4..]
                .trim_start()
                .trim_start_matches(['"', '\''])
                .trim_start();
            !local(value)
        })
}

fn animated_reference(lower: &str) -> bool {
    values(lower, "attributename").any(|value| {
        let name = value
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '>'))
            .next()
            .unwrap_or_default();
        name.ends_with("href") || name.starts_with("on")
    })
}

fn foreign_namespace(lower: &str) -> bool {
    values(lower, "xmlns").any(|value| {
        value
            .strip_prefix(SVG_NS)
            .is_none_or(|rest| !rest.starts_with(['"', '\'']))
    })
}

fn prefixed_element(lower: &str) -> bool {
    lower.match_indices('<').any(|(at, _)| {
        lower[at + 1..]
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
            .next()
            .is_some_and(|name| !name.starts_with('!') && name.contains(':'))
    })
}

fn is_unsafe(lower: &str) -> bool {
    UNSAFE_PARTS.iter().any(|part| lower.contains(part))
        || prefixed_element(lower)
        || event_attribute(lower)
        || outside_reference(lower)
        || animated_reference(lower)
        || foreign_namespace(lower)
}

pub fn check_svg(bytes: &[u8], max_bytes: usize) -> Result<(), SvgProblem> {
    if bytes.len() > max_bytes {
        return Err(SvgProblem::TooHeavy(max_bytes));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| SvgProblem::Format)?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err(SvgProblem::Format);
    }
    let lower = text.to_ascii_lowercase();
    let root = body(&lower).ok_or(SvgProblem::Format)?;
    if !lower.contains("</svg>") {
        return Err(SvgProblem::Format);
    }
    if !encoding_is_safe(&lower) || root.contains("<?") {
        return Err(SvgProblem::Unsafe);
    }
    let decoded = without_references(&lower).to_ascii_lowercase();
    let plain = without_escapes(&decoded).to_ascii_lowercase();
    if is_unsafe(&lower) || is_unsafe(&decoded) || is_unsafe(&plain) {
        return Err(SvgProblem::Unsafe);
    }
    Ok(())
}

pub fn with_svg_namespace(svg: &str) -> Cow<'_, str> {
    let lower = svg.to_ascii_lowercase();
    let Some(body) = body(&lower) else {
        return Cow::Borrowed(svg);
    };
    let start = lower.len() - body.len();
    let head_end = body.find('>').unwrap_or(body.len());
    if values(&body[..head_end], "xmlns").next().is_some() {
        return Cow::Borrowed(svg);
    }
    let insert = start + "<svg".len();
    Cow::Owned(format!(
        "{} xmlns=\"{SVG_NS}\"{}",
        &svg[..insert],
        &svg[insert..]
    ))
}

pub fn safe_svg(bytes: &[u8], max_bytes: usize) -> Result<Vec<u8>, SvgProblem> {
    check_svg(bytes, max_bytes)?;
    let text = std::str::from_utf8(bytes).map_err(|_| SvgProblem::Format)?;
    let fixed = with_svg_namespace(text).into_owned().into_bytes();
    check_svg(&fixed, max_bytes.saturating_add(64))?;
    Ok(fixed)
}

fn attribute<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.match_indices(name).find_map(|(at, _)| {
        if !head[..at].ends_with(|c: char| c.is_ascii_whitespace()) {
            return None;
        }
        let value = head[at + name.len()..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        value[1..].split_once(quote).map(|(value, _)| value)
    })
}

fn side(value: f64) -> Option<u32> {
    let rounded = value.round();
    (value.is_finite() && rounded >= 1.0 && rounded <= f64::from(u32::MAX))
        .then_some(rounded as u32)
}

pub fn svg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let lower = std::str::from_utf8(bytes).ok()?.to_ascii_lowercase();
    let root = body(&lower)?;
    let head = &root[..root.find('>')?];
    let length = |name: &str| {
        let value = attribute(head, name)?.trim();
        side(
            value
                .strip_suffix("px")
                .unwrap_or(value)
                .trim()
                .parse()
                .ok()?,
        )
    };
    if let (Some(width), Some(height)) = (length("width"), length("height")) {
        return Some((width, height));
    }
    let sides: Vec<f64> = attribute(head, "viewbox")?
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [_, _, width, height] = sides[..] else {
        return None;
    };
    Some((side(width)?, side(height)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: usize = 32 * 1024;

    fn verdict(svg: &str) -> Result<(), SvgProblem> {
        check_svg(svg.as_bytes(), MAX)
    }

    #[test]
    fn обычные_картинки_проходят() {
        for good in [
            r##"<?xml version="1.0" encoding="UTF-8"?><!-- logo --><svg width="50" height="50" viewBox="0 0 50 50"><defs><linearGradient id="g"/></defs><path fill="url(#g)" d="M0 0h50v50z"/><use href="#g"/></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><defs><path id="p" d="M0 0h1v1z"/></defs><use xlink:href="#p"/></svg>"##,
            r#"<svg xmlns='http://www.w3.org/2000/svg'><style><![CDATA[.a{fill:#fff;font-family:"\41 rial"}]]></style><path class="a" d="M0 0"/></svg>"#,
            r#"<svg><image href="data:image/png;base64,iVBORw0KGgo="/><text>Q&amp;A &#169; тариф</text></svg>"#,
            r#"<svg><circle r="1"><animate attributeName="r" values="1;5" dur="1s"/></circle></svg>"#,
        ] {
            assert_eq!(verdict(good), Ok(()), "{good}");
        }
    }

    #[test]
    fn скрипты_обработчики_и_чужое_содержимое_не_проходят() {
        for bad in [
            r#"<svg><script>alert(1)</script></svg>"#,
            r#"<svg><SCRIPT/></svg>"#,
            r#"<svg onload="alert(1)"><path/></svg>"#,
            "<svg\nonload\n=\n'alert(1)'><path/></svg>",
            r#"<svg><a href="javascript:alert(1)"><path/></a></svg>"#,
            r#"<svg><path style="fill:&#0000000000000000000117;rl(https://evil.example/a)"/></svg>"#,
            r#"<svg><a href="&#106;avascript:alert(1)"><path/></a></svg>"#,
            r##"<svg><a href="#"><set attributeName="href" to="&#x6A;avascript:alert(1)"/></a></svg>"##,
            r##"<svg><a href="#"><animate attributeName="xlink:href" values="#;/x"/></a></svg>"##,
            r#"<svg><set attributeName="onclick" to="alert(1)"/></svg>"#,
            r#"<svg><foreignObject><div/></foreignObject></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/2000/svg"><x:script>alert(1)</x:script></svg>"#,
            r#"<svg xmlns:h="http://www.w3.org/1999/xhtml"><h:iframe src="https://evil.example"/></svg>"#,
            r#"<svg><g xmlns="http://www.w3.org/1999/xhtml"><img src="https://evil.example/x.png"/></g></svg>"#,
            r#"<svg><g xmlns="&#104;ttp://www.w3.org/1999/xhtml"><form/></g></svg>"#,
            r##"<?xml version="1.0"?><?xml-stylesheet type="text/xsl" href="#x"?><svg></svg>"##,
            r##"<svg><?xml-stylesheet type="text/css" href="#x"?></svg>"##,
            "<?xml version=\"1.0\" encoding=\"iso-2022-jp\"?><svg></svg>",
            "<?xml version=\"1.0\" encoding=\"utf-7\"?><svg></svg>",
        ] {
            assert!(verdict(bad).is_err(), "{bad}");
        }
        assert_eq!(
            verdict("<svg><scr\u{1b}(Bipt>alert(1)</script></svg>"),
            Err(SvgProblem::Format)
        );
    }

    #[test]
    fn внешние_адреса_не_проходят_даже_спрятанные() {
        for bad in [
            r#"<svg><image href="https://evil.example/x.png"/></svg>"#,
            r#"<svg><image xlink:href = '//evil.example/x.png'/></svg>"#,
            r#"<svg><use href="/other.svg#a"/></svg>"#,
            r#"<svg><use href="data:image/svg+xml,%3Csvg/%3E#a"/></svg>"#,
            r#"<svg><path style="fill:url(https://evil.example/a)"/></svg>"#,
            r#"<svg><path style="fill:&#117;rl(https://evil.example/a)"/></svg>"#,
            r#"<svg><style>.a{fill:u\72l(https://evil.example/a)}</style></svg>"#,
            r#"<svg><style>.a{fill:\75 rl(https://evil.example/a)}</style></svg>"#,
            r#"<svg><style>@\69mport "https://evil.example/a.css";</style></svg>"#,
            r#"<svg><style>@im&#112;ort "https://evil.example/a.css";</style></svg>"#,
            r#"<svg><style>.a{background:image-set("https://evil.example/a" 1x)}</style></svg>"#,
            r##"<svg xml:base="https://evil.example/"><use href="#a"/></svg>"##,
        ] {
            assert_eq!(verdict(bad), Err(SvgProblem::Unsafe), "{bad}");
        }
    }

    #[test]
    fn сущности_и_doctype_не_проходят() {
        let bomb =
            r#"<!DOCTYPE svg [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;">]><svg><text>&b;</text></svg>"#;
        assert!(verdict(bomb).is_err());
        let file = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg><text>&x;</text></svg>"#;
        assert!(verdict(file).is_err());
        assert!(verdict("<svg><!DOCTYPE x><path/></svg>").is_err());
    }

    #[test]
    fn не_svg_и_слишком_тяжёлые_файлы_не_проходят() {
        assert_eq!(verdict("<html><svg></svg></html>"), Err(SvgProblem::Format));
        assert_eq!(verdict("<svgfoo></svgfoo>"), Err(SvgProblem::Format));
        assert_eq!(check_svg(&[0xff, 0xfe], MAX), Err(SvgProblem::Format));
        assert_eq!(check_svg(b"", MAX), Err(SvgProblem::Format));
        let heavy = format!("<svg>{}</svg>", " ".repeat(MAX));
        assert_eq!(verdict(&heavy), Err(SvgProblem::TooHeavy(MAX)));
        assert_eq!(
            SvgProblem::TooHeavy(MAX).sentence(),
            "Файл SVG тяжелее 32 КБ"
        );
        for tail in ["&", "&#", "&#x", "\\", "\\7", "&#x110000;", "&я;"] {
            assert_eq!(verdict(&format!("<svg></svg>{tail}")), Ok(()), "{tail}");
        }
    }

    #[test]
    fn пространство_имён_добавляется_один_раз() {
        let fixed = safe_svg(br#"<svg width="5"><path/></svg>"#, MAX).unwrap();
        assert_eq!(
            fixed,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="5"><path/></svg>"#
        );
        assert_eq!(safe_svg(&fixed, MAX).unwrap(), fixed);
    }

    #[test]
    fn размер_берётся_из_атрибутов_или_viewbox() {
        let size = |svg: &str| svg_size(svg.as_bytes());
        assert_eq!(
            size(r#"<svg width="24px" height="16.4" viewBox="0 0 1 1"></svg>"#),
            Some((24, 16))
        );
        assert_eq!(
            size(
                "<svg stroke-width='2' width='100%' height='100%' viewBox='0,0 1200 , 400'></svg>"
            ),
            Some((1200, 400))
        );
        assert_eq!(size("<svg></svg>"), None);
        assert_eq!(size(r#"<svg viewBox="0 0 0 10"></svg>"#), None);
        assert_eq!(size(r#"<svg viewBox="0 0 NaN inf"></svg>"#), None);
    }
}
