#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Pre,
    Link,
    Quote,
    Spoiler,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Text(String),
    Open(Tag, Option<String>),
    Close(Tag),
}

fn tag_of(name: &str) -> Tag {
    match name {
        "b" | "strong" => Tag::Bold,
        "i" | "em" => Tag::Italic,
        "u" | "ins" => Tag::Underline,
        "s" | "strike" | "del" => Tag::Strike,
        "code" => Tag::Code,
        "pre" => Tag::Pre,
        "a" => Tag::Link,
        "blockquote" => Tag::Quote,
        "tg-spoiler" => Tag::Spoiler,
        _ => Tag::Other,
    }
}

fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..end];
        let ch = match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(ch) => {
                out.push(ch);
                rest = &tail[end + 1..];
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

fn href(attrs: &str) -> Option<String> {
    let at = attrs.find("href=")?;
    let value = &attrs[at + 5..];
    let quote = value.chars().next()?;
    let inner = if quote == '"' || quote == '\'' {
        let body = &value[1..];
        &body[..body.find(quote)?]
    } else {
        value.split_whitespace().next()?
    };
    Some(decode(inner))
}

fn tokens(html: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find('>') else {
            text.push_str(tail);
            rest = "";
            break;
        };
        let inner = tail[1..end].trim();
        let closing = inner.starts_with('/');
        let body = inner.trim_start_matches('/').trim_end_matches('/').trim();
        let name: String = body
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() {
            text.push_str(&tail[..=end]);
            rest = &tail[end + 1..];
            continue;
        }
        if !text.is_empty() {
            out.push(Token::Text(decode(&text)));
            text.clear();
        }
        if name == "br" {
            out.push(Token::Text("\n".into()));
        } else {
            let tag = tag_of(&name);
            if closing {
                out.push(Token::Close(tag));
            } else {
                let link = (tag == Tag::Link).then(|| href(body)).flatten();
                out.push(Token::Open(tag, link));
            }
        }
        rest = &tail[end + 1..];
    }
    text.push_str(rest);
    if !text.is_empty() {
        out.push(Token::Text(decode(&text)));
    }
    out
}

fn web_link(url: Option<&String>) -> Option<&str> {
    url.map(String::as_str)
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
}

pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut links: Vec<Option<String>> = Vec::new();
    let mut label = String::new();
    for token in tokens(html) {
        match token {
            Token::Text(text) => {
                if links.is_empty() {
                    out.push_str(&text);
                } else {
                    label.push_str(&text);
                }
            }
            Token::Open(Tag::Link, url) => {
                links.push(url);
                label.clear();
            }
            Token::Close(Tag::Link) => {
                let url = links.pop().flatten();
                out.push_str(&label);
                if let Some(url) = web_link(url.as_ref())
                    && url != label.trim()
                {
                    out.push_str(" (");
                    out.push_str(url);
                    out.push(')');
                }
                label.clear();
            }
            _ => {}
        }
    }
    if !label.is_empty() {
        out.push_str(&label);
    }
    tidy(&out)
}

fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut out = String::new();
    let mut blank = 0;
    for line in lines {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 || out.is_empty() {
                continue;
            }
        } else {
            blank = 0;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.trim_end().to_string()
}

pub fn first_line(html: &str) -> String {
    plain(html)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn discord_escape(text: &str, line_start: &mut bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if ch == '\n' {
            out.push('\n');
            *line_start = true;
            continue;
        }
        let special = matches!(
            ch,
            '\\' | '*' | '_' | '~' | '`' | '|' | '[' | ']' | '(' | ')' | '<' | '@'
        ) || (*line_start && matches!(ch, '>' | '#' | '-'));
        if special {
            out.push('\\');
        }
        out.push(ch);
        if !ch.is_whitespace() {
            *line_start = false;
        }
    }
    out
}

fn quote_lines(text: &str) -> String {
    text.lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn discord(html: &str) -> String {
    let mut out = String::new();
    let mut stack: Vec<(Tag, Option<String>, String)> = Vec::new();
    let mut line_start = true;
    let mut code = 0usize;
    for token in tokens(html) {
        let target = match stack.last_mut() {
            Some((_, _, buf)) => buf,
            None => &mut out,
        };
        match token {
            Token::Text(text) if code > 0 => target.push_str(&text.replace('`', "ʼ")),
            Token::Text(text) => target.push_str(&discord_escape(&text, &mut line_start)),
            Token::Open(tag, url) => {
                if matches!(tag, Tag::Code | Tag::Pre) {
                    code += 1;
                }
                stack.push((tag, url, String::new()));
            }
            Token::Close(tag) => {
                let Some(at) = stack.iter().rposition(|(open, _, _)| *open == tag) else {
                    continue;
                };
                while stack.len() > at + 1 {
                    let (_, _, inner) = stack.pop().unwrap_or((Tag::Other, None, String::new()));
                    if let Some((_, _, parent)) = stack.last_mut() {
                        parent.push_str(&inner);
                    }
                }
                let (tag, url, inner) = stack.pop().unwrap_or((Tag::Other, None, String::new()));
                if matches!(tag, Tag::Code | Tag::Pre) {
                    code = code.saturating_sub(1);
                }
                let piece = match tag {
                    Tag::Bold if !inner.trim().is_empty() => format!("**{inner}**"),
                    Tag::Italic if !inner.trim().is_empty() => format!("*{inner}*"),
                    Tag::Underline if !inner.trim().is_empty() => format!("__{inner}__"),
                    Tag::Strike if !inner.trim().is_empty() => format!("~~{inner}~~"),
                    Tag::Spoiler if !inner.trim().is_empty() => format!("||{inner}||"),
                    Tag::Code => format!("`{inner}`"),
                    Tag::Pre => format!("```\n{}\n```", inner.trim_matches('\n')),
                    Tag::Quote => {
                        line_start = true;
                        format!("{}\n", quote_lines(inner.trim_matches('\n')))
                    }
                    Tag::Link => match web_link(url.as_ref()) {
                        Some(url) => format!("[{inner}]({})", url.replace(')', "%29")),
                        None => inner,
                    },
                    _ => inner,
                };
                match stack.last_mut() {
                    Some((_, _, parent)) => parent.push_str(&piece),
                    None => out.push_str(&piece),
                }
            }
        }
    }
    while let Some((_, _, inner)) = stack.pop() {
        match stack.last_mut() {
            Some((_, _, parent)) => parent.push_str(&inner),
            None => out.push_str(&inner),
        }
    }
    tidy(&out)
}

fn slack_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn slack(html: &str) -> String {
    let mut out = String::new();
    let mut stack: Vec<(Tag, Option<String>, String)> = Vec::new();
    for token in tokens(html) {
        let target = match stack.last_mut() {
            Some((_, _, buf)) => buf,
            None => &mut out,
        };
        match token {
            Token::Text(text) => target.push_str(&slack_escape(&text)),
            Token::Open(tag, url) => stack.push((tag, url, String::new())),
            Token::Close(tag) => {
                let Some(at) = stack.iter().rposition(|(open, _, _)| *open == tag) else {
                    continue;
                };
                while stack.len() > at + 1 {
                    let (_, _, inner) = stack.pop().unwrap_or((Tag::Other, None, String::new()));
                    if let Some((_, _, parent)) = stack.last_mut() {
                        parent.push_str(&inner);
                    }
                }
                let (tag, url, inner) = stack.pop().unwrap_or((Tag::Other, None, String::new()));
                let piece = match tag {
                    Tag::Bold => wrap(&inner, "*"),
                    Tag::Italic => wrap(&inner, "_"),
                    Tag::Strike => wrap(&inner, "~"),
                    Tag::Code => wrap(&inner, "`"),
                    Tag::Pre => format!("```{}```", inner.trim_matches('\n')),
                    Tag::Quote => format!("{}\n", quote_lines(inner.trim_matches('\n'))),
                    Tag::Link => match web_link(url.as_ref()) {
                        Some(url) => {
                            let label = inner.replace('|', "¦");
                            format!("<{}|{label}>", url.replace('|', "%7C").replace('>', "%3E"))
                        }
                        None => inner,
                    },
                    _ => inner,
                };
                match stack.last_mut() {
                    Some((_, _, parent)) => parent.push_str(&piece),
                    None => out.push_str(&piece),
                }
            }
        }
    }
    while let Some((_, _, inner)) = stack.pop() {
        match stack.last_mut() {
            Some((_, _, parent)) => parent.push_str(&inner),
            None => out.push_str(&inner),
        }
    }
    tidy(&out)
}

fn wrap(inner: &str, mark: &str) -> String {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return inner.to_string();
    }
    let lead = &inner[..inner.len() - inner.trim_start().len()];
    let trail = &inner[inner.trim_end().len()..];
    format!("{lead}{mark}{trimmed}{mark}{trail}")
}

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn email(html: &str) -> String {
    let mut out = String::new();
    let mut open: Vec<(Tag, bool)> = Vec::new();
    let mut pre = 0usize;
    for token in tokens(html) {
        match token {
            Token::Text(text) => {
                let safe = escape_html(&text);
                if pre > 0 {
                    out.push_str(&safe);
                } else {
                    out.push_str(&safe.replace('\n', "<br>\n"));
                }
            }
            Token::Open(tag, url) => {
                let (piece, shown) = match tag {
                    Tag::Bold => ("<b>".to_string(), true),
                    Tag::Italic => ("<i>".to_string(), true),
                    Tag::Underline => ("<u>".to_string(), true),
                    Tag::Strike => ("<s>".to_string(), true),
                    Tag::Code => ("<code>".to_string(), true),
                    Tag::Pre => {
                        pre += 1;
                        ("<pre style=\"white-space:pre-wrap\">".to_string(), true)
                    }
                    Tag::Quote => (
                        "<blockquote style=\"margin:4px 0 4px 12px;color:#555\">".to_string(),
                        true,
                    ),
                    Tag::Link => match web_link(url.as_ref()) {
                        Some(url) => (format!("<a href=\"{}\">", escape_html(url)), true),
                        None => (String::new(), false),
                    },
                    Tag::Spoiler | Tag::Other => (String::new(), false),
                };
                out.push_str(&piece);
                open.push((tag, shown));
            }
            Token::Close(tag) => {
                let Some(at) = open.iter().rposition(|(t, _)| *t == tag) else {
                    continue;
                };
                while open.len() > at {
                    let Some((tag, shown)) = open.pop() else {
                        break;
                    };
                    if tag == Tag::Pre {
                        pre = pre.saturating_sub(1);
                    }
                    if shown {
                        out.push_str(closing(tag));
                    }
                }
            }
        }
    }
    while let Some((tag, shown)) = open.pop() {
        if shown {
            out.push_str(closing(tag));
        }
    }
    out
}

fn closing(tag: Tag) -> &'static str {
    match tag {
        Tag::Bold => "</b>",
        Tag::Italic => "</i>",
        Tag::Underline => "</u>",
        Tag::Strike => "</s>",
        Tag::Code => "</code>",
        Tag::Pre => "</pre>",
        Tag::Quote => "</blockquote>",
        Tag::Link => "</a>",
        Tag::Spoiler | Tag::Other => "",
    }
}

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
