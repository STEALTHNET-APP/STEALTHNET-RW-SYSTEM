use crate::BotError;
use crate::telegram::{Keyboard, Message, TelegramApi, TelegramError};
use crate::text::{escape, lowercase_first};
use sn_domain::alerts::{AlertKind, AlertsConfig, START_PREFIX, emoji_key};
use sn_services::Services;
use sn_services::alerts::Alert;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const NODES_EVERY: Duration = Duration::from_secs(15);
const OUTBOX_MAX: usize = 200;
const GROUP_WINDOW: Duration = Duration::from_secs(60);
const GROUP_BUDGET: usize = 18;
const HOLD_MAX: Duration = Duration::from_secs(300);
const ICONS_RETRY: Duration = Duration::from_secs(600);

enum Icons {
    Ready(Arc<HashMap<String, String>>),
    Missing(Instant),
}

enum Topic {
    Ready(i64),
    Wait(Duration),
    Refused,
}

impl Topic {
    fn thread(self) -> Option<Option<i64>> {
        match self {
            Topic::Ready(id) => Some(Some(id)),
            Topic::Wait(left) if left <= HOLD_MAX => None,
            Topic::Wait(_) | Topic::Refused => Some(None),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Delivered,
    Held,
    Gone,
}

type Places = BTreeMap<Option<String>, Vec<&'static str>>;

pub struct Keeper {
    services: Services,
    api: Arc<TelegramApi>,
    tick: Duration,
    sweep_every: u32,
    nodes_every: u32,
    direct: Option<Arc<TelegramApi>>,
    budget: usize,
    window: Duration,
    sent: Arc<Mutex<VecDeque<Instant>>>,
    icons: Arc<Mutex<Option<Icons>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl Keeper {
    pub fn new(services: Services, api: Arc<TelegramApi>, tick: Duration, sweep: Duration) -> Self {
        let ticks = (sweep.as_millis() / tick.as_millis().max(1)).max(1);
        let nodes = (NODES_EVERY.as_millis() / tick.as_millis().max(1)).max(1);
        Keeper {
            services,
            api,
            tick,
            sweep_every: u32::try_from(ticks).unwrap_or(u32::MAX),
            nodes_every: u32::try_from(nodes).unwrap_or(u32::MAX),
            direct: None,
            budget: GROUP_BUDGET,
            window: GROUP_WINDOW,
            sent: Arc::default(),
            icons: Arc::default(),
        }
    }

    pub fn with_direct(mut self, direct: Option<Arc<TelegramApi>>) -> Self {
        self.direct = direct;
        self
    }

    pub fn with_group_limit(mut self, budget: usize, window: Duration) -> Self {
        self.budget = budget.max(2);
        self.window = window;
        self
    }

    fn bypass(&self) -> Option<Keeper> {
        self.direct.as_ref().map(|api| Keeper {
            services: self.services.clone(),
            api: api.clone(),
            tick: self.tick,
            sweep_every: self.sweep_every,
            nodes_every: self.nodes_every,
            direct: None,
            budget: self.budget,
            window: self.window,
            sent: self.sent.clone(),
            icons: self.icons.clone(),
        })
    }

    fn mark(&self) {
        lock(&self.sent).push_back(Instant::now());
    }

    fn room(&self, actions: usize) -> bool {
        let mut sent = lock(&self.sent);
        let now = Instant::now();
        while sent
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= self.window)
        {
            sent.pop_front();
        }
        sent.len() + actions <= self.budget
    }

    async fn proxy_only(&self) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        let config = alerts.config().await?;
        let Some(chat_id) = config.chat_id else {
            return Ok(());
        };
        let fresh = alerts.collect().await?;
        let mut queue = alerts.pending().await?;
        queue.extend(fresh);
        if queue.len() > OUTBOX_MAX {
            let dropped = queue.len() - OUTBOX_MAX;
            queue.drain(..dropped);
        }
        alerts.keep_pending(&queue).await?;
        let mut rest = Vec::with_capacity(queue.len());
        for alert in queue {
            if alert.kind == AlertKind::Proxy
                && matches!(
                    self.deliver(&config, chat_id, &alert).await,
                    Ok(Sent::Delivered | Sent::Gone)
                )
            {
                continue;
            }
            rest.push(alert);
        }
        alerts.keep_pending(&rest).await?;
        Ok(())
    }

    pub async fn run(self, cancel: CancellationToken) {
        let mut ticks: u32 = 0;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(self.tick) => {}
            }
            if self.services.pause_gate().is_paused() {
                continue;
            }
            let sweep = ticks.is_multiple_of(self.sweep_every);
            if let Err(err) = self.step(sweep).await {
                tracing::warn!(error = %err, "уведомления администраторам не отправлены");
            }
            if !sweep
                && ticks.is_multiple_of(self.nodes_every)
                && let Err(err) = self.nodes_step().await
            {
                tracing::warn!(error = %err, "уведомления о нодах не отправлены");
            }
            ticks = ticks.wrapping_add(1);
        }
    }

    pub async fn step(&self, sweep: bool) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        let config = alerts.config().await?;
        let Some(chat_id) = config.chat_id else {
            return Ok(());
        };
        let config = if sweep {
            self.refresh(chat_id).await?;
            alerts.config().await?
        } else {
            config
        };
        let Some(chat_id) = config.chat_id else {
            return Ok(());
        };
        if alerts.take_test().await? {
            self.test(&config, chat_id).await?;
        }
        self.provision(&config, chat_id).await?;
        if sweep {
            let fresh = alerts.collect().await?;
            self.deliver_all(&config, chat_id, fresh).await?;
            self.dress(&config, chat_id).await?;
        }
        Ok(())
    }

    pub async fn nodes_step(&self) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        let config = alerts.config().await?;
        let Some(chat_id) = config.chat_id else {
            return Ok(());
        };
        let fresh = alerts.collect_nodes().await?;
        self.deliver_all(&config, chat_id, fresh).await
    }

    async fn deliver_all(
        &self,
        config: &AlertsConfig,
        chat_id: i64,
        fresh: Vec<Alert>,
    ) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        let mut queue = alerts.pending().await?;
        let added = !fresh.is_empty();
        queue.extend(fresh);
        if queue.is_empty() {
            return Ok(());
        }
        if queue.len() > OUTBOX_MAX {
            let dropped = queue.len() - OUTBOX_MAX;
            queue.drain(..dropped);
            tracing::warn!(
                dropped,
                "Telegram долго не принимает уведомления администраторам, самые старые убраны из очереди"
            );
        }
        if self.direct.is_some() {
            queue.sort_by_key(|alert| alert.kind != AlertKind::Proxy);
        }
        if added {
            alerts.keep_pending(&queue).await?;
        }
        let mut held: Vec<Alert> = Vec::new();
        let mut queue = VecDeque::from(queue);
        while let Some(alert) = queue.pop_front() {
            match self.deliver(config, chat_id, &alert).await {
                Ok(Sent::Delivered | Sent::Gone) => {}
                Ok(Sent::Held) => {
                    held.push(alert);
                    continue;
                }
                Err(err) if later(&err) => return Err(err),
                Err(err) => {
                    tracing::warn!(error = %err, kind = alert.kind.as_str(), "уведомление администраторам отклонено Telegram и пропущено");
                }
            }
            let rest: Vec<Alert> = held.iter().chain(queue.iter()).cloned().collect();
            alerts.keep_pending(&rest).await?;
        }
        Ok(())
    }

    async fn refresh(&self, chat_id: i64) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        match self.api.get_chat(chat_id).await {
            Ok(chat) => {
                alerts
                    .refresh_chat(chat_id, chat.title, chat.is_forum.unwrap_or(false))
                    .await?;
            }
            Err(err) => match err.migrated_to() {
                Some(next) => self.migrate(chat_id, next).await?,
                None if err.is_forbidden() || err.is_chat_missing() => {
                    tracing::info!("бота убрали из группы уведомлений, группа отключена");
                    alerts.drop_chat(chat_id).await?;
                }
                None => tracing::debug!(error = %err, "сведения о группе уведомлений не получены"),
            },
        }
        Ok(())
    }

    async fn migrate(&self, from: i64, to: i64) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        let chat = self.api.get_chat(to).await.ok();
        let title = chat.as_ref().and_then(|c| c.title.clone());
        let forum = chat.and_then(|c| c.is_forum).unwrap_or(false);
        alerts.drop_chat(from).await?;
        alerts.adopt_chat(to, title, forum).await?;
        tracing::info!("группа уведомлений стала супергруппой, адрес обновлён");
        Ok(())
    }

    fn open_button(&self, path: &str) -> Option<Keyboard> {
        let settings = self.services.settings();
        let base = settings
            .public_url
            .as_deref()
            .map(|url| url.trim().trim_end_matches('/'))
            .filter(|url| url.starts_with("https://"))?;
        Some(Keyboard::new().link("Открыть", format!("{base}{path}")))
    }

    async fn deliver(
        &self,
        config: &AlertsConfig,
        chat_id: i64,
        alert: &Alert,
    ) -> Result<Sent, BotError> {
        let topic = config.topic_for(alert.kind);
        let keyboard = self.open_button(&alert.path);
        let known = self.services.alerts().topics_problem().await?.is_some();
        let sent = self
            .send(
                config,
                chat_id,
                topic.as_deref(),
                &alert.html,
                keyboard.as_ref(),
            )
            .await;
        if topic.is_some() && !known && sent.is_ok() {
            self.tell_topics_problem(chat_id).await?;
        }
        match (sent, self.bypass()) {
            (Err(err), Some(direct)) if later(&err) && alert.kind == AlertKind::Proxy => {
                tracing::info!("уведомление о сбое прокси отправляем в Telegram напрямую");
                direct
                    .send(
                        config,
                        chat_id,
                        topic.as_deref(),
                        &alert.html,
                        keyboard.as_ref(),
                    )
                    .await
                    .map_err(|_| err)
            }
            (sent, _) => sent,
        }
    }

    async fn tell_topics_problem(&self, chat_id: i64) -> Result<(), BotError> {
        let Some(problem) = self.services.alerts().topics_problem().await? else {
            return Ok(());
        };
        let text = match &problem.closed {
            Some(name) => format!(
                "<b>Тема «{}» закрыта</b>\nБот не может открыть её заново: {}. Пока её уведомления приходят сюда.",
                escape(name),
                escape(&problem.advice())
            ),
            None => format!(
                "<b>Уведомления не раскладываются по темам</b>\nТемы не создались: {}. Пока всё приходит сюда.",
                escape(&problem.advice())
            ),
        };
        if let Err(err) = self.post(chat_id, None, &text, None).await {
            report(&err);
        }
        Ok(())
    }

    fn places(&self, config: &AlertsConfig) -> Places {
        let mut places = Places::new();
        for kind in self.services.alerts().kinds() {
            if config.route(kind).on {
                places
                    .entry(config.topic_for(kind))
                    .or_default()
                    .push(kind.title_ru());
            }
        }
        places
    }

    async fn test(&self, config: &AlertsConfig, chat_id: i64) -> Result<(), BotError> {
        let places = self.places(config);
        if places.is_empty() {
            return self
                .send(
                    config,
                    chat_id,
                    None,
                    "<b>Проверка уведомлений</b>\nВсе уведомления сейчас выключены.",
                    None,
                )
                .await
                .map(|_| ());
        }
        self.services
            .alerts()
            .queue_checks(places.into_keys().collect())
            .await?;
        Ok(())
    }

    async fn provision(&self, config: &AlertsConfig, chat_id: i64) -> Result<(), BotError> {
        let alerts = self.services.alerts();
        let mut queue = alerts.topic_queue().await?;
        if queue.jobs.is_empty() {
            return Ok(());
        }
        let places = self.places(config);
        while let Some(job) = queue.jobs.first().cloned() {
            if !self.room(2) {
                break;
            }
            let sent = match job {
                Some(name) => {
                    let Some(titles) = places.get(&Some(name.clone())) else {
                        queue.jobs.remove(0);
                        alerts.keep_topic_jobs(&queue.jobs, queue.refused).await?;
                        continue;
                    };
                    let thread = match self.topic(config, chat_id, &name).await? {
                        Topic::Ready(id) => id,
                        Topic::Wait(_) => break,
                        Topic::Refused => {
                            let known = alerts.topics().await?;
                            queue
                                .jobs
                                .retain(|job| job.as_ref().is_none_or(|n| known.contains_key(n)));
                            if !queue.jobs.contains(&None) {
                                queue.jobs.push(None);
                            }
                            queue.refused = true;
                            alerts.keep_topic_jobs(&queue.jobs, queue.refused).await?;
                            continue;
                        }
                    };
                    self.send_to(
                        config,
                        chat_id,
                        Some(&name),
                        Some(thread),
                        &check_text(titles),
                        None,
                    )
                    .await
                }
                None => {
                    let Some(text) = self.general_check(&places, queue.refused).await? else {
                        queue.jobs.remove(0);
                        alerts.keep_topic_jobs(&queue.jobs, queue.refused).await?;
                        continue;
                    };
                    self.send_to(config, chat_id, None, None, &text, None).await
                }
            };
            match sent {
                Ok(Sent::Delivered) => {
                    if queue.jobs.remove(0).is_none() {
                        queue.refused = false;
                    }
                }
                Ok(Sent::Held) => break,
                Ok(Sent::Gone) => return Ok(()),
                Err(err) if later(&err) => {
                    tracing::debug!(error = %err, "проверка уведомлений отложена");
                    break;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "проверка уведомлений не отправлена");
                    queue.jobs.remove(0);
                }
            }
            alerts.keep_topic_jobs(&queue.jobs, queue.refused).await?;
        }
        alerts.keep_topic_jobs(&queue.jobs, queue.refused).await?;
        Ok(())
    }

    async fn general_check(
        &self,
        places: &Places,
        refused: bool,
    ) -> Result<Option<String>, BotError> {
        let alerts = self.services.alerts();
        let mut titles = places.get(&None).cloned().unwrap_or_default();
        if refused {
            let known = alerts.topics().await?;
            for (place, list) in places {
                if let Some(name) = place
                    && !known.contains_key(name)
                {
                    titles.extend(list);
                }
            }
        }
        if titles.is_empty() {
            return Ok(None);
        }
        let mut text = check_text(&titles);
        if refused {
            let advice = alerts.topics_problem().await?.map_or_else(
                || "Telegram не ответил".to_string(),
                |problem| problem.advice(),
            );
            text.push_str(&format!(
                "\n\n<b>Темы не создались</b>: {}. Потом отправьте проверку ещё раз.",
                escape(&advice)
            ));
        }
        Ok(Some(text))
    }

    async fn topic(
        &self,
        config: &AlertsConfig,
        chat_id: i64,
        name: &str,
    ) -> Result<Topic, BotError> {
        let alerts = self.services.alerts();
        if let Some(id) = alerts.topics().await?.get(name) {
            return Ok(Topic::Ready(*id));
        }
        if let Some(left) = alerts.topic_wait_left().await? {
            return Ok(Topic::Wait(left.to_std().unwrap_or_default()));
        }
        if !self.room(2) {
            return Ok(Topic::Wait(Duration::ZERO));
        }
        let icon = self.icon_for(config, name).await;
        match self.create(chat_id, name, icon.as_deref()).await {
            Ok(id) => {
                alerts.remember_topic(name, id).await?;
                alerts
                    .remember_icon(name, icon.as_deref().unwrap_or_default())
                    .await?;
                Ok(Topic::Ready(id))
            }
            Err(err) => match err.retry_after() {
                Some(wait) => {
                    tracing::info!(
                        topic = name,
                        wait_secs = wait,
                        "Telegram попросил подождать с темами, остальные бот создаст позже"
                    );
                    alerts.topics_wait(wait).await?;
                    Ok(Topic::Wait(Duration::from_secs(wait)))
                }
                None if err.is_retryable() => {
                    tracing::debug!(error = %err, topic = name, "тема не создана, попробуем позже");
                    Ok(Topic::Wait(Duration::ZERO))
                }
                None => {
                    tracing::warn!(error = %err, topic = name, "тема для уведомлений не создана, пишем в общий чат");
                    if let TelegramError::Api { description, .. } = &err {
                        alerts.topics_refused(description).await?;
                    }
                    Ok(Topic::Refused)
                }
            },
        }
    }

    async fn create(
        &self,
        chat_id: i64,
        name: &str,
        icon: Option<&str>,
    ) -> Result<i64, TelegramError> {
        self.mark();
        match self.api.create_forum_topic(chat_id, name, icon).await {
            Ok(topic) => Ok(topic.message_thread_id),
            Err(err) if icon.is_some() && !err.is_retryable() && !err.is_forbidden() => {
                tracing::info!(error = %err, topic = name, "тема с иконкой не создалась, создаём без иконки");
                self.mark();
                self.api
                    .create_forum_topic(chat_id, name, None)
                    .await
                    .map(|topic| topic.message_thread_id)
            }
            Err(err) => Err(err),
        }
    }

    async fn icon_set(&self) -> Option<Arc<HashMap<String, String>>> {
        match &*lock(&self.icons) {
            Some(Icons::Ready(set)) => return Some(set.clone()),
            Some(Icons::Missing(at)) if at.elapsed() < ICONS_RETRY => return None,
            _ => {}
        }
        let loaded = match self.api.forum_topic_icons().await {
            Ok(list) => {
                let set: HashMap<String, String> = list
                    .into_iter()
                    .filter_map(|icon| {
                        Some((emoji_key(icon.emoji.as_deref()?), icon.custom_emoji_id?))
                    })
                    .collect();
                (!set.is_empty()).then(|| Arc::new(set))
            }
            Err(err) => {
                tracing::debug!(error = %err, "иконки тем Telegram не получены, темы будут без иконок");
                None
            }
        };
        *lock(&self.icons) = Some(match &loaded {
            Some(set) => Icons::Ready(set.clone()),
            None => Icons::Missing(Instant::now()),
        });
        loaded
    }

    async fn icon_for(&self, config: &AlertsConfig, name: &str) -> Option<String> {
        let kind = config.topic_kind(name, &self.services.alerts().kinds())?;
        let set = self.icon_set().await?;
        kind.icons()
            .iter()
            .find_map(|emoji| set.get(&emoji_key(emoji)).cloned())
    }

    async fn dress(&self, config: &AlertsConfig, chat_id: i64) -> Result<(), BotError> {
        if !config.forum {
            return Ok(());
        }
        let alerts = self.services.alerts();
        if alerts.topics().await?.is_empty() || alerts.topic_wait_left().await?.is_some() {
            return Ok(());
        }
        if !self.rename(chat_id).await? {
            return Ok(());
        }
        let topics = alerts.topics().await?;
        let dressed = alerts.topic_icons().await?;
        for (name, thread) in topics {
            let Some(icon) = self.icon_for(config, &name).await else {
                continue;
            };
            if dressed.get(&name) == Some(&icon) {
                continue;
            }
            if !self.room(1) {
                break;
            }
            self.mark();
            let err = match self.api.edit_forum_topic_icon(chat_id, thread, &icon).await {
                Ok(()) => {
                    alerts.remember_icon(&name, &icon).await?;
                    continue;
                }
                Err(err) => err,
            };
            if let Some(wait) = err.retry_after() {
                alerts.topics_wait(wait).await?;
                break;
            }
            if err.is_retryable() {
                tracing::debug!(error = %err, topic = %name, "иконку темы поставим позже");
                break;
            }
            if !err.is_topic_not_modified() {
                tracing::info!(error = %err, topic = %name, "Telegram не дал поставить иконку, тема остаётся без неё");
            }
            alerts.remember_icon(&name, &icon).await?;
        }
        Ok(())
    }

    async fn rename(&self, chat_id: i64) -> Result<bool, BotError> {
        let alerts = self.services.alerts();
        let topics = alerts.topics().await?;
        for name in alerts.topic_renames().await?.into_keys() {
            let Some(thread) = topics.get(&name).copied() else {
                alerts.renamed(&name).await?;
                continue;
            };
            if !self.room(1) {
                return Ok(false);
            }
            self.mark();
            let err = match self.api.edit_forum_topic_name(chat_id, thread, &name).await {
                Ok(()) => {
                    alerts.renamed(&name).await?;
                    continue;
                }
                Err(err) => err,
            };
            if let Some(wait) = err.retry_after() {
                alerts.topics_wait(wait).await?;
                return Ok(false);
            }
            if err.is_retryable() {
                tracing::debug!(error = %err, topic = %name, "тему переименуем позже");
                return Ok(false);
            }
            if err.is_thread_missing() {
                alerts.forget_topic(&name).await?;
                continue;
            }
            if !err.is_topic_not_modified() {
                tracing::info!(error = %err, topic = %name, "Telegram не дал переименовать тему, уведомления идут в неё под прежним названием");
            }
            alerts.renamed(&name).await?;
        }
        Ok(true)
    }

    async fn reopen(
        &self,
        config: &AlertsConfig,
        chat_id: i64,
        name: &str,
        thread: i64,
        text: &str,
        keyboard: Option<&Keyboard>,
    ) -> Result<Sent, BotError> {
        let alerts = self.services.alerts();
        if let Some(left) = alerts.topic_wait_left().await? {
            let wait = Topic::Wait(left.to_std().unwrap_or_default());
            return self.aside(wait, chat_id, text, keyboard).await;
        }
        if !self.room(2) {
            return Ok(Sent::Held);
        }
        self.mark();
        match self.api.reopen_forum_topic(chat_id, thread).await {
            Ok(()) => {}
            Err(err) if err.is_topic_not_modified() => {}
            Err(err) => {
                if let Some(wait) = err.retry_after() {
                    alerts.topics_wait(wait).await?;
                    let wait = Topic::Wait(Duration::from_secs(wait));
                    return self.aside(wait, chat_id, text, keyboard).await;
                }
                if err.is_retryable() {
                    return Err(err.into());
                }
                if err.is_thread_missing() {
                    alerts.forget_topic(name).await?;
                    let topic = self.topic(config, chat_id, name).await?;
                    return self.aside(topic, chat_id, text, keyboard).await;
                }
                tracing::warn!(error = %err, topic = name, "закрытая тема не открылась, пишем в общий чат");
                if let TelegramError::Api { description, .. } = &err {
                    alerts.topic_closed(name, description).await?;
                }
                return self.aside(Topic::Refused, chat_id, text, keyboard).await;
            }
        }
        alerts.topic_open(name).await?;
        self.post(chat_id, Some(thread), text, keyboard)
            .await
            .map(|_| Sent::Delivered)
            .map_err(BotError::from)
    }

    async fn aside(
        &self,
        topic: Topic,
        chat_id: i64,
        text: &str,
        keyboard: Option<&Keyboard>,
    ) -> Result<Sent, BotError> {
        let Some(thread) = topic.thread() else {
            return Ok(Sent::Held);
        };
        self.post(chat_id, thread, text, keyboard)
            .await
            .map(|_| Sent::Delivered)
            .map_err(BotError::from)
    }

    async fn post(
        &self,
        chat_id: i64,
        thread: Option<i64>,
        text: &str,
        keyboard: Option<&Keyboard>,
    ) -> Result<Message, TelegramError> {
        self.mark();
        self.api
            .send_to_thread(chat_id, thread, text, keyboard)
            .await
    }

    async fn send(
        &self,
        config: &AlertsConfig,
        chat_id: i64,
        topic: Option<&str>,
        text: &str,
        keyboard: Option<&Keyboard>,
    ) -> Result<Sent, BotError> {
        let thread = match topic {
            Some(name) => match self.topic(config, chat_id, name).await?.thread() {
                Some(thread) => thread,
                None => return Ok(Sent::Held),
            },
            None => None,
        };
        self.send_to(config, chat_id, topic, thread, text, keyboard)
            .await
    }

    async fn send_to(
        &self,
        config: &AlertsConfig,
        chat_id: i64,
        topic: Option<&str>,
        thread: Option<i64>,
        text: &str,
        keyboard: Option<&Keyboard>,
    ) -> Result<Sent, BotError> {
        let err = match self.post(chat_id, thread, text, keyboard).await {
            Ok(_) => {
                if let (Some(name), Some(_)) = (topic, thread) {
                    self.services.alerts().topic_open(name).await?;
                }
                return Ok(Sent::Delivered);
            }
            Err(err) => err,
        };
        match (topic, thread, &err) {
            (Some(name), Some(current), err) if err.is_topic_closed() => {
                self.reopen(config, chat_id, name, current, text, keyboard)
                    .await
            }
            (Some(name), Some(_), err) if err.is_thread_missing() => {
                self.services.alerts().forget_topic(name).await?;
                let topic = self.topic(config, chat_id, name).await?;
                self.aside(topic, chat_id, text, keyboard).await
            }
            (_, _, err) if err.migrated_to().is_some() => {
                if let Some(next) = err.migrated_to() {
                    self.migrate(chat_id, next).await?;
                }
                Ok(Sent::Gone)
            }
            (_, _, err) if err.is_forbidden() || err.is_chat_missing() => {
                tracing::info!("бот не может писать в группу уведомлений, группа отключена");
                self.services.alerts().drop_chat(chat_id).await?;
                Ok(Sent::Gone)
            }
            _ => Err(err.into()),
        }
    }
}

fn check_text(titles: &[&'static str]) -> String {
    let listed: Vec<String> = titles.iter().map(|t| lowercase_first(t)).collect();
    format!(
        "<b>Проверка уведомлений</b>\nСюда будут приходить: {}.",
        escape(&listed.join(", "))
    )
}

pub async fn bind_from_group(
    services: &Services,
    api: &TelegramApi,
    message: &Message,
    args: &str,
) -> Result<(), BotError> {
    let Some(code) = args.trim().strip_prefix(START_PREFIX) else {
        return Ok(());
    };
    let chat = &message.chat;
    let forum = chat.is_forum.unwrap_or(false);
    let bound = services
        .alerts()
        .bind_group(code, chat.id, chat.title.clone(), forum)
        .await?;
    let brand = escape(&services.settings().brand_name);
    let text = match (bound, forum) {
        (true, true) => format!(
            "Готово: сюда будут приходить уведомления для администраторов {brand}. Темы для них бот создаст сам при первом уведомлении: для этого он должен быть администратором группы с правом «Управление темами»."
        ),
        (true, false) => format!(
            "Готово: сюда будут приходить уведомления для администраторов {brand}. Чтобы раскладывать их по темам, включите в группе темы и дайте боту право управлять ими."
        ),
        (false, _) => {
            "Ссылка для подключения устарела. Нажмите «Подключить группу» в админке ещё раз."
                .to_string()
        }
    };
    if let Err(err) = api.send_to_thread(chat.id, None, &text, None).await {
        report(&err);
    }
    Ok(())
}

pub async fn flush_proxy(services: &Services, api_base: &str, token: &str) {
    if !services.egress().down_for(sn_egress::Route::Telegram) {
        return;
    }
    let direct = Arc::new(TelegramApi::new(api_base, token, None));
    let keeper = Keeper::new(services.clone(), direct, NODES_EVERY, NODES_EVERY);
    if let Err(err) = keeper.proxy_only().await {
        tracing::debug!(error = %err, "уведомление о сбое прокси напрямую не отправлено");
    }
}

fn later(err: &BotError) -> bool {
    !matches!(err, BotError::Telegram(TelegramError::Api { code, .. }) if *code != 429 && *code < 500)
}

fn report(err: &TelegramError) {
    tracing::debug!(error = %err, "ответ в группу уведомлений не отправлен");
}
