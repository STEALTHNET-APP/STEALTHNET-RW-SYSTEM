use std::ops::Range;

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
const RAW: [&str; 8] = [
    "script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes",
];
const ENTITIES: [(&str, char); 38] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("ensp", '\u{2002}'),
    ("emsp", '\u{2003}'),
    ("thinsp", '\u{2009}'),
    ("shy", '\u{ad}'),
    ("laquo", '«'),
    ("raquo", '»'),
    ("lsaquo", '‹'),
    ("rsaquo", '›'),
    ("ldquo", '“'),
    ("rdquo", '”'),
    ("bdquo", '„'),
    ("lsquo", '‘'),
    ("rsquo", '’'),
    ("sbquo", '‚'),
    ("ndash", '–'),
    ("mdash", '—'),
    ("minus", '−'),
    ("hellip", '…'),
    ("middot", '·'),
    ("bull", '•'),
    ("copy", '©'),
    ("reg", '®'),
    ("trade", '™'),
    ("deg", '°'),
    ("times", '×'),
    ("euro", '€'),
    ("pound", '£'),
    ("larr", '←'),
    ("rarr", '→'),
    ("uarr", '↑'),
    ("darr", '↓'),
    ("check", '✓'),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    pub name: String,
    pub value: Range<usize>,
    pub raw: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Text(Range<usize>),
    Open {
        name: String,
        attrs: Vec<Attr>,
        range: Range<usize>,
        closed: bool,
    },
    Close {
        name: String,
        range: Range<usize>,
    },
    Other(Range<usize>),
}

pub fn is_void(name: &str) -> bool {
    VOID.contains(&name)
}

pub fn line_at(source: &str, at: usize) -> usize {
    source.as_bytes()[..at.min(source.len())]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

fn until(bytes: &[u8], from: usize, stop: impl Fn(u8) -> bool) -> usize {
    bytes[from..]
        .iter()
        .position(|b| stop(*b))
        .map_or(bytes.len(), |at| from + at)
}

fn seek(source: &str, from: usize, needle: &str) -> Option<usize> {
    source[from..].find(needle).map(|at| from + at)
}

fn raw_end(source: &str, from: usize, name: &str) -> usize {
    let bytes = source.as_bytes();
    let mut at = from;
    while let Some(found) = seek(source, at, "</") {
        let end = found + 2 + name.len();
        if bytes
            .get(found + 2..end)
            .is_some_and(|word| word.eq_ignore_ascii_case(name.as_bytes()))
            && bytes
                .get(end)
                .is_none_or(|b| space(*b) || matches!(b, b'>' | b'/'))
        {
            return found;
        }
        at = found + 2;
    }
    source.len()
}

fn tag(source: &str, start: usize, name_at: usize) -> Option<(String, Vec<Attr>, usize, bool)> {
    let bytes = source.as_bytes();
    let name_end = until(bytes, name_at, |b| space(b) || matches!(b, b'/' | b'>'));
    let name = source[name_at..name_end].to_ascii_lowercase();
    let mut attrs: Vec<Attr> = Vec::new();
    let mut at = name_end;
    let mut closed = false;
    debug_assert!(start < name_at);
    loop {
        at = until(bytes, at, |b| !space(b));
        match bytes.get(at)? {
            b'>' => return Some((name, attrs, at + 1, closed)),
            b'/' => {
                closed = true;
                at += 1;
                continue;
            }
            _ => closed = false,
        }
        let from = at;
        let end = until(bytes, at + 1, |b| {
            space(b) || matches!(b, b'/' | b'>' | b'=')
        });
        let attribute = source[from..end].to_ascii_lowercase();
        let equals = until(bytes, end, |b| !space(b));
        let (value, stop) = if bytes.get(equals) == Some(&b'=') {
            let open = until(bytes, equals + 1, |b| !space(b));
            match *bytes.get(open)? {
                quote @ (b'"' | b'\'') => {
                    let close = until(bytes, open + 1, |b| b == quote);
                    bytes.get(close)?;
                    (open + 1..close, close + 1)
                }
                _ => {
                    let close = until(bytes, open, |b| space(b) || b == b'>');
                    (open..close, close)
                }
            }
        } else {
            (end..end, end)
        };
        if !attrs.iter().any(|attr| attr.name == attribute) {
            attrs.push(Attr {
                name: attribute,
                value,
                raw: from..stop,
            });
        }
        at = stop;
    }
}

pub fn tokens(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    let mut text = 0;
    let push_text = |out: &mut Vec<Token>, from: usize, to: usize| {
        if from < to {
            out.push(Token::Text(from..to));
        }
    };
    while let Some(open) = seek(source, at, "<") {
        let next = bytes.get(open + 1).copied().unwrap_or(b' ');
        let letter = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_alphabetic);
        if letter(open + 1) || (next == b'/' && letter(open + 2)) {
            let closing = next == b'/';
            let name_at = open + 1 + usize::from(closing);
            let Some((name, attrs, end, closed)) = tag(source, open, name_at) else {
                break;
            };
            push_text(&mut out, text, open);
            at = end;
            if closing {
                out.push(Token::Close {
                    name,
                    range: open..end,
                });
            } else {
                let raw = RAW.contains(&name.as_str());
                let stop = if raw {
                    raw_end(source, end, &name)
                } else {
                    end
                };
                out.push(Token::Open {
                    name,
                    attrs,
                    range: open..end,
                    closed,
                });
                push_text(&mut out, end, stop);
                at = stop;
            }
            text = at;
            continue;
        }
        if matches!(next, b'!' | b'?' | b'/') {
            let end = if source[open..].starts_with("<!--") {
                let body = open + 4;
                if source[body..].starts_with('>') {
                    body + 1
                } else if source[body..].starts_with("->") {
                    body + 2
                } else {
                    match (seek(source, body, "-->"), seek(source, body, "--!>")) {
                        (Some(plain), Some(odd)) if odd < plain => odd + 4,
                        (Some(plain), _) => plain + 3,
                        (None, Some(odd)) => odd + 4,
                        (None, None) => source.len(),
                    }
                }
            } else {
                seek(source, open, ">").map_or(source.len(), |at| at + 1)
            };
            push_text(&mut out, text, open);
            out.push(Token::Other(open..end));
            at = end;
            text = end;
            continue;
        }
        at = open + 1;
    }
    push_text(&mut out, text, source.len());
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| !c.is_control());
    }
    ENTITIES
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, c)| *c)
}

pub fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let found = rest
            .char_indices()
            .take(12)
            .find(|(_, c)| *c == ';')
            .and_then(|(end, _)| entity(&rest[1..end]).map(|c| (c, end + 1)));
        match found {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end..];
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

pub fn visible_text(raw: &str) -> String {
    raw.split('\u{1}')
        .map(|line| {
            decode(
                &line
                    .split(|c: char| c.is_ascii_whitespace())
                    .filter(|word| !word.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches('\n')
        .to_string()
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}
