use crate::bot_content::{attribute, tag_name};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Bold,
    Italic,
    Underline,
    Strike,
    Link,
    Other,
}

const INLINE: [(&str, Tag); 10] = [
    ("b", Tag::Bold),
    ("strong", Tag::Bold),
    ("i", Tag::Italic),
    ("em", Tag::Italic),
    ("u", Tag::Underline),
    ("ins", Tag::Underline),
    ("s", Tag::Strike),
    ("strike", Tag::Strike),
    ("del", Tag::Strike),
    ("a", Tag::Link),
];

const TELEGRAM: [&str; 6] = [
    "code",
    "pre",
    "blockquote",
    "tg-spoiler",
    "span",
    "tg-emoji",
];

const ALLOWED_HINT: &str = "можно <b>, <i>, <u>, <s> и <a href=\"https://…\">";

fn tag_of(name: &str) -> Option<Tag> {
    INLINE
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, tag)| *tag)
        .or_else(|| TELEGRAM.contains(&name).then_some(Tag::Other))
}

fn opening(tag: Tag, href: Option<&str>) -> String {
    match tag {
        Tag::Bold => "<b>".into(),
        Tag::Italic => "<i>".into(),
        Tag::Underline => "<u>".into(),
        Tag::Strike => "<s>".into(),
        Tag::Link => format!("<a href=\"{}\">", escape(href.unwrap_or_default(), true)),
        Tag::Other => String::new(),
    }
}

fn closing(tag: Tag) -> &'static str {
    match tag {
        Tag::Bold => "</b>",
        Tag::Italic => "</i>",
        Tag::Underline => "</u>",
        Tag::Strike => "</s>",
        Tag::Link => "</a>",
        Tag::Other => "",
    }
}

fn escape(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn entity(tail: &str) -> Option<(usize, String)> {
    let end = tail.find(';')?;
    let name = &tail[1..end];
    let decoded = match name {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex)
                    if (1..=6).contains(&hex.len())
                        && hex.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    u32::from_str_radix(hex, 16).ok()?
                }
                Some(_) => return None,
                None if (1..=7).contains(&number.len())
                    && number.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    number.parse().ok()?
                }
                None => return None,
            };
            char::from_u32(code)
                .filter(|_| code > 0)
                .map(String::from)
                .unwrap_or_default()
        }
    };
    Some((end + 1, decoded))
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        match entity(tail) {
            Some((len, decoded)) => {
                out.push_str(&decoded);
                rest = &tail[len..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn safe_link(href: Option<&str>) -> Option<String> {
    let value = decode(href?);
    let value = value.trim_matches(space);
    let lower = value.to_ascii_lowercase();
    let rest = ["https://", "http://", "tg://"]
        .iter()
        .find_map(|scheme| lower.starts_with(scheme).then(|| &value[scheme.len()..]))?;
    let clean = !rest.is_empty()
        && !rest
            .chars()
            .any(|c| space(c) || matches!(c, '"' | '\'' | '<' | '>'));
    clean.then(|| value.to_string())
}

fn foreign_tag(raw: &str) -> Option<String> {
    let mut rest = raw;
    while let Some(at) = rest.find('<') {
        let tail = &rest[at..];
        rest = &tail[1..];
        let Some(end) = tail.find('>') else {
            continue;
        };
        let inner = &tail[1..end];
        if inner.contains('<') {
            continue;
        }
        let body = inner.strip_prefix('/').unwrap_or(inner);
        if !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let name = tag_name(body);
        if !INLINE.iter().any(|(known, _)| *known == name) {
            return Some(name);
        }
    }
    None
}

struct Open {
    name: String,
    tag: Option<Tag>,
}

fn blocked(stack: &[Open], name: &str) -> bool {
    let inside = |tag: &str| stack.iter().any(|o| o.tag.is_some() && o.name == tag);
    inside("code")
        || (inside("pre") && name != "code")
        || (name == "a" && inside("a"))
        || (name == "blockquote" && inside("blockquote"))
}

fn walk(raw: &str) -> (String, Option<String>) {
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(text.len() + 16);
    let mut stack: Vec<Open> = Vec::new();
    let mut problem: Option<String> = None;
    let mut note = |next: String| {
        problem.get_or_insert(next);
    };
    let mut rest = text.as_str();
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&escape(&rest[..at], false));
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix('&') {
            match entity(tail) {
                Some((len, decoded)) => {
                    out.push_str(&escape(&decoded, false));
                    rest = &tail[len..];
                }
                None => {
                    out.push_str("&amp;");
                    rest = after;
                }
            }
            continue;
        }
        let end = tail.find('>');
        let inner = end.map_or("", |end| &tail[1..end]);
        let is_closing = inner.starts_with('/');
        let body = inner.strip_prefix('/').unwrap_or(inner);
        let name = tag_name(body);
        let known = tag_of(&name);
        let (Some(end), Some(tag)) = (end, known) else {
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        };
        if name.is_empty() || inner.contains('<') {
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        }
        rest = &tail[end + 1..];
        if is_closing {
            let Some(index) = stack.iter().rposition(|o| o.name == name) else {
                note(format!("лишний закрывающий тег </{name}>"));
                continue;
            };
            if index != stack.len() - 1 {
                note(format!("лишний закрывающий тег </{name}>"));
            }
            for open in stack.drain(index..).rev() {
                if let Some(tag) = open.tag {
                    out.push_str(closing(tag));
                }
            }
            continue;
        }
        let attrs = &body[name.len()..];
        let mut href = None;
        let mut kept = Some(tag);
        if tag == Tag::Link {
            href = safe_link(attribute(attrs, "href"));
            if href.is_none() {
                note("у ссылки должен быть адрес вида <a href=\"https://…\">текст</a>".into());
                kept = None;
            }
        }
        if kept.is_some() && blocked(&stack, &name) {
            kept = None;
        }
        if let Some(tag) = kept {
            out.push_str(&opening(tag, href.as_deref()));
        }
        stack.push(Open { name, tag: kept });
    }
    out.push_str(&escape(rest, false));
    if let Some(open) = stack.last() {
        note(format!("тег <{}> не закрыт", open.name));
    }
    for open in stack.drain(..).rev() {
        if let Some(tag) = open.tag {
            out.push_str(closing(tag));
        }
    }
    (out, problem)
}

pub fn problem(raw: &str) -> Option<String> {
    if let Some(name) = foreign_tag(raw) {
        return Some(format!("тег <{name}> здесь не работает: {ALLOWED_HINT}"));
    }
    walk(raw).1
}

pub fn html(raw: &str) -> String {
    walk(raw).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Case {
        text: String,
        html: String,
        problem: Option<String>,
    }

    #[test]
    fn строка_с_разметкой_разбирается_как_на_сайте() {
        let cases: Vec<Case> = serde_json::from_str(include_str!("landing_markup.json")).unwrap();
        assert!(cases.len() > 30);
        for case in cases {
            assert_eq!(html(&case.text), case.html, "{}", case.text);
            assert_eq!(problem(&case.text), case.problem, "{}", case.text);
        }
    }
}
