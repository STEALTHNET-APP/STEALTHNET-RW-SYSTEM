use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use crate::telegram::{Bot, TgError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sn_domain::channel::{
    BONUS_LIMIT, ChannelMode, ChannelSettings, ChatProblem, ChatRef, REMIND_DAYS, clean_link,
    clean_title, username_valid,
};
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::money::{Currency, Money};
use sn_domain::settings::keys;
use sn_store::{Db, KnownMember};

pub const REQUIRED: &str = "channel.required";
pub const INVALID: &str = "channel.invalid";
pub const NOT_ADMIN: &str = "channel.not_admin";
pub const UNREACHABLE: &str = "channel.unreachable";
pub const NO_BOT: &str = "channel.no_bot";
pub const SETTINGS_ACTION: &str = "settings.bot_channel";
pub const PROBLEM_KEY: &str = "channel.problem";
pub const MEMBER_HOURS: i64 = 6;
pub const OUTSIDE_SECONDS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Membership {
    Member,
    Outside,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    Cached,
    Fresh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Gate {
    pub name: String,
    pub url: String,
    #[serde(skip)]
    pub chat_id: i64,
}

impl Gate {
    pub fn of(settings: &ChannelSettings) -> Option<Gate> {
        if !settings.enabled() {
            return None;
        }
        Some(Gate {
            name: settings.name(),
            url: settings.url()?,
            chat_id: settings.chat_id?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub chat_id: i64,
    pub reason: String,
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelView {
    pub mode: ChannelMode,
    pub chat: Option<String>,
    pub title: Option<String>,
    pub link: Option<String>,
    pub url: Option<String>,
    pub remind_days: u32,
    pub problem: Option<Problem>,
    pub member_hours: i64,
    pub remind_min: u32,
    pub remind_max: u32,
    pub bonus: Option<Money>,
    pub currency: Currency,
    pub bonus_given: crate::channel_bonus::BonusGiven,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ChannelUpdate {
    #[serde(default)]
    pub mode: ChannelMode,
    #[serde(default)]
    pub chat: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub remind_days: Option<u32>,
    #[serde(default)]
    pub bonus_minor: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    id: i64,
    title: Option<String>,
    username: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    code: &'static str,
    reason: String,
}

impl Refusal {
    fn new(code: &'static str, reason: impl Into<String>) -> Self {
        Refusal {
            code,
            reason: reason.into(),
        }
    }

    fn error(self) -> ServiceError {
        let mut chars = self.reason.chars();
        let mut message: String = match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        };
        if self.code == NOT_ADMIN {
            message.push_str(" и сохраните ещё раз");
        }
        ServiceError::rejected(self.code, message)
    }
}

pub fn member_status(member: &Value) -> Option<bool> {
    let status = member.get("status")?.as_str()?;
    Some(match status {
        "creator" | "administrator" | "member" => true,
        "restricted" => member
            .get("is_member")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "left" | "kicked" => false,
        _ => return None,
    })
}

fn described(err: &TgError, needles: &[&str]) -> bool {
    match err {
        TgError::Api { description, .. } => {
            let text = description.to_ascii_lowercase();
            needles.iter().any(|needle| text.contains(needle))
        }
        TgError::Transport(_) => false,
    }
}

fn user_missing(err: &TgError) -> bool {
    matches!(err, TgError::Api { code: 400, .. })
        && described(
            err,
            &[
                "user not found",
                "participant_id_invalid",
                "user_id_invalid",
            ],
        )
}

fn not_admin(err: &TgError) -> bool {
    described(
        err,
        &[
            "member list is inaccessible",
            "chat_admin_required",
            "not enough rights",
            "administrator rights",
        ],
    )
}

const NOT_ADMIN_REASON: &str = "бот не администратор канала: добавьте его в администраторы";

pub fn reason(err: &TgError) -> String {
    if not_admin(err) {
        return NOT_ADMIN_REASON.into();
    }
    if described(err, &["chat not found"]) {
        return "канал не найден: проверьте канал и что бот в нём администратор".into();
    }
    match err {
        TgError::Api { code: 403, .. } => "бот исключён из канала".into(),
        other => other.readable(),
    }
}

pub(crate) fn fresh_member(known: &KnownMember) -> bool {
    known.member && known.age_seconds < MEMBER_HOURS * 3_600
}

fn fresh_outside(known: &KnownMember) -> bool {
    !known.member && known.age_seconds < OUTSIDE_SECONDS
}

fn invalid(message: impl Into<String>) -> ServiceError {
    ServiceError::rejected(INVALID, message)
}

fn snapshot(settings: &ChannelSettings) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("channel_mode".into(), json!(settings.mode.as_str()));
    map.insert("channel".into(), json!(settings.chat_label()));
    map.insert("invite_link".into(), json!(settings.link));
    map.insert("remind_days".into(), json!(settings.remind_days));
    map.insert("bonus".into(), json!(settings.bonus));
    map
}

fn named(found: &Found) -> String {
    found
        .title
        .clone()
        .or_else(|| found.username.as_ref().map(|u| format!("@{u}")))
        .unwrap_or_else(|| found.id.to_string())
}

pub struct ChannelOps<'a> {
    services: &'a Services,
}

impl<'a> ChannelOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        ChannelOps { services }
    }

    pub fn settings(&self) -> ChannelSettings {
        self.services.settings().bot_channel.clone()
    }

    pub fn public(&self) -> Option<Gate> {
        let settings = self.settings();
        if settings.required() {
            Gate::of(&settings)
        } else {
            None
        }
    }

    pub async fn gate(
        &self,
        client: ClientId,
        telegram_id: i64,
        freshness: Freshness,
    ) -> ServiceResult<Option<Gate>> {
        let settings = self.settings();
        if !settings.required() {
            return Ok(None);
        }
        let Some(gate) = Gate::of(&settings) else {
            return Ok(None);
        };
        let mut conn = self.services.store().conn().await?;
        let known = conn.channel().known(telegram_id, gate.chat_id).await?;
        if known.as_ref().is_some_and(fresh_member) {
            return Ok(None);
        }
        if conn.channel().customer(client).await? {
            return Ok(None);
        }
        drop(conn);
        if freshness == Freshness::Cached && known.as_ref().is_some_and(fresh_outside) {
            return Ok(Some(gate));
        }
        Ok(match self.membership(gate.chat_id, telegram_id).await? {
            Membership::Outside => Some(gate),
            Membership::Member | Membership::Unknown => None,
        })
    }

    pub async fn reminder(&self, telegram_id: i64) -> ServiceResult<Option<Gate>> {
        let settings = self.settings();
        let Some(gate) = Gate::of(&settings) else {
            return Ok(None);
        };
        let days =
            i32::try_from(settings.remind_days.clamp(REMIND_DAYS.0, REMIND_DAYS.1)).unwrap_or(7);
        let mut conn = self.services.store().conn().await?;
        let known = conn.channel().known(telegram_id, gate.chat_id).await?;
        if known.as_ref().is_some_and(fresh_member) {
            return Ok(None);
        }
        if !conn.channel().reminder_due(telegram_id, days).await? {
            return Ok(None);
        }
        drop(conn);
        let outside = match known {
            Some(known) if fresh_outside(&known) => true,
            _ => self.membership(gate.chat_id, telegram_id).await? == Membership::Outside,
        };
        if !outside {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .channel()
            .claim_reminder(telegram_id, days)
            .await?
            .then_some(gate))
    }

    pub async fn membership(&self, chat_id: i64, telegram_id: i64) -> ServiceResult<Membership> {
        let Some(bot) = self.telegram() else {
            return Ok(Membership::Unknown);
        };
        match bot.member(chat_id, telegram_id).await {
            Ok(value) => match member_status(&value) {
                Some(member) => {
                    let mut conn = self.services.store().conn().await?;
                    conn.channel()
                        .remember(telegram_id, chat_id, member)
                        .await?;
                    conn.bot_state().remove(PROBLEM_KEY).await?;
                    Ok(if member {
                        Membership::Member
                    } else {
                        Membership::Outside
                    })
                }
                None => {
                    self.note_problem(chat_id, "Telegram ответил непонятным статусом участника")
                        .await?;
                    Ok(Membership::Unknown)
                }
            },
            Err(err) if user_missing(&err) => {
                let mut conn = self.services.store().conn().await?;
                conn.channel().remember(telegram_id, chat_id, false).await?;
                Ok(Membership::Outside)
            }
            Err(err) => {
                tracing::warn!(error = ?err, "подписка на канал не проверена, клиент пропущен");
                self.note_problem(chat_id, &reason(&err)).await?;
                Ok(Membership::Unknown)
            }
        }
    }

    pub async fn problem(&self) -> ServiceResult<Option<Problem>> {
        let settings = self.settings();
        let Some(chat_id) = settings.chat_id else {
            return Ok(None);
        };
        if settings.mode == ChannelMode::Off {
            return Ok(None);
        }
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .bot_state()
            .get(PROBLEM_KEY)
            .await?
            .and_then(|value| serde_json::from_value::<Problem>(value).ok())
            .filter(|problem| problem.chat_id == chat_id))
    }

    pub async fn view(&self) -> ServiceResult<ChannelView> {
        let settings = self.settings();
        Ok(ChannelView {
            mode: settings.mode,
            chat: settings.chat_label(),
            title: settings.title.clone(),
            link: settings.link.clone(),
            url: settings.url(),
            remind_days: settings.remind_days,
            problem: self.problem().await?,
            member_hours: MEMBER_HOURS,
            remind_min: REMIND_DAYS.0,
            remind_max: REMIND_DAYS.1,
            bonus: settings.bonus,
            currency: self.services.settings().currency,
            bonus_given: self.services.channel_bonus().given().await?,
        })
    }

    pub async fn prepare(&self, update: &ChannelUpdate) -> ServiceResult<Option<ChannelSettings>> {
        let current = self.settings();
        let remind_days = update.remind_days.unwrap_or(current.remind_days);
        if !(REMIND_DAYS.0..=REMIND_DAYS.1).contains(&remind_days) {
            return Err(invalid(format!(
                "Напоминание: число дней от {} до {}",
                REMIND_DAYS.0, REMIND_DAYS.1
            )));
        }
        let link = clean_link(update.link.as_deref())
            .map_err(|reason| invalid(format!("Ссылка для кнопки: {reason}")))?;
        let bonus = self.bonus(update.bonus_minor)?;
        let mut next = ChannelSettings {
            mode: update.mode,
            link,
            remind_days,
            bonus,
            ..current.clone()
        };
        let raw = update.chat.as_deref().map(str::trim).unwrap_or_default();
        if raw.is_empty() {
            if update.mode != ChannelMode::Off {
                return Err(invalid(format!("Канал: {}", ChatProblem::Empty.message())));
            }
            next.chat_id = None;
            next.title = None;
            next.username = None;
        } else {
            let chat = ChatRef::parse(raw)
                .map_err(|problem| invalid(format!("Канал: {}", problem.message())))?;
            let same = current.chat_id.is_some() && chat.same(&current);
            let switched_on = update.mode != ChannelMode::Off && current.mode == ChannelMode::Off;
            if !same || switched_on {
                let found = self.inspect(&chat).await.map_err(Refusal::error)?;
                next.chat_id = Some(found.id);
                next.title = found.title;
                next.username = found.username;
            }
        }
        if next.mode != ChannelMode::Off && next.url().is_none() {
            return Err(invalid(
                "Ссылка для кнопки: у канала нет открытого имени, вставьте пригласительную ссылку https://t.me/+…",
            ));
        }
        Ok((next != current).then_some(next))
    }

    fn bonus(&self, minor: Option<i64>) -> ServiceResult<Option<Money>> {
        let currency = self.services.settings().currency;
        match minor {
            None | Some(0) => Ok(None),
            Some(minor) if (1..=BONUS_LIMIT).contains(&minor) => {
                Ok(Some(Money::new(minor, currency)))
            }
            Some(_) => Err(invalid(format!(
                "Бонус за подписку: от 0 до {}, пустое поле — без бонуса",
                format::money(Money::new(BONUS_LIMIT, currency))
            ))),
        }
    }

    pub async fn save(
        &self,
        tx: &mut impl Db,
        next: &ChannelSettings,
        admin: AdminId,
    ) -> ServiceResult<()> {
        let current = self.settings();
        let value =
            serde_json::to_value(next).map_err(|e| ServiceError::Internal(e.to_string()))?;
        tx.settings()
            .set(keys::BOT_CHANNEL, &value, Some(admin))
            .await?;
        let before = snapshot(&current);
        let mut details = Map::new();
        for (key, now) in snapshot(next) {
            let was = before.get(&key).cloned().unwrap_or(Value::Null);
            if now != was {
                details.insert(format!("{key}_before"), was);
                details.insert(key, now);
            }
        }
        if details.is_empty() {
            details.insert("channel".into(), json!(next.chat_label()));
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                SETTINGS_ACTION,
                "settings",
                None,
                Value::Object(details),
            ))
            .await?;
        Ok(())
    }

    pub async fn forget_problem(&self) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        conn.bot_state().remove(PROBLEM_KEY).await?;
        Ok(())
    }

    pub async fn recheck(&self, admin: AdminId) -> ServiceResult<bool> {
        let settings = self.settings();
        let Some(chat_id) = settings.chat_id else {
            return Ok(false);
        };
        match self.inspect(&ChatRef::Id(chat_id)).await {
            Ok(found) => {
                self.forget_problem().await?;
                if found.title == settings.title && found.username == settings.username {
                    return Ok(false);
                }
                let next = ChannelSettings {
                    title: found.title,
                    username: found.username,
                    ..settings
                };
                let value = serde_json::to_value(&next)
                    .map_err(|e| ServiceError::Internal(e.to_string()))?;
                let mut conn = self.services.store().conn().await?;
                conn.settings()
                    .set(keys::BOT_CHANNEL, &value, Some(admin))
                    .await?;
                Ok(true)
            }
            Err(refusal) if refusal.code == NO_BOT => Err(refusal.error()),
            Err(refusal) => {
                self.note_problem(chat_id, &refusal.reason).await?;
                Ok(false)
            }
        }
    }

    async fn inspect(&self, chat: &ChatRef) -> Result<Found, Refusal> {
        let no_bot = || Refusal::new(NO_BOT, "сначала подключите бота: канал проверяет он");
        let bot = self.telegram().ok_or_else(no_bot)?;
        let bot_id = self.services.primary_bot_id().ok_or_else(no_bot)?;
        let failed = |err: TgError| {
            tracing::debug!(error = ?err, "канал не проверен");
            if not_admin(&err) {
                Refusal::new(NOT_ADMIN, NOT_ADMIN_REASON)
            } else {
                Refusal::new(UNREACHABLE, reason(&err))
            }
        };
        let info = bot.chat(&chat.api_value()).await.map_err(failed)?;
        let kind = info.get("type").and_then(Value::as_str).unwrap_or_default();
        if !matches!(kind, "channel" | "supergroup") {
            return Err(Refusal::new(
                INVALID,
                "это не канал: укажите канал, а не бота, человека или обычную группу",
            ));
        }
        let id = info
            .get("id")
            .and_then(Value::as_i64)
            .ok_or_else(|| Refusal::new(UNREACHABLE, "Telegram не сообщил номер канала"))?;
        let found = Found {
            id,
            title: clean_title(info.get("title").and_then(Value::as_str)),
            username: info
                .get("username")
                .and_then(Value::as_str)
                .filter(|name| username_valid(name))
                .map(str::to_string),
        };
        let me = bot.member(id, bot_id).await.map_err(failed)?;
        let status = me.get("status").and_then(Value::as_str).unwrap_or_default();
        if !matches!(status, "administrator" | "creator") {
            return Err(Refusal::new(
                NOT_ADMIN,
                format!(
                    "бот не администратор канала «{}»: добавьте его в администраторы",
                    named(&found)
                ),
            ));
        }
        Ok(found)
    }

    fn telegram(&self) -> Option<Bot> {
        let token = self.services.primary_bot_token()?;
        let proxy = self
            .services
            .egress()
            .proxy_for(sn_egress::Route::Telegram, None);
        match Bot::quick(
            self.services.payments().telegram_api(),
            &token,
            proxy.as_deref(),
        ) {
            Ok(bot) => Some(bot),
            Err(err) => {
                tracing::warn!(error = %err, "клиент Telegram для проверки канала не создан");
                None
            }
        }
    }

    async fn note_problem(&self, chat_id: i64, reason: &str) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        let current = conn
            .bot_state()
            .get(PROBLEM_KEY)
            .await?
            .and_then(|value| serde_json::from_value::<Problem>(value).ok());
        if current
            .as_ref()
            .is_some_and(|p| p.chat_id == chat_id && p.reason == reason)
        {
            return Ok(());
        }
        let since = current
            .filter(|p| p.chat_id == chat_id)
            .map_or_else(|| self.services.now(), |p| p.since);
        let problem = Problem {
            chat_id,
            reason: reason.to_string(),
            since,
        };
        let value =
            serde_json::to_value(&problem).map_err(|e| ServiceError::Internal(e.to_string()))?;
        conn.bot_state().set(PROBLEM_KEY, &value).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(code: u16, description: &str) -> TgError {
        TgError::Api {
            code,
            description: description.into(),
            retry_after: None,
            migrate_to: None,
        }
    }

    #[test]
    fn статусы_участника_разбираются_по_правилам_telegram() {
        for status in ["creator", "administrator", "member"] {
            assert_eq!(member_status(&json!({ "status": status })), Some(true));
        }
        assert_eq!(
            member_status(&json!({ "status": "restricted", "is_member": true })),
            Some(true)
        );
        assert_eq!(
            member_status(&json!({ "status": "restricted", "is_member": false })),
            Some(false)
        );
        assert_eq!(
            member_status(&json!({ "status": "restricted" })),
            Some(false)
        );
        assert_eq!(member_status(&json!({ "status": "left" })), Some(false));
        assert_eq!(member_status(&json!({ "status": "kicked" })), Some(false));
        assert_eq!(member_status(&json!({ "status": "ghost" })), None);
        assert_eq!(member_status(&json!({})), None);
    }

    #[test]
    fn ошибки_telegram_объясняются_оператору() {
        assert_eq!(
            reason(&api(400, "Bad Request: member list is inaccessible")),
            NOT_ADMIN_REASON
        );
        assert_eq!(
            reason(&api(400, "Bad Request: CHAT_ADMIN_REQUIRED")),
            NOT_ADMIN_REASON
        );
        assert!(reason(&api(400, "Bad Request: chat not found")).starts_with("канал не найден"));
        assert_eq!(
            reason(&api(403, "Forbidden: bot was kicked from the channel chat")),
            "бот исключён из канала"
        );
        assert_eq!(
            reason(&TgError::Transport("timeout".into())),
            "нет связи с Telegram"
        );
        assert!(user_missing(&api(400, "Bad Request: user not found")));
        assert!(user_missing(&api(
            400,
            "Bad Request: PARTICIPANT_ID_INVALID"
        )));
        assert!(!user_missing(&api(400, "Bad Request: chat not found")));
        assert!(!user_missing(&api(403, "Forbidden: user not found")));
    }

    #[test]
    fn ответ_об_отказе_начинается_с_заглавной() {
        let ServiceError::Rejected { code, message } =
            Refusal::new(NOT_ADMIN, NOT_ADMIN_REASON).error()
        else {
            panic!("ожидался отказ");
        };
        assert_eq!(code, NOT_ADMIN);
        assert_eq!(
            message,
            "Бот не администратор канала: добавьте его в администраторы и сохраните ещё раз"
        );
        let ServiceError::Rejected { message, .. } =
            Refusal::new(UNREACHABLE, "нет связи с Telegram").error()
        else {
            panic!("ожидался отказ");
        };
        assert_eq!(message, "Нет связи с Telegram");
    }

    #[test]
    fn кэш_помнит_подписку_часами_а_отказ_минуту() {
        let member = |age_seconds| KnownMember {
            member: true,
            age_seconds,
        };
        let outside = |age_seconds| KnownMember {
            member: false,
            age_seconds,
        };
        assert!(fresh_member(&member(MEMBER_HOURS * 3_600 - 1)));
        assert!(!fresh_member(&member(MEMBER_HOURS * 3_600)));
        assert!(!fresh_member(&outside(1)));
        assert!(fresh_outside(&outside(OUTSIDE_SECONDS - 1)));
        assert!(!fresh_outside(&outside(OUTSIDE_SECONDS)));
        assert!(!fresh_outside(&member(1)));
    }
}
