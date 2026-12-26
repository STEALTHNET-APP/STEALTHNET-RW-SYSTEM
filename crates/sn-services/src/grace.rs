use crate::Actor;
use crate::error::ServiceResult;
use crate::remna_sync::store_user;
use crate::services::Services;
use crate::subscriptions::{confirm, drop_everywhere, with_subscription_lock};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::ids::{ClientId, OrderId, RemnaUserId, SubscriptionId, TariffId};
use sn_domain::jobs::JobPayload;
use sn_domain::plan::Lapse;
use sn_domain::subscription::{Subscription, SubscriptionKind, SubscriptionStatus};
use sn_domain::traffic::GIB;
use sn_remnawave::{RemnaUser, RemnawaveApi, UpdateUserRequest, UserStatus};
use sn_store::{Db, audit_entity};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[cfg(test)]
pub(crate) mod tests;
mod traffic;

pub use traffic::GraceTraffic;

pub const TEMPLATE: &str = "subscription.grace";
pub const TEMPLATE_LIMITED: &str = "subscription.grace_limited";
pub const TEMPLATE_ENDING: &str = "subscription.grace_ending";
pub const TEMPLATE_EXHAUSTED: &str = "subscription.grace_exhausted";
pub const AUDIT_EXHAUSTED: &str = "subscription.grace_exhausted";
pub const TRAFFIC_LIMITS: std::ops::RangeInclusive<u64> = (GIB / 100)..=(10_000 * GIB);
pub const AUDIT: &str = "subscription.grace";
pub const AUDIT_RESTORED: &str = "subscription.grace_squads_restored";
pub const MAX_DAYS: u32 = 7;
const LAPSE_HOURS: i64 = 12;
const REMIND_HOURS: i64 = 24;
const BATCH: i64 = 200;
const RUN_LIMIT: usize = 2_000;
const ROW: &str = "id, subscription_id, expired_at, grace_until, days, squad, held_squads";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GraceView {
    pub ended_at: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub days: i32,
    pub limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub traffic: Option<GraceTraffic>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub squad: Uuid,
    pub squads: Vec<Uuid>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: i64,
    subscription_id: i64,
    expired_at: DateTime<Utc>,
    grace_until: DateTime<Utc>,
    days: i32,
    squad: Option<Uuid>,
    held_squads: Option<Vec<Uuid>>,
}

#[derive(sqlx::FromRow)]
struct ViewRow {
    expired_at: DateTime<Utc>,
    grace_until: DateTime<Utc>,
    days: i32,
    limited: bool,
    traffic_limit_bytes: Option<i64>,
    traffic_used_bytes: i64,
    exhausted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy)]
struct Terms {
    days: u32,
    traffic: Option<i64>,
}

struct Squads<'a> {
    remna: &'a dyn RemnawaveApi,
    configured: Option<Uuid>,
    known: Option<Option<HashSet<Uuid>>>,
}

impl<'a> Squads<'a> {
    fn new(remna: &'a dyn RemnawaveApi, configured: Option<Uuid>) -> Self {
        Self {
            remna,
            configured,
            known: None,
        }
    }

    async fn known(&mut self) -> Option<&HashSet<Uuid>> {
        if self.known.is_none() {
            self.known = Some(match self.remna.internal_squads().await {
                Ok(found) => Some(found.internal_squads.into_iter().map(|s| s.uuid).collect()),
                Err(err) => {
                    tracing::warn!(error = %err, "список сквадов Remnawave для отсрочки не получен");
                    None
                }
            });
        }
        self.known.as_ref().and_then(Option::as_ref)
    }

    async fn for_grace(&mut self) -> Option<Uuid> {
        let squad = self.configured?;
        match self.known().await {
            Some(known) if !known.contains(&squad) => {
                tracing::warn!(%squad, "сквада для отсрочки нет в Remnawave: отсрочка идёт без смены сквадов");
                None
            }
            _ => Some(squad),
        }
    }
}

fn same(a: DateTime<Utc>, b: DateTime<Utc>) -> bool {
    (a - b).num_milliseconds().abs() < 1000
}

pub(crate) fn squads_of(user: &RemnaUser) -> Vec<Uuid> {
    user.active_internal_squads.iter().map(|s| s.uuid).collect()
}

fn same_squads(a: &[Uuid], b: &[Uuid]) -> bool {
    a.iter().collect::<HashSet<_>>() == b.iter().collect::<HashSet<_>>()
}

fn stuck(user: &RemnaUser, squad: Uuid, known: &HashSet<Uuid>) -> bool {
    let current = squads_of(user);
    current == [squad] || (current.is_empty() && !known.contains(&squad))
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
    let row: Option<ViewRow> = sqlx::query_as(
        "SELECT expired_at, grace_until, days, (squad IS NOT NULL AND restored_at IS NULL) AS limited, \
                traffic_limit_bytes, traffic_used_bytes, exhausted_at FROM subscription_grace \
         WHERE subscription_id = $1 AND status = 'granted' ORDER BY expired_at DESC LIMIT 1",
    )
    .bind(subscription.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row
        .filter(|row| same(row.grace_until, expire_at))
        .map(|row| GraceView {
            ended_at: row.expired_at,
            until: row.grace_until,
            days: row.days,
            limited: row.limited,
            traffic: row.traffic_limit_bytes.map(|limit_bytes| GraceTraffic {
                limit_bytes,
                used_bytes: row.traffic_used_bytes,
                exhausted_at: row.exhausted_at,
            }),
        }))
}

pub(crate) async fn held(
    db: &mut impl Db,
    subscription: SubscriptionId,
) -> ServiceResult<Option<Held>> {
    let row: Option<(Uuid, Option<Vec<Uuid>>)> = sqlx::query_as(
        "SELECT squad, held_squads FROM subscription_grace \
         WHERE subscription_id = $1 AND squad IS NOT NULL AND restored_at IS NULL \
         ORDER BY expired_at DESC LIMIT 1",
    )
    .bind(subscription.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(|(squad, squads)| Held {
        squad,
        squads: squads.unwrap_or_default(),
    }))
}

pub(crate) async fn swapped(db: &mut impl Db, subscription: SubscriptionId) -> ServiceResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM subscription_grace WHERE subscription_id = $1 \
         AND squad IS NOT NULL AND restored_at IS NULL AND status IN ('pending', 'granted'))",
    )
    .bind(subscription.0)
    .fetch_one(db.conn())
    .await?)
}

pub(crate) async fn hand_over(
    db: &mut impl Db,
    subscription: SubscriptionId,
    restricted: Uuid,
    previous: &[Uuid],
) -> ServiceResult<bool> {
    let changed = sqlx::query(
        "UPDATE subscription_grace SET held_squads = $3 WHERE subscription_id = $1 \
         AND squad IS NOT NULL AND restored_at IS NULL AND held_squads = ARRAY[$2::uuid]",
    )
    .bind(subscription.0)
    .bind(restricted)
    .bind(previous)
    .execute(db.conn())
    .await?
    .rows_affected();
    Ok(changed > 0)
}

pub(crate) async fn hold_for_tariff(
    db: &mut impl Db,
    tariff: TariffId,
    subscriptions: &[SubscriptionId],
    squads: &[Uuid],
) -> ServiceResult<HashSet<RemnaUserId>> {
    let ids: Vec<i64> = subscriptions.iter().map(|id| id.0).collect();
    let users: Vec<i64> = sqlx::query_scalar(
        "UPDATE subscription_grace g SET held_squads = $3 FROM subscriptions s \
         WHERE s.id = g.subscription_id AND s.tariff_id = $1 AND s.id = ANY($2) \
           AND s.remna_user_id IS NOT NULL \
           AND g.squad IS NOT NULL AND g.restored_at IS NULL AND g.status IN ('pending', 'granted') \
         RETURNING s.remna_user_id",
    )
    .bind(tariff.0)
    .bind(ids)
    .bind(squads)
    .fetch_all(db.conn())
    .await?;
    Ok(users.into_iter().map(RemnaUserId).collect())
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

pub(crate) async fn deny(
    db: &mut impl Db,
    subscription: SubscriptionId,
    ended_at: DateTime<Utc>,
) -> ServiceResult<()> {
    sqlx::query(
        "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days, status) \
         VALUES ($1, $2, $2 + interval '1 millisecond', 1, 'dropped') \
         ON CONFLICT (subscription_id, expired_at) DO UPDATE SET status = 'dropped' \
         WHERE subscription_grace.status = 'pending'",
    )
    .bind(subscription.0)
    .bind(ended_at)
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
    let (terms, configured) = {
        let settings = services.settings();
        (
            Terms {
                days: settings.autorenew.grace_days.min(MAX_DAYS),
                traffic: settings
                    .autorenew
                    .grace_traffic_bytes
                    .and_then(|bytes| i64::try_from(bytes).ok())
                    .filter(|bytes| *bytes > 0),
            },
            settings.autorenew.grace_squad.map(|squad| squad.0),
        )
    };
    let days = terms.days;
    let remna = services.remna()?;
    if let Err(err) = traffic::finish_cuts(services, &*remna, now).await {
        tracing::warn!(error = %err, "начатые досрочные окончания отсрочки не доведены");
    }
    let mut squads = Squads::new(&*remna, configured);
    match restore_due(services, &mut squads, now).await {
        Ok(0) => {}
        Ok(restored) => tracing::info!(restored, "после отсрочки возвращены прежние сквады"),
        Err(err) => tracing::warn!(error = %err, "прежние сквады после отсрочки не возвращены"),
    }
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
    if days > 0 {
        granted += grant_new(services, &mut squads, terms, now).await?;
    }
    if terms.traffic.is_some()
        && let Err(err) = traffic::watch(services, &*remna, now).await
    {
        tracing::warn!(error = %err, "расход трафика в отсрочке не проверен");
    }
    if let Err(err) = traffic::drop_finished(services, &*remna, now).await {
        tracing::warn!(error = %err, "подключения после отсрочки не сброшены");
    }
    if let Err(err) = remind_due(services, now).await {
        tracing::warn!(error = %err, "напоминания о конце отсрочки не поставлены");
    }
    if granted > 0 {
        tracing::info!(granted, days, "выдана отсрочка после окончания подписки");
    }
    Ok(granted)
}

async fn grant_new(
    services: &Services,
    squads: &mut Squads<'_>,
    terms: Terms,
    now: DateTime<Utc>,
) -> ServiceResult<usize> {
    let mut granted = 0;
    let mut after: Option<(DateTime<Utc>, i64)> = None;
    let mut seen = 0usize;
    loop {
        let batch = candidates(services, now, after).await?;
        let squad = if batch.is_empty() {
            None
        } else {
            squads.for_grace().await
        };
        for &(id, _) in &batch {
            match grant(
                services,
                squads.remna,
                SubscriptionId(id),
                terms,
                squad,
                now,
            )
            .await
            {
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
    terms: Terms,
    squad: Option<Uuid>,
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
        let held = squad.map(|_| squads_of(&user));
        let row: Option<Row> = {
            let mut conn = services.store().conn().await?;
            sqlx::query_as(&format!(
                "INSERT INTO subscription_grace \
                     (subscription_id, expired_at, grace_until, days, squad, held_squads, traffic_limit_bytes) \
                 SELECT $1, $2, $3, $4, $5, $6, $7 WHERE NOT EXISTS (SELECT 1 FROM subscription_grace g \
                     WHERE g.subscription_id = $1 AND (g.status IN ('pending', 'granted') \
                     OR abs(extract(epoch FROM g.grace_until - $2)) < 1 \
                     OR (g.squad IS NOT NULL AND g.restored_at IS NULL))) \
                 ON CONFLICT (subscription_id, expired_at) DO NOTHING RETURNING {ROW}"
            ))
            .bind(id.0)
            .bind(ended)
            .bind(ended + Duration::days(i64::from(terms.days)))
            .bind(i32::try_from(terms.days).unwrap_or(1))
            .bind(squad)
            .bind(held)
            .bind(terms.traffic)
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
        if let Some(squad) = row.squad {
            request.active_internal_squads = Some(vec![squad]);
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
                "squad": row.squad,
                "held_squads": row.held_squads,
                "at": now,
            }),
        ))
        .await?;
    tx.jobs()
        .enqueue(
            &JobPayload::Notify {
                client_id: subscription.client_id,
                template: if row.squad.is_some() {
                    TEMPLATE_LIMITED
                } else {
                    TEMPLATE
                }
                .into(),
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
    if row.squad.is_some()
        && let Err(err) = drop_everywhere(remna, vec![user.id]).await
    {
        tracing::warn!(subscription = %subscription.id, error = %err, "подключения на время отсрочки не сброшены");
    }
    Ok(true)
}

async fn restore_due(
    services: &Services,
    squads: &mut Squads<'_>,
    now: DateTime<Utc>,
) -> ServiceResult<usize> {
    let open: Vec<Uuid> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_scalar(
            "SELECT DISTINCT squad FROM subscription_grace \
             WHERE squad IS NOT NULL AND restored_at IS NULL AND status <> 'pending'",
        )
        .fetch_all(conn.conn())
        .await?
    };
    if open.is_empty() {
        return Ok(0);
    }
    let Some(known) = squads.known().await.cloned() else {
        return Ok(0);
    };
    let wanted = squads.for_grace().await;
    let rows: Vec<(i64, i64)> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(
            "SELECT g.id, g.subscription_id FROM subscription_grace g \
             JOIN subscriptions s ON s.id = g.subscription_id \
             WHERE g.squad IS NOT NULL AND g.restored_at IS NULL AND g.status <> 'pending' \
               AND (g.status <> 'granted' OR g.squad IS DISTINCT FROM $1 \
                    OR g.grace_until <= CASE WHEN g.exhausted_at IS NULL THEN $2 ELSE $4 END \
                    OR s.ended_at IS NOT NULL OR s.expire_at IS NULL \
                    OR abs(extract(epoch FROM s.expire_at - g.grace_until)) >= 1) \
             ORDER BY g.id LIMIT $3",
        )
        .bind(wanted)
        .bind(now)
        .bind(BATCH)
        .bind(now - Duration::seconds(traffic::SETTLE_SECONDS))
        .fetch_all(conn.conn())
        .await?
    };
    let mut restored = 0;
    for (id, subscription) in rows {
        match restore(
            services,
            squads.remna,
            id,
            SubscriptionId(subscription),
            &known,
            now,
        )
        .await
        {
            Ok(true) => restored += 1,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(subscription, error = %err, "прежние сквады после отсрочки не возвращены");
            }
        }
    }
    Ok(restored)
}

async fn restore(
    services: &Services,
    remna: &dyn RemnawaveApi,
    id: i64,
    subscription: SubscriptionId,
    known: &HashSet<Uuid>,
    now: DateTime<Utc>,
) -> ServiceResult<bool> {
    with_subscription_lock(services, subscription, async {
        let (row, found) = {
            let mut conn = services.store().conn().await?;
            let row: Option<(Uuid, Option<Vec<Uuid>>, DateTime<Utc>)> = sqlx::query_as(
                "SELECT squad, held_squads, grace_until FROM subscription_grace \
                 WHERE id = $1 AND squad IS NOT NULL AND restored_at IS NULL",
            )
            .bind(id)
            .fetch_optional(conn.conn())
            .await?;
            (row, conn.subscriptions().get(subscription).await?)
        };
        let Some((squad, held, until)) = row else {
            return Ok(false);
        };
        let user = match &found.remna {
            Some(link) => match remna.get_user(link.user_id).await {
                Ok(user) => Some(user),
                Err(err) if err.is_not_found() => None,
                Err(err) => return Err(err.into()),
            },
            None => None,
        };
        let Some(user) = user.filter(|user| stuck(user, squad, known)) else {
            mark_restored(services, id, now).await?;
            return Ok(false);
        };
        let wanted: Vec<Uuid> = held
            .unwrap_or_default()
            .into_iter()
            .filter(|s| known.contains(s))
            .collect();
        let mut request = UpdateUserRequest::new(user.id);
        request.active_internal_squads = Some(wanted.clone());
        let user = match remna.update_user(&request).await {
            Ok(user) => user,
            Err(err) => {
                let check = wanted.clone();
                confirm(remna, user.id, err, move |u| {
                    same_squads(&squads_of(u), &check)
                })
                .await?
            }
        };
        let mut tx = services.store().begin().await?;
        let marked = sqlx::query(
            "UPDATE subscription_grace SET restored_at = $2 WHERE id = $1 AND restored_at IS NULL",
        )
        .bind(id)
        .bind(now)
        .execute(tx.conn())
        .await?
        .rows_affected();
        if marked == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        store_user(&mut tx, subscription, &user, None, now).await?;
        tx.audit()
            .record(&Actor::System.audit(
                AUDIT_RESTORED,
                audit_entity::SUBSCRIPTION,
                Some(subscription.0),
                serde_json::json!({
                    "client_id": found.client_id,
                    "grace_squad": squad,
                    "squads": wanted,
                    "grace_until": until,
                    "at": now,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(true)
    })
    .await
}

async fn mark_restored(services: &Services, id: i64, now: DateTime<Utc>) -> ServiceResult<()> {
    let mut conn = services.store().conn().await?;
    sqlx::query(
        "UPDATE subscription_grace SET restored_at = $2 WHERE id = $1 AND restored_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .execute(conn.conn())
    .await?;
    Ok(())
}

async fn remind_due(services: &Services, now: DateTime<Utc>) -> ServiceResult<usize> {
    let rows: Vec<(i64, i64, i64, DateTime<Utc>)> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(
            "SELECT g.id, s.id, s.client_id, g.grace_until FROM subscription_grace g \
             JOIN subscriptions s ON s.id = g.subscription_id JOIN clients c ON c.id = s.client_id \
             WHERE g.status = 'granted' AND g.squad IS NOT NULL AND g.restored_at IS NULL \
               AND g.reminded_at IS NULL AND g.cut_at IS NULL AND g.days >= 2 \
               AND g.grace_until > $1 AND g.grace_until <= $2 \
               AND s.ended_at IS NULL AND s.expire_at IS NOT NULL \
               AND abs(extract(epoch FROM s.expire_at - g.grace_until)) < 1 \
               AND c.status = 'active' AND c.deleted_at IS NULL \
             ORDER BY g.grace_until, g.id LIMIT $3",
        )
        .bind(now)
        .bind(now + Duration::hours(REMIND_HOURS))
        .bind(BATCH)
        .fetch_all(conn.conn())
        .await?
    };
    let mut sent = 0;
    for (id, subscription, client, until) in rows {
        let mut tx = services.store().begin().await?;
        let marked = sqlx::query(
            "UPDATE subscription_grace SET reminded_at = $2 WHERE id = $1 AND reminded_at IS NULL",
        )
        .bind(id)
        .bind(now)
        .execute(tx.conn())
        .await?
        .rows_affected();
        if marked == 0 {
            tx.rollback().await?;
            continue;
        }
        tx.jobs()
            .enqueue(
                &JobPayload::Notify {
                    client_id: ClientId(client),
                    template: TEMPLATE_ENDING.into(),
                    params: serde_json::json!({
                        "subscription_id": subscription,
                        "expire_at": until,
                    }),
                },
                None,
            )
            .await?;
        tx.commit().await?;
        sent += 1;
    }
    Ok(sent)
}
