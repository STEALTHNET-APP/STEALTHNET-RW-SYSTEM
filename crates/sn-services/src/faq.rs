use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::Serialize;
use serde_json::json;
use sn_domain::client::Locale;
use sn_domain::faq::{Faq, LIMITS, Limits, Question, ShownQuestion};
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::lang;
use sn_domain::settings::keys;
use sn_store::Db;

pub const INVALID: &str = "faq.invalid";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FaqView {
    #[serde(flatten)]
    pub faq: Faq,
    pub limits: Limits,
    pub english: bool,
    pub landing: Vec<Question>,
}

pub struct FaqOps<'a> {
    services: &'a Services,
}

impl<'a> FaqOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        FaqOps { services }
    }

    pub fn view(&self, landing: Vec<Question>) -> FaqView {
        let settings = self.services.settings();
        FaqView {
            faq: settings.faq.clone(),
            limits: LIMITS,
            english: settings.languages.several(),
            landing,
        }
    }

    pub async fn update(&self, next: Faq, admin: AdminId) -> ServiceResult<()> {
        let next = next
            .checked()
            .map_err(|err| ServiceError::rejected(INVALID, err.to_string()))?;
        if next == self.services.settings().faq {
            return Ok(());
        }
        let mut tx = self.services.store().begin().await?;
        if next == Faq::default() {
            tx.settings().delete(keys::FAQ).await?;
        } else {
            tx.settings().set_as(keys::FAQ, &next, Some(admin)).await?;
        }
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                "settings.faq",
                "settings",
                None,
                json!({
                    "enabled": next.on,
                    "questions": next.items.len(),
                    "questions_hidden": next.hidden(),
                }),
            ))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await
    }

    async fn locale(&self, client: ClientId) -> ServiceResult<Locale> {
        if let Some(locale) = lang::hint() {
            return Ok(self.services.locale_of(locale));
        }
        let mut conn = self.services.store().conn().await?;
        let client = conn.clients().get(client).await?;
        Ok(self.services.locale_of(client.locale))
    }

    pub async fn shown(&self, client: ClientId) -> ServiceResult<Vec<ShownQuestion>> {
        if !self.services.settings().faq.visible() {
            return Ok(Vec::new());
        }
        let locale = self.locale(client).await?;
        Ok(self.services.settings().faq.shown(locale))
    }
}
