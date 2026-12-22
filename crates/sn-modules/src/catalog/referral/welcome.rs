use super::terms::{FriendBonus, Terms};
use super::{earns_referral, numbers, reversal_for, rewards, store, terms};
use crate::catalog::{antibot, installation_currency, start_param};
use crate::context::{ModuleContext, Notification};
use crate::error::ModuleError;
use serde::Serialize;
use sn_domain::events::DomainEvent;
use sn_domain::format;
use sn_domain::ids::{ClientId, PaymentId};
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Amount, Currency, Money, PayCurrency};
use sn_domain::payment::{NoticeKind, Payment, PaymentStatus, ProviderId};
use sn_store::{Db, LockSpace, NewPaymentNotice, StoreError, StoreResult, Tx};

pub const TEMPLATE_WELCOME: &str = "referral_welcome";
pub const TEMPLATE_WELCOME_DAYS: &str = "referral_welcome_days";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WelcomeOffer {
    #[serde(flatten)]
    pub bonus: FriendBonus,
    pub left: u32,
}

async fn done(db: &mut impl Db, payment_id: PaymentId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM referral_welcome_payments WHERE payment_id = $1)",
    )
    .bind(payment_id.0)
    .fetch_one(db.conn())
    .await?)
}

async fn mark(db: &mut impl Db, payment_id: PaymentId) -> StoreResult<bool> {
    let marked = sqlx::query(
        "INSERT INTO referral_welcome_payments (payment_id) VALUES ($1) ON CONFLICT (payment_id) DO NOTHING",
    )
    .bind(payment_id.0)
    .execute(db.conn())
    .await?;
    Ok(marked.rows_affected() > 0)
}

async fn refunded_minor(db: &mut impl Db, payment: &Payment) -> StoreResult<i64> {
    match payment.status {
        PaymentStatus::Refunded => Ok(payment.amount.minor),
        _ => store::refunded_minor(db, payment.id).await,
    }
}

async fn change(
    tx: &mut Tx,
    payment: &Payment,
    amount: Money,
    kind: LedgerKind,
    comment: String,
    key: String,
) -> Result<bool, ModuleError> {
    let appended = tx
        .ledger()
        .append(&NewLedgerEntry {
            client_id: payment.client_id,
            wallet: Wallet::Main,
            amount,
            kind,
            order_id: None,
            payment_id: Some(payment.id),
            admin_id: None,
            comment: Some(comment),
            idempotency_key: Some(key),
        })
        .await?;
    if appended.duplicate {
        return Ok(false);
    }
    tx.events()
        .push(&DomainEvent::BalanceChanged {
            client_id: payment.client_id,
            wallet: Wallet::Main,
            kind,
            delta: amount,
        })
        .await?;
    Ok(true)
}

async fn suits(
    db: &mut impl Db,
    bonus: FriendBonus,
    payment_id: PaymentId,
    amount: Amount,
    provider: &ProviderId,
) -> StoreResult<bool> {
    match bonus {
        FriendBonus::Percent { payments, .. } => Ok(earns_referral(provider, amount)
            && amount.minor > 0
            && numbers::rank(db, payment_id)
                .await?
                .is_some_and(|rank| rank <= payments)),
        FriendBonus::Days { .. } => rewards::is_first_purchase(db, payment_id).await,
    }
}

pub async fn earn(
    ctx: &ModuleContext,
    payment_id: PaymentId,
    payer: ClientId,
    amount: Amount,
    provider: &ProviderId,
    terms: &Terms,
) -> Result<bool, ModuleError> {
    let Some(bonus) = terms.friend else {
        return Ok(false);
    };
    let mut conn = ctx.store.conn().await?;
    if done(&mut conn, payment_id).await? {
        drop(conn);
        reverse(ctx, payment_id).await?;
        return Ok(false);
    }
    let referrer = store::referrer_of(&mut conn, payer).await?;
    let suitable = suits(&mut conn, bonus, payment_id, amount, provider).await?;
    let (Some(referrer), true) = (referrer.filter(|r| *r != payer), suitable) else {
        mark(&mut conn, payment_id).await?;
        return Ok(false);
    };
    drop(conn);
    let gate = antibot::referral_gate(ctx, payer).await?;
    let mut tx = ctx.store.begin().await?;
    tx.lock(LockSpace::Client, payer.0).await?;
    if !mark(&mut tx, payment_id).await? {
        tx.rollback().await?;
        return Ok(false);
    }
    let allowed = gate == antibot::ReferralGate::Allow;
    let given = match bonus {
        FriendBonus::Percent { percent, payments } => {
            let number = numbers::take(&mut tx, payment_id, payer).await?;
            match number.filter(|number| allowed && *number <= payments) {
                Some(number) => {
                    let share = Share {
                        percent,
                        number,
                        left: payments - number,
                    };
                    credit(ctx, &mut tx, payment_id, referrer, share).await?
                }
                None => false,
            }
        }
        FriendBonus::Days { days } => {
            rewards::welcome(&mut tx, payment_id, payer, referrer, days, allowed).await?
        }
    };
    tx.commit().await?;
    if !allowed {
        antibot::record_no_bonus(ctx, payer, payment_id, &gate, &[]).await?;
    }
    reverse(ctx, payment_id).await?;
    Ok(given)
}

#[derive(Debug, Clone, Copy)]
struct Share {
    percent: u8,
    number: u32,
    left: u32,
}

async fn credit(
    ctx: &ModuleContext,
    tx: &mut Tx,
    payment_id: PaymentId,
    referrer: ClientId,
    share: Share,
) -> Result<bool, ModuleError> {
    let payment = tx.payments().get(payment_id).await?;
    let currency = installation_currency(tx).await?;
    let Some(base) = payment
        .amount
        .as_money()
        .filter(|m| m.minor > 0 && m.currency == currency)
    else {
        return Ok(false);
    };
    if rewards::blocked(tx, payment.client_id).await?
        || refunded_minor(tx, &payment).await? >= base.minor
    {
        return Ok(false);
    }
    let bonus = base
        .percent(share.percent)
        .map_err(|e| ModuleError::Invalid(e.to_string()))?;
    if bonus.minor <= 0 {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO referral_welcomes (payment_id, client_id, referrer_id, number, percent, base_minor, amount_minor, currency) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(payment_id.0)
    .bind(payment.client_id.0)
    .bind(referrer.0)
    .bind(i32::try_from(share.number).unwrap_or(i32::MAX))
    .bind(i32::from(share.percent))
    .bind(base.minor)
    .bind(bonus.minor)
    .bind(currency.code())
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    change(
        tx,
        &payment,
        bonus,
        LedgerKind::ReferralWelcome,
        format!("Бонус за приглашение, {}% от оплаты", share.percent),
        format!("referral_welcome:{payment_id}"),
    )
    .await?;
    ctx.core
        .notify_in(
            tx,
            payment.client_id,
            Notification {
                template: TEMPLATE_WELCOME.into(),
                params: serde_json::json!({
                    "amount": format::money_exact(bonus),
                    "percent": share.percent,
                    "left": share.left,
                }),
            },
        )
        .await?;
    Ok(true)
}

#[derive(sqlx::FromRow)]
struct WelcomeRow {
    base_minor: i64,
    amount_minor: i64,
    currency: String,
    reversal_target_minor: i64,
}

pub async fn reverse(ctx: &ModuleContext, payment_id: PaymentId) -> Result<bool, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let row: Option<WelcomeRow> = sqlx::query_as(
        "SELECT base_minor, amount_minor, currency, reversal_target_minor FROM referral_welcomes \
         WHERE payment_id = $1 FOR UPDATE",
    )
    .bind(payment_id.0)
    .fetch_optional(tx.conn())
    .await
    .map_err(StoreError::from)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let payment = tx.payments().get(payment_id).await?;
    let currency = Currency::parse(&row.currency).map_err(StoreError::from)?;
    let refunded = refunded_minor(&mut tx, &payment).await?;
    let target = reversal_for(row.amount_minor, row.base_minor, refunded, currency);
    let wanted = target - row.reversal_target_minor;
    if wanted <= 0 {
        return Ok(false);
    }
    let balance = store::lock_balance(&mut tx, payment.client_id, Wallet::Main, currency).await?;
    let taken = wanted.min(balance.max(0));
    if taken > 0 {
        change(
            &mut tx,
            &payment,
            Money::new(-taken, currency),
            LedgerKind::ReferralWelcomeReversal,
            format!(
                "Бонус за приглашение снят: возврат платежа {}",
                payment.public_id
            ),
            format!(
                "referral_welcome_reversal:{payment_id}:{}",
                row.reversal_target_minor
            ),
        )
        .await?;
    }
    let short = Money::new(wanted - taken, currency);
    if short.minor > 0 {
        tx.payment_notices()
            .record(&NewPaymentNotice {
                provider: payment.provider.as_str().to_string(),
                event_key: format!("referral_welcome_shortfall:{payment_id}:{target}"),
                kind: NoticeKind::RefundReported,
                payment_id: Some(payment_id),
                client_id: Some(payment.client_id),
                amount: Some(short.into()),
                text: format!(
                    "Платёж вернули, вместе с ним снимается бонус за приглашение {}, но клиент уже потратил \
                     часть денег: с баланса списано {}, не хватило {}. Решите вручную",
                    format::money_exact(Money::new(wanted, currency)),
                    format::money_exact(Money::new(taken, currency)),
                    format::money_exact(short)
                ),
            })
            .await?;
    }
    sqlx::query(
        "UPDATE referral_welcomes SET reversal_target_minor = $2, reversed_minor = reversed_minor + $3 \
         WHERE payment_id = $1",
    )
    .bind(payment_id.0)
    .bind(target)
    .bind(taken)
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    tx.commit().await?;
    Ok(true)
}

struct Missed {
    payment_id: PaymentId,
    client_id: ClientId,
    amount: Amount,
    provider: ProviderId,
}

async fn missed(db: &mut impl Db, limit: i64) -> StoreResult<Vec<Missed>> {
    let rows: Vec<(i64, i64, i64, String, String)> = sqlx::query_as(
        "SELECT p.id, p.client_id, p.amount_minor, p.currency, p.provider FROM payments p \
         WHERE p.status IN ('paid', 'partially_refunded', 'refunded') AND p.paid_at > now() - interval '7 days' \
         AND p.provider <> 'manual' \
         AND EXISTS (SELECT 1 FROM referral_links l WHERE l.client_id = p.client_id) \
         AND NOT EXISTS (SELECT 1 FROM referral_welcome_payments w WHERE w.payment_id = p.id) \
         AND NOT EXISTS (SELECT 1 FROM orders o WHERE o.id = p.order_id AND o.intent ->> 'type' = 'imported') \
         AND (SELECT t.friend IS NOT NULL FROM referral_terms t WHERE t.since <= p.paid_at \
           ORDER BY t.since DESC, t.id DESC LIMIT 1) \
         ORDER BY p.paid_at, p.id LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db.conn())
    .await?;
    rows.into_iter()
        .map(|(id, client, minor, currency, provider)| {
            Ok(Missed {
                payment_id: PaymentId(id),
                client_id: ClientId(client),
                amount: Amount::new(minor, PayCurrency::parse(&currency)?),
                provider: ProviderId(provider),
            })
        })
        .collect()
}

pub async fn settle(ctx: &ModuleContext, limit: i64) -> Result<usize, ModuleError> {
    let found = {
        let mut conn = ctx.store.conn().await?;
        missed(&mut conn, limit).await?
    };
    let count = found.len();
    for payment in found {
        let terms = {
            let mut conn = ctx.store.conn().await?;
            terms::at_payment(&mut conn, payment.payment_id).await?
        };
        earn(
            ctx,
            payment.payment_id,
            payment.client_id,
            payment.amount,
            &payment.provider,
            &terms,
        )
        .await?;
    }
    Ok(count)
}

async fn joining(db: &mut impl Db, client_id: ClientId) -> StoreResult<bool> {
    let param: Option<Option<String>> = sqlx::query_scalar(
        "SELECT payload ->> 'start_param' FROM domain_events \
         WHERE client_id = $1 AND kind = 'client_registered' AND dispatched_at IS NULL \
         ORDER BY id DESC LIMIT 1",
    )
    .bind(client_id.0)
    .fetch_optional(db.conn())
    .await?;
    let Some(code) = param
        .flatten()
        .and_then(|param| start_param::referral_code(&param))
    else {
        return Ok(false);
    };
    Ok(store::owner_of_code(db, &code)
        .await?
        .is_some_and(|referrer| referrer != client_id))
}

pub async fn offer(
    ctx: &ModuleContext,
    client_id: ClientId,
) -> Result<Option<WelcomeOffer>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let Some(bonus) = terms::current(&mut conn).await?.friend else {
        return Ok(None);
    };
    if store::referrer_of(&mut conn, client_id).await?.is_none()
        && !joining(&mut conn, client_id).await?
    {
        return Ok(None);
    }
    let left = match bonus {
        FriendBonus::Percent { payments, .. } => {
            payments.saturating_sub(numbers::paid(&mut conn, client_id).await?)
        }
        FriendBonus::Days { .. } => {
            u32::from(rewards::awaits_first_purchase(&mut conn, client_id).await?)
        }
    };
    drop(conn);
    if left == 0 || !antibot::referral_counts_now(ctx, client_id).await? {
        return Ok(None);
    }
    Ok(Some(WelcomeOffer { bonus, left }))
}
