use super::ClientOps;
use super::bulk_delete::checked;
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::events::DomainEvent;
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::jobs::JobPayload;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::Money;
use sn_store::{
    BalanceCounts, BalanceItem, BalanceItemStatus, BalanceOperation, BalanceProblem, ClientPerson,
    Db, NewBalanceOperation, StoreError, Tx, audit_entity, balance_audit,
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub const BALANCE_BATCH_MAX: usize = 1_000;
pub const BALANCE_MAX_MINOR: i64 = 100_000_000;
pub const BALANCE_REASON_MAX: usize = 300;
pub const BALANCE_RECENT: i64 = 20;
pub const BALANCE_CURRENCY: &str = "balance.currency";
pub const BALANCE_AMOUNT: &str = "balance.amount";
pub const BALANCE_REASON: &str = "balance.reason";
pub const BALANCE_REUSED: &str = "balance.operation_reused";
pub const BALANCE_NOBODY: &str = "balance.nobody";
pub const TEMPLATE_BALANCE_CREDIT: &str = "balance_admin_credit";
pub const TEMPLATE_BALANCE_DEBIT: &str = "balance_admin_debit";

#[derive(Debug, Clone)]
pub struct BulkBalance {
    pub operation_id: Uuid,
    pub ids: Vec<ClientId>,
    pub delta: Money,
    pub reason: String,
    pub notify: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalancePreviewRow {
    #[serde(flatten)]
    pub client: ClientPerson,
    pub balance: Money,
    pub after: Option<Money>,
    pub in_bot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalancePreview {
    pub clients: Vec<BalancePreviewRow>,
    pub missing: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalanceReportRow {
    #[serde(flatten)]
    pub client: ClientPerson,
    pub status: BalanceItemStatus,
    pub problem: Option<BalanceProblem>,
    pub balance: Option<Money>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalanceReport {
    pub id: Uuid,
    pub delta: Money,
    pub reason: String,
    pub notify: bool,
    pub created_at: DateTime<Utc>,
    pub admin: Option<String>,
    pub undone_at: Option<DateTime<Utc>>,
    pub undone_by: Option<String>,
    pub running: bool,
    pub missing: i64,
    pub counts: BalanceCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clients: Option<Vec<BalanceReportRow>>,
}

impl BalanceReport {
    fn of(operation: BalanceOperation, clients: Option<Vec<BalanceReportRow>>) -> Self {
        let counts = operation.counts;
        BalanceReport {
            id: operation.id,
            delta: operation.delta,
            reason: operation.reason,
            notify: operation.notify,
            created_at: operation.created_at,
            admin: operation.admin_email,
            undone_at: operation.undone_at,
            undone_by: operation.undone_by_email,
            running: counts.waiting > 0 || (operation.undone_at.is_some() && counts.done > 0),
            missing: (i64::from(operation.requested) - counts.total()).max(0),
            counts,
            clients,
        }
    }
}

fn nobody(client_id: ClientId) -> ClientPerson {
    ClientPerson {
        client_id,
        name: None,
        telegram_username: None,
        telegram_id: None,
        email: None,
    }
}

impl ClientOps<'_> {
    fn checked_delta(&self, delta: Money) -> ServiceResult<()> {
        let currency = self.services.settings().currency;
        if delta.currency != currency {
            return Err(ServiceError::rejected(
                BALANCE_CURRENCY,
                format!("баланс ведётся в {currency}"),
            ));
        }
        if delta.minor == 0 || delta.minor.unsigned_abs() > BALANCE_MAX_MINOR.unsigned_abs() {
            return Err(ServiceError::rejected(
                BALANCE_AMOUNT,
                format!(
                    "Сумма должна быть больше нуля и не больше {}",
                    format::money(Money::new(BALANCE_MAX_MINOR, currency))
                ),
            ));
        }
        Ok(())
    }

    pub async fn balance_preview(
        &self,
        ids: &[ClientId],
        delta: Money,
    ) -> ServiceResult<BalancePreview> {
        let ids = checked(ids, BALANCE_BATCH_MAX)?;
        self.checked_delta(delta)?;
        let mut conn = self.services.store().conn().await?;
        let now = conn.balance_operations().now(&ids, delta.currency).await?;
        let mut people = conn.clients().people(&ids).await?;
        Ok(BalancePreview {
            missing: ids.len() - now.len(),
            clients: now
                .into_iter()
                .map(|row| BalancePreviewRow {
                    client: people
                        .remove(&row.client_id)
                        .unwrap_or_else(|| nobody(row.client_id)),
                    balance: Money::new(row.balance_minor, delta.currency),
                    after: row
                        .balance_minor
                        .checked_add(delta.minor)
                        .filter(|after| *after >= 0)
                        .map(|after| Money::new(after, delta.currency)),
                    in_bot: row.in_bot,
                })
                .collect(),
        })
    }

    pub async fn start_balance_operation(
        &self,
        request: &BulkBalance,
        admin: AdminId,
    ) -> ServiceResult<BalanceReport> {
        let ids = checked(&request.ids, BALANCE_BATCH_MAX)?;
        let reason = request.reason.trim();
        if reason.is_empty() || reason.chars().count() > BALANCE_REASON_MAX {
            return Err(ServiceError::rejected(
                BALANCE_REASON,
                format!("Укажите причину, до {BALANCE_REASON_MAX} символов"),
            ));
        }
        let mut tx = self.services.store().begin().await?;
        if let Some(known) = tx.balance_operations().find(request.operation_id).await? {
            let items = tx.balance_operations().items(request.operation_id).await?;
            let asked: HashSet<ClientId> = ids.iter().copied().collect();
            let same = known.delta == request.delta
                && known.reason == reason
                && known.notify == request.notify
                && usize::try_from(known.requested).ok() == Some(ids.len())
                && items.iter().all(|item| asked.contains(&item.client_id));
            tx.commit().await?;
            if !same {
                return Err(ServiceError::rejected(
                    BALANCE_REUSED,
                    "Эта операция уже запущена с другими данными: закройте окно и начните заново",
                ));
            }
            return self.balance_operation(request.operation_id).await;
        }
        self.checked_delta(request.delta)?;
        let created = tx
            .balance_operations()
            .create(&NewBalanceOperation {
                id: request.operation_id,
                admin_id: admin,
                delta: request.delta,
                reason: reason.to_string(),
                notify: request.notify,
                requested: i32::try_from(ids.len()).unwrap_or(i32::MAX),
            })
            .await?;
        if !created {
            tx.rollback().await?;
            return Box::pin(self.start_balance_operation(request, admin)).await;
        }
        let added = tx
            .balance_operations()
            .add_clients(request.operation_id, &ids)
            .await?;
        if added == 0 {
            return Err(ServiceError::rejected(
                BALANCE_NOBODY,
                "Отмеченные клиенты уже удалены или не найдены",
            ));
        }
        tx.jobs()
            .enqueue(
                &JobPayload::BalanceOperation {
                    operation_id: request.operation_id,
                },
                None,
            )
            .await?;
        tx.commit().await?;
        self.balance_operation(request.operation_id).await
    }

    pub async fn undo_balance_operation(
        &self,
        id: Uuid,
        admin: AdminId,
    ) -> ServiceResult<BalanceReport> {
        let mut tx = self.services.store().begin().await?;
        if !tx.balance_operations().undo(id, admin).await? {
            return Err(ServiceError::NotFound("операция с балансом"));
        }
        tx.jobs()
            .enqueue(&JobPayload::BalanceOperation { operation_id: id }, None)
            .await?;
        tx.commit().await?;
        self.balance_operation(id).await
    }

    pub async fn balance_operation(&self, id: Uuid) -> ServiceResult<BalanceReport> {
        let mut conn = self.services.store().conn().await?;
        let operation = conn
            .balance_operations()
            .find(id)
            .await?
            .ok_or(ServiceError::NotFound("операция с балансом"))?;
        let items = conn.balance_operations().items(id).await?;
        let ids: Vec<ClientId> = items.iter().map(|item| item.client_id).collect();
        let mut people: HashMap<ClientId, ClientPerson> = conn.clients().people(&ids).await?;
        let currency = operation.delta.currency;
        let clients = items
            .into_iter()
            .map(|item| BalanceReportRow {
                client: people
                    .remove(&item.client_id)
                    .unwrap_or_else(|| nobody(item.client_id)),
                status: item.status,
                problem: item.problem,
                balance: item.balance_minor.map(|minor| Money::new(minor, currency)),
            })
            .collect();
        Ok(BalanceReport::of(operation, Some(clients)))
    }

    pub async fn balance_operations(&self) -> ServiceResult<Vec<BalanceReport>> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .balance_operations()
            .recent(BALANCE_RECENT)
            .await?
            .into_iter()
            .map(|operation| BalanceReport::of(operation, None))
            .collect())
    }

    pub async fn run_balance_operation(&self, id: Uuid) -> ServiceResult<()> {
        while self.balance_step(id).await? {}
        Ok(())
    }

    async fn balance_step(&self, id: Uuid) -> ServiceResult<bool> {
        let mut tx = self.services.store().begin().await?;
        if !tx.balance_operations().hold(id).await? {
            return Ok(false);
        }
        let Some(operation) = tx.balance_operations().find(id).await? else {
            return Ok(false);
        };
        let undo = operation.undone_at.is_some();
        let from = if undo {
            BalanceItemStatus::Done
        } else {
            BalanceItemStatus::Waiting
        };
        let Some(client) = tx.balance_operations().next(id, from).await? else {
            return Ok(false);
        };
        let item = match move_balance(&mut tx, &operation, client, undo).await {
            Ok(item) => item,
            Err(err) if err.is_retryable() => return Err(err),
            Err(err) => {
                tx.rollback().await?;
                tracing::warn!(operation = %id, client = client.0, error = %err, "баланс клиента не изменился");
                tx = self.services.store().begin().await?;
                tx.balance_operations().hold(id).await?;
                if tx.balance_operations().next(id, from).await? != Some(client) {
                    return Ok(true);
                }
                unchanged(client, undo, BalanceProblem::Failed, None)
            }
        };
        tx.balance_operations().settle(id, item).await?;
        tx.commit().await?;
        Ok(true)
    }
}

fn unchanged(
    client_id: ClientId,
    undo: bool,
    problem: BalanceProblem,
    balance_minor: Option<i64>,
) -> BalanceItem {
    BalanceItem {
        client_id,
        status: if undo {
            BalanceItemStatus::Stuck
        } else {
            BalanceItemStatus::Skipped
        },
        problem: Some(problem),
        balance_minor,
    }
}

async fn move_balance(
    tx: &mut Tx,
    operation: &BalanceOperation,
    client: ClientId,
    undo: bool,
) -> ServiceResult<BalanceItem> {
    match tx.clients().lock(client).await {
        Ok(_) => {}
        Err(StoreError::NotFound(_)) => {
            return Ok(unchanged(client, undo, BalanceProblem::Gone, None));
        }
        Err(err) => return Err(err.into()),
    }
    let currency = operation.delta.currency;
    let delta = if undo {
        Money::new(-operation.delta.minor, currency)
    } else {
        operation.delta
    };
    let admin = if undo {
        operation.undone_by
    } else {
        operation.admin_id
    };
    let (key, comment) = if undo {
        (
            format!("admin_bulk_undo:{}:{}", operation.id, client.0),
            format!("Отмена: {}", operation.reason),
        )
    } else {
        (
            format!("admin_bulk:{}:{}", operation.id, client.0),
            operation.reason.clone(),
        )
    };
    let appended = match tx
        .ledger()
        .append(&NewLedgerEntry {
            client_id: client,
            wallet: Wallet::Main,
            amount: delta,
            kind: LedgerKind::AdminAdjust,
            order_id: None,
            payment_id: None,
            admin_id: admin,
            comment: Some(comment),
            idempotency_key: Some(key),
        })
        .await
    {
        Ok(appended) => appended,
        Err(StoreError::InsufficientFunds) => {
            let now = tx.ledger().balance(client, Wallet::Main, currency).await?;
            return Ok(unchanged(
                client,
                undo,
                BalanceProblem::NotEnough,
                Some(now.minor),
            ));
        }
        Err(err) => return Err(err.into()),
    };
    if !appended.duplicate {
        tx.events()
            .push(&DomainEvent::BalanceChanged {
                client_id: client,
                wallet: Wallet::Main,
                kind: LedgerKind::AdminAdjust,
                delta,
            })
            .await?;
        let credit = operation.delta.minor > 0;
        let mut details = serde_json::json!({
            "amount": Money::new(operation.delta.minor.abs(), currency),
            "reason": operation.reason,
            "balance": appended.balance_after,
        });
        if !undo {
            details["notified"] = serde_json::Value::Bool(operation.notify);
        }
        let action = match (credit, undo) {
            (true, false) => balance_audit::CREDITED,
            (false, false) => balance_audit::DEBITED,
            (true, true) => balance_audit::CREDIT_UNDONE,
            (false, true) => balance_audit::DEBIT_UNDONE,
        };
        tx.audit()
            .record(&admin.map_or(Actor::System, Actor::Admin).audit(
                action,
                audit_entity::CLIENT,
                Some(client.0),
                details,
            ))
            .await?;
        if operation.notify && !undo {
            tx.jobs()
                .enqueue(
                    &JobPayload::Notify {
                        client_id: client,
                        template: if credit {
                            TEMPLATE_BALANCE_CREDIT
                        } else {
                            TEMPLATE_BALANCE_DEBIT
                        }
                        .into(),
                        params: serde_json::json!({
                            "amount": Money::new(operation.delta.minor.abs(), currency),
                        }),
                    },
                    None,
                )
                .await?;
        }
    }
    Ok(BalanceItem {
        client_id: client,
        status: if undo {
            BalanceItemStatus::Undone
        } else {
            BalanceItemStatus::Done
        },
        problem: None,
        balance_minor: Some(appended.balance_after.minor),
    })
}
