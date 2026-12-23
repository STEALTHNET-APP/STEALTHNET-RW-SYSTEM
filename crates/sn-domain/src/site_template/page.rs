use super::html::{self, Attr, Token, line_at, tokens};
use super::{BLOCK, EDIT, EDIT_IMAGE, EDIT_LINK, IMAGES, at_line, find, good_key};
use crate::own_site::content_type;
use crate::site_template::look::{BRAND_LOGO, Look, style_of};
use crate::site_template::{Appearance, Card, Edits, apply, readable_marks};
use crate::theme::Problem;
use std::collections::BTreeMap;
use std::ops::Range;

pub(super) const CARDS: &str = "data-tariffs";
pub(super) const PART: &str = "data-tariff";
pub(super) const LOGO: &str = "data-logo";
pub(super) const LINK_PART: &str = "link";
pub const PARTS: [&str; 10] = [
    "name", "term", "price", "old", "month", "discount", "text", "devices", "traffic", LINK_PART,
];
const PINNED_TAGS: [&str; 3] = ["header", "footer", "nav"];
const PINNED_KEYS: [&str; 2] = ["header", "footer"];
const WHOLE_TAGS: [&str; 3] = ["html", "body", "main"];

struct Element {
    token: usize,
    parent: Option<usize>,
    end: Option<usize>,
}

struct Tree<'s> {
    source: &'s str,
    list: Vec<Token>,
    elements: Vec<Element>,
}

impl<'s> Tree<'s> {
    fn of(source: &'s str) -> Tree<'s> {
        let list = tokens(source);
        let mut elements: Vec<Element> = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let name = |elements: &[Element], at: usize| match &list[elements[at].token] {
            Token::Open { name, .. } => name.clone(),
            _ => String::new(),
        };
        for (index, token) in list.iter().enumerate() {
            match token {
                Token::Open {
                    name: tag, closed, ..
                } => {
                    elements.push(Element {
                        token: index,
                        parent: stack.last().copied(),
                        end: None,
                    });
                    let foreign = tag == "svg"
                        || stack
                            .iter()
                            .any(|at| matches!(name(&elements, *at).as_str(), "svg" | "math"));
                    let alone = html::is_void(tag) || (*closed && foreign);
                    if !alone {
                        stack.push(elements.len() - 1);
                    }
                }
                Token::Close { name: tag, .. } => {
                    if let Some(at) = stack
                        .iter()
                        .rposition(|open| name(&elements, *open) == *tag)
                    {
                        elements[stack[at]].end = Some(index);
                        stack.truncate(at);
                    }
                }
                _ => {}
            }
        }
        Tree {
            source,
            list,
            elements,
        }
    }

    fn open(&self, at: usize) -> (&str, &[Attr], &Range<usize>) {
        const NOWHERE: Range<usize> = 0..0;
        match &self.list[self.elements[at].token] {
            Token::Open {
                name, attrs, range, ..
            } => (name, attrs, range),
            _ => ("", &[], &NOWHERE),
        }
    }

    fn value(&self, at: usize, name: &str) -> Option<&'s str> {
        find(self.open(at).1, name).map(|attr| self.source[attr.value.clone()].trim())
    }

    fn close(&self, at: usize) -> Option<&Range<usize>> {
        match &self.list[self.elements[at].end?] {
            Token::Close { range, .. } => Some(range),
            _ => None,
        }
    }

    fn outer(&self, at: usize) -> Option<Range<usize>> {
        let (name, _, open) = self.open(at);
        if html::is_void(name) {
            return Some(open.clone());
        }
        self.close(at).map(|close| open.start..close.end)
    }

    fn inner(&self, at: usize) -> Option<Range<usize>> {
        self.close(at).map(|close| self.open(at).2.end..close.start)
    }

    fn above(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.elements[at].parent, |at| self.elements[*at].parent)
    }
}

pub(super) struct Section {
    pub key: String,
    pub at: usize,
    pub group: Option<usize>,
    outer: Option<Range<usize>>,
}

pub(super) struct Cards {
    pub id: String,
    pub block: Option<String>,
    pub at: usize,
    section: Option<usize>,
    outer: Range<usize>,
    inner: Range<usize>,
    sample: Range<usize>,
}

pub(super) struct Page {
    pub sections: Vec<Section>,
    pub cards: Vec<Cards>,
    pub problems: Vec<Problem>,
    pub logo: bool,
    pub language: Option<String>,
}

impl Page {
    pub fn dropped(&self, at: usize) -> bool {
        self.cards
            .iter()
            .any(|cards| cards.inner.contains(&at) && !cards.sample.contains(&at))
    }
}

pub(super) fn page_of(file: &str, source: &str) -> Page {
    let tree = Tree::of(source);
    let mut page = Page {
        sections: Vec::new(),
        cards: Vec::new(),
        problems: Vec::new(),
        logo: false,
        language: None,
    };
    let mut fail = |at: usize, text: String| {
        page.problems
            .push(at_line(file, line_at(source, tree.open(at).2.start), text));
    };
    let mut owners: Vec<(usize, usize)> = Vec::new();
    for at in 0..tree.elements.len() {
        let (name, attrs, range) = tree.open(at);
        if name == "html" {
            page.language = tree.value(at, "lang").map(str::to_ascii_lowercase);
        }
        let inside_cards = tree.above(at).any(|up| tree.value(up, CARDS).is_some());
        if let Some(key) = tree.value(at, BLOCK).filter(|key| good_key(key))
            && !inside_cards
        {
            let nested = tree.above(at).any(|up| {
                tree.value(up, BLOCK).is_some_and(good_key)
                    && !WHOLE_TAGS.contains(&tree.open(up).0)
            });
            let outer = tree.outer(at);
            let free = !nested
                && outer.is_some()
                && !WHOLE_TAGS.contains(&name)
                && !PINNED_TAGS.contains(&name)
                && !PINNED_KEYS.contains(&key);
            owners.push((at, page.sections.len()));
            page.sections.push(Section {
                key: key.to_string(),
                at: range.start,
                group: free.then(|| tree.elements[at].parent.map_or(0, |up| up + 1)),
                outer,
            });
        }
        if let Some(part) = tree.value(at, PART) {
            if !inside_cards && tree.value(at, CARDS).is_none() {
                fail(at, format!("{PART} работает только внутри {CARDS}"));
            } else if !PARTS.contains(&part) {
                fail(
                    at,
                    format!("{PART}: можно указать {}", readable_marks(&PARTS)),
                );
            } else if part == LINK_PART {
                if name != "a" {
                    fail(at, format!("{PART}=\"{LINK_PART}\" ставится только на <a>"));
                } else if find(attrs, EDIT_LINK).is_some() {
                    fail(
                        at,
                        format!("у кнопки тарифа уберите {EDIT_LINK}: она всегда ведёт к оплате"),
                    );
                }
            } else if find(attrs, EDIT).is_some() {
                fail(
                    at,
                    format!("уберите {EDIT}: здесь текст берётся из каталога"),
                );
            } else {
                let plain = tree.inner(at).is_some_and(|inner| {
                    !tree
                        .elements
                        .iter()
                        .enumerate()
                        .any(|(other, _)| inner.contains(&tree.open(other).2.start))
                });
                if !plain {
                    fail(
                        at,
                        format!(
                            "{PART} ставится на элемент, где только текст и есть закрывающий тег"
                        ),
                    );
                }
            }
        }
        if let Some(own) = tree.value(at, CARDS) {
            let first = tree
                .elements
                .iter()
                .position(|element| element.parent == Some(at));
            let filled = (at + 1..tree.elements.len()).any(|child| {
                tree.value(child, PART).is_some() && tree.above(child).any(|up| up == at)
            });
            let place = (
                tree.outer(at),
                tree.inner(at),
                first.and_then(|first| tree.outer(first)),
            );
            let (Some(outer), Some(inner), Some(sample)) = place else {
                fail(
                    at,
                    format!(
                        "внутри {CARDS} нужна карточка-образец, у неё и у блока должны быть закрывающие теги"
                    ),
                );
                continue;
            };
            if inside_cards {
                fail(at, format!("{CARDS} нельзя вкладывать в другой {CARDS}"));
                continue;
            }
            if !filled {
                fail(
                    at,
                    format!("в карточке нет ни одного {PART}, например {PART}=\"price\""),
                );
                continue;
            }
            if !own.is_empty() && !good_key(own) {
                fail(
                    at,
                    format!(
                        "{CARDS}: имя из латинских букв, цифр, точек и дефисов, например plans"
                    ),
                );
                continue;
            }
            let section = std::iter::once(at)
                .chain(tree.above(at))
                .find_map(|up| owners.iter().find(|(owner, _)| *owner == up))
                .map(|(_, section)| *section);
            let block = section.map(|section| page.sections[section].key.clone());
            page.cards.push(Cards {
                id: if own.is_empty() {
                    block.clone().unwrap_or_else(|| "tariffs".to_string())
                } else {
                    own.to_string()
                },
                block,
                at: range.start,
                section,
                outer,
                inner,
                sample,
            });
        }
        if tree.value(at, LOGO).is_some() {
            if name != "img" {
                fail(at, format!("{LOGO} ставится только на <img>"));
            } else if find(attrs, EDIT_IMAGE).is_some() {
                fail(at, format!("оставьте что-то одно: {LOGO} или {EDIT_IMAGE}"));
            } else if tree.above(at).any(|up| tree.open(up).0 == "picture") {
                fail(
                    at,
                    format!("{LOGO} не работает внутри <picture>: оставьте один <img>"),
                );
            } else {
                page.logo = true;
            }
        }
    }
    page
}

pub fn arrange<K: AsRef<str>>(keys: &[K], order: &[String]) -> Vec<usize> {
    let rank = |at: usize| order.iter().position(|key| key == keys[at].as_ref());
    let mut out: Vec<usize> = (0..keys.len()).filter(|at| rank(*at).is_some()).collect();
    out.sort_by_key(|at| rank(*at));
    for at in (0..keys.len()).filter(|at| rank(*at).is_none()) {
        let place = at
            .checked_sub(1)
            .and_then(|before| out.iter().position(|item| *item == before))
            .map_or(0, |found| found + 1);
        out.insert(place, at);
    }
    out
}

fn moved(source: &str, look: &Look) -> Option<String> {
    let page = page_of("", source);
    let mut groups: BTreeMap<usize, Vec<(&str, Range<usize>)>> = BTreeMap::new();
    for section in &page.sections {
        if let (Some(group), Some(outer)) = (section.group, section.outer.clone()) {
            groups.entry(group).or_default().push((&section.key, outer));
        }
    }
    let mut edits: Edits = Vec::new();
    for list in groups.values() {
        let keys: Vec<&str> = list.iter().map(|(key, _)| *key).collect();
        for (slot, from) in arrange(&keys, &look.order).into_iter().enumerate() {
            let (key, range) = &list[from];
            let off = look.hidden.contains(*key);
            if slot != from || off {
                let text = if off { "" } else { &source[range.clone()] };
                edits.push((list[slot].1.clone(), text.to_string()));
            }
        }
    }
    apply(source, edits)
}

fn dressed(
    source: &str,
    look: &Look,
    appearance: &Appearance,
    brand: Option<&str>,
) -> Option<String> {
    let mut edits: Edits = Vec::new();
    let logo = match look.logo.as_deref() {
        Some(BRAND_LOGO) => brand.map(str::to_string),
        Some(file) => Some(format!("{IMAGES}{file}")),
        None => None,
    };
    let list = tokens(source);
    if let Some(logo) = logo {
        for token in &list {
            let Token::Open {
                name, attrs, range, ..
            } = token
            else {
                continue;
            };
            if name != "img" || find(attrs, LOGO).is_none() {
                continue;
            }
            edits.push(attribute(name, attrs, range, "src", &logo));
            for extra in ["srcset", "sizes"] {
                if let Some(attr) = find(attrs, extra) {
                    edits.push((attr.raw.clone(), String::new()));
                }
            }
        }
    }
    if let Some(css) = style_of(look, appearance) {
        let place = list
            .iter()
            .find_map(|token| match token {
                Token::Close { name, range } if name == "head" => Some(range.start),
                Token::Open { name, range, .. } if name == "body" => Some(range.start),
                _ => None,
            })
            .unwrap_or(source.len());
        edits.push((place..place, format!("<style>{css}</style>")));
    }
    apply(source, edits)
}

fn attribute(
    tag: &str,
    attrs: &[Attr],
    open: &Range<usize>,
    name: &str,
    value: &str,
) -> (Range<usize>, String) {
    let after_name = open.start + 1 + tag.len();
    let at = find(attrs, name).map_or(after_name..after_name, |attr| attr.raw.clone());
    let lead = if at.is_empty() { " " } else { "" };
    (at, format!("{lead}{name}=\"{}\"", html::escape(value)))
}

pub fn restyle(
    path: &str,
    source: &str,
    look: &Look,
    appearance: &Appearance,
    brand: Option<&str>,
) -> Option<String> {
    if *look == Look::default() || content_type(path) != "text/html" {
        return None;
    }
    let first = dressed(source, look, appearance, brand);
    let second = moved(first.as_deref().unwrap_or(source), look);
    second.or(first)
}

pub fn has_cards(source: &str) -> bool {
    source.contains(CARDS) && !page_of("", source).cards.is_empty()
}

fn card_of(sample: &str, card: &Card) -> String {
    let tree = Tree::of(sample);
    let mut edits: Edits = Vec::new();
    for at in 0..tree.elements.len() {
        let Some(part) = tree.value(at, PART) else {
            continue;
        };
        let (name, attrs, range) = tree.open(at);
        match card.get(part) {
            Some(value) if part == LINK_PART => {
                edits.push(attribute(name, attrs, range, "href", value));
            }
            Some(value) => {
                if let Some(inner) = tree.inner(at) {
                    edits.push((inner, html::escape(value).replace('\n', "<br>")));
                }
            }
            None => {
                if let Some(outer) = tree.outer(at) {
                    edits.push((outer, String::new()));
                }
            }
        }
    }
    apply(sample, edits).unwrap_or_else(|| sample.to_string())
}

pub fn fill_cards(source: &str, cards_for: impl Fn(&str) -> Vec<Card>) -> Option<String> {
    let page = page_of("", source);
    let filled: Vec<Vec<Card>> = page.cards.iter().map(|one| cards_for(&one.id)).collect();
    let mut edits: Edits = Vec::new();
    for (cards, values) in page.cards.iter().zip(&filled) {
        if values.is_empty() {
            let alone = page
                .cards
                .iter()
                .zip(&filled)
                .all(|(other, values)| other.section != cards.section || values.is_empty());
            let section = cards
                .section
                .map(|at| &page.sections[at])
                .filter(|section| alone && section.group.is_some());
            let range = section
                .and_then(|section| section.outer.clone())
                .unwrap_or_else(|| cards.outer.clone());
            edits.push((range, String::new()));
            continue;
        }
        let sample = &source[cards.sample.clone()];
        let lead = &source[cards.inner.start..cards.sample.start];
        let mut text = String::new();
        for card in values {
            text.push_str(lead);
            text.push_str(&card_of(sample, card));
        }
        edits.push((cards.inner.clone(), text));
    }
    apply(source, edits)
}
