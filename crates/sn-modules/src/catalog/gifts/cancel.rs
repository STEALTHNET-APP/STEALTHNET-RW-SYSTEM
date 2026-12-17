use super::store::{self, PaidGift};
use super::{Gift, GiftError, GiftRejection, GiftStatus, normalize_code, rejected, settings};
use crate::catalog::{db_now, installation_currency};
use crate::context::{ModuleContext, PaymentRefund, PaymentRefunded, RefundBy};
use crate::error::ModuleError;
use serde::{Deserialize, Serialize};
use sn_domain::ids::{AdminId, ClientId, OrderId, PaymentId};
use sn_domain::money::{Amount, Currency};
use sn_domain::order::OrderStatus;
use sn_domain::payment::RefundMethod;
use sn_store::{ActorKind, AuditEntry, Db, Tx, audit_entity};
use std::collections::HashMap;
use uuid::Uuid;

pub const CANCELED_AUDIT: &str = "gifts.canceled";
pub const CANCEL_REQUESTED_AUDIT: &str = "gifts.cancel_requested";

const REASON_LIMIT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GiftCanceled {
    pub amount: Option<Amount>,
    pub pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CancelOrder {
    #[serde(default)]
    pub method: Option<RefundMethod>,
    #[serde(default)]
    pub outside: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub key: Option<Uuid>,
}

fn to_balance(payments: &[PaidGift], currency: Currency) -> Option<(PaymentId, Amount)> {
    let [payment] = payments else {
        return None;
    };
    (payment.fulfilled
        && !payment.pending
        && payment.left.minor > 0
        && payment.left.as_money().map(|m| m.currency) == Some(currency))
    .then_some((payment.payment_id, payment.left))
}

pub(super) async fn own_refunds(
    ctx: &ModuleContext,
    db: &mut impl Db,
    client_id: ClientId,
    gifts: &[Gift],
) -> Result<HashMap<OrderId, Amount>, ModuleError> {
    let active: Vec<OrderId> = gifts
        .iter()
        .filter(|g| g.status == GiftStatus::Active)
        .map(|g| g.order_id)
        .collect();
    if active.is_empty() || !settings(db).await?.client_cancel || !ctx.core.balance_spendable() {
        return Ok(HashMap::new());
    }
    if db.clients().get(client_id).await?.is_blocked() {
        return Ok(HashMap::new());
    }
    let currency = installation_currency(db).await?;
    Ok(store::paid_gifts(db, &active)
        .await?
        .into_iter()
        .filter_map(|(order, payments)| Some((order, to_balance(&payments, currency)?.1)))
        .collect())
}

fn check_unused(gift: &Gift, client: bool) -> Result<(), GiftError> {
    match gift.status {
        GiftStatus::Active => Ok(()),
        GiftStatus::Expired if client => rejected(GiftRejection::Expired),
        GiftStatus::Expired => Ok(()),
        GiftStatus::Redeemed => rejected(GiftRejection::Redeemed),
        GiftStatus::Canceled => rejected(GiftRejection::AlreadyCanceled),
    }
}

async fn record(
    tx: &mut Tx,
    by: RefundBy,
    action: &str,
    gift: &Gift,
    payment: Option<PaymentId>,
    amount: Option<Amount>,
) -> Result<(), GiftError> {
    let (actor_kind, actor_id) = match by {
        RefundBy::Client(id) => (ActorKind::Client, id.0),
        RefundBy::Admin(id) => (ActorKind::Admin, id.0),
    };
    tx.audit()
        .record(&AuditEntry {
            actor_kind,
            actor_id: Some(actor_id),
            action: action.into(),
            entity_kind: Some(audit_entity::CLIENT.into()),
            entity_id: Some(gift.giver_id.0),
            details: serde_json::json!({
                "code": gift.code,
                "tariff": gift.tariff_name,
                "order_id": gift.order_id,
                "payment_id": payment,
                "amount": amount,
            }),
            ip: None,
        })
        .await?;
    Ok(())
}

async fn refund(
    ctx: &ModuleContext,
    tx: &mut Tx,
    request: &PaymentRefund,
) -> Result<PaymentRefunded, GiftError> {
    match ctx.core.refund_payment(tx, request).await? {
        Ok(done) => Ok(done),
        Err(refusal) => rejected(GiftRejection::Refund(refusal)),
    }
}

enum OrderGate {
    Open,
    Refunded,
}

async fn order_gate(tx: &mut Tx, gift: &Gift) -> Result<OrderGate, GiftError> {
    let (status, pending) = store::order_state(tx, gift.order_id).await?;
    if status == OrderStatus::Refunded.as_str() {
        store::cancel_refunded(tx, gift.order_id).await?;
        return Ok(OrderGate::Refunded);
    }
    if pending {
        return rejected(GiftRejection::CancelPending);
    }
    Ok(OrderGate::Open)
}

async fn switch_off(tx: &mut Tx, gift: &Gift) -> Result<(), GiftError> {
    if store::cancel(tx, gift.id).await? {
        Ok(())
    } else {
        rejected(GiftRejection::AlreadyCanceled)
    }
}

pub async fn cancel_own(
    ctx: &ModuleContext,
    client_id: ClientId,
    raw_code: &str,
    expected: Amount,
) -> Result<GiftCanceled, GiftError> {
    let Some(code) = normalize_code(raw_code) else {
        return rejected(GiftRejection::NotFound);
    };
    let mut tx = ctx.store.begin().await?;
    if !settings(&mut tx).await?.client_cancel || !ctx.core.balance_spendable() {
        return rejected(GiftRejection::NotCancelable);
    }
    let now = db_now(&mut tx).await?;
    let gift = match store::lock_by_code(&mut tx, &code, now).await? {
        Some(gift) if gift.giver_id == client_id => gift,
        _ => return rejected(GiftRejection::NotFound),
    };
    check_unused(&gift, true)?;
    if tx.clients().get(client_id).await?.is_blocked() {
        return rejected(GiftRejection::NotCancelable);
    }
    if let OrderGate::Refunded = order_gate(&mut tx, &gift).await? {
        tx.commit().await?;
        return rejected(GiftRejection::AlreadyCanceled);
    }
    let currency = installation_currency(&mut tx).await?;
    let payments = store::paid_gifts(&mut tx, &[gift.order_id])
        .await?
        .remove(&gift.order_id)
        .unwrap_or_default();
    let Some((payment_id, amount)) = to_balance(&payments, currency) else {
        return rejected(GiftRejection::NotCancelable);
    };
    if amount != expected {
        return rejected(GiftRejection::AmountChanged);
    }
    let by = RefundBy::Client(client_id);
    let done = refund(
        ctx,
        &mut tx,
        &PaymentRefund {
            payment_id,
            method: RefundMethod::Balance,
            outside: false,
            reason: Some(format!("Клиент отменил подарочный код {}", gift.code)),
            key: None,
            by,
        },
    )
    .await?;
    switch_off(&mut tx, &gift).await?;
    record(
        &mut tx,
        by,
        CANCELED_AUDIT,
        &gift,
        Some(payment_id),
        Some(done.amount),
    )
    .await?;
    tx.commit().await?;
    Ok(GiftCanceled {
        amount: Some(done.amount),
        pending: false,
    })
}

pub async fn cancel_by_admin(
    ctx: &ModuleContext,
    admin: AdminId,
    gift_id: i64,
    order: &CancelOrder,
) -> Result<GiftCanceled, GiftError> {
    let mut tx = ctx.store.begin().await?;
    let now = db_now(&mut tx).await?;
    let Some(gift) = store::lock_by_id(&mut tx, gift_id, now).await? else {
        return rejected(GiftRejection::NotFound);
    };
    check_unused(&gift, false)?;
    if let OrderGate::Refunded = order_gate(&mut tx, &gift).await? {
        tx.commit().await?;
        return rejected(GiftRejection::AlreadyCanceled);
    }
    let by = RefundBy::Admin(admin);
    let payments = store::paid_gifts(&mut tx, &[gift.order_id])
        .await?
        .remove(&gift.order_id)
        .unwrap_or_default();
    let payment_id = match (payments.as_slice(), order.method) {
        ([], None) => None,
        ([payment], Some(_)) => Some(payment.payment_id),
        ([], Some(_)) | ([_], None) => return rejected(GiftRejection::AmountChanged),
        _ => return rejected(GiftRejection::SeveralPayments),
    };
    let reason = order
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map_or_else(
            || format!("Подарочный код {} отменён", gift.code),
            |r| r.chars().take(REASON_LIMIT).collect(),
        );
    let done = match (payment_id, order.method) {
        (Some(payment_id), Some(method)) => Some(
            refund(
                ctx,
                &mut tx,
                &PaymentRefund {
                    payment_id,
                    method,
                    outside: order.outside,
                    reason: Some(reason),
                    key: order.key,
                    by,
                },
            )
            .await?,
        ),
        _ => None,
    };
    let amount = done.map(|d| d.amount);
    let pending = done.is_some_and(|d| d.pending);
    let action = if pending {
        CANCEL_REQUESTED_AUDIT
    } else {
        switch_off(&mut tx, &gift).await?;
        CANCELED_AUDIT
    };
    record(&mut tx, by, action, &gift, payment_id, amount).await?;
    tx.commit().await?;
    Ok(GiftCanceled { amount, pending })
}
