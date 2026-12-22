use crate::own_site::content_type;
use crate::theme::Problem;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

mod html;
mod safety;

use html::{Attr, Token, line_at, tokens};
pub use safety::{link_problem, unsafe_places};

pub const NAMES: &str = "template.json";
pub const FIELDS_MAX: usize = 300;
pub const KEY_MAX: usize = 60;
pub const TEXT_MAX: usize = 2000;
pub const LINK_MAX: usize = 500;
pub const LABEL_MAX: usize = 60;
pub const VALUES_MAX_BYTES: usize = 200 * 1024;
pub const IMAGES: &str = "/api/public/own-site-image/";

const EDIT: &str = "data-edit";
const EDIT_LINK: &str = "data-edit-link";
const EDIT_IMAGE: &str = "data-edit-image";
const BLOCK: &str = "data-block";
const OTHER_BLOCK: &str = "other";
const NO_TEXT_IN: [&str; 6] = ["script", "style", "textarea", "iframe", "select", "svg"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Link,
    Image,
}

impl FieldKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Link => "link",
            FieldKind::Image => "image",
        }
    }

    const fn mark(self) -> &'static str {
        match self {
            FieldKind::Text => EDIT,
            FieldKind::Link => EDIT_LINK,
            FieldKind::Image => EDIT_IMAGE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Field {
    pub id: String,
    pub kind: FieldKind,
    pub key: String,
    pub name: String,
    pub original: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Block {
    pub key: String,
    pub name: String,
    pub page: String,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Template {
    pub blocks: Vec<Block>,
}

impl Template {
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.blocks.iter().flat_map(|block| &block.fields)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    kind: FieldKind,
    key: String,
    block: String,
    original: String,
    place: Place,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Text {
        inner: Range<usize>,
        plain: bool,
    },
    Attr {
        name: &'static str,
        at: Range<usize>,
        drop: Vec<Range<usize>>,
    },
}

pub fn field_id(kind: FieldKind, key: &str) -> String {
    format!("{}:{key}", kind.as_str())
}

fn good_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= KEY_MAX
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !key.starts_with('.')
        && !key.ends_with('.')
}

fn at_line(file: &str, line: usize, text: impl Into<String>) -> Problem {
    Problem {
        file: file.to_string(),
        place: Some(format!("строка {line}")),
        text: text.into(),
    }
}

fn find<'t>(attrs: &'t [Attr], name: &str) -> Option<&'t Attr> {
    attrs.iter().find(|attr| attr.name == name)
}

pub fn marked(source: &str) -> bool {
    source.to_ascii_lowercase().contains(EDIT)
        && tokens(source).iter().any(|token| match token {
            Token::Open { attrs, .. } => [EDIT, EDIT_LINK, EDIT_IMAGE]
                .iter()
                .any(|name| find(attrs, name).is_some()),
            _ => false,
        })
}

struct Scan<'s> {
    file: &'s str,
    source: &'s str,
    slots: Vec<Slot>,
    problems: Vec<Problem>,
}

impl Scan<'_> {
    fn fail(&mut self, at: usize, text: impl Into<String>) {
        let line = line_at(self.source, at);
        self.problems.push(at_line(self.file, line, text));
    }

    fn text(&mut self, list: &[Token], index: usize, name: &str) -> Option<(Range<usize>, String)> {
        let Some(Token::Open { range, .. }) = list.get(index) else {
            return None;
        };
        let start = range.end;
        if html::is_void(name) || NO_TEXT_IN.contains(&name) {
            self.fail(
                range.start,
                format!("data-edit нельзя поставить на <{name}>: в нём нет обычного текста"),
            );
            return None;
        }
        let mut raw = String::new();
        for token in &list[index + 1..] {
            match token {
                Token::Text(part) => raw.push_str(&self.source[part.clone()]),
                Token::Open { name: inner, .. } if inner == "br" => raw.push('\u{1}'),
                Token::Close { name: inner, range } if inner == name => {
                    return Some((start..range.start, html::visible_text(&raw)));
                }
                Token::Other(_) => {}
                Token::Open {
                    name: inner, range, ..
                }
                | Token::Close { name: inner, range } => {
                    self.fail(
                        range.start,
                        format!(
                            "внутри data-edit есть тег <{inner}>. Поставьте data-edit на элемент, где только текст"
                        ),
                    );
                    return None;
                }
            }
        }
        self.fail(
            range.start,
            format!("у <{name}> с data-edit нет закрывающего тега"),
        );
        None
    }

    fn slot(
        &mut self,
        list: &[Token],
        index: usize,
        kind: FieldKind,
        block: Option<&str>,
        in_picture: bool,
    ) {
        let Some(Token::Open {
            name, attrs, range, ..
        }) = list.get(index)
        else {
            return;
        };
        let Some(mark) = find(attrs, kind.mark()) else {
            return;
        };
        let value = |attr: &Attr| self.source[attr.value.clone()].trim().to_string();
        let mut key = value(mark);
        if key.is_empty()
            && kind != FieldKind::Text
            && let Some(shared) = find(attrs, EDIT)
        {
            key = value(shared);
        }
        if !good_key(&key) {
            self.fail(
                range.start,
                format!(
                    "{}: имя поля из латинских букв, цифр, точек и дефисов, до {KEY_MAX} знаков, например hero.title",
                    kind.mark()
                ),
            );
            return;
        }
        let (place, original) = match kind {
            FieldKind::Text => {
                let Some((inner, original)) = self.text(list, index, name) else {
                    return;
                };
                let plain = name == "title" || name == "option";
                (Place::Text { inner, plain }, original)
            }
            FieldKind::Link | FieldKind::Image => {
                let (tag, attribute, extra): (&str, &'static str, &[&str]) =
                    if kind == FieldKind::Link {
                        ("a", "href", &[])
                    } else {
                        ("img", "src", &["srcset", "sizes"])
                    };
                if name != tag {
                    self.fail(
                        range.start,
                        format!("{} ставится только на <{tag}>", kind.mark()),
                    );
                    return;
                }
                if in_picture {
                    self.fail(
                        range.start,
                        "data-edit-image не работает внутри <picture>: оставьте один <img>",
                    );
                    return;
                }
                let found = find(attrs, attribute);
                let after_name = range.start + 1 + name.len();
                (
                    Place::Attr {
                        name: attribute,
                        at: found.map_or(after_name..after_name, |attr| attr.raw.clone()),
                        drop: extra
                            .iter()
                            .filter_map(|name| find(attrs, name))
                            .map(|attr| attr.raw.clone())
                            .collect(),
                    },
                    found
                        .map(|attr| {
                            html::decode(&self.source[attr.value.clone()])
                                .trim()
                                .to_string()
                        })
                        .unwrap_or_default(),
                )
            }
        };
        let block = block
            .map(str::to_string)
            .or_else(|| key.split_once('.').map(|(first, _)| first.to_string()))
            .unwrap_or_else(|| OTHER_BLOCK.to_string());
        self.slots.push(Slot {
            kind,
            key,
            block,
            original,
            place,
        });
    }
}

fn scan(file: &str, source: &str) -> (Vec<Slot>, Vec<Problem>) {
    let list = tokens(source);
    let mut out = Scan {
        file,
        source,
        slots: Vec::new(),
        problems: Vec::new(),
    };
    let mut stack: Vec<(String, Option<String>)> = Vec::new();
    for (index, token) in list.iter().enumerate() {
        match token {
            Token::Open {
                name,
                attrs,
                range,
                closed,
            } => {
                let named = find(attrs, BLOCK).map(|attr| source[attr.value.clone()].trim());
                if named.is_some_and(|key| !good_key(key)) {
                    out.fail(
                        range.start,
                        "data-block: имя блока из латинских букв, цифр, точек и дефисов, например hero",
                    );
                }
                let own = named.filter(|key| good_key(key)).map(str::to_string);
                let block = own
                    .clone()
                    .or_else(|| stack.iter().rev().find_map(|(_, block)| block.clone()));
                let in_picture = stack.iter().any(|(name, _)| name == "picture");
                for kind in [FieldKind::Text, FieldKind::Link, FieldKind::Image] {
                    out.slot(&list, index, kind, block.as_deref(), in_picture);
                }
                let foreign = stack
                    .iter()
                    .any(|(name, _)| name == "svg" || name == "math");
                if !html::is_void(name) && !(*closed && (foreign || name == "svg")) {
                    stack.push((name.clone(), own));
                }
            }
            Token::Close { name, .. } => {
                if let Some(at) = stack.iter().rposition(|(open, _)| open == name) {
                    stack.truncate(at);
                }
            }
            _ => {}
        }
    }
    (out.slots, out.problems)
}

#[derive(Debug, Default)]
struct Names {
    blocks: HashMap<String, String>,
    fields: HashMap<String, String>,
}

fn names(raw: &[u8]) -> Result<Names, Problem> {
    let fail = |text: &str| Problem::file(NAMES, text);
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let value: Value =
        serde_json::from_slice(raw).map_err(|err| at_line(NAMES, err.line(), "ошибка в JSON"))?;
    let group = |name: &str| -> Result<HashMap<String, String>, Problem> {
        let Some(found) = value.get(name) else {
            return Ok(HashMap::new());
        };
        let Some(map) = found.as_object() else {
            return Err(fail("blocks и fields — это списки «имя: название»"));
        };
        map.iter()
            .map(|(key, label)| match label.as_str().map(str::trim) {
                Some(label)
                    if !label.is_empty()
                        && label.chars().count() <= LABEL_MAX
                        && !label.chars().any(char::is_control) =>
                {
                    Ok((key.clone(), label.to_string()))
                }
                _ => Err(Problem {
                    file: NAMES.to_string(),
                    place: Some(format!("{name}.{key}")),
                    text: format!("название от 1 до {LABEL_MAX} знаков"),
                }),
            })
            .collect()
    };
    if !value.is_object() {
        return Err(fail("нужен объект с blocks и fields"));
    }
    Ok(Names {
        blocks: group("blocks")?,
        fields: group("fields")?,
    })
}

fn known_name(word: &str) -> Option<&'static str> {
    Some(match word.to_ascii_lowercase().as_str() {
        "hero" => "Первый экран",
        "header" | "top" => "Шапка",
        "menu" | "nav" => "Меню",
        "features" | "benefits" => "Преимущества",
        "steps" => "Шаги",
        "tariffs" | "plans" | "pricing" => "Тарифы",
        "faq" => "Вопросы",
        "reviews" => "Отзывы",
        "contacts" => "Контакты",
        "cta" => "Призыв",
        "footer" => "Подвал",
        "page" | "seo" => "Страница",
        "other" => "Остальное",
        "title" | "heading" => "Заголовок",
        "subtitle" => "Подзаголовок",
        "text" | "description" => "Текст",
        "button" => "Кнопка",
        "link" => "Ссылка",
        "image" | "picture" | "photo" => "Картинка",
        "logo" => "Логотип",
        "icon" => "Значок",
        "label" | "caption" => "Подпись",
        "name" => "Название",
        "price" => "Цена",
        "question" | "q" => "Вопрос",
        "answer" | "a" => "Ответ",
        "copyright" => "Копирайт",
        _ => return None,
    })
}

fn readable(key: &str) -> String {
    let last = key.rsplit('.').next().unwrap_or(key);
    let word = last.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &last[word.len()..];
    let word = word.trim_end_matches(['-', '_']);
    match (known_name(word), number) {
        (Some(name), "") => name.to_string(),
        (Some(name), number) => format!("{name} {number}"),
        (None, _) => key.to_string(),
    }
}

fn is_html(path: &str) -> bool {
    content_type(path) == "text/html"
}

pub struct Read {
    pub template: Template,
    pub problems: Vec<Problem>,
}

pub fn read<'f>(files: impl IntoIterator<Item = (&'f str, &'f [u8])>) -> Option<Read> {
    let mut pages: Vec<(&str, &str)> = Vec::new();
    let mut problems = Vec::new();
    let mut labels: Option<&[u8]> = None;
    let mut any = false;
    for (path, bytes) in files {
        if path == NAMES {
            labels = Some(bytes);
        }
        if !is_html(path) {
            continue;
        }
        match std::str::from_utf8(bytes) {
            Ok(source) if marked(source) => {
                any = true;
                pages.push((path, source));
            }
            Ok(_) => {}
            Err(_) if marked(&String::from_utf8_lossy(bytes)) => {
                any = true;
                problems.push(Problem::file(path, "сохраните страницу в кодировке UTF-8"));
            }
            Err(_) => {}
        }
    }
    if !any {
        return None;
    }
    pages.sort_by_key(|(path, _)| (*path != crate::own_site::INDEX, path.to_string()));
    let labels = match labels.map(names) {
        Some(Ok(names)) => names,
        Some(Err(problem)) => {
            problems.push(problem);
            Names::default()
        }
        None => Names::default(),
    };
    let mut blocks: Vec<Block> = Vec::new();
    let mut seen = BTreeSet::new();
    for (path, source) in pages {
        let (slots, found) = scan(path, source);
        problems.extend(found);
        for slot in slots {
            let id = field_id(slot.kind, &slot.key);
            if !seen.insert(id.clone()) {
                continue;
            }
            let field = Field {
                id,
                kind: slot.kind,
                name: labels
                    .fields
                    .get(&slot.key)
                    .cloned()
                    .unwrap_or_else(|| readable(&slot.key)),
                key: slot.key,
                original: slot.original,
            };
            if let Some(block) = blocks.iter_mut().find(|block| block.key == slot.block) {
                block.fields.push(field);
            } else {
                blocks.push(Block {
                    name: labels
                        .blocks
                        .get(&slot.block)
                        .cloned()
                        .unwrap_or_else(|| readable(&slot.block)),
                    key: slot.block,
                    page: path.to_string(),
                    fields: vec![field],
                });
            }
        }
    }
    if seen.len() > FIELDS_MAX {
        problems.push(Problem::file(
            crate::own_site::INDEX,
            format!("полей {}, а можно не больше {FIELDS_MAX}", seen.len()),
        ));
    }
    Some(Read {
        template: Template { blocks },
        problems,
    })
}

pub fn render(path: &str, source: &str, values: &BTreeMap<String, String>) -> Option<String> {
    if values.is_empty() || !is_html(path) || !marked(source) {
        return None;
    }
    let (slots, _) = scan(path, source);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for slot in slots {
        let Some(value) = values.get(&field_id(slot.kind, &slot.key)) else {
            continue;
        };
        match slot.place {
            Place::Text { inner, plain } => {
                let text = html::escape(value).replace('\n', if plain { " " } else { "<br>" });
                edits.push((inner, text));
            }
            Place::Attr { name, at, drop } => {
                let value = match slot.kind {
                    FieldKind::Image => format!("{IMAGES}{value}"),
                    _ => value.clone(),
                };
                let lead = if at.is_empty() { " " } else { "" };
                edits.push((at, format!("{lead}{name}=\"{}\"", html::escape(&value))));
                edits.extend(drop.into_iter().map(|range| (range, String::new())));
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(source.len());
    let mut from = 0;
    for (range, text) in edits {
        if range.start < from {
            continue;
        }
        out.push_str(&source[from..range.start]);
        out.push_str(&text);
        from = range.end;
    }
    out.push_str(&source[from..]);
    Some(out)
}

pub fn image_file(value: &str) -> Option<&str> {
    let (tag, extension) = value.split_once('.')?;
    (crate::landing::valid_tag(tag) && matches!(extension, "png" | "jpg" | "webp" | "svg"))
        .then_some(tag)
}

pub fn check_value(kind: FieldKind, raw: &str) -> Result<String, String> {
    match kind {
        FieldKind::Text => {
            let clean: String = raw
                .replace("\r\n", "\n")
                .chars()
                .filter(|c| *c == '\n' || !c.is_control())
                .collect();
            let clean = clean.trim().to_string();
            let length = clean.chars().count();
            if length > TEXT_MAX {
                return Err(format!("не длиннее {TEXT_MAX} знаков, сейчас {length}"));
            }
            Ok(clean)
        }
        FieldKind::Link => {
            let clean = raw.trim();
            match link_problem(clean) {
                Some(problem) => Err(problem.to_string()),
                None => Ok(clean.to_string()),
            }
        }
        FieldKind::Image => image_file(raw)
            .map(|_| raw.to_string())
            .ok_or_else(|| "загрузите картинку заново".to_string()),
    }
}

#[cfg(test)]
mod tests;
