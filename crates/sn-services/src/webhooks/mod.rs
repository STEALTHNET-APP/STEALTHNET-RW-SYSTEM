mod sender;
pub mod store;
#[cfg(test)]
mod tests;

pub use sender::{KEEP_DAYS, Message, PING, Sender, Sent, blocked_text, send};
pub use store::{AttemptRow, DeliveryRow, Endpoint};

use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::ext_modules::address;
use crate::ext_modules::delivery::{MAX_ATTEMPTS, retry_delay};
use crate::ext_modules::manifest::{EVENTS, event_info, permission_title};
use crate::ext_modules::signing;
use crate::services::Services;
use crate::settings::{read_secret, write_secret};
use rand::RngCore;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sn_domain::access::AdminPrincipal;
use sn_domain::module::ModuleId;
use sn_modules::ModuleError;
use sn_store::Db;
use std::net::{IpAddr, Ipv4Addr};

pub const ENDPOINTS_MAX: i64 = 20;
pub const NAME_MAX: usize = 80;
pub const AUTO_OFF_STREAK: i32 = 10;
pub const AUTO_OFF_AFTER_HOURS: i64 = 24;
pub const STALE_HOURS: i64 = 24;
pub const JOURNAL_PAGE: i64 = 50;

const OTHER_GROUP: &str = "Другое";
const GROUPS: [(&str, &[&str]); 4] = [
    (
        "Клиенты",
        &[
            "client_registered",
            "client_blocked",
            "client_unblocked",
            "client_telegram_linked",
        ],
    ),
    (
        "Деньги",
        &[
            "payment_paid",
            "payment_refunded",
            "order_fulfilled",
            "balance_changed",
        ],
    ),
    (
        "Подписки",
        &[
            "subscription_created",
            "subscription_renewed",
            "tariff_changed",
            "subscription_status_changed",
            "subscription_changed",
            "subscription_ended",
        ],
    ),
    ("Поддержка", &["ticket_opened", "ticket_answered"]),
];

pub fn secret_key(endpoint: i64) -> String {
    format!("webhooks.{endpoint}.signing")
}

pub fn group_of(kind: &str) -> &'static str {
    GROUPS
        .iter()
        .find(|(_, kinds)| kinds.contains(&kind))
        .map_or(OTHER_GROUP, |(group, _)| group)
}

fn host_ip(url: &Url) -> Option<IpAddr> {
    url.host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .ok()
}

pub fn check_url(raw: &str, loopback: bool) -> Result<Url, String> {
    let raw = raw.trim();
    if let Ok(url) = Url::parse(raw) {
        if url.scheme() == "http" && !loopback {
            return Err("адрес должен начинаться с https://".into());
        }
        if let Some(ip) = host_ip(&url)
            && (!address::allowed(ip) || (address::is_loopback(ip) && !loopback))
        {
            return Err(blocked_text(ip));
        }
    }
    let url = address::check(raw)?;
    if !loopback && address::on_this_server(&url) {
        return Err(blocked_text(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }
    Ok(url)
}

pub fn key_hint(secret: &str) -> String {
    let tail: String = {
        let chars: Vec<char> = secret.trim_end_matches('=').chars().collect();
        chars[chars.len().saturating_sub(4)..].iter().collect()
    };
    format!("{}…{tail}", signing::SECRET_PREFIX)
}

fn host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventChoice {
    pub kind: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub group: &'static str,
    pub allowed: bool,
    pub permission: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rules {
    pub endpoints_max: i64,
    pub attempts: u32,
    pub retry_seconds: Vec<i64>,
    pub auto_off_streak: i32,
    pub auto_off_hours: i64,
    pub keep_days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overview {
    pub endpoints: Vec<Endpoint>,
    pub events: Vec<EventChoice>,
    pub rules: Rules,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EndpointInput {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Created {
    pub endpoint: Endpoint,
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Secret {
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub ok: bool,
    #[serde(flatten)]
    pub sent: Sent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeliveryView {
    #[serde(flatten)]
    pub row: DeliveryRow,
    pub title: String,
    pub max_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Journal {
    pub items: Vec<DeliveryView>,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeliveryDetails {
    pub delivery: DeliveryView,
    pub body: Option<Value>,
    pub hidden: Option<String>,
    pub attempts: Vec<AttemptRow>,
}

fn view(row: DeliveryRow) -> DeliveryView {
    let title = event_info(&row.kind)
        .map(|e| e.title.to_string())
        .unwrap_or_else(|| row.kind.clone());
    DeliveryView {
        row,
        title,
        max_attempts: MAX_ATTEMPTS,
    }
}

fn invalid(message: impl Into<String>) -> ServiceError {
    ServiceError::rejected("validation.invalid_value", sentence(&message.into()))
}

pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn only_sessions(actor: &AdminPrincipal) -> ServiceResult<()> {
    if actor.api_key.is_some() {
        return Err(ServiceError::rejected(
            "auth.session_required",
            "ключ подписи вебхука выдаётся только при входе в админку, а не по ключу API",
        ));
    }
    Ok(())
}

fn clean_name(raw: &str) -> ServiceResult<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(invalid("впишите название адреса"));
    }
    if name.chars().count() > NAME_MAX {
        return Err(invalid(format!("название не длиннее {NAME_MAX} символов")));
    }
    Ok(name.to_string())
}

fn chosen_events(
    actor: &AdminPrincipal,
    requested: &[String],
    before: &[String],
) -> ServiceResult<Vec<String>> {
    for kind in requested {
        if event_info(kind).is_none() {
            return Err(invalid(format!("неизвестное событие «{kind}»")));
        }
    }
    let mut out = Vec::new();
    for event in EVENTS {
        let wanted = requested.iter().any(|k| k == event.kind);
        let had = before.iter().any(|k| k == event.kind);
        if actor.can(event.needs) {
            if wanted {
                out.push(event.kind.to_string());
            }
        } else if wanted && !had {
            return Err(ServiceError::rejected(
                "auth.forbidden",
                format!(
                    "событие «{}» требует права «{}»",
                    event.title,
                    permission_title(event.needs)
                ),
            ));
        } else if had {
            out.push(event.kind.to_string());
        }
    }
    if out.is_empty() {
        return Err(invalid("отметьте хотя бы одно событие"));
    }
    Ok(out)
}

pub struct Webhooks {
    services: Services,
}

impl Webhooks {
    pub fn new(services: &Services) -> Self {
        Webhooks {
            services: services.clone(),
        }
    }

    fn ensure_enabled(&self) -> ServiceResult<()> {
        if self.services.modules().is_enabled(ModuleId::Webhooks) {
            Ok(())
        } else {
            Err(ServiceError::Module(ModuleError::Disabled(
                ModuleId::Webhooks,
            )))
        }
    }

    fn loopback(&self) -> bool {
        self.services.env().webhooks_loopback
    }

    async fn hinted(&self, db: &mut impl Db, mut endpoint: Endpoint) -> ServiceResult<Endpoint> {
        endpoint.key_hint = read_secret(db, self.services.secrets(), &secret_key(endpoint.id))
            .await?
            .map(|secret| key_hint(&secret));
        Ok(endpoint)
    }

    pub fn events(actor: &AdminPrincipal) -> Vec<EventChoice> {
        EVENTS
            .iter()
            .map(|e| EventChoice {
                kind: e.kind,
                title: e.title,
                about: e.about,
                group: group_of(e.kind),
                allowed: actor.can(e.needs),
                permission: permission_title(e.needs),
            })
            .collect()
    }

    pub async fn overview(&self, actor: &AdminPrincipal) -> ServiceResult<Overview> {
        self.ensure_enabled()?;
        let mut conn = self.services.store().conn().await?;
        let mut endpoints = Vec::new();
        for endpoint in store::list(&mut conn).await? {
            endpoints.push(self.hinted(&mut conn, endpoint).await?);
        }
        Ok(Overview {
            endpoints,
            events: Self::events(actor),
            rules: Rules {
                endpoints_max: ENDPOINTS_MAX,
                attempts: MAX_ATTEMPTS,
                retry_seconds: (1..MAX_ATTEMPTS)
                    .filter_map(retry_delay)
                    .map(|d| d.num_seconds())
                    .collect(),
                auto_off_streak: AUTO_OFF_STREAK,
                auto_off_hours: AUTO_OFF_AFTER_HOURS,
                keep_days: KEEP_DAYS,
            },
        })
    }

    async fn endpoint(&self, id: i64) -> ServiceResult<Endpoint> {
        let mut conn = self.services.store().conn().await?;
        store::get(&mut conn, id)
            .await?
            .ok_or(ServiceError::NotFound("адрес вебхука"))
    }

    pub async fn create(
        &self,
        actor: &AdminPrincipal,
        input: &EndpointInput,
    ) -> ServiceResult<Created> {
        self.ensure_enabled()?;
        only_sessions(actor)?;
        let name = clean_name(&input.name)?;
        let url = check_url(&input.url, self.loopback()).map_err(invalid)?;
        let events = chosen_events(actor, &input.events, &[])?;
        let secret = signing::new_secret();
        let mut tx = self.services.store().begin().await?;
        if store::count(&mut tx).await? >= ENDPOINTS_MAX {
            return Err(invalid(format!("адресов не больше {ENDPOINTS_MAX}")));
        }
        let id = store::insert(&mut tx, &name, url.as_str(), &events, actor.admin_id).await?;
        write_secret(
            &mut tx,
            self.services.secrets(),
            &secret_key(id),
            Some(&secret),
            Some(actor.admin_id),
        )
        .await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "webhooks.created",
                "webhook_endpoint",
                Some(id),
                serde_json::json!({
                    "name": name,
                    "host": host(url.as_str()),
                    "events": events,
                }),
            ))
            .await?;
        let mut endpoint = store::get(&mut tx, id)
            .await?
            .ok_or(ServiceError::NotFound("адрес вебхука"))?;
        tx.commit().await?;
        endpoint.key_hint = Some(key_hint(&secret));
        Ok(Created { endpoint, secret })
    }

    pub async fn update(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        input: &EndpointInput,
    ) -> ServiceResult<Endpoint> {
        self.ensure_enabled()?;
        let before = self.endpoint(id).await?;
        let name = clean_name(&input.name)?;
        let url = check_url(&input.url, self.loopback()).map_err(invalid)?;
        let events = chosen_events(actor, &input.events, &before.events)?;
        let mut changed = Vec::new();
        if name != before.name {
            changed.push("name");
        }
        if url.as_str() != before.url {
            changed.push("url");
        }
        if events != before.events {
            changed.push("events");
        }
        if changed.is_empty() {
            let mut conn = self.services.store().conn().await?;
            return self.hinted(&mut conn, before).await;
        }
        let mut tx = self.services.store().begin().await?;
        if !store::update(&mut tx, id, &name, url.as_str(), &events, actor.admin_id).await? {
            return Err(ServiceError::NotFound("адрес вебхука"));
        }
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "webhooks.updated",
                "webhook_endpoint",
                Some(id),
                serde_json::json!({
                    "name": name,
                    "host": host(url.as_str()),
                    "events": events,
                    "changed": changed,
                }),
            ))
            .await?;
        let endpoint = store::get(&mut tx, id)
            .await?
            .ok_or(ServiceError::NotFound("адрес вебхука"))?;
        let endpoint = self.hinted(&mut tx, endpoint).await?;
        tx.commit().await?;
        Ok(endpoint)
    }

    pub async fn set_active(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        active: bool,
    ) -> ServiceResult<Endpoint> {
        self.ensure_enabled()?;
        let before = self.endpoint(id).await?;
        let mut tx = self.services.store().begin().await?;
        let changed = if active {
            store::enable(&mut tx, id, actor.admin_id).await?
        } else {
            let done = store::disable(&mut tx, id, self.services.now(), actor.admin_id).await?;
            if done {
                store::skip_pending(&mut tx, id, "адрес выключен вручную").await?;
            }
            done
        };
        if changed {
            tx.audit()
                .record(&Actor::Admin(actor.admin_id).audit(
                    if active {
                        "webhooks.enabled"
                    } else {
                        "webhooks.disabled"
                    },
                    "webhook_endpoint",
                    Some(id),
                    serde_json::json!({ "name": before.name, "host": host(&before.url) }),
                ))
                .await?;
        }
        let endpoint = store::get(&mut tx, id)
            .await?
            .ok_or(ServiceError::NotFound("адрес вебхука"))?;
        let endpoint = self.hinted(&mut tx, endpoint).await?;
        tx.commit().await?;
        Ok(endpoint)
    }

    pub async fn rotate_secret(&self, actor: &AdminPrincipal, id: i64) -> ServiceResult<Secret> {
        self.ensure_enabled()?;
        only_sessions(actor)?;
        let before = self.endpoint(id).await?;
        let secret = signing::new_secret();
        let mut tx = self.services.store().begin().await?;
        write_secret(
            &mut tx,
            self.services.secrets(),
            &secret_key(id),
            Some(&secret),
            Some(actor.admin_id),
        )
        .await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "webhooks.secret_rotated",
                "webhook_endpoint",
                Some(id),
                serde_json::json!({ "name": before.name, "host": host(&before.url) }),
            ))
            .await?;
        tx.commit().await?;
        Ok(Secret { secret })
    }

    pub async fn delete(&self, actor: &AdminPrincipal, id: i64) -> ServiceResult<()> {
        self.ensure_enabled()?;
        let before = self.endpoint(id).await?;
        let mut tx = self.services.store().begin().await?;
        if !store::delete(&mut tx, id).await? {
            return Err(ServiceError::NotFound("адрес вебхука"));
        }
        write_secret(
            &mut tx,
            self.services.secrets(),
            &secret_key(id),
            None,
            Some(actor.admin_id),
        )
        .await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "webhooks.deleted",
                "webhook_endpoint",
                Some(id),
                serde_json::json!({ "name": before.name, "host": host(&before.url) }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn fire(
        &self,
        id: i64,
        prefix: &str,
        kind: &str,
        data: Value,
        only_active: bool,
    ) -> ServiceResult<Checked> {
        self.ensure_enabled()?;
        let Some(target) = sender::target(&self.services, id).await? else {
            return Err(ServiceError::NotFound("адрес вебхука"));
        };
        if only_active && !target.active {
            return Err(ServiceError::rejected(
                "webhooks.inactive",
                "адрес вебхука выключен",
            ));
        }
        let Some(key) = target.key else {
            return Err(ServiceError::rejected(
                "webhooks.no_secret",
                "ключ подписи не прочитан: проверьте, что SN_SECRET_KEY не менялся, или выпустите новый ключ",
            ));
        };
        let mut raw = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut raw);
        let now = self.services.now();
        let message = Message {
            id: format!("{prefix}{}", hex::encode(raw)),
            kind: kind.to_string(),
            occurred_at: now,
            data,
        };
        let sent = send(&target.url, &key, &message, self.loopback(), now).await;
        Ok(Checked {
            ok: sent.ok(),
            sent,
        })
    }

    pub async fn test(&self, id: i64) -> ServiceResult<Checked> {
        self.fire(
            id,
            "msg_test_",
            PING,
            serde_json::json!({ "message": "Проверка вебхука из панели" }),
            false,
        )
        .await
    }

    pub async fn post(&self, id: i64, kind: &str, data: Value) -> ServiceResult<Checked> {
        self.fire(id, "msg_", kind, data, true).await
    }

    pub async fn journal(
        &self,
        id: i64,
        only_failed: bool,
        before: Option<i64>,
    ) -> ServiceResult<Journal> {
        self.ensure_enabled()?;
        self.endpoint(id).await?;
        let mut conn = self.services.store().conn().await?;
        let mut rows = store::journal(&mut conn, id, only_failed, before, JOURNAL_PAGE + 1).await?;
        let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > JOURNAL_PAGE;
        rows.truncate(usize::try_from(JOURNAL_PAGE).unwrap_or(usize::MAX));
        Ok(Journal {
            items: rows.into_iter().map(view).collect(),
            more,
        })
    }

    pub async fn delivery(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        delivery: i64,
    ) -> ServiceResult<DeliveryDetails> {
        self.ensure_enabled()?;
        let mut conn = self.services.store().conn().await?;
        let (row, payload) = store::delivery(&mut conn, id, delivery)
            .await?
            .ok_or(ServiceError::NotFound("доставка вебхука"))?;
        let attempts = store::attempts(&mut conn, delivery).await?;
        let needs = event_info(&row.kind).map(|e| e.needs);
        let (body, hidden) = match needs {
            Some(needs) if !actor.can(needs) => (
                None,
                Some(format!(
                    "данные события видны с правом «{}»",
                    permission_title(needs)
                )),
            ),
            _ => {
                let message = Message::of(&store::Claimed {
                    id: row.id,
                    event_id: row.event_id,
                    kind: row.kind.clone(),
                    payload,
                    occurred_at: row.occurred_at,
                    attempts: 0,
                });
                (serde_json::from_slice(&message.body()).ok(), None)
            }
        };
        Ok(DeliveryDetails {
            delivery: view(row),
            body,
            hidden,
            attempts,
        })
    }

    pub async fn redeliver(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        delivery: i64,
    ) -> ServiceResult<DeliveryView> {
        self.ensure_enabled()?;
        let endpoint = self.endpoint(id).await?;
        if !endpoint.active {
            return Err(ServiceError::rejected(
                "webhooks.inactive",
                "адрес выключен: включите его, чтобы повторить доставку",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        if !store::retry(&mut tx, id, delivery).await? {
            return Err(ServiceError::rejected(
                "webhooks.not_retryable",
                "эта доставка ещё в очереди",
            ));
        }
        let (row, _) = store::delivery(&mut tx, id, delivery)
            .await?
            .ok_or(ServiceError::NotFound("доставка вебхука"))?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "webhooks.redelivered",
                "webhook_endpoint",
                Some(id),
                serde_json::json!({
                    "name": endpoint.name,
                    "delivery": delivery,
                    "event": row.kind,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(view(row))
    }
}
