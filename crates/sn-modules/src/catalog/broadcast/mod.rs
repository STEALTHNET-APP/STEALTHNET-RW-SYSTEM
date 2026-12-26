pub(crate) mod auto;
mod auto_catch_up;
#[cfg(test)]
mod auto_catch_up_tests;
#[cfg(test)]
mod auto_personal_tests;
mod auto_promo;
#[cfg(test)]
mod auto_promo_sum_tests;
#[cfg(test)]
mod auto_promo_tests;
mod auto_store;
mod auto_tariff;
#[cfg(test)]
mod auto_tariff_tests;
#[cfg(test)]
mod auto_tests;
pub mod disk;
#[cfg(test)]
mod disk_tests;
mod engine;
#[cfg(test)]
mod extra_devices_tests;
mod kept;
#[cfg(test)]
mod leaving_tests;
mod letter;
pub mod lists;
#[cfg(test)]
mod minutes_tests;
pub mod notices;
#[cfg(test)]
mod notices_tests;
mod page;
mod presets;
#[cfg(test)]
mod resume_tests;
mod routes;
pub mod sales;
#[cfg(test)]
mod sales_tests;
pub mod site;
#[cfg(test)]
mod site_rule_tests;
#[cfg(test)]
mod site_tests;
#[cfg(test)]
mod site_video_tests;
mod store;
#[cfg(test)]
mod survey_tests;
pub mod telegram_video;
#[cfg(test)]
mod telegram_video_tests;
#[cfg(test)]
mod template_tests;
#[cfg(test)]
mod tests;

pub use routes::TEST_LETTERS;

use crate::catalog::leaving::surveys;
use crate::catalog::{contests, gifts, leaving, options, promo, referral};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ScheduledTask};
use crate::sender::{
    BotSender, Delivery, MailDelivery, MailOut, MailSender, MailSite, MediaFile, OutButton,
    Outgoing,
};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Duration as Span, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::bot_content::{
    ButtonStyle, CAPTION_MAX, EMOJI_ID_MAX, TEXT_MAX, normalize_markup, visible_len,
};
use sn_domain::client::Locale;
use sn_domain::format::{group_digits, plural_ru};
use sn_domain::ids::{AdminId, CategoryId, ClientId, TariffId};
use sn_domain::image::{self, ImageKind};
use sn_domain::module::ModuleId;
use sn_domain::money::Currency;
use sn_domain::paging::{Page, PageRequest};
use sn_domain::video::{self, VideoInfo, VideoProblem};
use sn_store::{ActorKind, AuditEntry, ClientConditions, ClientSegment, Db, StoreError};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

pub use auto::{
    AUTO_EVERY_SECS, AUTO_TASK, AutoReach, CATCH_UP_HOURS, CheckReport, Delay, EarlierQuery,
    EarlierReach, Localized, ReachQuery, Rule, RuleDraft, RuleItem, RuleStats, Trigger, Unit,
    check as check_rules, create_rule, delete_rule, english_on, rule, rule_earlier, rule_reach,
    rules, start_catch_up, stop_catch_up, switch_rule, update_rule,
};
pub use auto_catch_up::{CatchUp, CatchUpState};
pub use auto_promo::{Personal, PromoCount, PromoOptions, RulePromo};
pub use auto_store::{contest_batch, contest_progress, open_batch, queue_bot, stop_contest};
pub use engine::{Engine, EngineConfig, Sender};
pub use letter::{Letter, unsubscribe_url};
pub use presets::{PRESETS_KEY, Seeded, enable as enable_presets, seed as seed_presets};
pub use store::{
    Broadcast, ChannelProgress, FailedEmail, ImageData, ImageMeta, Left, ListItem, Poster, Problem,
    Progress, Reach, Subscriber, TEMPLATE_PREFIX, TemplateItem, client_locale,
};

pub async fn media_data(db: &mut impl Db, id: i64) -> sn_store::StoreResult<ImageData> {
    store::image(db, id, true).await
}

pub const CLEANUP_TASK: &str = "cleanup";
pub const BUTTONS_MAX: usize = 6;
pub const BUTTON_TEXT_MAX: usize = 64;
pub const URL_MAX: usize = 512;
pub const RAW_MAX: usize = 16_384;
pub const DAYS_MAX: u16 = 90;
pub const SCHEDULE_DAYS_MAX: i64 = 90;
pub const IMAGE_MAX_BYTES: usize = 10_000_000;
pub const VIDEO_MAX_BYTES: usize = 50_000_000;
pub const MEDIA_PART_BYTES: u64 = 2 * 1024 * 1024;
pub const IMAGE_MIN_SIDE: u32 = 100;
pub const IMAGE_MAX_SIDES: u32 = 10_000;
pub const IMAGE_MAX_RATIO: u32 = 20;
pub const CALLBACK_PREFIX: &str = "n:";
pub const AUDIT_ENTITY: &str = "broadcast";
pub const SUBJECT_MAX: usize = 150;
pub const TEMPLATE_NAME_MAX: usize = 80;
pub const TEMPLATES_MAX: usize = 200;
pub const PREVIEW_TOKEN: Uuid = Uuid::nil();
pub const SURVEY_TITLE_MAX: usize = 200;
const ORPHAN_AFTER_HOURS: i64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Draft,
    Scheduled,
    Sending,
    Done,
    Canceled,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Status::Draft => "draft",
            Status::Scheduled => "scheduled",
            Status::Sending => "sending",
            Status::Done => "done",
            Status::Canceled => "canceled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Status::Draft,
            Status::Scheduled,
            Status::Sending,
            Status::Done,
            Status::Canceled,
        ]
        .into_iter()
        .find(|s| s.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Bot,
    Email,
    Both,
    Site,
}

impl Channel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Channel::Bot => "bot",
            Channel::Email => "email",
            Channel::Both => "both",
            Channel::Site => "site",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Channel::Bot, Channel::Email, Channel::Both, Channel::Site]
            .into_iter()
            .find(|c| c.as_str() == value)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Channel::Bot => "В бот",
            Channel::Email => "На почту",
            Channel::Both => "В бот и на почту",
            Channel::Site => "Только на сайте",
        }
    }

    pub fn lanes(self) -> Vec<Lane> {
        match self {
            Channel::Bot => vec![Lane::Bot],
            Channel::Email => vec![Lane::Email],
            Channel::Both => vec![Lane::Bot, Lane::Email],
            Channel::Site => Vec::new(),
        }
    }

    pub fn has(self, lane: Lane) -> bool {
        self.lanes().contains(&lane)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    #[default]
    Photo,
    Video,
}

impl MediaKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            MediaKind::Photo => "photo",
            MediaKind::Video => "video",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [MediaKind::Photo, MediaKind::Video]
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }

    const fn with(self) -> &'static str {
        match self {
            MediaKind::Photo => "С картинкой",
            MediaKind::Video => "С видео",
        }
    }

    const fn object(self) -> &'static str {
        match self {
            MediaKind::Photo => "картинку",
            MediaKind::Video => "видео",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Bot,
    Email,
}

impl Lane {
    pub const fn as_str(self) -> &'static str {
        match self {
            Lane::Bot => "bot",
            Lane::Email => "email",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Lane::Bot, Lane::Email]
            .into_iter()
            .find(|l| l.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ModuleSection(String);

impl TryFrom<String> for ModuleSection {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        use sn_domain::bot_layout::{MODULE_CALLBACK_PREFIX, valid_module};
        match value.split_once(':') {
            Some((MODULE_CALLBACK_PREFIX, id)) if valid_module(id) => Ok(Self(value)),
            _ => Err("Неизвестный раздел бота"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct SurveySection(String);

impl SurveySection {
    pub fn new(survey: i64) -> Self {
        Self(format!("survey:{survey}"))
    }

    pub fn id(&self) -> i64 {
        Self::read(&self.0).unwrap_or(0)
    }

    fn read(value: &str) -> Option<i64> {
        value
            .strip_prefix("survey:")
            .filter(|id| id.len() <= 18 && !id.starts_with('0'))
            .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|id| id.parse().ok())
    }
}

impl TryFrom<String> for SurveySection {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if Self::read(&value).is_some() {
            Ok(Self(value))
        } else {
            Err("Неизвестный опрос")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotSection {
    Menu,
    Subscriptions,
    Buy,
    Trial,
    Balance,
    Support,
    Promo,
    Referral,
    Options,
    Gifts,
    Contests,
    Documents,
    #[serde(untagged)]
    External(ModuleSection),
    #[serde(untagged)]
    Screen(sn_domain::bot_screens::ScreenRef),
    #[serde(untagged)]
    Survey(SurveySection),
}

impl BotSection {
    fn bot_only(&self) -> bool {
        matches!(self, Self::External(_) | Self::Screen(_))
    }

    pub const ALL: [BotSection; 12] = [
        BotSection::Menu,
        BotSection::Subscriptions,
        BotSection::Buy,
        BotSection::Trial,
        BotSection::Balance,
        BotSection::Support,
        BotSection::Promo,
        BotSection::Referral,
        BotSection::Options,
        BotSection::Gifts,
        BotSection::Contests,
        BotSection::Documents,
    ];

    pub fn as_str(&self) -> &str {
        match self {
            BotSection::Menu => "menu",
            BotSection::Subscriptions => "subscriptions",
            BotSection::Buy => "buy",
            BotSection::Trial => "trial",
            BotSection::Balance => "balance",
            BotSection::Support => "support",
            BotSection::Promo => "promo",
            BotSection::Referral => "referral",
            BotSection::Options => "options",
            BotSection::Gifts => "gifts",
            BotSection::Contests => "contests",
            BotSection::Documents => "documents",
            BotSection::External(section) => &section.0,
            BotSection::Screen(target) => target.as_str(),
            BotSection::Survey(survey) => &survey.0,
        }
    }

    pub const fn title(&self) -> &'static str {
        match self {
            BotSection::Menu => "Главное меню",
            BotSection::Subscriptions => "Мои подписки",
            BotSection::Buy => "Купить подписку",
            BotSection::Trial => "Пробный период",
            BotSection::Balance => "Баланс",
            BotSection::Support => "Поддержка",
            BotSection::Promo => "Промокод",
            BotSection::Referral => "Пригласить друга",
            BotSection::Options => "Доп. опции",
            BotSection::Gifts => "Подарить подписку",
            BotSection::Contests => "Конкурсы",
            BotSection::Documents => "Документы",
            BotSection::External(_) => "Модуль",
            BotSection::Screen(_) => "Свой экран",
            BotSection::Survey(_) => "Опрос",
        }
    }

    pub const fn module(&self) -> Option<ModuleId> {
        match self {
            BotSection::Promo => Some(ModuleId::Promo),
            BotSection::Referral => Some(ModuleId::Referral),
            BotSection::Options => Some(ModuleId::Options),
            BotSection::Gifts => Some(ModuleId::Gifts),
            BotSection::Contests => Some(ModuleId::Contests),
            BotSection::Survey(_) => Some(ModuleId::Leaving),
            _ => None,
        }
    }

    pub fn data(&self) -> String {
        match self {
            BotSection::Menu => "m".into(),
            BotSection::Subscriptions => "subs".into(),
            BotSection::Buy => "buy".into(),
            BotSection::Trial => "trial".into(),
            BotSection::Balance => "bal".into(),
            BotSection::Support => "sup".into(),
            BotSection::Promo => format!("x:{}", promo::BOT_ENTRY),
            BotSection::Referral => format!("x:{}", referral::BOT_ENTRY),
            BotSection::Options => format!("x:{}", options::BOT_ENTRY),
            BotSection::Gifts => format!("x:{}", gifts::BOT_ENTRY),
            BotSection::Contests => format!("x:{}", contests::BOT_ENTRY),
            BotSection::Documents => "docs".into(),
            BotSection::External(section) => section.0.clone(),
            BotSection::Screen(target) => target.as_str().to_owned(),
            BotSection::Survey(survey) => {
                format!(
                    "{}:s{}:{}",
                    surveys::PRESS,
                    survey.id(),
                    surveys::verb::LOOK
                )
            }
        }
    }

    pub fn callback(&self) -> String {
        format!("{CALLBACK_PREFIX}{}", self.data())
    }

    pub const fn menu_key(&self) -> Option<&'static str> {
        match self {
            BotSection::Menu
            | BotSection::External(_)
            | BotSection::Screen(_)
            | BotSection::Survey(_) => None,
            BotSection::Subscriptions => Some("menu.btn.subscription"),
            BotSection::Buy => Some("menu.btn.buy"),
            BotSection::Trial => Some("menu.btn.trial"),
            BotSection::Balance => Some("menu.btn.balance"),
            BotSection::Support => Some("menu.btn.support"),
            BotSection::Promo => Some("menu.btn.promo"),
            BotSection::Referral => Some("menu.btn.referral"),
            BotSection::Options => Some("menu.btn.options"),
            BotSection::Gifts => Some("menu.btn.gifts"),
            BotSection::Contests => Some("menu.btn.contests"),
            BotSection::Documents => Some("menu.btn.documents"),
        }
    }

    pub const fn web_path(&self) -> &'static str {
        match self {
            BotSection::Buy | BotSection::Promo => "/cabinet/pay",
            BotSection::Balance => "/cabinet/topup",
            BotSection::Gifts => "/cabinet/gifts",
            BotSection::Documents => "/",
            _ => "/cabinet",
        }
    }

    pub fn web_link(&self) -> String {
        match self {
            BotSection::Survey(survey) => format!("{}?survey={}", self.web_path(), survey.id()),
            _ => self.web_path().to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Audience {
    All,
    Active,
    Expiring {
        days: u16,
    },
    Expired,
    NeverConnected,
    Trial,
    NoSubscription,
    Tariff {
        tariff_id: TariffId,
    },
    Leaving {
        answer: String,
        title: String,
    },
    Survey {
        survey_id: i64,
        question: String,
        #[serde(default)]
        option: Option<String>,
        title: String,
    },
    List {
        list_id: i64,
        #[serde(default)]
        total: u32,
    },
    Filter(ClientConditions),
}

pub struct AudienceNames {
    pub tariffs: HashMap<TariffId, String>,
    pub categories: HashMap<CategoryId, String>,
    pub currency: Currency,
}

impl Audience {
    pub fn check(self) -> Result<Self, BroadcastError> {
        match self {
            Audience::Expiring { days } if days == 0 || days > DAYS_MAX => {
                Err(invalid(format!("Кому: число дней от 1 до {DAYS_MAX}")))
            }
            Audience::Tariff { tariff_id } if tariff_id.0 <= 0 => {
                Err(invalid("Кому: выберите тариф"))
            }
            Audience::List { list_id, .. } if list_id <= 0 => Err(invalid(lists::GONE)),
            Audience::Leaving { answer, title } => {
                let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                if !leaving::is_key(&answer)
                    || title.is_empty()
                    || title.chars().count() > BUTTON_TEXT_MAX
                {
                    return Err(invalid("Кому: такого ответа нет"));
                }
                Ok(Audience::Leaving { answer, title })
            }
            Audience::Survey {
                survey_id,
                question,
                option,
                title,
            } => {
                let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                if survey_id <= 0
                    || !leaving::is_key(&question)
                    || option.as_deref().is_some_and(|key| !leaving::is_key(key))
                    || title.is_empty()
                    || title.chars().count() > SURVEY_TITLE_MAX
                {
                    return Err(invalid("Кому: такого ответа нет"));
                }
                Ok(Audience::Survey {
                    survey_id,
                    question,
                    option,
                    title,
                })
            }
            Audience::Filter(conditions) => {
                conditions
                    .check()
                    .map_err(|message| invalid(format!("Кому: {message}")))?;
                if conditions.status == Some(ClientSegment::Blocked) {
                    return Err(invalid(
                        "Кому: заблокированным клиентам рассылки не отправляются",
                    ));
                }
                Ok(Audience::Filter(conditions))
            }
            other => Ok(other),
        }
    }

    pub fn describe(&self, tariff: Option<&str>, names: Option<&AudienceNames>) -> String {
        match self {
            Audience::All => "Все клиенты".into(),
            Audience::Active => "С активной подпиской".into(),
            Audience::Expiring { days } => {
                let n = u64::from(*days);
                format!(
                    "Подписка закончится в течение {n} {}",
                    plural_ru(n, "дня", "дней", "дней")
                )
            }
            Audience::Expired => "Подписка закончилась".into(),
            Audience::NeverConnected => "Не подключались".into(),
            Audience::Trial => "На пробном периоде".into(),
            Audience::NoSubscription => "Ни разу не было подписки".into(),
            Audience::Tariff { .. } => match tariff {
                Some(name) => format!("Тариф «{name}»"),
                None => "Тариф удалён".into(),
            },
            Audience::List { total, .. } => {
                format!("Список клиентов: {}", group_digits(u64::from(*total)))
            }
            Audience::Leaving { title, .. } => format!("Ответили «{title}» на «Почему уходят»"),
            Audience::Survey { title, .. } => format!("Ответили в опросе: {title}"),
            Audience::Filter(conditions) => {
                let fallback = AudienceNames {
                    tariffs: HashMap::new(),
                    categories: HashMap::new(),
                    currency: Currency::default(),
                };
                let names = names.unwrap_or(&fallback);
                let text = conditions
                    .describe(&names.tariffs, &names.categories, names.currency)
                    .join(", ");
                let mut chars = text.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => "Все клиенты".into(),
                }
            }
        }
    }

    pub const fn tariff(&self) -> Option<TariffId> {
        match self {
            Audience::Tariff { tariff_id } => Some(*tariff_id),
            _ => None,
        }
    }

    pub const fn list(&self) -> Option<i64> {
        match self {
            Audience::List { list_id, .. } => Some(*list_id),
            _ => None,
        }
    }

    const fn subject(&self) -> i64 {
        match self {
            Audience::Tariff { tariff_id } => tariff_id.0,
            Audience::List { list_id, .. } => *list_id,
            Audience::Survey { survey_id, .. } => *survey_id,
            _ => 0,
        }
    }

    pub fn uses_money(&self) -> bool {
        matches!(self, Audience::Filter(conditions) if conditions.uses_money())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonSpec {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<BotSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
}

impl ButtonSpec {
    pub fn out(&self) -> OutButton {
        OutButton {
            text: self.text.clone(),
            url: self.url.clone(),
            callback: self.section.as_ref().map(BotSection::callback),
            section: self.section.clone(),
            style: self.style.map(|style| style.as_str().to_string()),
            emoji_id: self.emoji_id.clone(),
            beside: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Draft {
    #[serde(default)]
    pub channel: Channel,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub image_id: Option<i64>,
    #[serde(default)]
    pub poster_id: Option<i64>,
    #[serde(default)]
    pub buttons: Vec<ButtonSpec>,
    pub audience: Audience,
    #[serde(default)]
    pub site: Option<site::Show>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TemplateDraft {
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub draft: Draft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleaned {
    pub channel: Channel,
    pub subject: Option<String>,
    pub text: String,
    pub image_id: Option<i64>,
    pub poster_id: Option<i64>,
    pub buttons: Vec<ButtonSpec>,
    pub audience: Audience,
    pub site: Option<site::Show>,
}

#[derive(Debug, thiserror::Error)]
pub enum BroadcastError {
    #[error("{message}")]
    Rejected { code: &'static str, message: String },
    #[error(transparent)]
    Module(#[from] ModuleError),
}

impl From<StoreError> for BroadcastError {
    fn from(err: StoreError) -> Self {
        BroadcastError::Module(ModuleError::Store(err))
    }
}

fn rejected(code: &'static str, message: impl Into<String>) -> BroadcastError {
    BroadcastError::Rejected {
        code,
        message: message.into(),
    }
}

fn invalid(message: impl Into<String>) -> BroadcastError {
    rejected("broadcast.invalid", message)
}

pub fn clean_text(raw: &str, with_image: bool) -> Result<String, BroadcastError> {
    clean_caption(raw, with_image.then_some(MediaKind::Photo))
}

pub fn clean_caption(raw: &str, media: Option<MediaKind>) -> Result<String, BroadcastError> {
    let raw = raw.replace("\r\n", "\n");
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid("Напишите текст сообщения"));
    }
    if trimmed.chars().count() > RAW_MAX {
        return Err(invalid(format!(
            "Текст с разметкой длиннее {RAW_MAX} знаков"
        )));
    }
    let html = normalize_markup(trimmed).map_err(|p| invalid(format!("Текст: {}", p.message())))?;
    if html.contains("href=\"{") {
        return Err(invalid(
            "Текст: у ссылки должен быть адрес вида <a href=\"https://…\">текст</a>",
        ));
    }
    let length = visible_len(&html);
    if let Some(kind) = media
        && length > CAPTION_MAX
    {
        return Err(invalid(format!(
            "{} Telegram показывает до {CAPTION_MAX} знаков, а в тексте {length}. Сократите текст или уберите {}",
            kind.with(),
            kind.object()
        )));
    }
    if length > TEXT_MAX {
        return Err(invalid(format!(
            "Telegram показывает до {TEXT_MAX} знаков, а в тексте {length}"
        )));
    }
    Ok(html)
}

fn host_of(rest: &str) -> &str {
    rest.split(['/', '?', '#']).next().unwrap_or_default()
}

pub fn clean_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty()
        || url.len() > URL_MAX
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\\'))
    {
        return None;
    }
    let url = if let Some(name) = url.strip_prefix('@') {
        format!("https://t.me/{name}")
    } else if url.starts_with("t.me/") {
        format!("https://{url}")
    } else {
        url.to_string()
    };
    let lower = url.to_ascii_lowercase();
    let host = if let Some(rest) = lower.strip_prefix("https://") {
        host_of(rest)
    } else if let Some(rest) = lower.strip_prefix("http://") {
        host_of(rest)
    } else if let Some(rest) = lower.strip_prefix("tg://") {
        host_of(rest)
    } else {
        return None;
    };
    let valid = !host.is_empty()
        && !host.starts_with('.')
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'));
    (valid && url.len() <= URL_MAX).then_some(url)
}

pub fn clean_buttons(raw: &[ButtonSpec]) -> Result<Vec<ButtonSpec>, BroadcastError> {
    if raw.len() > BUTTONS_MAX {
        return Err(invalid(format!("Кнопок не больше {BUTTONS_MAX}")));
    }
    raw.iter()
        .enumerate()
        .map(|(index, button)| {
            let n = index + 1;
            let text = button.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                return Err(invalid(format!("Кнопка {n}: напишите надпись")));
            }
            if text.chars().count() > BUTTON_TEXT_MAX {
                return Err(invalid(format!(
                    "Кнопка {n}: надпись длиннее {BUTTON_TEXT_MAX} знаков"
                )));
            }
            let url = button
                .url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty());
            let emoji_id = match button.emoji_id.as_deref().map(str::trim) {
                None | Some("") => None,
                Some(id) if id.len() <= EMOJI_ID_MAX && id.bytes().all(|b| b.is_ascii_digit()) => {
                    Some(id.to_string())
                }
                Some(_) => {
                    return Err(invalid(format!(
                        "Кнопка {n}: код премиум-эмодзи — только цифры, его присылает бот по команде /emoji"
                    )));
                }
            };
            match (url, button.section.clone()) {
                (Some(url), None) => {
                    let url = clean_url(url).ok_or_else(|| {
                        invalid(format!(
                            "Кнопка {n}: адрес должен начинаться с https://, http:// или tg://"
                        ))
                    })?;
                    Ok(ButtonSpec {
                        text,
                        url: Some(url),
                        section: None,
                        style: button.style,
                        emoji_id,
                    })
                }
                (None, Some(section)) => Ok(ButtonSpec {
                    text,
                    url: None,
                    section: Some(section),
                    style: button.style,
                    emoji_id,
                }),
                _ => Err(invalid(format!(
                    "Кнопка {n}: укажите адрес ссылки или раздел бота"
                ))),
            }
        })
        .collect()
}

pub fn clean_subject(
    raw: Option<&str>,
    channel: Channel,
) -> Result<Option<String>, BroadcastError> {
    let subject = raw
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !channel.has(Lane::Email) {
        return Ok(Some(subject).filter(|s| !s.is_empty()));
    }
    if subject.is_empty() {
        return Err(invalid("Тема письма: напишите тему"));
    }
    if subject.chars().count() > SUBJECT_MAX {
        return Err(invalid(format!("Тема письма длиннее {SUBJECT_MAX} знаков")));
    }
    if subject.chars().any(char::is_control) {
        return Err(invalid("Тема письма: уберите служебные символы"));
    }
    Ok(Some(subject))
}

pub fn clean_template_name(raw: &str) -> Result<String, BroadcastError> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(invalid("Название шаблона: напишите название"));
    }
    if name.chars().count() > TEMPLATE_NAME_MAX {
        return Err(invalid(format!(
            "Название шаблона длиннее {TEMPLATE_NAME_MAX} знаков"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(invalid("Название шаблона: уберите служебные символы"));
    }
    Ok(name)
}

pub fn check_image(bytes: &[u8]) -> Result<image::ImageInfo, BroadcastError> {
    let bad = |message: String| rejected("broadcast.image", message);
    if bytes.is_empty() {
        return Err(bad("Файл пустой".into()));
    }
    if bytes.len() > IMAGE_MAX_BYTES {
        return Err(bad(format!(
            "Картинка больше {} МБ: Telegram не примет её как фото",
            IMAGE_MAX_BYTES / 1_000_000
        )));
    }
    let info = image::inspect(bytes).ok_or_else(|| {
        bad("Нужна картинка JPEG или PNG: этот файл не открылся как картинка".into())
    })?;
    if !matches!(info.kind, ImageKind::Jpeg | ImageKind::Png) {
        return Err(bad(
            "Telegram показывает в сообщениях только JPEG и PNG".into()
        ));
    }
    let (short, long) = if info.width < info.height {
        (info.width, info.height)
    } else {
        (info.height, info.width)
    };
    if short < IMAGE_MIN_SIDE {
        return Err(bad(format!(
            "Картинка меньше {IMAGE_MIN_SIDE} точек по стороне"
        )));
    }
    if info.width + info.height > IMAGE_MAX_SIDES {
        return Err(bad(format!(
            "Ширина и высота вместе больше {IMAGE_MAX_SIDES} точек"
        )));
    }
    if long > short.saturating_mul(IMAGE_MAX_RATIO) {
        return Err(bad(
            "Картинка слишком вытянутая: одна сторона больше другой в 20 раз".into(),
        ));
    }
    Ok(info)
}

pub fn check_video(bytes: &[u8]) -> Result<VideoInfo, BroadcastError> {
    let bad = |message: String| rejected("broadcast.image", message);
    if bytes.is_empty() {
        return Err(bad("Файл пустой".into()));
    }
    if bytes.len() > VIDEO_MAX_BYTES {
        return Err(bad(format!(
            "Видео больше {} МБ: Telegram не даёт ботам отправлять файлы больше",
            VIDEO_MAX_BYTES / 1_000_000
        )));
    }
    video::inspect(bytes).map_err(|problem| bad(video_problem(problem)))
}

pub fn video_problem(problem: VideoProblem) -> String {
    match problem {
        VideoProblem::NotMp4 => "Нужно видео MP4: этот файл не открылся как MP4".into(),
        VideoProblem::QuickTime => {
            "Это ролик MOV, а видео с проигрывателем Telegram показывает из MP4. Сохраните ролик в MP4 и загрузите снова".into()
        }
        VideoProblem::Damaged => "MP4 не открылся: файл повреждён или загружен не до конца".into(),
        VideoProblem::NoPicture => "В файле нет изображения, только звук".into(),
    }
}

pub async fn media_of(
    db: &mut impl Db,
    id: Option<i64>,
) -> Result<Option<MediaKind>, BroadcastError> {
    let Some(id) = id else {
        return Ok(None);
    };
    match store::media_kind(db, id).await? {
        Some(kind) => Ok(Some(kind)),
        None => Err(rejected(
            "broadcast.image",
            "Картинка или видео не найдены: загрузите файл заново",
        )),
    }
}

pub fn check_media_channel(
    media: Option<MediaKind>,
    channel: Channel,
) -> Result<(), BroadcastError> {
    if media == Some(MediaKind::Video) && !channel.has(Lane::Bot) && channel != Channel::Site {
        return Err(invalid(
            "Видео уходит только в Telegram: для письма загрузите картинку или уберите видео",
        ));
    }
    Ok(())
}

pub const SITE_TELEGRAM_VIDEO: &str =
    "Видео через Telegram на сайте не показывается: загрузите MP4 с компьютера";

async fn check_bot_buttons(
    ctx: &ModuleContext,
    db: &mut impl Db,
    channel: Channel,
    buttons: &[ButtonSpec],
) -> Result<(), BroadcastError> {
    let screens = buttons.iter().filter_map(|button| match &button.section {
        Some(BotSection::Screen(target)) => Some(target),
        _ => None,
    });
    if screens.clone().next().is_some() {
        if !channel.has(Lane::Bot) {
            return Err(invalid("Свои экраны доступны только в боте"));
        }
        let choices = ctx.core.published_screens();
        for target in screens {
            if !choices.iter().any(|(key, _)| key == target) {
                return Err(invalid(
                    "Экран недоступен. Опубликуйте его или выберите другой раздел бота",
                ));
            }
        }
    }
    let mut asked = buttons.iter().filter_map(|button| match &button.section {
        Some(BotSection::Survey(survey)) => Some(survey.id()),
        _ => None,
    });
    if let Some(survey) = asked.next() {
        if asked.next().is_some() {
            return Err(invalid("В одной рассылке может быть только один опрос"));
        }
        if !surveys::store::manual(db)
            .await?
            .iter()
            .any(|s| s.id == survey)
        {
            return Err(invalid(
                "Опрос недоступен. Включите его и выберите повод «Вручную, рассылкой»",
            ));
        }
    }
    let modules: Vec<_> = buttons
        .iter()
        .filter_map(|button| match &button.section {
            Some(BotSection::External(section)) => section.0.split_once(':').map(|(_, id)| id),
            _ => None,
        })
        .collect();
    if modules.is_empty() {
        return Ok(());
    }
    if matches!(channel, Channel::Email | Channel::Site) {
        return Err(invalid("Кнопки внешних модулей доступны только в боте"));
    }
    let enabled = store::bot_modules(db).await?;
    if modules
        .into_iter()
        .any(|id| !enabled.iter().any(|(key, _)| key == id))
    {
        return Err(invalid("Модуль недоступен. Выберите другой раздел бота"));
    }
    Ok(())
}

async fn cleaned(
    ctx: &ModuleContext,
    db: &mut impl Db,
    draft: &Draft,
) -> Result<Cleaned, BroadcastError> {
    let media = media_of(db, draft.image_id).await?;
    check_media_channel(media, draft.channel)?;
    disk::check_channel(db, draft.image_id, draft.channel == Channel::Site).await?;
    if draft.channel == Channel::Site
        && media == Some(MediaKind::Video)
        && let Some(id) = draft.image_id
        && store::telegram_video(db, id).await?
    {
        return Err(invalid(SITE_TELEGRAM_VIDEO));
    }
    check_poster(db, draft.poster_id, draft.image_id).await?;
    let audience = draft.audience.clone().check()?;
    if let Some(tariff) = audience.tariff()
        && !store::tariff_alive(db, tariff).await?
    {
        return Err(invalid("Кому: такого тарифа нет"));
    }
    let audience = match audience.list() {
        Some(list_id) => Audience::List {
            list_id,
            total: lists::total(db, list_id)
                .await?
                .ok_or_else(|| invalid(lists::GONE))?,
        },
        None => audience,
    };
    let buttons = clean_buttons(&draft.buttons)?;
    check_bot_buttons(ctx, db, draft.channel, &buttons).await?;
    Ok(Cleaned {
        channel: draft.channel,
        subject: clean_subject(draft.subject.as_deref(), draft.channel)?,
        text: clean_caption(
            &draft.text,
            media.filter(|_| draft.channel != Channel::Site),
        )?,
        image_id: draft.image_id,
        poster_id: draft.poster_id,
        buttons,
        audience,
        site: site::Show::clean(draft.site, draft.channel),
    })
}

pub const POSTER_ELSEWHERE: &str = "Обложка от другого видео: выберите её заново";

pub async fn check_poster(
    db: &mut impl Db,
    poster: Option<i64>,
    image: Option<i64>,
) -> Result<(), BroadcastError> {
    let Some(poster) = poster else {
        return Ok(());
    };
    if image.is_none() || store::poster_image(db, poster).await? != image {
        return Err(invalid(POSTER_ELSEWHERE));
    }
    Ok(())
}

fn audit(
    action: &str,
    admin: Option<AdminId>,
    id: Option<i64>,
    details: serde_json::Value,
) -> AuditEntry {
    AuditEntry {
        actor_kind: if admin.is_some() {
            ActorKind::Admin
        } else {
            ActorKind::System
        },
        actor_id: admin.map(|a| a.0),
        action: action.into(),
        entity_kind: id.map(|_| AUDIT_ENTITY.into()),
        entity_id: id,
        details,
        ip: None,
    }
}

pub async fn create(
    ctx: &ModuleContext,
    draft: &Draft,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let content = cleaned(ctx, &mut tx, draft).await?;
    let id = store::insert(&mut tx, &content, admin).await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn update(
    ctx: &ModuleContext,
    id: i64,
    draft: &Draft,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let status = store::lock(&mut tx, id).await?;
    if status != Status::Draft {
        return Err(not_draft(status));
    }
    let content = cleaned(ctx, &mut tx, draft).await?;
    store::update(&mut tx, id, &content).await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

fn not_draft(status: Status) -> BroadcastError {
    rejected(
        "broadcast.state",
        match status {
            Status::Scheduled => "Рассылка запланирована: отмените отправку, чтобы её изменить",
            Status::Sending => "Рассылка уже идёт",
            Status::Done => "Рассылка уже отправлена",
            Status::Canceled => "Рассылка остановлена",
            Status::Draft => "Рассылка — черновик",
        },
    )
}

pub async fn view(ctx: &ModuleContext, id: i64) -> Result<Broadcast, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let mut broadcast = store::view(&mut conn, id).await?;
    disk::mark(ctx, &mut broadcast.image);
    Ok(broadcast)
}

pub async fn list(
    ctx: &ModuleContext,
    page: PageRequest,
) -> Result<Page<ListItem>, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    Ok(store::list(&mut conn, page).await?)
}

pub async fn delete(ctx: &ModuleContext, id: i64) -> Result<(), BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let status = store::lock(&mut tx, id).await?;
    if status != Status::Draft {
        return Err(rejected("broadcast.state", "Удалить можно только черновик"));
    }
    let list = store::view(&mut tx, id).await?.audience.list();
    store::forget_template(&mut tx, id).await?;
    store::delete(&mut tx, id).await?;
    if let Some(list) = list {
        lists::forget(&mut tx, list).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn duplicate(
    tx: &mut impl Db,
    id: i64,
    admin: Option<AdminId>,
) -> Result<i64, BroadcastError> {
    let source = store::view(tx, id).await?;
    let now = crate::catalog::db_now(tx).await?;
    let content = Cleaned {
        channel: source.channel,
        subject: source.subject,
        text: source.text,
        image_id: source.image.map(|i| i.id),
        poster_id: source.poster.map(|p| p.id),
        buttons: source.buttons,
        audience: source.audience,
        site: source.site.map(|view| site::Show::again(&view, now)),
    };
    Ok(store::insert(tx, &content, admin).await?)
}

pub async fn copy(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let copied = duplicate(&mut tx, id, admin).await?;
    let view = store::view(&mut tx, copied).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn templates(ctx: &ModuleContext) -> Result<Vec<TemplateItem>, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    Ok(store::templates(&mut conn).await?)
}

async fn room_for_template(db: &mut impl Db) -> Result<(), BroadcastError> {
    if store::template_count(db).await? >= TEMPLATES_MAX as i64 {
        return Err(rejected(
            "broadcast.templates_full",
            format!("Шаблонов уже {TEMPLATES_MAX}: удалите ненужные, чтобы сохранить новый"),
        ));
    }
    Ok(())
}

pub async fn create_template(
    ctx: &ModuleContext,
    body: &TemplateDraft,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let name = clean_template_name(&body.name)?;
    let mut tx = ctx.store.begin().await?;
    room_for_template(&mut tx).await?;
    let content = cleaned(ctx, &mut tx, &body.draft).await?;
    let id = store::insert(&mut tx, &content, admin).await?;
    store::set_template(&mut tx, id, &name, admin).await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn update_template(
    ctx: &ModuleContext,
    id: i64,
    body: &TemplateDraft,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let name = clean_template_name(&body.name)?;
    let mut tx = ctx.store.begin().await?;
    let status = store::lock(&mut tx, id).await?;
    if status != Status::Draft || store::template_name(&mut tx, id).await?.is_none() {
        return Err(rejected(
            "broadcast.state",
            "Это уже не шаблон: обновите страницу",
        ));
    }
    let content = cleaned(ctx, &mut tx, &body.draft).await?;
    store::update(&mut tx, id, &content).await?;
    store::set_template(&mut tx, id, &name, admin).await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn save_template(
    ctx: &ModuleContext,
    id: i64,
    name: &str,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let name = clean_template_name(name)?;
    let mut tx = ctx.store.begin().await?;
    room_for_template(&mut tx).await?;
    let saved = duplicate(&mut tx, id, admin).await?;
    store::set_template(&mut tx, saved, &name, admin).await?;
    let view = store::view(&mut tx, saved).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn reach(ctx: &ModuleContext, audience: Audience) -> Result<Reach, BroadcastError> {
    let audience = audience.check()?;
    let mut conn = ctx.store.conn().await?;
    if let Some(list) = audience.list()
        && lists::total(&mut conn, list).await?.is_none()
    {
        return Err(invalid(lists::GONE));
    }
    let now = crate::catalog::db_now(&mut conn).await?;
    Ok(store::reach(&mut conn, &audience, now).await?)
}

pub async fn survey_skipped(
    db: &mut impl Db,
    audience: Audience,
    channel: Channel,
    ready: &str,
) -> sn_store::StoreResult<i64> {
    let now = crate::catalog::db_now(db).await?;
    store::survey_skipped(db, &audience, channel, ready, now).await
}

pub async fn start(
    ctx: &ModuleContext,
    id: i64,
    at: Option<DateTime<Utc>>,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let status = store::lock(&mut tx, id).await?;
    if status != Status::Draft {
        return Err(not_draft(status));
    }
    if store::template_name(&mut tx, id).await?.is_some() {
        return Err(rejected(
            "broadcast.template",
            "Это шаблон: создайте из него рассылку и отправьте её",
        ));
    }
    let now = crate::catalog::db_now(&mut tx).await?;
    let current = store::view(&mut tx, id).await?;
    check_bot_buttons(ctx, &mut tx, current.channel, &current.buttons).await?;
    current.audience.clone().check()?;
    if current.channel.has(Lane::Email) {
        mail_site(ctx)?;
        if current.subject.as_deref().is_none_or(str::is_empty) {
            return Err(invalid("Тема письма: напишите тему"));
        }
    }
    if let Some(image) = current
        .image
        .as_ref()
        .filter(|_| current.channel.has(Lane::Bot))
    {
        telegram_video::everywhere(ctx, &mut tx, image).await?;
    }
    site::check(&mut tx, &current, at.map_or(now, |at| at.max(now))).await?;
    match at {
        Some(at) if at > now + Span::seconds(30) => {
            if at > now + Span::days(SCHEDULE_DAYS_MAX) {
                return Err(invalid(format!(
                    "Запланировать можно не дальше чем на {SCHEDULE_DAYS_MAX} дней вперёд"
                )));
            }
            store::schedule(&mut tx, id, at, admin).await?;
            tx.audit()
                .record(&audit(
                    "broadcast.scheduled",
                    admin,
                    Some(id),
                    serde_json::json!({ "send_at": at, "audience": current.audience }),
                ))
                .await?;
        }
        Some(_) => {
            return Err(invalid(
                "Время отправки уже прошло: выберите время позже или отправьте сейчас",
            ));
        }
        None => {
            let total =
                store::launch(&mut tx, id, &current.audience, current.channel, now, admin).await?;
            let shown = site::publish(&mut tx, id, &current.audience, current.channel, now).await?;
            if total == 0
                && shown == 0
                && surveys::store::of_broadcast(&mut tx, id).await?.is_some()
            {
                return Err(rejected(
                    "broadcast.empty",
                    "Получателей нет: в этой аудитории некому отправить, или все недавно получали опрос либо отказались от него",
                ));
            }
            if total == 0 && shown == 0 {
                return Err(rejected(
                    "broadcast.empty",
                    match current.channel {
                        Channel::Bot => {
                            "Получателей нет: в этой аудитории никого с Telegram, кто не остановил бота"
                        }
                        Channel::Email => {
                            "Получателей нет: в этой аудитории ни у кого нет почты или все отписались"
                        }
                        Channel::Both => "Получателей нет: в этой аудитории некому отправить",
                        Channel::Site => "Показывать некому: в этой аудитории нет клиентов",
                    },
                ));
            }
            tx.audit()
                .record(&audit(
                    "broadcast.started",
                    admin,
                    Some(id),
                    serde_json::json!({
                        "total": total,
                        "site_clients": (shown > 0).then_some(shown),
                        "audience": current.audience,
                    }),
                ))
                .await?;
            if total == 0 {
                site::settle(&mut tx, id, current.channel, shown).await?;
            }
        }
    }
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn cancel(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let status = store::lock(&mut tx, id).await?;
    let action = match status {
        Status::Scheduled => {
            store::unschedule(&mut tx, id).await?;
            store::forget_template(&mut tx, id).await?;
            "broadcast.unscheduled"
        }
        Status::Sending => {
            store::stop(&mut tx, id, None).await?;
            "broadcast.canceled"
        }
        other => {
            return Err(rejected(
                "broadcast.state",
                match other {
                    Status::Draft => "Рассылка ещё не отправлялась",
                    Status::Canceled => "Рассылка уже остановлена",
                    _ => "Рассылка уже закончилась",
                },
            ));
        }
    };
    tx.audit()
        .record(&audit(action, admin, Some(id), serde_json::json!({})))
        .await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn resume(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<Broadcast, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let status = store::lock(&mut tx, id).await?;
    if status != Status::Canceled {
        return Err(rejected(
            "broadcast.state",
            match status {
                Status::Sending => "Рассылка уже идёт",
                Status::Done => "Рассылка уже закончилась",
                _ => "Продолжить можно только остановленную рассылку",
            },
        ));
    }
    let current = store::view(&mut tx, id).await?;
    let survey = surveys::store::of_broadcast(&mut tx, id).await?.is_some();
    if survey {
        check_bot_buttons(ctx, &mut tx, current.channel, &current.buttons).await?;
    }
    let Some(left) = current.left else {
        return Err(rejected(
            "broadcast.empty",
            if survey {
                "Отправлять больше некому: остальные уже ответили, недавно получали опрос, отказались от опросов или недоступны"
            } else {
                "Отправлять больше некому: остальные удалены, остановили бота или отписались"
            },
        ));
    };
    if left.emails > 0 {
        mail_site(ctx)?;
    }
    if let Some(image) = current.image.as_ref().filter(|_| left.recipients > 0) {
        telegram_video::everywhere(ctx, &mut tx, image).await?;
    }
    let total = store::resume(&mut tx, id).await?;
    tx.audit()
        .record(&audit(
            "broadcast.resumed",
            admin,
            Some(id),
            serde_json::json!({ "total": total }),
        ))
        .await?;
    let view = store::view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub fn mail_site(ctx: &ModuleContext) -> Result<MailSite, BroadcastError> {
    ctx.core
        .mail_sender()
        .ok_or_else(|| "почта не подключена".to_string())
        .and_then(|sender| sender.site())
        .map_err(|reason| rejected("broadcast.mail", format!("Почта не отправляет: {reason}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestResult {
    Sent,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestReport {
    pub result: TestResult,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestTarget {
    Client(ClientId),
    Address(String),
}

pub async fn send_test(
    ctx: &ModuleContext,
    draft: &Draft,
    target: TestTarget,
    admin: Option<AdminId>,
) -> Result<TestReport, BroadcastError> {
    let (report, client) = match target {
        TestTarget::Client(client_id) => (test_bot(ctx, draft, client_id).await?, Some(client_id)),
        TestTarget::Address(address) => (test_mail(ctx, draft, &address).await?, None),
    };
    let mut conn = ctx.store.conn().await?;
    conn.audit()
        .record(&audit(
            "broadcast.test",
            admin,
            None,
            serde_json::json!({ "client_id": client, "result": report.result }),
        ))
        .await?;
    Ok(report)
}

async fn test_bot(
    ctx: &ModuleContext,
    draft: &Draft,
    client_id: ClientId,
) -> Result<TestReport, BroadcastError> {
    let sender = ctx.core.bot_sender().ok_or_else(|| {
        rejected(
            "broadcast.bot",
            "Бот не подключён: проверьте токен в настройках бота",
        )
    })?;
    let (content, chat, image) = {
        let mut conn = ctx.store.conn().await?;
        let content = cleaned(ctx, &mut conn, draft).await?;
        let chat = store::chat_of(&mut conn, client_id).await?.ok_or_else(|| {
            rejected(
                "broadcast.no_telegram",
                "У клиента нет Telegram: проверить можно только на клиенте из бота",
            )
        })?;
        let image = match content.image_id {
            Some(id) => Some(store::image(&mut conn, id, false).await?),
            None => None,
        };
        (content, chat, image)
    };
    let buttons: Vec<OutButton> = content.buttons.iter().map(ButtonSpec::out).collect();
    let bot = sender.bot_id();
    if image
        .as_ref()
        .is_some_and(|image| image.in_telegram && image.file_for(bot).is_none())
    {
        return Err(rejected(
            "broadcast.video_bots",
            "У основного бота ещё нет этого видео: отправьте ролик и ему",
        ));
    }
    let (delivery, image) =
        deliver_once(ctx, &*sender, bot, chat, &content.text, image, &buttons).await?;
    let mut conn = ctx.store.conn().await?;
    if let (
        Delivery::Sent {
            file_id: Some(file_id),
        },
        Some(image),
        Some(bot),
    ) = (&delivery, &image, bot)
    {
        store::remember_file(&mut conn, image.id, bot, file_id).await?;
    }
    match delivery {
        Delivery::Sent { .. } => Ok(TestReport {
            result: TestResult::Sent,
            message: "Сообщение отправлено".into(),
        }),
        Delivery::Blocked(_) => {
            if sender.bot_id() == bot {
                conn.clients().mark_bot_unreachable(client_id, bot).await?;
            }
            Ok(TestReport {
                result: TestResult::Blocked,
                message: "Клиент остановил бота: сообщение не дошло".into(),
            })
        }
        Delivery::Wait(pause) => Err(rejected(
            "broadcast.telegram",
            format!(
                "Telegram просит подождать {} с и повторить",
                pause.as_secs().max(1)
            ),
        )),
        Delivery::NoBot(reason) => Err(rejected(
            "broadcast.bot",
            format!("Бот не подключён: {reason}"),
        )),
        Delivery::StaleFile => Err(rejected(
            "broadcast.telegram",
            "Telegram не принял сообщение: файл вложения не принят",
        )),
        Delivery::Offline { error, .. } => Err(rejected(
            "broadcast.telegram",
            format!("Сообщение не отправлено. {error}"),
        )),
        Delivery::Failed { error, .. } => Err(rejected(
            "broadcast.telegram",
            format!("Telegram не принял сообщение: {error}"),
        )),
    }
}

pub fn letter_for(
    subject: &str,
    text: &str,
    image: Option<Uuid>,
    buttons: &[ButtonSpec],
    site: &MailSite,
) -> Letter {
    Letter::new(
        subject,
        text,
        image.map(|key| letter::image_url(site, key)),
        buttons,
        site,
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MailView {
    pub subject: String,
    pub html: String,
}

pub async fn mail_preview(
    ctx: &ModuleContext,
    subject: Option<&str>,
    text: &str,
    image_id: Option<i64>,
    buttons: &[ButtonSpec],
) -> Result<MailView, BroadcastError> {
    let site = mail_site(ctx)?;
    let mut conn = ctx.store.conn().await?;
    let image = match media_of(&mut conn, image_id).await? {
        Some(MediaKind::Video) | None => None,
        Some(_) => image_id,
    };
    let text = clean_caption(text, image.map(|_| MediaKind::Photo))?;
    let buttons = clean_buttons(buttons)?;
    let key = match image {
        Some(id) => Some(store::image_key(&mut conn, id).await?),
        None => None,
    };
    let subject = subject
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let letter = letter_for(&subject, &text, key, &buttons, &site);
    let html = letter.html(&letter::unsubscribe_url(&site, PREVIEW_TOKEN));
    Ok(MailView { subject, html })
}

async fn test_mail(
    ctx: &ModuleContext,
    draft: &Draft,
    address: &str,
) -> Result<TestReport, BroadcastError> {
    let address = address.trim().to_lowercase();
    if address.is_empty()
        || address.len() > 254
        || address.chars().any(char::is_whitespace)
        || !address.contains('@')
    {
        return Err(rejected(
            "broadcast.address",
            "Адрес для проверки записан неверно",
        ));
    }
    let site = mail_site(ctx)?;
    let sender: Arc<dyn MailSender> = ctx
        .core
        .mail_sender()
        .ok_or_else(|| rejected("broadcast.mail", "Почта не подключена"))?;
    let mut email_draft = draft.clone();
    email_draft.channel = Channel::Email;
    email_draft
        .buttons
        .retain(|b| !b.section.as_ref().is_some_and(BotSection::bot_only));
    let (content, key) = {
        let mut conn = ctx.store.conn().await?;
        if media_of(&mut conn, email_draft.image_id).await? == Some(MediaKind::Video) {
            email_draft.image_id = None;
        }
        let content = cleaned(ctx, &mut conn, &email_draft).await?;
        let key = match content.image_id {
            Some(id) => Some(store::image_key(&mut conn, id).await?),
            None => None,
        };
        (content, key)
    };
    let subject = content.subject.clone().unwrap_or_default();
    let letter = letter_for(&subject, &content.text, key, &content.buttons, &site);
    let unsubscribe = letter::unsubscribe_url(&site, PREVIEW_TOKEN);
    let delivery = sender
        .send(&MailOut {
            to: &address,
            subject: &subject,
            text: &letter.text(&unsubscribe),
            html: &letter.html(&unsubscribe),
            unsubscribe: Some(&unsubscribe),
        })
        .await;
    match delivery {
        MailDelivery::Sent => Ok(TestReport {
            result: TestResult::Sent,
            message: format!("Письмо отправлено на {address}"),
        }),
        MailDelivery::Rejected(reason) | MailDelivery::Failed { error: reason, .. } => Err(
            rejected("broadcast.mail", format!("Письмо не отправилось: {reason}")),
        ),
        MailDelivery::Off(reason) => Err(rejected(
            "broadcast.mail",
            format!("Почта не отправляет: {reason}"),
        )),
        MailDelivery::Wait(pause) => Err(rejected(
            "broadcast.mail",
            format!(
                "Почтовый сервис просит подождать {} с и повторить",
                pause.as_secs().max(1)
            ),
        )),
    }
}

async fn deliver_once(
    ctx: &ModuleContext,
    sender: &dyn BotSender,
    bot: Option<i64>,
    chat: i64,
    text: &str,
    image: Option<store::ImageData>,
    buttons: &[OutButton],
) -> Result<(Delivery, Option<store::ImageData>), BroadcastError> {
    if let Some(image) = &image
        && let Some(file_id) = image.file_for(bot)
    {
        let delivery = sender
            .send(
                chat,
                &Outgoing {
                    html: text,
                    media: Some(image.media(MediaFile::Cached(file_id))),
                    media_id: Some(image.id),
                    media_optional: false,
                    buttons,
                },
            )
            .await;
        if delivery != Delivery::StaleFile {
            return Ok((delivery, None));
        }
        if let Some(bot) = bot.filter(|_| image.in_telegram) {
            let mut conn = ctx.store.conn().await?;
            telegram_video::forget(&mut conn, image.id, bot).await?;
        }
    }
    let mut image = image;
    if let Some(image) = image.as_mut()
        && !image.loaded()
    {
        let mut conn = ctx.store.conn().await?;
        image.bytes = store::image_bytes(&mut conn, image.id).await?;
    }
    let delivery = sender
        .send(
            chat,
            &Outgoing {
                html: text,
                media: image.as_ref().map(store::ImageData::upload),
                media_id: image.as_ref().map(|image| image.id),
                media_optional: false,
                buttons,
            },
        )
        .await;
    Ok((delivery, image))
}

pub async fn upload_image(
    ctx: &ModuleContext,
    bytes: &[u8],
    admin: Option<AdminId>,
) -> Result<ImageMeta, BroadcastError> {
    let info = check_image(bytes)?;
    let mut conn = ctx.store.conn().await?;
    Ok(store::insert_image(&mut conn, bytes, info, admin).await?)
}

pub async fn upload_video(
    ctx: &ModuleContext,
    bytes: &[u8],
    admin: Option<AdminId>,
) -> Result<ImageMeta, BroadcastError> {
    let info = check_video(bytes)?;
    let mut conn = ctx.store.conn().await?;
    Ok(store::insert_video(&mut conn, bytes, info, admin).await?)
}

pub async fn upload_media(
    ctx: &ModuleContext,
    bytes: &[u8],
    admin: Option<AdminId>,
) -> Result<ImageMeta, BroadcastError> {
    if video::sniff(bytes) {
        upload_video(ctx, bytes, admin).await
    } else {
        upload_image(ctx, bytes, admin).await
    }
}

pub async fn add_poster(
    ctx: &ModuleContext,
    image: i64,
    bytes: &[u8],
    at: Option<u32>,
    admin: Option<AdminId>,
) -> Result<Poster, BroadcastError> {
    let kind = image::inspect(bytes)
        .map(|info| info.kind)
        .filter(|kind| matches!(kind, ImageKind::Jpeg | ImageKind::Png));
    let Some(kind) = kind.filter(|_| bytes.len() <= telegram_video::POSTER_MAX_BYTES) else {
        return Err(rejected(
            "broadcast.image",
            format!(
                "Обложка — картинка JPEG или PNG до {} МБ",
                telegram_video::POSTER_MAX_BYTES / 1_000_000
            ),
        ));
    };
    let at = at.map(|ms| i32::try_from(ms).unwrap_or(i32::MAX));
    let mut conn = ctx.store.conn().await?;
    store::add_poster(&mut conn, image, kind.content_type(), bytes, at, admin)
        .await?
        .ok_or_else(|| {
            rejected(
                "broadcast.image",
                "Обложку можно поставить только видео, загруженному с компьютера",
            )
        })
}

pub async fn image_file(ctx: &ModuleContext, id: i64) -> Result<(String, Vec<u8>), BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let image = store::image(&mut conn, id, true).await?;
    Ok((image.content_type, image.bytes))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    From(u64, Option<u64>),
    Last(u64),
}

impl Wanted {
    pub fn parse(header: &str) -> Option<Wanted> {
        let spec = header.trim().strip_prefix("bytes=")?;
        if spec.contains(',') {
            return None;
        }
        let (start, end) = spec.split_once('-')?;
        let (start, end) = (start.trim(), end.trim());
        if start.is_empty() {
            return end.parse().ok().filter(|n| *n > 0).map(Wanted::Last);
        }
        let start = start.parse().ok()?;
        let end = match end {
            "" => None,
            end => Some(end.parse().ok().filter(|end| *end >= start)?),
        };
        Some(Wanted::From(start, end))
    }

    fn bounds(self, total: u64) -> Option<(u64, u64)> {
        let (start, end) = match self {
            Wanted::From(start, end) => (start, end.unwrap_or(u64::MAX)),
            Wanted::Last(count) => (total.saturating_sub(count), u64::MAX),
        };
        if start >= total {
            return None;
        }
        let last = end
            .min(total - 1)
            .min(start.saturating_add(MEDIA_PART_BYTES - 1));
        Some((start, last))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaSource {
    Db(i64),
    Disk(std::path::PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaPart {
    Whole {
        content_type: String,
        kind: MediaKind,
        source: MediaSource,
        total: u64,
    },
    Part {
        content_type: String,
        start: u64,
        end: u64,
        total: u64,
        bytes: Vec<u8>,
    },
    Outside {
        total: u64,
    },
}

pub async fn media_part(
    ctx: &ModuleContext,
    id: i64,
    wanted: Option<Wanted>,
) -> Result<MediaPart, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let file = match disk::on_disk(&mut conn, id).await? {
        Some((name, size)) => Some((
            disk::located(ctx, &name)
                .filter(|path| path.is_file())
                .ok_or(StoreError::NotFound("файл ролика на диске панели"))?,
            size,
        )),
        None => None,
    };
    let Some(wanted) = wanted else {
        let image = store::image(&mut conn, id, false).await?;
        if image.in_telegram {
            return Err(StoreError::NotFound("файл видео: он хранится в Telegram").into());
        }
        let (source, total) = match file {
            Some((path, size)) => (MediaSource::Disk(path), size),
            None => (
                MediaSource::Db(id),
                u64::try_from(store::image_size(&mut conn, id).await?.size).unwrap_or(0),
            ),
        };
        return Ok(MediaPart::Whole {
            kind: image.kind(),
            content_type: image.content_type,
            source,
            total,
        });
    };
    let (content_type, total) = match &file {
        Some((_, size)) => (video::MP4_TYPE.to_string(), *size),
        None => {
            let stored = store::image_size(&mut conn, id).await?;
            (stored.content_type, u64::try_from(stored.size).unwrap_or(0))
        }
    };
    let Some((start, end)) = wanted.bounds(total) else {
        return Ok(MediaPart::Outside { total });
    };
    let bytes = match &file {
        Some((path, _)) => read_range(path, start, end - start + 1).await?,
        None => {
            store::image_slice(
                &mut conn,
                id,
                i64::try_from(start).unwrap_or(i64::MAX),
                i64::try_from(end - start + 1).unwrap_or(i64::MAX),
            )
            .await?
        }
    };
    Ok(MediaPart::Part {
        content_type,
        start,
        end,
        total,
        bytes,
    })
}

async fn read_range(
    path: &std::path::Path,
    start: u64,
    length: u64,
) -> Result<Vec<u8>, StoreError> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let lost = |_| StoreError::NotFound("файл ролика на диске панели");
    let mut file = tokio::fs::File::open(path).await.map_err(lost)?;
    file.seek(std::io::SeekFrom::Start(start))
        .await
        .map_err(lost)?;
    let mut bytes = vec![0u8; usize::try_from(length).unwrap_or(0)];
    file.read_exact(&mut bytes).await.map_err(lost)?;
    Ok(bytes)
}

pub fn disk_chunks(
    path: std::path::PathBuf,
    total: u64,
    step: u64,
) -> impl futures_util::Stream<Item = Result<Vec<u8>, StoreError>> + Send + 'static {
    let step = step.max(1);
    futures_util::stream::try_unfold(0u64, move |offset| {
        let path = path.clone();
        async move {
            if offset >= total {
                return Ok(None);
            }
            let length = step.min(total - offset);
            let bytes = read_range(&path, offset, length).await?;
            Ok(Some((bytes, offset + length)))
        }
    })
}

pub fn media_chunks(
    db: sn_store::Store,
    id: i64,
    total: u64,
    step: u64,
) -> impl futures_util::Stream<Item = Result<Vec<u8>, StoreError>> + Send + 'static {
    let step = step.max(1);
    futures_util::stream::try_unfold(0u64, move |offset| {
        let db = db.clone();
        async move {
            if offset >= total {
                return Ok(None);
            }
            let length = step.min(total - offset);
            let mut conn = db.conn().await?;
            let bytes = store::image_slice(
                &mut conn,
                id,
                i64::try_from(offset).unwrap_or(i64::MAX),
                i64::try_from(length).unwrap_or(i64::MAX),
            )
            .await?;
            if bytes.is_empty() {
                return Err(StoreError::NotFound("вложение рассылки"));
            }
            let next = offset + u64::try_from(bytes.len()).unwrap_or(length);
            Ok(Some((bytes, next)))
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SectionOption {
    pub key: BotSection,
    pub title: String,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TariffOption {
    pub id: TariffId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub text: usize,
    pub caption: usize,
    pub raw: usize,
    pub buttons: usize,
    pub button_text: usize,
    pub url: usize,
    pub days: u16,
    pub schedule_days: i64,
    pub site_days: i64,
    pub feed_days: i64,
    pub card_days: u16,
    pub image_bytes: usize,
    pub video_bytes: usize,
    pub subject: usize,
    pub template_name: usize,
    pub templates: usize,
    pub list_rows: usize,
    pub list_bytes: usize,
}

pub const LIMITS: Limits = Limits {
    text: TEXT_MAX,
    caption: CAPTION_MAX,
    raw: RAW_MAX,
    buttons: BUTTONS_MAX,
    button_text: BUTTON_TEXT_MAX,
    url: URL_MAX,
    days: DAYS_MAX,
    schedule_days: SCHEDULE_DAYS_MAX,
    site_days: site::UNTIL_DAYS_MAX,
    feed_days: site::FEED_DAYS,
    card_days: site::CARD_DAYS_MAX,
    image_bytes: IMAGE_MAX_BYTES,
    video_bytes: VIDEO_MAX_BYTES,
    subject: SUBJECT_MAX,
    template_name: TEMPLATE_NAME_MAX,
    templates: TEMPLATES_MAX,
    list_rows: lists::ROWS_MAX,
    list_bytes: lists::BYTES_MAX,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MailState {
    pub ready: bool,
    pub reason: Option<String>,
    pub site: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Options {
    pub bot: bool,
    pub bot_username: Option<String>,
    pub bots: Vec<telegram_video::BotRef>,
    pub mail: MailState,
    pub sections: Vec<SectionOption>,
    pub tariffs: Vec<TariffOption>,
    pub filter: sn_store::FilterOptions,
    pub limits: Limits,
    pub auto: auto::AutoOptions,
    pub site: site::Setting,
    pub disk: disk::DiskState,
}

pub async fn options(ctx: &ModuleContext) -> Result<Options, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let tariffs = store::tariffs(&mut conn).await?;
    let enabled = store::enabled_modules(&mut conn).await?;
    let modules = store::bot_modules(&mut conn).await?;
    let bot_username = conn
        .settings()
        .get(sn_domain::settings::keys::BOT_USERNAME)
        .await?
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|u| !u.trim().is_empty());
    let bot = ctx
        .core
        .bot_sender()
        .is_some_and(|sender| sender.available());
    let site = ctx
        .core
        .mail_sender()
        .and_then(|sender| sender.site().err())
        .is_some_and(|reason| reason == crate::sender::NO_SITE_ADDRESS);
    let mail = match mail_site(ctx) {
        Ok(_) => MailState {
            ready: true,
            reason: None,
            site: false,
        },
        Err(err) => MailState {
            ready: false,
            reason: Some(err.to_string()),
            site,
        },
    };
    Ok(Options {
        bot,
        bot_username,
        bots: telegram_video::bots(ctx, &mut conn).await?,
        mail,
        sections: BotSection::ALL
            .into_iter()
            .map(|key| SectionOption {
                title: key.title().to_owned(),
                available: key
                    .module()
                    .is_none_or(|m| enabled.iter().any(|e| e == m.as_str())),
                key,
            })
            .chain(
                ctx.core
                    .published_screens()
                    .into_iter()
                    .map(|(target, title)| SectionOption {
                        key: BotSection::Screen(target),
                        title,
                        available: true,
                    }),
            )
            .chain(
                surveys::store::manual(&mut conn)
                    .await?
                    .into_iter()
                    .map(|survey| SectionOption {
                        key: BotSection::Survey(SurveySection::new(survey.id)),
                        title: format!("Опрос: {}", survey.title),
                        available: true,
                    }),
            )
            .chain(modules.into_iter().filter_map(|(id, label)| {
                let value = format!("{}:{id}", sn_domain::bot_layout::MODULE_CALLBACK_PREFIX);
                Some(SectionOption {
                    key: BotSection::External(value.try_into().ok()?),
                    title: ctx.core.bot_module_label(&id, &label),
                    available: true,
                })
            }))
            .collect(),
        tariffs,
        filter: sn_store::filter_options(conn.conn()).await?,
        limits: LIMITS,
        auto: auto::options(&mut conn).await?,
        site: site::setting(&mut conn).await?,
        disk: disk::state(ctx),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsubscribe {
    Unknown,
    Preview,
    Asked,
    Done,
    Restored,
}

pub struct UnsubscribeView {
    pub state: Unsubscribe,
    pub email: Option<String>,
    pub brand: String,
    pub locale: Locale,
}

async fn unsubscribe_step(
    ctx: &ModuleContext,
    token: Uuid,
    act: Option<bool>,
) -> Result<UnsubscribeView, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let brand = match mail_site(ctx) {
        Ok(site) => site.brand,
        Err(_) => store::brand(&mut conn).await?,
    };
    if token == PREVIEW_TOKEN {
        return Ok(UnsubscribeView {
            state: Unsubscribe::Preview,
            email: None,
            brand,
            locale: Locale::Ru,
        });
    }
    let Some(who) = store::subscriber(&mut conn, token).await? else {
        return Ok(UnsubscribeView {
            state: Unsubscribe::Unknown,
            email: None,
            brand,
            locale: Locale::Ru,
        });
    };
    let state = match act {
        None if who.unsubscribed => Unsubscribe::Done,
        None => Unsubscribe::Asked,
        Some(true) => {
            if store::unsubscribe(&mut conn, &who).await? {
                conn.audit()
                    .record(&AuditEntry {
                        actor_kind: ActorKind::Client,
                        actor_id: Some(who.client_id.0),
                        action: "broadcast.unsubscribed".into(),
                        entity_kind: Some(AUDIT_ENTITY.into()),
                        entity_id: Some(who.broadcast_id),
                        details: serde_json::json!({}),
                        ip: None,
                    })
                    .await?;
            }
            Unsubscribe::Done
        }
        Some(false) => {
            if store::resubscribe(&mut conn, &who.email).await? {
                conn.audit()
                    .record(&AuditEntry {
                        actor_kind: ActorKind::Client,
                        actor_id: Some(who.client_id.0),
                        action: "broadcast.resubscribed".into(),
                        entity_kind: Some(AUDIT_ENTITY.into()),
                        entity_id: Some(who.broadcast_id),
                        details: serde_json::json!({}),
                        ip: None,
                    })
                    .await?;
            }
            Unsubscribe::Restored
        }
    };
    let locale = store::client_locale(&mut conn, who.client_id).await?;
    Ok(UnsubscribeView {
        state,
        email: Some(who.email),
        brand,
        locale,
    })
}

pub async fn unsubscribe_view(
    ctx: &ModuleContext,
    token: Uuid,
) -> Result<UnsubscribeView, BroadcastError> {
    unsubscribe_step(ctx, token, None).await
}

pub async fn unsubscribe(
    ctx: &ModuleContext,
    token: Uuid,
) -> Result<UnsubscribeView, BroadcastError> {
    unsubscribe_step(ctx, token, Some(true)).await
}

pub async fn resubscribe(
    ctx: &ModuleContext,
    token: Uuid,
) -> Result<UnsubscribeView, BroadcastError> {
    unsubscribe_step(ctx, token, Some(false)).await
}

pub async fn public_image(
    ctx: &ModuleContext,
    key: Uuid,
) -> Result<Option<(String, axum::body::Bytes)>, BroadcastError> {
    let now = std::time::Instant::now();
    if let Some(kept) = kept::PUBLIC.get(key, now) {
        return Ok(Some(kept));
    }
    let mut conn = ctx.store.conn().await?;
    let Some(image) = store::image_by_key(&mut conn, key).await? else {
        return Ok(None);
    };
    let bytes = axum::body::Bytes::from(image.bytes);
    kept::PUBLIC.put(key, &image.content_type, bytes.clone(), now);
    Ok(Some((image.content_type, bytes)))
}

pub async fn public_video(
    ctx: &ModuleContext,
    key: Uuid,
    wanted: Option<Wanted>,
) -> Result<Option<MediaPart>, BroadcastError> {
    let id = {
        let mut conn = ctx.store.conn().await?;
        store::video_by_key(&mut conn, key).await?
    };
    match id {
        Some(id) => Ok(Some(media_part(ctx, id, wanted).await?)),
        None => Ok(None),
    }
}

pub async fn public_poster(
    ctx: &ModuleContext,
    key: Uuid,
) -> Result<Option<(String, axum::body::Bytes)>, BroadcastError> {
    let now = std::time::Instant::now();
    if let Some(kept) = kept::PUBLIC.get(key, now) {
        return Ok(Some(kept));
    }
    let mut conn = ctx.store.conn().await?;
    let Some(bytes) = store::poster_by_key(&mut conn, key).await? else {
        return Ok(None);
    };
    let content_type = ImageKind::sniff(&bytes)
        .unwrap_or(ImageKind::Jpeg)
        .content_type()
        .to_string();
    let bytes = axum::body::Bytes::from(bytes);
    kept::PUBLIC.put(key, &content_type, bytes.clone(), now);
    Ok(Some((content_type, bytes)))
}

pub async fn cleanup(ctx: &ModuleContext) -> Result<u64, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    telegram_video::prune(&mut conn).await?;
    site::prune(&mut conn).await?;
    notices::prune(&mut conn).await?;
    lists::prune(&mut conn, ORPHAN_AFTER_HOURS).await?;
    let images = store::prune_images(&mut conn, ORPHAN_AFTER_HOURS).await?;
    drop(conn);
    Ok(images + disk::prune(ctx).await?)
}

pub async fn forget_stale_templates(ctx: &ModuleContext) -> Result<u64, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    Ok(store::prune_templates(&mut conn).await?)
}

pub struct BroadcastModule;

#[async_trait]
impl Module for BroadcastModule {
    fn id(&self) -> ModuleId {
        ModuleId::Broadcast
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn client_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(site::client(ctx))
    }

    fn public_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::public(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: CLEANUP_TASK,
                every: Duration::from_secs(6 * 3600),
            },
            ScheduledTask {
                name: AUTO_TASK,
                every: Duration::from_secs(AUTO_EVERY_SECS),
            },
            ScheduledTask {
                name: sales::SALES_TASK,
                every: Duration::from_secs(sales::SALES_EVERY_SECS),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            CLEANUP_TASK => {
                let stale = forget_stale_templates(ctx).await?;
                if stale > 0 {
                    tracing::info!(stale, "рассылки: забыты названия шаблонов без черновика");
                }
                let removed = cleanup(ctx).await?;
                if removed > 0 {
                    tracing::info!(removed, "рассылки: удалены неиспользуемые картинки");
                }
                Ok(())
            }
            AUTO_TASK if ctx.core.core_settings().maintenance.enabled => {
                tracing::debug!("рассылки: идут технические работы, правила ждут");
                Ok(())
            }
            AUTO_TASK => {
                let now = {
                    let mut conn = ctx.store.conn().await?;
                    crate::catalog::db_now(&mut conn).await?
                };
                auto::check(ctx, now).await.map(|_| ())
            }
            sales::SALES_TASK => sales::refresh(&ctx.store).await.map(|_| ()),
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
