use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::promotions::stamp;
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::DomainError;
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::ids::{AdminId, ClientId, TariffId};
use sn_domain::jobs::JobPayload;
use sn_domain::tariff::Tariff;
use sn_domain::till::Shop;
use sn_modules::client_discount::TEMPLATE;
use sn_store::{
    ClientDiscountItem, ClientDiscountRecord, Db, DiscountSource, LockSpace, NewClientDiscount,
    StoreError, audit_entity,
};
use uuid::Uuid;

pub const INVALID: &str = "discount.invalid";
pub const TOO_MANY: &str = "discount.too_many";
pub const LIVE_MAX: usize = 20;
pub const SHOWN_MAX: i64 = 100;
pub const GRANTED: &str = "client.discount_granted";
pub const REVOKED: &str = "client.discount_revoked";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DiscountInput {
    pub percent: u8,
    #[serde(default)]
    pub once: bool,
    #[serde(default)]
    pub tariff_ids: Vec<TariffId>,
    #[serde(default)]
    pub ends_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub reason: Option<String>,
    pub request_id: Uuid,
    #[serde(default)]
    pub notify: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscountState {
    Active,
    Used,
    Expired,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscountView {
    pub id: i64,
    pub percent: u8,
    pub once: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payments: Option<u32>,
    pub tariff_ids: Vec<TariffId>,
    pub ends_at: Option<DateTime<Utc>>,
    pub source: DiscountSource,
    pub reason: Option<String>,
    pub admin: Option<String>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub used: u32,
    pub held: u32,
    pub last_used_at: Option<DateTime<Utc>>,
    pub state: DiscountState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscountTariff {
    pub id: TariffId,
    pub name: String,
    pub on_sale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscountsView {
    pub discounts: Vec<DiscountView>,
    pub tariffs: Vec<DiscountTariff>,
    pub contracts: Vec<String>,
    pub offset_minutes: i32,
    pub now: DateTime<Utc>,
}

impl DiscountView {
    fn of(item: ClientDiscountItem, now: DateTime<Utc>) -> Self {
        let ClientDiscountItem {
            record,
            admin,
            used,
            held,
            last_used_at,
        } = item;
        let state = if record.discount.limit().is_some_and(|limit| used >= limit) {
            DiscountState::Used
        } else if record.revoked_at.is_some() {
            DiscountState::Revoked
        } else if record.discount.live_at(now) {
            DiscountState::Active
        } else {
            DiscountState::Expired
        };
        DiscountView {
            id: record.discount.id,
            percent: record.discount.percent,
            once: record.discount.once,
            payments: record.discount.payments,
            tariff_ids: record.discount.tariff_ids,
            ends_at: record.discount.ends_at,
            source: record.source,
            reason: record.reason,
            admin,
            created_at: record.created_at,
            revoked_at: record.revoked_at,
            used,
            held,
            last_used_at,
            state,
        }
    }
}

fn rejected(err: DomainError) -> ServiceError {
    match err {
        DomainError::InvalidValue { reason, .. } => ServiceError::rejected(INVALID, reason),
        other => other.into(),
    }
}

fn names(ids: &[TariffId], tariffs: &[Tariff]) -> Vec<String> {
    ids.iter()
        .map(|id| {
            tariffs
                .iter()
                .find(|t| t.id == *id)
                .map_or_else(|| format!("№{}", id.0), |t| t.name.clone())
        })
        .collect()
}

pub struct ClientDiscounts<'a> {
    services: &'a Services,
}

impl<'a> ClientDiscounts<'a> {
    pub fn new(services: &'a Services) -> Self {
        ClientDiscounts { services }
    }

    pub async fn view(&self, client: ClientId) -> ServiceResult<DiscountsView> {
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let discounts = conn
            .client_discounts()
            .list(client, now, SHOWN_MAX)
            .await?
            .into_iter()
            .map(|item| DiscountView::of(item, now))
            .collect();
        let tariffs = conn
            .tariffs()
            .list(true)
            .await?
            .into_iter()
            .map(|tariff| DiscountTariff {
                id: tariff.id,
                name: tariff.name,
                on_sale: tariff.on_sale,
            })
            .collect();
        Ok(DiscountsView {
            discounts,
            tariffs,
            contracts: self.contracts(),
            offset_minutes: self.services.settings().remna_utc_offset_minutes,
            now,
        })
    }

    fn contracts(&self) -> Vec<String> {
        let registry = self.services.payments();
        let currency = self.services.settings().currency;
        registry
            .providers()
            .iter()
            .filter(|provider| {
                registry.open_tills(provider.id()).into_iter().any(|till| {
                    let shop = Shop::new(provider.id(), till);
                    registry.is_available(shop, currency)
                        && provider.renewals_enabled(&registry.config(shop))
                })
            })
            .map(|provider| provider.title().to_string())
            .collect()
    }

    fn details(&self, record: &ClientDiscountRecord, tariffs: &[Tariff]) -> serde_json::Value {
        let offset = self.services.settings().remna_offset();
        let mut details = serde_json::json!({
            "discount_id": record.discount.id,
            "percent": record.discount.percent,
            "once": record.discount.once,
        });
        if let Some(payments) = record.discount.payments {
            details["payments"] = payments.into();
        }
        if record.discount.invitation {
            details["invitation"] = true.into();
        }
        if !record.discount.tariff_ids.is_empty() {
            details["tariffs"] = names(&record.discount.tariff_ids, tariffs).into();
        }
        if let Some(end) = record.discount.ends_at {
            details["ends_at"] = stamp(end, offset).into();
        }
        if let Some(reason) = &record.reason {
            details["reason"] = reason.clone().into();
        }
        details
    }

    pub async fn grant(
        &self,
        client: ClientId,
        input: &DiscountInput,
        admin: AdminId,
    ) -> ServiceResult<DiscountsView> {
        let now = self.services.now();
        let draft = ClientDiscountDraft {
            percent: input.percent,
            once: input.once,
            payments: None,
            tariff_ids: input.tariff_ids.clone(),
            ends_at: input.ends_at,
            reason: input.reason.clone(),
        }
        .checked(now)
        .map_err(rejected)?;
        let key = format!("admin:{}:{}", client.0, input.request_id);
        let mut tx = self.services.store().begin().await?;
        tx.clients().get(client).await?;
        tx.lock(LockSpace::Client, client.0).await?;
        if tx.client_discounts().by_request(&key).await?.is_some() {
            tx.rollback().await?;
            return self.view(client).await;
        }
        let tariffs = tx.tariffs().list(true).await?;
        if let Some(missing) = draft
            .tariff_ids
            .iter()
            .find(|id| !tariffs.iter().any(|t| t.id == **id))
        {
            return Err(ServiceError::rejected(
                INVALID,
                format!(
                    "тарифа №{} нет: обновите страницу и выберите тарифы заново",
                    missing.0
                ),
            ));
        }
        if tx.client_discounts().usable(client, now).await?.len() >= LIVE_MAX {
            return Err(ServiceError::rejected(
                TOO_MANY,
                format!("у клиента уже {LIVE_MAX} действующих личных скидок: отзовите лишние"),
            ));
        }
        let record = tx
            .client_discounts()
            .create(&NewClientDiscount {
                client_id: client,
                draft: &draft,
                source: DiscountSource::Admin,
                invited_by: None,
                request_id: Some(&key),
                created_by: Some(admin),
            })
            .await?;
        let mut details = self.details(&record, &tariffs);
        details["notified"] = input.notify.into();
        tx.audit()
            .record(&Actor::Admin(admin).audit(
                GRANTED,
                audit_entity::CLIENT,
                Some(client.0),
                details,
            ))
            .await?;
        if input.notify {
            tx.jobs()
                .enqueue(
                    &JobPayload::Notify {
                        client_id: client,
                        template: TEMPLATE.into(),
                        params: serde_json::json!({
                            "percent": record.discount.percent,
                            "once": record.discount.once,
                            "tariffs": names(&record.discount.tariff_ids, &tariffs),
                            "ends_at": record.discount.ends_at,
                        }),
                    },
                    None,
                )
                .await?;
        }
        tx.commit().await?;
        self.view(client).await
    }

    pub async fn revoke(
        &self,
        client: ClientId,
        id: i64,
        admin: AdminId,
    ) -> ServiceResult<DiscountsView> {
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Client, client.0).await?;
        tx.client_discounts()
            .find(id)
            .await?
            .filter(|record| record.client_id == client)
            .ok_or(StoreError::NotFound("личная скидка"))?;
        if let Some(record) = tx.client_discounts().revoke(id, Some(admin)).await? {
            let tariffs = tx.tariffs().list(true).await?;
            let details = self.details(&record, &tariffs);
            tx.audit()
                .record(&Actor::Admin(admin).audit(
                    REVOKED,
                    audit_entity::CLIENT,
                    Some(client.0),
                    details,
                ))
                .await?;
        }
        tx.commit().await?;
        self.view(client).await
    }
}
