use super::html::{Attr, Token, decode, line_at, tokens};
use super::{LINK_MAX, at_line};
use crate::own_site::content_type;
use crate::theme::Problem;

const FRAMES: [&str; 8] = [
    "iframe", "frame", "frameset", "object", "embed", "applet", "base", "portal",
];
const PLAIN_RELS: [&str; 9] = [
    "canonical",
    "alternate",
    "author",
    "license",
    "me",
    "help",
    "next",
    "prev",
    "search",
];
const SHOWN: usize = 80;
const PAGE_PROBLEMS_MAX: usize = 200;

fn squeezed(url: &str) -> String {
    decode(url)
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        .collect::<String>()
        .trim()
        .replace('\\', "/")
}

fn scheme(url: &str) -> Option<String> {
    let (name, _) = url.split_once(':')?;
    (name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then(|| name.to_ascii_lowercase())
}

fn foreign(url: &str) -> bool {
    let url = squeezed(url);
    url.starts_with("//") || scheme(&url).is_some_and(|scheme| scheme != "data")
}

fn runs(url: &str) -> bool {
    scheme(&squeezed(url))
        .is_some_and(|scheme| matches!(scheme.as_str(), "javascript" | "vbscript" | "data"))
}

fn shown(url: &str) -> String {
    let clean = squeezed(url);
    if clean.chars().count() > SHOWN {
        format!("{}…", clean.chars().take(SHOWN).collect::<String>())
    } else {
        clean
    }
}

fn outside(url: &str) -> String {
    format!(
        "«{}» с другого сайта. Положите файл в архив и укажите путь к нему",
        shown(url)
    )
}

fn style_links(css: &str) -> Vec<(usize, String)> {
    let mut clean = css.as_bytes().to_vec();
    let mut at = 0;
    while let Some(open) = css[at..].find("/*").map(|found| at + found) {
        let end = css[open + 2..]
            .find("*/")
            .map_or(css.len(), |found| open + 2 + found + 2);
        clean[open..end].fill(b' ');
        at = end;
    }
    let clean = String::from_utf8_lossy(&clean).into_owned();
    let lower = clean.to_ascii_lowercase();
    let mut out = Vec::new();
    for word in ["url(", "@import"] {
        for (found, _) in lower.match_indices(word) {
            let rest = &clean[found + word.len()..];
            let rest = rest.trim_start();
            let value = match rest.chars().next() {
                Some(quote @ ('"' | '\'')) => rest[1..].split(quote).next(),
                _ => rest
                    .split(|c: char| c == ')' || c == ';' || c.is_whitespace())
                    .next(),
            };
            if let Some(value) = value
                .filter(|value| !value.to_ascii_lowercase().starts_with("url(") && foreign(value))
            {
                out.push((found, value.to_string()));
            }
        }
    }
    out.sort();
    out
}

fn page(file: &str, source: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    let list = tokens(source);
    for (index, token) in list.iter().enumerate() {
        let Token::Open {
            name, attrs, range, ..
        } = token
        else {
            continue;
        };
        if out.len() >= PAGE_PROBLEMS_MAX {
            break;
        }
        let mut fail = |at: usize, text: String| out.push(at_line(file, line_at(source, at), text));
        let value = |attr: &Attr| &source[attr.value.clone()];
        let get = |wanted: &str| {
            attrs
                .iter()
                .find(|attr| attr.name == wanted)
                .map(|attr| value(attr).trim())
        };
        if name == "script" {
            let data = get("type").is_some_and(|kind| {
                matches!(
                    kind.to_ascii_lowercase().as_str(),
                    "application/ld+json" | "application/json"
                )
            });
            if !data {
                fail(
                    range.start,
                    "скрипты на странице с полями не работают, уберите <script>".to_string(),
                );
            }
            continue;
        }
        if FRAMES.contains(&name.as_str()) {
            fail(range.start, format!("<{name}> на странице с полями нельзя"));
            continue;
        }
        if name == "meta" && get("http-equiv").is_some_and(|v| v.eq_ignore_ascii_case("refresh")) {
            fail(
                range.start,
                "переадресация через <meta> не разрешена".to_string(),
            );
        }
        if name == "style"
            && let Some(Token::Text(text)) = list.get(index + 1)
        {
            for (at, url) in style_links(&source[text.clone()]) {
                fail(text.start + at, outside(&url));
            }
        }
        let quiet_link = name == "link"
            && get("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .all(|word| PLAIN_RELS.contains(&word.to_ascii_lowercase().as_str()))
            });
        let anchor = name == "a" || name == "area";
        for attr in attrs {
            let text = value(attr);
            let at = attr.raw.start;
            match attr.name.as_str() {
                event if event.starts_with("on") && event.len() > 2 => {
                    fail(at, format!("{event}: скрипты в атрибутах не работают"));
                }
                "style" => {
                    for (_, url) in style_links(&decode(text)) {
                        fail(at, outside(&url));
                    }
                }
                "href" | "xlink:href" if anchor => {
                    if runs(text) {
                        fail(at, format!("ссылка «{}» запускает скрипт", shown(text)));
                    }
                }
                "href" | "xlink:href" if !quiet_link && foreign(text) => fail(at, outside(text)),
                "src" | "poster" | "background" | "data" if foreign(text) => {
                    fail(at, outside(text));
                }
                "action" | "formaction" if foreign(text) => {
                    fail(
                        at,
                        format!("форма уходит на другой сайт: «{}»", shown(text)),
                    );
                }
                "srcset" | "imagesrcset" => {
                    if let Some(url) = text
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .find(|part| part.starts_with("//") || part.contains("://"))
                    {
                        fail(at, outside(url));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

pub fn unsafe_places(path: &str, bytes: &[u8]) -> Vec<Problem> {
    let text = || String::from_utf8_lossy(bytes);
    match content_type(path) {
        "text/javascript" | "application/wasm" => vec![Problem::file(
            path,
            "скрипты на сайте с полями не работают, уберите файл из архива",
        )],
        "text/html" | "image/svg+xml" => page(path, &text()),
        "text/css" => {
            let source = text();
            style_links(&source)
                .into_iter()
                .map(|(at, url)| at_line(path, line_at(&source, at), outside(&url)))
                .collect()
        }
        _ => Vec::new(),
    }
}

pub fn link_problem(url: &str) -> Option<&'static str> {
    const FORMS: &str = "ссылка начинается с https://, tg://, mailto:, / или #";
    if url.is_empty() {
        return Some("укажите ссылку");
    }
    if url.chars().count() > LINK_MAX {
        return Some("ссылка длиннее 500 знаков");
    }
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"' | '<' | '>'))
    {
        return Some("в ссылке не должно быть пробелов, кавычек и знаков \\ < >");
    }
    if url.starts_with('#') || (url.starts_with('/') && !url.starts_with("//")) {
        return None;
    }
    let good =
        url.split_once(':')
            .is_some_and(|(name, rest)| match name.to_ascii_lowercase().as_str() {
                "https" => rest
                    .strip_prefix("//")
                    .is_some_and(|host| !host.is_empty() && !host.starts_with(['/', '?', '#'])),
                "tg" => rest.starts_with("//") && rest.len() > 2,
                "mailto" => rest.contains('@'),
                _ => false,
            });
    (!good).then_some(FORMS)
}
