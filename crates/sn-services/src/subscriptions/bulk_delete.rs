use super::SubscriptionOps;
use crate::Actor;
use crate::clients::remna_down;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use sn_domain::ids::SubscriptionId;
use sn_store::{
    Db, SubscriptionCursor, SubscriptionFilter, SubscriptionListPage, SubscriptionOrder,
};
use std::collections::HashSet;
use tracing::Instrument;

pub const SUBSCRIPTION_DELETE_MAX: usize = 50;
pub const SUBSCRIPTION_PREVIEW_MAX: usize = 1_000;
pub const SUBSCRIPTION_BULK_LIMIT: &str = "subscription.bulk_limit";
pub const SUBSCRIPTION_SKIPPED: &str = "subscription.remna_skipped";
pub(super) const ENDED: &str = "subscription.ended";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubscriptionDeletePreview {
    pub requested: usize,
    pub found: usize,
    pub missing: Vec<SubscriptionId>,
    pub clients: i64,
    pub active: i64,
    pub paid: i64,
    pub paid_active: i64,
    pub autorenew: i64,
}

#[derive(Debug, Default)]
pub struct SubscriptionBulkDelete {
    pub deleted: Vec<SubscriptionId>,
    pub already: Vec<SubscriptionId>,
    pub failed: Vec<(SubscriptionId, ServiceError)>,
    pub stopped: Option<String>,
}

fn checked(ids: &[SubscriptionId], max: usize) -> ServiceResult<Vec<SubscriptionId>> {
    let mut seen = HashSet::new();
    let ids: Vec<SubscriptionId> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
    if ids.is_empty() {
        return Err(ServiceError::rejected(
            SUBSCRIPTION_BULK_LIMIT,
            "не выбрано ни одной подписки",
        ));
    }
    if ids.len() > max {
        return Err(ServiceError::rejected(
            SUBSCRIPTION_BULK_LIMIT,
            format!("за один раз можно передать не больше {max} подписок"),
        ));
    }
    Ok(ids)
}

impl SubscriptionOps<'_> {
    pub async fn list_all(
        &self,
        filter: &SubscriptionFilter,
        order: SubscriptionOrder,
        after: Option<SubscriptionCursor>,
        limit: u32,
    ) -> ServiceResult<SubscriptionListPage> {
        let mut conn = self.services.store().conn().await?;
        let mut page = conn
            .subscriptions()
            .list_page(filter, order, after, limit, self.services.now())
            .await?;
        for item in &mut page.items {
            if let Some(provider) = &mut item.renewal_provider {
                *provider = crate::renewals::title_of(self.services, provider);
            }
        }
        Ok(page)
    }

    pub async fn delete_preview(
        &self,
        ids: &[SubscriptionId],
    ) -> ServiceResult<SubscriptionDeletePreview> {
        let ids = checked(ids, SUBSCRIPTION_PREVIEW_MAX)?;
        let summary = {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions()
                .delete_summary(&ids, self.services.now())
                .await?
        };
        let found: HashSet<SubscriptionId> = summary.found.into_iter().collect();
        Ok(SubscriptionDeletePreview {
            requested: ids.len(),
            found: found.len(),
            missing: ids.into_iter().filter(|id| !found.contains(id)).collect(),
            clients: summary.clients,
            active: summary.active,
            paid: summary.paid,
            paid_active: summary.paid_active,
            autorenew: summary.autorenew,
        })
    }

    pub async fn delete_many(
        &self,
        ids: &[SubscriptionId],
        actor: Actor,
    ) -> ServiceResult<SubscriptionBulkDelete> {
        let ids = checked(ids, SUBSCRIPTION_DELETE_MAX)?;
        super::staff_only(actor)?;
        let services = self.services.clone();
        let work = async move { services.subscriptions().delete_each(ids, actor).await };
        match tokio::spawn(work.in_current_span()).await {
            Ok(outcome) => outcome,
            Err(err) => match err.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(err) => Err(ServiceError::Internal(format!(
                    "удаление подписок прервано: {err}"
                ))),
            },
        }
    }

    async fn delete_each(
        &self,
        ids: Vec<SubscriptionId>,
        actor: Actor,
    ) -> ServiceResult<SubscriptionBulkDelete> {
        let live: HashSet<SubscriptionId> = {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions()
                .by_ids(&ids)
                .await?
                .into_iter()
                .filter(|s| s.ended_at.is_none())
                .map(|s| s.id)
                .collect()
        };
        let mut outcome = SubscriptionBulkDelete::default();
        for id in ids {
            if !live.contains(&id) {
                outcome.already.push(id);
                continue;
            }
            if let Some(reason) = &outcome.stopped {
                outcome.failed.push((
                    id,
                    ServiceError::rejected(SUBSCRIPTION_SKIPPED, format!("не удаляли: {reason}")),
                ));
                continue;
            }
            match self.end_one(id, actor, true).await {
                Ok(()) => outcome.deleted.push(id),
                Err(err) if err.code() == ENDED => outcome.already.push(id),
                Err(err) => {
                    if remna_down(&err) {
                        outcome.stopped = Some(err.to_string());
                    }
                    outcome.failed.push((id, err));
                }
            }
        }
        Ok(outcome)
    }
}
