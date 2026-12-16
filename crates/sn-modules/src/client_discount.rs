use crate::catalog::db_now;
use crate::error::ModuleError;
use chrono::{DateTime, Utc};
use sn_domain::ids::{ClientId, OrderId, TariffId};
use sn_domain::order::Order;
use sn_domain::payment::Payment;
use sn_domain::pricing::personal_line;
use sn_domain::promotion::PromotionTerms;
use sn_domain::{client_discount, lang};
use sn_store::{
    ActorKind, AuditEntry, Db, DiscountUsage, DiscountUseStatus, LockSpace, StoreResult, Tx,
    audit_entity,
};

pub const AGAIN_AUDIT: &str = "client.discount_again";
pub const TEMPLATE: &str = "personal_discount";

pub async fn terms_for(
    db: &mut impl Db,
    client: ClientId,
    tariff: TariffId,
    now: DateTime<Utc>,
) -> StoreResult<Option<PromotionTerms>> {
    let discounts = db.client_discounts().usable(client, now).await?;
    Ok(client_discount::best_for(&discounts, tariff, now))
}

pub async fn locked_terms(
    tx: &mut Tx,
    client: ClientId,
    tariff: TariffId,
    now: DateTime<Utc>,
) -> StoreResult<Option<PromotionTerms>> {
    if terms_for(tx, client, tariff, now).await?.is_none() {
        return Ok(None);
    }
    tx.lock(LockSpace::Client, client.0).await?;
    terms_for(tx, client, tariff, now).await
}

fn gone() -> ModuleError {
    ModuleError::Invalid(
        lang::pick(
            "Личная скидка уже использована или отменена. Откройте оплату ещё раз: цена обновится.",
            "Your personal discount has already been used or cancelled. Open the payment again to see the new price.",
        )
        .into(),
    )
}

pub async fn replacement_candidates(
    tx: &mut Tx,
    order: &Order,
) -> Result<Vec<OrderId>, ModuleError> {
    let Some((id, _)) = personal_line(&order.quote) else {
        return Ok(Vec::new());
    };
    let Some(record) = tx.client_discounts().find(id).await? else {
        return Ok(Vec::new());
    };
    if !record.discount.once {
        return Ok(Vec::new());
    }
    let now = db_now(tx).await?;
    Ok(tx
        .client_discounts()
        .unpaid_holds(id, now, order.id)
        .await?)
}

pub async fn superseded(tx: &mut Tx, order: &Order) -> Result<Vec<OrderId>, ModuleError> {
    if personal_line(&order.quote).is_none() {
        return Ok(Vec::new());
    }
    tx.lock(LockSpace::Client, order.client_id.0).await?;
    if tx.client_discounts().use_of(order.id).await?.is_some() {
        return Ok(Vec::new());
    }
    replacement_candidates(tx, order).await
}

pub async fn release_held(tx: &mut Tx, orders: &[OrderId]) -> Result<(), ModuleError> {
    for order in orders {
        tx.client_discounts()
            .move_use(
                *order,
                &[DiscountUseStatus::Reserved],
                DiscountUseStatus::Released,
            )
            .await?;
    }
    Ok(())
}

pub async fn restore_held(tx: &mut Tx, orders: &[OrderId]) -> Result<(), ModuleError> {
    for order in orders {
        tx.client_discounts()
            .move_use(
                *order,
                &[DiscountUseStatus::Released],
                DiscountUseStatus::Reserved,
            )
            .await?;
    }
    Ok(())
}

pub async fn released(tx: &mut Tx, order: &Order) -> Result<(), ModuleError> {
    if personal_line(&order.quote).is_some() {
        release_held(tx, &[order.id]).await?;
    }
    Ok(())
}

pub async fn returned(tx: &mut Tx, order: &Order) -> Result<(), ModuleError> {
    if personal_line(&order.quote).is_some() {
        tx.client_discounts()
            .move_use(
                order.id,
                &[DiscountUseStatus::Reserved, DiscountUseStatus::Used],
                DiscountUseStatus::Released,
            )
            .await?;
    }
    Ok(())
}

pub async fn held(
    tx: &mut Tx,
    order: &Order,
    until: Option<DateTime<Utc>>,
) -> Result<(), ModuleError> {
    let Some((id, _)) = personal_line(&order.quote) else {
        return Ok(());
    };
    tx.lock(LockSpace::Client, order.client_id.0).await?;
    if tx.client_discounts().use_of(order.id).await?.is_some() {
        return Ok(());
    }
    let record = tx
        .client_discounts()
        .find(id)
        .await?
        .filter(|record| record.client_id == order.client_id && record.revoked_at.is_none())
        .ok_or_else(gone)?;
    if record.discount.once && busy(tx, id, order.id).await?.busy() {
        return Err(gone());
    }
    tx.client_discounts()
        .add_use(id, order.id, DiscountUseStatus::Reserved, until)
        .await?;
    Ok(())
}

pub async fn taken(
    tx: &mut Tx,
    order: &Order,
    until: Option<DateTime<Utc>>,
) -> Result<(), ModuleError> {
    let unpaid = superseded(tx, order).await?;
    release_held(tx, &unpaid).await?;
    held(tx, order, until).await
}

async fn busy(tx: &mut Tx, id: i64, order: OrderId) -> Result<DiscountUsage, ModuleError> {
    let now = db_now(tx).await?;
    Ok(tx.client_discounts().usage(id, now, &[order]).await?)
}

pub async fn spent(tx: &mut Tx, order: &Order, payment: &Payment) -> Result<(), ModuleError> {
    let Some((id, percent)) = personal_line(&order.quote) else {
        return Ok(());
    };
    tx.lock(LockSpace::Client, order.client_id.0).await?;
    let before = tx.client_discounts().use_of(order.id).await?;
    if before.is_some_and(|held| held.status == DiscountUseStatus::Used) {
        return Ok(());
    }
    let once = tx
        .client_discounts()
        .find(id)
        .await?
        .is_some_and(|record| record.discount.once);
    if once {
        let usage = busy(tx, id, order.id).await?;
        if usage.used > 0 {
            tracing::warn!(order = %order.id, discount = id, "разовая личная скидка использована ещё раз поздней оплатой счёта");
            tx.audit()
                .record(&AuditEntry {
                    actor_kind: ActorKind::System,
                    actor_id: None,
                    action: AGAIN_AUDIT.into(),
                    entity_kind: Some(audit_entity::ORDER.into()),
                    entity_id: Some(order.id.0),
                    details: serde_json::json!({
                        "client_id": order.client_id,
                        "payment_id": payment.id,
                        "percent": percent,
                        "used": usage.used,
                    }),
                    ip: None,
                })
                .await?;
        }
    }
    if before.is_some() {
        tx.client_discounts()
            .move_use(
                order.id,
                &[DiscountUseStatus::Reserved, DiscountUseStatus::Released],
                DiscountUseStatus::Used,
            )
            .await?;
    } else {
        tx.client_discounts()
            .add_use(id, order.id, DiscountUseStatus::Used, None)
            .await?;
    }
    Ok(())
}
