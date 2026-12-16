use super::format::{clip, escape_html, first_line};
use super::store::{self, ChannelRow, Queued};
use super::{ChannelType, KEEP_DAYS, STALE_HOURS, critical, kind_title, telegram, url_key};
use crate::error::ServiceResult;
use crate::ext_modules::delivery::{MAX_ATTEMPTS, retry_delay};
use crate::mail::{RichLetter, Undelivered};
use crate::services::Services;
use crate::settings::read_secret;
use crate::webhooks::Webhooks;
use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use serde_json::{Value, json};
use sn_domain::alerts::AlertKind;
use sn_domain::module::ModuleId;
use std::future::Future;
use std::ops::Range;
use tokio::time::{MissedTickBehavior, interval};

const TICK: std::time::Duration = std::time::Duration::from_secs(2);
const SWEEP_TICKS: u32 = 30;
const NODES_TICKS: u32 = 8;
const CLEANUP_TICKS: u32 = 300;
const LEASE_SECONDS: i64 = 120;
const ERROR_MAX: usize = 300;
const WAIT_MAX_SECONDS: u64 = 86_400;
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const DISCORD_EMBEDS: usize = 10;
const DISCORD_CHARS: usize = 5_500;
const DISCORD_TEXT: usize = 3_900;
const SLACK_ITEMS: usize = 10;
const SLACK_TEXT: usize = 2_900;
const CRITICAL_COLOR: u32 = 0x00E5_484D;
const PLAIN_COLOR: u32 = 0x008B_8D98;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Option<AlertKind>,
    pub title: String,
    pub html: String,
    pub link: Option<String>,
    pub at: DateTime<Utc>,
}

impl Item {
    pub fn test(channel: &str, at: DateTime<Utc>) -> Item {
        Item {
            kind: None,
            title: "Проверка канала".into(),
            html: format!(
                "Канал «{}» настроен: уведомления панели будут приходить сюда.",
                escape_html(channel)
            ),
            link: None,
            at,
        }
    }

    fn of(queued: &Queued, base: Option<&str>) -> Item {
        let link = base
            .filter(|_| queued.path.starts_with('/'))
            .map(|base| format!("{base}{}", queued.path));
        Item {
            kind: AlertKind::parse(&queued.kind),
            title: kind_title(&queued.kind).to_string(),
            html: queued.html.clone(),
            link,
            at: queued.created_at,
        }
    }

    fn critical(&self) -> bool {
        self.kind.is_some_and(critical)
    }

    fn report(&self) -> bool {
        self.kind == Some(AlertKind::Reports)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub text: String,
    pub retry: bool,
    pub after: Option<Duration>,
}

impl Failure {
    pub(super) fn retry(text: impl Into<String>) -> Self {
        Failure {
            text: text.into(),
            retry: true,
            after: None,
        }
    }

    pub(super) fn stop(text: impl Into<String>) -> Self {
        Failure {
            text: text.into(),
            retry: false,
            after: None,
        }
    }

    pub(super) fn wait(text: impl Into<String>, seconds: u64) -> Self {
        let seconds = i64::try_from(seconds.min(WAIT_MAX_SECONDS)).unwrap_or_default();
        Failure {
            text: text.into(),
            retry: true,
            after: Some(Duration::seconds(seconds + 1)),
        }
    }
}

enum Target {
    Hook(ChannelType, Url),
    Email(String),
    Webhook(i64),
    Telegram(String),
}

fn public_base(services: &Services) -> Option<String> {
    services
        .settings()
        .public_url
        .as_deref()
        .map(|url| url.trim().trim_end_matches('/').to_string())
        .filter(|url| url.starts_with("https://"))
}

pub fn discord_body(items: &[Item]) -> Value {
    let embeds: Vec<Value> = items
        .iter()
        .map(|item| {
            let mut embed = json!({
                "title": clip(&item.title, 250),
                "description": clip(&super::discord(&item.html), DISCORD_TEXT),
                "color": if item.critical() { CRITICAL_COLOR } else { PLAIN_COLOR },
                "timestamp": item.at.to_rfc3339(),
            });
            if let Some(link) = &item.link {
                embed["url"] = json!(link);
            }
            embed
        })
        .collect();
    json!({ "embeds": embeds, "allowed_mentions": { "parse": [] } })
}

fn slack_title(title: &str) -> String {
    title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('*', "")
}

pub fn slack_body(items: &[Item]) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for (n, item) in items.iter().enumerate() {
        if n > 0 {
            blocks.push(json!({ "type": "divider" }));
        }
        let text = format!(
            "*{}*\n{}",
            slack_title(&item.title),
            super::slack(&item.html)
        );
        blocks.push(json!({
            "type": "section",
            "text": { "type": "mrkdwn", "text": clip(&text, SLACK_TEXT) },
        }));
        if let Some(link) = &item.link {
            blocks.push(json!({
                "type": "context",
                "elements": [{ "type": "mrkdwn", "text": format!("<{link}|Открыть в панели>") }],
            }));
        }
    }
    let fallback = match items {
        [one] => format!("{}: {}", one.title, first_line(&one.html)),
        many => format!("Уведомления панели: {}", many.len()),
    };
    json!({ "text": clip(&fallback, 300), "blocks": blocks })
}

pub fn letter(to: &str, channel: &str, items: &[Item]) -> RichLetter {
    let subject = match items {
        [one] => {
            let line = first_line(&one.html);
            clip(if line.is_empty() { &one.title } else { &line }, 120)
        }
        many => format!("Уведомления панели: {}", many.len()),
    };
    let mut text = String::new();
    let mut html = String::from(
        "<!doctype html><html><body style=\"font-family:-apple-system,'Segoe UI',Roboto,Arial,sans-serif;font-size:14px;line-height:1.5;color:#111\">",
    );
    for item in items {
        text.push_str(&item.title);
        text.push('\n');
        text.push_str(&super::plain(&item.html));
        text.push('\n');
        if let Some(link) = &item.link {
            text.push_str(link);
            text.push('\n');
        }
        text.push('\n');
        html.push_str(&format!(
            "<h3 style=\"margin:18px 0 4px;font-size:15px\">{}</h3><div>{}</div>",
            escape_html(&item.title),
            super::email(&item.html)
        ));
        if let Some(link) = &item.link {
            html.push_str(&format!(
                "<p style=\"margin:6px 0 0\"><a href=\"{}\">Открыть в панели</a></p>",
                escape_html(link)
            ));
        }
    }
    let footer = format!(
        "Канал «{channel}» модуля «Каналы уведомлений». Что присылать на этот адрес, меняется в панели: «Модули» → «Каналы уведомлений»."
    );
    text.push_str(&footer);
    html.push_str(&format!(
        "<p style=\"margin-top:24px;color:#777;font-size:12px\">{}</p></body></html>",
        escape_html(&footer)
    ));
    RichLetter {
        to: to.to_string(),
        subject,
        text,
        html,
        unsubscribe: None,
    }
}

pub fn webhook_data(item: &Item) -> Value {
    json!({
        "kind": item.kind.map(AlertKind::as_str),
        "title": item.title,
        "critical": item.critical(),
        "text": super::plain(&item.html),
        "html": item.html,
        "link": item.link,
        "created_at": item.at,
    })
}

pub fn chunks(kind: ChannelType, items: &[Item]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut size = 0;
    for (n, item) in items.iter().enumerate() {
        let weight = match kind {
            ChannelType::Discord => {
                item.title.chars().count().min(250)
                    + super::discord(&item.html).chars().count().min(DISCORD_TEXT)
            }
            _ => 0,
        };
        let full = match kind {
            ChannelType::Discord => {
                n - start >= DISCORD_EMBEDS || (n > start && size + weight > DISCORD_CHARS)
            }
            ChannelType::Slack => n - start >= SLACK_ITEMS,
            ChannelType::Email => n > start && (item.report() || items[start].report()),
            ChannelType::Webhook | ChannelType::Telegram => n > start,
        };
        if full {
            out.push(start..n);
            start = n;
            size = 0;
        }
        size += weight;
    }
    if start < items.len() {
        out.push(start..items.len());
    }
    out
}

fn service_name(kind: ChannelType) -> &'static str {
    match kind {
        ChannelType::Slack => "Slack",
        _ => "Discord",
    }
}

fn transport(err: &reqwest::Error, service: &str) -> Failure {
    if err.is_timeout() {
        Failure::retry(format!("{service} не ответил за 10 секунд"))
    } else if err.is_connect() {
        Failure::retry(format!("не удалось соединиться с {service}"))
    } else {
        Failure::retry(format!("запрос к {service} не прошёл"))
    }
}

fn wait_hint(response: &reqwest::Response) -> Option<Duration> {
    response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|seconds| Duration::milliseconds((seconds.clamp(1.0, 3_600.0) * 1000.0) as i64))
}

fn cut(text: &str) -> String {
    text.chars().take(ERROR_MAX).collect()
}

#[derive(Clone)]
pub struct Sender {
    services: Services,
    mail_base: Option<String>,
}

impl Sender {
    pub fn new(services: Services) -> Self {
        Sender {
            services,
            mail_base: None,
        }
    }

    pub fn with_mail_base(mut self, base: impl Into<String>) -> Self {
        self.mail_base = Some(base.into());
        self
    }

    fn enabled(&self) -> bool {
        self.services.modules().is_enabled(ModuleId::AlertChannels)
    }

    fn loopback(&self) -> bool {
        self.services.env().webhooks_loopback
    }

    fn http(&self, url: &Url) -> reqwest::Client {
        let builder = reqwest::Client::builder()
            .timeout(SEND_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        let local = self.loopback() && url.scheme() == "http";
        let proxy = if local {
            None
        } else {
            self.services
                .egress()
                .proxy_for(sn_egress::Route::Telegram, None)
        };
        sn_egress::build(builder, proxy.as_deref())
    }

    async fn post_hook(&self, kind: ChannelType, url: &Url, body: &Value) -> Result<(), Failure> {
        let service = service_name(kind);
        let response = self
            .http(url)
            .post(url.clone())
            .json(body)
            .send()
            .await
            .map_err(|err| transport(&err, service))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let after = wait_hint(&response);
        let code = status.as_u16();
        let text = response.text().await.unwrap_or_default();
        let detail = text.trim();
        Err(match code {
            429 => Failure {
                text: format!("{service} попросил подождать: слишком много сообщений подряд"),
                retry: true,
                after,
            },
            401 | 403 | 404 | 410 => Failure::stop(format!(
                "{service} ответил кодом {code}: вебхук удалён в {service} или адрес неверный"
            )),
            300..=399 => Failure::stop(format!(
                "{service} ответил перенаправлением (код {code}) — проверьте адрес вебхука"
            )),
            400..=499 if detail.is_empty() => {
                Failure::stop(format!("{service} не принял сообщение, код {code}"))
            }
            400..=499 => Failure::stop(format!(
                "{service} не принял сообщение, код {code}: {}",
                cut(detail)
            )),
            _ => Failure::retry(format!("{service} ответил кодом {code}")),
        })
    }

    async fn post_mail(&self, to: &str, channel: &str, items: &[Item]) -> Result<(), Failure> {
        let ops = self.services.mail();
        let ops = match &self.mail_base {
            Some(base) => ops.with_resend_base(base.clone()),
            None => ops,
        };
        match ops.deliver(&letter(to, channel, items)).await {
            Ok(()) => Ok(()),
            Err(Undelivered::Off(reason)) => {
                Err(Failure::retry(format!("письмо не ушло: {reason}")))
            }
            Err(Undelivered::Address(reason)) => {
                Err(Failure::stop(format!("письмо не ушло: {reason}")))
            }
            Err(Undelivered::Limited(wait)) => Err(Failure {
                text: "почтовый сервис попросил подождать".into(),
                retry: true,
                after: Duration::from_std(wait).ok(),
            }),
            Err(Undelivered::Failed(reason)) => {
                Err(Failure::retry(format!("письмо не ушло: {reason}")))
            }
        }
    }

    async fn post_webhook(&self, endpoint: i64, item: &Item) -> Result<(), Failure> {
        match Webhooks::new(&self.services)
            .post(endpoint, "alert", webhook_data(item))
            .await
        {
            Ok(checked) if checked.ok => Ok(()),
            Ok(checked) => Err(Failure {
                text: checked
                    .sent
                    .error
                    .unwrap_or_else(|| "адрес вебхука не принял уведомление".into()),
                retry: checked.sent.retry,
                after: None,
            }),
            Err(crate::error::ServiceError::NotFound(_)) => {
                Err(Failure::stop("адрес вебхука удалён в модуле «Вебхуки»"))
            }
            Err(crate::error::ServiceError::Module(_)) => {
                Err(Failure::retry("модуль «Вебхуки» выключен"))
            }
            Err(err) if err.code() == "webhooks.inactive" => {
                Err(Failure::stop("адрес вебхука выключен в модуле «Вебхуки»"))
            }
            Err(err) => Err(Failure::retry(err.to_string())),
        }
    }

    async fn target(&self, row: &ChannelRow) -> Result<Target, Failure> {
        let kind =
            ChannelType::parse(&row.kind).ok_or_else(|| Failure::stop("неизвестный тип канала"))?;
        match kind {
            ChannelType::Discord | ChannelType::Slack => {
                let mut conn = self
                    .services
                    .store()
                    .conn()
                    .await
                    .map_err(|err| Failure::retry(err.to_string()))?;
                let raw = read_secret(&mut conn, self.services.secrets(), &url_key(row.id))
                    .await
                    .ok()
                    .flatten()
                    .ok_or_else(|| {
                        Failure::stop(
                            "адрес не прочитан: проверьте, что SN_SECRET_KEY не менялся, или введите адрес заново",
                        )
                    })?;
                let url = super::check_url(kind, &raw, self.loopback()).map_err(Failure::stop)?;
                Ok(Target::Hook(kind, url))
            }
            ChannelType::Email => row
                .email
                .clone()
                .map(Target::Email)
                .ok_or_else(|| Failure::stop("у канала нет адреса почты")),
            ChannelType::Webhook => row
                .endpoint_id
                .map(Target::Webhook)
                .ok_or_else(|| Failure::stop("адрес вебхука удалён в модуле «Вебхуки»")),
            ChannelType::Telegram => {
                let mut conn = self
                    .services
                    .store()
                    .conn()
                    .await
                    .map_err(|err| Failure::retry(err.to_string()))?;
                read_secret(
                    &mut conn,
                    self.services.secrets(),
                    &telegram::token_key(row.id),
                )
                .await
                .ok()
                .flatten()
                .map(Target::Telegram)
                .ok_or_else(|| Failure::stop(telegram::NO_TOKEN))
            }
        }
    }

    pub async fn deliver_to(&self, row: &ChannelRow, items: &[Item]) -> Result<(), Failure> {
        let target = self.target(row).await?;
        match &target {
            Target::Hook(kind, url) => {
                let body = match kind {
                    ChannelType::Slack => slack_body(items),
                    _ => discord_body(items),
                };
                self.post_hook(*kind, url, &body).await
            }
            Target::Email(to) => self.post_mail(to, &row.name, items).await,
            Target::Webhook(endpoint) => {
                for item in items {
                    self.post_webhook(*endpoint, item).await?;
                }
                Ok(())
            }
            Target::Telegram(token) => {
                for item in items {
                    telegram::post(&self.services, row.id, token, item).await?;
                }
                Ok(())
            }
        }
    }

    pub async fn collect(&self, nodes_only: bool) -> ServiceResult<bool> {
        if !self.enabled() {
            return Ok(false);
        }
        let alerts = self.services.alerts();
        let config = alerts.config().await?;
        if config.chat_id.is_some() {
            return Ok(false);
        }
        let mut conn = self.services.store().conn().await?;
        if !store::any_active(&mut conn).await? {
            return Ok(false);
        }
        drop(conn);
        if nodes_only {
            alerts.collect_nodes().await?;
        } else {
            alerts.collect().await?;
        }
        Ok(true)
    }

    pub async fn round(&self) -> ServiceResult<usize> {
        if !self.enabled() {
            return Ok(0);
        }
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        store::expire(&mut conn, now - Duration::hours(STALE_HOURS)).await?;
        let channels = store::due_channels(&mut conn, now).await?;
        drop(conn);
        let mut sent = 0;
        for channel in channels {
            sent += self.channel_round(&channel, now).await?;
        }
        Ok(sent)
    }

    async fn channel_round(
        &self,
        channel: &ChannelRow,
        now: DateTime<Utc>,
    ) -> ServiceResult<usize> {
        let kind = ChannelType::parse(&channel.kind).unwrap_or(ChannelType::Webhook);
        let telegram = kind == ChannelType::Telegram;
        let mut conn = self.services.store().conn().await?;
        let mut limit = kind.batch();
        if telegram {
            let spent =
                store::sent_since(&mut conn, channel.id, now - Duration::seconds(60)).await?;
            limit = limit.min(telegram::PER_MINUTE - spent);
            if limit <= 0 {
                return Ok(0);
            }
        }
        let claimed = store::claim(
            &mut conn,
            channel.id,
            now,
            now + Duration::seconds(LEASE_SECONDS),
            limit,
        )
        .await?;
        drop(conn);
        if claimed.is_empty() {
            return Ok(0);
        }
        let base = public_base(&self.services);
        let items: Vec<Item> = claimed
            .iter()
            .map(|queued| Item::of(queued, base.as_deref()))
            .collect();
        let mut sent = 0;
        let mut stopped = false;
        for range in chunks(kind, &items) {
            let result = self.deliver_to(channel, &items[range.clone()]).await;
            let at = self.services.now();
            let mut tx = self.services.store().begin().await?;
            match result {
                Ok(()) => {
                    let ids: Vec<i64> = claimed[range.clone()].iter().map(|q| q.id).collect();
                    store::sent(&mut tx, &ids, at).await?;
                    store::note_ok(&mut tx, channel.id, at).await?;
                    sent += ids.len();
                }
                Err(failure) if telegram && failure.after.is_some() => {
                    let until = at + failure.after.unwrap_or_default();
                    let rest: Vec<i64> = claimed[range.start..].iter().map(|q| q.id).collect();
                    store::postpone(&mut tx, &rest, until).await?;
                    store::hold(&mut tx, channel.id, until).await?;
                    store::note_failure(&mut tx, channel.id, at, &failure.text).await?;
                    stopped = true;
                }
                Err(failure) => {
                    let shared = telegram && failure.retry;
                    let hit = if shared {
                        range.start..claimed.len()
                    } else {
                        range.clone()
                    };
                    for queued in &claimed[hit] {
                        let attempts = queued.attempts.saturating_add(1);
                        let done = u32::try_from(attempts).unwrap_or(u32::MAX);
                        let delay = retry_delay(done)
                            .filter(|_| failure.retry && done < MAX_ATTEMPTS)
                            .map(|delay| failure.after.map_or(delay, |after| after.max(delay)));
                        match delay {
                            Some(delay) => {
                                store::retry(
                                    &mut tx,
                                    queued.id,
                                    attempts,
                                    at + delay,
                                    &failure.text,
                                )
                                .await?;
                            }
                            None => {
                                store::failed(&mut tx, queued.id, attempts, &failure.text).await?;
                            }
                        }
                    }
                    store::note_failure(&mut tx, channel.id, at, &failure.text).await?;
                    stopped = shared;
                }
            }
            tx.commit().await?;
            if stopped {
                break;
            }
        }
        Ok(sent)
    }

    pub async fn cleanup(&self) -> ServiceResult<u64> {
        let mut conn = self.services.store().conn().await?;
        store::cleanup(&mut conn, self.services.now() - Duration::days(KEEP_DAYS)).await
    }

    pub async fn run(self, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        let mut tick = interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut ticks: u32 = 0;
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tick.tick() => {}
            }
            ticks = ticks.wrapping_add(1);
            if !self.enabled() || self.services.pause_gate().is_paused() {
                continue;
            }
            let collected = if ticks.is_multiple_of(SWEEP_TICKS) {
                self.collect(false).await
            } else if ticks.is_multiple_of(NODES_TICKS) {
                self.collect(true).await
            } else {
                Ok(false)
            };
            if let Err(err) = collected {
                tracing::warn!(error = %err, "уведомления для каналов не собраны");
            }
            if let Err(err) = self.round().await {
                tracing::warn!(error = %err, "уведомления в каналы не отправлены");
            }
            if ticks.is_multiple_of(CLEANUP_TICKS)
                && let Err(err) = self.cleanup().await
            {
                tracing::warn!(error = %err, "старые уведомления каналов не удалены");
            }
        }
    }
}
