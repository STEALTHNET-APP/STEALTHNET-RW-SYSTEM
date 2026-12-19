use crate::auth::RequestMeta;
use crate::bot_content::Document;
use crate::documents::{PublicDocument, public_list};
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sn_domain::access::{ClientChannel, ClientPrincipal};
use sn_domain::ids::ClientId;
use sn_store::{Db, StoreResult, Tx};

pub const RULES_KEY: &str = "core.documents_consent";
pub const REQUIRED: &str = "consent.required";
pub const CHANGED: &str = "consent.changed";
pub const PAYMENT_REQUIRED: &str = "consent.payment_required";
pub const PAYMENT_CHANGED: &str = "consent.payment_changed";
const SITE: &str = "site";
const MINIAPP: &str = "miniapp";
const HISTORY_MAX: i64 = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentMode {
    #[default]
    Off,
    Optional,
    Required,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaymentConsent {
    pub mode: PaymentMode,
    pub text: String,
    pub text_en: String,
    pub document_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaymentRules {
    pub terms: PaymentConsent,
    pub personal: PaymentConsent,
}

#[derive(Serialize)]
pub struct PaymentPrompt<'a> {
    pub version: String,
    pub required: bool,
    pub documents: Vec<PublicDocument>,
    pub text: &'a str,
    pub text_en: &'a str,
}

impl PaymentRules {
    pub fn prompts<'a>(&'a self, documents: &[Document]) -> Vec<PaymentPrompt<'a>> {
        [("terms", &self.terms), ("personal", &self.personal)]
            .into_iter()
            .filter(|(_, rule)| rule.mode != PaymentMode::Off)
            .filter_map(|(purpose, rule)| {
                let selected: Vec<_> = documents
                    .iter()
                    .filter(|doc| rule.document_ids.contains(&doc.id))
                    .cloned()
                    .collect();
                if selected.is_empty() {
                    return None;
                }
                let mut hasher = Sha256::new();
                for value in [purpose, &rule.text, &rule.text_en] {
                    hasher.update(value.as_bytes());
                    hasher.update([0]);
                }
                for doc in &selected {
                    for value in [
                        doc.title.as_str(),
                        doc.title_en.as_deref().unwrap_or_default(),
                        doc.target(),
                    ] {
                        hasher.update(value.as_bytes());
                        hasher.update([0]);
                    }
                }
                Some(PaymentPrompt {
                    version: hex::encode(&hasher.finalize()[..12]),
                    required: rule.mode == PaymentMode::Required,
                    documents: public_list(&selected),
                    text: &rule.text,
                    text_en: &rule.text_en,
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentRules {
    #[serde(default)]
    pub site: Option<DateTime<Utc>>,
    #[serde(default)]
    pub miniapp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub existing: bool,
    #[serde(default)]
    pub payment: PaymentRules,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ConsentPatch {
    #[serde(default)]
    pub site: Option<bool>,
    #[serde(default)]
    pub miniapp: Option<bool>,
    #[serde(default)]
    pub existing: Option<bool>,
    #[serde(default)]
    pub payment: Option<PaymentRules>,
}

impl ConsentRules {
    pub fn since(&self, channel: ClientChannel) -> Option<DateTime<Utc>> {
        match channel {
            ClientChannel::Cabinet => self.site,
            ClientChannel::Miniapp => self.miniapp,
            ClientChannel::Bot => None,
        }
    }

    pub fn patched(&self, patch: &ConsentPatch, now: DateTime<Utc>) -> ConsentRules {
        let switched = |since: Option<DateTime<Utc>>, on: Option<bool>| match on {
            Some(true) => since.or(Some(now)),
            Some(false) => None,
            None => since,
        };
        ConsentRules {
            site: switched(self.site, patch.site),
            miniapp: switched(self.miniapp, patch.miniapp),
            existing: patch.existing.unwrap_or(self.existing),
            payment: patch.payment.as_ref().unwrap_or(&self.payment).clone(),
        }
    }
}

pub fn version(documents: &[Document]) -> Option<String> {
    if documents.is_empty() {
        return None;
    }
    let mut hasher = Sha256::new();
    for document in documents {
        hasher.update(document.title.trim().as_bytes());
        hasher.update(b"\n");
        hasher.update(document.target().trim().as_bytes());
        hasher.update(b"\n");
    }
    Some(hex::encode(&hasher.finalize()[..12]))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsentAsk {
    pub version: String,
    pub documents: Vec<PublicDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsentDocument {
    pub title: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsentRecord {
    pub at: DateTime<Utc>,
    pub channel: String,
    pub current: bool,
    pub documents: Vec<ConsentDocument>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

#[derive(sqlx::FromRow)]
struct RecordRow {
    version: String,
    documents: serde_json::Value,
    channel: String,
    ip: Option<String>,
    user_agent: Option<String>,
    accepted_at: DateTime<Utc>,
}

pub fn required() -> ServiceError {
    ServiceError::rejected(
        REQUIRED,
        "Сначала примите документы: обновите страницу и нажмите «Принимаю»",
    )
}

async fn save(
    db: &mut impl Db,
    client: ClientId,
    version: &str,
    documents: &[Document],
    channel: &str,
    meta: &RequestMeta,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO client_consents (client_id, version, documents, channel, ip, user_agent) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (client_id, version) DO NOTHING",
    )
    .bind(client.0)
    .bind(version)
    .bind(serde_json::to_value(documents)?)
    .bind(channel)
    .bind(&meta.ip)
    .bind(&meta.user_agent)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn carry(tx: &mut Tx, from: ClientId, into: ClientId) -> StoreResult<()> {
    sqlx::query(
        "UPDATE client_consents c SET client_id = $2 WHERE c.client_id = $1 AND NOT EXISTS ( \
             SELECT 1 FROM client_consents o WHERE o.client_id = $2 AND o.version = c.version)",
    )
    .bind(from.0)
    .bind(into.0)
    .execute(tx.conn())
    .await?;
    Ok(())
}

pub struct Consents<'a> {
    services: &'a Services,
}

impl<'a> Consents<'a> {
    pub fn new(services: &'a Services) -> Self {
        Consents { services }
    }

    pub fn check_payment(&self, channel: ClientChannel, accepted: &[String]) -> ServiceResult<()> {
        if channel != ClientChannel::Cabinet {
            return Ok(());
        }
        let content = self.services.bot_content();
        let prompts = content.client_consent.payment.prompts(&content.documents);
        if !prompts
            .iter()
            .any(|ask| ask.required && !accepted.contains(&ask.version))
        {
            return Ok(());
        }
        if accepted
            .iter()
            .any(|version| !prompts.iter().any(|ask| ask.version == *version))
        {
            return Err(ServiceError::rejected(
                PAYMENT_CHANGED,
                "Условия оплаты изменились. Обновите страницу и подтвердите согласие заново.",
            ));
        }
        Err(ServiceError::rejected(
            PAYMENT_REQUIRED,
            "Перед оплатой отметьте обязательные согласия. Если их не видно, обновите страницу.",
        ))
    }

    pub fn signup(&self) -> Option<String> {
        let content = self.services.bot_content();
        content.client_consent.site?;
        version(&content.documents)
    }

    pub async fn pending(&self, client: &ClientPrincipal) -> ServiceResult<Option<ConsentAsk>> {
        let content = self.services.bot_content();
        let rules = &content.client_consent;
        let Some(since) = rules.since(client.channel) else {
            return Ok(None);
        };
        let Some(version) = version(&content.documents) else {
            return Ok(None);
        };
        let mut conn = self.services.store().conn().await?;
        let asks: Option<bool> = sqlx::query_scalar(
            "SELECT (c.created_at >= $3 OR $4) \
             AND NOT EXISTS (SELECT 1 FROM client_consents a WHERE a.client_id = c.id AND a.version = $2) \
             AND NOT EXISTS (SELECT 1 FROM client_identities i JOIN bot_consents b \
                 ON b.telegram_id = CASE WHEN i.value ~ '^[0-9]{1,18}$' THEN i.value::bigint END \
                 WHERE i.client_id = c.id AND i.kind = 'telegram' AND b.version = $2) \
             FROM clients c WHERE c.id = $1",
        )
        .bind(client.client_id.0)
        .bind(&version)
        .bind(since)
        .bind(rules.existing)
        .fetch_optional(conn.conn())
        .await?;
        Ok(asks.unwrap_or(false).then(|| ConsentAsk {
            version,
            documents: public_list(&content.documents),
        }))
    }

    pub async fn accept(
        &self,
        client: &ClientPrincipal,
        seen: &str,
        meta: &RequestMeta,
    ) -> ServiceResult<()> {
        let content = self.services.bot_content();
        if content.client_consent.since(client.channel).is_none() {
            return Ok(());
        }
        let Some(version) = version(&content.documents) else {
            return Ok(());
        };
        if seen != version {
            return Err(ServiceError::rejected(
                CHANGED,
                "Документы только что изменились. Откройте их ещё раз и нажмите «Принимаю»",
            ));
        }
        let channel = match client.channel {
            ClientChannel::Miniapp => MINIAPP,
            ClientChannel::Cabinet | ClientChannel::Bot => SITE,
        };
        let mut conn = self.services.store().conn().await?;
        save(
            &mut conn,
            client.client_id,
            &version,
            &content.documents,
            channel,
            meta,
        )
        .await?;
        Ok(())
    }

    pub async fn signed_up(
        &self,
        tx: &mut Tx,
        client: ClientId,
        ticked: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<()> {
        let Some(version) = self.signup().filter(|v| ticked == Some(v.as_str())) else {
            return Ok(());
        };
        let content = self.services.bot_content();
        save(tx, client, &version, &content.documents, SITE, meta).await?;
        Ok(())
    }

    pub async fn history(&self, client: ClientId) -> ServiceResult<Vec<ConsentRecord>> {
        let current = version(&self.services.bot_content().documents);
        let base = self.services.settings().public_url.clone();
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let rows: Vec<RecordRow> = sqlx::query_as(
            "SELECT version, documents, channel, ip, user_agent, accepted_at \
             FROM client_consents WHERE client_id = $1 \
             UNION ALL \
             SELECT b.version, b.documents, 'bot', NULL, NULL, b.accepted_at \
             FROM client_identities i JOIN bot_consents b \
                 ON b.telegram_id = CASE WHEN i.value ~ '^[0-9]{1,18}$' THEN i.value::bigint END \
             WHERE i.client_id = $1 AND i.kind = 'telegram' \
             ORDER BY accepted_at DESC LIMIT $2",
        )
        .bind(client.0)
        .bind(HISTORY_MAX)
        .fetch_all(conn.conn())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| ConsentRecord {
                at: row.accepted_at,
                channel: row.channel,
                current: current.as_deref() == Some(row.version.as_str()),
                documents: serde_json::from_value::<Vec<Document>>(row.documents)
                    .unwrap_or_default()
                    .iter()
                    .map(|document| ConsentDocument {
                        title: document.title.clone(),
                        url: document
                            .absolute(base.as_deref())
                            .filter(|url| !url.is_empty()),
                    })
                    .collect(),
                ip: row.ip,
                user_agent: row.user_agent,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn версия_согласия_меняется_вместе_с_документами() {
        assert_eq!(version(&[]), None);
        let offer = Document::link("Оферта", "https://example.com/offer");
        let first = version(std::slice::from_ref(&offer)).unwrap();
        assert_eq!(first.len(), 24);
        let mut changed = offer.clone();
        changed.url = "https://example.com/offer-v2".into();
        assert_ne!(version(&[changed]), Some(first.clone()));
        assert_eq!(version(std::slice::from_ref(&offer)), Some(first.clone()));
        let mut with_id = offer.clone();
        with_id.id = "d1".into();
        with_id.title_en = Some("Offer".into());
        assert_eq!(version(&[with_id]), Some(first));
        let page = Document {
            id: "k3f9a1b2c3".into(),
            title: "Политика".into(),
            path: Some("/privacy-policy".into()),
            ..Document::default()
        };
        let both = version(&[offer, page.clone()]).unwrap();
        let mut moved = page;
        moved.path = Some("/privacy".into());
        assert_ne!(
            version(&[Document::link("Оферта", "https://example.com/offer"), moved]),
            Some(both)
        );
    }

    #[test]
    fn повторное_включение_не_сдвигает_начало_а_выключение_сбрасывает() {
        let first = Utc.timestamp_opt(1_000, 0).unwrap();
        let later = Utc.timestamp_opt(2_000, 0).unwrap();
        let on = ConsentPatch {
            site: Some(true),
            ..ConsentPatch::default()
        };
        let rules = ConsentRules::default().patched(&on, first);
        assert_eq!(rules.site, Some(first));
        assert_eq!(rules.miniapp, None);
        assert!(!rules.existing);
        assert_eq!(rules.patched(&on, later), rules);
        assert_eq!(rules.patched(&ConsentPatch::default(), later), rules);
        let off = ConsentPatch {
            site: Some(false),
            ..ConsentPatch::default()
        };
        let cleared = rules.patched(&off, later);
        assert_eq!(cleared, ConsentRules::default());
        assert_eq!(cleared.patched(&on, later).site, Some(later));
    }

    #[test]
    fn галочка_перед_оплатой_без_документов_не_показывается() {
        let mut offer = Document::link("Оферта", "https://example.com/offer");
        offer.id = "d1".into();
        let mut data = Document::link("Обработка данных", "https://example.com/data");
        data.id = "d2".into();
        let rule = |mode, ids: &[&str]| PaymentConsent {
            mode,
            text: "Согласен".into(),
            text_en: String::new(),
            document_ids: ids.iter().map(|id| id.to_string()).collect(),
        };
        let rules = PaymentRules {
            terms: rule(PaymentMode::Required, &["d1"]),
            personal: rule(PaymentMode::Required, &["gone"]),
        };
        let documents = [offer, data];
        let prompts = rules.prompts(&documents);
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].required);
        assert_eq!(prompts[0].documents.len(), 1);
        let both = PaymentRules {
            terms: rule(PaymentMode::Required, &["d1"]),
            personal: rule(PaymentMode::Optional, &["d2"]),
        };
        let shown = both.prompts(&documents);
        assert_eq!(shown.len(), 2);
        assert!(!shown[1].required);
        assert_ne!(shown[0].version, shown[1].version);
        let off = PaymentRules {
            terms: rule(PaymentMode::Off, &["d1"]),
            personal: rule(PaymentMode::Off, &["d2"]),
        };
        assert!(off.prompts(&documents).is_empty());
        assert!(PaymentRules::default().prompts(&documents).is_empty());
    }

    #[test]
    fn у_приложения_и_бота_своих_правил_нет() {
        let now = Utc.timestamp_opt(1_000, 0).unwrap();
        let rules = ConsentRules {
            site: Some(now),
            miniapp: None,
            existing: true,
            ..ConsentRules::default()
        };
        assert_eq!(rules.since(ClientChannel::Cabinet), Some(now));
        assert_eq!(rules.since(ClientChannel::Miniapp), None);
        assert_eq!(rules.since(ClientChannel::Bot), None);
    }
}
