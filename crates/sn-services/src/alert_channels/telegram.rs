use super::format::{escape_html, plain};
use super::sender::{Failure, Item, Sender};
use super::store::{self, ChannelRow, Place};
use super::{
    AlertChannels, ChannelInput, ChannelType, ChannelView, chosen_kinds, clean_name, invalid,
};
use crate::Actor;
use crate::auth::token_hash;
use crate::error::{ServiceError, ServiceResult};
use crate::multi_bots::valid_token;
use crate::services::Services;
use crate::settings::{read_secret, write_secret};
use crate::telegram::{Bot, TgError, UPDATES_LIMIT};
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use serde::Serialize;
use serde_json::Value;
use sn_domain::access::AdminPrincipal;
use sn_domain::alerts::{AlertKind, START_PREFIX, TOPIC_RIGHT, emoji_key};
use sn_domain::bot_content::{TEXT_MAX, clip_markup};
use sn_store::Db;

pub const LINK_MINUTES: i64 = 30;
pub const PER_MINUTE: i64 = 18;
pub const BATCH: i64 = 4;
const UPDATE_PAGES: usize = 10;
const TOPICS_RETRY_MINUTES: i64 = 30;
const TOPIC_PATIENCE_SECONDS: u64 = 300;
const TRIES: usize = 5;
const NO_TOPIC_RIGHT: &str = "темы не создаются: сделайте бота администратором группы с правом «Управление темами» и нажмите «Проверить». Пока всё приходит в общий чат";
const NO_GROUP: &str = "группа не найдена, проверьте ID и что бот в неё добавлен";
const NOT_ALLOWED: &str =
    "бот не может писать в группу, добавьте его и разрешите отправлять сообщения";
pub(super) const NO_TOKEN: &str =
    "токен бота не прочитан: проверьте, что SN_SECRET_KEY не менялся, или введите токен заново";

pub fn token_key(id: i64) -> String {
    format!("alert_channels.{id}.token")
}

fn topic_of(kind: AlertKind) -> &'static str {
    match kind {
        AlertKind::SupportReplies => AlertKind::Support.topic_ru(),
        _ => kind.topic_ru(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TelegramView {
    pub bot: String,
    pub chat_id: Option<i64>,
    pub title: Option<String>,
    pub forum: bool,
    pub by_topic: bool,
    pub topics_problem: Option<String>,
}

impl TelegramView {
    pub(super) fn of(row: &ChannelRow) -> Self {
        TelegramView {
            bot: row.bot_username.clone().unwrap_or_default(),
            chat_id: row.chat_id,
            title: row.chat_title.clone(),
            forum: row.forum,
            by_topic: row.by_topic,
            topics_problem: row.topics_problem.clone().filter(|_| row.by_topic),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupLink {
    pub link: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupSearch {
    pub found: bool,
    pub problem: Option<String>,
    pub channel: ChannelView,
}

pub struct CheckedBot {
    pub token: String,
    pub username: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: i64,
    pub title: Option<String>,
    pub forum: bool,
    pub manages_topics: bool,
}

#[derive(Default)]
pub struct Ready {
    pub bot: Option<CheckedBot>,
    pub group: Option<Group>,
    pub lost_group: bool,
}

fn client(services: &Services, token: &str) -> Result<Bot, String> {
    let api = match services.env().telegram_api.as_deref() {
        Some(api) => api.to_string(),
        None => services.payments().telegram_api().to_string(),
    };
    let proxy = services
        .egress()
        .proxy_for(sn_egress::Route::Telegram, None);
    Bot::quick(&api, token, proxy.as_deref())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(200).collect())
}

async fn check_bot(services: &Services, raw: &str) -> ServiceResult<CheckedBot> {
    let (id, token) = valid_token(raw).ok_or_else(|| {
        invalid("токен выглядит как 123456789:AAH… — скопируйте его из @BotFather целиком")
    })?;
    if services.primary_bot_id() == Some(id) {
        return Err(invalid(
            "это основной бот панели, его группа подключается в «Настройки → Уведомления в Telegram». Создайте в @BotFather отдельного бота",
        ));
    }
    let mut conn = services.store().conn().await?;
    if conn.multi_bots().get(id).await?.is_some() {
        return Err(invalid(
            "это дополнительный бот панели, он отвечает клиентам. Создайте в @BotFather отдельного бота",
        ));
    }
    services.stats_bot().refuse_token(&mut conn, id).await?;
    drop(conn);
    let bot = client(services, &token).map_err(ServiceError::Internal)?;
    let me = bot
        .me()
        .await
        .map_err(|err| invalid(format!("бот не подключён: {}", err.readable())))?;
    let username = text(&me, "username")
        .ok_or_else(|| invalid("бот не подключён: Telegram не сообщил его имя"))?;
    Ok(CheckedBot { token, username })
}

async fn inspect(bot: &Bot, bot_id: i64, chat_id: i64) -> Result<Group, String> {
    let mut id = chat_id;
    let mut asked = bot.chat(&Value::from(id)).await;
    if let Some(next) = asked.as_ref().err().and_then(TgError::migrate_to) {
        id = next;
        asked = bot.chat(&Value::from(id)).await;
    }
    let chat = asked.map_err(|err| {
        if err.chat_missing() {
            NO_GROUP.to_string()
        } else {
            err.readable()
        }
    })?;
    if !matches!(
        chat.get("type").and_then(Value::as_str),
        Some("group" | "supergroup")
    ) {
        return Err("это не группа: ID группы начинается с минуса".into());
    }
    let me = bot.member(id, bot_id).await.map_err(|err| err.readable())?;
    let allowed = |from: &Value, right: &str| from.get(right).and_then(Value::as_bool);
    let status = me.get("status").and_then(Value::as_str).unwrap_or_default();
    match status {
        "left" | "kicked" => return Err("бота нет в этой группе: добавьте его".into()),
        "restricted" if allowed(&me, "can_send_messages") != Some(true) => {
            return Err("боту запрещено писать в этой группе".into());
        }
        _ => {}
    }
    let common = chat
        .get("permissions")
        .and_then(|permissions| allowed(permissions, "can_manage_topics"));
    Ok(Group {
        id,
        title: text(&chat, "title"),
        forum: allowed(&chat, "is_forum") == Some(true),
        manages_topics: match status {
            "creator" => true,
            "administrator" => allowed(&me, "can_manage_topics") == Some(true),
            _ => common == Some(true),
        },
    })
}

fn started(update: &Value, hash: &str) -> Option<i64> {
    let message = update.get("message")?;
    let chat = message.get("chat")?;
    if !matches!(chat.get("type")?.as_str()?, "group" | "supergroup") {
        return None;
    }
    let mut words = message.get("text")?.as_str()?.split_whitespace();
    let command = words.next()?;
    if command != "/start" && !command.starts_with("/start@") {
        return None;
    }
    let code = words.next()?.strip_prefix(START_PREFIX)?;
    if hex::encode(token_hash(code)) != hash {
        return None;
    }
    chat.get("id")?.as_i64()
}

async fn look(bot: &Bot, hash: &str) -> Result<Option<i64>, TgError> {
    let mut offset = None;
    for _ in 0..UPDATE_PAGES {
        let updates = bot.updates(offset).await?;
        if let Some(chat) = updates.iter().rev().find_map(|u| started(u, hash)) {
            return Ok(Some(chat));
        }
        if updates.len() < UPDATES_LIMIT {
            break;
        }
        offset = updates
            .last()
            .and_then(|u| u.get("update_id"))
            .and_then(Value::as_i64)
            .map(|id| id + 1);
        if offset.is_none() {
            break;
        }
    }
    Ok(None)
}

fn topics_problem(group: &Group) -> Option<&'static str> {
    (group.forum && !group.manages_topics).then_some(NO_TOPIC_RIGHT)
}

impl AlertChannels {
    async fn token(&self, db: &mut impl Db, id: i64) -> ServiceResult<String> {
        read_secret(db, self.services.secrets(), &token_key(id))
            .await
            .ok()
            .flatten()
            .ok_or_else(|| invalid(NO_TOKEN))
    }

    pub(super) async fn telegram_problem(
        &self,
        db: &mut impl Db,
        row: &ChannelRow,
    ) -> Option<String> {
        if self.token(db, row.id).await.is_err() {
            return Some(NO_TOKEN.into());
        }
        row.chat_id
            .is_none()
            .then(|| "осталось подключить группу".to_string())
    }

    async fn telegram_row(&self, db: &mut impl Db, id: i64) -> ServiceResult<ChannelRow> {
        let row = self.row(db, id).await?;
        if ChannelType::parse(&row.kind) != Some(ChannelType::Telegram) {
            return Err(invalid("группа есть только у канала Telegram"));
        }
        Ok(row)
    }

    pub(super) async fn prepare(
        &self,
        kind: ChannelType,
        input: &ChannelInput,
        before: Option<&ChannelRow>,
    ) -> ServiceResult<Ready> {
        if kind != ChannelType::Telegram {
            return Ok(Ready::default());
        }
        clean_name(&input.name, kind)?;
        chosen_kinds(&input.kinds)?;
        self.ready(input, before).await
    }

    async fn ready(
        &self,
        input: &ChannelInput,
        before: Option<&ChannelRow>,
    ) -> ServiceResult<Ready> {
        let raw = input.token.as_deref().map(str::trim).unwrap_or_default();
        if raw.is_empty() && before.is_none() {
            return Err(invalid("вставьте токен бота из @BotFather"));
        }
        let bot = match raw.is_empty() {
            true => None,
            false => Some(check_bot(&self.services, raw).await?),
        };
        let current = before.and_then(|row| row.chat_id);
        let asked = input.chat_id.filter(|id| current != Some(*id));
        if asked.is_some_and(|id| id >= 0) {
            return Err(invalid("это не ID группы: он начинается с минуса"));
        }
        let Some(chat_id) = asked.or(current.filter(|_| bot.is_some())) else {
            return Ok(Ready {
                bot,
                ..Ready::default()
            });
        };
        let token = match (&bot, before) {
            (Some(bot), _) => bot.token.clone(),
            (None, Some(row)) => {
                let mut conn = self.services.store().conn().await?;
                self.token(&mut conn, row.id).await?
            }
            (None, None) => return Err(invalid("вставьте токен бота из @BotFather")),
        };
        let (bot_id, _) = valid_token(&token).ok_or_else(|| invalid(NO_TOKEN))?;
        let telegram = client(&self.services, &token).map_err(ServiceError::Internal)?;
        match inspect(&telegram, bot_id, chat_id).await {
            Ok(group) => Ok(Ready {
                bot,
                group: Some(group),
                lost_group: false,
            }),
            Err(reason) if asked.is_some() => {
                Err(invalid(format!("группа не подключена: {reason}")))
            }
            Err(_) => Ok(Ready {
                bot,
                group: None,
                lost_group: true,
            }),
        }
    }

    pub async fn group_link(&self, id: i64) -> ServiceResult<GroupLink> {
        self.ensure_enabled()?;
        let mut conn = self.services.store().conn().await?;
        let row = self.telegram_row(&mut conn, id).await?;
        let username = row
            .bot_username
            .ok_or_else(|| invalid("введите токен бота заново"))?;
        let mut raw = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut raw);
        let code = hex::encode(raw);
        let expires_at = self.services.now() + Duration::minutes(LINK_MINUTES);
        store::set_link(&mut conn, id, &hex::encode(token_hash(&code)), expires_at).await?;
        Ok(GroupLink {
            link: format!(
                "https://t.me/{username}?startgroup={START_PREFIX}{code}&admin={TOPIC_RIGHT}"
            ),
            expires_at,
        })
    }

    pub async fn find_group(&self, actor: &AdminPrincipal, id: i64) -> ServiceResult<GroupSearch> {
        self.ensure_enabled()?;
        let mut conn = self.services.store().conn().await?;
        let row = self.telegram_row(&mut conn, id).await?;
        let now = self.services.now();
        let hash = match (row.link_hash.clone(), row.link_until, row.chat_id) {
            (Some(hash), Some(until), _) if until > now => hash,
            (None, _, Some(_)) => {
                return Ok(GroupSearch {
                    found: true,
                    problem: None,
                    channel: self.view(&mut conn, row).await?,
                });
            }
            _ => {
                return Err(ServiceError::rejected(
                    "alert_channels.link_expired",
                    "Ссылка устарела: нажмите «Подключить группу» ещё раз",
                ));
            }
        };
        let token = self.token(&mut conn, id).await?;
        drop(conn);
        let (bot_id, _) = valid_token(&token).ok_or_else(|| invalid(NO_TOKEN))?;
        let bot = client(&self.services, &token).map_err(ServiceError::Internal)?;
        let found = match look(&bot, &hash).await {
            Ok(None) => return self.not_found(id, None).await,
            Ok(Some(chat)) => inspect(&bot, bot_id, chat).await,
            Err(err) if err.busy_elsewhere() => Err(
                "этого бота уже опрашивает другая программа, поэтому группу он не найдёт. Остановите её или впишите ID группы"
                    .into(),
            ),
            Err(err) => Err(err.readable()),
        };
        match found {
            Ok(group) => {
                let channel = self.bind(actor, id, &group).await?;
                let problem = self.greet(id).await?;
                Ok(GroupSearch {
                    found: true,
                    problem,
                    channel,
                })
            }
            Err(problem) => self.not_found(id, Some(problem)).await,
        }
    }

    async fn not_found(&self, id: i64, problem: Option<String>) -> ServiceResult<GroupSearch> {
        let mut conn = self.services.store().conn().await?;
        let row = self.row(&mut conn, id).await?;
        Ok(GroupSearch {
            found: false,
            problem: problem.map(|text| crate::webhooks::sentence(&text)),
            channel: self.view(&mut conn, row).await?,
        })
    }

    async fn bind(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        group: &Group,
    ) -> ServiceResult<ChannelView> {
        let mut tx = self.services.store().begin().await?;
        let before = self.row(&mut tx, id).await?;
        store::set_group(&mut tx, id, group, topics_problem(group), actor.admin_id).await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "alert_channels.group_linked",
                "alert_channel",
                Some(id),
                serde_json::json!({ "name": before.name, "group": group.title }),
            ))
            .await?;
        let row = self.row(&mut tx, id).await?;
        let view = self.view(&mut tx, row).await?;
        tx.commit().await?;
        Ok(view)
    }

    async fn greet(&self, id: i64) -> ServiceResult<Option<String>> {
        let mut conn = self.services.store().conn().await?;
        let row = self.row(&mut conn, id).await?;
        drop(conn);
        let hello = Item::test(&row.name, self.services.now());
        Ok(Sender::new(self.services.clone())
            .deliver_to(&row, std::slice::from_ref(&hello))
            .await
            .err()
            .map(|failure| crate::webhooks::sentence(&failure.text)))
    }

    pub(super) async fn settle_telegram(
        &self,
        db: &mut impl Db,
        actor: &AdminPrincipal,
        id: i64,
        ready: &Ready,
    ) -> ServiceResult<()> {
        if let Some(bot) = &ready.bot {
            write_secret(
                db,
                self.services.secrets(),
                &token_key(id),
                Some(&bot.token),
                Some(actor.admin_id),
            )
            .await?;
        }
        if let Some(group) = &ready.group {
            store::set_group(db, id, group, topics_problem(group), actor.admin_id).await?;
        } else if ready.lost_group {
            store::drop_group(db, id).await?;
        }
        Ok(())
    }

    pub(super) async fn refresh_group(&self, row: &ChannelRow) -> ServiceResult<Option<String>> {
        let Some(chat_id) = row.chat_id else {
            return Ok(Some("группа не подключена".into()));
        };
        let mut conn = self.services.store().conn().await?;
        let token = match self.token(&mut conn, row.id).await {
            Ok(token) => token,
            Err(_) => return Ok(Some(NO_TOKEN.into())),
        };
        drop(conn);
        let Some((bot_id, _)) = valid_token(&token) else {
            return Ok(Some(NO_TOKEN.into()));
        };
        let bot = client(&self.services, &token).map_err(ServiceError::Internal)?;
        let group = match inspect(&bot, bot_id, chat_id).await {
            Ok(group) => group,
            Err(reason) => return Ok(Some(reason)),
        };
        let mut conn = self.services.store().conn().await?;
        store::refresh_group(&mut conn, row.id, &group, topics_problem(&group)).await?;
        Ok(None)
    }
}

struct Poster<'a> {
    services: &'a Services,
    bot: Bot,
    bot_id: i64,
    channel: i64,
    chat: i64,
    place: Place,
}

fn broken(err: impl std::fmt::Display) -> Failure {
    Failure::retry(err.to_string())
}

fn refused(err: &TgError) -> Failure {
    if let Some(seconds) = err.retry_after() {
        return Failure::wait("Telegram просит подождать", seconds);
    }
    if err.topic_closed() {
        return Failure::retry(
            "общая тема группы закрыта: откройте её или дайте боту право «Управление темами»",
        );
    }
    match err {
        TgError::Api { code: 403, .. } => Failure::retry(NOT_ALLOWED),
        TgError::Api { code: 400, .. } if err.no_rights() => Failure::retry(NOT_ALLOWED),
        TgError::Api { code: 400, .. } if err.chat_missing() => Failure::retry(NO_GROUP),
        TgError::Api { code: 400, .. } => Failure::stop(err.readable()),
        _ => Failure::retry(err.readable()),
    }
}

impl<'a> Poster<'a> {
    async fn open(services: &'a Services, channel: i64, token: &str) -> Result<Self, Failure> {
        let (bot_id, _) = valid_token(token).ok_or_else(|| Failure::stop(NO_TOKEN))?;
        let bot = client(services, token).map_err(Failure::retry)?;
        let mut conn = services.store().conn().await.map_err(broken)?;
        let place = store::place(&mut conn, channel)
            .await
            .map_err(broken)?
            .ok_or_else(|| Failure::stop("канал удалён"))?;
        let chat = place
            .chat_id
            .ok_or_else(|| Failure::retry("группа не подключена"))?;
        Ok(Poster {
            services,
            bot,
            bot_id,
            channel,
            chat,
            place,
        })
    }

    async fn icon(&self, kind: AlertKind) -> Option<String> {
        let set = self.bot.topic_icons().await.ok()?;
        kind.icons().iter().find_map(|wanted| {
            set.iter()
                .find(|(emoji, _)| emoji_key(emoji) == emoji_key(wanted))
                .map(|(_, id)| id.clone())
        })
    }

    async fn thread(&mut self, kind: AlertKind) -> Result<Option<i64>, Failure> {
        if !self.place.forum || !self.place.by_topic {
            return Ok(None);
        }
        let name = topic_of(kind);
        if let Some(thread) = self.place.topics.get(name) {
            return Ok(Some(*thread));
        }
        let now = self.services.now();
        if self.place.topics_retry_at.is_some_and(|at| at > now) {
            return Ok(None);
        }
        let shown = match kind {
            AlertKind::SupportReplies => AlertKind::Support,
            other => other,
        };
        let icon = self.icon(shown).await;
        let made = self
            .bot
            .create_topic_with_icon(self.chat, name, icon.as_deref())
            .await;
        let mut conn = self.services.store().conn().await.map_err(broken)?;
        let err = match made {
            Ok(thread) => {
                store::keep_topic(&mut conn, self.channel, name, thread)
                    .await
                    .map_err(broken)?;
                self.place.topics.insert(name.to_string(), thread);
                return Ok(Some(thread));
            }
            Err(err) => err,
        };
        if err.not_forum() {
            self.place.forum = false;
            store::not_forum(&mut conn, self.channel)
                .await
                .map_err(broken)?;
            return Ok(None);
        }
        if let Some(seconds) = err.retry_after() {
            if seconds <= TOPIC_PATIENCE_SECONDS {
                return Err(refused(&err));
            }
            let until =
                now + Duration::seconds(i64::try_from(seconds).unwrap_or(i64::from(i32::MAX)));
            store::topics_wait(&mut conn, self.channel, until)
                .await
                .map_err(broken)?;
            self.place.topics_retry_at = Some(until);
            return Ok(None);
        }
        if err.chat_missing()
            || matches!(err, TgError::Transport(_))
            || matches!(err, TgError::Api { code, .. } if code >= 500 || (401..=404).contains(&code))
        {
            return Err(refused(&err));
        }
        tracing::warn!(error = ?err, "тема для группы менеджеров не создана, пишем в общий чат");
        let problem = if err.no_rights() {
            NO_TOPIC_RIGHT.to_string()
        } else {
            format!(
                "темы не создаются, {}. Пока всё приходит в общий чат",
                err.readable()
            )
        };
        let until = now + Duration::minutes(TOPICS_RETRY_MINUTES);
        store::topics_refused(&mut conn, self.channel, &problem, until)
            .await
            .map_err(broken)?;
        self.place.topics_retry_at = Some(until);
        Ok(None)
    }

    async fn forget(&mut self, thread: i64) -> Result<(), Failure> {
        let names: Vec<String> = self
            .place
            .topics
            .iter()
            .filter(|(_, id)| **id == thread)
            .map(|(name, _)| name.clone())
            .collect();
        let mut conn = self.services.store().conn().await.map_err(broken)?;
        for name in names {
            self.place.topics.remove(&name);
            store::forget_topic(&mut conn, self.channel, &name)
                .await
                .map_err(broken)?;
        }
        Ok(())
    }

    async fn moved(&mut self, chat: i64) -> Result<(), Failure> {
        let mut conn = self.services.store().conn().await.map_err(broken)?;
        store::move_group(&mut conn, self.channel, self.chat, chat)
            .await
            .map_err(broken)?;
        drop(conn);
        self.chat = chat;
        self.place.topics.clear();
        self.place.topics_retry_at = None;
        if let Ok(group) = inspect(&self.bot, self.bot_id, chat).await {
            self.place.forum = group.forum;
            let mut conn = self.services.store().conn().await.map_err(broken)?;
            store::refresh_group(&mut conn, self.channel, &group, topics_problem(&group))
                .await
                .map_err(broken)?;
        }
        Ok(())
    }

    async fn reopen(&self, thread: i64) -> bool {
        match self.bot.reopen_topic(self.chat, thread).await {
            Ok(()) => true,
            Err(err) => err.topic_not_modified(),
        }
    }
}

pub(super) async fn post(
    services: &Services,
    channel: i64,
    token: &str,
    item: &Item,
) -> Result<(), Failure> {
    let mut poster = Poster::open(services, channel, token).await?;
    let mut button = item.link.as_deref().map(|url| ("Открыть", url));
    let mut html = clip_markup(&item.html, TEXT_MAX).into_owned();
    let mut simple = false;
    let mut thread = match item.kind {
        Some(kind) => poster.thread(kind).await?,
        None => None,
    };
    for _ in 0..TRIES {
        let err = match poster
            .bot
            .send_with_button(poster.chat, thread, &html, button)
            .await
        {
            Ok(()) => return Ok(()),
            Err(err) => err,
        };
        if let Some(next) = err.migrate_to() {
            poster.moved(next).await?;
            thread = match item.kind {
                Some(kind) => poster.thread(kind).await?,
                None => None,
            };
            continue;
        }
        if let Some(open) = thread {
            if err.thread_missing() {
                poster.forget(open).await?;
                thread = match item.kind {
                    Some(kind) => poster.thread(kind).await?,
                    None => None,
                };
                continue;
            }
            if err.topic_closed() {
                if !poster.reopen(open).await {
                    thread = None;
                }
                continue;
            }
        }
        if err.bad_button() && button.is_some() {
            button = None;
            continue;
        }
        if err.bad_markup() && !simple {
            simple = true;
            html = clip_markup(&escape_html(&plain(&item.html)), TEXT_MAX).into_owned();
            continue;
        }
        return Err(refused(&err));
    }
    Err(Failure::retry("Telegram не принял сообщение"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(kind: &str, text: &str) -> Value {
        json!({ "update_id": 5, "message": { "chat": { "id": -100_200, "type": kind }, "text": text } })
    }

    #[test]
    fn группу_находит_только_свой_код() {
        let hash = hex::encode(token_hash("a1b2"));
        let own = format!("/start@managers_bot {START_PREFIX}a1b2");
        assert_eq!(started(&message("supergroup", &own), &hash), Some(-100_200));
        assert_eq!(
            started(
                &message("group", &format!("/start {START_PREFIX}a1b2")),
                &hash
            ),
            Some(-100_200)
        );
        for other in [
            message("private", &own),
            message("supergroup", &format!("/start {START_PREFIX}ffff")),
            message("supergroup", "/start a1b2"),
            message("supergroup", "/started alerts_a1b2"),
            message("supergroup", "привет"),
            json!({ "update_id": 6, "my_chat_member": {} }),
        ] {
            assert_eq!(started(&other, &hash), None, "{other}");
        }
    }

    #[test]
    fn ответы_поддержки_идут_в_тему_обращений() {
        assert_eq!(topic_of(AlertKind::SupportReplies), "Поддержка");
        assert_eq!(topic_of(AlertKind::Support), "Поддержка");
        assert_eq!(topic_of(AlertKind::Prizes), "Призы");
        assert_eq!(topic_of(AlertKind::Withdrawals), "Выводы");
    }

    #[test]
    fn отказы_telegram_повторяются_только_когда_это_поможет() {
        let api = |code: u16, description: &str, retry_after: Option<u64>| TgError::Api {
            code,
            description: description.into(),
            retry_after,
            migrate_to: None,
        };
        let wait = refused(&api(429, "Too Many Requests", Some(40)));
        assert!(wait.retry);
        assert_eq!(wait.after, Some(Duration::seconds(41)));
        assert!(refused(&TgError::Transport("нет сети".into())).retry);
        assert!(refused(&api(403, "Forbidden: bot was kicked", None)).retry);
        assert!(refused(&api(400, "Bad Request: chat not found", None)).retry);
        assert!(
            refused(&api(
                400,
                "Bad Request: not enough rights to send text messages to the chat",
                None
            ))
            .retry
        );
        assert!(!refused(&api(400, "Bad Request: message is too long", None)).retry);
        assert!(refused(&api(502, "Bad Gateway", None)).retry);
    }
}
