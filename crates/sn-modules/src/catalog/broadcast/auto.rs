use super::auto_catch_up::{self, CatchUp, Earlier};
use super::auto_promo::{self, PromoCount, PromoOptions, RulePromo, Words};
use super::auto_store::{self, Bounds, Found, NewCase, Parsed, Probe, RuleRow, Tally};
use super::auto_tariff::{About, Note, Parts, Titles, Wants};
use super::site::{self, RuleMarks, RuleShow};
use super::store::{self, ImageMeta, Poster, Problem, Progress};
use super::{
    BroadcastError, ButtonSpec, Channel, DAYS_MAX, Lane, MediaKind, auto_tariff,
    check_media_channel, check_poster, clean_buttons, clean_caption, clean_subject, invalid,
    mail_site, media_of, rejected, telegram_video,
};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::client::{Languages, Locale};
use sn_domain::format::{group_digits, money_compact, plural_ru};
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::settings::{TrialSettings, keys};
use sn_store::{ActorKind, AuditEntry, ClientConditions, Db, StoreError, Tx};
use std::collections::{HashMap, HashSet};

pub const AUTO_TASK: &str = "auto";
pub const AUTO_EVERY_SECS: u64 = 300;
pub const CATCH_UP_HOURS: i64 = 24;
pub const RULE_ENTITY: &str = "broadcast_rule";
pub const RULES_MAX: usize = 50;
pub const MINUTES_MIN: u16 = 10;
pub const MINUTES_MAX: u16 = 10_080;
pub const HOURS_MAX: u16 = 168;
pub const LAPSED_DAYS_MAX: u16 = 365;
pub const PERCENT_MIN: u8 = 10;
pub const PERCENT_MAX: u8 = 100;
pub const PERCENT_DEFAULT: u8 = 80;
const BATCH: i64 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    NoSubscription,
    TrialNotConnected,
    TrialExpiring,
    Expiring,
    TrafficLow,
    TrialEnded,
    Expired,
    NoPurchase,
    Lapsed,
    NotConnected,
    UnpaidOrder,
    FirstPurchase,
    Idle,
    DevicesFull,
}

impl Trigger {
    pub const ALL: [Trigger; 14] = [
        Trigger::NoSubscription,
        Trigger::TrialNotConnected,
        Trigger::TrialExpiring,
        Trigger::Expiring,
        Trigger::TrafficLow,
        Trigger::TrialEnded,
        Trigger::Expired,
        Trigger::NoPurchase,
        Trigger::Lapsed,
        Trigger::NotConnected,
        Trigger::UnpaidOrder,
        Trigger::FirstPurchase,
        Trigger::Idle,
        Trigger::DevicesFull,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Trigger::NoSubscription => "no_subscription",
            Trigger::TrialNotConnected => "trial_not_connected",
            Trigger::TrialExpiring => "trial_expiring",
            Trigger::Expiring => "expiring",
            Trigger::TrafficLow => "traffic_low",
            Trigger::TrialEnded => "trial_ended",
            Trigger::Expired => "expired",
            Trigger::NoPurchase => "no_purchase",
            Trigger::Lapsed => "lapsed",
            Trigger::NotConnected => "not_connected",
            Trigger::UnpaidOrder => "unpaid_order",
            Trigger::FirstPurchase => "first_purchase",
            Trigger::Idle => "idle",
            Trigger::DevicesFull => "devices_full",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Trigger::ALL.into_iter().find(|t| t.as_str() == value)
    }

    pub const fn title(self) -> &'static str {
        match self {
            Trigger::NoSubscription => "Не взял ни пробный период, ни подписку",
            Trigger::TrialNotConnected => "Пробный период без подключений",
            Trigger::TrialExpiring => "Пробный период скоро закончится",
            Trigger::Expiring => "Подписка скоро закончится",
            Trigger::TrafficLow => "Заканчивается трафик",
            Trigger::TrialEnded => "Пробный период закончился, покупки нет",
            Trigger::Expired => "Подписка закончилась и не продлена",
            Trigger::NoPurchase => "Нет покупок после регистрации",
            Trigger::Lapsed => "Давно не покупал",
            Trigger::NotConnected => "Нет подключений после покупки",
            Trigger::UnpaidOrder => "Счёт создан и не оплачен",
            Trigger::FirstPurchase => "Первая покупка",
            Trigger::Idle => "Давно не пользовался VPN",
            Trigger::DevicesFull => "Заняты все устройства",
        }
    }

    pub const fn min_amount(self) -> u16 {
        match self {
            Trigger::Expired | Trigger::TrialEnded | Trigger::TrafficLow | Trigger::DevicesFull => {
                0
            }
            _ => 1,
        }
    }

    pub const fn lowest(self, unit: Unit) -> u16 {
        match unit {
            Unit::Minutes => MINUTES_MIN,
            Unit::Hours | Unit::Days => self.min_amount(),
        }
    }

    pub const fn by_minutes(self) -> bool {
        matches!(self, Trigger::Expiring)
    }

    pub const fn max_amount(self, unit: Unit) -> u16 {
        match (self, unit) {
            (_, Unit::Minutes) => MINUTES_MAX,
            (_, Unit::Hours) => HOURS_MAX,
            (Trigger::Lapsed, Unit::Days) => LAPSED_DAYS_MAX,
            (_, Unit::Days) => DAYS_MAX,
        }
    }

    pub const fn without_subscription(self) -> bool {
        matches!(
            self,
            Trigger::Lapsed | Trigger::Expired | Trigger::TrialEnded | Trigger::NoSubscription
        )
    }

    pub const fn fixed(self) -> bool {
        matches!(self, Trigger::DevicesFull)
    }

    pub const fn has_tariff(self) -> bool {
        !matches!(self, Trigger::NoPurchase | Trigger::NoSubscription)
    }

    pub const fn has_connections(self) -> bool {
        !matches!(self, Trigger::NoSubscription)
    }

    pub const fn has_autorenew(self) -> bool {
        !matches!(
            self,
            Trigger::NoPurchase | Trigger::NoSubscription | Trigger::UnpaidOrder | Trigger::Lapsed
        )
    }

    pub const fn by_percent(self) -> bool {
        matches!(self, Trigger::TrafficLow)
    }

    pub const fn catches_up(self) -> bool {
        matches!(
            self,
            Trigger::NoSubscription
                | Trigger::TrialNotConnected
                | Trigger::TrialEnded
                | Trigger::Expired
                | Trigger::NoPurchase
                | Trigger::Lapsed
                | Trigger::NotConnected
                | Trigger::Idle
        )
    }

    pub fn timing(self, delay: Delay, percent: Option<u8>) -> String {
        let span = delay.words();
        match self {
            Trigger::TrafficLow => format!(
                "когда израсходовано {}% трафика",
                percent.unwrap_or(PERCENT_DEFAULT)
            ),
            Trigger::Expiring | Trigger::TrialExpiring => format!("за {span} до окончания"),
            Trigger::Expired | Trigger::TrialEnded if delay.amount == 0 => {
                "сразу после окончания".into()
            }
            Trigger::Expired | Trigger::TrialEnded => format!("через {span} после окончания"),
            Trigger::NoPurchase | Trigger::NoSubscription => {
                format!("через {span} после регистрации")
            }
            Trigger::Lapsed => format!("через {span} без подписки"),
            Trigger::NotConnected => format!("через {span} после покупки"),
            Trigger::TrialNotConnected => format!("через {span} после выдачи пробного периода"),
            Trigger::UnpaidOrder => format!("через {span} после создания счёта"),
            Trigger::FirstPurchase => format!("через {span} после первой покупки"),
            Trigger::Idle => format!("после {span} без подключений"),
            Trigger::DevicesFull => "когда заняты все устройства".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Minutes,
    Hours,
    #[default]
    Days,
}

impl Unit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Unit::Minutes => "minutes",
            Unit::Hours => "hours",
            Unit::Days => "days",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Unit::Minutes, Unit::Hours, Unit::Days]
            .into_iter()
            .find(|u| u.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delay {
    pub amount: u16,
    pub unit: Unit,
}

impl Delay {
    pub const fn days(amount: u16) -> Self {
        Delay {
            amount,
            unit: Unit::Days,
        }
    }

    pub const fn hours(amount: u16) -> Self {
        Delay {
            amount,
            unit: Unit::Hours,
        }
    }

    pub const fn minutes(amount: u16) -> Self {
        Delay {
            amount,
            unit: Unit::Minutes,
        }
    }

    pub const fn urgent(self) -> bool {
        matches!(self.unit, Unit::Minutes)
    }

    pub fn span(self) -> Duration {
        match self.unit {
            Unit::Minutes => Duration::minutes(i64::from(self.amount)),
            Unit::Hours => Duration::hours(i64::from(self.amount)),
            Unit::Days => Duration::days(i64::from(self.amount)),
        }
    }

    pub fn words(self) -> String {
        let n = u64::from(self.amount);
        match self.unit {
            Unit::Minutes => format!("{n} {}", plural_ru(n, "минуту", "минуты", "минут")),
            Unit::Hours => format!("{n} {}", plural_ru(n, "час", "часа", "часов")),
            Unit::Days => format!("{n} {}", plural_ru(n, "день", "дня", "дней")),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Localized {
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub buttons: Vec<ButtonSpec>,
}

impl Localized {
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
            && self.buttons.is_empty()
            && self.subject.as_deref().is_none_or(|s| s.trim().is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TriggerOption {
    pub key: Trigger,
    pub title: &'static str,
    pub min: u16,
    pub days_max: u16,
    pub minutes: bool,
    pub percent: bool,
    pub fixed: bool,
    pub tariff: bool,
    pub autorenew: bool,
    pub connections: bool,
    pub catch_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AutoOptions {
    pub every_minutes: u64,
    pub catch_up_hours: i64,
    pub rules_max: usize,
    pub days_max: u16,
    pub hours_max: u16,
    pub minutes_min: u16,
    pub minutes_max: u16,
    pub percent_min: u8,
    pub percent_max: u8,
    pub percent_default: u8,
    pub english: bool,
    pub promo: PromoOptions,
    pub triggers: Vec<TriggerOption>,
}

pub async fn english_on(db: &mut impl Db) -> Result<bool, StoreError> {
    Ok(db
        .settings()
        .get(keys::LANGUAGES)
        .await?
        .and_then(|value| serde_json::from_value::<Languages>(value).ok())
        .is_some_and(|languages| languages.english))
}

pub async fn options(db: &mut impl Db) -> Result<AutoOptions, StoreError> {
    Ok(AutoOptions {
        every_minutes: AUTO_EVERY_SECS / 60,
        catch_up_hours: CATCH_UP_HOURS,
        rules_max: RULES_MAX,
        days_max: DAYS_MAX,
        hours_max: HOURS_MAX,
        minutes_min: MINUTES_MIN,
        minutes_max: MINUTES_MAX,
        percent_min: PERCENT_MIN,
        percent_max: PERCENT_MAX,
        percent_default: PERCENT_DEFAULT,
        english: english_on(db).await?,
        promo: auto_promo::options(db).await?,
        triggers: Trigger::ALL
            .into_iter()
            .map(|key| TriggerOption {
                key,
                title: key.title(),
                min: key.min_amount(),
                days_max: key.max_amount(Unit::Days),
                minutes: key.by_minutes(),
                percent: key.by_percent(),
                fixed: key.fixed(),
                tariff: key.has_tariff(),
                autorenew: key.has_autorenew(),
                connections: key.has_connections(),
                catch_up: key.catches_up(),
            })
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RuleDraft {
    pub trigger: Trigger,
    #[serde(default, alias = "days")]
    pub amount: u16,
    #[serde(default)]
    pub unit: Unit,
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub with_autorenew: bool,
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
    #[serde(default)]
    pub en: Option<Localized>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub audience: Option<ClientConditions>,
    #[serde(default)]
    pub promo: Option<RulePromo>,
    #[serde(default)]
    pub site: Option<RuleShow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleContent {
    pub trigger: Trigger,
    pub delay: Delay,
    pub percent: Option<u8>,
    pub with_autorenew: bool,
    pub channel: Channel,
    pub subject: Option<String>,
    pub text: String,
    pub image_id: Option<i64>,
    pub poster_id: Option<i64>,
    pub buttons: Vec<ButtonSpec>,
    pub en: Option<Localized>,
    pub audience: Option<ClientConditions>,
    pub promo: Option<RulePromo>,
    pub site: Option<RuleShow>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RuleStats {
    pub cases: i64,
    pub unreachable: i64,
    pub progress: Progress,
    pub last_sent_at: Option<DateTime<Utc>>,
}

impl From<Tally> for RuleStats {
    fn from(tally: Tally) -> Self {
        RuleStats {
            cases: tally.cases,
            unreachable: tally.unreachable,
            progress: tally.progress,
            last_sent_at: tally.last_sent_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub id: i64,
    pub trigger: Trigger,
    pub amount: u16,
    pub unit: Unit,
    pub percent: Option<u8>,
    pub with_autorenew: bool,
    pub title: &'static str,
    pub timing: String,
    pub channel: Channel,
    pub subject: Option<String>,
    pub text: String,
    pub image: Option<ImageMeta>,
    pub poster: Option<Poster>,
    pub buttons: Vec<ButtonSpec>,
    pub en: Option<Localized>,
    pub audience: Option<ClientConditions>,
    pub audience_label: Option<String>,
    pub promo: Option<RulePromo>,
    pub preset: Option<String>,
    pub enabled: bool,
    pub notice: Option<String>,
    pub sending_notices: Vec<String>,
    pub checked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub site: RuleShow,
    pub site_marks: RuleMarks,
    pub stats: RuleStats,
    pub promo_count: PromoCount,
    pub catch_up: Option<CatchUp>,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleItem {
    pub id: i64,
    pub trigger: Trigger,
    pub amount: u16,
    pub unit: Unit,
    pub percent: Option<u8>,
    pub with_autorenew: bool,
    pub title: &'static str,
    pub timing: String,
    pub channel: Channel,
    pub preview: String,
    pub has_image: bool,
    pub buttons: usize,
    pub english: bool,
    pub audience_label: Option<String>,
    pub promo: Option<RulePromo>,
    pub site: RuleShow,
    pub preset: Option<String>,
    pub bulk: bool,
    pub enabled: bool,
    pub notice: Option<String>,
    pub stats: RuleStats,
    pub promo_count: PromoCount,
    pub catch_up: Option<CatchUp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReachQuery {
    pub trigger: Trigger,
    #[serde(default, alias = "days")]
    pub amount: u16,
    #[serde(default)]
    pub unit: Unit,
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub with_autorenew: bool,
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub audience: Option<ClientConditions>,
    #[serde(default)]
    pub promo: Option<RulePromo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EarlierQuery {
    #[serde(flatten)]
    pub rule: ReachQuery,
    #[serde(default)]
    pub channel: Channel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct EarlierReach {
    pub clients: i64,
    pub minutes: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct AutoReach {
    pub cases: i64,
    pub recipients: i64,
    pub stopped: i64,
    pub emails: i64,
    pub unsubscribed: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CheckReport {
    pub rules: usize,
    pub cases: usize,
    pub queued: usize,
}

fn check_when(
    trigger: Trigger,
    amount: u16,
    unit: Unit,
    percent: Option<u8>,
) -> Result<(Delay, Option<u8>), BroadcastError> {
    if trigger.by_percent() {
        let value = percent.unwrap_or(PERCENT_DEFAULT);
        if !(PERCENT_MIN..=PERCENT_MAX).contains(&value) {
            return Err(invalid(format!(
                "Порог: от {PERCENT_MIN} до {PERCENT_MAX}% трафика"
            )));
        }
        return Ok((Delay::days(0), Some(value)));
    }
    if trigger.fixed() {
        return Ok((Delay::days(0), None));
    }
    if unit == Unit::Minutes && !trigger.by_minutes() {
        return Err(invalid(format!(
            "Когда: минуты доступны только для события «{}»",
            Trigger::Expiring.title()
        )));
    }
    let min = trigger.lowest(unit);
    let max = trigger.max_amount(unit);
    if amount < min || amount > max {
        let what = match unit {
            Unit::Minutes => "минут",
            Unit::Hours => "часов",
            Unit::Days => "дней",
        };
        return Err(invalid(format!("Когда: число {what} от {min} до {max}")));
    }
    let delay = Delay { amount, unit };
    if delay.span() < Duration::days(1) {
        match trigger {
            Trigger::Idle => return Err(invalid("Когда: без подключений — не меньше суток")),
            Trigger::Lapsed => return Err(invalid("Когда: без подписки — не меньше суток")),
            _ => {}
        }
    }
    Ok((delay, None))
}

fn english(err: BroadcastError) -> BroadcastError {
    match err {
        BroadcastError::Rejected { code, message } => BroadcastError::Rejected {
            code,
            message: format!("Текст на английском. {message}"),
        },
        other => other,
    }
}

fn clean_en(
    en: Option<&Localized>,
    channel: Channel,
    media: Option<MediaKind>,
) -> Result<Option<Localized>, BroadcastError> {
    let Some(en) = en.filter(|en| !en.is_blank()) else {
        return Ok(None);
    };
    let subject = match en.subject.as_deref().map(str::trim) {
        Some(subject) if !subject.is_empty() => {
            clean_subject(Some(subject), channel).map_err(english)?
        }
        _ => None,
    };
    Ok(Some(Localized {
        subject,
        text: clean_caption(&en.text, media).map_err(english)?,
        buttons: clean_buttons(&en.buttons).map_err(english)?,
    }))
}

pub fn check_audience(
    trigger: Trigger,
    audience: Option<&ClientConditions>,
) -> Result<Option<ClientConditions>, BroadcastError> {
    let Some(audience) = audience.filter(|a| !a.is_empty()) else {
        return Ok(None);
    };
    audience
        .check()
        .map_err(|message| invalid(format!("Кому: {message}")))?;
    if audience.status.is_some()
        || audience.ends.is_some()
        || audience.ended.is_some()
        || audience.from.is_some()
        || audience.to.is_some()
    {
        return Err(invalid(
            "Кому: состояние подписки и сроки задаёт само правило, в «Кому» их нет",
        ));
    }
    if !trigger.has_tariff() && (!audience.tariff.is_empty() || !audience.category.is_empty()) {
        return Err(invalid(
            "Кому: у этого события нет подписки, тариф и категория не подходят",
        ));
    }
    if !trigger.has_autorenew() && audience.autorenew.is_some() {
        return Err(invalid(
            "Кому: у этого события нет подписки с автопродлением, это условие не подходит",
        ));
    }
    if !trigger.has_autorenew() && audience.has_extra() {
        return Err(invalid(
            "Кому: у этого события нет действующей подписки, условие о доп. устройствах не подходит",
        ));
    }
    if !trigger.has_connections()
        && (audience.connected.is_some()
            || audience.connected_days.is_some()
            || audience.idle_days.is_some())
    {
        return Err(invalid(
            "Кому: у этого события у клиента нет подписок, условие о подключениях не подходит",
        ));
    }
    Ok(Some(audience.clone()))
}

async fn cleaned(
    ctx: &ModuleContext,
    db: &mut impl Db,
    draft: &RuleDraft,
    trial: &TrialSettings,
) -> Result<RuleContent, BroadcastError> {
    if draft.channel == Channel::Site {
        return Err(invalid(
            "Правило пишет в бот или на почту, показ на сайте включается отдельно",
        ));
    }
    let (delay, percent) = check_when(draft.trigger, draft.amount, draft.unit, draft.percent)?;
    let media = media_of(db, draft.image_id).await?;
    check_media_channel(media, draft.channel)?;
    super::disk::check_channel(db, draft.image_id, false).await?;
    check_poster(db, draft.poster_id, draft.image_id).await?;
    let content = RuleContent {
        trigger: draft.trigger,
        delay,
        percent,
        with_autorenew: draft.with_autorenew && draft.trigger == Trigger::Expiring,
        channel: draft.channel,
        subject: clean_subject(draft.subject.as_deref(), draft.channel)?,
        text: clean_caption(&draft.text, media)?,
        image_id: draft.image_id,
        poster_id: draft.poster_id,
        buttons: clean_buttons(&draft.buttons)?,
        en: clean_en(draft.en.as_ref(), draft.channel, media)?,
        audience: check_audience(draft.trigger, draft.audience.as_ref())?,
        promo: draft.promo.map(RulePromo::checked).transpose()?,
        site: draft.site.map(RuleShow::checked).transpose()?,
    };
    let en_buttons = content.en.iter().flat_map(|en| &en.buttons);
    if content
        .buttons
        .iter()
        .chain(en_buttons)
        .any(|button| matches!(button.section, Some(super::BotSection::Survey(_))))
    {
        return Err(invalid(
            "Опрос не отправить автоматической рассылкой. Выберите повод в самом опросе",
        ));
    }
    super::check_bot_buttons(ctx, db, content.channel, &content.buttons).await?;
    if let Some(en) = &content.en {
        super::check_bot_buttons(ctx, db, content.channel, &en.buttons).await?;
    }
    auto_tariff::absent(content.trigger, texts(&content))?;
    check_promo(&content, media)?;
    auto_tariff::fits(db, trial, &content, media, |locale, text| {
        match &content.promo {
            Some(promo) => Words::longest(promo, locale).html(text),
            None => text.to_string(),
        }
    })
    .await?;
    if let Some(promo) = &content.promo {
        auto_promo::fits(db, promo).await?;
    }
    Ok(content)
}

fn texts(content: &RuleContent) -> impl Iterator<Item = &str> {
    let en = content.en.as_ref();
    [content.subject.as_deref(), Some(content.text.as_str())]
        .into_iter()
        .chain([
            en.and_then(|en| en.subject.as_deref()),
            en.map(|en| en.text.as_str()),
        ])
        .flatten()
}

fn check_promo(content: &RuleContent, media: Option<MediaKind>) -> Result<(), BroadcastError> {
    let Some(promo) = &content.promo else {
        return auto_promo::stray(texts(content));
    };
    auto_promo::misplaced(promo, texts(content))?;
    let with = match promo.personal {
        Some(_) => "Вместе со скидкой",
        None => "Вместе с промокодом",
    };
    let with_code = |err: BroadcastError| match err {
        BroadcastError::Rejected { code, message } => BroadcastError::Rejected {
            code,
            message: format!("{with}. {message}"),
        },
        other => other,
    };
    let fits = |locale: Locale, text: &str| {
        clean_caption(&Words::longest(promo, locale).html(text), media)
            .map(|_| ())
            .map_err(with_code)
    };
    fits(Locale::Ru, &content.text)?;
    if let Some(en) = &content.en {
        fits(Locale::En, &en.text).map_err(english)?;
    }
    Ok(())
}

pub(super) fn ready(
    ctx: &ModuleContext,
    channel: Channel,
    enabled: bool,
) -> Result<(), BroadcastError> {
    if enabled && channel.has(Lane::Email) {
        mail_site(ctx)?;
    }
    Ok(())
}

async fn promo_ready(
    db: &mut impl Db,
    promo: Option<&RulePromo>,
    enabled: bool,
) -> Result<(), BroadcastError> {
    if let Some(promo) = promo.filter(|_| enabled) {
        auto_promo::ready(db, promo).await?;
    }
    Ok(())
}

pub(super) fn audit(
    action: &str,
    admin: Option<AdminId>,
    id: i64,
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
        entity_kind: Some(RULE_ENTITY.into()),
        entity_id: Some(id),
        details,
        ip: None,
    }
}

async fn names(
    db: &mut impl Db,
    rows: &[&RuleRow],
) -> Result<Option<super::AudienceNames>, BroadcastError> {
    if rows.iter().all(|row| row.audience.is_none()) {
        return Ok(None);
    }
    let options = sn_store::filter_options(db.conn()).await?;
    Ok(Some(super::AudienceNames {
        tariffs: options.tariff_names(),
        categories: options.category_names(),
        currency: crate::catalog::installation_currency(db).await?,
    }))
}

fn audience_label(
    audience: Option<&ClientConditions>,
    names: Option<&super::AudienceNames>,
) -> Option<String> {
    let audience = audience?;
    let label = super::Audience::Filter(audience.clone()).describe(None, names);
    Some(label)
}

async fn view(db: &mut impl Db, id: i64) -> Result<Rule, BroadcastError> {
    let row = auto_store::row(db, id).await?;
    let parsed = auto_store::parse(&row)?;
    let names = names(db, &[&row]).await?;
    let image = match row.image_id {
        Some(image) => store::image_meta(db, image).await?,
        None => None,
    };
    let stats = auto_store::tallies(db, &[id])
        .await?
        .remove(&id)
        .unwrap_or_default()
        .into();
    let problems = auto_store::problems(db, id).await?;
    let sending_notices = auto_store::sending_notices(db, id).await?;
    let promo_count = auto_promo::counts(db, &[id])
        .await?
        .remove(&id)
        .unwrap_or_default();
    let site_marks = site::rule_marks(db, id).await?;
    let catch_up = auto_catch_up::views(db, &HashMap::from([(id, parsed.channel)]))
        .await?
        .remove(&id);
    Ok(Rule {
        id: row.id,
        trigger: parsed.trigger,
        amount: parsed.delay.amount,
        unit: parsed.delay.unit,
        percent: parsed.percent,
        with_autorenew: row.with_autorenew,
        title: parsed.trigger.title(),
        timing: parsed.trigger.timing(parsed.delay, parsed.percent),
        channel: parsed.channel,
        subject: row.subject,
        poster: row.poster_id.zip(row.poster_key).map(|(id, key)| Poster {
            id,
            key,
            at: row.poster_at,
        }),
        text: row.text,
        image,
        buttons: parsed.buttons,
        en: parsed.en,
        audience_label: audience_label(parsed.audience.as_ref(), names.as_ref()),
        audience: parsed.audience,
        promo: parsed.promo,
        preset: row.preset,
        enabled: row.enabled,
        notice: row.notice,
        sending_notices,
        checked_at: row.checked_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
        site: parsed.site,
        site_marks,
        stats,
        promo_count,
        catch_up,
        problems,
    })
}

fn item(
    row: &RuleRow,
    parsed: Parsed,
    tally: Tally,
    promo_count: PromoCount,
    catch_up: Option<CatchUp>,
    names: Option<&super::AudienceNames>,
    video_notice: Option<String>,
) -> RuleItem {
    RuleItem {
        id: row.id,
        trigger: parsed.trigger,
        amount: parsed.delay.amount,
        unit: parsed.delay.unit,
        percent: parsed.percent,
        with_autorenew: row.with_autorenew,
        title: parsed.trigger.title(),
        timing: parsed.trigger.timing(parsed.delay, parsed.percent),
        channel: parsed.channel,
        preview: store::preview(&row.text),
        has_image: row.image_id.is_some(),
        buttons: parsed.buttons.len(),
        english: parsed.en.is_some(),
        audience_label: audience_label(parsed.audience.as_ref(), names),
        bulk: parsed.promo.is_none()
            && row
                .preset
                .as_deref()
                .is_some_and(|key| !super::presets::by_hand(key)),
        promo: parsed.promo,
        site: parsed.site,
        preset: row.preset.clone(),
        enabled: row.enabled,
        notice: row.notice.clone().or(video_notice),
        stats: tally.into(),
        promo_count,
        catch_up,
    }
}

pub async fn rules(ctx: &ModuleContext) -> Result<Vec<RuleItem>, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let rows = auto_store::rows(&mut conn).await?;
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let mut tallies = auto_store::tallies(&mut conn, &ids).await?;
    let mut counts = auto_promo::counts(&mut conn, &ids).await?;
    let names = names(&mut conn, &rows.iter().collect::<Vec<_>>()).await?;
    let parsed = rows
        .iter()
        .map(|row| Ok((row, auto_store::parse(row)?)))
        .collect::<Result<Vec<_>, StoreError>>()?;
    let channels = parsed
        .iter()
        .map(|(row, parsed)| (row.id, parsed.channel))
        .collect();
    let mut catch_ups = auto_catch_up::views(&mut conn, &channels).await?;
    let images: Vec<i64> = rows.iter().filter_map(|row| row.image_id).collect();
    let images = store::images_meta(&mut conn, &images).await?;
    let bots = match images.values().any(|image| image.telegram) {
        true => telegram_video::bots(ctx, &mut conn).await?,
        false => Vec::new(),
    };
    Ok(parsed
        .into_iter()
        .map(|(row, parsed)| {
            item(
                row,
                parsed,
                tallies.remove(&row.id).unwrap_or_default(),
                counts.remove(&row.id).unwrap_or_default(),
                catch_ups.remove(&row.id),
                names.as_ref(),
                row.image_id
                    .and_then(|image| images.get(&image))
                    .filter(|_| row.enabled)
                    .and_then(|image| telegram_video::text_only_notice(&bots, image)),
            )
        })
        .collect())
}

pub async fn rule(ctx: &ModuleContext, id: i64) -> Result<Rule, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let mut rule = view(&mut conn, id).await?;
    super::disk::mark(ctx, &mut rule.image);
    Ok(rule)
}

fn details(content: &RuleContent, enabled: bool) -> serde_json::Value {
    let code = content.promo.filter(|promo| promo.personal.is_none());
    let own = content.promo.filter(|promo| promo.personal.is_some());
    serde_json::json!({
        "trigger": content.trigger,
        "amount": content.delay.amount,
        "unit": content.delay.unit,
        "percent": content.percent,
        "channel": content.channel,
        "english": content.en.is_some(),
        "audience": content.audience,
        "promo_percent": code.filter(|promo| promo.amount.is_none()).map(|promo| promo.percent),
        "promo_amount": code.and_then(|promo| promo.amount).map(money_compact),
        "promo_days": code.map(|promo| promo.days),
        "promo_repeat_days": code.map(|promo| promo.repeat_days),
        "personal_percent": own.map(|promo| promo.percent),
        "personal_once": own.and_then(|promo| promo.personal).map(|personal| personal.once),
        "personal_days": own.map(|promo| promo.days).filter(|days| *days > 0),
        "personal_repeat_days": own.map(|promo| promo.repeat_days),
        "on_site": content.site.map(|site| site.shown),
        "site_card": content.site.map(|site| site.card),
        "enabled": enabled,
    })
}

pub async fn create_rule(
    ctx: &ModuleContext,
    draft: &RuleDraft,
    admin: Option<AdminId>,
) -> Result<Rule, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let content = cleaned(ctx, &mut tx, draft, &ctx.core.core_settings().trial).await?;
    if auto_store::rows(&mut tx).await?.len() >= RULES_MAX {
        return Err(invalid(format!(
            "Правил не больше {RULES_MAX}: удалите ненужные"
        )));
    }
    ready(ctx, content.channel, draft.enabled)?;
    promo_ready(&mut tx, content.promo.as_ref(), draft.enabled).await?;
    let id = auto_store::insert(&mut tx, &content, draft.enabled, None, admin).await?;
    tx.audit()
        .record(&audit(
            "broadcast.auto_created",
            admin,
            id,
            details(&content, draft.enabled),
        ))
        .await?;
    let view = view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn update_rule(
    ctx: &ModuleContext,
    id: i64,
    draft: &RuleDraft,
    admin: Option<AdminId>,
) -> Result<Rule, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let before = auto_store::lock(&mut tx, id).await?;
    let content = cleaned(ctx, &mut tx, draft, &ctx.core.core_settings().trial).await?;
    ready(ctx, content.channel, draft.enabled)?;
    promo_ready(&mut tx, content.promo.as_ref(), draft.enabled).await?;
    auto_store::update(&mut tx, id, &content, draft.enabled).await?;
    if before.enabled && !draft.enabled {
        auto_store::stop_queue(&mut tx, id).await?;
    }
    if !draft.enabled || !same_people(&before, &content) {
        cancel_catch_up(&mut tx, id, admin).await?;
    }
    tx.audit()
        .record(&audit(
            "broadcast.auto_updated",
            admin,
            id,
            details(&content, draft.enabled),
        ))
        .await?;
    let view = view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn switch_rule(
    ctx: &ModuleContext,
    id: i64,
    enabled: bool,
    admin: Option<AdminId>,
) -> Result<Rule, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let row = auto_store::lock(&mut tx, id).await?;
    if row.enabled != enabled {
        let parsed = auto_store::parse(&row)?;
        ready(ctx, parsed.channel, enabled)?;
        promo_ready(&mut tx, parsed.promo.as_ref(), enabled).await?;
        auto_store::set_enabled(&mut tx, id, enabled).await?;
        if !enabled {
            auto_store::stop_queue(&mut tx, id).await?;
            cancel_catch_up(&mut tx, id, admin).await?;
        }
        tx.audit()
            .record(&audit(
                if enabled {
                    "broadcast.auto_enabled"
                } else {
                    "broadcast.auto_disabled"
                },
                admin,
                id,
                serde_json::json!({}),
            ))
            .await?;
    }
    let view = view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn delete_rule(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<(), BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    auto_store::lock(&mut tx, id).await?;
    auto_store::remove(&mut tx, id).await?;
    let stopped = auto_store::stop_queue(&mut tx, id).await?;
    cancel_catch_up(&mut tx, id, admin).await?;
    tx.audit()
        .record(&audit(
            "broadcast.auto_deleted",
            admin,
            id,
            serde_json::json!({ "stopped": stopped }),
        ))
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn probe_of(db: &mut impl Db, query: &ReachQuery) -> Result<Probe, BroadcastError> {
    let (delay, percent) = check_when(query.trigger, query.amount, query.unit, query.percent)?;
    let audience = check_audience(query.trigger, query.audience.as_ref())?;
    let promo = query.promo.map(RulePromo::checked).transpose()?;
    Ok(Probe {
        trigger: query.trigger,
        delay,
        percent,
        with_autorenew: query.with_autorenew && query.trigger == Trigger::Expiring,
        rule: query.id,
        english: false,
        audience,
        currency: crate::catalog::installation_currency(db).await?,
        promo,
        shared: None,
        earlier: None,
    })
}

pub async fn rule_reach(
    ctx: &ModuleContext,
    query: &ReachQuery,
) -> Result<AutoReach, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let now = crate::catalog::db_now(&mut conn).await?;
    let probe = probe_of(&mut conn, query).await?;
    let bounds = Bounds::of(
        query.trigger,
        probe.delay.span(),
        now,
        Duration::hours(CATCH_UP_HOURS),
    );
    let counted = auto_store::count(&mut conn, &probe, &bounds).await?;
    Ok(AutoReach {
        cases: counted.cases,
        recipients: counted.recipients,
        stopped: counted.stopped,
        emails: counted.emails,
        unsubscribed: counted.unsubscribed,
    })
}

async fn count_earlier(
    db: &mut impl Db,
    mut probe: Probe,
    channel: Channel,
    now: DateTime<Utc>,
) -> Result<i64, StoreError> {
    let until = now - probe.delay.span() - Duration::hours(CATCH_UP_HOURS);
    probe.earlier = Some(Earlier::everyone(channel));
    auto_store::count_clients(db, &probe, &Bounds::before(now, until)).await
}

pub async fn rule_earlier(
    ctx: &ModuleContext,
    query: &EarlierQuery,
) -> Result<EarlierReach, BroadcastError> {
    let mut conn = ctx.store.conn().await?;
    let probe = probe_of(&mut conn, &query.rule).await?;
    if !query.rule.trigger.catches_up() {
        return Ok(EarlierReach::default());
    }
    let now = crate::catalog::db_now(&mut conn).await?;
    let clients = count_earlier(&mut conn, probe, query.channel, now).await?;
    Ok(EarlierReach {
        clients,
        minutes: auto_catch_up::minutes(clients, query.channel),
    })
}

fn same_people(before: &RuleRow, content: &RuleContent) -> bool {
    let repeat = |promo: &Option<RulePromo>| {
        promo.map(|promo| (promo.repeat_days, promo.personal.is_some()))
    };
    auto_store::parse(before).is_ok_and(|was| {
        was.trigger == content.trigger
            && was.delay.span() == content.delay.span()
            && was.percent == content.percent
            && before.with_autorenew == content.with_autorenew
            && was.channel == content.channel
            && was.audience == content.audience
            && repeat(&was.promo) == repeat(&content.promo)
    })
}

async fn cancel_catch_up(
    tx: &mut Tx,
    id: i64,
    admin: Option<AdminId>,
) -> Result<(), BroadcastError> {
    if let Some(queued) = auto_catch_up::cancel(tx, id).await? {
        tx.audit()
            .record(&audit(
                "broadcast.auto_catch_up_stopped",
                admin,
                id,
                serde_json::json!({ "queued": queued }),
            ))
            .await?;
    }
    Ok(())
}

pub async fn start_catch_up(
    ctx: &ModuleContext,
    id: i64,
    expected: i64,
    admin: Option<AdminId>,
) -> Result<Rule, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    let row = auto_store::lock(&mut tx, id).await?;
    let parsed = auto_store::parse(&row)?;
    if !row.enabled {
        return Err(rejected(
            "broadcast.catch_up",
            "Правило выключено: сначала включите его",
        ));
    }
    if !parsed.trigger.catches_up() {
        return Err(rejected(
            "broadcast.catch_up",
            "Это событие правило ловит целиком, отправлять отдельно некому",
        ));
    }
    if auto_catch_up::lock(&mut tx, id).await?.is_some() {
        return Err(rejected(
            "broadcast.catch_up",
            "Отправка тем, кто уже подходит, уже идёт",
        ));
    }
    ready(ctx, parsed.channel, true)?;
    promo_ready(&mut tx, parsed.promo.as_ref(), true).await?;
    let now = crate::catalog::db_now(&mut tx).await?;
    let channel = parsed.channel;
    let probe = rule_probe(&mut tx, &row, parsed, false).await?;
    let found = count_earlier(&mut tx, probe, channel, now).await?;
    if found == 0 {
        return Err(rejected(
            "broadcast.catch_up",
            "Таких клиентов уже нет: отправлять некому",
        ));
    }
    if auto_catch_up::grew(found, expected) {
        return Err(rejected(
            "broadcast.catch_up_grew",
            format!(
                "Подходящих стало больше: {}. Проверьте число и подтвердите ещё раз",
                group_digits(found.unsigned_abs())
            ),
        ));
    }
    auto_catch_up::start(&mut tx, id, found, now).await?;
    tx.audit()
        .record(&audit(
            "broadcast.auto_catch_up_started",
            admin,
            id,
            serde_json::json!({ "total": found }),
        ))
        .await?;
    let view = view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn stop_catch_up(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<Rule, BroadcastError> {
    let mut tx = ctx.store.begin().await?;
    auto_store::lock(&mut tx, id).await?;
    cancel_catch_up(&mut tx, id, admin).await?;
    let view = view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    Fresh,
    Earlier,
}

#[derive(Debug, Clone, Copy, Default)]
struct Round {
    cases: usize,
    queued: usize,
    more: bool,
}

pub async fn check(ctx: &ModuleContext, now: DateTime<Utc>) -> Result<CheckReport, ModuleError> {
    let (ids, catching, english) = {
        let mut conn = ctx.store.conn().await?;
        auto_promo::close(&mut conn, None).await?;
        (
            auto_store::enabled_ids(&mut conn).await?,
            auto_catch_up::running(&mut conn).await?,
            english_on(&mut conn).await?,
        )
    };
    let mail = mail_site(ctx).map(|_| ()).map_err(|err| err.to_string());
    let mut report = CheckReport::default();
    for id in ids {
        report.rules += 1;
        loop {
            let round = check_rule(ctx, id, now, &mail, english, Pass::Fresh).await?;
            report.cases += round.cases;
            report.queued += round.queued;
            if !round.more {
                break;
            }
        }
    }
    for id in catching {
        let round = check_rule(ctx, id, now, &mail, english, Pass::Earlier).await?;
        report.cases += round.cases;
        report.queued += round.queued;
    }
    Ok(report)
}

fn mail_notice(channel: Channel, mail: &Result<(), String>) -> Option<String> {
    match (mail, channel) {
        (Err(reason), Channel::Email) => Some(format!(
            "{reason}. Пока почта не заработает, правило не срабатывает"
        )),
        (Err(reason), Channel::Both) => Some(format!(
            "{reason}. Письма по правилу не уходят, в бот сообщения уходят"
        )),
        _ => None,
    }
}

pub(super) fn traffic_mark(key: &str) -> Option<(i64, i32)> {
    let mut parts = key.split(':');
    if parts.next() != Some("traffic") {
        return None;
    }
    let subscription = parts.next()?.parse().ok()?;
    let seq = parts.next()?.parse().ok()?;
    Some((subscription, seq))
}

async fn rule_probe(
    db: &mut impl Db,
    row: &RuleRow,
    parsed: Parsed,
    english: bool,
) -> Result<Probe, StoreError> {
    let currency = match &parsed.audience {
        Some(audience) if audience.uses_money() => {
            crate::catalog::installation_currency(db).await?
        }
        _ => sn_domain::money::Currency::default(),
    };
    Ok(Probe {
        trigger: parsed.trigger,
        delay: parsed.delay,
        percent: parsed.percent,
        with_autorenew: row.with_autorenew,
        rule: Some(row.id),
        english: english && parsed.en.is_some(),
        audience: parsed.audience,
        currency,
        promo: parsed.promo,
        shared: None,
        earlier: None,
    })
}

struct Target {
    chat: Option<i64>,
    email: Option<String>,
    locale: Locale,
    part: i32,
    title: Option<String>,
}

impl Target {
    const fn reachable(&self) -> bool {
        self.chat.is_some() || self.email.is_some()
    }
}

async fn name_targets(
    ctx: &ModuleContext,
    db: &mut impl Db,
    row: &RuleRow,
    wants: Wants,
    day: NaiveDate,
    found: &[Found],
    targets: &mut [Target],
) -> Result<(), StoreError> {
    let named: Vec<&Found> = found
        .iter()
        .zip(targets.iter())
        .filter(|(_, target)| wants.apart(target.locale, target.email.is_some()))
        .map(|(f, _)| f)
        .collect();
    if named.is_empty() {
        return Ok(());
    }
    let titles = Titles::load(db, &ctx.core.core_settings().trial, &named).await?;
    let clients: Vec<i64> = named.iter().map(|f| f.client_id).collect();
    let mut parts = Parts::load(db, row.id, day, row.version, &clients).await?;
    for (f, target) in found.iter().zip(targets) {
        if !wants.apart(target.locale, target.email.is_some()) {
            continue;
        }
        let title = titles.of(f);
        target.part = parts.place(
            f.client_id,
            target.locale,
            About::of(f.subscription_id, &title),
        );
        if target.part > 0 && !wants.in_text(target.locale) {
            target.chat = None;
        }
        target.title = Some(title);
    }
    Ok(())
}

async fn check_rule(
    ctx: &ModuleContext,
    id: i64,
    now: DateTime<Utc>,
    mail: &Result<(), String>,
    english: bool,
    pass: Pass,
) -> Result<Round, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let row = match auto_store::lock(&mut tx, id).await {
        Ok(row) if row.enabled => row,
        Ok(_) | Err(StoreError::NotFound(_)) => {
            tx.rollback().await?;
            return Ok(Round::default());
        }
        Err(err) => return Err(err.into()),
    };
    let parsed = auto_store::parse(&row)?;
    let notice = mail_notice(parsed.channel, mail);
    let bot_lane = parsed.channel.has(Lane::Bot);
    let mail_lane = parsed.channel.has(Lane::Email) && mail.is_ok();
    if !bot_lane && !mail_lane {
        auto_store::set_checked(&mut tx, id, now, notice.as_deref()).await?;
        tx.commit().await?;
        return Ok(Round::default());
    }
    if let Some(promo) = &parsed.promo
        && let Some(reason) = auto_promo::waits(&mut tx, promo).await?
    {
        auto_store::set_checked(&mut tx, id, now, Some(&reason)).await?;
        tx.commit().await?;
        return Ok(Round::default());
    }
    if parsed.trigger == Trigger::TrafficLow {
        auto_store::rearm_traffic(&mut tx, id, parsed.percent.unwrap_or(PERCENT_DEFAULT)).await?;
    }
    let (trigger, span, channel, promo) = (
        parsed.trigger,
        parsed.delay.span(),
        parsed.channel,
        parsed.promo,
    );
    let urgent = parsed.delay.urgent();
    let wants = Wants::of(trigger, &row, parsed.en.as_ref());
    let on_site = parsed.site.shown && promo.is_none() && site::on(&mut tx).await?;
    let mut probe = rule_probe(&mut tx, &row, parsed, english).await?;
    probe.shared = wants.shared(mail_lane);
    let (bounds, limit) = match pass {
        Pass::Fresh => (
            Bounds::of(trigger, span, now, Duration::hours(CATCH_UP_HOURS)),
            BATCH,
        ),
        Pass::Earlier => {
            let run = auto_catch_up::lock(&mut tx, id).await?;
            let room = auto_catch_up::portion(channel) - auto_store::waiting(&mut tx, id).await?;
            let Some(run) = run.filter(|_| room > 0 && mail_lane == channel.has(Lane::Email))
            else {
                tx.rollback().await?;
                return Ok(Round::default());
            };
            probe.earlier = Some(Earlier {
                last_client_id: run.last_client_id,
                bot: bot_lane,
                mail: mail_lane,
            });
            (Bounds::before(now, run.started_at - span), room)
        }
    };
    let mut found = auto_store::found(&mut tx, &probe, &bounds, limit).await?;
    let full = i64::try_from(found.len()).unwrap_or(i64::MAX) >= limit;
    if pass == Pass::Earlier {
        let mut clients = HashSet::new();
        found.retain(|f| clients.insert(f.client_id));
    }
    let day = now.date_naive();
    let mut targets: Vec<Target> = found
        .iter()
        .map(|f| Target {
            chat: f.chat().filter(|_| bot_lane),
            email: f.mailbox().filter(|_| mail_lane).map(str::to_string),
            locale: f.locale(),
            part: 0,
            title: None,
        })
        .collect();
    name_targets(ctx, &mut tx, &row, wants, day, &found, &mut targets).await?;
    let mut batches: HashMap<(Locale, i32), i64> = HashMap::new();
    for target in &targets {
        let slot = (target.locale, target.part);
        if (on_site || target.reachable()) && !batches.contains_key(&slot) {
            let batch =
                auto_store::batch(&mut tx, id, day, row.version, target.locale, target.part)
                    .await?;
            batches.insert(slot, batch);
        }
    }
    let cases: Vec<NewCase<'_>> = found
        .iter()
        .zip(&targets)
        .map(|(f, target)| NewCase {
            key: &f.case_key,
            client_id: ClientId(f.client_id),
            due_at: f.due_at,
            batch: target
                .reachable()
                .then(|| batches.get(&(target.locale, target.part)).copied())
                .flatten(),
        })
        .collect();
    let recorded: HashSet<String> = auto_store::record_cases(&mut tx, id, &cases)
        .await?
        .into_iter()
        .collect();
    let reserved = match &promo {
        Some(promo) => {
            let named: Vec<i64> = found
                .iter()
                .zip(&targets)
                .filter(|(_, target)| target.title.is_some())
                .map(|(f, _)| f.client_id)
                .collect();
            let mut reserved: HashMap<i64, i64> = match named.is_empty() {
                true => HashMap::new(),
                false => auto_promo::held(&mut tx, id, &named, now).await?,
            };
            let mut asked: HashSet<i64> = reserved.keys().copied().collect();
            let mut wanted: HashMap<i64, Vec<ClientId>> = HashMap::new();
            for case in &cases {
                if let Some(batch) = case.batch.filter(|_| recorded.contains(case.key))
                    && asked.insert(case.client_id.0)
                {
                    wanted.entry(batch).or_default().push(case.client_id);
                }
            }
            for (batch, clients) in &wanted {
                let got = auto_promo::reserve(&mut tx, *batch, id, promo, clients).await?;
                reserved.extend(got.into_iter().map(|client| (client, *batch)));
            }
            Some(reserved)
        }
        None => None,
    };
    let mut chats: HashMap<i64, Vec<(ClientId, i64)>> = HashMap::new();
    let mut mails: HashMap<i64, Vec<(ClientId, String)>> = HashMap::new();
    let mut site_only: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut ends: HashMap<i64, HashMap<i64, DateTime<Utc>>> = HashMap::new();
    let mut seen_chat: HashSet<(i64, i64)> = HashSet::new();
    let mut seen_mail: HashSet<(i64, i64)> = HashSet::new();
    let mut notes: Vec<Note> = Vec::new();
    let mut fired: Vec<(i64, i32)> = Vec::new();
    let mut queued = 0usize;
    for (f, target) in found.iter().zip(&targets) {
        if !recorded.contains(&f.case_key) {
            continue;
        }
        if let Some(mark) = traffic_mark(&f.case_key) {
            fired.push(mark);
        }
        let carrier = reserved
            .as_ref()
            .map(|reserved| reserved.get(&f.client_id).copied());
        if carrier == Some(None) {
            continue;
        }
        let Some(batch) = batches.get(&(target.locale, target.part)).copied() else {
            continue;
        };
        if let Some(title) = &target.title {
            notes.push(Note {
                batch,
                client_id: ClientId(f.client_id),
                subscription_id: f.subscription_id,
                title: title.clone(),
                code_batch: carrier.flatten().filter(|carrier| *carrier != batch),
            });
        }
        if target.reachable() {
            queued += 1;
            if urgent {
                ends.entry(batch)
                    .or_default()
                    .entry(f.client_id)
                    .or_insert(f.due_at + span);
            }
        } else if on_site {
            site_only.entry(batch).or_default().push(f.client_id);
        }
        if let Some(chat) = target.chat
            && seen_chat.insert((batch, f.client_id))
        {
            chats
                .entry(batch)
                .or_default()
                .push((ClientId(f.client_id), chat));
        }
        if let Some(email) = &target.email
            && seen_mail.insert((batch, f.client_id))
        {
            mails
                .entry(batch)
                .or_default()
                .push((ClientId(f.client_id), email.clone()));
        }
    }
    if !fired.is_empty() {
        auto_store::mark_traffic(&mut tx, id, &fired).await?;
    }
    auto_tariff::note(&mut tx, &notes).await?;
    let mut slots: Vec<((Locale, i32), i64)> = batches.into_iter().collect();
    slots.sort_unstable_by_key(|((_, part), batch)| (*part, *batch));
    for (_, batch) in slots {
        let added =
            auto_store::queue_bot(&mut tx, batch, chats.get(&batch).map_or(&[], Vec::as_slice))
                .await?
                + auto_store::queue_mail(
                    &mut tx,
                    batch,
                    mails.get(&batch).map_or(&[], Vec::as_slice),
                )
                .await?;
        if let Some(ends) = ends.get(&batch) {
            auto_store::set_deadlines(&mut tx, batch, ends).await?;
        }
        if added > 0 {
            auto_store::open_batch(&mut tx, batch, now).await?;
        }
        if let Some(clients) = site_only.get(&batch) {
            site::place(&mut tx, batch, clients, now).await?;
        }
    }
    if pass == Pass::Earlier {
        let count = i64::try_from(queued).unwrap_or(i64::MAX);
        auto_catch_up::advance(&mut tx, id, count, !full, now).await?;
    }
    auto_store::set_checked(&mut tx, id, now, notice.as_deref()).await?;
    tx.commit().await?;
    if !recorded.is_empty() {
        tracing::info!(
            rule = id,
            cases = recorded.len(),
            queued,
            "авторассылка: новые случаи"
        );
    }
    Ok(Round {
        cases: recorded.len(),
        queued,
        more: full && !recorded.is_empty(),
    })
}
