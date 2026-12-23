use crate::bot_content::{
    BUTTON_MAX, ButtonStyle, CAPTION_MAX, EMOJI_ID_MAX, ImageSlot, TEXT_MAX, escape,
    normalize_static_markup, placeholders, visible_len,
};
use crate::bot_layout::{MENU, ROW_MAX, link_url};
use crate::client::Locale;
use crate::module::ModuleId;
use crate::subscription::{AdminStatus, Subscription, admin_status};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const FORMAT: u32 = 1;
pub const PREFIX: &str = "scr";
pub const SUPPORT_PRESS: &str = "scr:sup";
pub const SCREENS_MAX: usize = 30;
pub const BUTTONS_MAX: usize = 24;
pub const NAME_MAX: usize = 48;
pub const DEPTH_MAX: usize = 4;
pub const HISTORY_MAX: usize = 5;
pub const CALLBACK_MAX: usize = 64;
pub const DRAFT_BYTES_MAX: usize = 256 * 1024;
pub const SUPPORT_COMMAND: &str = "support";
pub const SUBSCRIPTIONS_COMMAND: &str = "subscriptions";
pub const REFERRAL_COMMAND: &str = "referral";
pub const TAKEN_COMMANDS: [&str; 7] = [
    "start",
    "language",
    "lang",
    "paysupport",
    "emoji",
    SUBSCRIPTIONS_COMMAND,
    REFERRAL_COMMAND,
];
const ID_DIGITS_MAX: usize = 6;
const FILL_SLACK: usize = 96;

pub const DEVICES_KEY: &str = "sub.btn.devices";
pub const SUPPORT_KEY: &str = "menu.btn.support";
const MODULES_KEY: &str = "menu.btn.modules";
const STANDARD_MARK: &str = "n";

pub const VAR_TELEGRAM_ID: &str = "telegram_id";
pub const VAR_USERNAME: &str = "telegram_username";
pub const VAR_ACTIVE: &str = "active_subscriptions_count";
pub const VAR_VISIBLE: &str = "visible_subscriptions_count";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Variable {
    pub name: &'static str,
    pub hint: &'static str,
    pub sample: &'static str,
}

pub const VARIABLES: [Variable; 4] = [
    Variable {
        name: VAR_TELEGRAM_ID,
        hint: "Telegram ID клиента моноширинным шрифтом: нажатие копирует его",
        sample: "123456789",
    },
    Variable {
        name: VAR_USERNAME,
        hint: "Ник в Telegram без @. Если ника нет, строка с ним пропадёт целиком",
        sample: "username",
    },
    Variable {
        name: VAR_ACTIVE,
        hint: "Сколько подписок действует сейчас: срок не вышел и нет блокировки",
        sample: "1",
    },
    Variable {
        name: VAR_VISIBLE,
        hint: "Сколько подписок в списке бота, вместе с истёкшими",
        sample: "2",
    },
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schema {
    #[serde(default)]
    pub screens: Vec<ScreenDef>,
    #[serde(default)]
    pub entries: Entries,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entries {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenDef {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_en: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageSlot>,
    #[serde(default)]
    pub rows: Vec<Vec<ButtonDef>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonDef {
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_en: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(default, skip_serializing_if = "Show::is_always")]
    pub show: Show,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum Show {
    #[default]
    Always,
    Subscribed,
    Unsubscribed,
    Active,
    Inactive,
    Trial,
    Module {
        module: ModuleId,
    },
}

impl Show {
    pub fn is_always(&self) -> bool {
        *self == Show::Always
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Screen { screen: String },
    Url { url: String },
    Document { document: String },
    SupportContact,
    SupportTicket,
    Documents,
    Standard { button: String },
    Back,
    Menu,
}

impl Action {
    fn exit(&self) -> bool {
        matches!(self, Action::Screen { .. } | Action::Back | Action::Menu)
    }
}

pub fn standard_keys() -> impl Iterator<Item = &'static str> {
    MENU.iter()
        .map(|slot| slot.key)
        .filter(|key| *key != MODULES_KEY)
        .chain([DEVICES_KEY])
}

fn standard_key(key: &str) -> Option<&'static str> {
    standard_keys().find(|known| *known == key)
}

fn standard_code(key: &'static str) -> &'static str {
    key.rsplit('.').next().unwrap_or(key)
}

fn id_number(id: &str, letter: char) -> Option<u32> {
    let digits = id.strip_prefix(letter)?;
    if digits.is_empty()
        || digits.len() > ID_DIGITS_MAX
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    digits.parse().ok()
}

pub fn screen_number(id: &str) -> Option<u32> {
    id_number(id, 's')
}

pub fn button_number(id: &str) -> Option<u32> {
    id_number(id, 'b')
}

impl Schema {
    pub fn screen(&self, id: &str) -> Option<&ScreenDef> {
        self.screens.iter().find(|s| s.id == id)
    }

    pub fn buttons(&self) -> impl Iterator<Item = (&ScreenDef, &ButtonDef)> {
        self.screens
            .iter()
            .flat_map(|s| s.rows.iter().flatten().map(move |b| (s, b)))
    }

    pub fn reachable(&self, from: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([from.to_string()]);
        while let Some(id) = queue.pop_front() {
            let Some(screen) = self.screen(&id) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            for button in screen.rows.iter().flatten() {
                if let Action::Screen { screen: next } = &button.action
                    && !seen.contains(next)
                {
                    queue.push_back(next.clone());
                }
            }
        }
        seen
    }

    pub fn help(&self) -> BTreeSet<String> {
        self.entries
            .support
            .as_deref()
            .map(|id| self.reachable(id))
            .unwrap_or_default()
    }

    pub fn top_number(&self) -> u32 {
        self.screens
            .iter()
            .filter_map(|s| screen_number(&s.id))
            .chain(self.buttons().filter_map(|(_, b)| button_number(&b.id)))
            .max()
            .unwrap_or(0)
    }

    pub fn screen_ids(&self) -> BTreeSet<&str> {
        self.screens.iter().map(|s| s.id.as_str()).collect()
    }

    pub fn uses_documents(&self) -> bool {
        self.buttons()
            .any(|(_, b)| matches!(b.action, Action::Document { .. }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    Direct(ScreenRef),
    Support,
    Open {
        rev: u64,
        screen: String,
        back: Vec<String>,
    },
    Standard {
        rev: u64,
        key: &'static str,
        trail: Vec<String>,
    },
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ScreenRef(String);

impl ScreenRef {
    pub fn new(bot: i64, screen: &str) -> Option<Self> {
        (bot > 0 && screen_number(screen).is_some()).then(|| Self(format!("scr:go:{bot}:{screen}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn screen_for(&self, bot: i64) -> Option<&str> {
        let (id, screen) = self.0.strip_prefix("scr:go:")?.split_once(':')?;
        (id.parse().ok() == Some(bot)).then_some(screen)
    }
}

impl TryFrom<String> for ScreenRef {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value
            .strip_prefix("scr:go:")
            .and_then(|s| s.split_once(':'))
            .and_then(|(bot, screen)| Self::new(bot.parse().ok()?, screen))
            .filter(|target| target.0 == value)
            .ok_or("Неверный адрес своего экрана")
    }
}

pub fn is_press(data: &str) -> bool {
    data == PREFIX || data.starts_with("scr:")
}

pub fn parse(data: &str) -> Option<Press> {
    if !is_press(data) {
        return None;
    }
    let Some(rest) = data.strip_prefix("scr:") else {
        return Some(Press::Broken);
    };
    if rest == "sup" {
        return Some(Press::Support);
    }
    if rest.starts_with("go:") {
        return Some(
            ScreenRef::try_from(data.to_owned())
                .map(Press::Direct)
                .unwrap_or(Press::Broken),
        );
    }
    if let Some(rest) = rest
        .strip_prefix(STANDARD_MARK)
        .and_then(|r| r.strip_prefix(':'))
    {
        return Some(parse_standard(rest).unwrap_or(Press::Broken));
    }
    let mut parts = rest.split(':');
    let (Some(rev), Some(screen)) = (parts.next(), parts.next()) else {
        return Some(Press::Broken);
    };
    let back = parts.next().unwrap_or("");
    if parts.next().is_some() {
        return Some(Press::Broken);
    }
    let Ok(rev) = rev.parse::<u64>() else {
        return Some(Press::Broken);
    };
    if screen_number(screen).is_none() {
        return Some(Press::Broken);
    }
    let back: Vec<String> = if back.is_empty() {
        Vec::new()
    } else {
        back.split('.').map(str::to_string).collect()
    };
    if back.len() > DEPTH_MAX || back.iter().any(|id| screen_number(id).is_none()) {
        return Some(Press::Broken);
    }
    Some(Press::Open {
        rev,
        screen: screen.to_string(),
        back,
    })
}

fn parse_standard(rest: &str) -> Option<Press> {
    let mut parts = rest.split(':');
    let rev = parts.next()?.parse::<u64>().ok()?;
    let code = parts.next()?;
    let key = standard_keys().find(|key| standard_code(key) == code)?;
    let trail: Vec<String> = parts.next()?.split('.').map(str::to_string).collect();
    let fits = trail.len() <= DEPTH_MAX + 1 && trail.iter().all(|id| screen_number(id).is_some());
    (fits && parts.next().is_none()).then_some(Press::Standard { rev, key, trail })
}

fn standard_data(rev: u64, key: &'static str, trail: &[String]) -> String {
    let mut from = trail.len().saturating_sub(DEPTH_MAX + 1);
    loop {
        let data = format!(
            "{PREFIX}:{STANDARD_MARK}:{rev}:{}:{}",
            standard_code(key),
            trail[from..].join(".")
        );
        if data.len() <= CALLBACK_MAX || from + 1 >= trail.len() {
            return data;
        }
        from += 1;
    }
}

pub fn open_data(rev: u64, screen: &str, back: &[String]) -> String {
    let mut back: Vec<&str> = back.iter().map(String::as_str).collect();
    while back.len() > DEPTH_MAX {
        back.remove(0);
    }
    loop {
        let data = if back.is_empty() {
            format!("{PREFIX}:{rev}:{screen}")
        } else {
            format!("{PREFIX}:{rev}:{screen}:{}", back.join("."))
        };
        if data.len() <= CALLBACK_MAX || back.is_empty() {
            return data;
        }
        back.remove(0);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub title: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    Chat,
    Link(String),
    App(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standard {
    pub caption: String,
    pub opens: Result<Opens, Hide>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub standard: Option<BTreeMap<&'static str, Standard>>,
    pub subscribed: Option<bool>,
    pub active: Option<bool>,
    pub trial: Option<bool>,
    pub modules: BTreeSet<ModuleId>,
    pub support_link: Option<String>,
    pub tickets: bool,
    pub documents: BTreeMap<String, Doc>,
    pub documents_listed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Values {
    pub telegram_id: i64,
    pub username: Option<String>,
    pub active: Option<usize>,
    pub visible: Option<usize>,
    pub unavailable: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hide {
    NoSubscription,
    HasSubscription,
    NoActive,
    HasActive,
    NoTrial,
    ModuleOff,
    Unknown,
    NoSupportLink,
    NoTickets,
    NoDocuments,
    DocumentMissing,
    DocumentNoLink,
    ScreenMissing,
    StandardOff,
    NoDevices,
    NoLabel,
}

impl Hide {
    pub fn message(self) -> &'static str {
        match self {
            Hide::NoSubscription => "у клиента нет подписки",
            Hide::HasSubscription => "у клиента есть подписка",
            Hide::NoActive => "нет действующей подписки",
            Hide::HasActive => "есть действующая подписка",
            Hide::NoTrial => "пробный период взять нельзя",
            Hide::ModuleOff => "модуль выключен",
            Hide::Unknown => "не удалось прочитать подписки клиента",
            Hide::NoSupportLink => "не указана ссылка поддержки",
            Hide::NoTickets => "обращения в боте выключены, работает только ссылка",
            Hide::NoDocuments => "документов нет",
            Hide::DocumentMissing => "документ удалён",
            Hide::DocumentNoLink => "у документа нет ссылки: не указан адрес сайта",
            Hide::ScreenMissing => "экрана, на который ведёт кнопка, нет",
            Hide::StandardOff => "функция выключена или недоступна этому клиенту",
            Hide::NoDevices => "у клиента нет подписки, у которой видны устройства",
            Hide::NoLabel => "у кнопки нет подписи",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Target {
    Callback(String),
    Url(String),
    WebApp(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub button: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hidden {
    pub button: String,
    pub text: String,
    pub reason: Hide,
    pub why: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rendered {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageSlot>,
    pub rows: Vec<Vec<Shown>>,
    pub hidden: Vec<Hidden>,
}

fn text_in(screen: &ScreenDef, locale: Locale) -> &str {
    match locale {
        Locale::En if !screen.text_en.trim().is_empty() => &screen.text_en,
        _ => &screen.text,
    }
}

fn label_in(button: &ButtonDef, locale: Locale, facts: &Facts) -> String {
    let own = match locale {
        Locale::En if !button.text_en.trim().is_empty() => button.text_en.trim(),
        _ => button.text.trim(),
    };
    if !own.is_empty() {
        return own.to_string();
    }
    match &button.action {
        Action::Document { document } => facts
            .documents
            .get(document)
            .map(|d| d.title.clone())
            .unwrap_or_default(),
        Action::Standard { button } => facts
            .standard
            .as_ref()
            .and_then(|all| all.get(button.as_str()))
            .map(|s| s.caption.clone())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn shown_for(show: Show, facts: &Facts) -> Result<(), Hide> {
    let want = |fact: Option<bool>, value: bool, no: Hide| match fact {
        Some(v) if v == value => Ok(()),
        Some(_) => Err(no),
        None => Err(Hide::Unknown),
    };
    match show {
        Show::Always => Ok(()),
        Show::Subscribed => want(facts.subscribed, true, Hide::NoSubscription),
        Show::Unsubscribed => want(facts.subscribed, false, Hide::HasSubscription),
        Show::Active => want(facts.active, true, Hide::NoActive),
        Show::Inactive => want(facts.active, false, Hide::HasActive),
        Show::Trial => match facts.trial {
            Some(true) => Ok(()),
            Some(false) => Err(Hide::NoTrial),
            None => Err(Hide::Unknown),
        },
        Show::Module { module } => {
            if facts.modules.contains(&module) {
                Ok(())
            } else {
                Err(Hide::ModuleOff)
            }
        }
    }
}

fn target_of(
    schema: &Schema,
    rev: u64,
    screen: &ScreenDef,
    back: &[String],
    action: &Action,
    facts: &Facts,
) -> Result<Target, Hide> {
    match action {
        Action::Screen { screen: next } => {
            if schema.screen(next).is_none() {
                return Err(Hide::ScreenMissing);
            }
            let mut trail = back.to_vec();
            trail.push(screen.id.clone());
            Ok(Target::Callback(open_data(rev, next, &trail)))
        }
        Action::Url { url } => Ok(Target::Url(url.clone())),
        Action::Document { document } => match facts.documents.get(document) {
            None => Err(Hide::DocumentMissing),
            Some(Doc { url: None, .. }) => Err(Hide::DocumentNoLink),
            Some(Doc { url: Some(url), .. }) => Ok(Target::Url(url.clone())),
        },
        Action::SupportContact => facts
            .support_link
            .clone()
            .map(Target::Url)
            .ok_or(Hide::NoSupportLink),
        Action::SupportTicket => {
            if facts.tickets {
                Ok(Target::Callback("sup".into()))
            } else {
                Err(Hide::NoTickets)
            }
        }
        Action::Documents => {
            if facts.documents_listed {
                Ok(Target::Callback("docs".into()))
            } else {
                Err(Hide::NoDocuments)
            }
        }
        Action::Standard { button } => {
            let key = standard_key(button).ok_or(Hide::StandardOff)?;
            let mut trail = back.to_vec();
            trail.push(screen.id.clone());
            if key == SUPPORT_KEY
                && let Some(root) = schema.entries.support.as_deref()
            {
                return Ok(Target::Callback(open_data(rev, root, &trail)));
            }
            let known = facts.standard.as_ref().ok_or(Hide::Unknown)?;
            match &known.get(key).ok_or(Hide::StandardOff)?.opens {
                Ok(Opens::Chat) => Ok(Target::Callback(standard_data(rev, key, &trail))),
                Ok(Opens::Link(url)) => Ok(Target::Url(url.clone())),
                Ok(Opens::App(url)) => Ok(Target::WebApp(url.clone())),
                Err(hide) => Err(*hide),
            }
        }
        Action::Back => Ok(Target::Callback(match back.split_last() {
            Some((last, rest)) => open_data(rev, last, rest),
            None => "m".into(),
        })),
        Action::Menu => Ok(Target::Callback("m".into())),
    }
}

pub fn render(
    schema: &Schema,
    rev: u64,
    screen: &ScreenDef,
    back: &[String],
    locale: Locale,
    facts: &Facts,
    values: &Values,
) -> Rendered {
    let mut rows = Vec::new();
    let mut hidden = Vec::new();
    for row in &screen.rows {
        let mut shown = Vec::new();
        for button in row {
            let text = label_in(button, locale, facts);
            let target = shown_for(button.show, facts)
                .and_then(|()| target_of(schema, rev, screen, back, &button.action, facts));
            match target {
                Ok(target) if !text.is_empty() => shown.push(Shown {
                    button: button.id.clone(),
                    text,
                    emoji_id: button.emoji_id.clone(),
                    style: button.style,
                    target,
                }),
                Ok(_) => hidden.push(Hidden {
                    button: button.id.clone(),
                    text,
                    reason: Hide::NoLabel,
                    why: Hide::NoLabel.message(),
                }),
                Err(reason) => hidden.push(Hidden {
                    button: button.id.clone(),
                    text,
                    reason,
                    why: reason.message(),
                }),
            }
        }
        if !shown.is_empty() {
            rows.push(shown);
        }
    }
    Rendered {
        text: fill(text_in(screen, locale), values),
        image: screen.image,
        rows,
        hidden,
    }
}

pub fn counts_as_active(
    subscription: &Subscription,
    client_blocked: bool,
    now: DateTime<Utc>,
) -> bool {
    subscription.ended_at.is_none()
        && matches!(
            admin_status(Some(subscription), client_blocked, now),
            AdminStatus::Active | AdminStatus::Expiring | AdminStatus::Trial
        )
        && subscription.mirror.expire_at.is_none_or(|at| at > now)
}

pub fn needs(screen: &ScreenDef) -> Needs {
    let names: BTreeSet<String> = placeholders(&screen.text)
        .into_iter()
        .chain(placeholders(&screen.text_en))
        .collect();
    let standard = screen
        .rows
        .iter()
        .flatten()
        .any(|b| matches!(b.action, Action::Standard { .. }));
    let shows: Vec<Show> = screen.rows.iter().flatten().map(|b| b.show).collect();
    Needs {
        counts: names.contains(VAR_ACTIVE) || names.contains(VAR_VISIBLE),
        standard,
        subscriptions: standard
            || shows.iter().any(|s| {
                matches!(
                    s,
                    Show::Subscribed
                        | Show::Unsubscribed
                        | Show::Active
                        | Show::Inactive
                        | Show::Trial
                )
            }),
        trial: shows.contains(&Show::Trial),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Needs {
    pub counts: bool,
    pub subscriptions: bool,
    pub trial: bool,
    pub standard: bool,
}

pub fn fill(template: &str, values: &Values) -> String {
    let mut lines = Vec::new();
    let username = values
        .username
        .as_deref()
        .map(|u| u.trim().trim_start_matches('@'))
        .filter(|u| !u.is_empty());
    for line in template.split('\n') {
        if username.is_none() && line.contains("{telegram_username}") {
            continue;
        }
        lines.push(fill_line(line, values, username));
    }
    lines.join("\n")
}

fn count(value: Option<usize>, unavailable: &str) -> String {
    match value {
        Some(n) => n.to_string(),
        None => escape(unavailable),
    }
}

fn fill_line(line: &str, values: &Values, username: Option<&str>) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut rest = line;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let value = after.find('}').and_then(|end| {
            let value = match &after[..end] {
                VAR_TELEGRAM_ID => format!("<code>{}</code>", values.telegram_id),
                VAR_USERNAME => escape(username?),
                VAR_ACTIVE => count(values.active, &values.unavailable),
                VAR_VISIBLE => count(values.visible, &values.unavailable),
                _ => return None,
            };
            Some((value, end))
        });
        match value {
            Some((value, end)) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<String>,
    pub blocking: bool,
    pub message: String,
}

fn blocking(screen: Option<&str>, button: Option<&str>, message: impl Into<String>) -> Problem {
    Problem {
        screen: screen.map(str::to_string),
        button: button.map(str::to_string),
        blocking: true,
        message: message.into(),
    }
}

fn warning(screen: Option<&str>, button: Option<&str>, message: impl Into<String>) -> Problem {
    Problem {
        blocking: false,
        ..blocking(screen, button, message)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    pub documents: BTreeMap<String, Doc>,
    pub images: BTreeSet<ImageSlot>,
    pub english: bool,
    pub support_link: bool,
    pub tickets: bool,
    pub modules: BTreeSet<ModuleId>,
    pub taken_commands: Vec<String>,
    pub standard_off: BTreeMap<&'static str, String>,
}

pub fn check_draft(schema: &Schema) -> Result<(), Problem> {
    if schema.screens.len() > SCREENS_MAX {
        return Err(blocking(
            None,
            None,
            format!("Экранов не больше {SCREENS_MAX}"),
        ));
    }
    let mut screens = BTreeSet::new();
    let mut buttons = BTreeSet::new();
    for screen in &schema.screens {
        let at = Some(screen.id.as_str());
        if screen_number(&screen.id).is_none() || !screens.insert(screen.id.as_str()) {
            return Err(blocking(at, None, "У экрана неверный или повторный номер"));
        }
        if screen.name.chars().count() > NAME_MAX * 2
            || screen.text.chars().count() > TEXT_MAX * 2
            || screen.text_en.chars().count() > TEXT_MAX * 2
        {
            return Err(blocking(at, None, "Слишком длинный текст экрана"));
        }
        let total: usize = screen.rows.iter().map(Vec::len).sum();
        if total > BUTTONS_MAX {
            return Err(blocking(
                at,
                None,
                format!("На экране не больше {BUTTONS_MAX} кнопок"),
            ));
        }
        for button in screen.rows.iter().flatten() {
            let here = Some(button.id.as_str());
            if button_number(&button.id).is_none() || !buttons.insert(button.id.as_str()) {
                return Err(blocking(at, here, "У кнопки неверный или повторный номер"));
            }
            if button.text.chars().count() > BUTTON_MAX * 2
                || button.text_en.chars().count() > BUTTON_MAX * 2
            {
                return Err(blocking(at, here, "Слишком длинная подпись кнопки"));
            }
        }
    }
    Ok(())
}

fn check_text(raw: &str, english: bool) -> Result<String, String> {
    let lang = if english {
        " на английском"
    } else {
        ""
    };
    let raw = raw.replace("\r\n", "\n");
    if raw.chars().count() > TEXT_MAX {
        return Err(format!("Текст{lang} длиннее {TEXT_MAX} символов"));
    }
    let known: Vec<&str> = VARIABLES.iter().map(|v| v.name).collect();
    for name in placeholders(&raw) {
        if !known.contains(&name.as_str()) {
            return Err(format!(
                "В тексте{lang} нет переменной {{{name}}}. Можно: {}",
                known
                    .iter()
                    .map(|n| format!("{{{n}}}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if inside_tag(&raw) {
        return Err(format!(
            "Переменную в тексте{lang} нельзя ставить внутрь тега или ссылки"
        ));
    }
    let normalized =
        normalize_static_markup(&raw).map_err(|p| format!("Текст{lang}: {}", p.message()))?;
    let without: String = raw
        .split('\n')
        .filter(|line| !line.contains("{telegram_username}"))
        .collect::<Vec<_>>()
        .join("\n");
    if crate::bot_content::markup_plain(&without).trim().is_empty() {
        return Err(format!(
            "Текст{lang} не может состоять только из строки с {{telegram_username}}: без ника сообщение окажется пустым"
        ));
    }
    normalize_static_markup(&without).map_err(|_| {
        format!(
            "Строка с {{telegram_username}}{lang} разрывает оформление: без ника она исчезнет, закройте теги в той же строке"
        )
    })?;
    if visible_len(&normalized) + FILL_SLACK > TEXT_MAX {
        return Err(format!(
            "Текст{lang} почти не оставляет места для подстановок: сократите до {} символов",
            TEXT_MAX - FILL_SLACK
        ));
    }
    Ok(normalized)
}

fn inside_tag(raw: &str) -> bool {
    let mut depth = false;
    let bytes = raw.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' => depth = true,
            b'>' => depth = false,
            b'{' if depth => {
                let rest = &raw[index + 1..];
                if let Some(end) = rest.find('}')
                    && VARIABLES.iter().any(|v| v.name == &rest[..end])
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn check_label(raw: &str, english: bool) -> Result<String, String> {
    let lang = if english {
        " на английском"
    } else {
        ""
    };
    let text = raw.trim();
    if text.chars().count() > BUTTON_MAX {
        return Err(format!("Подпись{lang} длиннее {BUTTON_MAX} символов"));
    }
    if text.contains('\n') {
        return Err(format!("Подпись{lang} должна быть в одну строку"));
    }
    if !placeholders(text).is_empty() {
        return Err(format!("В подписи{lang} переменные не подставляются"));
    }
    Ok(text.to_string())
}

fn check_button(
    schema: &Schema,
    screen: &ScreenDef,
    raw: &ButtonDef,
    ctx: &Context,
    problems: &mut Vec<Problem>,
) -> ButtonDef {
    let at = Some(screen.id.as_str());
    let here = Some(raw.id.as_str());
    let mut button = raw.clone();
    match check_label(&raw.text, false) {
        Ok(text) => button.text = text,
        Err(message) => problems.push(blocking(at, here, message)),
    }
    match check_label(&raw.text_en, true) {
        Ok(text) => button.text_en = text,
        Err(message) => problems.push(blocking(at, here, message)),
    }
    let named = matches!(
        raw.action,
        Action::Document { .. } | Action::Standard { .. }
    );
    if button.text.is_empty() && !named {
        problems.push(blocking(at, here, "Укажите подпись кнопки"));
    }
    button.emoji_id = match raw.emoji_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(id) if id.len() <= EMOJI_ID_MAX && id.bytes().all(|b| b.is_ascii_digit()) => {
            Some(id.to_string())
        }
        Some(_) => {
            problems.push(blocking(
                at,
                here,
                "Код премиум-эмодзи — только цифры, его присылает бот по команде /emoji",
            ));
            None
        }
    };
    if let Show::Module { module } = raw.show
        && !ctx.modules.contains(&module)
    {
        problems.push(warning(
            at,
            here,
            format!(
                "Модуль «{}» выключен: кнопку сейчас никто не увидит",
                module.info().title
            ),
        ));
    }
    match &raw.action {
        Action::Screen { screen: next } => match schema.screen(next) {
            None => problems.push(blocking(at, here, "Кнопка ведёт на экран, которого нет")),
            Some(target) if target.id == screen.id => {
                problems.push(warning(at, here, "Кнопка открывает этот же экран"))
            }
            Some(_) => {}
        },
        Action::Url { url } => match link_url(url) {
            Ok(url) => button.action = Action::Url { url },
            Err(message) => problems.push(blocking(at, here, format!("Ссылка: {message}"))),
        },
        Action::Document { document } => match ctx.documents.get(document) {
            None => problems.push(blocking(
                at,
                here,
                "Документа нет в настройках: выберите другой",
            )),
            Some(Doc { url: None, .. }) => problems.push(warning(
                at,
                here,
                "У документа пока нет ссылки: укажите адрес сайта, иначе кнопка скрыта",
            )),
            Some(_) => {}
        },
        Action::SupportContact if !ctx.support_link => problems.push(warning(
            at,
            here,
            "Ссылка поддержки не указана: кнопка скрыта, пока её нет в настройках поддержки",
        )),
        Action::SupportTicket if !ctx.tickets => problems.push(warning(
            at,
            here,
            "Обращения в боте выключены: кнопка скрыта, пока их не включат",
        )),
        Action::Standard { button } => match standard_key(button) {
            None => problems.push(blocking(at, here, "Выберите, какую кнопку бота показать")),
            Some(SUPPORT_KEY) if schema.entries.support.as_deref() == at => {
                problems.push(warning(at, here, "Кнопка открывает этот же экран"))
            }
            Some(key) => {
                if let Some(why) = ctx.standard_off.get(key) {
                    problems.push(warning(at, here, format!("Кнопка скрыта. {why}")));
                }
            }
        },
        Action::Documents if ctx.documents.is_empty() => {
            problems.push(warning(at, here, "Документов нет: кнопка скрыта"))
        }
        _ => {}
    }
    if ctx.english && raw.text_en.trim().is_empty() && !button.text.is_empty() {
        problems.push(warning(
            at,
            here,
            "Нет подписи на английском: англоязычные увидят русскую",
        ));
    }
    button
}

pub fn prepare(schema: &Schema, ctx: &Context) -> (Schema, Vec<Problem>) {
    let mut problems = Vec::new();
    if let Err(problem) = check_draft(schema) {
        return (schema.clone(), vec![problem]);
    }
    if schema.screens.is_empty() {
        problems.push(blocking(None, None, "Создайте хотя бы один экран"));
    }
    let mut screens = Vec::with_capacity(schema.screens.len());
    let mut names = BTreeSet::new();
    for raw in &schema.screens {
        let at = Some(raw.id.as_str());
        let mut screen = raw.clone();
        let name = raw.name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            problems.push(blocking(at, None, "Укажите название экрана"));
        } else if name.chars().count() > NAME_MAX {
            problems.push(blocking(
                at,
                None,
                format!("Название длиннее {NAME_MAX} символов"),
            ));
        } else if !names.insert(name.to_lowercase()) {
            problems.push(blocking(at, None, "Экран с таким названием уже есть"));
        }
        screen.name = name;
        if raw.text.trim().is_empty() {
            problems.push(blocking(at, None, "Напишите текст экрана"));
        } else {
            match check_text(&raw.text, false) {
                Ok(text) => screen.text = text,
                Err(message) => problems.push(blocking(at, None, message)),
            }
        }
        if raw.text_en.trim().is_empty() {
            screen.text_en = String::new();
            if ctx.english && !raw.text.trim().is_empty() {
                problems.push(warning(
                    at,
                    None,
                    "Нет текста на английском: англоязычные увидят русский",
                ));
            }
        } else {
            match check_text(&raw.text_en, true) {
                Ok(text) => screen.text_en = text,
                Err(message) => problems.push(blocking(at, None, message)),
            }
        }
        if let Some(slot) = raw.image {
            if !ctx.images.contains(&slot) {
                problems.push(warning(
                    at,
                    None,
                    format!(
                        "Картинка «{}» не загружена: экран покажется без неё",
                        slot.title()
                    ),
                ));
            } else if visible_len(&screen.text) > CAPTION_MAX {
                problems.push(warning(
                    at,
                    None,
                    format!(
                        "С картинкой текст до {CAPTION_MAX} символов: длинный текст уйдёт без картинки"
                    ),
                ));
            }
        }
        let mut rows = Vec::new();
        for row in &raw.rows {
            if row.is_empty() {
                continue;
            }
            if row.len() > ROW_MAX {
                problems.push(blocking(
                    at,
                    None,
                    format!("В одном ряду не больше {ROW_MAX} кнопок"),
                ));
            }
            rows.push(
                row.iter()
                    .map(|button| check_button(schema, raw, button, ctx, &mut problems))
                    .collect::<Vec<_>>(),
            );
        }
        screen.rows = rows;
        let exit = screen
            .rows
            .iter()
            .flatten()
            .any(|b| b.show.is_always() && b.action.exit());
        if !exit {
            problems.push(blocking(
                at,
                None,
                "Тупик: добавьте видимую всем кнопку «Назад», «Главное меню» или переход на другой экран",
            ));
        }
        screens.push(screen);
    }
    let cleaned = Schema {
        screens,
        entries: schema.entries.clone(),
    };
    match cleaned.entries.support.as_deref() {
        Some(id) if cleaned.screen(id).is_none() => problems.push(blocking(
            None,
            None,
            "Экран для кнопки «Поддержка» удалён: выберите другой",
        )),
        Some(_) => {
            if ctx.taken_commands.iter().any(|c| c == SUPPORT_COMMAND) {
                problems.push(blocking(
                    None,
                    None,
                    format!("Команда /{SUPPORT_COMMAND} уже занята у этого бота"),
                ));
            }
            let help = cleaned.help();
            for screen in &cleaned.screens {
                if !help.contains(&screen.id) {
                    problems.push(warning(
                        Some(&screen.id),
                        None,
                        "Экран вне раздела «Поддержка». После публикации его можно добавить в главное меню или рассылку",
                    ));
                }
            }
        }
        None => {
            if !cleaned.screens.is_empty() {
                problems.push(warning(
                    None,
                    None,
                    "Кнопка «Поддержка» не открывает свой экран: после публикации она работает как раньше",
                ));
            }
        }
    }
    (cleaned, problems)
}

pub fn blocked(problems: &[Problem]) -> bool {
    problems.iter().any(|p| p.blocking)
}

#[cfg(test)]
mod tests;
