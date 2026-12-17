use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::renewals::title_of;
use crate::services::Services;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::{AdminId, ClientId, SubscriptionId, TariffId};
use sn_domain::lang;
use sn_modules::ItemHook;
use sn_store::{BLOCK_REASON_MAX, Db, LockSpace, TariffBlock, audit_entity};

#[cfg(test)]
mod tests;

pub const BLOCKED: &str = "tariff.blocked";
pub const INVALID: &str = "tariff_block.invalid";
pub const PUT: &str = "client.tariff_blocked";
pub const REMOVED: &str = "client.tariff_unblocked";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BlockInput {
    pub tariff_ids: Vec<TariffId>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockView {
    pub tariff_id: TariffId,
    pub tariff: String,
    pub reason: Option<String>,
    pub admin: Option<String>,
    pub created_at: DateTime<Utc>,
    pub subscriptions: Vec<HeldTariff>,
    pub invoices: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeldTariff {
    pub id: SubscriptionId,
    pub expire_at: Option<DateTime<Utc>>,
    pub autorenew: bool,
    pub contract: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockTariff {
    pub id: TariffId,
    pub name: String,
    pub on_sale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlocksView {
    pub blocks: Vec<BlockView>,
    pub tariffs: Vec<BlockTariff>,
}

pub fn client_text(block: &TariffBlock) -> String {
    let tariff = &block.tariff;
    let (ru, en) = match &block.reason {
        Some(reason) => (
            format!("Тариф «{tariff}» для вас недоступен. Причина: {reason}"),
            format!("The “{tariff}” plan isn't available to you. Reason: {reason}"),
        ),
        None => (
            format!(
                "Тариф «{tariff}» для вас недоступен. Выберите другой тариф или напишите в поддержку."
            ),
            format!(
                "The “{tariff}” plan isn't available to you. Choose another plan or contact support."
            ),
        ),
    };
    lang::pick(&ru, &en).to_string()
}

pub(crate) async fn text_for(
    db: &mut impl Db,
    client: ClientId,
    tariff: TariffId,
) -> ServiceResult<Option<String>> {
    Ok(db
        .client_tariff_blocks()
        .find(client, tariff)
        .await?
        .map(|block| client_text(&block)))
}

pub(crate) async fn allowed(
    db: &mut impl Db,
    client: ClientId,
    tariff: TariffId,
) -> ServiceResult<()> {
    match text_for(db, client, tariff).await? {
        Some(text) => Err(ServiceError::rejected(BLOCKED, text)),
        None => Ok(()),
    }
}

pub(crate) async fn gift_allowed(services: &Services, item: &ItemHook) -> ServiceResult<()> {
    let Some(tariff) = item
        .payload
        .get("tariff_id")
        .and_then(serde_json::Value::as_i64)
    else {
        return Ok(());
    };
    let mut conn = services.store().conn().await?;
    allowed(&mut conn, item.client_id, TariffId(tariff)).await
}

fn checked_reason(reason: Option<&str>) -> ServiceResult<Option<String>> {
    let Some(reason) = reason.map(str::trim).filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    if reason.chars().count() > BLOCK_REASON_MAX {
        return Err(ServiceError::rejected(
            INVALID,
            format!("Причина длиннее {BLOCK_REASON_MAX} знаков, сократите её"),
        ));
    }
    if reason.contains(['<', '>']) {
        return Err(ServiceError::rejected(
            INVALID,
            "Уберите из причины знаки < и >: клиент увидит её как есть",
        ));
    }
    Ok(Some(reason.to_string()))
}

pub struct ClientTariffBlocks<'a> {
    services: &'a Services,
}

impl<'a> ClientTariffBlocks<'a> {
    pub fn new(services: &'a Services) -> Self {
        ClientTariffBlocks { services }
    }

    pub async fn text(&self, client: ClientId, tariff: TariffId) -> ServiceResult<Option<String>> {
        let mut conn = self.services.store().conn().await?;
        text_for(&mut conn, client, tariff).await
    }

    pub async fn view(&self, client: ClientId) -> ServiceResult<BlocksView> {
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client).await?;
        let found = conn.client_tariff_blocks().list(client).await?;
        let mut held = Vec::new();
        if !found.is_empty() {
            for subscription in conn.subscriptions().by_client(client).await? {
                if subscription.ended_at.is_some() {
                    continue;
                }
                let contract = crate::renewals::live_link(&mut conn, subscription.id)
                    .await?
                    .map(|link| title_of(self.services, &link.provider));
                held.push((
                    subscription.tariff_id,
                    HeldTariff {
                        id: subscription.id,
                        expire_at: subscription.mirror.expire_at,
                        autorenew: subscription.autorenew.enabled,
                        contract,
                    },
                ));
            }
        }
        let invoices = if found.is_empty() {
            Vec::new()
        } else {
            conn.client_tariff_blocks().invoices(client).await?
        };
        let blocks = found
            .into_iter()
            .map(|block| BlockView {
                subscriptions: held
                    .iter()
                    .filter(|(tariff, _)| *tariff == Some(block.tariff_id))
                    .map(|(_, held)| held.clone())
                    .collect(),
                invoices: invoices
                    .iter()
                    .find(|(tariff, _)| *tariff == block.tariff_id)
                    .map_or(0, |(_, count)| *count),
                tariff_id: block.tariff_id,
                tariff: block.tariff,
                reason: block.reason,
                admin: block.admin,
                created_at: block.created_at,
            })
            .collect();
        let tariffs = conn
            .tariffs()
            .list(true)
            .await?
            .into_iter()
            .map(|tariff| BlockTariff {
                id: tariff.id,
                name: tariff.name,
                on_sale: tariff.on_sale,
            })
            .collect();
        Ok(BlocksView { blocks, tariffs })
    }

    pub async fn put(
        &self,
        client: ClientId,
        input: &BlockInput,
        admin: AdminId,
    ) -> ServiceResult<BlocksView> {
        let reason = checked_reason(input.reason.as_deref())?;
        let mut ids = input.tariff_ids.clone();
        ids.sort_by_key(|id| id.0);
        ids.dedup();
        if ids.is_empty() {
            return Err(ServiceError::rejected(
                INVALID,
                "Выберите хотя бы один тариф",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        tx.clients().get(client).await?;
        tx.lock(LockSpace::Client, client.0).await?;
        let tariffs = tx.tariffs().list(true).await?;
        for id in ids {
            let Some(tariff) = tariffs.iter().find(|t| t.id == id) else {
                return Err(ServiceError::rejected(
                    INVALID,
                    "Одного из тарифов уже нет: обновите страницу и выберите заново",
                ));
            };
            let before = tx.client_tariff_blocks().find(client, id).await?;
            if before.as_ref().is_some_and(|b| b.reason == reason) {
                continue;
            }
            tx.client_tariff_blocks()
                .put(client, id, reason.as_deref(), Some(admin))
                .await?;
            let mut details = serde_json::json!({ "tariff": tariff.name });
            if let Some(reason) = &reason {
                details["reason"] = reason.clone().into();
            }
            tx.audit()
                .record(&Actor::Admin(admin).audit(
                    PUT,
                    audit_entity::CLIENT,
                    Some(client.0),
                    details,
                ))
                .await?;
        }
        tx.commit().await?;
        self.view(client).await
    }

    pub async fn remove(
        &self,
        client: ClientId,
        tariff: TariffId,
        admin: AdminId,
    ) -> ServiceResult<BlocksView> {
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::Client, client.0).await?;
        if let Some(block) = tx.client_tariff_blocks().find(client, tariff).await? {
            tx.client_tariff_blocks().remove(client, tariff).await?;
            tx.audit()
                .record(&Actor::Admin(admin).audit(
                    REMOVED,
                    audit_entity::CLIENT,
                    Some(client.0),
                    serde_json::json!({ "tariff": block.tariff }),
                ))
                .await?;
        }
        tx.commit().await?;
        self.view(client).await
    }
}
