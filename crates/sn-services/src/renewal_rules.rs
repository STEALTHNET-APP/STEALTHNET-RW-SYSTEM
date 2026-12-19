use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::Serialize;
use sn_domain::client::Locale;
use sn_domain::format;
use sn_domain::ids::SubscriptionId;
use sn_domain::lang;
use sn_domain::order::{NewOrder, OrderKind};
use sn_domain::plan::{Lapse, PlanKind};
use sn_domain::renewal::{Counter, burn_deadline};
use sn_domain::subscription::Subscription;
use sn_domain::tariff::Tariff;
use sn_domain::traffic::{TrafficPolicy, TrafficStrategy, unused_extra};
use sn_store::{Db, LockSpace, Tx};

pub const TOO_SOON: &str = "renewal.too_soon";
const WARN_HOURS: i64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LeftoverNote {
    pub bytes: u64,
    pub burned: bool,
    pub until: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MovedNote {
    pub bytes: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
}

async fn pause_days(
    db: &mut impl Db,
    subscription: SubscriptionId,
    now: DateTime<Utc>,
) -> ServiceResult<Option<(i32, DateTime<Utc>)>> {
    Ok(sqlx::query_as(
        "SELECT (t.renewal->>'min_days')::int, s.expire_at \
         FROM subscriptions s JOIN tariffs t ON t.id = s.tariff_id AND t.deleted_at IS NULL \
         WHERE s.id = $1 AND t.renewal->>'min_days' IS NOT NULL \
           AND s.kind <> 'trial' AND s.ended_at IS NULL \
           AND s.status IN ('active', 'limited') AND s.expire_at > $2 \
           AND NOT EXISTS (SELECT 1 FROM subscription_grace g WHERE g.subscription_id = s.id \
                           AND g.status IN ('pending', 'granted') AND g.expired_at <= $2)",
    )
    .bind(subscription.0)
    .bind(now)
    .fetch_optional(db.conn())
    .await?)
}

async fn opens_at(
    db: &mut impl Db,
    subscription: SubscriptionId,
    (days, expire_at): (i32, DateTime<Utc>),
    now: DateTime<Utc>,
) -> ServiceResult<Option<DateTime<Utc>>> {
    let last: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT max(paid_at) FROM orders WHERE subscription_id = $1 AND kind = 'renewal' \
         AND status IN ('paid', 'fulfilled', 'review')",
    )
    .bind(subscription.0)
    .fetch_one(db.conn())
    .await?;
    Ok(last
        .map(|at| (at + Duration::days(i64::from(days))).min(expire_at))
        .filter(|at| *at > now))
}

pub(crate) async fn renewal_from(
    db: &mut impl Db,
    subscription: SubscriptionId,
    now: DateTime<Utc>,
) -> ServiceResult<Option<DateTime<Utc>>> {
    match pause_days(db, subscription, now).await? {
        Some(pause) => opens_at(db, subscription, pause, now).await,
        None => Ok(None),
    }
}

pub fn moment(at: DateTime<Utc>, offset: FixedOffset, locale: Locale) -> String {
    let local = at.with_timezone(&offset);
    let date = format::date_in(local.date_naive(), locale);
    let zone = format::utc_label(offset);
    let time = local.format("%H:%M");
    match locale {
        Locale::Ru => format!("{date} в\u{a0}{time} ({zone})"),
        Locale::En => format!("{date} at\u{a0}{time} ({zone})"),
    }
}

fn too_soon(services: &Services, at: DateTime<Utc>) -> ServiceError {
    let at = moment(at, services.settings().remna_offset(), lang::current());
    ServiceError::rejected(
        TOO_SOON,
        lang::pick(
            "Эту подписку уже продлевали недавно. Продлить снова можно с {at}.",
            "This subscription was renewed recently. You can renew it again from {at}.",
        )
        .replace("{at}", &at),
    )
}

pub(crate) async fn allow(
    services: &Services,
    db: &mut impl Db,
    kind: PlanKind,
    current: Option<&Subscription>,
) -> ServiceResult<()> {
    let (PlanKind::Renewal, Some(current)) = (kind, current) else {
        return Ok(());
    };
    match renewal_from(db, current.id, services.now()).await? {
        Some(at) => Err(too_soon(services, at)),
        None => Ok(()),
    }
}

pub(crate) async fn allow_locked(
    services: &Services,
    tx: &mut Tx,
    order: &NewOrder,
) -> ServiceResult<()> {
    let (OrderKind::Renewal, Some(subscription)) = (order.kind, order.subscription_id) else {
        return Ok(());
    };
    let now = services.now();
    let Some(pause) = pause_days(tx, subscription, now).await? else {
        return Ok(());
    };
    tx.lock(LockSpace::Renewal, subscription.0).await?;
    match opens_at(tx, subscription, pause, now).await? {
        Some(at) => Err(too_soon(services, at)),
        None => Ok(()),
    }
}

pub(crate) async fn leftover_note(
    db: &mut impl Db,
    tariff: &Tariff,
    policy: &TrafficPolicy,
    current: &Subscription,
    lapse: Option<Lapse>,
    now: DateTime<Utc>,
) -> ServiceResult<Option<LeftoverNote>> {
    leftover(
        db,
        tariff,
        policy,
        current,
        lapse,
        now,
        Some(Duration::hours(WARN_HOURS)),
    )
    .await
}

pub(crate) async fn burn_warning(
    db: &mut impl Db,
    tariff: &Tariff,
    policy: &TrafficPolicy,
    current: &Subscription,
    lapse: Option<Lapse>,
    now: DateTime<Utc>,
) -> ServiceResult<Option<LeftoverNote>> {
    Ok(leftover(db, tariff, policy, current, lapse, now, None)
        .await?
        .filter(|note| !note.burned))
}

async fn leftover(
    db: &mut impl Db,
    tariff: &Tariff,
    policy: &TrafficPolicy,
    current: &Subscription,
    lapse: Option<Lapse>,
    now: DateTime<Utc>,
    window: Option<Duration>,
) -> ServiceResult<Option<LeftoverNote>> {
    let mirror = &current.mirror;
    let (Some(limit), Some(used), Some(expire_at)) = (
        mirror.traffic_limit_bytes,
        mirror.traffic_used_bytes,
        mirror.expire_at,
    ) else {
        return Ok(None);
    };
    if !tariff.renewal.burns(policy)
        || limit <= used
        || mirror.traffic_strategy != Some(TrafficStrategy::NoReset)
    {
        return Ok(None);
    }
    let end = lapse.map_or(expire_at, |lapse| lapse.until.max(expire_at));
    let deadline = burn_deadline(expire_at, lapse);
    let burned = now > deadline;
    if !burned && window.is_some_and(|window| end > now + window) {
        return Ok(None);
    }
    let extra = db
        .subscriptions()
        .extra_traffic(current.id)
        .await?
        .map_or(0, |extra| extra.bytes);
    let bytes = limit - used - unused_extra(limit, used, extra);
    Ok((bytes > 0).then_some(LeftoverNote {
        bytes,
        burned,
        until: if burned || end > now { end } else { deadline },
    }))
}

pub(crate) async fn moved_note(
    db: &mut impl Db,
    tariff: &Tariff,
    policy: &TrafficPolicy,
    current: &Subscription,
    lapse: Option<Lapse>,
    now: DateTime<Utc>,
) -> ServiceResult<Option<MovedNote>> {
    let mirror = &current.mirror;
    let (Some(limit), Some(used), Some(expire_at)) = (
        mirror.traffic_limit_bytes.filter(|limit| *limit > 0),
        mirror.traffic_used_bytes,
        mirror.expire_at,
    ) else {
        return Ok(None);
    };
    let extra = db
        .subscriptions()
        .extra_traffic(current.id)
        .await?
        .map_or(0, |extra| extra.bytes);
    let base = policy.remna_limit_bytes();
    let counter = Counter::new(limit, used, extra, tariff.traffic_leftover().carries());
    let end = lapse.map_or(expire_at, |lapse| lapse.until.max(expire_at));
    let deadline = burn_deadline(expire_at, lapse);
    let after = |late| {
        tariff
            .renewal
            .renewed(base, counter, late)
            .map_or(base, |(total, _)| total)
    };
    let total = after(now > deadline);
    let shrinks =
        now <= deadline && after(true) < total && end <= now + Duration::hours(WARN_HOURS);
    Ok((total > base).then_some(MovedNote {
        bytes: total - base,
        total,
        until: shrinks.then_some(if end > now { end } else { deadline }),
    }))
}

#[cfg(test)]
mod tests;
