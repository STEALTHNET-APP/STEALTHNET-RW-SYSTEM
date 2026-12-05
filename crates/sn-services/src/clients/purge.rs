use super::ClientOps;
use super::bulk_delete::remna_down;
use crate::error::{ServiceError, ServiceResult};
use crate::remna_sync::same_user;
use crate::subscriptions::with_subscription_lock;
use serde::Serialize;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::subscription::RemnaLink;
use sn_remnawave::RemnawaveApi;
use sn_store::{Db, RemnaLeftover};
use std::time::{Duration, Instant};

pub const PURGE_BATCH: i64 = 500;
pub const PURGE_BUDGET: Duration = Duration::from_secs(20);
pub const REMNA_BATCH: i64 = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PurgeRun {
    pub clients: u64,
    pub rows: u64,
    pub more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RemnaCleanup {
    pub deleted: u64,
    pub foreign: u64,
    pub forgotten: u64,
    pub failed: u64,
    pub error: Option<String>,
}

enum Dropped {
    Deleted,
    Foreign,
}

async fn drop_user(remna: &dyn RemnawaveApi, left: &RemnaLeftover) -> ServiceResult<Dropped> {
    let user = match remna.get_user(left.user_id).await {
        Ok(user) => user,
        Err(err) if err.is_not_found() => return Ok(Dropped::Deleted),
        Err(err) => return Err(ServiceError::from(err)),
    };
    let link = RemnaLink {
        user_id: left.user_id,
        username: left.username.clone().unwrap_or_default(),
        short_uuid: left.short_uuid.clone(),
    };
    if !same_user(&link, &user) {
        return Ok(Dropped::Foreign);
    }
    match remna.delete_user(left.user_id).await {
        Ok(()) => Ok(Dropped::Deleted),
        Err(err) if err.is_not_found() => Ok(Dropped::Deleted),
        Err(err) => Err(ServiceError::from(err)),
    }
}

impl ClientOps<'_> {
    pub async fn purge_deleted(&self, batch: i64, budget: Duration) -> ServiceResult<PurgeRun> {
        let started = Instant::now();
        let mut run = PurgeRun::default();
        loop {
            let mut tx = self.services.store().begin().await?;
            let ids = tx.clients().unpurged(batch).await?;
            if ids.is_empty() {
                tx.rollback().await?;
                return Ok(run);
            }
            let report = tx.clients().purge(&ids).await?;
            tx.commit().await?;
            run.clients += report.clients;
            run.rows += report.rows + report.identities;
            if started.elapsed() >= budget {
                run.more = true;
                return Ok(run);
            }
        }
    }

    pub async fn drop_remna_leftovers(
        &self,
        client: Option<ClientId>,
        limit: i64,
    ) -> ServiceResult<RemnaCleanup> {
        let leftovers = {
            let mut conn = self.services.store().conn().await?;
            conn.clients()
                .remna_leftovers(client, SubscriptionId(0), limit)
                .await?
        };
        let mut cleanup = RemnaCleanup::default();
        if leftovers.is_empty() {
            return Ok(cleanup);
        }
        let remna = self.services.remna()?;
        for left in &leftovers {
            let dropped = with_subscription_lock(self.services, left.subscription_id, async {
                drop_user(remna.as_ref(), left).await
            })
            .await;
            match dropped {
                Ok(Dropped::Deleted) => cleanup.deleted += 1,
                Ok(Dropped::Foreign) => cleanup.foreign += 1,
                Err(err) => {
                    cleanup.failed += 1;
                    cleanup.error = Some(err.to_string());
                    if remna_down(&err) {
                        break;
                    }
                    continue;
                }
            }
            let mut conn = self.services.store().conn().await?;
            if conn.clients().forget_remna(left.subscription_id).await? {
                cleanup.forgotten += 1;
            }
        }
        Ok(cleanup)
    }

    pub(super) async fn forget_in_remna(&self, id: ClientId) {
        match self.drop_remna_leftovers(Some(id), REMNA_BATCH).await {
            Ok(RemnaCleanup { error: None, .. }) | Err(ServiceError::RemnaNotConfigured(_)) => {}
            Ok(RemnaCleanup {
                error: Some(error), ..
            }) => {
                tracing::warn!(client = %id, error, "пользователи Remnawave закрытых подписок удалённого клиента удалятся при следующей уборке");
            }
            Err(err) => {
                tracing::warn!(client = %id, error = %err, "пользователи Remnawave закрытых подписок удалённого клиента удалятся при следующей уборке");
            }
        }
    }
}
