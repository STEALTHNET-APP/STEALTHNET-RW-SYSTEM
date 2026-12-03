use crate::Actor;
use crate::error::ServiceResult;
use crate::remna_sync::store_user;
use crate::services::Services;
use crate::subscriptions::with_subscription_lock;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::ids::{OrderId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::plan::Lapse;
use sn_domain::subscription::{Subscription, SubscriptionKind, SubscriptionStatus};
use sn_remnawave::{RemnaUser, RemnawaveApi, UpdateUserRequest, UserStatus};
use sn_store::{Db, audit_entity};
use std::collections::HashMap;

#[cfg(test)]
pub(crate) mod tests;

pub const TEMPLATE: &str = "subscription.grace";
pub const AUDIT: &str = "subscription.grace";
pub const MAX_DAYS: u32 = 7;
const LAPSE_HOURS: i64 = 12;
const BATCH: i64 = 200;
const RUN_LIMIT: usize = 2_000;
const ROW: &str = "id, subscription_id, expired_at, grace_until, days";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GraceView {
    pub ended_at: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub days: i32,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: i64,
    subscription_id: i64,
    expired_at: DateTime<Utc>,
    grace_until: DateTime<Utc>,
    days: i32,
}

fn same(a: DateTime<Utc>, b: DateTime<Utc>) -> bool {
    (a - b).num_milliseconds().abs() < 1000
}

fn lapse_of((ended_at, until): (DateTime<Utc>, DateTime<Utc>)) -> Lapse {
    Lapse { ended_at, until }
}

pub(crate) async fn view_of(
    db: &mut impl Db,
    subscription: &Subscription,
) -> ServiceResult<Option<GraceView>> {
    view_at(db, subscription.id, subscription.mirror.expire_at).await
}

pub(crate) async fn view_at(
    db: &mut impl Db,
    subscription: SubscriptionId,
    expire_at: Option<DateTime<Utc>>,
) -> ServiceResult<Option<GraceView>> {
    let Some(expire_at) = expire_at else {
        return Ok(None);
    };
    let row: Option<(DateTime<Utc>, DateTime<Utc>, i32)> = sqlx::query_as(
        "SELECT expired_at, grace_until, days FROM subscription_grace \
         WHERE subscription_id = $1 AND status = 'granted' ORDER BY expired_at DESC LIMIT 1",
    )
    .bind(subscription.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row
        .filter(|(_, until, _)| same(*until, expire_at))
        .map(|(ended_at, until, days)| GraceView {
            ended_at,
            until,
            days,
        }))
}

pub(crate) async fn open(
    db: &mut impl Db,
    subscription: SubscriptionId,
) -> ServiceResult<Option<Lapse>> {
    let row: Option<(DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT expired_at, grace_until FROM subscription_grace \
         WHERE subscription_id = $1 AND status IN ('pending', 'granted') \
         ORDER BY expired_at DESC LIMIT 1",
    )
    .bind(subscription.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(lapse_of))
}

pub(crate) async fn open_for(
    db: &mut impl Db,
    ids: &[SubscriptionId],
) -> ServiceResult<HashMap<SubscriptionId, Lapse>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<i64> = ids.iter().map(|id| id.0).collect();
    let rows: Vec<(i64, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT DISTINCT ON (subscription_id) subscription_id, expired_at, grace_until \
         FROM subscription_grace WHERE subscription_id = ANY($1) \
         AND status IN ('pending', 'granted') \
         ORDER BY subscription_id, expired_at DESC",
    )
    .bind(&ids)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, ended_at, until)| (SubscriptionId(id), lapse_of((ended_at, until))))
        .collect())
}

pub(crate) async fn due(
    db: &mut impl Db,
    until: DateTime<Utc>,
    since: DateTime<Utc>,
    after: Option<(DateTime<Utc>, SubscriptionId)>,
    limit: i64,
) -> ServiceResult<Vec<(SubscriptionId, Lapse)>> {
    let rows: Vec<(i64, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT s.id, g.expired_at, g.grace_until FROM subscription_grace g \
         JOIN subscriptions s ON s.id = g.subscription_id \
         WHERE g.status = 'granted' AND g.expired_at <= $1 AND g.expired_at > $2 \
           AND s.ended_at IS NULL AND s.autorenew_enabled AND s.expire_at IS NOT NULL \
           AND abs(extract(epoch FROM s.expire_at - g.grace_until)) < 1 \
           AND ($3::timestamptz IS NULL OR (g.expired_at, s.id) > ($3, $4)) \
           AND NOT EXISTS (SELECT 1 FROM provider_subscriptions ps \
               WHERE ps.subscription_id = s.id AND ps.status IN ('active', 'cancelling')) \
         ORDER BY g.expired_at, s.id LIMIT $5",
    )
    .bind(until)
    .bind(since)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id.0))
    .bind(limit.max(1))
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, ended_at, until)| (SubscriptionId(id), lapse_of((ended_at, until))))
        .collect())
}

pub(crate) async fn settle(
    db: &mut impl Db,
    subscription: SubscriptionId,
    lapse: Lapse,
    order: OrderId,
) -> ServiceResult<()> {
    sqlx::query(
        "UPDATE subscription_grace SET status = 'settled', order_id = $3, settled_at = now() \
         WHERE subscription_id = $1 AND expired_at = $2 AND status IN ('pending', 'granted')",
    )
    .bind(subscription.0)
    .bind(lapse.ended_at)
    .bind(order.0)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub(crate) async fn close(db: &mut impl Db, subscriptions: &[SubscriptionId]) -> ServiceResult<()> {
    if subscriptions.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = subscriptions.iter().map(|id| id.0).collect();
    sqlx::query(
        "UPDATE subscription_grace SET status = 'closed', settled_at = now() \
         WHERE subscription_id = ANY($1) AND status IN ('pending', 'granted')",
    )
    .bind(&ids)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub(crate) async fn grant_due(services: &Services, now: DateTime<Utc>) -> ServiceResult<usize> {
    let days = services.settings().autorenew.grace_days.min(MAX_DAYS);
    let remna = services.remna()?;
    let mut granted = 0;
    let pending: Vec<Row> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(&format!(
            "SELECT {ROW} FROM subscription_grace WHERE status = 'pending' ORDER BY id LIMIT $1"
        ))
        .bind(BATCH)
        .fetch_all(conn.conn())
        .await?
    };
    for row in pending {
        let subscription = row.subscription_id;
        match finish(services, &*remna, row, days > 0, now).await {
            Ok(true) => granted += 1,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(subscription, error = %err, "отсрочка после окончания не выдана");
            }
        }
    }
    if days == 0 {
        return Ok(granted);
    }
    let mut after: Option<(DateTime<Utc>, i64)> = None;
    let mut seen = 0usize;
    loop {
        let batch = candidates(services, now, after).await?;
        for &(id, _) in &batch {
            match grant(services, &*remna, SubscriptionId(id), days, now).await {
                Ok(true) => granted += 1,
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(subscription = id, error = %err, "отсрочка после окончания не выдана");
                }
            }
        }
        seen += batch.len();
        match batch.last() {
            Some(&(id, at))
                if i64::try_from(batch.len()).unwrap_or(i64::MAX) >= BATCH && seen < RUN_LIMIT =>
            {
                after = Some((at, id));
            }
            _ => break,
        }
    }
    if granted > 0 {
        tracing::info!(granted, days, "выдана отсрочка после окончания подписки");
    }
    Ok(granted)
}

async fn candidates(
    services: &Services,
    now: DateTime<Utc>,
    after: Option<(DateTime<Utc>, i64)>,
) -> ServiceResult<Vec<(i64, DateTime<Utc>)>> {
    let mut conn = services.store().conn().await?;
    Ok(sqlx::query_as(
        "SELECT s.id, s.expire_at FROM subscriptions s JOIN clients c ON c.id = s.client_id \
         WHERE s.kind = 'paid' AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL \
           AND s.remna_missing_at IS NULL AND (s.status IS NULL OR s.status <> 'disabled') \
           AND c.status = 'active' AND c.deleted_at IS NULL \
           AND s.expire_at <= $1 AND s.expire_at > $2 \
           AND ($3::timestamptz IS NULL OR (s.expire_at, s.id) > ($3, $4)) \
           AND NOT EXISTS (SELECT 1 FROM provider_subscriptions ps \
               WHERE ps.subscription_id = s.id AND ps.status IN ('active', 'cancelling')) \
           AND NOT EXISTS (SELECT 1 FROM orders o \
               WHERE o.subscription_id = s.id AND o.status IN ('paid', 'review')) \
           AND NOT EXISTS (SELECT 1 FROM subscription_grace g WHERE g.subscription_id = s.id \
               AND (g.status IN ('pending', 'granted') OR g.expired_at = s.expire_at \
                    OR abs(extract(epoch FROM g.grace_until - s.expire_at)) < 1)) \
         ORDER BY s.expire_at, s.id LIMIT $5",
    )
    .bind(now)
    .bind(now - Duration::hours(LAPSE_HOURS))
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, id)| id))
    .bind(BATCH)
    .fetch_all(conn.conn())
    .await?)
}

async fn eligible(services: &Services, id: SubscriptionId) -> ServiceResult<Option<Subscription>> {
    let mut conn = services.store().conn().await?;
    let subscription = conn.subscriptions().get(id).await?;
    if subscription.kind != SubscriptionKind::Paid
        || subscription.ended_at.is_some()
        || subscription.remna.is_none()
        || subscription.mirror.status == Some(SubscriptionStatus::Disabled)
        || conn
            .clients()
            .get(subscription.client_id)
            .await?
            .is_blocked()
        || crate::renewals::live_link(&mut conn, id).await?.is_some()
    {
        return Ok(None);
    }
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM orders WHERE subscription_id = $1 AND status IN ('paid', 'review'))",
    )
    .bind(id.0)
    .fetch_one(conn.conn())
    .await?;
    Ok((!busy).then_some(subscription))
}

async fn panel_user(
    remna: &dyn RemnawaveApi,
    subscription: &Subscription,
) -> ServiceResult<Option<RemnaUser>> {
    let Some(link) = &subscription.remna else {
        return Ok(None);
    };
    match remna.get_user(link.user_id).await {
        Ok(user) => Ok(Some(user)),
        Err(err) if err.is_not_found() => Ok(None),
        Err(err) => Err(err.into()),
    }
}

async fn grant(
    services: &Services,
    remna: &dyn RemnawaveApi,
    id: SubscriptionId,
    days: u32,
    now: DateTime<Utc>,
) -> ServiceResult<bool> {
    with_subscription_lock(services, id, async {
        let Some(subscription) = eligible(services, id).await? else {
            return Ok(false);
        };
        let Some(user) = panel_user(remna, &subscription).await? else {
            return Ok(false);
        };
        let ended = user.expire_at;
        if ended > now
            || ended <= now - Duration::hours(LAPSE_HOURS)
            || user.status == UserStatus::Disabled
        {
            let mut tx = services.store().begin().await?;
            store_user(&mut tx, subscription.id, &user, None, now).await?;
            tx.commit().await?;
            return Ok(false);
        }
        let row: Option<Row> = {
            let mut conn = services.store().conn().await?;
            sqlx::query_as(&format!(
                "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days) \
                 SELECT $1, $2, $3, $4 WHERE NOT EXISTS (SELECT 1 FROM subscription_grace g \
                     WHERE g.subscription_id = $1 AND (g.status IN ('pending', 'granted') \
                     OR abs(extract(epoch FROM g.grace_until - $2)) < 1)) \
                 ON CONFLICT (subscription_id, expired_at) DO NOTHING RETURNING {ROW}"
            ))
            .bind(id.0)
            .bind(ended)
            .bind(ended + Duration::days(i64::from(days)))
            .bind(i32::try_from(days).unwrap_or(1))
            .fetch_optional(conn.conn())
            .await?
        };
        let Some(row) = row else {
            return Ok(false);
        };
        apply(services, remna, &subscription, &row, user, true, now).await
    })
    .await
}

async fn finish(
    services: &Services,
    remna: &dyn RemnawaveApi,
    row: Row,
    allowed: bool,
    now: DateTime<Utc>,
) -> ServiceResult<bool> {
    let id = SubscriptionId(row.subscription_id);
    with_subscription_lock(services, id, async {
        let eligible = eligible(services, id).await?.is_some();
        let subscription = {
            let mut conn = services.store().conn().await?;
            conn.subscriptions().get(id).await?
        };
        let Some(user) = panel_user(remna, &subscription).await? else {
            discard(services, row.id).await?;
            return Ok(false);
        };
        apply(
            services,
            remna,
            &subscription,
            &row,
            user,
            allowed && eligible,
            now,
        )
        .await
    })
    .await
}

async fn discard(services: &Services, id: i64) -> ServiceResult<()> {
    let mut conn = services.store().conn().await?;
    sqlx::query(
        "UPDATE subscription_grace SET status = 'dropped' WHERE id = $1 AND status = 'pending'",
    )
    .bind(id)
    .execute(conn.conn())
    .await?;
    Ok(())
}

async fn apply(
    services: &Services,
    remna: &dyn RemnawaveApi,
    subscription: &Subscription,
    row: &Row,
    user: RemnaUser,
    allowed: bool,
    now: DateTime<Utc>,
) -> ServiceResult<bool> {
    let user = if same(user.expire_at, row.grace_until) {
        user
    } else if allowed
        && same(user.expire_at, row.expired_at)
        && user.status != UserStatus::Disabled
        && now < row.expired_at + Duration::hours(LAPSE_HOURS)
    {
        let mut request = UpdateUserRequest::new(user.id);
        request.expire_at = Some(row.grace_until);
        if user.status == UserStatus::Expired {
            request.status = Some(UserStatus::Active);
        }
        match remna.update_user(&request).await {
            Ok(user) => user,
            Err(err) if err.outcome_unknown() => match remna.get_user(user.id).await {
                Ok(user) if same(user.expire_at, row.grace_until) => user,
                _ => return Err(err.into()),
            },
            Err(err) => return Err(err.into()),
        }
    } else {
        discard(services, row.id).await?;
        return Ok(false);
    };
    let mut tx = services.store().begin().await?;
    let granted = sqlx::query(
        "UPDATE subscription_grace SET status = 'granted', granted_at = $2 \
         WHERE id = $1 AND status = 'pending'",
    )
    .bind(row.id)
    .bind(now)
    .execute(tx.conn())
    .await?
    .rows_affected();
    if granted == 0 {
        tx.rollback().await?;
        return Ok(false);
    }
    store_user(&mut tx, subscription.id, &user, None, now).await?;
    tx.audit()
        .record(&Actor::System.audit(
            AUDIT,
            audit_entity::SUBSCRIPTION,
            Some(subscription.id.0),
            serde_json::json!({
                "client_id": subscription.client_id,
                "days": row.days,
                "previous_expire_at": row.expired_at,
                "expire_at": user.expire_at,
                "at": now,
            }),
        ))
        .await?;
    tx.jobs()
        .enqueue(
            &JobPayload::Notify {
                client_id: subscription.client_id,
                template: TEMPLATE.into(),
                params: serde_json::json!({
                    "subscription_id": subscription.id,
                    "expire_at": user.expire_at,
                    "original_expire_at": row.expired_at,
                    "days": row.days,
                }),
            },
            None,
        )
        .await?;
    tx.commit().await?;
    Ok(true)
}
