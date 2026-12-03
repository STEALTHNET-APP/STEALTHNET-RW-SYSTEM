use crate::money::{Currency, Money};
use serde::{Deserialize, Serialize};

pub const REMIND_DAYS: (u32, u32) = (1, 90);
pub const BONUS_LIMIT: i64 = 100_000;
pub const LINK_MAX: usize = 200;
pub const CHAT_MAX: usize = 64;
pub const TITLE_MAX: usize = 128;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelMode {
    #[default]
    Off,
    Suggest,
    Require,
}

impl ChannelMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            ChannelMode::Off => "off",
            ChannelMode::Suggest => "suggest",
            ChannelMode::Require => "require",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSettings {
    #[serde(default)]
    pub mode: ChannelMode,
    #[serde(default)]
    pub chat_id: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default = "ChannelSettings::default_remind")]
    pub remind_days: u32,
    #[serde(default)]
    pub bonus: Option<Money>,
}

impl Default for ChannelSettings {
    fn default() -> Self {
        ChannelSettings {
            mode: ChannelMode::Off,
            chat_id: None,
            title: None,
            username: None,
            link: None,
            remind_days: Self::default_remind(),
            bonus: None,
        }
    }
}

impl ChannelSettings {
    const fn default_remind() -> u32 {
        7
    }

    pub fn url(&self) -> Option<String> {
        if let Some(link) = self.link.as_deref().filter(|l| !l.is_empty()) {
            return Some(link.to_string());
        }
        self.username
            .as_deref()
            .filter(|u| !u.is_empty())
            .map(|u| format!("https://t.me/{u}"))
    }

    pub fn enabled(&self) -> bool {
        self.mode != ChannelMode::Off && self.chat_id.is_some() && self.url().is_some()
    }

    pub fn required(&self) -> bool {
        self.mode == ChannelMode::Require && self.enabled()
    }

    pub fn name(&self) -> String {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .or_else(|| self.username.as_ref().map(|u| format!("@{u}")))
            .unwrap_or_default()
    }

    pub fn chat_label(&self) -> Option<String> {
        self.username
            .as_ref()
            .map(|u| format!("@{u}"))
            .or_else(|| self.chat_id.map(|id| id.to_string()))
    }

    pub fn remind_valid(&self) -> bool {
        (REMIND_DAYS.0..=REMIND_DAYS.1).contains(&self.remind_days)
    }

    pub fn bonus_in(&self, currency: Currency) -> Option<Money> {
        self.bonus
            .filter(|bonus| self.enabled() && bonus.currency == currency && bonus.minor > 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatRef {
    Username(String),
    Id(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatProblem {
    Empty,
    InviteLink,
    UserId,
    Invalid,
}

impl ChatProblem {
    pub const fn message(self) -> &'static str {
        match self {
            ChatProblem::Empty => "укажите канал: его имя (@channel) или номер (-100…)",
            ChatProblem::InviteLink => {
                "это пригласительная ссылка: её место в поле «Ссылка для кнопки», а здесь укажите номер канала (-100…)"
            }
            ChatProblem::UserId => "номер канала начинается с минуса, например -1001234567890",
            ChatProblem::Invalid => "имя канала пишется латиницей, цифрами и _, например @channel",
        }
    }
}

impl ChatRef {
    pub fn parse(raw: &str) -> Result<ChatRef, ChatProblem> {
        let text = raw.trim();
        if text.is_empty() {
            return Err(ChatProblem::Empty);
        }
        if text.chars().count() > CHAT_MAX {
            return Err(ChatProblem::Invalid);
        }
        if let Ok(id) = text.parse::<i64>() {
            return if id < 0 {
                Ok(ChatRef::Id(id))
            } else {
                Err(ChatProblem::UserId)
            };
        }
        let path = telegram_path(text).unwrap_or(text);
        if path.starts_with('+') || path.starts_with("joinchat") {
            return Err(ChatProblem::InviteLink);
        }
        let name = path.trim_start_matches('@').trim_end_matches('/');
        if username_valid(name) {
            Ok(ChatRef::Username(name.to_string()))
        } else {
            Err(ChatProblem::Invalid)
        }
    }

    pub fn api_value(&self) -> serde_json::Value {
        match self {
            ChatRef::Username(name) => serde_json::Value::String(format!("@{name}")),
            ChatRef::Id(id) => serde_json::Value::from(*id),
        }
    }

    pub fn same(&self, settings: &ChannelSettings) -> bool {
        match self {
            ChatRef::Username(name) => settings
                .username
                .as_deref()
                .is_some_and(|u| u.eq_ignore_ascii_case(name)),
            ChatRef::Id(id) => settings.chat_id == Some(*id),
        }
    }
}

fn telegram_path(text: &str) -> Option<&str> {
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    rest.strip_prefix("t.me/")
        .or_else(|| rest.strip_prefix("telegram.me/"))
}

pub fn username_valid(name: &str) -> bool {
    (4..=32).contains(&name.len())
        && name.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub const LINK_INVALID: &str =
    "ссылка на Telegram вида https://t.me/+AbCdEf или https://t.me/channel";

pub fn clean_link(raw: Option<&str>) -> Result<Option<String>, &'static str> {
    let text = raw.map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > LINK_MAX || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(LINK_INVALID);
    }
    let path = telegram_path(text).ok_or(LINK_INVALID)?;
    let path = path.trim_end_matches('/');
    let valid = !path.is_empty()
        && path.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '-' | '/' | '?' | '=' | '&')
        });
    if !valid {
        return Err(LINK_INVALID);
    }
    Ok(Some(format!("https://t.me/{path}")))
}

pub fn clean_title(raw: Option<&str>) -> Option<String> {
    let title: String = raw?
        .chars()
        .filter(|c| !c.is_control())
        .take(TITLE_MAX)
        .collect();
    let title = title.trim();
    (!title.is_empty()).then(|| title.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn канал_понимается_по_имени_ссылке_и_номеру() {
        assert_eq!(
            ChatRef::parse(" @news_channel "),
            Ok(ChatRef::Username("news_channel".into()))
        );
        assert_eq!(
            ChatRef::parse("news_channel"),
            Ok(ChatRef::Username("news_channel".into()))
        );
        assert_eq!(
            ChatRef::parse("https://t.me/news_channel/"),
            Ok(ChatRef::Username("news_channel".into()))
        );
        assert_eq!(
            ChatRef::parse("t.me/news_channel"),
            Ok(ChatRef::Username("news_channel".into()))
        );
        assert_eq!(
            ChatRef::parse("-1001234567890"),
            Ok(ChatRef::Id(-1_001_234_567_890))
        );
        assert_eq!(ChatRef::parse("  "), Err(ChatProblem::Empty));
        assert_eq!(ChatRef::parse("123456"), Err(ChatProblem::UserId));
        assert_eq!(
            ChatRef::parse("https://t.me/+AbCdEf123"),
            Err(ChatProblem::InviteLink)
        );
        assert_eq!(
            ChatRef::parse("https://t.me/joinchat/AbCdEf"),
            Err(ChatProblem::InviteLink)
        );
        assert_eq!(ChatRef::parse("@1abc"), Err(ChatProblem::Invalid));
        assert_eq!(ChatRef::parse("@канал"), Err(ChatProblem::Invalid));
        assert_eq!(ChatRef::parse("@abc"), Err(ChatProblem::Invalid));
        assert_eq!(
            ChatRef::Username("news".into()).api_value(),
            serde_json::json!("@news")
        );
        assert_eq!(ChatRef::Id(-100).api_value(), serde_json::json!(-100));
    }

    #[test]
    fn ссылка_для_кнопки_только_на_telegram() {
        assert_eq!(clean_link(None), Ok(None));
        assert_eq!(clean_link(Some("  ")), Ok(None));
        assert_eq!(
            clean_link(Some("https://t.me/+AbC-d_E1")),
            Ok(Some("https://t.me/+AbC-d_E1".into()))
        );
        assert_eq!(
            clean_link(Some("t.me/news_channel")),
            Ok(Some("https://t.me/news_channel".into()))
        );
        assert_eq!(
            clean_link(Some("http://telegram.me/joinchat/AbC")),
            Ok(Some("https://t.me/joinchat/AbC".into()))
        );
        assert!(clean_link(Some("https://example.com/+abc")).is_err());
        assert!(clean_link(Some("https://t.me/")).is_err());
        assert!(clean_link(Some("https://t.me/a b")).is_err());
        assert!(clean_link(Some("https://t.me/a\"onclick")).is_err());
        assert!(clean_link(Some(&format!("https://t.me/{}", "a".repeat(LINK_MAX)))).is_err());
    }

    #[test]
    fn канал_включён_только_с_номером_и_адресом_кнопки() {
        let mut settings = ChannelSettings {
            mode: ChannelMode::Require,
            chat_id: Some(-1001),
            username: Some("news".into()),
            ..ChannelSettings::default()
        };
        assert!(settings.enabled());
        assert!(settings.required());
        assert_eq!(settings.url().as_deref(), Some("https://t.me/news"));
        assert_eq!(settings.name(), "@news");
        settings.link = Some("https://t.me/+abc".into());
        assert_eq!(settings.url().as_deref(), Some("https://t.me/+abc"));
        settings.title = Some("  Новости  ".into());
        assert_eq!(settings.name(), "Новости");
        settings.mode = ChannelMode::Suggest;
        assert!(settings.enabled());
        assert!(!settings.required());
        settings.username = None;
        settings.link = None;
        assert!(
            !settings.enabled(),
            "закрытому каналу без ссылки некуда вести"
        );
        assert_eq!(settings.chat_label().as_deref(), Some("-1001"));
        assert!(!ChannelSettings::default().enabled());
    }

    #[test]
    fn старые_настройки_без_полей_читаются_выключенными() {
        let settings: ChannelSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(settings, ChannelSettings::default());
        assert_eq!(settings.remind_days, 7);
        assert!(settings.remind_valid());
        let wrong = ChannelSettings {
            remind_days: 0,
            ..ChannelSettings::default()
        };
        assert!(!wrong.remind_valid());
    }

    #[test]
    fn бонус_действует_только_при_включённом_канале_и_своей_валюте() {
        let mut settings = ChannelSettings {
            mode: ChannelMode::Suggest,
            chat_id: Some(-1001),
            username: Some("news".into()),
            bonus: Some(Money::new(5_000, Currency::Rub)),
            ..ChannelSettings::default()
        };
        assert_eq!(
            settings.bonus_in(Currency::Rub),
            Some(Money::new(5_000, Currency::Rub))
        );
        assert_eq!(settings.bonus_in(Currency::Usd), None);
        settings.mode = ChannelMode::Require;
        assert!(settings.bonus_in(Currency::Rub).is_some());
        settings.mode = ChannelMode::Off;
        assert_eq!(settings.bonus_in(Currency::Rub), None);
        settings.mode = ChannelMode::Suggest;
        settings.bonus = Some(Money::new(0, Currency::Rub));
        assert_eq!(settings.bonus_in(Currency::Rub), None);
        settings.bonus = None;
        assert_eq!(settings.bonus_in(Currency::Rub), None);
    }

    #[test]
    fn название_канала_чистится() {
        assert_eq!(
            clean_title(Some("  Канал\u{0007} ")).as_deref(),
            Some("Канал")
        );
        assert_eq!(clean_title(Some("   ")), None);
        assert_eq!(clean_title(None), None);
        assert_eq!(
            clean_title(Some(&"я".repeat(TITLE_MAX + 10))).map(|t| t.chars().count()),
            Some(TITLE_MAX)
        );
    }
}
