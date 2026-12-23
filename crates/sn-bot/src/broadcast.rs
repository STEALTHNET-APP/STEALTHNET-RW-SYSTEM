use crate::telegram::{
    Button, Keyboard, Message, PhotoInput, TelegramApi, TelegramError, VideoInput, strip_tags,
};
use crate::text::escape;
use async_trait::async_trait;
use sn_domain::bot_content::strip_custom_emoji;
use sn_domain::ids::ClientId;
use sn_modules::catalog::broadcast::{BotSection, media_data, telegram_video};
use sn_modules::{BotSender, Delivery, Media, MediaFile, OutButton, Outgoing, Recipient};
use sn_services::Services;
use sn_services::bot_layout::Install;
use sn_services::multi_bots::BotChoice;
use sn_store::{Db, DeliveryState};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Cached = (crate::telegram::Proxy, Arc<TelegramApi>);

const NO_VIDEO: &str = "У этого бота нет видео рассылки: отправьте ему ролик из редактора рассылки";
const CACHED_BOTS: usize = 64;
const CACHED_FILES: usize = 1024;

pub struct TelegramSender {
    services: Services,
    api_base: String,
    cache: Mutex<HashMap<String, Cached>>,
    files: Mutex<HashMap<(i64, i64), String>>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn with_file<'a>(media: Media<'_>, file: MediaFile<'a>) -> Media<'a> {
    match media {
        Media::Photo(_) => Media::Photo(file),
        Media::Video(_, info) => Media::Video(file, info),
    }
}

fn without_file(delivery: Delivery) -> Delivery {
    match delivery {
        Delivery::Sent { .. } => Delivery::Sent { file_id: None },
        other => other,
    }
}

impl TelegramSender {
    pub fn new(services: Services, api_base: &str) -> Self {
        TelegramSender {
            services,
            api_base: api_base.to_string(),
            cache: Mutex::new(HashMap::new()),
            files: Mutex::new(HashMap::new()),
        }
    }

    fn api(&self, token: &str) -> Arc<TelegramApi> {
        let proxy = self
            .services
            .egress()
            .proxy_for(sn_egress::Route::Telegram, None);
        let mut cache = locked(&self.cache);
        if let Some((via, api)) = cache.get(token)
            && *via == proxy
        {
            return api.clone();
        }
        if cache.len() >= CACHED_BOTS {
            cache.clear();
        }
        let api = Arc::new(
            TelegramApi::paced(
                &self.api_base,
                token,
                crate::SendLimits::default(),
                proxy.clone(),
            )
            .bulk(),
        );
        cache.insert(token.to_string(), (proxy, api.clone()));
        api
    }

    fn file_of(&self, bot: i64, media: i64) -> Option<String> {
        locked(&self.files).get(&(bot, media)).cloned()
    }

    fn keep_file(&self, bot: i64, media: i64, file_id: &str) {
        let mut files = locked(&self.files);
        if files.len() >= CACHED_FILES {
            files.clear();
        }
        files.insert((bot, media), file_id.to_string());
    }

    fn drop_file(&self, bot: i64, media: i64) {
        locked(&self.files).remove(&(bot, media));
    }

    async fn through(&self, target: &BotChoice, chat_id: i64, message: &Outgoing<'_>) -> Delivery {
        let (Some(bot), true, Some(media)) = (target.bot_id, target.extra, message.media) else {
            return self.transmit_with(&target.token, chat_id, message).await;
        };
        if let Some(key) = message.media_id
            && let Some(file_id) = self.file_of(bot, key)
        {
            let cached = Outgoing {
                media: Some(with_file(media, MediaFile::Cached(&file_id))),
                ..*message
            };
            let delivery = self.transmit_with(&target.token, chat_id, &cached).await;
            if delivery != Delivery::StaleFile {
                return without_file(delivery);
            }
            self.drop_file(bot, key);
        }
        let loaded;
        let upload = match media.file() {
            MediaFile::Upload { .. } => media,
            MediaFile::Cached(_) | MediaFile::Absent => {
                let Some(key) = message.media_id else {
                    return Delivery::Failed {
                        error: "Картинка рассылки недоступна для этого бота".into(),
                        retry: false,
                    };
                };
                let data = match self.services.store().conn().await {
                    Ok(mut conn) => media_data(&mut conn, key).await,
                    Err(err) => Err(err),
                };
                match data {
                    Ok(data) => {
                        loaded = data;
                        match loaded.file_for(Some(bot)).filter(|_| loaded.in_telegram) {
                            Some(file_id) => loaded.media(MediaFile::Cached(file_id)),
                            None => loaded.upload(),
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "рассылка: картинка для дополнительного бота не прочитана");
                        return Delivery::Failed {
                            error: "Картинка рассылки не прочиталась из базы".into(),
                            retry: true,
                        };
                    }
                }
            }
        };
        let fresh = Outgoing {
            media: Some(upload),
            ..*message
        };
        let delivery = self.transmit_with(&target.token, chat_id, &fresh).await;
        if let (Some(key), MediaFile::Cached(file_id)) = (message.media_id, upload.file()) {
            return self
                .send_remote(target, chat_id, message, (bot, key, file_id), delivery)
                .await;
        }
        if let (
            Delivery::Sent {
                file_id: Some(file_id),
            },
            Some(key),
        ) = (&delivery, message.media_id)
        {
            self.keep_file(bot, key, file_id);
        }
        without_file(delivery)
    }

    async fn send_remote(
        &self,
        target: &BotChoice,
        chat_id: i64,
        message: &Outgoing<'_>,
        (bot, key, file_id): (i64, i64, &str),
        delivery: Delivery,
    ) -> Delivery {
        if delivery != Delivery::StaleFile {
            if delivery.is_sent() {
                self.keep_file(bot, key, file_id);
            }
            return delivery;
        }
        let forgotten = match self.services.store().conn().await {
            Ok(mut conn) => telegram_video::forget(&mut conn, key, bot).await,
            Err(err) => Err(err),
        };
        if let Err(err) = forgotten {
            tracing::warn!(error = %err, bot, "рассылка: недоступное видео не отмечено");
        }
        let without = Outgoing {
            media: message
                .media
                .map(|media| with_file(media, MediaFile::Absent)),
            ..*message
        };
        self.transmit_with(&target.token, chat_id, &without).await
    }

    async fn note_blocked(&self, client: ClientId, target: &BotChoice) {
        if let Some(bot) = target.bot_id
            && let Err(err) = self.services.multi_bots().mark(client, bot, true).await
        {
            tracing::warn!(client = %client, bot, error = %err, "рассылка: закрытый клиентом бот не отмечен");
        }
    }

    async fn settle_unsure(
        &self,
        to: Recipient,
        unsure: Vec<(i64, String)>,
    ) -> Result<Option<String>, sn_services::ServiceError> {
        if unsure.is_empty() {
            return Ok(None);
        }
        let client = ClientId(to.client_id);
        let mut conn = self.services.store().conn().await?;
        let reached = conn
            .multi_bots()
            .delivery(to.broadcast_id, client)
            .await?
            .iter()
            .any(|(_, state)| *state == DeliveryState::Sent);
        for (bot, error) in &unsure {
            if reached {
                conn.multi_bots()
                    .finish_delivery(
                        to.broadcast_id,
                        client,
                        *bot,
                        DeliveryState::Unknown,
                        Some(error),
                    )
                    .await?;
            } else {
                conn.multi_bots()
                    .release_delivery(to.broadcast_id, client, *bot)
                    .await?;
            }
        }
        Ok(unsure
            .into_iter()
            .next()
            .map(|(_, error)| error)
            .filter(|_| !reached))
    }

    async fn fan_out(
        &self,
        to: Recipient,
        message: &Outgoing<'_>,
    ) -> Result<Delivery, sn_services::ServiceError> {
        let client = ClientId(to.client_id);
        let targets = self.services.multi_bots().targets(client).await?;
        if targets.len() < 2 {
            let Some(target) = targets.first() else {
                return Ok(Delivery::Blocked(
                    "Клиенту не написать ни через один включённый бот".into(),
                ));
            };
            let delivery = self.through(target, to.chat_id, message).await;
            if matches!(delivery, Delivery::Blocked(_)) {
                self.note_blocked(client, target).await;
            }
            return Ok(delivery);
        }
        let bots: Vec<i64> = targets.iter().filter_map(|target| target.bot_id).collect();
        let planned = {
            let mut conn = self.services.store().conn().await?;
            conn.multi_bots()
                .plan_delivery(to.broadcast_id, client, &bots)
                .await?;
            conn.multi_bots().delivery(to.broadcast_id, client).await?
        };
        let mut wait: Option<Duration> = None;
        let mut stale = false;
        let mut lost: Option<String> = None;
        let mut unsure: Vec<(i64, String)> = Vec::new();
        let mut first_file: Option<String> = None;
        let mut errors: Vec<String> = Vec::new();
        for (bot, _) in planned
            .iter()
            .filter(|(_, state)| *state == DeliveryState::Pending)
        {
            let claimed = {
                let mut conn = self.services.store().conn().await?;
                conn.multi_bots()
                    .claim_delivery(to.broadcast_id, client, *bot)
                    .await?
            };
            if !claimed {
                continue;
            }
            let target = targets.iter().find(|target| target.bot_id == Some(*bot));
            let delivery = match target {
                Some(target) => self.through(target, to.chat_id, message).await,
                None => Delivery::Failed {
                    error: "Бот выключен или клиент его закрыл".into(),
                    retry: false,
                },
            };
            let (state, error) = match delivery {
                Delivery::Sent { file_id } => {
                    if target.is_some_and(|target| !target.extra) {
                        first_file = file_id;
                    }
                    (DeliveryState::Sent, None)
                }
                Delivery::Blocked(reason) => {
                    if let Some(target) = target {
                        self.note_blocked(client, target).await;
                    }
                    (DeliveryState::Blocked, Some(reason))
                }
                Delivery::Wait(pause) => {
                    wait = Some(wait.map_or(pause, |known| known.max(pause)));
                    (DeliveryState::Pending, None)
                }
                Delivery::StaleFile => {
                    stale = true;
                    (DeliveryState::Pending, None)
                }
                Delivery::Offline {
                    error,
                    unsent: true,
                } => {
                    lost = Some(error);
                    (DeliveryState::Pending, None)
                }
                Delivery::Offline {
                    error,
                    unsent: false,
                } => {
                    unsure.push((*bot, error));
                    continue;
                }
                Delivery::Failed { error, retry: true } => (DeliveryState::Unknown, Some(error)),
                Delivery::Failed {
                    error,
                    retry: false,
                }
                | Delivery::NoBot(error) => (DeliveryState::Failed, Some(error)),
            };
            if let Some(error) = &error
                && state != DeliveryState::Blocked
            {
                errors.push(error.clone());
            }
            let mut conn = self.services.store().conn().await?;
            if state == DeliveryState::Pending {
                conn.multi_bots()
                    .release_delivery(to.broadcast_id, client, *bot)
                    .await?;
            } else {
                conn.multi_bots()
                    .finish_delivery(to.broadcast_id, client, *bot, state, error.as_deref())
                    .await?;
            }
        }
        let unsure = self.settle_unsure(to, unsure).await?;
        if let Some(error) = unsure {
            return Ok(Delivery::Offline {
                error,
                unsent: false,
            });
        }
        if let Some(error) = lost {
            return Ok(Delivery::Offline {
                error,
                unsent: true,
            });
        }
        if let Some(pause) = wait {
            return Ok(Delivery::Wait(pause));
        }
        if stale {
            return Ok(Delivery::StaleFile);
        }
        let states = {
            let mut conn = self.services.store().conn().await?;
            conn.multi_bots().delivery(to.broadcast_id, client).await?
        };
        if states
            .iter()
            .any(|(_, state)| matches!(state, DeliveryState::Pending | DeliveryState::Sending))
        {
            return Ok(Delivery::Failed {
                error: "Отправка через часть ботов не закончена".into(),
                retry: true,
            });
        }
        if states
            .iter()
            .any(|(_, state)| *state == DeliveryState::Sent)
        {
            return Ok(Delivery::Sent {
                file_id: first_file,
            });
        }
        if !states.is_empty()
            && states
                .iter()
                .all(|(_, state)| *state == DeliveryState::Blocked)
        {
            return Ok(Delivery::Blocked("Клиент закрыл все свои боты".into()));
        }
        Ok(Delivery::Failed {
            error: errors
                .into_iter()
                .next()
                .unwrap_or_else(|| "Ни один бот не подтвердил доставку".into()),
            retry: false,
        })
    }
}

pub fn keyboard(buttons: &[OutButton], app: impl Fn(&BotSection) -> Option<String>) -> Keyboard {
    build_keyboard(buttons.iter(), app)
}

fn build_keyboard<'a>(
    buttons: impl Iterator<Item = &'a OutButton>,
    app: impl Fn(&BotSection) -> Option<String>,
) -> Keyboard {
    buttons.fold(Keyboard::new(), |keyboard, button| {
        let made = if let Some(url) = &button.url {
            Some(Button::url(&button.text, url))
        } else if let Some(url) = button.section.as_ref().and_then(&app) {
            Some(Button::web_app(&button.text, url))
        } else {
            button
                .callback
                .as_ref()
                .map(|data| Button::callback(&button.text, data))
        };
        let made = made.map(|made| made.look(button.emoji_id.clone(), button.style.as_deref()));
        if button.beside {
            keyboard.beside(made)
        } else {
            keyboard.push(made)
        }
    })
}

fn section_app(services: &Services, links: &Install, section: &BotSection) -> Option<String> {
    if section
        .module()
        .is_some_and(|module| !services.modules().is_enabled(module))
    {
        return None;
    }
    links.app_url(section.menu_key()?)
}

fn bot_of(token: &str) -> Option<i64> {
    token.split(':').next()?.parse::<i64>().ok()
}

async fn transmit(
    api: &TelegramApi,
    chat_id: i64,
    html: &str,
    media: Option<Media<'_>>,
    keyboard: &Keyboard,
    markup: bool,
) -> Result<Message, TelegramError> {
    let caption = || {
        if markup {
            html.to_string()
        } else {
            escape(html)
        }
    };
    match media {
        None => {
            let mut body = serde_json::json!({
                "chat_id": chat_id,
                "text": html,
                "link_preview_options": { "is_disabled": true },
            });
            if markup {
                body["parse_mode"] = serde_json::json!("HTML");
            }
            if !keyboard.is_empty() {
                body["reply_markup"] = serde_json::json!(keyboard);
            }
            api.call("sendMessage", &body).await
        }
        Some(Media::Photo(file)) => {
            let input = match file {
                MediaFile::Absent => return Err(TelegramError::Decode(NO_VIDEO.into())),
                MediaFile::Cached(file_id) => PhotoInput::FileId(file_id),
                MediaFile::Upload {
                    bytes,
                    content_type,
                } => PhotoInput::Upload {
                    bytes,
                    content_type,
                },
            };
            api.send_photo(chat_id, input, &caption(), Some(keyboard))
                .await
        }
        Some(Media::Video(file, info)) => {
            let input = match file {
                MediaFile::Absent => return Err(TelegramError::Decode(NO_VIDEO.into())),
                MediaFile::Cached(file_id) => VideoInput::FileId(file_id),
                MediaFile::Upload {
                    bytes,
                    content_type,
                } => VideoInput::Upload {
                    bytes,
                    content_type,
                    info,
                },
            };
            api.send_video(chat_id, input, &caption(), Some(keyboard))
                .await
        }
    }
}

fn description(err: &TelegramError) -> &str {
    match err {
        TelegramError::Api { description, .. } => description,
        _ => "",
    }
}

fn chat_gone(err: &TelegramError) -> Option<&'static str> {
    let text = description(err).to_ascii_lowercase();
    match err {
        TelegramError::Api { code: 403, .. } if text.contains("deactivated") => {
            Some("Аккаунт Telegram удалён")
        }
        TelegramError::Api { code: 403, .. } => Some("Клиент остановил бота"),
        TelegramError::Api { code: 400, .. }
            if text.contains("chat not found")
                || text.contains("user not found")
                || text.contains("peer_id_invalid") =>
        {
            Some("Чат с клиентом не найден")
        }
        _ => None,
    }
}

fn stale_file(err: &TelegramError) -> bool {
    let text = description(err).to_ascii_lowercase();
    matches!(err, TelegramError::Api { code: 400, .. })
        && (text.contains("file identifier")
            || text.contains("file reference")
            || text.contains("remote file")
            || text.contains("wrong file"))
}

fn readable(err: &TelegramError) -> String {
    let text = description(err).to_ascii_lowercase();
    if text.contains("button_url_invalid") {
        "Telegram не принял адрес ссылки в кнопке".into()
    } else if text.contains("message is too long") || text.contains("message_too_long") {
        "Текст слишком длинный для Telegram".into()
    } else if text.contains("caption is too long") || text.contains("caption_too_long") {
        "Подпись к картинке или видео слишком длинная для Telegram".into()
    } else if text.contains("photo_invalid") || text.contains("image_process_failed") {
        "Telegram не принял картинку".into()
    } else if text.contains("too big") || text.contains("too large") {
        "Telegram не принял файл: он слишком большой".into()
    } else {
        match err {
            TelegramError::Transport(_) => "Нет связи с Telegram".into(),
            TelegramError::Decode(_) => "Telegram ответил непонятно".into(),
            TelegramError::Api { code, .. } if *code >= 500 => {
                format!("Telegram не ответил: ошибка {code}")
            }
            _ => err.to_string(),
        }
    }
}

fn delivered(message: Message, media: Option<Media<'_>>) -> Delivery {
    let file_id = match media {
        Some(Media::Photo(MediaFile::Upload { .. })) => {
            message.largest_photo().map(|p| p.file_id.clone())
        }
        Some(Media::Video(MediaFile::Upload { .. }, _)) => {
            if message.video.is_none() {
                tracing::warn!(
                    "рассылка: Telegram принял видео не как видео, код файла не запоминаем"
                );
            }
            message.video.map(|video| video.file_id)
        }
        _ => None,
    };
    Delivery::Sent { file_id }
}

fn classify(err: &TelegramError, cached: bool) -> Delivery {
    if let Some(seconds) = err.retry_after() {
        return Delivery::Wait(Duration::from_secs(seconds.max(1)));
    }
    if let Some(reason) = chat_gone(err) {
        return Delivery::Blocked(reason.into());
    }
    if cached && stale_file(err) {
        return Delivery::StaleFile;
    }
    match err {
        TelegramError::Api {
            code: 401 | 404, ..
        } => Delivery::NoBot("Telegram не принял токен бота".into()),
        _ if err.is_retryable() => Delivery::Offline {
            error: readable(err),
            unsent: err.is_unsent(),
        },
        _ => Delivery::Failed {
            error: readable(err),
            retry: false,
        },
    }
}

#[async_trait]
impl BotSender for TelegramSender {
    fn bot_id(&self) -> Option<i64> {
        self.services
            .primary_bot_token()
            .as_deref()
            .and_then(bot_of)
    }

    fn available(&self) -> bool {
        self.bot_id().is_some() || self.services.multi_bot_active()
    }

    async fn online(&self) -> bool {
        let token = self.services.primary_bot_token().or_else(|| {
            self.services
                .extra_bots()
                .first()
                .map(|bot| bot.token.clone())
        });
        let Some(token) = token else {
            return true;
        };
        locked(&self.cache).clear();
        match self.api(&token).get_me().await {
            Ok(_) => true,
            Err(err) => err.retry_after().is_some() || !err.is_retryable(),
        }
    }

    async fn send(&self, chat_id: i64, message: &Outgoing<'_>) -> Delivery {
        let Some(token) = self.services.primary_bot_token() else {
            return Delivery::NoBot("не задан токен".into());
        };
        self.transmit_with(&token, chat_id, message).await
    }

    async fn send_to(&self, recipient: Recipient, message: &Outgoing<'_>) -> Delivery {
        if !self.services.multi_bot_active() {
            return self.send(recipient.chat_id, message).await;
        }
        match self.fan_out(recipient, message).await {
            Ok(delivery) => delivery,
            Err(err) => {
                tracing::warn!(
                    broadcast = recipient.broadcast_id,
                    client = recipient.client_id,
                    error = %err,
                    "рассылка: отправка по ботам не записана"
                );
                Delivery::Failed {
                    error: "Не удалось записать отправку по ботам".into(),
                    retry: true,
                }
            }
        }
    }
}

impl TelegramSender {
    async fn transmit_with(&self, token: &str, chat_id: i64, message: &Outgoing<'_>) -> Delivery {
        let absent = message.media.is_some_and(|media| media.absent());
        if absent && !message.media_optional {
            return Delivery::Failed {
                error: NO_VIDEO.into(),
                retry: false,
            };
        }
        let message = &Outgoing {
            media: message.media.filter(|_| !absent),
            ..*message
        };
        let api = self.api(token);
        let links = Install::app_links(&self.services);
        let screens = self.services.screens_for_bot(bot_of(token));
        let visible = message
            .buttons
            .iter()
            .filter(|button| match &button.section {
                Some(BotSection::Screen(target)) => {
                    screens.as_ref().and_then(|s| s.resolve(target)).is_some()
                }
                _ => true,
            });
        let keyboard = build_keyboard(visible, |section| {
            section_app(&self.services, &links, section)
        });
        let cached = message.media.is_some_and(|media| media.cached());
        let first = transmit(&api, chat_id, message.html, message.media, &keyboard, true).await;
        let err = match first {
            Ok(sent) => return delivered(sent, message.media),
            Err(err) => err,
        };
        let plain_emoji = (message.html.contains("<tg-emoji") || keyboard.has_custom_emoji())
            && matches!(err, TelegramError::Api { code: 400, .. })
            && chat_gone(&err).is_none()
            && !stale_file(&err);
        let retried = if plain_emoji {
            tracing::info!(error = %err, "рассылка: Telegram не принял премиум-эмодзи, отправляем без них");
            Some(
                transmit(
                    &api,
                    chat_id,
                    &strip_custom_emoji(message.html),
                    message.media,
                    &keyboard.plain(),
                    true,
                )
                .await,
            )
        } else if err.is_parse_error() {
            Some(
                transmit(
                    &api,
                    chat_id,
                    &strip_tags(message.html),
                    message.media,
                    &keyboard,
                    false,
                )
                .await,
            )
        } else {
            None
        };
        match retried {
            Some(Ok(sent)) => delivered(sent, message.media),
            Some(Err(again)) => classify(&again, cached),
            None => classify(&err, cached),
        }
    }
}
