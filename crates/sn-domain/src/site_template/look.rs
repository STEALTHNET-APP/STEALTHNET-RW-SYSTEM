use super::{Template, good_key, image_file};
use crate::mail_layout::Rgb;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const BRAND_LOGO: &str = "brand";
pub const FONT_ONEST: &str = "onest";
pub const FONT_SYSTEM: &str = "system";
pub const FONTS: &str = "/api/public/own-site-font/";
pub const COLORS_MAX: usize = 12;
const KEYS_MAX: usize = 300;
const SYSTEM_STACK: &str = "system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif";
const ONEST: [(&str, &str); 3] = [
    ("latin", "U+0000-00FF,U+2000-206F,U+2122,U+2190-2193,U+2212"),
    ("latin-ext", "U+0100-02BA,U+20A0-20C0"),
    (
        "cyrillic",
        "U+0301,U+0400-045F,U+0490-0491,U+04B0-04B1,U+2116",
    ),
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shade {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub order: Vec<String>,
    pub hidden: BTreeSet<String>,
    pub tariffs: BTreeMap<String, i64>,
    pub colors: BTreeMap<String, Shade>,
    pub logo: Option<String>,
    pub font: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ColorVar {
    pub name: String,
    pub label: String,
    pub light: Option<String>,
    pub dark: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Appearance {
    pub colors: Vec<ColorVar>,
    pub font: Option<String>,
    pub logo: bool,
}

pub(super) fn good_variable(name: &str) -> bool {
    name.strip_prefix("--").is_some_and(|rest| {
        !rest.is_empty()
            && rest.len() <= 60
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    })
}

pub(super) fn hex_color(raw: &str) -> Option<String> {
    let raw = raw.trim();
    (raw.starts_with('#') && matches!(raw.len(), 4 | 7))
        .then(|| Rgb::parse(raw))
        .flatten()
        .map(Rgb::hex)
}

pub fn font_file(value: &str) -> Option<&str> {
    value
        .strip_suffix(".woff2")
        .filter(|tag| crate::landing::valid_tag(tag))
}

impl Look {
    pub fn differs(&self, other: &Look) -> usize {
        [
            self.order != other.order,
            self.hidden != other.hidden,
            self.tariffs != other.tariffs,
            self.colors != other.colors,
            self.logo != other.logo,
            self.font != other.font,
        ]
        .into_iter()
        .filter(|changed| *changed)
        .count()
    }

    pub fn assets(&self) -> Vec<&str> {
        self.logo
            .as_deref()
            .and_then(image_file)
            .into_iter()
            .chain(self.font.as_deref().and_then(font_file))
            .collect()
    }

    pub fn checked(self, template: &Template, saved: &Look) -> Result<Look, String> {
        let free: Vec<&str> = template
            .blocks
            .iter()
            .filter(|block| block.group.is_some())
            .map(|block| block.key.as_str())
            .collect();
        let known = |key: &String| {
            free.contains(&key.as_str()) || saved.order.contains(key) || saved.hidden.contains(key)
        };
        let mut seen = BTreeSet::new();
        if self.order.len() > KEYS_MAX
            || !self
                .order
                .iter()
                .all(|key| good_key(key) && known(key) && seen.insert(key.clone()))
        {
            return Err("Порядок блоков не подходит к этому архиву. Обновите страницу".into());
        }
        if let Some(key) = self.hidden.iter().find(|key| !known(key)) {
            return Err(format!("Блок «{key}» нельзя скрыть"));
        }
        let shelves: Vec<&String> = template
            .blocks
            .iter()
            .flat_map(|block| &block.tariffs)
            .collect();
        if !self
            .tariffs
            .keys()
            .all(|id| shelves.contains(&id) || saved.tariffs.contains_key(id))
        {
            return Err("Блока тарифов на сайте уже нет. Обновите страницу".into());
        }
        let mut colors = BTreeMap::new();
        for (name, shade) in self.colors {
            let listed = template
                .appearance
                .colors
                .iter()
                .find(|color| color.name == name);
            if listed.is_none() && !saved.colors.contains_key(&name) {
                return Err("Такого цвета на сайте нет. Обновите страницу".into());
            }
            let label = listed.map_or(name.as_str(), |color| color.label.as_str());
            let clean = |value: Option<String>, original: Option<&String>| match value {
                None => Ok(None),
                Some(raw) => hex_color(&raw)
                    .map(|color| Some(color).filter(|color| Some(color) != original))
                    .ok_or_else(|| format!("{label}: нужен цвет вида #1F7A5A")),
            };
            let shade = Shade {
                light: clean(shade.light, listed.and_then(|color| color.light.as_ref()))?,
                dark: clean(shade.dark, listed.and_then(|color| color.dark.as_ref()))?,
            };
            if shade != Shade::default() {
                colors.insert(name, shade);
            }
        }
        let logo_ok = self
            .logo
            .as_deref()
            .is_none_or(|logo| logo == BRAND_LOGO || image_file(logo).is_some());
        if !logo_ok {
            return Err("Загрузите логотип заново".into());
        }
        let font_ok = self.font.as_deref().is_none_or(|font| {
            matches!(font, FONT_ONEST | FONT_SYSTEM) || font_file(font).is_some()
        });
        if !font_ok {
            return Err("Загрузите шрифт заново".into());
        }
        Ok(Look { colors, ..self })
    }
}

pub(super) fn style_of(look: &Look, appearance: &Appearance) -> Option<String> {
    let mut light = String::new();
    let mut dark = String::new();
    let mut faces = String::new();
    for color in &appearance.colors {
        let Some(own) = look.colors.get(&color.name) else {
            continue;
        };
        if let Some(value) = &own.light {
            light.push_str(&format!("{}:{value};", color.name));
        }
        if let Some(value) = own.dark.as_ref().or(color.dark.as_ref()) {
            dark.push_str(&format!("{}:{value};", color.name));
        }
    }
    if let (Some(variable), Some(font)) = (&appearance.font, look.font.as_deref()) {
        let stack = match font {
            FONT_SYSTEM => SYSTEM_STACK.to_string(),
            FONT_ONEST => {
                for (part, range) in ONEST {
                    faces.push_str(&format!(
                        "@font-face{{font-family:\"sn-site\";font-weight:100 900;font-display:swap;unicode-range:{range};src:url({FONTS}onest-{part}.woff2) format(\"woff2\")}}"
                    ));
                }
                format!("\"sn-site\",{SYSTEM_STACK}")
            }
            own => {
                faces.push_str(&format!(
                    "@font-face{{font-family:\"sn-site\";font-weight:100 900;font-display:swap;src:url({FONTS}{own}) format(\"woff2\")}}"
                ));
                format!("\"sn-site\",{SYSTEM_STACK}")
            }
        };
        light.push_str(&format!("{variable}:{stack};"));
    }
    let mut out = faces;
    if !light.is_empty() {
        out.push_str(&format!(":root:root{{{light}}}"));
    }
    if !dark.is_empty() {
        out.push_str(&format!(
            "@media (prefers-color-scheme:dark){{:root:root{{{dark}}}}}"
        ));
    }
    (!out.is_empty()).then_some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Variable {
    pub name: String,
    pub dark: bool,
    pub value: String,
}

fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at + 2..]
            .find("*/")
            .map_or("", |end| &rest[at + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

pub(super) fn variables(css: &str) -> Vec<Variable> {
    let css = without_comments(css);
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut part = String::new();
    let mut quote: Option<char> = None;
    for c in css.chars() {
        if let Some(open) = quote {
            part.push(c);
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                part.push(c);
            }
            '{' => stack.push(std::mem::take(&mut part).trim().to_ascii_lowercase()),
            ';' | '}' => {
                let line = std::mem::take(&mut part);
                if let Some((name, value)) = line.split_once(':')
                    && let Some((selector, media)) = stack.split_last()
                    && good_variable(name.trim())
                    && selector
                        .split(',')
                        .any(|one| matches!(one.trim(), ":root" | "html"))
                {
                    let squeezed: Vec<String> =
                        media.iter().map(|rule| rule.replace(' ', "")).collect();
                    let scheme = |name: &str| {
                        squeezed.len() == 1
                            && squeezed[0].starts_with("@media")
                            && squeezed[0].contains(&format!("(prefers-color-scheme:{name})"))
                    };
                    let dark = scheme("dark");
                    if squeezed.is_empty() || dark || scheme("light") {
                        out.push(Variable {
                            name: name.trim().to_string(),
                            dark,
                            value: value.trim().to_string(),
                        });
                    }
                }
                if c == '}' {
                    stack.pop();
                }
            }
            c => part.push(c),
        }
    }
    out
}
