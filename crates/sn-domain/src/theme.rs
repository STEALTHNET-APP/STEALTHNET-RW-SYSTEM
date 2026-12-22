use crate::image::{ImageKind, ImageProblem, ImageRules, LANDING_RULES, LOGO_RULES};
use crate::mail_layout::Rgb;
use crate::settings::ClientDesign;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::Write;

pub const FORMAT: u64 = 1;
pub const MANIFEST: &str = "theme.json";
pub const KEEP_PREVIOUS: usize = 1;
pub const ARCHIVE_MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const UNPACKED_MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const FILES_MAX: usize = 200;
pub const MANIFEST_MAX_BYTES: u64 = 64 * 1024;
pub const FONT_MAX_BYTES: usize = 512 * 1024;
pub const FONTS_MAX: usize = 4;
pub const NAME_MAX: usize = 40;
pub const VERSION_MAX: usize = 20;
pub const RADIUS_MAX: u64 = 32;
pub const CONTRAST_MIN: f64 = 4.5;
pub const PROBLEMS_SHOWN: usize = 20;
pub const TAG_LEN: usize = 16;
pub const FILES: &str = "/api/public/theme/";
pub const STYLE_MAX_BYTES: u64 = 200 * 1024;
pub const COMMON_STYLE: &str = "style.css";
pub const IMAGE_RULES: ImageRules = ImageRules {
    min_side: 1,
    ..LANDING_RULES
};

const BUILT: &str = "@";
const SURFACES: [&str; 4] = ["landing", "cabinet", "cabinet-phone", "mini"];
const MINI_SURFACES: [&str; 1] = ["mini"];
const PAY_PLACES: &str = ".gp,main[data-part=\"pay\"],main[data-part=\"money\"],.mn-pay,.mn-paybtn,.mn-page.plans,.mn-page.topup";
const BUILT_IN_FONT: &str = "\"Onest Variable\",\"Onest\",system-ui,sans-serif";
const THEME_FONT: &str = "Service Theme";
const WOFF2: &[u8; 4] = b"wOF2";
const COLOR_NAMES: [&str; 10] = [
    "background",
    "card",
    "soft",
    "line",
    "text",
    "text_second",
    "text_muted",
    "button",
    "button_text",
    "accent",
];
const WHITE: Rgb = Rgb(255, 255, 255);
const BLACK: Rgb = Rgb(0, 0, 0);
const DARK_INK: Rgb = Rgb(16, 17, 20);
const LIGHT_GROUND: Rgb = Rgb(0xE2, 0xE8, 0xF0);
const DARK_GROUND: Rgb = Rgb(0x27, 0x39, 0x5D);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(Rgb);

impl Color {
    fn parse(raw: &str) -> Option<Color> {
        if !raw.starts_with('#') {
            return None;
        }
        Rgb::parse(raw).map(Color)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&self.0.hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(raw: D) -> Result<Color, D::Error> {
        let text = String::deserialize(raw)?;
        Color::parse(&text).ok_or_else(|| serde::de::Error::custom("цвет не разобран"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    pub background: Color,
    pub card: Color,
    pub text: Color,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_second: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_muted: Option<Color>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Base>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button_text: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<Color>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Radius {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontRef {
    pub file: String,
    pub weight: (u16, u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub light: Palette,
    #[serde(default)]
    pub dark: Palette,
    #[serde(default)]
    pub radius: Radius,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<FontRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFile {
    pub path: String,
    pub tag: String,
    pub extension: String,
}

impl StoredFile {
    pub fn url(&self) -> String {
        format!("{FILES}{}.{}", self.tag, self.extension)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTheme {
    pub id: String,
    pub spec: ThemeSpec,
    #[serde(default)]
    pub files: Vec<StoredFile>,
    pub archive: String,
    pub uploaded_at: DateTime<Utc>,
}

impl StoredTheme {
    fn file(&self, path: &str) -> Option<&StoredFile> {
        self.files.iter().find(|file| file.path == path)
    }

    pub fn logo_url(&self) -> Option<String> {
        self.file(self.spec.logo.as_deref()?).map(StoredFile::url)
    }

    pub fn style_url(&self, screen: Screen) -> Option<String> {
        self.file(&screen.built()).map(StoredFile::url)
    }

    pub fn styled(&self) -> bool {
        self.files.iter().any(|file| is_built(&file.path))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Landing,
    Cabinet,
    Mini,
    Connect,
}

impl Screen {
    pub const ALL: [Screen; 4] = [
        Screen::Landing,
        Screen::Cabinet,
        Screen::Mini,
        Screen::Connect,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Screen::Landing => "landing",
            Screen::Cabinet => "cabinet",
            Screen::Mini => "mini",
            Screen::Connect => "connect",
        }
    }

    pub fn style(self) -> &'static str {
        match self {
            Screen::Landing => "landing.css",
            Screen::Cabinet => "cabinet.css",
            Screen::Mini => "mini.css",
            Screen::Connect => "connect.css",
        }
    }

    pub fn built(self) -> String {
        format!("{BUILT}{}", self.style())
    }
}

pub fn is_built(path: &str) -> bool {
    path.starts_with(BUILT)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    All,
    Mini,
}

impl Scope {
    fn surfaces(self) -> &'static [&'static str] {
        match self {
            Scope::All => &SURFACES,
            Scope::Mini => &MINI_SURFACES,
        }
    }

    pub fn covers(self, screen: Screen) -> bool {
        self == Scope::All || screen == Screen::Mini
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedTheme {
    pub theme: StoredTheme,
    #[serde(default)]
    pub scope: Scope,
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Themes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<StoredTheme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<AppliedTheme>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous: Vec<AppliedTheme>,
}

impl Themes {
    pub fn stored(&self) -> impl Iterator<Item = &StoredTheme> {
        self.current
            .iter()
            .chain(&self.previous)
            .map(|applied| &applied.theme)
            .chain(&self.draft)
    }

    pub fn find(&self, id: &str) -> Option<&StoredTheme> {
        self.stored().find(|theme| theme.id == id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.stored().map(|theme| theme.id.clone()).collect()
    }

    pub fn file(&self, tag: &str, extension: &str) -> Option<(&str, &StoredFile)> {
        self.stored().find_map(|theme| {
            theme
                .files
                .iter()
                .find(|file| file.tag == tag && file.extension == extension)
                .map(|file| (theme.id.as_str(), file))
        })
    }

    fn retire(&mut self) {
        let Some(old) = self.current.take() else {
            return;
        };
        self.previous.retain(|other| other.theme.id != old.theme.id);
        self.previous.insert(0, old);
        self.previous.truncate(KEEP_PREVIOUS);
    }

    fn set_current(&mut self, theme: StoredTheme, scope: Scope, now: DateTime<Utc>) {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.theme.id == theme.id)
        {
            self.current = None;
        }
        self.previous.retain(|other| other.theme.id != theme.id);
        self.retire();
        self.current = Some(AppliedTheme {
            theme,
            scope,
            since: now,
        });
    }

    pub fn apply(&mut self, scope: Scope, now: DateTime<Utc>) -> bool {
        let Some(theme) = self.draft.take() else {
            return false;
        };
        self.set_current(theme, scope, now);
        true
    }

    pub fn restore(&mut self, id: &str, now: DateTime<Utc>) -> bool {
        let Some(at) = self.previous.iter().position(|old| old.theme.id == id) else {
            return false;
        };
        let old = self.previous.remove(at);
        self.set_current(old.theme, old.scope, now);
        true
    }

    pub fn reset(&mut self) -> bool {
        let stood = self.current.is_some();
        self.retire();
        stood
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub text: String,
}

impl Problem {
    pub fn file(file: impl Into<String>, text: impl Into<String>) -> Problem {
        Problem {
            file: file.into(),
            place: None,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRole {
    Manifest,
    Style,
    Font,
    Image,
    Note,
    Foreign,
}

fn extension(path: &str) -> String {
    path.rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn role(path: &str) -> FileRole {
    if path == MANIFEST {
        return FileRole::Manifest;
    }
    if path == COMMON_STYLE || Screen::ALL.iter().any(|screen| screen.style() == path) {
        return FileRole::Style;
    }
    match extension(path).as_str() {
        "woff2" => FileRole::Font,
        "png" | "jpg" | "jpeg" | "webp" | "svg" => FileRole::Image,
        "txt" | "md" => FileRole::Note,
        _ => FileRole::Foreign,
    }
}

pub fn refusal(path: &str) -> &'static str {
    match extension(path).as_str() {
        "css" => {
            "такой стиль панель не подключит. Подходят style.css, landing.css, cabinet.css, mini.css и connect.css в корне архива"
        }
        "ttf" | "otf" | "woff" => "шрифт нужен в формате WOFF2",
        "gif" | "avif" | "bmp" | "ico" => "картинка нужна в формате PNG, JPEG, WebP или SVG",
        _ => {
            "такие файлы в теме не принимаются. Подходят theme.json, стили, шрифты WOFF2 и картинки"
        }
    }
}

pub fn check_font(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > FONT_MAX_BYTES {
        return Err(format!("шрифт больше {} КБ", FONT_MAX_BYTES / 1024));
    }
    let declared = bytes
        .get(8..12)
        .and_then(|raw| raw.try_into().ok())
        .map(u32::from_be_bytes);
    if !bytes.starts_with(WOFF2) || declared != u32::try_from(bytes.len()).ok() {
        return Err("это не шрифт WOFF2 или он повреждён".to_string());
    }
    Ok(())
}

pub fn check_logo(bytes: &[u8]) -> Result<ImageKind, String> {
    crate::image::check(bytes, &LOGO_RULES)
        .map(|info| info.kind)
        .map_err(|problem| match problem {
            ImageProblem::Empty => "файл пустой".to_string(),
            ImageProblem::TooHeavy => {
                format!("логотип больше {} МБ", LOGO_RULES.max_bytes / 1024 / 1024)
            }
            ImageProblem::Format | ImageProblem::NotSquare | ImageProblem::Svg(_) => {
                "для логотипа подходят PNG, JPEG и WebP".to_string()
            }
            ImageProblem::Damaged => "картинка повреждена".to_string(),
            ImageProblem::TooSmall => {
                format!("логотип меньше {} точек по стороне", LOGO_RULES.min_side)
            }
            ImageProblem::TooLarge => {
                format!("логотип больше {} точек по стороне", LOGO_RULES.max_side)
            }
        })
}

pub fn check_image(bytes: &[u8]) -> Result<(ImageKind, Cow<'_, [u8]>), String> {
    crate::image::accept(bytes, &IMAGE_RULES)
        .map(|(info, bytes)| (info.kind, bytes))
        .map_err(|problem| match problem {
            ImageProblem::Empty => "файл пустой".to_string(),
            ImageProblem::TooHeavy => {
                format!("картинка больше {} МБ", IMAGE_RULES.max_bytes / 1024 / 1024)
            }
            ImageProblem::Format | ImageProblem::NotSquare => {
                "это не PNG, JPEG, WebP или SVG".to_string()
            }
            ImageProblem::Svg(problem) => problem.text(),
            ImageProblem::Damaged | ImageProblem::TooSmall => "картинка повреждена".to_string(),
            ImageProblem::TooLarge => {
                format!("картинка больше {} точек по стороне", IMAGE_RULES.max_side)
            }
        })
}

struct Reader {
    problems: Vec<Problem>,
}

impl Reader {
    fn fail(&mut self, place: &str, text: impl Into<String>) {
        self.problems.push(Problem {
            file: MANIFEST.to_string(),
            place: (!place.is_empty()).then(|| place.to_string()),
            text: text.into(),
        });
    }

    fn known(&mut self, map: &Map<String, Value>, place: &str, names: &[&str]) {
        for name in map.keys() {
            if !names.contains(&name.as_str()) {
                let shown: String = name
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(NAME_MAX)
                    .collect();
                self.fail(
                    &joined(place, &shown),
                    format!("нет такого поля. Есть: {}", names.join(", ")),
                );
            }
        }
    }

    fn section<'v>(
        &mut self,
        map: &'v Map<String, Value>,
        place: &str,
        name: &str,
        names: &[&str],
    ) -> Option<&'v Map<String, Value>> {
        let value = map.get(name)?;
        let place = joined(place, name);
        let Some(inner) = value.as_object() else {
            self.fail(&place, "нужен список полей в фигурных скобках");
            return None;
        };
        self.known(inner, &place, names);
        Some(inner)
    }

    fn color(&mut self, map: &Map<String, Value>, place: &str, name: &str) -> Option<Color> {
        let value = map.get(name)?;
        let found = value.as_str().and_then(Color::parse);
        if found.is_none() {
            self.fail(&joined(place, name), "нужен цвет вида #1F7A5A");
        }
        found
    }

    fn line(&mut self, map: &Map<String, Value>, name: &str, max: usize) -> Option<String> {
        let value = map.get(name)?;
        let text = value.as_str().map(str::trim).unwrap_or_default();
        if text.is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
            self.fail(name, format!("нужна строка от 1 до {max} знаков"));
            return None;
        }
        Some(text.to_string())
    }

    fn contrast(&mut self, place: &str, ink: Color, grounds: &[(&str, Rgb)]) {
        for (name, ground) in grounds {
            let found = contrast(ink.0, *ground);
            if found < CONTRAST_MIN {
                self.fail(
                    place,
                    format!(
                        "плохо читается на «{name}»: контраст {}, нужен от {}",
                        shown_ratio(found),
                        shown_ratio(CONTRAST_MIN)
                    ),
                );
                return;
            }
        }
    }

    fn palette(&mut self, colors: &Map<String, Value>, mode: &str) -> Palette {
        let Some(map) = self.section(colors, "colors", mode, &COLOR_NAMES) else {
            return Palette::default();
        };
        let place = joined("colors", mode);
        let before = self.problems.len();
        let mut read = |name: &str| self.color(map, &place, name);
        let (background, card, text) = (read("background"), read("card"), read("text"));
        let (soft, line) = (read("soft"), read("line"));
        let (text_second, text_muted) = (read("text_second"), read("text_muted"));
        let (button, button_text) = (read("button"), read("button_text"));
        let accent = read("accent");
        if self.problems.len() > before {
            return Palette::default();
        }
        let base = match (background, card, text) {
            (Some(background), Some(card), Some(text)) => Some(Base {
                background,
                card,
                text,
                soft,
                line,
                text_second,
                text_muted,
            }),
            (None, None, None)
                if soft.is_none()
                    && line.is_none()
                    && text_second.is_none()
                    && text_muted.is_none() =>
            {
                None
            }
            _ => {
                self.fail(
                    &place,
                    "background, card и text задаются вместе, остальные цвета фона и текста только с ними",
                );
                None
            }
        };
        if let Some(base) = &base {
            let grounds = [
                ("background", base.background.0),
                ("card", base.card.0),
                ("soft", soft_of(base)),
            ];
            let inks = [
                ("text", Some(base.text)),
                ("text_second", text_second),
                ("text_muted", text_muted),
            ];
            for (name, ink) in inks {
                if let Some(ink) = ink {
                    self.contrast(&joined(&place, name), ink, &grounds);
                }
            }
        }
        match (button, button_text) {
            (Some(button), Some(ink)) => {
                self.contrast(&joined(&place, "button_text"), ink, &[("button", button.0)]);
            }
            (None, Some(_)) => self.fail(
                &joined(&place, "button_text"),
                "цвет текста кнопки задаётся вместе с button",
            ),
            _ => {}
        }
        Palette {
            base,
            button,
            button_text,
            accent,
        }
    }

    fn radius(&mut self, root: &Map<String, Value>) -> Radius {
        let Some(map) = self.section(root, "", "radius", &["card", "button", "field"]) else {
            return Radius::default();
        };
        let mut read = |name: &str| {
            let value = map.get(name)?;
            let found = value
                .as_u64()
                .filter(|size| *size <= RADIUS_MAX)
                .and_then(|size| u32::try_from(size).ok());
            if found.is_none() {
                self.fail(
                    &joined("radius", name),
                    format!("нужно целое число от 0 до {RADIUS_MAX}"),
                );
            }
            found
        };
        Radius {
            card: read("card"),
            button: read("button"),
            field: read("field"),
        }
    }

    fn path(&mut self, value: Option<&Value>, place: &str, wanted: FileRole) -> Option<String> {
        let path = value
            .and_then(Value::as_str)
            .and_then(|raw| crate::own_site::entry_path(raw).ok().flatten())
            .filter(|path| role(path) == wanted);
        if path.is_none() {
            self.fail(
                place,
                match wanted {
                    FileRole::Font => "нужен путь к файлу woff2 внутри архива",
                    _ => "нужен путь к картинке PNG, JPEG или WebP внутри архива",
                },
            );
        }
        path
    }

    fn weight(&mut self, value: Option<&Value>, place: &str) -> Option<(u16, u16)> {
        let one = |value: &Value| {
            value
                .as_u64()
                .filter(|weight| (100..=900).contains(weight))
                .and_then(|weight| u16::try_from(weight).ok())
        };
        let found = match value {
            None => Some((400, 400)),
            Some(Value::Array(pair)) if pair.len() == 2 => one(&pair[0])
                .zip(one(&pair[1]))
                .filter(|(from, to)| from <= to),
            Some(value) => one(value).map(|weight| (weight, weight)),
        };
        if found.is_none() {
            self.fail(
                place,
                "нужна толщина от 100 до 900 или пара [от, до] для переменного шрифта",
            );
        }
        found
    }

    fn fonts(&mut self, root: &Map<String, Value>) -> Vec<FontRef> {
        let Some(value) = root.get("font") else {
            return Vec::new();
        };
        let Some(items) = value.as_array().filter(|items| items.len() <= FONTS_MAX) else {
            self.fail(
                "font",
                format!("нужен список не длиннее {FONTS_MAX} файлов"),
            );
            return Vec::new();
        };
        let mut fonts = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let place = format!("font[{}]", index + 1);
            let Some(map) = item.as_object() else {
                self.fail(&place, "нужны поля file и weight");
                continue;
            };
            self.known(map, &place, &["file", "weight"]);
            let file = self.path(map.get("file"), &joined(&place, "file"), FileRole::Font);
            let weight = self.weight(map.get("weight"), &joined(&place, "weight"));
            if let Some((file, weight)) = file.zip(weight) {
                fonts.push(FontRef { file, weight });
            }
        }
        fonts
    }
}

fn joined(place: &str, name: &str) -> String {
    if place.is_empty() {
        name.to_string()
    } else {
        format!("{place}.{name}")
    }
}

fn shown_ratio(ratio: f64) -> String {
    format!("{:.1}", (ratio * 10.0).floor() / 10.0).replace('.', ",")
}

pub fn parse(raw: &[u8], styled: bool) -> Result<ThemeSpec, Vec<Problem>> {
    let single = |text: String| vec![Problem::file(MANIFEST, text)];
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw);
    let value: Value = serde_json::from_slice(raw).map_err(|err| {
        vec![Problem {
            file: MANIFEST.to_string(),
            place: Some(format!("строка {}", err.line())),
            text: "файл не читается как JSON: проверьте запятые, кавычки и скобки".to_string(),
        }]
    })?;
    let Some(root) = value.as_object() else {
        return Err(single("нужен список полей в фигурных скобках".to_string()));
    };
    if root.get("format").and_then(Value::as_u64) != Some(FORMAT) {
        return Err(vec![Problem {
            file: MANIFEST.to_string(),
            place: Some("format".to_string()),
            text: format!("эта панель понимает только \"format\": {FORMAT}"),
        }]);
    }
    let mut reader = Reader {
        problems: Vec::new(),
    };
    reader.known(
        root,
        "",
        &[
            "format", "name", "version", "colors", "radius", "font", "logo",
        ],
    );
    if !root.contains_key("name") {
        reader.fail("name", "нужно название темы");
    }
    let name = reader.line(root, "name", NAME_MAX).unwrap_or_default();
    let version = reader.line(root, "version", VERSION_MAX);
    let (light, dark) = match reader.section(root, "", "colors", &["light", "dark"]) {
        Some(colors) => (
            reader.palette(colors, "light"),
            reader.palette(colors, "dark"),
        ),
        None => Default::default(),
    };
    let radius = reader.radius(root);
    let fonts = reader.fonts(root);
    let logo = root
        .get("logo")
        .and_then(|value| reader.path(Some(value), "logo", FileRole::Image));
    let spec = ThemeSpec {
        name,
        version,
        light,
        dark,
        radius,
        fonts,
        logo,
    };
    if !styled && reader.problems.is_empty() && spec.is_empty() {
        reader.fail(
            "",
            "тема ничего не меняет: добавьте colors, radius, font, logo или файл стилей",
        );
    }
    if reader.problems.is_empty() {
        Ok(spec)
    } else {
        Err(reader.problems)
    }
}

impl ThemeSpec {
    fn is_empty(&self) -> bool {
        self.light == Palette::default()
            && self.dark == Palette::default()
            && self.radius == Radius::default()
            && self.fonts.is_empty()
            && self.logo.is_none()
    }

    pub fn files(&self) -> BTreeSet<&str> {
        self.fonts
            .iter()
            .map(|font| font.file.as_str())
            .chain(self.logo.as_deref())
            .collect()
    }
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn legible(ink: Rgb, grounds: &[Rgb], toward: Rgb) -> Rgb {
    let reads = |ink: Rgb| {
        grounds
            .iter()
            .all(|ground| contrast(ink, *ground) >= CONTRAST_MIN)
    };
    (0..=20)
        .map(|step| ink.mix(toward, f64::from(step) / 20.0))
        .find(|ink| reads(*ink))
        .unwrap_or(toward)
}

fn ink_on(fill: Rgb) -> Rgb {
    if contrast(WHITE, fill) >= CONTRAST_MIN {
        WHITE
    } else if contrast(DARK_INK, fill) >= CONTRAST_MIN {
        DARK_INK
    } else {
        BLACK
    }
}

fn soft_of(base: &Base) -> Rgb {
    base.soft
        .map_or_else(|| base.card.0.mix(base.text.0, 0.06), |soft| soft.0)
}

fn glass(color: Rgb, share: &str) -> String {
    format!("rgba({},{},{},{share})", color.0, color.1, color.2)
}

type Vars = Vec<(&'static str, String)>;

fn base_vars(base: &Base, dark: bool, vars: &mut Vars) {
    let (page, card, text) = (base.background.0, base.card.0, base.text.0);
    let soft = soft_of(base);
    let grounds = [page, card, soft];
    let line = base
        .line
        .map_or_else(|| card.mix(text, 0.12), |line| line.0);
    let second = base.text_second.map_or_else(
        || legible(text.mix(card, 0.22), &grounds, text),
        |ink| ink.0,
    );
    let muted = base
        .text_muted
        .map_or_else(|| legible(text.mix(card, 0.4), &grounds, text), |ink| ink.0);
    let (ok, warn, bad) = if dark {
        (
            Rgb(0x3D, 0xD6, 0x8C),
            Rgb(0xF5, 0xB1, 0x4C),
            Rgb(0xFF, 0x61, 0x66),
        )
    } else {
        (
            Rgb(0x12, 0x73, 0x3F),
            Rgb(0x9A, 0x58, 0x00),
            Rgb(0xC0, 0x26, 0x2D),
        )
    };
    let picked = if dark { card.mix(text, 0.12) } else { card };
    let band = if dark { card } else { text };
    let band_ink = if dark { text } else { page };
    let band_soft = band.mix(band_ink, 0.14);
    let hex = |color: Rgb| color.hex();
    vars.extend([
        ("bg", hex(page)),
        ("bar", hex(card)),
        ("surface", hex(card)),
        ("surface-2", hex(soft)),
        ("fill", hex(soft)),
        ("fill-2", hex(soft.mix(text, 0.06))),
        ("seg-on", hex(picked)),
        (
            "seg-line",
            if dark {
                "transparent".to_string()
            } else {
                hex(line)
            },
        ),
        ("cur", hex(soft)),
        ("pop", hex(card)),
        ("line", hex(line)),
        ("card-line", hex(line)),
        ("ink", hex(text)),
        ("ink-2", hex(second)),
        ("muted", hex(muted)),
        ("ok", hex(legible(ok, &grounds, text))),
        ("warn", hex(legible(warn, &grounds, text))),
        ("bad", hex(legible(bad, &grounds, text))),
        ("switch-off", hex(card.mix(text, 0.5))),
        ("track", glass(text, ".1")),
        ("bar-line", glass(text, ".08")),
        ("pill", glass(text, ".09")),
        ("band", hex(band)),
        ("band-ink", hex(band_ink)),
        (
            "band-ink-2",
            hex(legible(band_ink.mix(band, 0.22), &[band], band_ink)),
        ),
        ("band-btn-2", hex(band_soft)),
        ("glow", "transparent".to_string()),
        ("tint-hi", "#FFF 0%".to_string()),
        ("tint-lo", "#000 0%".to_string()),
    ]);
}

fn accent_vars(palette: &Palette, dark: bool, vars: &mut Vars) {
    if let Some(button) = palette.button {
        let ink = palette
            .button_text
            .map_or_else(|| ink_on(button.0), |ink| ink.0);
        vars.extend([
            ("btn", button.0.hex()),
            ("btn-ink", ink.hex()),
            ("btn-dark", button.0.hex()),
            ("btn-dark-ink", ink.hex()),
        ]);
    }
    let Some(accent) = palette.accent.or(palette.button) else {
        return;
    };
    let accent = accent.0;
    let (grounds, card, toward) = match &palette.base {
        Some(base) => (
            vec![base.background.0, base.card.0, soft_of(base)],
            base.card.0,
            base.text.0,
        ),
        None if dark => (vec![DARK_GROUND], Rgb(0x17, 0x19, 0x1D), WHITE),
        None => (vec![LIGHT_GROUND], WHITE, BLACK),
    };
    let share = if dark { 0.16 } else { 0.1 };
    let mut grounds = grounds;
    let tinted: Vec<Rgb> = grounds
        .iter()
        .map(|ground| ground.mix(accent, share))
        .collect();
    grounds.extend(tinted);
    let soft = if dark {
        glass(accent, ".16")
    } else {
        card.mix(accent, share).hex()
    };
    vars.extend([
        ("accent", accent.hex()),
        ("accent-ink", legible(accent, &grounds, toward).hex()),
        ("accent-soft", soft),
        ("cool", accent.hex()),
    ]);
}

fn radius_vars(radius: &Radius, vars: &mut Vars) {
    if let Some(card) = radius.card {
        vars.push(("r-card", format!("{card}px")));
    }
    if let Some(button) = radius.button {
        vars.push(("r-btn", format!("{button}px")));
    }
    if let Some(field) = radius.field {
        vars.push(("r-field", format!("{field}px")));
        vars.push(("r-field-in", format!("{}px", field.saturating_sub(2))));
    }
}

pub fn standard(design: ClientDesign, name: &str, logo: Option<&str>) -> Value {
    let (light, dark): ([&str; 10], [&str; 10]) = match design {
        ClientDesign::Accent => (
            [
                "#F2F4F7", "#FFFFFF", "#F4F5F7", "#E3E6EB", "#0E1116", "#3B424D", "#5F6773",
                "#FF4D79", "#101114", "#FF4D79",
            ],
            [
                "#0F1013", "#17191D", "#1E2126", "#262A30", "#EDEEF0", "#BCC1C9", "#8C929C",
                "#FF4D79", "#101114", "#FF4D79",
            ],
        ),
        ClientDesign::Mono => (
            [
                "#F2F4F7", "#FFFFFF", "#F4F5F7", "#E3E6EB", "#0E1116", "#3B424D", "#5F6773",
                "#151A22", "#FFFFFF", "#2B5BF0",
            ],
            [
                "#0F1013", "#17191D", "#1E2126", "#262A30", "#EDEEF0", "#BCC1C9", "#8C929C",
                "#EDEEF0", "#0F1013", "#2B5BF0",
            ],
        ),
        ClientDesign::Amber => (
            [
                "#ECF2FA", "#FFFFFF", "#E9F0F9", "#D4DFED", "#12203A", "#3B4C6A", "#566783",
                "#FFB547", "#1E1503", "#D27A00",
            ],
            [
                "#0C1526", "#131F37", "#1D2C4A", "#2A3C5E", "#F3F6FC", "#C5D0E2", "#95A5C0",
                "#FFB547", "#1E1503", "#FFB547",
            ],
        ),
    };
    let palette = |colors: [&str; 10]| -> Value {
        COLOR_NAMES
            .iter()
            .zip(colors)
            .map(|(name, color)| (name.to_string(), Value::from(color)))
            .collect::<Map<String, Value>>()
            .into()
    };
    let mut manifest = serde_json::json!({
        "format": FORMAT,
        "name": name,
        "colors": { "light": palette(light), "dark": palette(dark) },
    });
    if let Some(logo) = logo {
        manifest["logo"] = logo.into();
    }
    manifest
}

fn places(surfaces: &[&str], mode: &str) -> String {
    surfaces
        .iter()
        .map(|surface| format!("[data-surface=\"{surface}\"][data-theme=\"{mode}\"]"))
        .collect::<Vec<_>>()
        .join(",")
}

fn rule(out: &mut String, selector: &str, vars: &Vars) {
    if vars.is_empty() {
        return;
    }
    let body: Vec<String> = vars
        .iter()
        .map(|(name, value)| format!("--{name}:{value}"))
        .collect();
    let _ = writeln!(out, "{selector}{{{}}}", body.join(";"));
}

pub fn style(theme: &StoredTheme, scope: Scope) -> String {
    let surfaces = scope.surfaces();
    let mut out = String::new();
    for (mode, palette) in [("light", &theme.spec.light), ("dark", &theme.spec.dark)] {
        let dark = mode == "dark";
        let mut vars = Vars::new();
        if let Some(base) = &palette.base {
            base_vars(base, dark, &mut vars);
        }
        accent_vars(palette, dark, &mut vars);
        radius_vars(&theme.spec.radius, &mut vars);
        rule(&mut out, &places(surfaces, mode), &vars);
        if let Some(base) = &palette.base {
            rule(
                &mut out,
                &places(&MINI_SURFACES, mode),
                &vec![("bar", glass(base.card.0, ".86"))],
            );
        }
    }
    let mut faces = 0;
    for font in &theme.spec.fonts {
        let Some(file) = theme.file(&font.file) else {
            continue;
        };
        let (from, to) = font.weight;
        let weight = if from == to {
            from.to_string()
        } else {
            format!("{from} {to}")
        };
        faces += 1;
        let _ = writeln!(
            out,
            "@font-face{{font-family:\"{THEME_FONT}\";src:url(\"{}\") format(\"woff2\");font-weight:{weight};font-display:swap}}",
            file.url()
        );
    }
    if faces > 0 {
        let within = surfaces
            .iter()
            .map(|surface| format!("[data-surface=\"{surface}\"]"))
            .collect::<Vec<_>>()
            .join(",");
        let _ = writeln!(
            out,
            ":where({within}) body{{font-family:\"{THEME_FONT}\",{BUILT_IN_FONT}}}"
        );
        let _ = writeln!(
            out,
            ":where({within}) :where({PAY_PLACES}){{font-family:{BUILT_IN_FONT}}}"
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn problems(value: Value) -> Vec<(String, String)> {
        parse(value.to_string().as_bytes(), false)
            .unwrap_err()
            .into_iter()
            .map(|problem| (problem.place.unwrap_or_default(), problem.text))
            .collect()
    }

    fn themed(id: &str, value: Value) -> StoredTheme {
        StoredTheme {
            id: id.to_string(),
            spec: parse(value.to_string().as_bytes(), false).unwrap(),
            files: vec![
                StoredFile {
                    path: "fonts/a.woff2".into(),
                    tag: "0123456789abcdef".into(),
                    extension: "woff2".into(),
                },
                StoredFile {
                    path: "logo.png".into(),
                    tag: "fedcba9876543210".into(),
                    extension: "png".into(),
                },
            ],
            archive: "a.zip".into(),
            uploaded_at: at(1),
        }
    }

    fn at(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, 0, 0, 0).unwrap()
    }

    fn button(id: &str) -> StoredTheme {
        themed(
            id,
            json!({ "format": 1, "name": id, "colors": { "light": { "button": "#0B7A53" } } }),
        )
    }

    #[test]
    fn одна_кнопка_меняется_на_всех_экранах() {
        let css = style(&button("a"), Scope::All);
        for surface in SURFACES {
            assert!(css.contains(&format!(
                "[data-surface=\"{surface}\"][data-theme=\"light\"]"
            )));
        }
        assert!(css.contains("--btn:#0b7a53;--btn-ink:#ffffff"), "{css}");
        assert!(!css.contains("\"dark\"") && !css.contains("--bg:"), "{css}");
        assert!(!css.contains("font"), "{css}");
    }

    #[test]
    fn тема_мини_приложения_не_задевает_другие_экраны() {
        let theme = themed(
            "a",
            json!({
                "format": 1, "name": "А",
                "colors": { "dark": { "background": "#000000", "card": "#111111", "text": "#FFFFFF" } },
                "radius": { "card": 0, "field": 1 },
                "font": [{ "file": "fonts/a.woff2", "weight": [400, 800] }],
            }),
        );
        let css = style(&theme, Scope::Mini);
        assert!(
            !css.contains("landing") && !css.contains("cabinet"),
            "{css}"
        );
        assert!(
            css.contains("--r-card:0px;--r-field:1px;--r-field-in:0px"),
            "{css}"
        );
        assert!(css.contains("url(\"/api/public/theme/0123456789abcdef.woff2\")"));
        assert!(css.contains("font-weight:400 800"));
    }

    #[test]
    fn на_оплате_остаётся_встроенный_шрифт() {
        let theme = themed(
            "a",
            json!({ "format": 1, "name": "А", "font": [{ "file": "fonts/a.woff2" }] }),
        );
        let css = style(&theme, Scope::All);
        let pay = css.lines().last().unwrap();
        for place in [
            ".gp",
            "main[data-part=\"pay\"]",
            ".mn-page.plans",
            ".mn-page.topup",
        ] {
            assert!(pay.contains(place), "{pay}");
        }
        assert!(
            pay.ends_with(&format!("{{font-family:{BUILT_IN_FONT}}}")),
            "{pay}"
        );
    }

    #[test]
    fn ошибки_называются_вместе_и_с_местом() {
        let found = problems(json!({
            "format": 1,
            "name": "",
            "colors": {
                "light": { "button": "red", "bg": "#fff" },
                "dark": { "button": "#FFFFFF", "button_text": "#EEEEEE" },
            },
            "radius": { "card": 99 },
            "logo": "../logo.png",
            "font": [{ "file": "a.ttf", "weight": 5 }],
            "css": "x",
        }));
        let places: Vec<&str> = found.iter().map(|(place, _)| place.as_str()).collect();
        assert_eq!(
            places,
            [
                "css",
                "name",
                "colors.light.bg",
                "colors.light.button",
                "colors.dark.button_text",
                "radius.card",
                "font[1].file",
                "font[1].weight",
                "logo",
            ]
        );
    }

    #[test]
    fn значения_не_протаскивают_css_и_адреса() {
        for bad in [
            "#fff;}body{display:none",
            "url(https://example.com/a)",
            "rgba(0,0,0,0)",
            "transparent",
            "#FFFFFF00",
            "var(--x)",
            "",
        ] {
            let found = problems(
                json!({ "format": 1, "name": "А", "colors": { "light": { "button": bad } } }),
            );
            assert_eq!(found[0].0, "colors.light.button", "{bad}");
        }
        for bad in ["/etc/a.png", "../a.png", "a.html"] {
            let found = problems(json!({ "format": 1, "name": "А", "logo": bad }));
            assert_eq!(found[0].0, "logo", "{bad}");
        }
        let name = "Тема \"}</style><script>";
        let theme = themed(
            "a",
            json!({ "format": 1, "name": name, "font": [{ "file": "fonts/a.woff2" }] }),
        );
        assert!(!style(&theme, Scope::All).contains("script"));
    }

    #[test]
    fn нечитаемый_текст_не_принимается() {
        let found = problems(json!({
            "format": 1, "name": "А",
            "colors": { "light": { "background": "#FFFFFF", "card": "#FFFFFF", "text": "#FFFFFF" } },
        }));
        assert_eq!(found[0].0, "colors.light.text");
        assert!(
            found[0].1.contains("контраст 1,0, нужен от 4,5"),
            "{found:?}"
        );
        let found = problems(json!({
            "format": 1, "name": "А", "colors": { "light": { "background": "#FFFFFF" } },
        }));
        assert_eq!(found[0].0, "colors.light");
    }

    #[test]
    fn подобранные_цвета_всегда_читаются() {
        let shades = [0u8, 60, 118, 119, 128, 190, 255];
        for r in shades {
            for g in shades {
                for b in shades {
                    let fill = Rgb(r, g, b);
                    assert!(contrast(ink_on(fill), fill) >= CONTRAST_MIN, "{fill:?}");
                }
            }
        }
        for (page, card, text) in [
            ("#101010", "#202020", "#C8C8C8"),
            ("#FFFFFF", "#F0F0F0", "#555555"),
        ] {
            let base = Base {
                background: Color::parse(page).unwrap(),
                card: Color::parse(card).unwrap(),
                text: Color::parse(text).unwrap(),
                soft: None,
                line: None,
                text_second: None,
                text_muted: None,
            };
            let mut vars = Vars::new();
            base_vars(&base, false, &mut vars);
            for name in ["ink-2", "muted", "ok", "warn", "bad"] {
                let (_, value) = vars.iter().find(|(known, _)| *known == name).unwrap();
                let ink = Rgb::parse(value).unwrap();
                assert!(contrast(ink, base.card.0) >= CONTRAST_MIN, "{name} {value}");
                assert!(contrast(ink, base.background.0) >= CONTRAST_MIN, "{name}");
            }
        }
    }

    #[test]
    fn чужой_формат_и_сломанный_json_объясняются() {
        assert_eq!(problems(json!({ "format": 2, "name": "А" }))[0].0, "format");
        assert_eq!(problems(json!({ "format": 1, "name": "А" })).len(), 1);
        let broken = parse(b"{\n\"format\": 1,,\n}", false).unwrap_err();
        assert_eq!(broken[0].place.as_deref(), Some("строка 2"));
        assert!(parse(b"[]", false).is_err() && parse(b"", false).is_err());
    }

    #[test]
    fn хранится_прежняя_тема_и_можно_вернуться() {
        let mut themes = Themes::default();
        for (day, id) in [(1, "a"), (2, "b"), (3, "c")] {
            themes.draft = Some(button(id));
            assert!(themes.apply(Scope::Mini, at(day)));
        }
        assert_eq!(themes.ids(), ["c", "b"]);
        assert!(!themes.apply(Scope::All, at(4)));
        assert!(!themes.restore("a", at(4)));
        assert!(themes.restore("b", at(4)));
        assert_eq!(themes.ids(), ["b", "c"]);
        assert_eq!(themes.current.as_ref().unwrap().scope, Scope::Mini);
        assert!(themes.reset() && !themes.reset());
        assert_eq!(themes.current, None);
        assert_eq!(themes.ids(), ["b"]);
        themes.draft = Some(button("b"));
        themes.apply(Scope::All, at(5));
        assert_eq!(themes.ids(), ["b"]);
        let kept: Themes = serde_json::from_value(serde_json::to_value(&themes).unwrap()).unwrap();
        assert_eq!(kept, themes);
    }

    #[test]
    fn стандартное_оформление_подходит_как_тема() {
        for design in [
            ClientDesign::Accent,
            ClientDesign::Mono,
            ClientDesign::Amber,
        ] {
            let manifest = standard(design, "Мой сервис", Some("logo.png")).to_string();
            let spec = parse(manifest.as_bytes(), false).unwrap();
            assert!(spec.light.base.is_some() && spec.dark.button.is_some());
            assert_eq!(spec.logo.as_deref(), Some("logo.png"));
        }
    }

    #[test]
    fn стили_принимаются_по_именам_а_картинки_по_содержимому() {
        for path in [
            "style.css",
            "landing.css",
            "cabinet.css",
            "mini.css",
            "connect.css",
        ] {
            assert_eq!(role(path), FileRole::Style);
        }
        for path in ["pay.css", "css/mini.css", "a.js", "a.html", "a.ttf"] {
            assert_eq!(role(path), FileRole::Foreign);
        }
        assert_eq!(role("@mini.css"), FileRole::Foreign);
        let only_style = json!({ "format": 1, "name": "А" }).to_string();
        assert!(parse(only_style.as_bytes(), true).is_ok());
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><rect width='1' height='1'/></svg>";
        assert_eq!(check_image(svg).unwrap().0, ImageKind::Svg);
        for bad in [
            "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1' onload='alert(1)'/>",
            "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><script>1</script></svg>",
            "<html></html>",
            "",
        ] {
            assert!(check_image(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(Scope::Mini.covers(Screen::Mini) && !Scope::Mini.covers(Screen::Connect));
    }

    #[test]
    fn шрифт_проверяется_по_содержимому() {
        let mut font = b"wOF2\0\x01\0\0\0\0\0\x10abcd".to_vec();
        assert_eq!(check_font(&font), Ok(()));
        font.push(0);
        assert!(check_font(&font).is_err());
        assert!(check_font(b"<svg>").is_err());
        assert!(check_logo(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err());
    }
}
