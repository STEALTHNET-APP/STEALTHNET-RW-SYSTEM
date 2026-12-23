use super::store;
use super::terms::{self, Gift, Terms};
use super::welcome::TEMPLATE_WELCOME_DAYS;
use crate::catalog::{antibot, prize};
use crate::context::{
    GrantRefusal, GrantSpec, GrantTarget, GrantedOrder, ModuleContext, Notification,
    SubscriptionGrant,
};
use crate::error::ModuleError;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::client::Locale;
use sn_domain::ids::{AdminId, ClientId, OrderId, PaymentId, SubscriptionId, TariffId};
use sn_domain::jobs::JobPayload;
use sn_domain::module::ModuleId;
use sn_domain::paging::{Page, PageRequest};
use sn_store::{ActorKind, AuditEntry, ClientPerson, Db, LockSpace, StoreError, StoreResult, Tx};
use sqlx::types::Json;
use std::collections::HashMap;

pub const REWARD_TASK: &str = "rewards";
pub const TEMPLATE_REWARD: &str = "referral_reward";
pub const TEMPLATE_REWARD_WAITING: &str = "referral_reward_waiting";
pub const REWARD_AUDIT: &str = "referral.reward";
pub const RETRY_AUDIT: &str = "referral.reward_retry";
const DAYS_REASON: &str = "подарок за друга";
const WELCOME_REASON: &str = "бонус за приглашение";
const RETRY_MINUTES: i32 = 10;
const STALE_MINUTES: i32 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RewardStatus {
    Waiting,
    Issuing,
    Issued,
    Canceled,
    Failed,
}

impl RewardStatus {
    pub const ALL: [RewardStatus; 5] = [
        RewardStatus::Waiting,
        RewardStatus::Issuing,
        RewardStatus::Issued,
        RewardStatus::Canceled,
        RewardStatus::Failed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            RewardStatus::Waiting => "waiting",
            RewardStatus::Issuing => "issuing",
            RewardStatus::Issued => "issued",
            RewardStatus::Canceled => "canceled",
            RewardStatus::Failed => "failed",
        }
    }

    fn parse(value: &str) -> StoreResult<Self> {
        RewardStatus::ALL
            .into_iter()
            .find(|s| s.as_str() == value)
            .ok_or_else(|| StoreError::Decode(format!("статус подарка за друга: {value}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Promo,
    Antibot,
    ReferrerBlocked,
    FriendBlocked,
    Refund,
    NoSubscription,
    SubscriptionOff,
    OrderReview,
    Busy,
    Unavailable,
    DaysFailed,
    Interrupted,
    TariffMissing,
    NoSquads,
    Refused,
}

impl Reason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Reason::Promo => "promo",
            Reason::Antibot => "antibot",
            Reason::ReferrerBlocked => "referrer_blocked",
            Reason::FriendBlocked => "friend_blocked",
            Reason::Refund => "refund",
            Reason::NoSubscription => "no_subscription",
            Reason::SubscriptionOff => "subscription_off",
            Reason::OrderReview => "order_review",
            Reason::Busy => "busy",
            Reason::Unavailable => "unavailable",
            Reason::DaysFailed => "days_failed",
            Reason::Interrupted => "interrupted",
            Reason::TariffMissing => "tariff_missing",
            Reason::NoSquads => "no_squads",
            Reason::Refused => "refused",
        }
    }

    fn of_refusal(code: &str) -> Self {
        match code {
            "grant.tariff_missing" => Reason::TariffMissing,
            "grant.no_squads" => Reason::NoSquads,
            _ => Reason::Refused,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reward {
    pub id: i64,
    pub referrer_id: ClientId,
    pub referral_id: ClientId,
    pub payment_id: PaymentId,
    pub gift: Gift,
    pub status: RewardStatus,
    pub reason: Option<String>,
    pub error: Option<String>,
    pub subscription_id: Option<SubscriptionId>,
    pub order_id: Option<OrderId>,
    pub for_friend: bool,
    #[serde(skip)]
    pub told: bool,
    pub created_at: DateTime<Utc>,
    pub issued_at: Option<DateTime<Utc>>,
}

impl Reward {
    pub const fn recipient(&self) -> ClientId {
        if self.for_friend {
            self.referral_id
        } else {
            self.referrer_id
        }
    }

    const fn blocked_reason(&self) -> Reason {
        if self.for_friend {
            Reason::FriendBlocked
        } else {
            Reason::ReferrerBlocked
        }
    }
}

#[derive(sqlx::FromRow)]
struct RewardRow {
    id: i64,
    referrer_id: i64,
    referral_id: i64,
    payment_id: i64,
    gift: Json<Gift>,
    status: String,
    reason: Option<String>,
    error: Option<String>,
    subscription_id: Option<i64>,
    order_id: Option<i64>,
    for_friend: bool,
    told: bool,
    created_at: DateTime<Utc>,
    issued_at: Option<DateTime<Utc>>,
}

const COLUMNS: &str = "id, referrer_id, referral_id, payment_id, gift, status, reason, error, subscription_id, \
                       order_id, for_friend, told, created_at, issued_at";

impl TryFrom<RewardRow> for Reward {
    type Error = StoreError;

    fn try_from(row: RewardRow) -> Result<Self, Self::Error> {
        Ok(Reward {
            id: row.id,
            referrer_id: ClientId(row.referrer_id),
            referral_id: ClientId(row.referral_id),
            payment_id: PaymentId(row.payment_id),
            gift: row.gift.0,
            status: RewardStatus::parse(&row.status)?,
            reason: row.reason,
            error: row.error,
            subscription_id: row.subscription_id.map(SubscriptionId),
            order_id: row.order_id.map(OrderId),
            for_friend: row.for_friend,
            told: row.told,
            created_at: row.created_at,
            issued_at: row.issued_at,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminReward {
    #[serde(flatten)]
    pub reward: Reward,
    pub referrer: Option<ClientPerson>,
    pub referral: Option<ClientPerson>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RewardCounts {
    pub issued: u32,
    pub waiting: u32,
    pub failed: u32,
    pub canceled: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RewardReport {
    pub issued: usize,
    pub interrupted: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RewardFilter {
    #[default]
    All,
    Status(RewardStatus),
}

impl RewardCounts {
    pub fn any(&self) -> bool {
        self.issued + self.waiting + self.failed + self.canceled > 0
    }
}

impl RewardFilter {
    pub fn parse(value: Option<&str>) -> Option<Self> {
        match value.unwrap_or("all") {
            "all" => Some(RewardFilter::All),
            other => RewardStatus::parse(other).ok().map(RewardFilter::Status),
        }
    }

    fn statuses(self) -> Vec<&'static str> {
        match self {
            RewardFilter::All => Vec::new(),
            RewardFilter::Status(RewardStatus::Waiting) => {
                vec![
                    RewardStatus::Waiting.as_str(),
                    RewardStatus::Issuing.as_str(),
                ]
            }
            RewardFilter::Status(status) => vec![status.as_str()],
        }
    }
}

const PROMO_LINE: &str = r#"[{"kind": {"type": "adjustment", "source": {"type": "promo"}}}]"#;
const PERSONAL_LINE: &str =
    r#"$.lines[*].kind.source ? (@.type == "personal_discount" && !(@.invitation == true))"#;

pub(super) fn own_money(payment: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM balance_entries e LEFT JOIN payments t ON t.id = e.payment_id \
         WHERE e.client_id = {payment}.client_id AND e.wallet = 'main' AND e.kind = 'topup' AND e.delta_minor > 0 \
         AND e.created_at <= COALESCE({payment}.paid_at, {payment}.created_at) \
         AND t.status IS DISTINCT FROM 'refunded')"
    )
}

fn purchase_sql() -> String {
    format!(
        "SELECT (p.status = 'refunded' OR o.status = 'refunded') AS refunded, \
           (COALESCE(o.quote -> 'lines' @> $2::jsonb OR jsonb_path_exists(o.quote, $3::jsonpath), false) \
             OR EXISTS (SELECT 1 FROM promo_redemptions r \
             WHERE r.order_id = o.id AND r.status <> 'released')) AS promo \
         FROM payments p JOIN orders o ON o.id = p.order_id \
         WHERE p.id = $1 AND p.status IN ('paid', 'partially_refunded', 'refunded') \
         AND p.amount_minor > 0 AND p.provider <> 'manual' \
         AND o.kind IN ('new', 'renewal', 'change') AND o.intent ->> 'type' <> 'imported' \
         AND (p.provider <> 'balance' OR {own}) \
         AND NOT EXISTS (SELECT 1 FROM payments q JOIN orders w ON w.id = q.order_id \
           WHERE q.client_id = p.client_id AND q.id <> p.id AND q.amount_minor > 0 \
           AND q.status IN ('paid', 'partially_refunded', 'refunded') \
           AND (w.intent ->> 'type' = 'imported' \
             OR (w.kind IN ('new', 'renewal', 'change') AND q.provider <> 'manual' \
               AND (COALESCE(q.paid_at, q.created_at), q.id) < (COALESCE(p.paid_at, p.created_at), p.id) \
               AND (q.provider <> 'balance' OR {earlier})))) \
         AND (o.kind <> 'renewal' OR EXISTS (SELECT 1 FROM orders w WHERE w.client_id = o.client_id \
           AND w.subscription_id = o.subscription_id AND w.id < o.id AND w.intent ->> 'type' <> 'imported'))",
        own = own_money("p"),
        earlier = own_money("q"),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
struct Purchase {
    refunded: bool,
    promo: bool,
}

async fn first_purchase(db: &mut impl Db, payment_id: PaymentId) -> StoreResult<Option<Purchase>> {
    Ok(sqlx::query_as(&purchase_sql())
        .bind(payment_id.0)
        .bind(PROMO_LINE)
        .bind(PERSONAL_LINE)
        .fetch_optional(db.conn())
        .await?)
}

pub async fn is_first_purchase(db: &mut impl Db, payment_id: PaymentId) -> StoreResult<bool> {
    Ok(first_purchase(db, payment_id).await?.is_some())
}

pub async fn awaits_first_purchase(db: &mut impl Db, client_id: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT NOT EXISTS (SELECT 1 FROM referral_rewards WHERE referral_id = $1 AND for_friend) \
         AND NOT EXISTS (SELECT 1 FROM payments q JOIN orders w ON w.id = q.order_id \
           WHERE q.client_id = $1 AND q.amount_minor > 0 \
           AND q.status IN ('paid', 'partially_refunded', 'refunded') \
           AND (w.intent ->> 'type' = 'imported' \
             OR (w.kind IN ('new', 'renewal', 'change') AND q.provider <> 'manual' \
               AND (q.provider <> 'balance' OR {}))))",
        own_money("q"),
    ))
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?)
}

pub(super) async fn blocked(db: &mut impl Db, client_id: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT status = 'blocked' OR deleted_at IS NOT NULL FROM clients WHERE id = $1",
    )
    .bind(client_id.0)
    .fetch_optional(db.conn())
    .await?
    .unwrap_or(true))
}

struct NewReward<'a> {
    referral_id: ClientId,
    referrer_id: ClientId,
    payment_id: PaymentId,
    gift: &'a Gift,
    denied: Option<Reason>,
    for_friend: bool,
}

async fn insert(db: &mut impl Db, new: &NewReward<'_>) -> StoreResult<bool> {
    let status = match new.denied {
        Some(_) => RewardStatus::Canceled,
        None => RewardStatus::Waiting,
    };
    let done = sqlx::query(
        "INSERT INTO referral_rewards (referral_id, referrer_id, payment_id, gift, days, status, reason, for_friend) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (referral_id, for_friend) DO NOTHING",
    )
    .bind(new.referral_id.0)
    .bind(new.referrer_id.0)
    .bind(new.payment_id.0)
    .bind(Json(new.gift))
    .bind(i32::try_from(new.gift.days()).unwrap_or(i32::MAX))
    .bind(status.as_str())
    .bind(new.denied.map(Reason::as_str))
    .bind(new.for_friend)
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

fn run_soon() -> JobPayload {
    JobPayload::ModuleTask {
        module: ModuleId::Referral,
        task: REWARD_TASK.into(),
        payload: serde_json::Value::Null,
    }
}

pub async fn earn(
    ctx: &ModuleContext,
    payment_id: PaymentId,
    payer: ClientId,
    terms: &Terms,
) -> Result<bool, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let Some(referrer) = store::referrer_of(&mut conn, payer).await? else {
        return Ok(false);
    };
    if referrer == payer {
        return Ok(false);
    }
    let Some(purchase) = first_purchase(&mut conn, payment_id).await? else {
        return Ok(false);
    };
    drop(conn);
    let gate = antibot::referral_gate(ctx, payer).await?;
    let mut tx = ctx.store.begin().await?;
    if !store::mark_processed(&mut tx, payment_id).await? {
        tx.rollback().await?;
        return Ok(false);
    }
    let denied = if purchase.refunded {
        Some(Reason::Refund)
    } else if terms.skip_promo && purchase.promo {
        Some(Reason::Promo)
    } else if blocked(&mut tx, referrer).await? {
        Some(Reason::ReferrerBlocked)
    } else if gate != antibot::ReferralGate::Allow {
        Some(Reason::Antibot)
    } else {
        None
    };
    let created = insert(
        &mut tx,
        &NewReward {
            referral_id: payer,
            referrer_id: referrer,
            payment_id,
            gift: &terms.gift,
            denied,
            for_friend: false,
        },
    )
    .await?;
    if created && denied.is_none() {
        tx.jobs().enqueue(&run_soon(), None).await?;
    }
    tx.commit().await?;
    if created && denied == Some(Reason::Antibot) {
        antibot::record_no_bonus(ctx, payer, payment_id, &gate, &[1]).await?;
    }
    Ok(created && denied.is_none())
}

pub(super) async fn welcome(
    tx: &mut Tx,
    payment_id: PaymentId,
    friend: ClientId,
    referrer: ClientId,
    days: u32,
    allowed: bool,
) -> Result<bool, ModuleError> {
    let Some(purchase) = first_purchase(tx, payment_id).await? else {
        return Ok(false);
    };
    let denied = if purchase.refunded {
        Some(Reason::Refund)
    } else if blocked(tx, friend).await? {
        Some(Reason::FriendBlocked)
    } else if !allowed {
        Some(Reason::Antibot)
    } else {
        None
    };
    let created = insert(
        tx,
        &NewReward {
            referral_id: friend,
            referrer_id: referrer,
            payment_id,
            gift: &Gift::Days { days },
            denied,
            for_friend: true,
        },
    )
    .await?;
    if created && denied.is_none() {
        tx.jobs().enqueue(&run_soon(), None).await?;
    }
    Ok(created && denied.is_none())
}

pub async fn cancel_refunded(
    ctx: &ModuleContext,
    payment_id: PaymentId,
) -> Result<bool, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let done = sqlx::query(
        "UPDATE referral_rewards r SET status = 'canceled', reason = $2, error = NULL \
         FROM payments p JOIN orders o ON o.id = p.order_id \
         WHERE r.payment_id = $1 AND p.id = r.payment_id AND r.status IN ('waiting', 'failed') \
         AND (p.status = 'refunded' OR o.status = 'refunded')",
    )
    .bind(payment_id.0)
    .bind(Reason::Refund.as_str())
    .execute(conn.conn())
    .await
    .map_err(StoreError::from)?;
    Ok(done.rows_affected() > 0)
}

async fn owner(db: &mut impl Db, id: i64) -> StoreResult<Option<ClientId>> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT CASE WHEN for_friend THEN referral_id ELSE referrer_id END FROM referral_rewards \
         WHERE id = $1 AND status = 'waiting'",
    )
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    Ok(found.map(ClientId))
}

async fn lock_row(tx: &mut Tx, id: i64) -> StoreResult<Option<Reward>> {
    let row: Option<RewardRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM referral_rewards WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(tx.conn())
    .await?;
    row.map(TryInto::try_into).transpose()
}

pub async fn reward(db: &mut impl Db, id: i64) -> StoreResult<Option<Reward>> {
    let row: Option<RewardRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM referral_rewards WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    row.map(TryInto::try_into).transpose()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    id: SubscriptionId,
    tariff_id: Option<TariffId>,
    active: bool,
    live: bool,
}

async fn held(db: &mut impl Db, client_id: ClientId) -> StoreResult<Vec<Held>> {
    let rows: Vec<(i64, Option<i64>, bool, bool)> = sqlx::query_as(
        "SELECT s.id, s.tariff_id, COALESCE(s.expire_at > now(), true), \
           (s.status IS NULL OR s.status <> 'disabled') FROM subscriptions s \
         WHERE s.client_id = $1 AND s.kind <> 'trial' AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL \
         AND s.remna_missing_at IS NULL ORDER BY s.expire_at DESC NULLS LAST, s.id DESC",
    )
    .bind(client_id.0)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, tariff, active, live)| Held {
            id: SubscriptionId(id),
            tariff_id: tariff.map(TariffId),
            active,
            live,
        })
        .collect())
}

async fn earlier_gift(
    db: &mut impl Db,
    client_id: ClientId,
    gift: &Gift,
) -> StoreResult<Option<SubscriptionId>> {
    let rows: Vec<(i64, Json<Gift>)> = sqlx::query_as(
        "SELECT s.id, r.gift FROM referral_rewards r JOIN orders o ON o.id = r.order_id \
         JOIN subscriptions s ON s.id = o.subscription_id \
         WHERE r.referrer_id = $1 AND r.status = 'issued' AND s.client_id = $1 AND s.tariff_id IS NULL \
         AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL AND s.remna_missing_at IS NULL \
         AND (s.status IS NULL OR s.status <> 'disabled') ORDER BY s.expire_at DESC NULLS LAST, r.id DESC",
    )
    .bind(client_id.0)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .find(|(_, given)| given.0.same_plan(gift))
        .map(|(id, _)| SubscriptionId(id)))
}

async fn busy(db: &mut impl Db, client_id: ClientId) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM orders WHERE client_id = $1 AND status = 'paid' \
         AND kind NOT IN ('topup', 'module'))",
    )
    .bind(client_id.0)
    .fetch_one(db.conn())
    .await?)
}

async fn holds_other_plan(
    db: &mut impl Db,
    subscription_id: SubscriptionId,
    gift: &Gift,
) -> StoreResult<bool> {
    let tariff = match gift {
        Gift::Tariff { tariff_id, .. } => Some(tariff_id.0),
        Gift::Days { .. } | Gift::Custom { .. } => None,
    };
    Ok(sqlx::query_scalar(
        "SELECT s.kind <> 'trial' AND s.remna_user_id IS NOT NULL AND s.ended_at IS NULL \
         AND COALESCE(s.expire_at > now(), true) AND s.tariff_id IS DISTINCT FROM $2 \
         FROM subscriptions s WHERE s.id = $1",
    )
    .bind(subscription_id.0)
    .bind(tariff)
    .fetch_optional(db.conn())
    .await?
    .unwrap_or(false))
}

async fn settle_row(
    db: &mut impl Db,
    id: i64,
    status: RewardStatus,
    reason: Reason,
    error: Option<&str>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE referral_rewards SET status = $2, reason = $3, error = $4 \
         WHERE id = $1 AND status IN ('waiting', 'issuing')",
    )
    .bind(id)
    .bind(status.as_str())
    .bind(reason.as_str())
    .bind(error)
    .execute(db.conn())
    .await?;
    Ok(())
}

async fn mark_issuing(
    db: &mut impl Db,
    id: i64,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE referral_rewards SET status = 'issuing', reason = NULL, error = NULL, subscription_id = $2 \
         WHERE id = $1 AND status = 'waiting'",
    )
    .bind(id)
    .bind(subscription_id.0)
    .execute(db.conn())
    .await?;
    Ok(())
}

async fn mark_issued(
    db: &mut impl Db,
    id: i64,
    subscription_id: Option<SubscriptionId>,
    order_id: Option<OrderId>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE referral_rewards SET status = 'issued', reason = NULL, error = NULL, issued_at = now(), \
         subscription_id = COALESCE($2, subscription_id), order_id = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(subscription_id.map(|s| s.0))
    .bind(order_id.map(|o| o.0))
    .execute(db.conn())
    .await?;
    Ok(())
}

enum Step {
    Days(SubscriptionId),
    Grant(SubscriptionGrant),
    Wait(Reason),
    Cancel(Reason),
    Fail(Reason, String),
}

enum Attempt {
    Issued,
    Left,
    Taken(SubscriptionId),
}

async fn obstacle(tx: &mut Tx, reward: &Reward) -> StoreResult<Option<Step>> {
    let state: Option<(String, String)> = sqlx::query_as(
        "SELECT p.status, o.status FROM payments p JOIN orders o ON o.id = p.order_id WHERE p.id = $1",
    )
    .bind(reward.payment_id.0)
    .fetch_optional(tx.conn())
    .await?;
    let (payment, order) = state.unwrap_or_default();
    if payment == "refunded" || matches!(order.as_str(), "refunded" | "canceled") {
        return Ok(Some(Step::Cancel(Reason::Refund)));
    }
    if blocked(tx, reward.recipient()).await? {
        return Ok(Some(Step::Cancel(reward.blocked_reason())));
    }
    Ok((order == "review").then_some(Step::Wait(Reason::OrderReview)))
}

fn grant(reward: &Reward, spec: GrantSpec, target: GrantTarget) -> SubscriptionGrant {
    SubscriptionGrant {
        client_id: reward.referrer_id,
        module: ModuleId::Referral,
        reference: format!("referral_reward:{}", reward.id),
        label: format!("Подарок за друга: {}", reward.gift.label_in(Locale::Ru)),
        spec,
        target,
    }
}

async fn bought_subscription(
    db: &mut impl Db,
    payment_id: PaymentId,
) -> StoreResult<Option<SubscriptionId>> {
    let found: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT o.subscription_id FROM payments p JOIN orders o ON o.id = p.order_id WHERE p.id = $1",
    )
    .bind(payment_id.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(found.flatten().map(SubscriptionId))
}

async fn next_step(ctx: &ModuleContext, tx: &mut Tx, reward: &Reward) -> Result<Step, ModuleError> {
    let client_id = reward.recipient();
    if matches!(reward.gift, Gift::Days { .. }) {
        let bought = if reward.for_friend {
            if busy(tx, client_id).await? {
                return Ok(Step::Wait(Reason::Busy));
            }
            bought_subscription(tx, reward.payment_id).await?
        } else {
            None
        };
        return Ok(
            match prize::live_subscription(tx, client_id, bought).await? {
                Some(subscription) => Step::Days(subscription.id),
                None if busy(tx, client_id).await? => Step::Wait(Reason::Busy),
                None => Step::Wait(Reason::NoSubscription),
            },
        );
    }
    let held = held(tx, client_id).await?;
    let same = match &reward.gift {
        Gift::Tariff { tariff_id, .. } => held
            .iter()
            .find(|h| h.live && h.tariff_id == Some(*tariff_id))
            .map(|h| h.id),
        gift => earlier_gift(tx, client_id, gift).await?,
    };
    if let Some(subscription) = same {
        return Ok(Step::Days(subscription));
    }
    let active: Vec<&Held> = held.iter().filter(|h| h.active).collect();
    if !active.is_empty() && !ctx.core.core_settings().multi_subscriptions {
        return Ok(match active.iter().find(|h| h.live) {
            Some(subscription) => Step::Days(subscription.id),
            None => Step::Wait(Reason::SubscriptionOff),
        });
    }
    if busy(tx, client_id).await? {
        return Ok(Step::Wait(Reason::Busy));
    }
    let target = if active.is_empty() {
        GrantTarget::Auto
    } else {
        GrantTarget::New
    };
    let spec = match &reward.gift {
        Gift::Tariff {
            tariff_id, days, ..
        } => {
            let period = match tx.tariffs().get(*tariff_id).await {
                Ok(tariff) => terms::period_for(&tariff, *days),
                Err(StoreError::NotFound(_)) => None,
                Err(err) => return Err(err.into()),
            };
            let Some(period_id) = period else {
                return without_plan(
                    tx,
                    reward,
                    Reason::TariffMissing,
                    "тарифа из настроек больше нет",
                )
                .await;
            };
            GrantSpec::Tariff {
                tariff_id: *tariff_id,
                period_id,
                days: *days,
            }
        }
        Gift::Custom {
            name,
            days,
            devices,
            traffic_gb,
            traffic_reset,
            squads,
        } => GrantSpec::Custom {
            name: name.clone(),
            days: *days,
            devices: *devices,
            traffic: terms::custom_traffic(*traffic_gb, *traffic_reset),
            squads: squads.clone(),
        },
        Gift::Days { .. } => return Ok(Step::Wait(Reason::NoSubscription)),
    };
    Ok(Step::Grant(grant(reward, spec, target)))
}

async fn without_plan(
    tx: &mut Tx,
    reward: &Reward,
    reason: Reason,
    message: &str,
) -> Result<Step, ModuleError> {
    let live = held(tx, reward.referrer_id)
        .await?
        .into_iter()
        .find(|h| h.live);
    Ok(match live {
        Some(subscription) => Step::Days(subscription.id),
        None => Step::Fail(reason, message.to_string()),
    })
}

async fn refused(
    tx: &mut Tx,
    reward: &Reward,
    refusal: &GrantRefusal,
) -> Result<Step, ModuleError> {
    match refusal.code {
        "grant.client_blocked" => Ok(Step::Cancel(Reason::ReferrerBlocked)),
        "grant.unavailable" => Ok(Step::Wait(Reason::Unavailable)),
        code => without_plan(tx, reward, Reason::of_refusal(code), &refusal.message).await,
    }
}

async fn record(
    tx: &mut Tx,
    reward: &Reward,
    given: &Gift,
    subscription_id: Option<SubscriptionId>,
    order_id: Option<OrderId>,
) -> StoreResult<()> {
    tx.audit()
        .record(&AuditEntry {
            actor_kind: ActorKind::System,
            actor_id: None,
            action: REWARD_AUDIT.into(),
            entity_kind: Some("client".into()),
            entity_id: Some(reward.referrer_id.0),
            details: serde_json::json!({
                "referral_id": reward.referral_id,
                "days": given.days(),
                "plan": given.plan(),
                "subscription_id": subscription_id,
                "order_id": order_id,
            }),
            ip: None,
        })
        .await?;
    Ok(())
}

fn notification(template: &str, given: &Gift) -> Notification {
    Notification {
        template: template.into(),
        params: serde_json::json!({ "days": given.days(), "plan": given.plan() }),
    }
}

async fn granted(
    ctx: &ModuleContext,
    mut tx: Tx,
    reward: &Reward,
    order: GrantedOrder,
) -> Result<Attempt, ModuleError> {
    if let Some(subscription) = order.subscription_id
        && holds_other_plan(&mut tx, subscription, &reward.gift).await?
    {
        tx.rollback().await?;
        return Ok(Attempt::Taken(subscription));
    }
    mark_issued(
        &mut tx,
        reward.id,
        order.subscription_id,
        Some(order.order_id),
    )
    .await?;
    record(
        &mut tx,
        reward,
        &reward.gift,
        order.subscription_id,
        Some(order.order_id),
    )
    .await?;
    ctx.core
        .notify_in(
            &mut tx,
            reward.referrer_id,
            notification(TEMPLATE_REWARD, &reward.gift),
        )
        .await?;
    tx.commit().await?;
    Ok(Attempt::Issued)
}

async fn give_days(
    ctx: &ModuleContext,
    mut tx: Tx,
    reward: &Reward,
    subscription_id: SubscriptionId,
) -> Result<Attempt, ModuleError> {
    mark_issuing(&mut tx, reward.id, subscription_id).await?;
    tx.commit().await?;
    let given = Gift::Days {
        days: reward.gift.days(),
    };
    let applied = ctx
        .core
        .add_days(
            subscription_id,
            given.days(),
            if reward.for_friend {
                WELCOME_REASON
            } else {
                DAYS_REASON
            },
        )
        .await;
    if let Err(err) = applied {
        tracing::warn!(reward = reward.id, error = %err, "подарок за друга: дни не добавлены");
        let mut conn = ctx.store.conn().await?;
        settle_row(
            &mut conn,
            reward.id,
            RewardStatus::Failed,
            Reason::DaysFailed,
            Some(&err.to_string()),
        )
        .await?;
        return Ok(Attempt::Left);
    }
    let mut tx = ctx.store.begin().await?;
    mark_issued(&mut tx, reward.id, Some(subscription_id), None).await?;
    let template = if reward.for_friend {
        TEMPLATE_WELCOME_DAYS
    } else {
        record(&mut tx, reward, &given, Some(subscription_id), None).await?;
        TEMPLATE_REWARD
    };
    ctx.core
        .notify_in(&mut tx, reward.recipient(), notification(template, &given))
        .await?;
    tx.commit().await?;
    Ok(Attempt::Issued)
}

async fn hold(
    ctx: &ModuleContext,
    mut tx: Tx,
    reward: &Reward,
    reason: Reason,
) -> Result<Attempt, ModuleError> {
    let tell = reason == Reason::NoSubscription && !reward.told && !reward.for_friend;
    let minutes =
        if reason == Reason::NoSubscription || (reward.for_friend && reason == Reason::Busy) {
            0
        } else {
            RETRY_MINUTES
        };
    sqlx::query(
        "UPDATE referral_rewards SET reason = $2, told = told OR $3, \
         try_at = now() + make_interval(mins => $4) WHERE id = $1",
    )
    .bind(reward.id)
    .bind(reason.as_str())
    .bind(tell)
    .bind(minutes)
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    if tell {
        ctx.core
            .notify_in(
                &mut tx,
                reward.referrer_id,
                notification(TEMPLATE_REWARD_WAITING, &reward.gift),
            )
            .await?;
    }
    tx.commit().await?;
    Ok(Attempt::Left)
}

async fn attempt(
    ctx: &ModuleContext,
    id: i64,
    instead: Option<SubscriptionId>,
) -> Result<Attempt, ModuleError> {
    let found = {
        let mut conn = ctx.store.conn().await?;
        owner(&mut conn, id).await?
    };
    let Some(client_id) = found else {
        return Ok(Attempt::Left);
    };
    let mut tx = ctx.store.begin().await?;
    tx.lock(LockSpace::Client, client_id.0).await?;
    let Some(reward) = lock_row(&mut tx, id).await? else {
        return Ok(Attempt::Left);
    };
    if reward.status != RewardStatus::Waiting {
        return Ok(Attempt::Left);
    }
    let step = match (obstacle(&mut tx, &reward).await?, instead) {
        (Some(step), _) => step,
        (None, Some(subscription)) => Step::Days(subscription),
        (None, None) => next_step(ctx, &mut tx, &reward).await?,
    };
    let step = match step {
        Step::Grant(grant) => match ctx.core.grant_subscription(&mut tx, &grant).await? {
            Ok(order) => return granted(ctx, tx, &reward, order).await,
            Err(refusal) => refused(&mut tx, &reward, &refusal).await?,
        },
        step => step,
    };
    match step {
        Step::Days(subscription) => give_days(ctx, tx, &reward, subscription).await,
        Step::Wait(reason) => hold(ctx, tx, &reward, reason).await,
        Step::Cancel(reason) => {
            settle_row(&mut tx, id, RewardStatus::Canceled, reason, None).await?;
            tx.commit().await?;
            Ok(Attempt::Left)
        }
        Step::Fail(reason, error) => {
            settle_row(&mut tx, id, RewardStatus::Failed, reason, Some(&error)).await?;
            tx.commit().await?;
            Ok(Attempt::Left)
        }
        Step::Grant(_) => Ok(Attempt::Left),
    }
}

pub async fn issue(ctx: &ModuleContext, id: i64) -> Result<bool, ModuleError> {
    let mut instead = None;
    loop {
        match attempt(ctx, id, instead).await? {
            Attempt::Issued => return Ok(true),
            Attempt::Taken(subscription) if instead.is_none() => instead = Some(subscription),
            Attempt::Left | Attempt::Taken(_) => return Ok(false),
        }
    }
}

async fn due(db: &mut impl Db, limit: i64) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT r.id FROM referral_rewards r WHERE r.status = 'waiting' AND r.try_at <= now() \
         AND (r.reason IS DISTINCT FROM $2 OR EXISTS (SELECT 1 FROM subscriptions s \
           WHERE s.client_id = CASE WHEN r.for_friend THEN r.referral_id ELSE r.referrer_id END AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL \
           AND s.remna_missing_at IS NULL AND (s.status IS NULL OR s.status <> 'disabled'))) \
         ORDER BY r.try_at, r.id LIMIT $1",
    )
    .bind(limit)
    .bind(Reason::NoSubscription.as_str())
    .fetch_all(db.conn())
    .await?)
}

async fn close_interrupted(db: &mut impl Db) -> StoreResult<usize> {
    let done = sqlx::query(
        "UPDATE referral_rewards SET status = 'failed', reason = $1, error = NULL \
         WHERE status = 'issuing' AND updated_at < now() - make_interval(mins => $2)",
    )
    .bind(Reason::Interrupted.as_str())
    .bind(STALE_MINUTES)
    .execute(db.conn())
    .await?;
    Ok(usize::try_from(done.rows_affected()).unwrap_or(usize::MAX))
}

async fn postpone(ctx: &ModuleContext, id: i64) -> Result<(), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    sqlx::query(
        "UPDATE referral_rewards SET try_at = now() + make_interval(mins => $2) \
         WHERE id = $1 AND status = 'waiting'",
    )
    .bind(id)
    .bind(RETRY_MINUTES)
    .execute(conn.conn())
    .await
    .map_err(StoreError::from)?;
    Ok(())
}

pub async fn run(ctx: &ModuleContext, limit: i64) -> Result<RewardReport, ModuleError> {
    let (interrupted, ids) = {
        let mut conn = ctx.store.conn().await?;
        (
            close_interrupted(&mut conn).await?,
            due(&mut conn, limit).await?,
        )
    };
    let mut report = RewardReport {
        issued: 0,
        interrupted,
    };
    for id in ids {
        match issue(ctx, id).await {
            Ok(true) => report.issued += 1,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(reward = id, error = %err, "подарок за друга не выдан, повторим позже");
                postpone(ctx, id).await?;
            }
        }
    }
    Ok(report)
}

pub async fn retry(
    ctx: &ModuleContext,
    id: i64,
    admin: Option<AdminId>,
) -> Result<Reward, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let Some(found) = lock_row(&mut tx, id).await? else {
        return Err(ModuleError::NotFound("подарок за друга"));
    };
    if found.status != RewardStatus::Failed {
        return Err(ModuleError::Invalid(
            "повторить можно только подарок с ошибкой".into(),
        ));
    }
    sqlx::query(
        "UPDATE referral_rewards SET status = 'waiting', reason = NULL, error = NULL, try_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(tx.conn())
    .await
    .map_err(StoreError::from)?;
    tx.audit()
        .record(&AuditEntry {
            actor_kind: if admin.is_some() {
                ActorKind::Admin
            } else {
                ActorKind::System
            },
            actor_id: admin.map(|a| a.0),
            action: RETRY_AUDIT.into(),
            entity_kind: Some("client".into()),
            entity_id: Some(found.recipient().0),
            details: serde_json::json!({
                "referral_id": found.referral_id,
                "days": found.gift.days(),
                "plan": found.gift.plan(),
            }),
            ip: None,
        })
        .await?;
    tx.commit().await?;
    issue(ctx, id).await?;
    let mut conn = ctx.store.conn().await?;
    reward(&mut conn, id)
        .await?
        .ok_or(ModuleError::NotFound("подарок за друга"))
}

pub async fn list(
    db: &mut impl Db,
    filter: RewardFilter,
    client_id: Option<ClientId>,
    page: PageRequest,
) -> StoreResult<Page<AdminReward>> {
    let rows: Vec<RewardRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM referral_rewards WHERE (cardinality($1::text[]) = 0 OR status = ANY($1)) \
         AND ($2::bigint IS NULL OR (referrer_id = $2 AND NOT for_friend)) AND ($3::bigint IS NULL OR id < $3) \
         ORDER BY id DESC LIMIT $4"
    ))
    .bind(filter.statuses())
    .bind(client_id.map(|c| c.0))
    .bind(page.after)
    .bind(page.fetch_limit())
    .fetch_all(db.conn())
    .await?;
    let items = rows
        .into_iter()
        .map(|row| {
            Ok(AdminReward {
                reward: row.try_into()?,
                referrer: None,
                referral: None,
            })
        })
        .collect::<StoreResult<Vec<AdminReward>>>()?;
    let mut page = Page::from_overfetch(items, page, |r| r.reward.id);
    let mut ids: Vec<ClientId> = page
        .items
        .iter()
        .flat_map(|r| [r.reward.referrer_id, r.reward.referral_id])
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let people = db.clients().people(&ids).await?;
    for item in &mut page.items {
        item.referrer = people.get(&item.reward.referrer_id).cloned();
        item.referral = people.get(&item.reward.referral_id).cloned();
    }
    Ok(page)
}

pub async fn for_friends(
    db: &mut impl Db,
    referrer_id: ClientId,
    friends: &[ClientId],
) -> StoreResult<HashMap<ClientId, Reward>> {
    let friends: Vec<i64> = friends.iter().map(|c| c.0).collect();
    let rows: Vec<RewardRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM referral_rewards WHERE referrer_id = $1 AND referral_id = ANY($2) \
         AND NOT for_friend"
    ))
    .bind(referrer_id.0)
    .bind(&friends)
    .fetch_all(db.conn())
    .await?;
    rows.into_iter()
        .map(|row| {
            let reward = Reward::try_from(row)?;
            Ok((reward.referral_id, reward))
        })
        .collect()
}

pub async fn counts(db: &mut impl Db, client_id: Option<ClientId>) -> StoreResult<RewardCounts> {
    let (issued, waiting, failed, canceled): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'issued'), \
           count(*) FILTER (WHERE status IN ('waiting', 'issuing')), \
           count(*) FILTER (WHERE status = 'failed'), count(*) FILTER (WHERE status = 'canceled') \
         FROM referral_rewards WHERE $1::bigint IS NULL OR (referrer_id = $1 AND NOT for_friend)",
    )
    .bind(client_id.map(|c| c.0))
    .fetch_one(db.conn())
    .await?;
    Ok(RewardCounts {
        issued: store::count(issued),
        waiting: store::count(waiting),
        failed: store::count(failed),
        canceled: store::count(canceled),
    })
}
