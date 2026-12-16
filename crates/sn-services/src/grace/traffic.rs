use super::{AUDIT_EXHAUSTED, TEMPLATE_EXHAUSTED, panel_user, same};
use crate::Actor;
use crate::error::ServiceResult;
use crate::node_usage;
use crate::remna_sync::store_user;
use crate::services::Services;
use crate::subscriptions::{confirm, drop_everywhere, with_subscription_lock};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Serialize;
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::plan::whole_seconds;
use sn_domain::traffic::DayMeter;
use sn_remnawave::{RemnawaveApi, UpdateUserRequest};
use sn_store::{Db, audit_entity};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) const SETTLE_SECONDS: i64 = 45;
const CHECK_SECONDS: i64 = 290;
const CUT_SECONDS: i64 = 60;
const DROP_HOURS: i64 = 1;
const SAME_TERM: &str = "s.expire_at IS NOT NULL \
     AND abs(extract(epoch FROM s.expire_at - g.grace_until)) < 1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct GraceTraffic {
    pub limit_bytes: i64,
    pub used_bytes: i64,
    pub exhausted_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct Watched {
    id: i64,
    subscription_id: i64,
    remna_user_id: i64,
    traffic_limit_bytes: i64,
    traffic_used_bytes: i64,
    traffic_day: Option<NaiveDate>,
    traffic_day_bytes: i64,
    traffic_checked_at: Option<DateTime<Utc>>,
}

fn bytes(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn big(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(super) async fn watch(
    services: &Services,
    remna: &dyn RemnawaveApi,
    now: DateTime<Utc>,
) -> ServiceResult<usize> {
    let rows: Vec<Watched> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(&format!(
            "SELECT g.id, g.subscription_id, s.remna_user_id, g.traffic_limit_bytes, g.traffic_used_bytes, \
                    g.traffic_day, g.traffic_day_bytes, g.traffic_checked_at \
             FROM subscription_grace g JOIN subscriptions s ON s.id = g.subscription_id \
             WHERE g.status = 'granted' AND g.traffic_limit_bytes IS NOT NULL AND g.cut_at IS NULL \
               AND g.grace_until > $1 AND s.ended_at IS NULL AND s.remna_user_id IS NOT NULL \
               AND {SAME_TERM} ORDER BY g.id"
        ))
        .bind(now)
        .fetch_all(conn.conn())
        .await?
    };
    let fresh = now - Duration::seconds(CHECK_SECONDS);
    if rows.is_empty()
        || rows
            .iter()
            .filter_map(|row| row.traffic_checked_at)
            .any(|at| at > fresh)
    {
        return Ok(0);
    }
    let nodes: Vec<Uuid> = remna.nodes().await?.into_iter().map(|n| n.uuid).collect();
    if nodes.is_empty() {
        return Ok(0);
    }
    let wanted: HashSet<RemnaUserId> = rows.iter().map(|r| RemnaUserId(r.remna_user_id)).collect();
    let today = now.date_naive();
    let from = rows
        .iter()
        .filter_map(|row| row.traffic_day)
        .min()
        .unwrap_or(today);
    let mut meters: Vec<Option<DayMeter>> = rows
        .iter()
        .map(|row| {
            row.traffic_day.map(|day| DayMeter {
                day,
                day_bytes: bytes(row.traffic_day_bytes),
                total: bytes(row.traffic_used_bytes),
            })
        })
        .collect();
    for day in node_usage::days(from, today) {
        let usage = node_usage::by_node(remna, &nodes, day, &wanted).await?;
        for (row, meter) in rows.iter().zip(&mut meters) {
            let seen: u64 = usage
                .get(&RemnaUserId(row.remna_user_id))
                .map_or(0, |nodes| nodes.values().sum());
            match meter {
                Some(meter) => meter.step(day, seen),
                None if day == today => *meter = Some(DayMeter::start(day, seen)),
                None => {}
            }
        }
    }
    let mut ids = Vec::with_capacity(rows.len());
    let mut used = Vec::with_capacity(rows.len());
    let mut days = Vec::with_capacity(rows.len());
    let mut day_bytes = Vec::with_capacity(rows.len());
    let mut over = Vec::new();
    for (row, meter) in rows.iter().zip(&meters) {
        let Some(meter) = meter else { continue };
        ids.push(row.id);
        used.push(big(meter.total));
        days.push(meter.day);
        day_bytes.push(big(meter.day_bytes));
        if meter.total >= bytes(row.traffic_limit_bytes) {
            over.push((row.id, SubscriptionId(row.subscription_id)));
        }
    }
    {
        let mut conn = services.store().conn().await?;
        sqlx::query(
            "UPDATE subscription_grace g SET traffic_used_bytes = v.used, traffic_day = v.day, \
                 traffic_day_bytes = v.day_bytes, traffic_checked_at = $5 \
             FROM unnest($1::bigint[], $2::bigint[], $3::date[], $4::bigint[]) AS v(id, used, day, day_bytes) \
             WHERE g.id = v.id",
        )
        .bind(&ids)
        .bind(&used)
        .bind(&days)
        .bind(&day_bytes)
        .bind(now)
        .execute(conn.conn())
        .await?;
    }
    Ok(cut_all(services, remna, over, now).await)
}

pub(super) async fn finish_cuts(
    services: &Services,
    remna: &dyn RemnawaveApi,
    now: DateTime<Utc>,
) -> ServiceResult<usize> {
    let rows: Vec<(i64, i64)> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(
            "SELECT id, subscription_id FROM subscription_grace \
             WHERE cut_at IS NOT NULL AND dropped_at IS NULL AND exhausted_at IS NULL \
               AND status = 'granted' ORDER BY id LIMIT $1",
        )
        .bind(super::BATCH)
        .fetch_all(conn.conn())
        .await?
    };
    let rows = rows
        .into_iter()
        .map(|(id, subscription)| (id, SubscriptionId(subscription)))
        .collect();
    Ok(cut_all(services, remna, rows, now).await)
}

async fn cut_all(
    services: &Services,
    remna: &dyn RemnawaveApi,
    rows: Vec<(i64, SubscriptionId)>,
    now: DateTime<Utc>,
) -> usize {
    let mut done = 0;
    for (id, subscription) in rows {
        match cut(services, remna, id, subscription, now).await {
            Ok(true) => done += 1,
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(%subscription, error = %err, "отсрочка с израсходованным трафиком пока не закончена");
            }
        }
    }
    if done > 0 {
        tracing::info!(
            done,
            "отсрочка закончена раньше: израсходован лимит трафика"
        );
    }
    done
}

#[derive(sqlx::FromRow)]
struct Cut {
    expired_at: DateTime<Utc>,
    grace_until: DateTime<Utc>,
    traffic_limit_bytes: Option<i64>,
    traffic_used_bytes: i64,
    cut_at: Option<DateTime<Utc>>,
    busy: bool,
}

async fn plan_cut(services: &Services, id: i64, at: Option<DateTime<Utc>>) -> ServiceResult<()> {
    let mut conn = services.store().conn().await?;
    sqlx::query("UPDATE subscription_grace SET cut_at = $2 WHERE id = $1 AND exhausted_at IS NULL")
        .bind(id)
        .bind(at)
        .execute(conn.conn())
        .await?;
    Ok(())
}

async fn cut(
    services: &Services,
    remna: &dyn RemnawaveApi,
    id: i64,
    subscription: SubscriptionId,
    now: DateTime<Utc>,
) -> ServiceResult<bool> {
    with_subscription_lock(services, subscription, async {
        let (row, found) = {
            let mut conn = services.store().conn().await?;
            let row: Option<Cut> = sqlx::query_as(
                "SELECT g.expired_at, g.grace_until, g.traffic_limit_bytes, g.traffic_used_bytes, g.cut_at, \
                        EXISTS (SELECT 1 FROM orders o WHERE o.subscription_id = g.subscription_id \
                                AND o.status IN ('paid', 'review')) AS busy \
                 FROM subscription_grace g \
                 WHERE g.id = $1 AND g.status = 'granted' AND g.exhausted_at IS NULL",
            )
            .bind(id)
            .fetch_optional(conn.conn())
            .await?;
            (row, conn.subscriptions().get(subscription).await?)
        };
        let Some(row) = row else {
            return Ok(false);
        };
        let Some(user) = panel_user(remna, &found).await? else {
            plan_cut(services, id, None).await?;
            return Ok(false);
        };
        let applied = row.cut_at.is_some_and(|at| same(user.expire_at, at));
        let user = if applied {
            user
        } else {
            let at = whole_seconds(now + Duration::seconds(CUT_SECONDS));
            if row.busy || !same(user.expire_at, row.grace_until) || at >= row.grace_until {
                if row.cut_at.is_some() {
                    plan_cut(services, id, None).await?;
                }
                return Ok(false);
            }
            plan_cut(services, id, Some(at)).await?;
            let mut request = UpdateUserRequest::new(user.id);
            request.expire_at = Some(at);
            match remna.update_user(&request).await {
                Ok(user) => user,
                Err(err) => {
                    confirm(remna, user.id, err, move |u| same(u.expire_at, at)).await?
                }
            }
        };
        let mut tx = services.store().begin().await?;
        let marked = sqlx::query(
            "UPDATE subscription_grace SET grace_until = $2, exhausted_at = $3 \
             WHERE id = $1 AND status = 'granted' AND exhausted_at IS NULL",
        )
        .bind(id)
        .bind(user.expire_at)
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
                AUDIT_EXHAUSTED,
                audit_entity::SUBSCRIPTION,
                Some(subscription.0),
                serde_json::json!({
                    "client_id": found.client_id,
                    "limit_bytes": row.traffic_limit_bytes,
                    "used_bytes": row.traffic_used_bytes,
                    "ended_at": row.expired_at,
                    "planned_until": row.grace_until,
                    "expire_at": user.expire_at,
                    "at": now,
                }),
            ))
            .await?;
        if services.settings().autorenew.grace_traffic_notify {
            tx.jobs()
                .enqueue(
                    &JobPayload::Notify {
                        client_id: found.client_id,
                        template: TEMPLATE_EXHAUSTED.into(),
                        params: serde_json::json!({ "subscription_id": subscription }),
                    },
                    None,
                )
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    })
    .await
}

pub(super) async fn drop_finished(
    services: &Services,
    remna: &dyn RemnawaveApi,
    now: DateTime<Utc>,
) -> ServiceResult<usize> {
    let rows: Vec<(i64, Option<i64>)> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(&format!(
            "SELECT g.id, CASE WHEN g.status = 'granted' AND g.grace_until > $2 AND s.ended_at IS NULL \
                               AND {SAME_TERM} THEN s.remna_user_id END \
             FROM subscription_grace g JOIN subscriptions s ON s.id = g.subscription_id \
             WHERE g.cut_at IS NOT NULL AND g.dropped_at IS NULL AND g.exhausted_at IS NOT NULL \
               AND g.grace_until <= $1 ORDER BY g.id LIMIT $3"
        ))
        .bind(now - Duration::seconds(SETTLE_SECONDS))
        .bind(now - Duration::hours(DROP_HOURS))
        .bind(super::BATCH)
        .fetch_all(conn.conn())
        .await?
    };
    if rows.is_empty() {
        return Ok(0);
    }
    let users: Vec<RemnaUserId> = rows
        .iter()
        .filter_map(|(_, user)| user.map(RemnaUserId))
        .collect();
    let dropped = users.len();
    if !users.is_empty() {
        drop_everywhere(remna, users).await?;
    }
    let ids: Vec<i64> = rows.iter().map(|(id, _)| *id).collect();
    let mut conn = services.store().conn().await?;
    sqlx::query("UPDATE subscription_grace SET dropped_at = $2 WHERE id = ANY($1)")
        .bind(&ids)
        .bind(now)
        .execute(conn.conn())
        .await?;
    Ok(dropped)
}
