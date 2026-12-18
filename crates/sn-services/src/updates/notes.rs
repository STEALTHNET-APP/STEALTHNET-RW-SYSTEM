use super::{
    CheckFailure, Release, SOURCE_URL, clean_commit, clean_label, fetch, parse_json, parse_time,
};
use chrono::{DateTime, Utc};
use reqwest::header::ACCEPT;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const INSTALLED: &str = "Что меняется у установленных панелей";
pub const PAGE_MAX: u64 = 100;
const COMPARE: &str = "[Изменения в коде";
const LIST_LIMIT: usize = 4 * 1024 * 1024;
const BODY_MAX: usize = 64 * 1024;
const SECTIONS_MAX: usize = 40;
const ITEMS_MAX: usize = 12;
const ITEM_MAX: usize = 1000;
const TITLE_MAX: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteSection {
    pub title: Vec<Span>,
    #[serde(default)]
    pub installed: Vec<Vec<Span>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseNote {
    pub label: String,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub sections: Vec<NoteSection>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseNotes {
    #[serde(default)]
    pub latest: Option<Release>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub cut: Option<String>,
    #[serde(default)]
    pub releases: Vec<ReleaseNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotesView {
    pub since: String,
    pub releases: Vec<ReleaseNoteView>,
    pub more: bool,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleaseNoteView {
    pub label: String,
    pub url: String,
    pub published_at: Option<DateTime<Utc>>,
    pub sections: Vec<NoteSection>,
}

type Key = [u64; 3];

pub fn label_key(label: &str) -> Option<Key> {
    let mut parts = label.split('.').map(|part| part.parse::<u64>().ok());
    let key = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(key)
}

pub struct Range {
    since: String,
    since_key: Key,
    latest: Release,
    latest_key: Key,
}

impl Range {
    pub fn new(since: &str, latest: Release) -> Option<Range> {
        let since_key = label_key(since)?;
        let latest_key = label_key(&latest.label)?;
        (latest_key > since_key).then(|| Range {
            since: since.to_string(),
            since_key,
            latest,
            latest_key,
        })
    }

    pub fn per_page(&self) -> u64 {
        if self.latest_key[..2] != self.since_key[..2] {
            return PAGE_MAX;
        }
        (self.latest_key[2] - self.since_key[2] + 1).min(PAGE_MAX)
    }

    pub fn stored(&self, notes: &ReleaseNotes) -> bool {
        notes.complete
            && notes.latest.as_ref() == Some(&self.latest)
            && notes
                .since
                .as_deref()
                .and_then(label_key)
                .is_some_and(|key| key <= self.since_key)
    }
}

struct Entry {
    label: String,
    key: Key,
    commit: Option<String>,
    published_at: Option<DateTime<Utc>>,
    body: String,
}

pub struct Listing {
    entries: Vec<Entry>,
    full: bool,
}

impl Listing {
    fn oldest(&self) -> Option<&Entry> {
        self.entries.iter().min_by_key(|entry| entry.key)
    }

    pub fn covers(&self, label: &str) -> bool {
        if !self.full {
            return true;
        }
        match (label_key(label), self.oldest()) {
            (Some(key), Some(oldest)) => key >= oldest.key,
            _ => false,
        }
    }

    pub fn has(&self, release: &Release) -> bool {
        self.entries.iter().any(|entry| {
            entry.label == release.label && entry.commit.as_deref() == Some(release.commit.as_str())
        })
    }

    pub fn notes(&self, range: &Range) -> ReleaseNotes {
        let mut entries: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| entry.key > range.since_key && entry.key <= range.latest_key)
            .collect();
        entries.sort_by(|a, b| b.key.cmp(&a.key));
        entries.dedup_by_key(|entry| entry.key);
        ReleaseNotes {
            latest: Some(range.latest.clone()),
            since: Some(range.since.clone()),
            complete: self.has(&range.latest),
            cut: self
                .full
                .then(|| self.oldest().map(|entry| entry.label.clone()))
                .flatten(),
            releases: entries
                .into_iter()
                .map(|entry| ReleaseNote {
                    label: entry.label.clone(),
                    published_at: entry.published_at,
                    sections: parse_body(&entry.body),
                })
                .collect(),
        }
    }
}

pub async fn fetch_list(
    http: &reqwest::Client,
    base: &str,
    per_page: u64,
) -> Result<Listing, CheckFailure> {
    let url = format!(
        "{}/releases?per_page={per_page}",
        base.trim_end_matches('/')
    );
    let reply = fetch(
        || http.get(&url).header(ACCEPT, "application/vnd.github+json"),
        LIST_LIMIT,
    )
    .await?;
    if !reply.status.is_success() {
        return Err(CheckFailure::Unreachable(format!(
            "ответ {}",
            reply.status.as_u16()
        )));
    }
    let Value::Array(items) = parse_json(&reply.body)? else {
        return Err(CheckFailure::Invalid("ответ не список релизов".into()));
    };
    let full = u64::try_from(items.len()).unwrap_or(u64::MAX) >= per_page;
    let entries = items
        .iter()
        .filter(|item| item.get("draft").and_then(Value::as_bool) != Some(true))
        .filter_map(entry)
        .collect();
    Ok(Listing { entries, full })
}

fn entry(item: &Value) -> Option<Entry> {
    let label = item
        .get("tag_name")?
        .as_str()?
        .strip_prefix('v')
        .and_then(clean_label)?;
    Some(Entry {
        key: label_key(&label)?,
        label,
        commit: item
            .get("target_commitish")
            .and_then(Value::as_str)
            .and_then(clean_commit),
        published_at: item
            .get("published_at")
            .and_then(Value::as_str)
            .and_then(parse_time),
        body: item
            .get("body")
            .and_then(Value::as_str)
            .map(|body| body.chars().take(BODY_MAX).collect())
            .unwrap_or_default(),
    })
}

pub fn view(notes: &ReleaseNotes, current: Option<&str>, latest: &Release) -> Option<NotesView> {
    if notes.latest.as_ref() != Some(latest) {
        return None;
    }
    let current = current?;
    let current_key = label_key(current)?;
    let latest_key = label_key(&latest.label)?;
    if label_key(notes.since.as_deref()?)? > current_key {
        return None;
    }
    let releases: Vec<ReleaseNoteView> = notes
        .releases
        .iter()
        .filter(|release| {
            label_key(&release.label).is_some_and(|key| key > current_key && key <= latest_key)
        })
        .map(|release| ReleaseNoteView {
            label: release.label.clone(),
            url: format!("{SOURCE_URL}/releases/tag/v{}", release.label),
            published_at: release.published_at,
            sections: release.sections.clone(),
        })
        .collect();
    let more = notes
        .cut
        .as_deref()
        .and_then(label_key)
        .is_some_and(|key| key > current_key);
    (!releases.is_empty() || more).then(|| NotesView {
        since: current.to_string(),
        releases,
        more,
        url: format!("{SOURCE_URL}/releases"),
    })
}

pub fn parse_body(body: &str) -> Vec<NoteSection> {
    let text = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = text.split('\n').collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.last().is_some_and(|line| is_compare(line.trim())) {
        lines.pop();
    }
    let mut sections: Vec<NoteSection> = Vec::new();
    let mut inside = false;
    let mut item: Option<String> = None;
    for line in lines {
        if let Some((2, title)) = heading(line.trim_end()) {
            close(&mut sections, &mut item);
            if sections.len() == SECTIONS_MAX {
                break;
            }
            sections.push(NoteSection {
                title: spans(&clip(title, TITLE_MAX), true),
                installed: Vec::new(),
            });
            inside = false;
            continue;
        }
        if let Some((3..=6, title)) = heading(line.trim()) {
            close(&mut sections, &mut item);
            inside = title == INSTALLED;
            continue;
        }
        if !inside || is_picture(line) {
            continue;
        }
        let text = line.trim();
        if text.is_empty() {
            close(&mut sections, &mut item);
        } else if let Some(rest) = bullet(line) {
            close(&mut sections, &mut item);
            item = Some(rest.to_string());
        } else if let Some(open) = item.as_mut() {
            open.push(' ');
            open.push_str(text);
        } else {
            item = Some(text.to_string());
        }
    }
    close(&mut sections, &mut item);
    sections
}

fn close(sections: &mut [NoteSection], item: &mut Option<String>) {
    let Some(text) = item.take() else {
        return;
    };
    if let Some(section) = sections.last_mut()
        && section.installed.len() < ITEMS_MAX
    {
        let line = spans(&clip(&text, ITEM_MAX), false);
        if !line.is_empty() {
            section.installed.push(line);
        }
    }
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let rest = &line[level..];
    if level == 0 || !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let text = rest.trim();
    let open = text.trim_end_matches('#');
    if open.len() < text.len() && open.ends_with(char::is_whitespace) {
        return Some((level, open.trim_end()));
    }
    Some((level, text))
}

fn bullet(line: &str) -> Option<&str> {
    let rest = line.trim_start();
    let mut chars = rest.chars();
    if !matches!(chars.next()?, '-' | '*' | '+') {
        return None;
    }
    let after = chars.as_str();
    after.starts_with(char::is_whitespace).then(|| after.trim())
}

fn is_picture(line: &str) -> bool {
    let mut rest = line.trim();
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let Some(after) = rest.strip_prefix("![") else {
            return false;
        };
        let Some((alt, tail)) = after.split_once("](") else {
            return false;
        };
        let Some((url, next)) = tail.split_once(')') else {
            return false;
        };
        if alt.contains(['[', ']'])
            || url.is_empty()
            || url.contains(|c: char| c.is_whitespace() || c == '(')
        {
            return false;
        }
        rest = next.trim_start();
    }
    true
}

fn is_compare(line: &str) -> bool {
    let Some(rest) = line.strip_prefix(COMPARE) else {
        return false;
    };
    let Some((label, tail)) = rest.split_once("](") else {
        return false;
    };
    let Some(url) = tail.strip_suffix(')') else {
        return false;
    };
    !label.contains(']')
        && (url.starts_with("https://") || url.starts_with("http://"))
        && !url.contains(|c: char| c.is_whitespace() || c == '(' || c == ')')
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

enum Token {
    Text(String),
    Code(String),
    Link(String, String),
    Star,
}

fn spans(text: &str, title: bool) -> Vec<Span> {
    let mut parts = tokens(text);
    if title {
        parts.retain(|part| !matches!(part, Token::Star));
    } else if parts
        .iter()
        .filter(|part| matches!(part, Token::Star))
        .count()
        % 2
        == 1
        && let Some(last) = parts.iter().rposition(|part| matches!(part, Token::Star))
    {
        parts[last] = Token::Text("**".into());
    }
    let mut out = Vec::new();
    let mut bold = false;
    for part in parts {
        match part {
            Token::Star => bold = !bold,
            Token::Code(text) => push(
                &mut out,
                Span {
                    text,
                    code: true,
                    ..Span::default()
                },
            ),
            Token::Link(label, url) => {
                let shown: String = tokens(&label)
                    .into_iter()
                    .filter_map(|part| match part {
                        Token::Text(text) | Token::Code(text) => Some(text),
                        Token::Link(..) | Token::Star => None,
                    })
                    .collect();
                let text = if shown.is_empty() { url.clone() } else { shown };
                push(
                    &mut out,
                    Span {
                        text,
                        bold,
                        url: web(&url).then_some(url),
                        ..Span::default()
                    },
                );
            }
            Token::Text(text) => push(
                &mut out,
                Span {
                    text,
                    bold,
                    ..Span::default()
                },
            ),
        }
    }
    out
}

fn web(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

fn push(out: &mut Vec<Span>, span: Span) {
    if span.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && !last.code
        && !span.code
        && last.url.is_none()
        && span.url.is_none()
        && last.bold == span.bold
    {
        last.text.push_str(&span.text);
        return;
    }
    out.push(span);
}

fn tokens(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && chars.get(i + 1).is_some_and(char::is_ascii_punctuation) {
            plain.push(chars[i + 1]);
            i += 2;
            continue;
        }
        let token = if c == '`' {
            let end = run_end(&chars, i);
            let size = end - i;
            let Some(close) = closing(&chars, end, size) else {
                plain.extend(&chars[i..end]);
                i = end;
                continue;
            };
            let code = code_text(&chars[end..close]);
            i = close + size;
            Token::Code(code)
        } else if c == '['
            && let Some((label, url, next)) = link_at(&chars, i)
        {
            i = next;
            Token::Link(label, url)
        } else if c == '*' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            Token::Star
        } else {
            plain.push(c);
            i += 1;
            continue;
        };
        if !plain.is_empty() {
            out.push(Token::Text(std::mem::take(&mut plain)));
        }
        out.push(token);
    }
    if !plain.is_empty() {
        out.push(Token::Text(plain));
    }
    out
}

fn run_end(chars: &[char], from: usize) -> usize {
    chars[from..]
        .iter()
        .position(|c| *c != '`')
        .map_or(chars.len(), |n| from + n)
}

fn closing(chars: &[char], from: usize, size: usize) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '`' {
            let end = run_end(chars, i);
            if end - i == size {
                return Some(i);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

fn code_text(chars: &[char]) -> String {
    let text: String = chars
        .iter()
        .map(|c| if *c == '\n' { ' ' } else { *c })
        .collect();
    if text.chars().count() > 1
        && text.starts_with(' ')
        && text.ends_with(' ')
        && !text.trim().is_empty()
    {
        return text[1..text.len() - 1].to_string();
    }
    text
}

fn link_at(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let mut i = start + 1;
    loop {
        match chars.get(i)? {
            '[' => return None,
            ']' => break,
            '`' => i += chars[i + 1..].iter().position(|c| *c == '`')? + 2,
            _ => i += 1,
        }
    }
    if chars.get(i + 1) != Some(&'(') {
        return None;
    }
    let from = i + 2;
    let end = chars[from..]
        .iter()
        .position(|c| c.is_whitespace() || *c == '(' || *c == ')')
        .map_or(chars.len(), |n| from + n);
    if end == from || chars.get(end) != Some(&')') {
        return None;
    }
    Some((
        chars[start + 1..i].iter().collect(),
        chars[from..end].iter().collect(),
        end + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Span {
        Span {
            text: value.into(),
            ..Span::default()
        }
    }

    fn release(label: &str, commit: &str) -> Release {
        Release {
            label: label.into(),
            commit: commit.into(),
        }
    }

    const BODY: &str = "## Своя подпись к копии\n\n- В «Настройки → Резервные копии» появилась строка.\n- Подробнее — в руководстве: «[Подпись](https://github.com/x/y#подпись)».\n\n### Что меняется у установленных панелей\n\n- Пока подпись не изменили, копии приходят с прежней. Включать ничего не нужно.\n- Откат на 0.1.538 вернёт `{brand}` и **прежнюю** подпись.\n\n## Резервные копии считают живых клиентов\n\n- Пункт без раздела для панелей.\n\n### Админка\n\n- Этот подраздел в описание не идёт.\n\n## Третья заметка ##\n\n### Что меняется у установленных панелей\n\nОбычный абзац\nс продолжением.\n\n* Пункт со звёздочкой\n  и продолжением\n\n[Изменения в коде с v0.1.539](https://github.com/x/y/compare/v0.1.539...v0.1.542)\n";

    #[test]
    fn описание_релиза_разбирается_по_заметкам() {
        let sections = parse_body(BODY);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].title, vec![text("Своя подпись к копии")]);
        assert_eq!(
            sections[0].installed,
            vec![
                vec![text(
                    "Пока подпись не изменили, копии приходят с прежней. Включать ничего не нужно."
                )],
                vec![
                    text("Откат на 0.1.538 вернёт "),
                    Span {
                        text: "{brand}".into(),
                        code: true,
                        ..Span::default()
                    },
                    text(" и "),
                    Span {
                        text: "прежнюю".into(),
                        bold: true,
                        ..Span::default()
                    },
                    text(" подпись."),
                ],
            ]
        );
        assert_eq!(
            sections[1].title,
            vec![text("Резервные копии считают живых клиентов")]
        );
        assert!(sections[1].installed.is_empty());
        assert_eq!(sections[2].title, vec![text("Третья заметка")]);
        assert_eq!(
            sections[2].installed,
            vec![
                vec![text("Обычный абзац с продолжением.")],
                vec![text("Пункт со звёздочкой и продолжением")],
            ]
        );
    }

    #[test]
    fn разметка_строки_без_html() {
        assert_eq!(
            spans(
                "См. [руководство](https://example.com/a_(b)) и [`код`](https://e.com)",
                false
            ),
            vec![
                text("См. [руководство](https://example.com/a_(b)) и "),
                Span {
                    text: "код".into(),
                    url: Some("https://e.com".into()),
                    ..Span::default()
                },
            ]
        );
        assert_eq!(
            spans("[ссылка](javascript:alert(1)) [почта](mailto:a@b.c)", false),
            vec![text("[ссылка](javascript:alert(1)) почта")]
        );
        assert_eq!(
            spans("<b>не тег</b> \\*\\*буквально\\*\\* и ** одна", false),
            vec![text("<b>не тег</b> **буквально** и ** одна")]
        );
        assert_eq!(
            spans(
                "**жирная [ссылка](https://e.com)** и ``код с ` внутри``",
                false
            ),
            vec![
                Span {
                    text: "жирная ".into(),
                    bold: true,
                    ..Span::default()
                },
                Span {
                    text: "ссылка".into(),
                    bold: true,
                    url: Some("https://e.com".into()),
                    ..Span::default()
                },
                text(" и "),
                Span {
                    text: "код с ` внутри".into(),
                    code: true,
                    ..Span::default()
                },
            ]
        );
        assert_eq!(spans("**Заголовок**", true), vec![text("Заголовок")]);
        assert_eq!(spans("`не закрыт", false), vec![text("`не закрыт")]);
    }

    #[test]
    fn длинное_описание_обрезается() {
        let items: String = (0..20).map(|n| format!("- пункт {n}\n")).collect();
        let long = "я".repeat(ITEM_MAX + 5);
        let body = format!(
            "## Заметка\n\n### {INSTALLED}\n\n{items}\n## {}\n\n### {INSTALLED}\n\n- {long}\n",
            "з".repeat(300)
        );
        let sections = parse_body(&body);
        assert_eq!(sections[0].installed.len(), ITEMS_MAX);
        assert_eq!(sections[1].title[0].text.chars().count(), TITLE_MAX + 1);
        assert_eq!(
            sections[1].installed[0][0].text,
            format!("{}…", "я".repeat(ITEM_MAX))
        );
        let many: String = (0..50).map(|n| format!("## Заметка {n}\n")).collect();
        assert_eq!(parse_body(&many).len(), SECTIONS_MAX);
    }

    #[test]
    fn номера_версий_сравниваются_как_числа() {
        assert!(label_key("0.1.100") > label_key("0.1.99"));
        assert!(label_key("0.2.1") > label_key("0.1.999"));
        assert_eq!(label_key("0.1"), None);
        assert_eq!(label_key("0.1.2.3"), None);
        let range = Range::new("0.1.59", release("0.1.62", "c")).unwrap();
        assert_eq!(range.per_page(), 4);
        assert_eq!(
            Range::new("0.1.1", release("0.1.500", "c"))
                .unwrap()
                .per_page(),
            PAGE_MAX
        );
        assert_eq!(
            Range::new("0.1.59", release("0.2.60", "c"))
                .unwrap()
                .per_page(),
            PAGE_MAX
        );
        assert!(Range::new("0.1.62", release("0.1.62", "c")).is_none());
        assert!(Range::new("0.1.62", release("0.1.61", "c")).is_none());
    }

    fn stored() -> ReleaseNotes {
        let note = |label: &str| ReleaseNote {
            label: label.into(),
            published_at: None,
            sections: vec![NoteSection {
                title: vec![text(label)],
                installed: Vec::new(),
            }],
        };
        ReleaseNotes {
            latest: Some(release("0.1.62", "c")),
            since: Some("0.1.59".into()),
            complete: true,
            cut: None,
            releases: vec![note("0.1.62"), note("0.1.61"), note("0.1.60")],
        }
    }

    #[test]
    fn на_экране_только_версии_новее_установленной() {
        let notes = stored();
        let latest = release("0.1.62", "c");
        let shown = view(&notes, Some("0.1.59"), &latest).unwrap();
        assert_eq!(
            shown
                .releases
                .iter()
                .map(|r| r.label.as_str())
                .collect::<Vec<_>>(),
            ["0.1.62", "0.1.61", "0.1.60"]
        );
        assert_eq!(
            shown.releases[0].url,
            format!("{SOURCE_URL}/releases/tag/v0.1.62")
        );
        assert_eq!(shown.url, format!("{SOURCE_URL}/releases"));
        assert!(!shown.more);
        let later = view(&notes, Some("0.1.61"), &latest).unwrap();
        assert_eq!(later.releases.len(), 1);
        assert_eq!(later.since, "0.1.61");
        assert!(view(&notes, Some("0.1.58"), &latest).is_none());
        assert!(view(&notes, None, &latest).is_none());
        assert!(view(&notes, Some("0.1.59"), &release("0.1.63", "d")).is_none());
        assert!(view(&notes, Some("0.1.59"), &release("0.1.62", "d")).is_none());
        assert!(view(&notes, Some("0.1.62"), &latest).is_none());
        let cut = ReleaseNotes {
            cut: Some("0.1.61".into()),
            ..notes
        };
        assert!(view(&cut, Some("0.1.59"), &latest).unwrap().more);
        assert!(!view(&cut, Some("0.1.61"), &latest).unwrap().more);
    }

    #[test]
    fn сохранённые_описания_читаются_с_пропусками_и_пишутся_коротко() {
        let empty: ReleaseNotes = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, ReleaseNotes::default());
        let span = serde_json::to_value(text("слово")).unwrap();
        assert_eq!(span, serde_json::json!({ "text": "слово" }));
        let range = Range::new("0.1.59", release("0.1.62", "c")).unwrap();
        assert!(range.stored(&stored()));
        assert!(!range.stored(&ReleaseNotes {
            complete: false,
            ..stored()
        }));
        assert!(!range.stored(&ReleaseNotes {
            since: Some("0.1.60".into()),
            ..stored()
        }));
        assert!(!range.stored(&ReleaseNotes::default()));
    }
}
