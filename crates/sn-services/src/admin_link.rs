use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use hmac::digest::CtOutput;
use rand::rngs::OsRng;
use rand::{Rng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::digest::Output;
use sha2::{Digest, Sha256};
use sn_domain::access::AdminPrincipal;
use sn_domain::settings::{AdminLink, keys};
use sn_store::Db;

pub const NAME_LEN: usize = 10;
pub const VALUE_BYTES: usize = 32;
pub const LIFETIME_SECONDS: i64 = 365 * 24 * 60 * 60;
pub const ALREADY_ON: &str = "admin_link.enabled";
pub const ALREADY_OFF: &str = "admin_link.disabled";
const SERVER_COMMAND: &str = "команда на сервере";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminLinkView {
    pub enabled: bool,
    pub since: Option<DateTime<Utc>>,
    pub by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedLink {
    pub name: String,
    pub value: String,
    pub view: AdminLinkView,
    pub replaced: Option<String>,
}

impl IssuedLink {
    pub fn path(&self) -> String {
        format!("/admin?{}={}", self.name, self.value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedLink {
    pub view: AdminLinkView,
    pub replaced: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LinkConfirm {
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    On,
    Rotate,
}

fn view_of(link: Option<&AdminLink>) -> AdminLinkView {
    AdminLinkView {
        enabled: link.is_some(),
        since: link.map(|l| l.since),
        by: link.and_then(|l| l.by.clone()),
    }
}

fn digest(value: &str) -> CtOutput<Sha256> {
    CtOutput::new(Sha256::digest(value.as_bytes()))
}

pub fn accepts(link: &AdminLink, value: &str) -> bool {
    let Ok(stored) = hex::decode(&link.hash) else {
        return false;
    };
    if stored.len() != Sha256::output_size() || value.is_empty() {
        return false;
    }
    CtOutput::<Sha256>::new(Output::<Sha256>::clone_from_slice(&stored)) == digest(value)
}

fn new_name() -> String {
    let mut rng = OsRng;
    (0..NAME_LEN)
        .map(|_| char::from(rng.gen_range(b'a'..=b'z')))
        .collect()
}

fn new_value() -> String {
    let mut raw = [0u8; VALUE_BYTES];
    OsRng.fill_bytes(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

fn fresh(since: DateTime<Utc>, by: Option<String>) -> (AdminLink, String) {
    let value = new_value();
    let link = AdminLink {
        name: new_name(),
        hash: hex::encode(Sha256::digest(value.as_bytes())),
        since,
        by,
    };
    (link, value)
}

fn only_sessions(actor: &AdminPrincipal) -> ServiceResult<()> {
    if actor.api_key.is_some() {
        Err(ServiceError::Forbidden)
    } else {
        Ok(())
    }
}

fn already_on() -> ServiceError {
    ServiceError::rejected(ALREADY_ON, "Вход по ссылке уже включён")
}

fn already_off() -> ServiceError {
    ServiceError::rejected(ALREADY_OFF, "Вход по ссылке выключен")
}

pub struct AdminLinkOps<'a> {
    services: &'a Services,
}

impl<'a> AdminLinkOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        AdminLinkOps { services }
    }

    pub fn view(&self) -> AdminLinkView {
        view_of(self.services.settings().admin_link.as_ref())
    }

    pub async fn enable(
        &self,
        actor: &AdminPrincipal,
        confirm: &LinkConfirm,
    ) -> ServiceResult<IssuedLink> {
        self.issue(actor, confirm, Change::On).await
    }

    pub async fn rotate(
        &self,
        actor: &AdminPrincipal,
        confirm: &LinkConfirm,
    ) -> ServiceResult<IssuedLink> {
        self.issue(actor, confirm, Change::Rotate).await
    }

    async fn issue(
        &self,
        actor: &AdminPrincipal,
        confirm: &LinkConfirm,
        change: Change,
    ) -> ServiceResult<IssuedLink> {
        only_sessions(actor)?;
        let enabled = self.services.settings().admin_link.is_some();
        match change {
            Change::On if enabled => return Err(already_on()),
            Change::Rotate if !enabled => return Err(already_off()),
            _ => {}
        }
        self.services
            .auth()
            .confirm_admin(actor.admin_id, &confirm.password, confirm.code.as_deref())
            .await?;
        let mut tx = self.services.store().begin().await?;
        let before: Option<AdminLink> = tx.settings().get_as(keys::ADMIN_LINK).await?;
        match change {
            Change::On if before.is_some() => return Err(already_on()),
            Change::Rotate if before.is_none() => return Err(already_off()),
            _ => {}
        }
        let email = tx.admins().get(actor.admin_id).await?.email;
        let (link, value) = fresh(self.services.now(), Some(email));
        tx.settings()
            .set_as(keys::ADMIN_LINK, &link, Some(actor.admin_id))
            .await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                match change {
                    Change::On => "settings.admin_link_on",
                    Change::Rotate => "settings.admin_link_rotated",
                },
                "settings",
                None,
                serde_json::json!({}),
            ))
            .await?;
        tx.commit().await?;
        self.saved().await?;
        Ok(IssuedLink {
            view: view_of(Some(&link)),
            replaced: before.map(|old| old.name).filter(|old| *old != link.name),
            name: link.name,
            value,
        })
    }

    pub async fn disable(
        &self,
        actor: &AdminPrincipal,
        confirm: &LinkConfirm,
    ) -> ServiceResult<ClosedLink> {
        only_sessions(actor)?;
        if self.services.settings().admin_link.is_none() {
            return Err(already_off());
        }
        self.services
            .auth()
            .confirm_admin(actor.admin_id, &confirm.password, confirm.code.as_deref())
            .await?;
        let mut tx = self.services.store().begin().await?;
        let before: Option<AdminLink> = tx.settings().get_as(keys::ADMIN_LINK).await?;
        let Some(before) = before else {
            return Err(already_off());
        };
        tx.settings().delete(keys::ADMIN_LINK).await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "settings.admin_link_off",
                "settings",
                None,
                serde_json::json!({}),
            ))
            .await?;
        tx.commit().await?;
        self.saved().await?;
        Ok(ClosedLink {
            view: view_of(None),
            replaced: Some(before.name),
        })
    }

    pub async fn renew_on_server(&self) -> ServiceResult<IssuedLink> {
        let mut tx = self.services.store().begin().await?;
        let before: Option<AdminLink> = tx.settings().get_as(keys::ADMIN_LINK).await?;
        let (link, value) = fresh(self.services.now(), None);
        tx.settings().set_as(keys::ADMIN_LINK, &link, None).await?;
        tx.audit()
            .record(&Actor::System.audit(
                if before.is_some() {
                    "settings.admin_link_rotated"
                } else {
                    "settings.admin_link_on"
                },
                "settings",
                None,
                serde_json::json!({ "via": SERVER_COMMAND }),
            ))
            .await?;
        tx.commit().await?;
        self.services.notify_settings_changed().await?;
        Ok(IssuedLink {
            view: view_of(Some(&link)),
            replaced: before.map(|old| old.name),
            name: link.name,
            value,
        })
    }

    pub async fn disable_on_server(&self) -> ServiceResult<bool> {
        let mut tx = self.services.store().begin().await?;
        if !tx.settings().delete(keys::ADMIN_LINK).await? {
            return Ok(false);
        }
        tx.audit()
            .record(&Actor::System.audit(
                "settings.admin_link_off",
                "settings",
                None,
                serde_json::json!({ "via": SERVER_COMMAND }),
            ))
            .await?;
        tx.commit().await?;
        self.services.notify_settings_changed().await?;
        Ok(true)
    }

    pub async fn site_url(&self) -> ServiceResult<Option<String>> {
        let mut conn = self.services.store().conn().await?;
        let stored: Option<String> = conn
            .settings()
            .get_as(keys::PUBLIC_URL)
            .await
            .unwrap_or(None);
        Ok(stored
            .filter(|url| !url.trim().is_empty())
            .or_else(|| self.services.env().public_url.clone()))
    }

    async fn saved(&self) -> ServiceResult<()> {
        self.services.reload().await?;
        self.services.notify_settings_changed().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (AdminLink, String) {
        fresh(Utc::now(), Some("owner@example.com".into()))
    }

    #[test]
    fn ссылка_случайная_и_хранится_только_хешем() {
        let (first, value) = sample();
        let (second, other) = sample();
        assert_eq!(first.name.len(), NAME_LEN);
        assert!(first.name.chars().all(|c| c.is_ascii_lowercase()));
        assert_ne!(first.name, second.name);
        assert_ne!(value, other);
        assert!(
            URL_SAFE_NO_PAD.decode(&value).unwrap().len() * 8 >= 128,
            "значение короче 128 бит"
        );
        assert!(!first.hash.contains(&value));
        let stored = serde_json::to_string(&first).unwrap();
        assert!(!stored.contains(&value));
        assert_eq!(first.hash.len(), 64);
    }

    #[test]
    fn принимается_только_своё_значение() {
        let (link, value) = sample();
        let (_, other) = sample();
        assert!(accepts(&link, &value));
        assert!(!accepts(&link, &other));
        assert!(!accepts(&link, ""));
        assert!(!accepts(&link, &value[..value.len() - 1]));
        assert!(!accepts(&link, &format!("{value}x")));
        let broken = AdminLink {
            hash: "не-хеш".into(),
            ..link.clone()
        };
        assert!(!accepts(&broken, &value));
        let short = AdminLink {
            hash: "abcd".into(),
            ..link
        };
        assert!(!accepts(&short, &value));
    }

    #[test]
    fn адрес_ссылки_ведёт_в_админку() {
        let issued = IssuedLink {
            name: "abcdefghij".into(),
            value: "VALUE".into(),
            view: view_of(None),
            replaced: None,
        };
        assert_eq!(issued.path(), "/admin?abcdefghij=VALUE");
    }
}
