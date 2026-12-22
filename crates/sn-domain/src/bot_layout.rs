use crate::bot_content::{BUTTON_MAX, ButtonStyle};
use crate::client::Locale;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const ROW_MAX: usize = 3;
pub const LINKS_MAX: usize = 8;
pub const LINK_PREFIX: &str = "link.";
pub const LINK_ID_MAX: usize = 16;
pub const LINK_URL_MAX: usize = 512;

pub const MODULE_CALLBACK_PREFIX: &str = "xm";

pub fn valid_module(id: &str) -> bool {
    (2..=40).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub type Rows = Vec<Vec<String>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    Menu,
    Subscription,
    Connect,
    Referral,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    #[default]
    All,
    Subscribed,
    Unsubscribed,
}

impl Audience {
    pub fn is_all(&self) -> bool {
        *self == Audience::All
    }

    pub fn admits(self, subscribed: bool) -> bool {
        match self {
            Audience::All => true,
            Audience::Subscribed => subscribed,
            Audience::Unsubscribed => !subscribed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Slot {
    pub key: &'static str,
    pub audience: Audience,
    pub when: &'static str,
}

const fn slot(key: &'static str, audience: Audience, when: &'static str) -> Slot {
    Slot {
        key,
        audience,
        when,
    }
}

pub static MENU: [Slot; 18] = [
    slot(
        "menu.btn.app",
        Audience::All,
        "Если включено мини-приложение и у сайта адрес с https",
    ),
    slot(
        "menu.btn.subscription",
        Audience::Subscribed,
        "Клиентам с подпиской",
    ),
    slot(
        "menu.btn.trial",
        Audience::Unsubscribed,
        "Клиентам без подписки, пока они не брали пробный период. Если каждый вариант даётся отдельно — пока есть что взять",
    ),
    slot(
        "menu.btn.buy",
        Audience::Unsubscribed,
        "Клиентам без подписки",
    ),
    slot(
        "menu.btn.extend",
        Audience::Subscribed,
        "Клиентам с подпиской, действующей или закончившейся",
    ),
    slot(
        "menu.btn.balance",
        Audience::All,
        "Если включено пополнение баланса или у клиента на балансе есть деньги",
    ),
    slot(
        "menu.btn.promo",
        Audience::All,
        "Если включён модуль «Промокоды»",
    ),
    slot(
        "menu.btn.options",
        Audience::All,
        "Если включён модуль «Доп. опции»",
    ),
    slot(
        "menu.btn.gifts",
        Audience::All,
        "Если включён модуль «Подарочные подписки»",
    ),
    slot(
        "menu.btn.referral",
        Audience::All,
        "Если включён модуль «Рефералы»",
    ),
    slot("menu.btn.contests", Audience::All, "Пока идёт конкурс"),
    slot(
        "menu.btn.roulette",
        Audience::All,
        "Если включены модуль «Рулетка» и мини-приложение",
    ),
    slot(
        "menu.btn.modules",
        Audience::All,
        "Если у включённого внешнего модуля есть своя кнопка в боте",
    ),
    slot(
        "menu.btn.documents",
        Audience::All,
        "Если добавлены документы",
    ),
    slot("menu.btn.support", Audience::All, "Всегда"),
    slot(
        "menu.btn.email",
        Audience::All,
        "Если настроена «Почта» и открыт вход в кабинет на сайте",
    ),
    slot(
        "menu.btn.language",
        Audience::All,
        "Если включён английский язык",
    ),
    slot(
        "menu.btn.connect",
        Audience::All,
        "Если включены «Подключение прямо в боте» и «Кнопка в главном меню»",
    ),
];

pub static SUBSCRIPTION: [Slot; 10] = [
    slot(
        "sub.btn.connect",
        Audience::All,
        "Если у подписки есть ссылка",
    ),
    slot(
        "sub.btn.copy_link",
        Audience::All,
        "Если у подписки есть ссылка",
    ),
    slot(
        "sub.btn.other_device",
        Audience::All,
        "Если включена «Кнопка „Подключить другое устройство“» на экране «Подключение» и подписка действует",
    ),
    slot(
        "sub.btn.devices",
        Audience::All,
        "Если подписка связана с Remnawave",
    ),
    slot(
        "sub.btn.locations",
        Audience::All,
        "Если у тарифа подписки заполнен текст «Локации»",
    ),
    slot(
        "sub.btn.reissue",
        Audience::All,
        "Если подписка связана с Remnawave и включено «Выпускать новую ссылку подписки»",
    ),
    slot("sub.btn.extend", Audience::All, "Всегда"),
    slot(
        "sub.btn.renewal_off",
        Audience::All,
        "Если подписку продлевает платёжная система, например Lava.top",
    ),
    slot(
        "sub.btn.all",
        Audience::All,
        "Если у клиента две подписки или больше",
    ),
    slot("common.btn.menu", Audience::All, "Всегда"),
];

pub static CONNECT: [Slot; 7] = [
    slot(
        "connect.btn.auto",
        Audience::All,
        "Если у приложения для iPhone или Android есть ссылка добавления",
    ),
    slot(
        "connect.btn.copy",
        Audience::All,
        "Если ссылка подписки не длиннее 256 знаков",
    ),
    slot(
        "connect.btn.ios",
        Audience::All,
        "Если у приложения для iPhone есть кнопка установки",
    ),
    slot(
        "connect.btn.android",
        Audience::All,
        "Если у приложения для Android есть кнопка установки",
    ),
    slot(
        "connect.btn.other",
        Audience::All,
        "Если есть приложения для компьютеров или телевизоров",
    ),
    slot("connect.btn.page", Audience::All, "Всегда"),
    slot("common.btn.menu", Audience::All, "Всегда"),
];

pub static REFERRAL: [Slot; 6] = [
    slot(
        "ref.btn.cancel_withdrawal",
        Audience::All,
        "Если у клиента есть заявка на вывод, которую ещё не начали выплачивать",
    ),
    slot(
        "ref.btn.transfer",
        Audience::All,
        "Если на реферальном балансе есть деньги",
    ),
    slot(
        "ref.btn.withdraw",
        Audience::All,
        "Если вывод включён и на реферальном балансе есть деньги",
    ),
    slot(
        "ref.btn.share",
        Audience::All,
        "Если у бота есть ссылка-приглашение",
    ),
    slot("ref.btn.buy", Audience::All, "Всегда, когда включена"),
    slot("common.btn.menu", Audience::All, "Всегда"),
];

impl Screen {
    pub const ALL: [Screen; 4] = [
        Screen::Menu,
        Screen::Subscription,
        Screen::Connect,
        Screen::Referral,
    ];

    pub fn stored_apart(self) -> bool {
        self == Screen::Referral
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Screen::Menu => "menu",
            Screen::Subscription => "subscription",
            Screen::Connect => "connect",
            Screen::Referral => "referral",
        }
    }

    pub fn parse(raw: &str) -> Option<Screen> {
        Screen::ALL.into_iter().find(|s| s.as_str() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Screen::Menu => "Главное меню",
            Screen::Subscription => "Подписка",
            Screen::Connect => "Подключение",
            Screen::Referral => "Пригласить друга",
        }
    }

    pub fn slots(self) -> &'static [Slot] {
        match self {
            Screen::Menu => &MENU,
            Screen::Subscription => &SUBSCRIPTION,
            Screen::Connect => &CONNECT,
            Screen::Referral => &REFERRAL,
        }
    }

    pub fn slot(self, key: &str) -> Option<&'static Slot> {
        self.slots().iter().find(|s| s.key == key)
    }

    pub fn audience_choice(self, key: &str) -> bool {
        self == Screen::Menu
            && (is_link_key(key) || self.slot(key).is_some_and(|s| s.audience.is_all()))
    }

    pub fn standard(self, columns: usize) -> Rows {
        match self {
            Screen::Menu => MENU
                .chunks(columns.clamp(1, ROW_MAX))
                .map(|chunk| chunk.iter().map(|s| s.key.to_string()).collect())
                .collect(),
            Screen::Subscription => vec![
                vec!["sub.btn.connect".into()],
                vec!["sub.btn.copy_link".into()],
                vec!["sub.btn.other_device".into()],
                vec!["sub.btn.devices".into()],
                vec!["sub.btn.locations".into()],
                vec!["sub.btn.reissue".into()],
                vec!["sub.btn.extend".into()],
                vec!["sub.btn.renewal_off".into()],
                vec!["sub.btn.all".into(), "common.btn.menu".into()],
            ],
            Screen::Connect | Screen::Referral => self
                .slots()
                .iter()
                .map(|s| vec![s.key.to_string()])
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuFacts {
    pub miniapp: bool,
    pub connect: bool,
    pub subscribed: bool,
    pub trial: bool,
    pub trial_again: bool,
    pub balance: bool,
    pub promo: bool,
    pub options: bool,
    pub gifts: bool,
    pub referral: bool,
    pub contests: bool,
    pub roulette: bool,
    pub modules: bool,
    pub documents: bool,
    pub email: bool,
    pub language: bool,
}

impl MenuFacts {
    pub fn shows(&self, key: &str) -> bool {
        match key {
            "menu.btn.app" => self.miniapp,
            "menu.btn.connect" => self.connect,
            "menu.btn.subscription" | "menu.btn.extend" => self.subscribed,
            "menu.btn.trial" => self.trial && (!self.subscribed || self.trial_again),
            "menu.btn.buy" => !self.subscribed,
            "menu.btn.balance" => self.balance,
            "menu.btn.promo" => self.promo,
            "menu.btn.options" => self.options,
            "menu.btn.gifts" => self.gifts,
            "menu.btn.referral" => self.referral,
            "menu.btn.contests" => self.contests,
            "menu.btn.roulette" => self.roulette && self.miniapp,
            "menu.btn.modules" => self.modules,
            "menu.btn.documents" => self.documents,
            "menu.btn.support" => true,
            "menu.btn.email" => self.email,
            "menu.btn.language" => self.language,
            _ => false,
        }
    }

    pub fn keys(&self) -> Vec<&'static str> {
        MENU.iter()
            .map(|s| s.key)
            .filter(|key| self.shows(key))
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubscriptionFacts {
    pub link: bool,
    pub other_device: bool,
    pub remna: bool,
    pub locations: bool,
    pub reissue: bool,
    pub renewal: bool,
    pub many: bool,
}

impl SubscriptionFacts {
    pub fn shows(&self, key: &str) -> bool {
        match key {
            "sub.btn.connect" | "sub.btn.copy_link" => self.link,
            "sub.btn.other_device" => self.link && self.other_device,
            "sub.btn.devices" => self.remna,
            "sub.btn.locations" => self.locations,
            "sub.btn.reissue" => self.remna && self.reissue,
            "sub.btn.renewal_off" => self.renewal,
            "sub.btn.all" => self.many,
            "sub.btn.extend" | "common.btn.menu" => true,
            _ => false,
        }
    }

    pub fn keys(&self) -> Vec<&'static str> {
        SUBSCRIPTION
            .iter()
            .map(|s| s.key)
            .filter(|key| self.shows(key))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuMode {
    #[default]
    Classic,
    Web,
}

impl MenuMode {
    pub fn is_classic(&self) -> bool {
        *self == MenuMode::Classic
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AppSection {
    pub path: &'static str,
    pub title: &'static str,
}

const fn section(path: &'static str, title: &'static str) -> AppSection {
    AppSection { path, title }
}

pub const APP_HOME: AppSection = section("", "Главная");
pub const APP_PROFILE: AppSection = section("/profile", "Профиль");
pub const APP_FRIENDS: AppSection = section("/friends", "Друзья");

pub fn app_section(key: &str) -> Option<AppSection> {
    Some(match key {
        "menu.btn.app" | "menu.btn.subscription" => APP_HOME,
        "menu.btn.trial" => section("/trial", "Пробный период"),
        "menu.btn.buy" | "menu.btn.extend" => section("/plans", "Тарифы"),
        "menu.btn.balance" => section("/topup", "Пополнение"),
        "menu.btn.promo" => section("/promo", "Промокод"),
        "menu.btn.options" => section("/addons", "Докупить"),
        "menu.btn.gifts" => section("/gifts", "Подарки"),
        "menu.btn.referral" => APP_PROFILE,
        "menu.btn.roulette" => section("/roulette", "Рулетка"),
        "menu.btn.support" => section("/support", "Поддержка"),
        "menu.btn.email" => section("/profile/email", "Почта"),
        "menu.btn.language" => section("/profile/language", "Язык"),
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkButton {
    pub key: String,
    pub screen: Screen,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_en: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_screen: Option<crate::bot_screens::ScreenRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Audience::is_all")]
    pub show: Audience,
}

impl LinkButton {
    pub fn label(&self, locale: Locale) -> &str {
        match locale {
            Locale::En if !self.text_en.is_empty() => &self.text_en,
            _ => &self.text,
        }
    }
}

pub fn is_link_key(key: &str) -> bool {
    key.strip_prefix(LINK_PREFIX).is_some_and(|id| {
        !id.is_empty()
            && id.len() <= LINK_ID_MAX
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

pub fn link_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("укажите ссылку".into());
    }
    let url = if let Some(name) = raw.strip_prefix('@') {
        format!("https://t.me/{name}")
    } else if starts_with_ignore_case(raw, "t.me/") {
        format!("https://{raw}")
    } else {
        raw.to_string()
    };
    if url.chars().count() > LINK_URL_MAX {
        return Err(format!("ссылка длиннее {LINK_URL_MAX} символов"));
    }
    let forbidden = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(
                c,
                '"' | '\'' | '<' | '>' | '`' | '\\' | '{' | '}' | '|' | '^'
            )
    };
    if url.chars().any(forbidden) {
        return Err("в ссылке не должно быть пробелов, кавычек и скобок".into());
    }
    if starts_with_ignore_case(&url, "https://") {
        let rest = &url["https://".len()..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..end];
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        let host_ok = host.contains('.')
            && host
                .chars()
                .all(|c| c.is_alphanumeric() || c == '.' || c == '-')
            && !host.starts_with(['.', '-'])
            && !host.ends_with(['.', '-']);
        let port_ok = port.is_none_or(|p| {
            p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|n| n > 0)
        });
        if !host_ok || !port_ok {
            return Err("в ссылке нет адреса сайта".into());
        }
        return Ok(format!("https://{rest}"));
    }
    if starts_with_ignore_case(&url, "tg://") {
        let rest = &url["tg://".len()..];
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let command = &rest[..end];
        if command.is_empty()
            || !command
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("после tg:// нужна команда Telegram, например tg://proxy?…".into());
        }
        return Ok(format!("tg://{rest}"));
    }
    Err("нужна ссылка https://… или tg://…, подойдут и t.me/… и @канал".into())
}

fn one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn clean_links(raw: &[LinkButton]) -> Result<Vec<LinkButton>, String> {
    for screen in Screen::ALL {
        if raw.iter().filter(|link| link.screen == screen).count() > LINKS_MAX {
            return Err(format!(
                "На экране «{}» не больше {LINKS_MAX} своих кнопок",
                screen.title()
            ));
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for (index, link) in raw.iter().enumerate() {
        let key = link.key.trim().to_string();
        if !is_link_key(&key) {
            return Err(format!("У своей кнопки {} неверный ключ", index + 1));
        }
        if !seen.insert(key.clone()) {
            return Err(format!("Своя кнопка {key} указана дважды"));
        }
        let text = one_line(&link.text);
        if text.is_empty() {
            return Err(format!("У своей кнопки {} нет надписи", index + 1));
        }
        let name = format!("Кнопка «{text}»");
        let text_en = one_line(&link.text_en);
        for label in [&text, &text_en] {
            if label.chars().count() > BUTTON_MAX {
                return Err(format!("{name}: надпись длиннее {BUTTON_MAX} символов"));
            }
        }
        let url = if link.open_screen.is_some() {
            if link.screen != Screen::Menu || !link.url.is_empty() {
                return Err(format!(
                    "{name}: свой экран открывается из главного меню без ссылки"
                ));
            }
            String::new()
        } else {
            link_url(&link.url).map_err(|why| format!("{name}: {why}"))?
        };
        if !link.show.is_all() && !link.screen.audience_choice(&key) {
            return Err(format!(
                "{name}: выбрать, кому показывать, можно только в главном меню"
            ));
        }
        out.push(LinkButton {
            key,
            screen: link.screen,
            open_screen: link.open_screen.clone(),
            text,
            text_en,
            url,
            style: link.style,
            hidden: link.hidden,
            show: link.show,
        });
    }
    Ok(out)
}

pub fn link_keys<'a>(
    links: impl IntoIterator<Item = &'a LinkButton>,
    screen: Screen,
) -> Vec<&'a str> {
    links
        .into_iter()
        .filter(|link| link.screen == screen)
        .map(|link| link.key.as_str())
        .collect()
}

pub fn arrange<'a, T>(rows: &[Vec<String>], present: Vec<(&'a str, T)>) -> Vec<Vec<T>> {
    let mut left: Vec<Option<(&'a str, T)>> = present.into_iter().map(Some).collect();
    let mut out = Vec::new();
    for row in rows {
        let mut line = Vec::new();
        for key in row {
            for item in left.iter_mut() {
                if item.as_ref().is_some_and(|(k, _)| *k == key.as_str())
                    && let Some((_, value)) = item.take()
                {
                    line.push(value);
                }
            }
        }
        let mut line = line.into_iter().peekable();
        while line.peek().is_some() {
            out.push(line.by_ref().take(ROW_MAX).collect());
        }
    }
    for (_, value) in left.into_iter().flatten() {
        out.push(vec![value]);
    }
    out
}

pub fn stack<T>(rows: &[Vec<String>], present: Vec<(&str, T)>) -> Vec<Vec<T>> {
    let mut left = present;
    let mut out = Vec::new();
    for row in rows {
        let (mine, rest): (Vec<_>, Vec<_>) = left
            .into_iter()
            .partition(|(key, _)| row.iter().any(|k| k == key));
        left = rest;
        let lines = arrange(std::slice::from_ref(row), mine);
        if row.len() == 1 {
            out.extend(lines.into_iter().flatten().map(|value| vec![value]));
        } else {
            out.extend(lines);
        }
    }
    out.extend(left.into_iter().map(|(_, value)| vec![value]));
    out
}

pub fn pack<T>(present: Vec<(&str, T)>, columns: usize) -> Vec<Vec<T>> {
    let mut items = present.into_iter().map(|(_, value)| value).peekable();
    let mut out = Vec::new();
    while items.peek().is_some() {
        out.push(items.by_ref().take(columns.clamp(1, ROW_MAX)).collect());
    }
    out
}

fn known<'a>(screen: Screen, own: &[&'a str], key: &str) -> Option<&'a str> {
    screen
        .slot(key)
        .map(|s| s.key)
        .or_else(|| own.iter().copied().find(|k| *k == key))
}

fn every<'a>(screen: Screen, own: &[&'a str]) -> impl Iterator<Item = &'a str> {
    screen
        .slots()
        .iter()
        .map(|s| s.key)
        .chain(own.iter().copied())
}

pub fn normalize(screen: Screen, rows: &[Vec<String>], own: &[&str]) -> Rows {
    let mut seen = BTreeSet::new();
    let mut out: Rows = Vec::new();
    for row in rows {
        let line: Vec<String> = row
            .iter()
            .filter_map(|key| known(screen, own, key))
            .filter(|key| seen.insert(*key))
            .map(str::to_string)
            .collect();
        for chunk in line.chunks(ROW_MAX) {
            out.push(chunk.to_vec());
        }
    }
    for key in every(screen, own) {
        if !seen.contains(key) {
            out.push(vec![key.to_string()]);
        }
    }
    out
}

pub fn standard_with(screen: Screen, columns: usize, own: &[&str]) -> Rows {
    match screen {
        Screen::Menu => every(screen, own)
            .collect::<Vec<_>>()
            .chunks(columns.clamp(1, ROW_MAX))
            .map(|chunk| chunk.iter().map(|key| key.to_string()).collect())
            .collect(),
        Screen::Subscription | Screen::Connect | Screen::Referral => {
            let mut rows = screen.standard(columns);
            rows.extend(own.iter().map(|key| vec![key.to_string()]));
            rows
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutProblem {
    Unknown(String),
    Twice(String),
    Crowded(usize),
}

impl LayoutProblem {
    pub fn message(&self, screen: Screen) -> String {
        match self {
            LayoutProblem::Unknown(key) => {
                format!("На экране «{}» нет кнопки {key}", screen.title())
            }
            LayoutProblem::Twice(key) => {
                format!("Кнопка {key} стоит на экране «{}» дважды", screen.title())
            }
            LayoutProblem::Crowded(row) => format!(
                "Экран «{}», ряд {row}: в ряду не больше {ROW_MAX} кнопок",
                screen.title()
            ),
        }
    }
}

pub fn clean(screen: Screen, rows: &[Vec<String>], own: &[&str]) -> Result<Rows, LayoutProblem> {
    let mut seen = BTreeSet::new();
    let mut out: Rows = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.len() > ROW_MAX {
            return Err(LayoutProblem::Crowded(index + 1));
        }
        let mut line = Vec::new();
        for raw in row {
            let key = raw.trim();
            let found =
                known(screen, own, key).ok_or_else(|| LayoutProblem::Unknown(key.to_string()))?;
            if !seen.insert(found) {
                return Err(LayoutProblem::Twice(key.to_string()));
            }
            line.push(found.to_string());
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    for key in every(screen, own) {
        if !seen.contains(key) {
            out.push(vec![key.to_string()]);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(raw: &[&[&str]]) -> Rows {
        raw.iter()
            .map(|row| row.iter().map(|k| k.to_string()).collect())
            .collect()
    }

    #[test]
    fn раскладка_ставит_кнопки_по_рядам_и_сжимает_пустые_места() {
        let layout = rows(&[&["a", "b"], &["c"], &["d", "e", "f"]]);
        let present = vec![("f", 6), ("a", 1), ("c", 3), ("e", 5)];
        assert_eq!(
            arrange(&layout, present),
            vec![vec![1], vec![3], vec![5, 6]]
        );
    }

    #[test]
    fn кнопки_модулей_встают_на_место_своей_ячейки() {
        let layout = rows(&[&["a", "mods"], &["b"]]);
        let present = vec![("a", 1), ("mods", 2), ("mods", 3), ("b", 4)];
        assert_eq!(arrange(&layout, present), vec![vec![1, 2, 3], vec![4]]);
        let layout = rows(&[&["a", "b", "mods"]]);
        let present = vec![("a", 1), ("b", 2), ("mods", 3), ("mods", 4)];
        assert_eq!(arrange(&layout, present), vec![vec![1, 2, 3], vec![4]]);
    }

    #[test]
    fn кнопки_одной_ячейки_стоят_столбиком_пока_ячейка_одна_в_ряду() {
        let layout = rows(&[&["auto"], &["copy", "ios"]]);
        let present = vec![
            ("auto", 1),
            ("auto", 2),
            ("copy", 3),
            ("ios", 4),
            ("ios", 5),
            ("ios", 6),
            ("new", 7),
        ];
        assert_eq!(
            stack(&layout, present),
            vec![vec![1], vec![2], vec![3, 4, 5], vec![6], vec![7]]
        );
    }

    #[test]
    fn новая_кнопка_не_теряется_а_встаёт_в_конец() {
        let layout = rows(&[&["b", "a"]]);
        let present = vec![("a", 1), ("b", 2), ("new", 3), ("newer", 4)];
        assert_eq!(
            arrange(&layout, present),
            vec![vec![2, 1], vec![3], vec![4]]
        );
    }

    #[test]
    fn удалённая_из_кода_кнопка_пропускается() {
        let layout = rows(&[&["gone", "a"], &["gone2"], &["b"]]);
        let present = vec![("a", 1), ("b", 2)];
        assert_eq!(arrange(&layout, present), vec![vec![1], vec![2]]);
    }

    #[test]
    fn ряд_длиннее_трёх_кнопок_делится_при_показе() {
        let layout = rows(&[&["a", "b", "c", "d", "e"]]);
        let present = vec![("a", 1), ("b", 2), ("c", 3), ("d", 4), ("e", 5)];
        assert_eq!(arrange(&layout, present), vec![vec![1, 2, 3], vec![4, 5]]);
    }

    #[test]
    fn без_своей_раскладки_кнопки_идут_подряд_по_колонкам() {
        let present = vec![("a", 1), ("b", 2), ("c", 3)];
        assert_eq!(pack(present.clone(), 2), vec![vec![1, 2], vec![3]]);
        assert_eq!(pack(present.clone(), 1), vec![vec![1], vec![2], vec![3]]);
        assert_eq!(pack(present, 0), vec![vec![1], vec![2], vec![3]]);
        assert!(pack(Vec::<(&str, u8)>::new(), 2).is_empty());
    }

    #[test]
    fn кнопка_в_раскладке_дважды_показывается_один_раз() {
        let layout = rows(&[&["a", "a"], &["a", "b"]]);
        let present = vec![("a", 1), ("b", 2)];
        assert_eq!(arrange(&layout, present), vec![vec![1], vec![2]]);
    }

    #[test]
    fn стандартная_раскладка_меню_по_одной_и_по_две() {
        let one = Screen::Menu.standard(1);
        assert_eq!(one.len(), MENU.len());
        assert!(one.iter().all(|row| row.len() == 1));
        assert_eq!(one[0], vec!["menu.btn.app".to_string()]);
        let two = Screen::Menu.standard(2);
        assert_eq!(two.len(), MENU.len().div_ceil(2));
        assert_eq!(
            two[1],
            vec!["menu.btn.trial".to_string(), "menu.btn.buy".to_string()]
        );
        assert_eq!(Screen::Menu.standard(9).first().map(Vec::len), Some(3));
        assert_eq!(
            Screen::Subscription.standard(2).last(),
            Some(&vec![
                "sub.btn.all".to_string(),
                "common.btn.menu".to_string()
            ])
        );
    }

    #[test]
    fn пробный_при_подписке_виден_только_с_отдельными_вариантами() {
        let facts = |trial, subscribed, trial_again| MenuFacts {
            trial,
            subscribed,
            trial_again,
            ..MenuFacts::default()
        };
        assert!(facts(true, false, false).shows("menu.btn.trial"));
        assert!(!facts(true, true, false).shows("menu.btn.trial"));
        assert!(facts(true, true, true).shows("menu.btn.trial"));
        assert!(!facts(false, true, true).shows("menu.btn.trial"));
    }

    #[test]
    fn проверка_раскладки_ловит_лишнее_и_дописывает_недостающее() {
        let crowded = rows(&[&[
            "menu.btn.app",
            "menu.btn.buy",
            "menu.btn.trial",
            "menu.btn.support",
        ]]);
        assert_eq!(
            clean(Screen::Menu, &crowded, &[]),
            Err(LayoutProblem::Crowded(1))
        );
        assert!(
            LayoutProblem::Crowded(1)
                .message(Screen::Menu)
                .contains("не больше 3")
        );
        assert_eq!(
            clean(
                Screen::Menu,
                &rows(&[&["menu.btn.app", "sub.btn.all"]]),
                &[]
            ),
            Err(LayoutProblem::Unknown("sub.btn.all".into()))
        );
        assert_eq!(
            clean(
                Screen::Menu,
                &rows(&[&["menu.btn.app"], &["menu.btn.app"]]),
                &[]
            ),
            Err(LayoutProblem::Twice("menu.btn.app".into()))
        );
        let cleaned = clean(
            Screen::Subscription,
            &rows(&[&[], &["common.btn.menu", " sub.btn.extend "]]),
            &[],
        )
        .unwrap();
        assert_eq!(cleaned[0], vec!["common.btn.menu", "sub.btn.extend"]);
        assert_eq!(cleaned.len(), 1 + SUBSCRIPTION.len() - 2);
        assert_eq!(cleaned.concat().len(), SUBSCRIPTION.len());
    }

    #[test]
    fn старая_раскладка_приводится_к_текущим_кнопкам() {
        let saved = rows(&[
            &["menu.btn.support", "gone", "menu.btn.support"],
            &[
                "menu.btn.app",
                "menu.btn.buy",
                "menu.btn.trial",
                "menu.btn.email",
            ],
        ]);
        let view = normalize(Screen::Menu, &saved, &[]);
        assert_eq!(view[0], vec!["menu.btn.support"]);
        assert_eq!(
            view[1],
            vec!["menu.btn.app", "menu.btn.buy", "menu.btn.trial"]
        );
        assert_eq!(view[2], vec!["menu.btn.email"]);
        assert_eq!(view.concat().len(), MENU.len());
        assert!(view.iter().all(|row| row.len() <= ROW_MAX));
    }

    #[test]
    fn видимость_кнопок_меню_зависит_от_подписки_и_модулей() {
        let fresh = MenuFacts {
            trial: true,
            promo: true,
            ..MenuFacts::default()
        };
        assert_eq!(
            fresh.keys(),
            vec![
                "menu.btn.trial",
                "menu.btn.buy",
                "menu.btn.promo",
                "menu.btn.support"
            ]
        );
        let subscribed = MenuFacts {
            subscribed: true,
            trial: true,
            roulette: true,
            ..MenuFacts::default()
        };
        assert_eq!(
            subscribed.keys(),
            vec![
                "menu.btn.subscription",
                "menu.btn.extend",
                "menu.btn.support"
            ]
        );
        let sub = SubscriptionFacts {
            link: true,
            other_device: false,
            remna: false,
            locations: false,
            reissue: true,
            renewal: false,
            many: false,
        };
        assert_eq!(
            sub.keys(),
            vec![
                "sub.btn.connect",
                "sub.btn.copy_link",
                "sub.btn.extend",
                "common.btn.menu"
            ]
        );
        let other = SubscriptionFacts {
            other_device: true,
            ..sub.clone()
        };
        assert_eq!(other.keys()[2], "sub.btn.other_device");
        assert_eq!(other.keys().len(), sub.keys().len() + 1);
        let no_link = SubscriptionFacts {
            link: false,
            ..other
        };
        assert!(!no_link.shows("sub.btn.other_device"));
        let many = SubscriptionFacts { many: true, ..sub };
        assert_eq!(
            many.keys(),
            vec![
                "sub.btn.connect",
                "sub.btn.copy_link",
                "sub.btn.extend",
                "sub.btn.all",
                "common.btn.menu"
            ]
        );
    }

    #[test]
    fn кому_показывать_пускает_по_подписке_и_по_умолчанию_всем() {
        assert_eq!(Audience::default(), Audience::All);
        for subscribed in [false, true] {
            assert!(Audience::All.admits(subscribed));
            assert_eq!(Audience::Subscribed.admits(subscribed), subscribed);
            assert_eq!(Audience::Unsubscribed.admits(subscribed), !subscribed);
        }
        for (audience, raw) in [
            (Audience::All, "all"),
            (Audience::Subscribed, "subscribed"),
            (Audience::Unsubscribed, "unsubscribed"),
        ] {
            assert_eq!(serde_json::to_value(audience).unwrap(), raw);
            assert_eq!(
                serde_json::from_value::<Audience>(serde_json::json!(raw)).unwrap(),
                audience
            );
        }
        assert!(serde_json::from_value::<Audience>(serde_json::json!("trial")).is_err());
    }

    #[test]
    fn кому_показывать_выбирают_только_у_кнопок_меню_для_всех() {
        for key in [
            "menu.btn.app",
            "menu.btn.balance",
            "menu.btn.options",
            "menu.btn.referral",
            "menu.btn.roulette",
            "menu.btn.modules",
            "menu.btn.support",
            "link.site",
        ] {
            assert!(Screen::Menu.audience_choice(key), "{key}");
        }
        for key in [
            "menu.btn.subscription",
            "menu.btn.trial",
            "menu.btn.buy",
            "menu.btn.extend",
            "menu.btn.gone",
            "sub.btn.all",
            "link.",
        ] {
            assert!(!Screen::Menu.audience_choice(key), "{key}");
        }
        for key in ["sub.btn.all", "sub.btn.extend", "link.help"] {
            assert!(!Screen::Subscription.audience_choice(key), "{key}");
        }
        let fixed: Vec<&str> = MENU
            .iter()
            .filter(|s| !s.audience.is_all())
            .map(|s| s.key)
            .collect();
        assert_eq!(
            fixed,
            vec![
                "menu.btn.subscription",
                "menu.btn.trial",
                "menu.btn.buy",
                "menu.btn.extend"
            ]
        );
    }

    #[test]
    fn режим_меню_по_умолчанию_классический_и_не_пишется_в_настройку() {
        use crate::bot_content::ContentConfig;
        let old: ContentConfig = serde_json::from_value(serde_json::json!({
            "buttons": { "menu.btn.balance": { "hidden": true } }
        }))
        .unwrap();
        assert_eq!(old.menu_mode, MenuMode::Classic);
        assert!(
            serde_json::to_value(&old)
                .unwrap()
                .get("menu_mode")
                .is_none()
        );
        let web: ContentConfig =
            serde_json::from_value(serde_json::json!({ "menu_mode": "web" })).unwrap();
        assert_eq!(web.menu_mode, MenuMode::Web);
        assert_eq!(serde_json::to_value(&web).unwrap()["menu_mode"], "web");
        assert!(
            serde_json::from_value::<ContentConfig>(serde_json::json!({ "menu_mode": "tabs" }))
                .is_err()
        );
    }

    #[test]
    fn у_раздела_мини_приложения_свой_адрес() {
        let paths: Vec<(&str, Option<&str>)> = MENU
            .iter()
            .map(|s| (s.key, app_section(s.key).map(|a| a.path)))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("menu.btn.app", Some("")),
                ("menu.btn.subscription", Some("")),
                ("menu.btn.trial", Some("/trial")),
                ("menu.btn.buy", Some("/plans")),
                ("menu.btn.extend", Some("/plans")),
                ("menu.btn.balance", Some("/topup")),
                ("menu.btn.promo", Some("/promo")),
                ("menu.btn.options", Some("/addons")),
                ("menu.btn.gifts", Some("/gifts")),
                ("menu.btn.referral", Some("/profile")),
                ("menu.btn.contests", None),
                ("menu.btn.roulette", Some("/roulette")),
                ("menu.btn.modules", None),
                ("menu.btn.documents", None),
                ("menu.btn.support", Some("/support")),
                ("menu.btn.email", Some("/profile/email")),
                ("menu.btn.language", Some("/profile/language")),
                ("menu.btn.connect", None),
            ]
        );
        assert!(SUBSCRIPTION.iter().all(|s| app_section(s.key).is_none()));
        assert!(
            MENU.iter()
                .filter_map(|s| app_section(s.key))
                .all(|a| !a.title.is_empty() && (a.path.is_empty() || a.path.starts_with('/')))
        );
    }

    #[test]
    fn у_каждой_кнопки_раскладки_есть_текст_в_каталоге() {
        for screen in Screen::ALL {
            assert_eq!(Screen::parse(screen.as_str()), Some(screen));
            for s in screen.slots() {
                let entry = crate::bot_content::entry(s.key)
                    .unwrap_or_else(|| panic!("нет кнопки {} в каталоге", s.key));
                assert_eq!(entry.kind, crate::bot_content::EntryKind::Button);
                assert!(!s.when.is_empty());
            }
        }
    }

    fn link(key: &str, screen: Screen, text: &str, url: &str) -> LinkButton {
        LinkButton {
            open_screen: None,
            key: key.into(),
            screen,
            text: text.into(),
            text_en: String::new(),
            url: url.into(),
            style: None,
            hidden: false,
            show: Audience::All,
        }
    }

    #[test]
    fn ссылка_своей_кнопки_только_https_или_tg() {
        let proxy = "tg://proxy?server=1.2.3.4&port=443&secret=dd0123456789abcdef0123456789abcdef";
        for (raw, wanted) in [
            (
                "https://vpn.example.com/docs",
                "https://vpn.example.com/docs",
            ),
            (
                " HTTPS://Example.com:8443/a?b=c#d ",
                "https://Example.com:8443/a?b=c#d",
            ),
            (
                "t.me/proxy?server=1.2.3.4&port=443&secret=ee00",
                "https://t.me/proxy?server=1.2.3.4&port=443&secret=ee00",
            ),
            ("@stealth_news", "https://t.me/stealth_news"),
            (proxy, proxy),
            (
                "TG://resolve?domain=stealth_news",
                "tg://resolve?domain=stealth_news",
            ),
            ("https://сайт.рф/правила", "https://сайт.рф/правила"),
        ] {
            assert_eq!(link_url(raw).as_deref(), Ok(wanted), "{raw}");
        }
        let long = format!("https://example.com/{}", "a".repeat(LINK_URL_MAX));
        for raw in [
            "",
            "http://example.com",
            "ftp://example.com",
            "javascript:alert(1)",
            "example.com",
            "https://",
            "https://example",
            "https://exa mple.com",
            "https://example.com/\"x\"",
            "https://example.com:99999",
            "tg://",
            "tg://?server=1",
            long.as_str(),
        ] {
            assert!(link_url(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn свои_кнопки_проверяются_и_приводятся_к_одной_строке() {
        let mut site = link(
            "link.site",
            Screen::Menu,
            "  Наш   сайт ",
            "t.me/stealth_news",
        );
        site.text_en = " Our site ".into();
        site.style = Some(ButtonStyle::Success);
        let cleaned = clean_links(&[site]).unwrap();
        assert_eq!(cleaned[0].text, "Наш сайт");
        assert_eq!(cleaned[0].text_en, "Our site");
        assert_eq!(cleaned[0].url, "https://t.me/stealth_news");
        assert_eq!(cleaned[0].style, Some(ButtonStyle::Success));
        assert_eq!(cleaned[0].label(Locale::En), "Our site");
        let plain = link(
            "link.docs",
            Screen::Menu,
            "Документы",
            "https://example.com",
        );
        assert_eq!(plain.label(Locale::En), "Документы");
        assert_eq!(plain.label(Locale::Ru), "Документы");

        let broken = [
            (
                link("menu.btn.buy", Screen::Menu, "Сайт", "https://example.com"),
                "неверный ключ",
            ),
            (
                link("link.Site", Screen::Menu, "Сайт", "https://example.com"),
                "неверный ключ",
            ),
            (
                link("link.site", Screen::Menu, "  ", "https://example.com"),
                "нет надписи",
            ),
            (
                link(
                    "link.site",
                    Screen::Menu,
                    &"я".repeat(BUTTON_MAX + 1),
                    "https://example.com",
                ),
                "длиннее 64",
            ),
            (
                link("link.site", Screen::Menu, "Сайт", "http://example.com"),
                "Кнопка «Сайт»: нужна ссылка",
            ),
        ];
        for (button, why) in broken {
            let err = clean_links(&[button]).unwrap_err();
            assert!(err.contains(why), "{err}");
        }
        let twice = [
            link("link.site", Screen::Menu, "Сайт", "https://example.com"),
            link(
                "link.site",
                Screen::Subscription,
                "Сайт",
                "https://example.com",
            ),
        ];
        assert!(clean_links(&twice).unwrap_err().contains("дважды"));

        let many = |screen: Screen, from: usize, count: usize| -> Vec<LinkButton> {
            (from..from + count)
                .map(|n| {
                    link(
                        &format!("link.n{n}"),
                        screen,
                        "Ссылка",
                        "https://example.com",
                    )
                })
                .collect()
        };
        let full = [
            many(Screen::Menu, 0, LINKS_MAX),
            many(Screen::Subscription, 100, LINKS_MAX),
        ]
        .concat();
        assert_eq!(clean_links(&full).unwrap().len(), 2 * LINKS_MAX);
        let crowded = many(Screen::Menu, 0, LINKS_MAX + 1);
        assert!(clean_links(&crowded).unwrap_err().contains("не больше 8"));
    }

    #[test]
    fn своей_кнопке_в_меню_можно_выбрать_кому_её_показывать() {
        let mut site = link("link.site", Screen::Menu, "Сайт", "https://example.com");
        site.show = Audience::Unsubscribed;
        assert_eq!(
            clean_links(&[site]).unwrap()[0].show,
            Audience::Unsubscribed
        );
        let mut help = link(
            "link.help",
            Screen::Subscription,
            "Инструкция",
            "https://example.com",
        );
        assert_eq!(clean_links(&[help.clone()]).unwrap()[0].show, Audience::All);
        help.show = Audience::Subscribed;
        assert!(
            clean_links(&[help])
                .unwrap_err()
                .contains("кому показывать, можно только в главном меню")
        );
    }

    #[test]
    fn свои_кнопки_встают_в_раскладку_своего_экрана() {
        let own = ["link.site", "link.proxy"];
        let saved = rows(&[&["link.proxy", "menu.btn.support"], &["menu.btn.app"]]);
        let cleaned = clean(Screen::Menu, &saved, &own).unwrap();
        assert_eq!(cleaned[0], vec!["link.proxy", "menu.btn.support"]);
        assert_eq!(cleaned.last(), Some(&vec!["link.site".to_string()]));
        assert_eq!(cleaned.concat().len(), MENU.len() + own.len());
        assert_eq!(
            clean(Screen::Menu, &rows(&[&["link.gone"]]), &own),
            Err(LayoutProblem::Unknown("link.gone".into()))
        );
        assert_eq!(
            clean(Screen::Subscription, &rows(&[&["link.site"]]), &[]),
            Err(LayoutProblem::Unknown("link.site".into()))
        );
        assert_eq!(
            clean(Screen::Menu, &rows(&[&["link.site", "link.site"]]), &own),
            Err(LayoutProblem::Twice("link.site".into()))
        );

        let old = rows(&[&["link.gone", "link.site"], &["menu.btn.buy"]]);
        let view = normalize(Screen::Menu, &old, &["link.site", "link.new"]);
        assert_eq!(view[0], vec!["link.site"]);
        assert_eq!(view[1], vec!["menu.btn.buy"]);
        assert_eq!(view.last(), Some(&vec!["link.new".to_string()]));
        assert!(!view.concat().contains(&"link.gone".to_string()));

        let menu = standard_with(Screen::Menu, 2, &own);
        assert_eq!(menu.concat().len(), MENU.len() + own.len());
        assert_eq!(menu.last(), Some(&own.map(str::to_string).to_vec()));
        assert_eq!(
            menu[menu.len() - 2],
            vec![
                "menu.btn.language".to_string(),
                "menu.btn.connect".to_string()
            ]
        );
        let sub = standard_with(Screen::Subscription, 1, &own);
        assert_eq!(
            &sub[..sub.len() - 2],
            Screen::Subscription.standard(1).as_slice()
        );
        assert_eq!(sub[sub.len() - 2], vec!["link.site"]);
        assert_eq!(
            standard_with(Screen::Menu, 1, &[]),
            Screen::Menu.standard(1)
        );
        let links = [
            link("link.site", Screen::Menu, "Сайт", "https://example.com"),
            link(
                "link.help",
                Screen::Subscription,
                "Инструкция",
                "https://example.com",
            ),
        ];
        assert_eq!(link_keys(&links, Screen::Menu), vec!["link.site"]);
        assert_eq!(link_keys(&links, Screen::Subscription), vec!["link.help"]);
    }

    #[test]
    fn кнопки_реферального_экрана_идут_по_порядку_и_по_одной_в_ряду() {
        assert_eq!(
            Screen::Referral.standard(2),
            rows(&[
                &["ref.btn.cancel_withdrawal"],
                &["ref.btn.transfer"],
                &["ref.btn.withdraw"],
                &["ref.btn.share"],
                &["ref.btn.buy"],
                &["common.btn.menu"],
            ])
        );
        assert!(!Screen::Referral.audience_choice("ref.btn.share"));
    }

    #[test]
    fn ссылки_реферального_экрана_лежат_отдельно_чтобы_прошлая_версия_прочла_настройку() {
        use crate::bot_content::{Content, ContentConfig};
        let mut config = ContentConfig::default();
        config.set_links(vec![
            link(
                "link.help",
                Screen::Referral,
                "Инструкции",
                "https://example.com",
            ),
            link("link.site", Screen::Menu, "Сайт", "https://example.com"),
        ]);
        let stored = serde_json::to_value(&config).unwrap();
        assert_eq!(stored["links"].as_array().unwrap().len(), 1);
        assert_eq!(stored["links"][0]["screen"], "menu");
        assert_eq!(stored["screen_links"][0]["screen"], "referral");
        assert_eq!(
            link_keys(config.all_links(), Screen::Referral),
            vec!["link.help"]
        );
        let content = Content::new(config);
        assert_eq!(content.links(Screen::Referral).count(), 1);
        assert_eq!(content.links(Screen::Menu).count(), 1);
    }

    #[test]
    fn свои_кнопки_хранятся_в_настройке_бота_и_не_пишутся_пустыми() {
        use crate::bot_content::{Content, ContentConfig};
        let empty = serde_json::to_value(ContentConfig::default()).unwrap();
        assert!(empty.get("links").is_none(), "{empty}");
        let config: ContentConfig = serde_json::from_value(serde_json::json!({
            "links": [
                { "key": "link.site", "screen": "menu", "text": "Сайт", "url": "https://example.com" },
                { "key": "link.help", "screen": "subscription", "text": "Инструкция",
                  "text_en": "How to connect", "url": "https://example.com/help",
                  "style": "primary", "hidden": true }
            ]
        }))
        .unwrap();
        let stored = serde_json::to_value(&config).unwrap();
        assert!(stored["links"][0].get("text_en").is_none(), "{stored}");
        assert!(stored["links"][0].get("hidden").is_none(), "{stored}");
        assert_eq!(stored["links"][1]["style"], "primary");
        let content = Content::new(config);
        let menu: Vec<&str> = content
            .links(Screen::Menu)
            .map(|l| l.key.as_str())
            .collect();
        assert_eq!(menu, vec!["link.site"]);
        assert!(content.links(Screen::Subscription).all(|l| l.hidden));
    }
}
