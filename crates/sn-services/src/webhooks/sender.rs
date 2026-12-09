use super::store::{self, Claimed, Health, Outcome};
use super::{AUTO_OFF_AFTER_HOURS, AUTO_OFF_STREAK, STALE_HOURS, check_url, secret_key};
use crate::Actor;
use crate::error::ServiceResult;
use crate::ext_modules::address;
use crate::ext_modules::delivery::retry_delay;
use crate::ext_modules::signing;
use crate::services::Services;
use crate::settings::read_secret;
use chrono::{DateTime, Duration, Utc};
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;
use sn_domain::module::ModuleId;
use sn_store::Db;
use std::collections::HashMap;
use std::error::Error;
use std::future::Future;
use std::net::IpAddr;
use std::time::Instant;
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval};

pub const PING: &str = "ping";
const BATCH: i64 = 20;
const IN_FLIGHT: usize = 4;
const LEASE_SECONDS: i64 = 120;
const RESPONSE_MAX: usize = 1000;
const ERROR_MAX: usize = 300;
pub const KEEP_DAYS: i64 = 14;
const TICK: std::time::Duration = std::time::Duration::from_secs(1);
const CLEANUP_EVERY: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub kind: String,
    pub occurred_at: DateTime<Utc>,
    pub data: Value,
}

impl Message {
    pub fn of(delivery: &Claimed) -> Self {
        let mut data = delivery.payload.clone();
        if let Value::Object(map) = &mut data {
            map.remove("type");
        }
        Message {
            id: format!("evt_{}", delivery.event_id),
            kind: delivery.kind.clone(),
            occurred_at: delivery.occurred_at,
            data,
        }
    }

    pub fn body(&self) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "id": self.id,
            "type": self.kind,
            "occurred_at": self.occurred_at,
            "data": self.data,
        }))
        .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Sent {
    pub http_status: Option<u16>,
    pub duration_ms: u32,
    pub error: Option<String>,
    pub response: Option<String>,
    #[serde(skip)]
    pub retry: bool,
}

impl Sent {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }

    fn failed(message: impl Into<String>) -> Self {
        Sent {
            http_status: None,
            duration_ms: 0,
            error: Some(cut(&message.into(), ERROR_MAX)),
            response: None,
            retry: true,
        }
    }

    fn refused(message: impl Into<String>) -> Self {
        Sent {
            retry: false,
            ..Sent::failed(message)
        }
    }
}

fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

pub fn blocked_text(ip: IpAddr) -> String {
    if address::is_loopback(ip) {
        "адрес на этом же сервере закрыт: вебхуки уходят только во внешнюю сеть".into()
    } else {
        format!("адрес {ip} — из внутренней сети, такие адреса запрещены")
    }
}

fn not_found(err: &(dyn Error + 'static)) -> bool {
    let mut current: Option<&(dyn Error + 'static)> = Some(err);
    while let Some(e) = current {
        if e.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
        {
            return true;
        }
        current = e.source();
    }
    false
}

fn transport(err: &reqwest::Error) -> String {
    if let Some(blocked) = address::blocked_in(err) {
        return blocked_text(blocked.0);
    }
    if err.is_timeout() {
        "адрес не ответил за 10 секунд".into()
    } else if not_found(err) {
        "домен адреса не найден".into()
    } else if err.is_connect() {
        "не удалось соединиться с адресом".into()
    } else {
        "запрос не прошёл".into()
    }
}

async fn excerpt(mut response: reqwest::Response) -> Option<String> {
    let mut buffer: Vec<u8> = Vec::new();
    while buffer.len() < RESPONSE_MAX {
        match response.chunk().await {
            Ok(Some(chunk)) => buffer.extend_from_slice(&chunk),
            _ => break,
        }
    }
    buffer.truncate(RESPONSE_MAX);
    let text = String::from_utf8_lossy(&buffer).trim().to_string();
    (!text.is_empty()).then(|| cut(&text, RESPONSE_MAX))
}

fn elapsed(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

pub async fn send(
    url: &str,
    key: &[u8],
    message: &Message,
    loopback: bool,
    now: DateTime<Utc>,
) -> Sent {
    let url = match check_url(url, loopback) {
        Ok(url) => url,
        Err(text) => return Sent::refused(text),
    };
    let timestamp = now.timestamp();
    let body = message.body();
    let Some(signature) = signing::signature(key, &message.id, timestamp, &body) else {
        return Sent::failed("ключ подписи не прочитан");
    };
    let started = Instant::now();
    let result = address::client(loopback)
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .header("webhook-id", &message.id)
        .header("webhook-timestamp", timestamp.to_string())
        .header("webhook-signature", signature)
        .body(body)
        .send()
        .await;
    let response = match result {
        Ok(response) => response,
        Err(err) => {
            return Sent {
                duration_ms: elapsed(started),
                ..Sent::failed(transport(&err))
            };
        }
    };
    let status = response.status();
    let text = excerpt(response).await;
    let error = if status.is_success() {
        None
    } else if status.is_redirection() {
        Some(format!(
            "адрес ответил перенаправлением (код {}) — перенаправления не выполняются",
            status.as_u16()
        ))
    } else {
        Some(format!("адрес ответил кодом {}", status.as_u16()))
    };
    Sent {
        http_status: Some(status.as_u16()),
        duration_ms: elapsed(started),
        error,
        response: text,
        retry: true,
    }
}

pub fn outcome(attempts: u32, sent: Sent, now: DateTime<Utc>) -> Outcome {
    let (status, next_attempt_at) = if sent.ok() {
        ("done", None)
    } else {
        match retry_delay(attempts).filter(|_| sent.retry) {
            Some(delay) => ("pending", Some(now + delay)),
            None => ("failed", None),
        }
    };
    Outcome {
        status,
        attempts,
        next_attempt_at,
        http_status: sent.http_status,
        duration_ms: sent.duration_ms,
        error: sent.error,
        response: sent.response,
    }
}

pub fn health(results: &[Sent]) -> Option<Health> {
    let last = results.last()?;
    let succeeded = results.iter().any(Sent::ok);
    let tail = results.iter().rev().take_while(|s| !s.ok()).count();
    Some(Health {
        succeeded,
        tail: i32::try_from(tail).unwrap_or(i32::MAX),
        status: last.http_status,
        error: last.error.clone(),
    })
}

pub(super) struct Target {
    pub url: String,
    pub key: Option<Vec<u8>>,
    pub active: bool,
}

pub(super) async fn target(services: &Services, endpoint: i64) -> ServiceResult<Option<Target>> {
    let mut conn = services.store().conn().await?;
    let Some(row) = store::get(&mut conn, endpoint).await? else {
        return Ok(None);
    };
    let secret = read_secret(&mut conn, services.secrets(), &secret_key(endpoint)).await?;
    Ok(Some(Target {
        url: row.url,
        key: secret.as_deref().and_then(signing::key),
        active: row.active,
    }))
}

#[derive(Clone)]
pub struct Sender {
    services: Services,
}

impl Sender {
    pub fn new(services: Services) -> Self {
        Sender { services }
    }

    fn enabled(&self) -> bool {
        self.services.modules().is_enabled(ModuleId::Webhooks)
    }

    pub async fn deliver_endpoint(&self, endpoint: i64) -> ServiceResult<usize> {
        if !self.enabled() {
            return Ok(0);
        }
        let Some(target) = target(&self.services, endpoint).await? else {
            return Ok(0);
        };
        if !target.active {
            return Ok(0);
        }
        let now = self.services.now();
        let batch = {
            let mut conn = self.services.store().conn().await?;
            store::claim(
                &mut conn,
                endpoint,
                now,
                now + Duration::seconds(LEASE_SECONDS),
                BATCH,
            )
            .await?
        };
        if batch.is_empty() {
            return Ok(0);
        }
        let count = batch.len();
        let stale_before = now - Duration::hours(STALE_HOURS);
        let (stale, ready): (Vec<Claimed>, Vec<Claimed>) = batch
            .into_iter()
            .partition(|d| d.attempts == 0 && d.occurred_at < stale_before);
        let loopback = self.services.env().webhooks_loopback;
        let mut results: Vec<(Claimed, Sent)> = match target.key {
            None => ready
                .into_iter()
                .map(|d| {
                    (
                        d,
                        Sent::failed(
                            "ключ подписи не прочитан: проверьте, что SN_SECRET_KEY не менялся",
                        ),
                    )
                })
                .collect(),
            Some(key) => {
                let mut pending = ready.into_iter();
                let mut set = JoinSet::new();
                let mut results = Vec::with_capacity(count);
                let spawn = |set: &mut JoinSet<(Claimed, Sent)>, delivery: Claimed| {
                    let url = target.url.clone();
                    let key = key.clone();
                    set.spawn(async move {
                        let sent = send(&url, &key, &Message::of(&delivery), loopback, now).await;
                        (delivery, sent)
                    });
                };
                for delivery in pending.by_ref().take(IN_FLIGHT) {
                    spawn(&mut set, delivery);
                }
                while let Some(joined) = set.join_next().await {
                    match joined {
                        Ok(pair) => results.push(pair),
                        Err(err) => {
                            tracing::error!(endpoint, error = %err, "отправка вебхука упала")
                        }
                    }
                    if let Some(delivery) = pending.next() {
                        spawn(&mut set, delivery);
                    }
                }
                results
            }
        };
        results.sort_by_key(|(delivery, _)| delivery.id);
        let at = self.services.now();
        let mut conn = self.services.store().conn().await?;
        for delivery in stale {
            let skipped = Outcome {
                status: "skipped",
                attempts: delivery.attempts,
                next_attempt_at: None,
                http_status: None,
                duration_ms: 0,
                error: Some(
                    "событию больше суток: вебхуки были выключены, оно не отправлено".into(),
                ),
                response: None,
            };
            store::record(&mut conn, endpoint, delivery.id, at, &skipped).await?;
        }
        let sent: Vec<Sent> = results.iter().map(|(_, sent)| sent.clone()).collect();
        for (delivery, sent) in results {
            let attempts = delivery.attempts.saturating_add(1);
            if !sent.ok() {
                tracing::warn!(
                    endpoint,
                    delivery = delivery.id,
                    kind = delivery.kind.as_str(),
                    attempts,
                    error = sent.error.as_deref().unwrap_or_default(),
                    "адрес вебхука не принял событие"
                );
            }
            store::record(
                &mut conn,
                endpoint,
                delivery.id,
                at,
                &outcome(attempts, sent, at),
            )
            .await?;
        }
        if let Some(health) = health(&sent) {
            store::note_health(&mut conn, endpoint, at, &health).await?;
            if !health.succeeded {
                self.maybe_turn_off(endpoint, at).await?;
            }
        }
        Ok(count)
    }

    async fn maybe_turn_off(&self, endpoint: i64, at: DateTime<Utc>) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        let Some(row) = store::auto_disable(
            &mut tx,
            endpoint,
            at,
            AUTO_OFF_STREAK,
            at - Duration::hours(AUTO_OFF_AFTER_HOURS),
        )
        .await?
        else {
            tx.rollback().await?;
            return Ok(());
        };
        let skipped =
            store::skip_pending(&mut tx, endpoint, "адрес выключен после серии ошибок").await?;
        tx.audit()
            .record(&Actor::System.audit(
                "webhooks.auto_disabled",
                "webhook_endpoint",
                Some(endpoint),
                serde_json::json!({
                    "name": row.name,
                    "failures": row.failure_streak,
                    "last_error": row.last_error,
                    "skipped": skipped,
                }),
            ))
            .await?;
        tx.commit().await?;
        tracing::warn!(
            endpoint,
            failures = row.failure_streak,
            "адрес вебхука выключен после серии ошибок"
        );
        Ok(())
    }

    pub async fn round(&self) -> ServiceResult<usize> {
        if !self.enabled() {
            return Ok(0);
        }
        let mut sent = 0;
        for endpoint in self.due().await? {
            sent += self.deliver_endpoint(endpoint).await?;
        }
        Ok(sent)
    }

    pub async fn cleanup(&self) -> ServiceResult<u64> {
        let mut conn = self.services.store().conn().await?;
        store::cleanup(&mut conn, self.services.now() - Duration::days(KEEP_DAYS)).await
    }

    async fn due(&self) -> ServiceResult<Vec<i64>> {
        let mut conn = self.services.store().conn().await?;
        store::due_endpoints(&mut conn, self.services.now()).await
    }

    pub async fn run(self, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        let mut tick = interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut cleanup = interval(CLEANUP_EVERY);
        cleanup.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut tasks: JoinSet<()> = JoinSet::new();
        let mut busy: HashMap<tokio::task::Id, i64> = HashMap::new();
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                Some(done) = tasks.join_next_with_id(), if !tasks.is_empty() => {
                    let id = match done {
                        Ok((id, ())) => id,
                        Err(err) => {
                            tracing::error!(error = %err, "доставка вебхука упала");
                            err.id()
                        }
                    };
                    busy.remove(&id);
                }
                _ = cleanup.tick() => {
                    if !self.enabled() {
                        continue;
                    }
                    if let Err(err) = self.cleanup().await {
                        tracing::warn!(error = %err, "старые доставки вебхуков не удалены");
                    }
                }
                _ = tick.tick() => {
                    if !self.enabled() || self.services.pause_gate().is_paused() {
                        continue;
                    }
                    let due = match self.due().await {
                        Ok(due) => due,
                        Err(err) => {
                            tracing::warn!(error = %err, "очередь вебхуков недоступна");
                            continue;
                        }
                    };
                    for endpoint in due {
                        if busy.values().any(|e| *e == endpoint) {
                            continue;
                        }
                        let this = self.clone();
                        let handle = tasks.spawn(async move {
                            if let Err(err) = this.deliver_endpoint(endpoint).await {
                                tracing::warn!(endpoint, error = %err, "события на адрес вебхука не отправлены");
                            }
                        });
                        busy.insert(handle.id(), endpoint);
                    }
                }
            }
        }
        tasks.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(status: Option<u16>, error: Option<&str>) -> Sent {
        Sent {
            http_status: status,
            duration_ms: 5,
            error: error.map(str::to_string),
            response: None,
            retry: true,
        }
    }

    #[test]
    fn серия_ошибок_считается_с_хвоста_после_последнего_успеха() {
        assert_eq!(health(&[]), None);
        let mixed = health(&[
            sent(Some(500), Some("адрес ответил кодом 500")),
            sent(Some(200), None),
            sent(Some(502), Some("адрес ответил кодом 502")),
            sent(None, Some("адрес не ответил за 10 секунд")),
        ])
        .unwrap();
        assert!(mixed.succeeded);
        assert_eq!(mixed.tail, 2);
        assert_eq!(mixed.status, None);
        assert_eq!(
            mixed.error.as_deref(),
            Some("адрес не ответил за 10 секунд")
        );
        let bad = health(&[sent(Some(500), Some("x")), sent(Some(503), Some("y"))]).unwrap();
        assert!(!bad.succeeded);
        assert_eq!(bad.tail, 2);
        let good = health(&[sent(Some(500), Some("x")), sent(Some(204), None)]).unwrap();
        assert!(good.succeeded);
        assert_eq!(good.tail, 0);
    }

    #[test]
    fn повторы_как_у_внешних_модулей_и_без_повтора_для_отказа() {
        let now = Utc::now();
        let first = outcome(1, sent(Some(500), Some("x")), now);
        assert_eq!(first.status, "pending");
        assert_eq!(first.next_attempt_at, Some(now + Duration::seconds(30)));
        let last = outcome(8, sent(Some(500), Some("x")), now);
        assert_eq!(last.status, "failed");
        assert_eq!(last.next_attempt_at, None);
        let refused = outcome(1, Sent::refused("адрес 10.0.0.5 — из внутренней сети"), now);
        assert_eq!(refused.status, "failed");
        let done = outcome(3, sent(Some(200), None), now);
        assert_eq!(done.status, "done");
        assert_eq!(done.attempts, 3);
    }

    #[test]
    fn тело_без_поля_type_внутри_данных() {
        let delivery = Claimed {
            id: 9,
            event_id: 41,
            kind: "payment_paid".into(),
            payload: serde_json::json!({"type": "payment_paid", "payment_id": 5}),
            occurred_at: Utc::now(),
            attempts: 0,
        };
        let message = Message::of(&delivery);
        assert_eq!(message.id, "evt_41");
        let body: Value = serde_json::from_slice(&message.body()).unwrap();
        assert_eq!(body["type"], "payment_paid");
        assert_eq!(body["data"], serde_json::json!({"payment_id": 5}));
        assert!(body.get("module").is_none());
    }
}
