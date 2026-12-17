use super::{DevicesCut, Reissued, SubscriptionOps, ensure_live, linked_user};
use crate::Actor;
use crate::clients::remna_down;
use crate::error::{ServiceError, ServiceResult};
use crate::remna_transfer::LINK_TEMPLATE;
use serde::{Deserialize, Serialize};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_store::{Db, StoreError};
use std::collections::HashMap;
use tracing::Instrument;

pub const REISSUE_ALL_MAX: usize = 100;
pub const REISSUE_LIMIT: &str = "subscription.reissue_limit";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRow {
    pub id: SubscriptionId,
    pub tariff: Option<String>,
    pub current: Option<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkTarget {
    pub id: SubscriptionId,
    pub current: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    Changed,
    ChangedPartly,
    Already,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkOutcome {
    pub id: SubscriptionId,
    pub status: LinkStatus,
    pub url: Option<String>,
    pub problem: Option<String>,
    pub sent: bool,
}

impl LinkOutcome {
    fn without_link(id: SubscriptionId, status: LinkStatus, problem: String) -> Self {
        LinkOutcome {
            id,
            status,
            url: None,
            problem: Some(problem),
            sent: false,
        }
    }
}

impl SubscriptionOps<'_> {
    pub async fn links_for_reissue(&self, client_id: ClientId) -> ServiceResult<Vec<LinkRow>> {
        let (live, names) = self.live_with_names(client_id).await?;
        let mut down: Option<String> = None;
        let mut rows = Vec::with_capacity(live.len());
        for subscription in live {
            let mut row = LinkRow {
                id: subscription.id,
                tariff: names.get(&subscription.id).cloned(),
                current: None,
                problem: None,
            };
            let found = match (&down, linked_user(&subscription)) {
                (_, Err(err)) => Err(err),
                (Some(reason), Ok(_)) => {
                    row.problem = Some(reason.clone());
                    rows.push(row);
                    continue;
                }
                (None, Ok(user_id)) => match self.services.remna() {
                    Ok(remna) => self.fetch_user(&*remna, &subscription, user_id).await,
                    Err(err) => Err(err),
                },
            };
            match found {
                Ok(user) => row.current = Some(user.short_uuid),
                Err(err) => {
                    let reason = err.to_string();
                    if remna_down(&err) {
                        down = Some(reason.clone());
                    }
                    row.problem = Some(reason);
                }
            }
            rows.push(row);
        }
        Ok(rows)
    }

    async fn live_with_names(
        &self,
        client_id: ClientId,
    ) -> ServiceResult<(
        Vec<sn_domain::subscription::Subscription>,
        HashMap<SubscriptionId, String>,
    )> {
        let mut conn = self.services.store().conn().await?;
        conn.clients().get(client_id).await?;
        let mut live: Vec<_> = conn
            .subscriptions()
            .by_client(client_id)
            .await?
            .into_iter()
            .filter(|subscription| ensure_live(subscription).is_ok())
            .collect();
        live.sort_by_key(|subscription| subscription.id);
        let mut names = HashMap::new();
        for subscription in &live {
            let Some(tariff) = subscription.tariff_id else {
                continue;
            };
            match conn.tariffs().get(tariff).await {
                Ok(tariff) => {
                    names.insert(subscription.id, tariff.name);
                }
                Err(StoreError::NotFound(_)) => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok((live, names))
    }

    pub async fn reissue_links(
        &self,
        client_id: ClientId,
        targets: &[LinkTarget],
        notify: bool,
        actor: Actor,
    ) -> ServiceResult<Vec<LinkOutcome>> {
        super::staff_only(actor)?;
        if targets.is_empty() || targets.len() > REISSUE_ALL_MAX {
            return Err(ServiceError::rejected(
                REISSUE_LIMIT,
                format!("за один раз можно сменить от 1 до {REISSUE_ALL_MAX} ссылок"),
            ));
        }
        let (live, names) = self.live_with_names(client_id).await?;
        if targets
            .iter()
            .any(|target| !live.iter().any(|known| known.id == target.id))
        {
            return Err(ServiceError::rejected(
                "subscription.ended",
                "Список подписок изменился: закройте окно и откройте снова",
            ));
        }
        let services = self.services.clone();
        let targets = targets.to_vec();
        let work = async move {
            services
                .subscriptions()
                .reissue_each(client_id, targets, names, notify, actor)
                .await
        };
        match tokio::spawn(work.in_current_span()).await {
            Ok(outcome) => Ok(outcome),
            Err(err) => match err.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(err) => Err(ServiceError::Internal(format!(
                    "выпуск новых ссылок прерван: {err}"
                ))),
            },
        }
    }

    async fn reissue_each(
        &self,
        client_id: ClientId,
        targets: Vec<LinkTarget>,
        names: HashMap<SubscriptionId, String>,
        notify: bool,
        actor: Actor,
    ) -> Vec<LinkOutcome> {
        let mut outcome: Vec<LinkOutcome> = Vec::with_capacity(targets.len());
        let mut down: Option<String> = None;
        for target in targets {
            if outcome.iter().any(|done| done.id == target.id) {
                continue;
            }
            if let Some(reason) = &down {
                outcome.push(LinkOutcome::without_link(
                    target.id,
                    LinkStatus::Skipped,
                    format!("не меняли: {reason}"),
                ));
                continue;
            }
            match self.reissue_known(target.id, &target.current, actor).await {
                Ok(Reissued {
                    link,
                    changed,
                    trouble,
                }) => {
                    let status = match (changed, &trouble) {
                        (false, _) => LinkStatus::Already,
                        (true, None) => LinkStatus::Changed,
                        (true, Some(_)) => LinkStatus::ChangedPartly,
                    };
                    if trouble.as_ref().is_some_and(remna_down) {
                        down = trouble.as_ref().map(ToString::to_string);
                    }
                    let sent = notify
                        && changed
                        && self
                            .send_link(client_id, target.id, &link, names.get(&target.id))
                            .await;
                    outcome.push(LinkOutcome {
                        id: target.id,
                        status,
                        url: Some(link),
                        problem: trouble.map(|err| err.to_string()),
                        sent,
                    });
                }
                Err(err) => {
                    let reason = err.to_string();
                    if remna_down(&err) {
                        down = Some(reason.clone());
                    }
                    outcome.push(LinkOutcome::without_link(
                        target.id,
                        LinkStatus::Failed,
                        reason,
                    ));
                }
            }
        }
        outcome
    }

    async fn send_link(
        &self,
        client_id: ClientId,
        id: SubscriptionId,
        url: &str,
        tariff: Option<&String>,
    ) -> bool {
        let queued = async {
            let mut conn = self.services.store().conn().await?;
            conn.jobs()
                .enqueue(
                    &JobPayload::Notify {
                        client_id,
                        template: LINK_TEMPLATE.into(),
                        params: serde_json::json!({
                            "url": url,
                            "subscription_id": id,
                            "tariff": tariff,
                        }),
                    },
                    None,
                )
                .await
        };
        match queued.await {
            Ok(_) => true,
            Err(err) => {
                tracing::warn!(subscription = %id, error = %err, "новая ссылка клиенту не отправлена");
                false
            }
        }
    }
}

impl DevicesCut {
    pub(super) fn trouble(self) -> Option<ServiceError> {
        self.failed.into_iter().next().map(|(_, err)| err)
    }
}
