use super::{SubscriptionOps, actions};
use crate::autorenew::AUTORENEW_METHOD;
use crate::checkout::{cancel_at_providers, cancel_if_unpaid};
use crate::error::{ServiceError, ServiceResult};
use crate::renewals::CancelSource;
use crate::services::Services;
use crate::{Actor, grace};
use chrono::{DateTime, Utc};
use serde_json::json;
use sn_domain::client::proven_identities;
use sn_domain::ids::{ClientId, OrderId, PaymentId, SubscriptionId};
use sn_domain::payment::{CLIENT_CANCELED_REASON, PaymentStatus};
use sn_domain::subscription::{
    AdminStatus, Subscription, SubscriptionKind, SubscriptionStatus, admin_status,
};
use sn_store::{Db, LockSpace, StoreError, Tx, audit_entity};

pub const OWN_NAME_MAX: usize = 30;
pub const NAME_LONG: &str = "subscription.name_long";
pub const NAME_SYMBOLS: &str = "subscription.name_symbols";
pub const ARCHIVE_ACTIVE: &str = "subscription.archive_active";
pub const DELETE_OFF: &str = "subscription.delete_off";
pub const DELETE_DISABLED: &str = "subscription.delete_disabled";
pub const DELETE_PAYING: &str = "subscription.delete_paying";
pub const DELETE_CONFIRM: &str = "subscription.delete_confirm";
pub const DELETE_RENEWAL: &str = "subscription.delete_renewal";
pub const DELETE_UNREACHABLE: &str = "subscription.delete_unreachable";

const fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
    )
}

fn own_name(raw: &str) -> ServiceResult<Option<String>> {
    let name = raw.trim();
    if name.chars().any(|c| c.is_control() || hidden(c)) {
        return Err(ServiceError::rejected(
            NAME_SYMBOLS,
            "В названии есть невидимые знаки, наберите его заново",
        ));
    }
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > OWN_NAME_MAX {
        return Err(ServiceError::rejected(
            NAME_LONG,
            format!("Название не длиннее {OWN_NAME_MAX} знаков"),
        ));
    }
    Ok(Some(name).filter(|name| !name.is_empty()))
}

fn gone() -> ServiceError {
    ServiceError::NotFound("подписка")
}

fn paying() -> ServiceError {
    ServiceError::rejected(
        DELETE_PAYING,
        "По этой подписке ещё идёт оплата. Удалить её можно, когда оплата закончится",
    )
}

fn disabled() -> ServiceError {
    ServiceError::rejected(
        DELETE_DISABLED,
        "Эта подписка отключена, удалить её может только поддержка",
    )
}

async fn cancel_invoices(
    services: &Services,
    tx: &mut Tx,
    id: SubscriptionId,
) -> ServiceResult<Vec<PaymentId>> {
    let orders: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, status FROM orders WHERE subscription_id = $1 \
         AND status IN ('pending', 'paid', 'review') ORDER BY id",
    )
    .bind(id.0)
    .fetch_all(tx.conn())
    .await?;
    if orders.iter().any(|(_, status)| status != "pending") {
        return Err(paying());
    }
    let ctx = services.module_context();
    let mut canceled = Vec::new();
    for (order, _) in orders {
        let order = OrderId(order);
        for payment in tx.payments().for_order(order).await? {
            if payment.status != PaymentStatus::Pending {
                continue;
            }
            if payment.method.as_deref() == Some(AUTORENEW_METHOD) {
                return Err(paying());
            }
            match tx
                .payments()
                .transition(
                    payment.id,
                    PaymentStatus::Canceled,
                    None,
                    Some(CLIENT_CANCELED_REASON),
                )
                .await
            {
                Ok(change) if change.applied() => canceled.push(payment.id),
                Ok(_) | Err(StoreError::Invalid(_)) => return Err(paying()),
                Err(err) => return Err(err.into()),
            }
        }
        if !cancel_if_unpaid(services.modules(), &ctx, tx, order).await? {
            return Err(paying());
        }
    }
    Ok(canceled)
}

async fn keep_trial_used(
    tx: &mut Tx,
    subscription: &Subscription,
    each_variant: bool,
) -> ServiceResult<()> {
    if each_variant && subscription.kind != SubscriptionKind::Trial {
        return Ok(());
    }
    let client = subscription.client_id;
    let identities = proven_identities(tx.clients().identities(client).await?);
    tx.trials().claim(client, &identities).await?;
    Ok(())
}

impl SubscriptionOps<'_> {
    async fn own_live(&self, id: SubscriptionId, client: ClientId) -> ServiceResult<Subscription> {
        let subscription = self.owned(id, Actor::Client(client)).await?;
        super::ensure_live(&subscription)?;
        Ok(subscription)
    }

    pub async fn rename_own(
        &self,
        id: SubscriptionId,
        client: ClientId,
        name: &str,
    ) -> ServiceResult<Option<String>> {
        let subscription = self.own_live(id, client).await?;
        let name = own_name(name)?;
        if subscription.client_name == name {
            return Ok(name);
        }
        let mut tx = self.services.store().begin().await?;
        tx.subscriptions()
            .set_client_name(id, name.as_deref())
            .await?;
        tx.audit()
            .record(&Actor::Client(client).audit(
                actions::RENAMED,
                audit_entity::SUBSCRIPTION,
                Some(id.0),
                json!({ "before": subscription.client_name, "after": name }),
            ))
            .await?;
        tx.commit().await?;
        Ok(name)
    }

    pub async fn archive_own(
        &self,
        id: SubscriptionId,
        client: ClientId,
        archived: bool,
    ) -> ServiceResult<()> {
        let subscription = self.own_live(id, client).await?;
        if subscription.archived_at.is_some() == archived {
            return Ok(());
        }
        let now = self.services.now();
        if archived {
            self.ensure_over(&subscription, now).await?;
            let linked = {
                let mut conn = self.services.store().conn().await?;
                crate::renewals::live_link(&mut conn, id).await?.is_some()
            };
            if linked || subscription.autorenew.enabled {
                self.set_autorenew(id, false, None, Actor::Client(client))
                    .await?;
            }
        }
        let mut tx = self.services.store().begin().await?;
        let current = tx.subscriptions().lock(id).await?;
        if archived && current.mirror.expire_at != subscription.mirror.expire_at {
            return Err(still_works());
        }
        tx.subscriptions()
            .set_archived(id, archived.then_some(now))
            .await?;
        tx.audit()
            .record(&Actor::Client(client).audit(
                if archived {
                    actions::ARCHIVED
                } else {
                    actions::UNARCHIVED
                },
                audit_entity::SUBSCRIPTION,
                Some(id.0),
                json!({ "expire_at": current.mirror.expire_at }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn ensure_over(
        &self,
        subscription: &Subscription,
        now: DateTime<Utc>,
    ) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        let over = admin_status(Some(subscription), false, now) == AdminStatus::Expired
            && grace::view_of(&mut conn, subscription).await?.is_none();
        if over { Ok(()) } else { Err(still_works()) }
    }

    pub async fn delete_own(
        &self,
        id: SubscriptionId,
        client: ClientId,
        loss_accepted: bool,
    ) -> ServiceResult<()> {
        let settings = self.services.settings();
        let subscription = self.owned(id, Actor::Client(client)).await?;
        if subscription.ended_at.is_some() {
            return Err(gone());
        }
        if !settings.client_access.self_delete {
            return Err(ServiceError::rejected(
                DELETE_OFF,
                "Удаление подписок выключено, напишите в поддержку",
            ));
        }
        self.services
            .renewals()
            .ensure_cancellable(id)
            .await
            .map_err(|err| match err {
                ServiceError::NotFound(_) => ServiceError::rejected(
                    DELETE_RENEWAL,
                    "Автопродление этой подписки не отключить отсюда. Напишите в поддержку, и подписку удалят",
                ),
                other => other,
            })?;

        let actor = Actor::Client(client);
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::AutoRenew, id.0).await?;
        tx.lock(LockSpace::Subscription, id.0).await?;
        let canceled = cancel_invoices(self.services, &mut tx, id).await?;
        let now = self.services.now();
        let renewal =
            crate::renewals::release(&mut tx, id, CancelSource::Client, actor, now).await?;
        let current = tx.subscriptions().lock(id).await?;
        if current.ended_at.is_some() || current.client_id != client {
            return Err(gone());
        }
        if tx.clients().get(client).await?.is_blocked() {
            return Err(ServiceError::Forbidden);
        }
        if current.mirror.status == Some(SubscriptionStatus::Disabled) {
            return Err(disabled());
        }
        let ran_out = match current.mirror.expire_at {
            Some(at) => at <= now,
            None => current.remna.is_none(),
        };
        let over = ran_out || grace::view_of(&mut tx, &current).await?.is_some();
        if !over && !loss_accepted {
            return Err(ServiceError::rejected(
                DELETE_CONFIRM,
                "Подписка ещё действует. Обновите страницу и подтвердите, что оставшийся срок пропадёт",
            ));
        }
        self.drop_remna_user(&current).await?;

        grace::close(&mut tx, &[id]).await?;
        keep_trial_used(&mut tx, &current, settings.trial.each_variant).await?;
        if !tx.subscriptions().end_by_client(id, now).await? {
            return Err(gone());
        }
        tx.audit()
            .record(&actor.audit(
                actions::DELETED,
                audit_entity::SUBSCRIPTION,
                Some(id.0),
                json!({
                    "name": current.client_name,
                    "remna_user_id": current.remna.as_ref().map(|l| l.user_id),
                    "remna_username": current.remna.as_ref().map(|l| l.username.clone()),
                    "expire_at": current.mirror.expire_at,
                    "canceled_payments": canceled,
                }),
            ))
            .await?;
        tx.commit().await?;

        self.cancel_added_notice(&current).await;
        cancel_at_providers(self.services, &canceled).await;
        if let Some(link) = renewal
            && let Err(err) = self
                .services
                .renewals()
                .cancel_link(link, CancelSource::Client, actor)
                .await
        {
            tracing::warn!(subscription = %id, error = %err, "клиент удалил подписку, автопродление в платёжной системе отменим при сверке");
        }
        Ok(())
    }

    async fn drop_remna_user(&self, subscription: &Subscription) -> ServiceResult<()> {
        let Some(link) = &subscription.remna else {
            return Ok(());
        };
        let unreachable = |err: &dyn std::fmt::Display| {
            tracing::warn!(subscription = %subscription.id, error = %err, "клиент удаляет подписку, Remnawave не ответила");
            ServiceError::rejected(
                DELETE_UNREACHABLE,
                "Сервер не ответил, подписка осталась. Попробуйте ещё раз через минуту",
            )
        };
        let remna = self.services.remna().map_err(|err| unreachable(&err))?;
        match remna.get_user(link.user_id).await {
            Ok(user) if user.status == sn_remnawave::UserStatus::Disabled => {
                return Err(disabled());
            }
            Ok(_) => {}
            Err(err) if err.is_not_found() => return Ok(()),
            Err(err) => return Err(unreachable(&err)),
        }
        match remna.delete_user(link.user_id).await {
            Ok(()) => Ok(()),
            Err(err) if err.is_not_found() => Ok(()),
            Err(err) => Err(unreachable(&err)),
        }
    }
}

fn still_works() -> ServiceError {
    ServiceError::rejected(
        ARCHIVE_ACTIVE,
        "В архив можно убрать только закончившуюся подписку",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn название_чистится_и_проверяется() {
        assert_eq!(
            own_name("  Моя   семья ").unwrap().as_deref(),
            Some("Моя семья")
        );
        assert_eq!(own_name("   ").unwrap(), None);
        assert!(own_name(&"я".repeat(30)).unwrap().is_some());
        assert_eq!(own_name(&"я".repeat(31)).unwrap_err().code(), NAME_LONG);
        for bad in ["a\u{0}b", "a\nb", "a\u{202e}b", "a\u{200b}b"] {
            assert_eq!(own_name(bad).unwrap_err().code(), NAME_SYMBOLS, "{bad:?}");
        }
        assert_eq!(own_name("Дом 👨‍👩‍👧").unwrap().as_deref(), Some("Дом 👨‍👩‍👧"));
    }
}
