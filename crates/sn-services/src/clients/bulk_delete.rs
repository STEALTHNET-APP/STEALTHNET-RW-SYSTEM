use super::ClientOps;
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use sn_domain::ids::ClientId;
use sn_domain::money::Money;
use sn_remnawave::RemnaError;
use sn_store::Db;
use std::collections::HashSet;
use tracing::Instrument;

pub const DELETE_BATCH_MAX: usize = 50;
pub const DELETE_PREVIEW_MAX: usize = 1_000;
pub const BULK_LIMIT: &str = "client.bulk_limit";
pub const REMNA_SKIPPED: &str = "client.remna_skipped";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeletePreview {
    pub requested: usize,
    pub found: usize,
    pub missing: Vec<ClientId>,
    pub remna_users: i64,
    pub active: i64,
    pub active_trial: i64,
    pub balance_clients: i64,
    pub balance: Money,
    pub paid_clients: i64,
    pub paid: Money,
    pub autorenew: i64,
}

impl DeletePreview {
    pub fn hide_balance(&mut self) {
        self.balance_clients = 0;
        self.balance = Money::zero(self.balance.currency);
    }

    pub fn hide_payments(&mut self) {
        self.paid_clients = 0;
        self.paid = Money::zero(self.paid.currency);
    }
}

#[derive(Debug, Default)]
pub struct BulkDelete {
    pub deleted: Vec<ClientId>,
    pub failed: Vec<(ClientId, ServiceError)>,
}

pub(super) fn checked(ids: &[ClientId], max: usize) -> ServiceResult<Vec<ClientId>> {
    let mut seen = HashSet::new();
    let ids: Vec<ClientId> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
    if ids.is_empty() {
        return Err(ServiceError::rejected(
            BULK_LIMIT,
            "не выбрано ни одного клиента",
        ));
    }
    if ids.len() > max {
        return Err(ServiceError::rejected(
            BULK_LIMIT,
            format!("за один раз можно передать не больше {max} клиентов"),
        ));
    }
    Ok(ids)
}

pub(crate) fn remna_down(err: &ServiceError) -> bool {
    match err {
        ServiceError::RemnaNotConfigured(_) => true,
        ServiceError::Remna(err) => matches!(
            err,
            RemnaError::NotConfigured(_)
                | RemnaError::Unauthorized(_)
                | RemnaError::RateLimited
                | RemnaError::Timeout
                | RemnaError::Unavailable(_)
                | RemnaError::Dropped
                | RemnaError::Redirected(_)
                | RemnaError::Server {
                    status: 502..=504,
                    ..
                }
        ),
        _ => false,
    }
}

impl ClientOps<'_> {
    pub async fn delete_preview(&self, ids: &[ClientId]) -> ServiceResult<DeletePreview> {
        let ids = checked(ids, DELETE_PREVIEW_MAX)?;
        let currency = self.services.settings().currency;
        let summary = {
            let mut conn = self.services.store().conn().await?;
            conn.clients()
                .delete_summary(&ids, self.services.now(), currency)
                .await?
        };
        let found: HashSet<ClientId> = summary.found.iter().copied().collect();
        Ok(DeletePreview {
            requested: ids.len(),
            found: found.len(),
            missing: ids.into_iter().filter(|id| !found.contains(id)).collect(),
            remna_users: summary.remna_users,
            active: summary.active,
            active_trial: summary.active_trial,
            balance_clients: summary.balance_clients,
            balance: Money::new(summary.balance_minor, currency),
            paid_clients: summary.paid_clients,
            paid: Money::new(summary.paid_minor, currency),
            autorenew: summary.autorenew,
        })
    }

    pub async fn delete_many(&self, ids: &[ClientId], actor: Actor) -> ServiceResult<BulkDelete> {
        let ids = checked(ids, DELETE_BATCH_MAX)?;
        let services = self.services.clone();
        let work = async move { services.clients().delete_each(ids, actor).await };
        match tokio::spawn(work.in_current_span()).await {
            Ok(outcome) => Ok(outcome),
            Err(err) => match err.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(err) => Err(ServiceError::Internal(format!(
                    "удаление клиентов прервано: {err}"
                ))),
            },
        }
    }

    async fn delete_each(&self, ids: Vec<ClientId>, actor: Actor) -> BulkDelete {
        let mut outcome = BulkDelete::default();
        let mut paused: Option<(String, HashSet<ClientId>)> = None;
        for id in ids.iter().copied() {
            if let Some((reason, waiting)) = &paused
                && waiting.contains(&id)
            {
                outcome.failed.push((
                    id,
                    ServiceError::rejected(REMNA_SKIPPED, format!("не удаляли: {reason}")),
                ));
                continue;
            }
            match self.delete_patiently(id, actor, true).await {
                Ok(()) => outcome.deleted.push(id),
                Err(err) => {
                    if paused.is_none() && remna_down(&err) {
                        let waiting = self.with_remna_users(&ids).await;
                        paused = Some((err.to_string(), waiting));
                    }
                    outcome.failed.push((id, err));
                }
            }
        }
        outcome
    }

    async fn with_remna_users(&self, ids: &[ClientId]) -> HashSet<ClientId> {
        let found = match self.services.store().conn().await {
            Ok(mut conn) => conn
                .clients()
                .with_remna_users(ids)
                .await
                .map_err(ServiceError::from),
            Err(err) => Err(ServiceError::from(err)),
        };
        match found {
            Ok(found) => found.into_iter().collect(),
            Err(err) => {
                tracing::warn!(error = %err, "не удалось узнать, кому из клиентов нужна Remnawave, остальных не трогаем");
                ids.iter().copied().collect()
            }
        }
    }
}
