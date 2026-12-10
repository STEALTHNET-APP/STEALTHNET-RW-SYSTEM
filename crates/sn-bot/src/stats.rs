use crate::handler::{BotCtx, parse_command};
use crate::telegram::{BotUser, Button, FileUpload, Keyboard, TelegramApi, TelegramError, Update};
use crate::text::escape;
use crate::{
    BotConfig, BotError, LEASE_CHECK, UNREACHABLE_AFTER, diagnose, later, offset_for, webhook,
};
use sn_domain::module::ModuleId;
use sn_modules::ModuleError;
use sn_modules::catalog::enabled_in_base;
use sn_modules::catalog::stats_bot::request::{self, Quick};
use sn_modules::catalog::stats_bot::store::Visitor;
use sn_modules::catalog::stats_bot::{
    self, Guide, Hello, NAME_MAX, OFFSET_KEY, Reply, Report, STATUS_KEY,
};
use sn_modules::xlsx;
use sn_services::bot_webhook::bot_id;
use sn_services::{BotProblem, BotState, Services};
use sn_store::{Db, StoreError};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const BUTTON_PREFIX: &str = "st:";

const WORKERS: usize = 4;
const FLAG_CHECK: Duration = Duration::from_secs(1);
const TOKEN_CHECK: Duration = Duration::from_secs(5);
const STATUS_EVERY: Duration = Duration::from_secs(60);
const BLINK: Duration = Duration::from_secs(2);
const MINUTE: Duration = Duration::from_secs(60);
const UPDATES_PER_MINUTE: u32 = 20;
const REMEMBERED: usize = 10_000;
const SHOWN_SOURCES: usize = 12;

#[derive(Debug, Default)]
struct Limiter {
    seen: HashMap<i64, (Instant, u32)>,
}

impl Limiter {
    fn allow(&mut self, user: i64, now: Instant) -> bool {
        if self.seen.len() >= REMEMBERED && !self.seen.contains_key(&user) {
            self.seen
                .retain(|_, (since, _)| now.saturating_duration_since(*since) < MINUTE);
            if self.seen.len() >= REMEMBERED {
                return false;
            }
        }
        let (since, count) = self.seen.entry(user).or_insert((now, 0));
        if now.saturating_duration_since(*since) >= MINUTE {
            *since = now;
            *count = 0;
        }
        *count = count.saturating_add(1);
        *count <= UPDATES_PER_MINUTE
    }
}

fn visitor(user: &BotUser) -> Visitor {
    let full = [Some(user.first_name.as_str()), user.last_name.as_deref()]
        .into_iter()
        .flatten()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    Visitor {
        telegram_id: user.id,
        name: full.chars().take(NAME_MAX).collect(),
        username: user.username.clone(),
    }
}

fn codes(sources: &[String]) -> String {
    let mut out = sources
        .iter()
        .take(SHOWN_SOURCES)
        .map(|source| format!("<code>{}</code>", escape(source)))
        .collect::<Vec<_>>()
        .join(", ");
    if sources.len() > SHOWN_SOURCES {
        out.push_str(&format!(" и ещё {}", sources.len() - SHOWN_SOURCES));
    }
    out
}

fn guide_text(guide: &Guide) -> String {
    let own = if guide.sources.len() == 1 {
        "Ваш источник"
    } else {
        "Ваши источники"
    };
    format!(
        "{own}: {}\n\n\
         Напишите начало, конец и источник через черту. Пример, нажмите, чтобы скопировать:\n\
         <code>{}</code>\n\n\
         Время {}. Обе границы входят в отчёт. Или выберите готовый период:",
        codes(&guide.sources),
        escape(&guide.example),
        guide.zone
    )
}

fn guide_keyboard() -> Keyboard {
    Keyboard::new().grid(
        Quick::ALL
            .into_iter()
            .map(|quick| {
                Button::callback(quick.title(), format!("{BUTTON_PREFIX}{}", quick.code()))
            })
            .collect(),
        2,
    )
}

fn caption(report: &Report) -> String {
    format!("{}\n{}", report.period, codes(&report.sources))
}

async fn deliver(api: &TelegramApi, chat: i64, reply: Reply) -> Result<bool, TelegramError> {
    match reply {
        Reply::Silent => return Ok(false),
        Reply::TooOften => {
            api.send_message(chat, "Слишком часто. Повторите через минуту.", None)
                .await?;
        }
        Reply::Preparing => {
            api.send_message(
                chat,
                "Статистика ещё считается. Повторите через пару минут.",
                None,
            )
            .await?;
        }
        Reply::File(report) => {
            api.send_document(
                chat,
                FileUpload {
                    bytes: &report.bytes,
                    name: &report.name,
                    mime: xlsx::CONTENT_TYPE,
                    photo: false,
                },
                &caption(&report),
                None,
            )
            .await?;
        }
    }
    Ok(true)
}

async fn shop_reply(services: &Services, user: &BotUser, text: &str) -> Result<Reply, ModuleError> {
    let ctx = services.module_context();
    if stats_bot::has_own_bot(&ctx).await? {
        return Ok(Reply::Silent);
    }
    stats_bot::by_text(&ctx, &visitor(user), text).await
}

pub async fn answer_in_shop(ctx: &BotCtx, user: &BotUser, chat: i64, text: &str) -> bool {
    if request::parse(text).is_none()
        || ctx.services.is_extra_bot()
        || !ctx.services.modules().is_enabled(ModuleId::StatsBot)
    {
        return false;
    }
    match shop_reply(&ctx.services, user, text).await {
        Ok(reply) => {
            let known = reply != Reply::Silent;
            if let Err(err) = deliver(&ctx.api, chat, reply).await {
                tracing::warn!(error = %err, "бот статистики: ответ не отправлен");
            }
            known
        }
        Err(err) => {
            tracing::warn!(error = %err, "бот статистики: отчёт не собран");
            false
        }
    }
}

async fn greet(api: &TelegramApi, services: &Services, user: &BotUser) -> Result<(), BotError> {
    match stats_bot::hello(&services.module_context(), &visitor(user)).await? {
        Hello::Silent => {}
        Hello::Guide(guide) => {
            api.send_message(user.id, &guide_text(&guide), Some(&guide_keyboard()))
                .await?;
        }
        Hello::Stranger => {
            let id = user.id.to_string();
            let keyboard = Keyboard::new().row(vec![Button::copy("Скопировать ID", id.clone())]);
            api.send_message(
                user.id,
                &format!("Ваш Telegram ID: <code>{id}</code>\n\nПередайте его администратору."),
                Some(&keyboard),
            )
            .await?;
        }
    }
    Ok(())
}

pub async fn handle(
    api: &TelegramApi,
    services: &Services,
    update: Update,
) -> Result<(), BotError> {
    let ctx = services.module_context();
    if let Some(callback) = update.callback_query {
        if let Err(err) = api.answer_callback(&callback.id, None).await {
            tracing::debug!(error = %err, "бот статистики: ответ на кнопку не отправлен");
        }
        let private = callback.message.is_some_and(|m| m.chat.is_private());
        let quick = callback
            .data
            .as_deref()
            .and_then(|data| data.strip_prefix(BUTTON_PREFIX))
            .and_then(Quick::parse);
        if let Some(quick) = quick.filter(|_| private && !callback.from.is_bot) {
            let reply = stats_bot::by_button(&ctx, &visitor(&callback.from), quick).await?;
            deliver(api, callback.from.id, reply).await?;
        }
        return Ok(());
    }
    let Some(message) = update.message.filter(|m| m.chat.is_private()) else {
        return Ok(());
    };
    let (Some(user), Some(text)) = (message.from.filter(|u| !u.is_bot), message.text) else {
        return Ok(());
    };
    if parse_command(&text).is_some_and(|(command, _)| command == "start") {
        return greet(api, services, &user).await;
    }
    let reply = stats_bot::by_text(&ctx, &visitor(&user), &text).await?;
    deliver(api, message.chat.id, reply).await?;
    Ok(())
}

pub struct StatsBot {
    services: Services,
    config: BotConfig,
}

struct Connected {
    token: String,
    id: i64,
    proxy: crate::telegram::Proxy,
    me: BotUser,
    since: chrono::DateTime<chrono::Utc>,
}

struct Watch {
    token: Instant,
    lease: Instant,
    status: Instant,
}

impl Watch {
    fn new(now: Instant) -> Self {
        Watch {
            token: now + TOKEN_CHECK,
            lease: now + LEASE_CHECK,
            status: now + STATUS_EVERY,
        }
    }
}

impl StatsBot {
    pub fn new(services: Services, config: BotConfig) -> Self {
        StatsBot { services, config }
    }

    fn enabled(&self) -> bool {
        self.services.modules().is_enabled(ModuleId::StatsBot)
    }

    fn proxy(&self) -> crate::telegram::Proxy {
        self.services
            .egress()
            .proxy_for(sn_egress::Route::Telegram, None)
    }

    async fn token(&self) -> Result<Option<(i64, String)>, BotError> {
        if !self.enabled() {
            return Ok(None);
        }
        {
            let mut conn = self.services.store().conn().await?;
            if !enabled_in_base(&mut conn, ModuleId::StatsBot).await? {
                return Ok(None);
            }
        }
        let Some(token) = self.services.stats_bot().token().await? else {
            return Ok(None);
        };
        let taken = |id: i64| {
            self.services.primary_bot_id() == Some(id)
                || self
                    .services
                    .extra_bots()
                    .iter()
                    .any(|bot| bot.bot_id == id)
        };
        Ok(bot_id(&token)
            .filter(|id| !taken(*id))
            .map(|id| (id, token)))
    }

    async fn pause(&self, cancel: &CancellationToken, pause: Duration) {
        tokio::select! {
            _ = cancel.cancelled() => {}
            _ = self.services.stats_bot_changed().notified() => {}
            _ = tokio::time::sleep(pause) => {}
        }
    }

    async fn hold(&self, cancel: &CancellationToken, token: &str, pause: Duration) {
        let until = Instant::now() + pause;
        while !cancel.is_cancelled() && Instant::now() < until {
            self.pause(cancel, TOKEN_CHECK.min(pause)).await;
            let same = matches!(self.token().await, Ok(Some((_, now))) if now == token);
            if !same {
                return;
            }
        }
    }

    pub async fn run(self, cancel: CancellationToken) {
        while !cancel.is_cancelled() {
            let (id, token) = match self.token().await {
                Ok(Some(found)) => found,
                Ok(None) => {
                    self.pause(&cancel, TOKEN_CHECK).await;
                    continue;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "бот статистики: настройки не прочитаны");
                    self.pause(&cancel, TOKEN_CHECK).await;
                    continue;
                }
            };
            if let Err(err) = self.serve(id, &token, &cancel).await {
                let (problem, detail, pause) = diagnose(&err);
                if problem != BotProblem::Duplicate {
                    tracing::warn!(error = %err, "бот статистики не работает, повторим позже");
                    self.save_status(
                        None,
                        &BotState::Failed {
                            problem,
                            detail,
                            at: self.services.now(),
                            retry_at: Some(later(&self.services, pause)),
                        },
                    )
                    .await;
                }
                self.hold(&cancel, &token, pause).await;
            }
        }
    }

    async fn save_status(&self, username: Option<&str>, status: &BotState) {
        let saved = async {
            let mut conn = self.services.store().conn().await?;
            conn.bot_state()
                .set(
                    STATUS_KEY,
                    &serde_json::json!({ "username": username, "status": status }),
                )
                .await
        };
        if let Err(err) = saved.await {
            tracing::warn!(error = %err, "бот статистики: состояние не сохранено");
        }
    }

    async fn serve(
        &self,
        id: i64,
        token: &str,
        cancel: &CancellationToken,
    ) -> Result<(), BotError> {
        let mut lease = webhook::Lease::acquire_for(&self.services, id).await?;
        let outcome = self.serve_leased(id, token, cancel, &mut lease).await;
        lease.release().await;
        outcome
    }

    async fn serve_leased(
        &self,
        id: i64,
        token: &str,
        cancel: &CancellationToken,
        lease: &mut webhook::Lease,
    ) -> Result<(), BotError> {
        let proxy = self.proxy();
        let api = Arc::new(TelegramApi::paced(
            &self.config.api_base,
            token,
            self.config.send,
            proxy.clone(),
        ));
        let me = api.get_me().await?;
        if !api.get_webhook_info().await?.url.is_empty() {
            api.delete_webhook().await?;
            tracing::info!("бот статистики: чужой вебхук снят");
        }
        if let Err(err) = api
            .set_commands_for(&[("start", "Как запросить статистику")], None)
            .await
        {
            tracing::debug!(error = %err, "бот статистики: команды не обновлены");
        }
        let connected = Connected {
            token: token.to_string(),
            id,
            proxy,
            me,
            since: self.services.now(),
        };
        self.show_running(&connected).await;
        tracing::info!(
            username = connected.me.username.as_deref().unwrap_or_default(),
            "бот статистики подключён"
        );
        let outcome = self.poll(&api, &connected, lease, cancel).await;
        tracing::info!("бот статистики остановлен");
        outcome
    }

    async fn show_running(&self, connected: &Connected) {
        self.save_status(
            connected.me.username.as_deref(),
            &BotState::Running {
                username: connected.me.username.clone(),
                since: connected.since,
                last_ok_at: self.services.now(),
            },
        )
        .await;
    }

    async fn unchanged(&self, connected: &Connected) -> bool {
        if self.proxy() != connected.proxy {
            return false;
        }
        match self.token().await {
            Ok(Some((id, token))) => id == connected.id && token == connected.token,
            Ok(None) => false,
            Err(err) => {
                tracing::debug!(error = %err, "бот статистики: настройки не перечитаны");
                self.enabled()
            }
        }
    }

    async fn still(
        &self,
        connected: &Connected,
        lease: &mut webhook::Lease,
        watch: &mut Watch,
        nudged: bool,
    ) -> Result<bool, BotError> {
        if !self.enabled() {
            return Ok(false);
        }
        let now = Instant::now();
        if nudged || now >= watch.token {
            watch.token = now + TOKEN_CHECK;
            if !self.unchanged(connected).await {
                return Ok(false);
            }
        }
        if now >= watch.lease {
            watch.lease = now + LEASE_CHECK;
            lease.alive().await?;
        }
        if now >= watch.status {
            watch.status = now + STATUS_EVERY;
            self.show_running(connected).await;
        }
        Ok(true)
    }

    async fn load_offset(&self, id: i64) -> Result<Option<i64>, StoreError> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .bot_state()
            .get(OFFSET_KEY)
            .await?
            .and_then(|value| offset_for(&value, id, false)))
    }

    async fn save_offset(&self, id: i64, offset: i64) {
        let saved = async {
            let mut conn = self.services.store().conn().await?;
            conn.bot_state()
                .set(
                    OFFSET_KEY,
                    &serde_json::json!({ "bot": id, "offset": offset }),
                )
                .await
        };
        if let Err(err) = saved.await {
            tracing::warn!(error = %err, "бот статистики: место в очереди не сохранено");
        }
    }

    async fn poll(
        &self,
        api: &Arc<TelegramApi>,
        connected: &Connected,
        lease: &mut webhook::Lease,
        cancel: &CancellationToken,
    ) -> Result<(), BotError> {
        let mut offset = self.load_offset(connected.id).await?;
        let mut limiter = Limiter::default();
        let slots = Arc::new(Semaphore::new(WORKERS));
        let mut tasks = JoinSet::new();
        let mut blinks = 0;
        let mut watch = Watch::new(Instant::now());
        loop {
            if !self.still(connected, lease, &mut watch, false).await? {
                return Ok(());
            }
            let polled = {
                let request = api.get_updates(offset, self.config.poll_timeout);
                tokio::pin!(request);
                loop {
                    let nudged = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Ok(()),
                        _ = self.services.stats_bot_changed().notified() => true,
                        polled = &mut request => break polled,
                        _ = tokio::time::sleep(FLAG_CHECK) => false,
                    };
                    if !self.still(connected, lease, &mut watch, nudged).await? {
                        return Ok(());
                    }
                }
            };
            let updates = match polled {
                Ok(updates) => {
                    blinks = 0;
                    updates
                }
                Err(err @ TelegramError::Transport(_)) if blinks < UNREACHABLE_AFTER => {
                    blinks += 1;
                    tracing::debug!(error = %err, "бот статистики: Telegram не ответил");
                    self.pause(cancel, BLINK).await;
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
            if updates.is_empty() {
                continue;
            }
            for update in updates {
                offset = Some(update.update_id + 1);
                let Some(user) = update.sender().map(|user| user.id) else {
                    continue;
                };
                if !limiter.allow(user, Instant::now()) {
                    continue;
                }
                let slot = tokio::select! {
                    _ = cancel.cancelled() => return Ok(()),
                    slot = slots.clone().acquire_owned() => slot,
                };
                if !self.enabled() {
                    return Ok(());
                }
                let (api, services) = (api.clone(), self.services.clone());
                tasks.spawn(async move {
                    let _slot = slot;
                    let _work = services.pause_gate().enter().await;
                    if let Err(err) = handle(&api, &services, update).await {
                        tracing::warn!(error = %err, "бот статистики: сообщение не обработано");
                    }
                });
                while tasks.try_join_next().is_some() {}
            }
            if let Some(offset) = offset {
                self.save_offset(connected.id, offset).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn предел_на_человека_и_на_число_людей() {
        let mut limiter = Limiter::default();
        let start = Instant::now();
        for _ in 0..UPDATES_PER_MINUTE {
            assert!(limiter.allow(1, start));
        }
        assert!(!limiter.allow(1, start));
        assert!(limiter.allow(2, start));
        assert!(limiter.allow(1, start + MINUTE));
        for user in 0..i64::try_from(REMEMBERED).unwrap() {
            limiter.allow(1_000 + user, start + MINUTE);
        }
        assert!(limiter.seen.len() <= REMEMBERED);
        assert!(!limiter.allow(5, start + MINUTE));
        assert!(limiter.allow(5, start + MINUTE * 2));
    }

    #[test]
    fn подсказка_экранирует_источник_и_показывает_пример() {
        let guide = Guide {
            sources: vec!["a<b>".into(), "tg_city".into()],
            example: "01:12:2026:00:00|10:12:2026:23:59|a<b>".into(),
            zone: "UTC+3".into(),
        };
        let text = guide_text(&guide);
        assert!(text.contains("Ваши источники: <code>a&lt;b&gt;</code>, <code>tg_city</code>"));
        assert!(text.contains("<code>01:12:2026:00:00|10:12:2026:23:59|a&lt;b&gt;</code>"));
        assert!(text.contains("Время UTC+3."));
        let many: Vec<String> = (0..SHOWN_SOURCES + 3).map(|n| format!("s{n}")).collect();
        assert!(codes(&many).ends_with(" и ещё 3"));
    }
}
