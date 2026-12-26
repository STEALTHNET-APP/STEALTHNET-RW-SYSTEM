use super::{
    SubscriptionOps, actions, actor_fields, confirm, devices_total, ensure_live, linked_user,
    with_subscription_lock,
};
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::remna_sync::store_user;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sn_domain::ids::{ClientId, OrderId, SubscriptionId};
use sn_domain::order::OrderStatus;
use sn_domain::plan::DeviceHold;
use sn_domain::subscription::{ExtraTraffic, Subscription};
use sn_domain::tariff::TrafficLeftover;
use sn_domain::traffic::{
    NextReset, PendingPacks, TrafficReset, TrafficStrategy, next_reset, with_extra,
};
use sn_modules::catalog::limits::quotas::{offer, store};
use sn_modules::catalog::options::{self, limit_without_one};
use sn_modules::{DeviceRefusal, DevicesLeft};
use sn_remnawave::{RemnaUser, RemnawaveApi, UpdateUserRequest, UserStatus};
use sn_store::{AuditEntry, Db, Tx};

const SETTLE_BATCH: i64 = 100;
const RETURN_BATCH: i64 = 100;
const RESET_GRACE_HOURS: i64 = 6;

fn bytes_of(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn window_mode(strategy: TrafficStrategy) -> Option<TrafficReset> {
    match strategy {
        TrafficStrategy::NoReset => None,
        TrafficStrategy::Day => Some(TrafficReset::Day),
        TrafficStrategy::Week => Some(TrafficReset::Week),
        TrafficStrategy::Month => Some(TrafficReset::Month),
        TrafficStrategy::MonthRolling => Some(TrafficReset::MonthRolling),
    }
}

fn lifetime_at_reset(user: &RemnaUser) -> u64 {
    bytes_of(user.user_traffic.lifetime_used_traffic_bytes)
        .saturating_sub(bytes_of(user.user_traffic.used_traffic_bytes))
}

fn traffic_left(limit: u64, user: &RemnaUser) -> bool {
    limit == 0 || limit > bytes_of(user.user_traffic.used_traffic_bytes)
}

async fn move_limit(
    remna: &dyn RemnawaveApi,
    user: &RemnaUser,
    target: u64,
) -> ServiceResult<RemnaUser> {
    let wake = user.status == UserStatus::Limited && traffic_left(target, user);
    if target == bytes_of(user.traffic_limit_bytes) && !wake {
        return Ok(user.clone());
    }
    let mut request = UpdateUserRequest::new(user.id);
    request.traffic_limit_bytes = Some(i64::try_from(target).unwrap_or(i64::MAX));
    if wake {
        request.status = Some(UserStatus::Active);
    }
    match remna.update_user(&request).await {
        Ok(updated) => Ok(updated),
        Err(err) => {
            confirm(remna, user.id, err, |u| {
                bytes_of(u.traffic_limit_bytes) == target
            })
            .await
        }
    }
}

async fn audit(
    tx: &mut Tx,
    subscription: &Subscription,
    action: &str,
    details: serde_json::Value,
    now: DateTime<Utc>,
) -> ServiceResult<()> {
    audit_by(tx, Actor::System, subscription, action, details, now).await
}

async fn audit_by(
    tx: &mut Tx,
    actor: Actor,
    subscription: &Subscription,
    action: &str,
    mut details: serde_json::Value,
    now: DateTime<Utc>,
) -> ServiceResult<()> {
    if let Some(object) = details.as_object_mut() {
        object.insert("client_id".into(), json!(subscription.client_id));
        object.insert("at".into(), json!(now));
    }
    let (actor_kind, actor_id) = actor_fields(actor);
    tx.audit()
        .record(&AuditEntry {
            actor_kind,
            actor_id,
            action: action.to_string(),
            entity_kind: Some("subscription".into()),
            entity_id: Some(subscription.id.0),
            details,
            ip: None,
        })
        .await?;
    Ok(())
}

impl SubscriptionOps<'_> {
    fn window_for(&self, user: &RemnaUser, bytes: u64, now: DateTime<Utc>) -> ExtraTraffic {
        let ends = window_mode(user.traffic_limit_strategy).and_then(|mode| {
            match next_reset(
                mode,
                user.created_at,
                now,
                self.services.settings().remna_offset(),
            ) {
                NextReset::At(at) => Some(at),
                NextReset::OnPayment | NextReset::Never => None,
            }
        });
        ExtraTraffic {
            subscription_id: SubscriptionId(0),
            bytes,
            window_started_at: ends.map(|_| user.last_traffic_reset_at.unwrap_or(now)),
            window_lifetime: ends.map(|_| lifetime_at_reset(user)),
            window_ends_at: ends,
            known_base: None,
        }
    }

    async fn first_in_line(&self, id: SubscriptionId, order_id: OrderId) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        match conn.orders().delivery_blocker(id, order_id).await? {
            Some(public_id) => Err(ServiceError::rejected(
                "addon.wait",
                format!("сначала выдаётся заказ {public_id}"),
            )),
            None => Ok(()),
        }
    }

    async fn active_hold(
        &self,
        id: SubscriptionId,
        now: DateTime<Utc>,
    ) -> ServiceResult<Option<DeviceHold>> {
        let mut conn = self.services.store().conn().await?;
        Ok(options::device_hold(&mut conn, id, now).await?)
    }

    pub async fn apply_device_addon(
        &self,
        order_id: OrderId,
        id: SubscriptionId,
        count: u32,
    ) -> ServiceResult<()> {
        let subscription = self.owned(id, Actor::System).await?;
        ensure_live(&subscription)?;
        self.first_in_line(id, order_id).await?;
        let user_id = linked_user(&subscription)?;
        let tariff_id = subscription
            .tariff_id
            .ok_or_else(|| ServiceError::rejected("addon.no_tariff", "у подписки нет тарифа"))?;
        let included = {
            let mut conn = self.services.store().conn().await?;
            conn.tariffs().get(tariff_id).await?.devices.included
        };
        let remna = self.services.remna()?;
        with_subscription_lock(self.services, id, async {
            let now = self.services.now();
            let subscription = self.owned(id, Actor::System).await?;
            let applied = {
                let mut conn = self.services.store().conn().await?;
                options::devices_applied(&mut conn, order_id).await?
            };
            if applied {
                return Ok(());
            }
            let extra = subscription.extra_devices.saturating_add(count);
            let paid = match subscription.device_limit {
                Some(manual) => manual.saturating_add(extra - subscription.extra_devices),
                None => included.saturating_add(extra),
            };
            let hold = self.active_hold(id, now).await?;
            let target = hold.map_or(paid, |h| h.held_limit.max(paid));
            let before = self.fetch_user(&*remna, &subscription, user_id).await?;
            let after = if before.hwid_device_limit == Some(i64::from(target)) {
                before.clone()
            } else {
                let mut request = UpdateUserRequest::new(user_id);
                request.hwid_device_limit = Some(Some(i64::from(target)));
                match remna.update_user(&request).await {
                    Ok(user) => user,
                    Err(err) => {
                        confirm(&*remna, user_id, err, |u| {
                            u.hwid_device_limit == Some(i64::from(target))
                        })
                        .await?
                    }
                }
            };
            let mut tx = self.services.store().begin().await?;
            tx.subscriptions().set_extra_devices(id, extra).await?;
            if subscription.device_limit.is_some() {
                tx.subscriptions().set_device_limit(id, Some(paid)).await?;
            }
            if let Some(hold) = hold
                && paid > hold.limit_after
            {
                sqlx::query(
                    "UPDATE subscription_device_holds SET limit_after = $2 WHERE subscription_id = $1",
                )
                .bind(id.0)
                .bind(i32::try_from(paid).unwrap_or(i32::MAX))
                .execute(tx.conn())
                .await?;
            }
            options::store_applied_devices(
                &mut tx,
                order_id,
                subscription.extra_devices,
                extra,
            )
            .await?;
            store_user(&mut tx, id, &after, None, now).await?;
            audit(
                &mut tx,
                &subscription,
                actions::DEVICE_ADDON,
                json!({
                    "order_id": order_id,
                    "extra_devices_before": subscription.extra_devices,
                    "extra_devices": extra,
                    "device_limit_before": subscription.device_limit,
                    "device_limit": subscription.device_limit.map(|_| paid),
                    "hwid_limit_before": before.hwid_device_limit,
                    "hwid_limit": after.hwid_device_limit,
                }),
                now,
            )
            .await?;
            tx.commit().await?;
            Ok(())
        })
        .await
    }

    async fn delivering(&self, id: SubscriptionId) -> ServiceResult<bool> {
        let mut conn = self.services.store().conn().await?;
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM orders WHERE subscription_id = $1 AND kind <> 'topup' \
             AND (status = 'paid' OR (status = 'review' AND kind = 'module')))",
        )
        .bind(id.0)
        .fetch_one(conn.conn())
        .await?)
    }

    pub async fn remove_extra_device(
        &self,
        client_id: ClientId,
        id: SubscriptionId,
        extra_now: u32,
    ) -> ServiceResult<Result<DevicesLeft, DeviceRefusal>> {
        let actor = Actor::Client(client_id);
        let subscription = self.owned(id, actor).await?;
        ensure_live(&subscription)?;
        let user_id = linked_user(&subscription)?;
        let remna = self.services.remna()?;
        with_subscription_lock(self.services, id, async {
            let now = self.services.now();
            let subscription = self.owned(id, actor).await?;
            ensure_live(&subscription)?;
            if subscription.extra_devices != extra_now {
                return Ok(Err(DeviceRefusal::Changed));
            }
            let Some(tariff_id) = subscription.tariff_id else {
                return Ok(Err(DeviceRefusal::Nothing));
            };
            let tariff = {
                let mut conn = self.services.store().conn().await?;
                conn.tariffs().get(tariff_id).await?
            };
            let Some(paid) = limit_without_one(
                tariff.devices.included,
                extra_now,
                subscription.device_limit,
            ) else {
                return Ok(Err(DeviceRefusal::Nothing));
            };
            let currency = self.services.settings().currency;
            if !options::removal_lowers_price(&tariff, &subscription, paid, currency) {
                return Ok(Err(DeviceRefusal::Free));
            }
            if self.delivering(id).await? {
                return Ok(Err(DeviceRefusal::Busy));
            }
            let hold = self.active_hold(id, now).await?;
            let (target, held) = options::shown_limit(hold, paid);
            let connected = devices_total(&remna.user_devices(user_id).await?);
            if connected > target {
                return Ok(Err(DeviceRefusal::Connected {
                    connected,
                    limit: target,
                }));
            }
            let before = self.fetch_user(&*remna, &subscription, user_id).await?;
            let after = if before.hwid_device_limit == Some(i64::from(target)) {
                before.clone()
            } else {
                let mut request = UpdateUserRequest::new(user_id);
                request.hwid_device_limit = Some(Some(i64::from(target)));
                match remna.update_user(&request).await {
                    Ok(user) => user,
                    Err(err) => {
                        confirm(&*remna, user_id, err, |u| {
                            u.hwid_device_limit == Some(i64::from(target))
                        })
                        .await?
                    }
                }
            };
            let extra = extra_now - 1;
            let mut tx = self.services.store().begin().await?;
            tx.subscriptions().set_extra_devices(id, extra).await?;
            if subscription.device_limit.is_some() {
                tx.subscriptions().set_device_limit(id, Some(paid)).await?;
            }
            if hold.is_some_and(|h| paid < h.limit_after) {
                sqlx::query(
                    "UPDATE subscription_device_holds SET limit_after = $2 WHERE subscription_id = $1",
                )
                .bind(id.0)
                .bind(i32::try_from(paid).unwrap_or(i32::MAX))
                .execute(tx.conn())
                .await?;
            }
            store_user(&mut tx, id, &after, None, now).await?;
            audit_by(
                &mut tx,
                actor,
                &subscription,
                actions::DEVICE_REMOVED,
                json!({
                    "extra_devices_before": extra_now,
                    "extra_devices": extra,
                    "device_limit_before": subscription.device_limit,
                    "device_limit": subscription.device_limit.map(|_| paid),
                    "hwid_limit_before": before.hwid_device_limit,
                    "hwid_limit": after.hwid_device_limit,
                }),
                now,
            )
            .await?;
            tx.commit().await?;
            Ok(Ok(DevicesLeft {
                extra_now: extra,
                limit: target,
                held,
            }))
        })
        .await
    }

    pub async fn apply_traffic_addon(
        &self,
        order_id: OrderId,
        id: SubscriptionId,
        bytes: u64,
    ) -> ServiceResult<()> {
        let subscription = self.owned(id, Actor::System).await?;
        ensure_live(&subscription)?;
        self.first_in_line(id, order_id).await?;
        let user_id = linked_user(&subscription)?;
        let remna = self.services.remna()?;
        with_subscription_lock(self.services, id, async {
            let now = self.services.now();
            let (applied, pending): (bool, _) = {
                let mut conn = self.services.store().conn().await?;
                let applied = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM extra_traffic_orders \
                     WHERE order_id = $1 AND applied_at IS NOT NULL)",
                )
                .bind(order_id.0)
                .fetch_one(conn.conn())
                .await?;
                (applied, conn.subscriptions().pending_packs(id).await?)
            };
            if applied {
                return Ok(());
            }
            let before = self.fetch_user(&*remna, &subscription, user_id).await?;
            let limit_before = bytes_of(before.traffic_limit_bytes);
            if limit_before == 0 {
                return Err(ServiceError::rejected(
                    "addon.unlimited",
                    "у подписки нет лимита трафика, докупать нечего",
                ));
            }
            let packs = PendingPacks::at(limit_before, pending);
            let target = if packs.has_landed(order_id) {
                limit_before
            } else {
                let target = limit_before.saturating_add(bytes);
                let mut conn = self.services.store().conn().await?;
                sqlx::query(
                    "INSERT INTO extra_traffic_orders (order_id, subscription_id, bytes, limit_target) \
                     VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (order_id) DO UPDATE SET limit_target = EXCLUDED.limit_target",
                )
                .bind(order_id.0)
                .bind(id.0)
                .bind(i64::try_from(bytes).unwrap_or(i64::MAX))
                .bind(i64::try_from(target).unwrap_or(i64::MAX))
                .execute(conn.conn())
                .await?;
                target
            };
            let after = move_limit(&*remna, &before, target).await?;
            let mut tx = self.services.store().begin().await?;
            let current = tx.subscriptions().extra_traffic(id).await?;
            let state = match current {
                Some(mut state) => {
                    state.bytes = state.bytes.saturating_add(bytes);
                    state
                }
                None => ExtraTraffic {
                    subscription_id: id,
                    ..self.window_for(&after, bytes, now)
                },
            };
            tx.subscriptions().set_extra_traffic(&state).await?;
            super::quota::top_up(&mut tx, id, bytes, now).await?;
            sqlx::query("UPDATE extra_traffic_orders SET applied_at = $2 WHERE order_id = $1")
                .bind(order_id.0)
                .bind(now)
                .execute(tx.conn())
                .await?;
            let packs = packs.without(order_id);
            tx.subscriptions()
                .save_pending_packs(&packs.moved_to(bytes_of(after.traffic_limit_bytes)))
                .await?;
            tx.subscriptions().shift_traffic_return(id, bytes).await?;
            store_user(&mut tx, id, &after, None, now).await?;
            audit(
                &mut tx,
                &subscription,
                actions::TRAFFIC_ADDON,
                json!({
                    "order_id": order_id,
                    "bytes": bytes,
                    "traffic_limit_before": limit_before,
                    "traffic_limit": bytes_of(after.traffic_limit_bytes),
                    "extra_traffic": state.bytes,
                }),
                now,
            )
            .await?;
            tx.commit().await?;
            Ok(())
        })
        .await
    }

    pub async fn apply_quota_addon(
        &self,
        order_id: OrderId,
        id: SubscriptionId,
        bytes: u64,
        quotas: &[i64],
    ) -> ServiceResult<()> {
        let subscription = self.owned(id, Actor::System).await?;
        with_subscription_lock(self.services, id, async {
            let now = self.services.now();
            let mut tx = self.services.store().begin().await?;
            let order = tx.orders().lock(order_id).await?;
            if store::sale_of(&mut tx, order_id).await? {
                return Ok(());
            }
            if !matches!(order.status, OrderStatus::Paid | OrderStatus::Review) {
                return Err(ServiceError::rejected(
                    "addon.order_closed",
                    "заказ уже закрыт, гигабайты к квоте не добавлены",
                ));
            }
            ensure_live(&subscription)?;
            let counted = offer::still_counted(&mut tx, id, quotas).await?;
            if counted.is_empty() {
                return Err(ServiceError::rejected(
                    "addon.quota_gone",
                    "квоты, к которой куплены гигабайты, у подписки больше нет: включите квоту и повторите выдачу или верните деньги",
                ));
            }
            let rules: Vec<i64> = counted.iter().map(|quota| quota.id).collect();
            store::sell(&mut tx, order_id, id, &rules, bytes, now).await?;
            audit(
                &mut tx,
                &subscription,
                actions::QUOTA_ADDON,
                json!({
                    "order_id": order_id,
                    "bytes": bytes,
                    "quotas": counted.iter().map(|quota| quota.title.as_str()).collect::<Vec<_>>(),
                }),
                now,
            )
            .await?;
            tx.commit().await?;
            Ok(())
        })
        .await
    }

    pub async fn extra_traffic(&self, id: SubscriptionId) -> ServiceResult<Option<ExtraTraffic>> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn.subscriptions().extra_traffic(id).await?)
    }

    pub async fn settle_extra_traffic(&self, now: DateTime<Utc>) -> ServiceResult<usize> {
        let due = {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions()
                .extra_traffic_due(now, SETTLE_BATCH)
                .await?
        };
        let mut settled = 0;
        for id in due {
            match self.settle_window(id, now).await {
                Ok(true) => settled += 1,
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(subscription = %id, error = %err, "докупленный трафик не сверен");
                }
            }
        }
        Ok(settled)
    }

    pub async fn return_lost_traffic(&self) -> ServiceResult<usize> {
        let lost = {
            let mut conn = self.services.store().conn().await?;
            conn.subscriptions().traffic_returns(RETURN_BATCH).await?
        };
        let mut returned = 0;
        for id in lost {
            match self.return_traffic(id).await {
                Ok(true) => returned += 1,
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(subscription = %id, error = %err, "докупленный трафик не возвращён");
                }
            }
        }
        Ok(returned)
    }

    async fn return_traffic(&self, id: SubscriptionId) -> ServiceResult<bool> {
        let remna = self.services.remna()?;
        with_subscription_lock(self.services, id, async {
            let now = self.services.now();
            let mut conn = self.services.store().conn().await?;
            let Some(lost) = conn.subscriptions().traffic_return(id).await? else {
                return Ok(false);
            };
            let subscription = conn.subscriptions().get(id).await?;
            let state = conn.subscriptions().extra_traffic(id).await?;
            let pending = conn.subscriptions().pending_packs(id).await?;
            drop(conn);
            let user = match &subscription.remna {
                Some(link)
                    if subscription.ended_at.is_none()
                        && state.map_or(0, |state| state.bytes) == lost.bytes =>
                {
                    match remna.get_user(link.user_id).await {
                        Ok(user) => Some(user),
                        Err(err) if err.is_not_found() => None,
                        Err(err) => return Err(err.into()),
                    }
                }
                _ => None,
            };
            let Some(user) = user else {
                let mut conn = self.services.store().conn().await?;
                conn.subscriptions().drop_traffic_return(id).await?;
                return Ok(false);
            };
            let live = bytes_of(user.traffic_limit_bytes);
            let packs = PendingPacks::at(live, pending);
            let landed = packs.landed_bytes();
            let base = live.saturating_sub(landed);
            if ![lost.limit_from, lost.limit_to].contains(&base) {
                let mut tx = self.services.store().begin().await?;
                if let Some(state) = state.filter(|_| base > 0 && !lost.renewed) {
                    tx.subscriptions()
                        .set_extra_traffic(&ExtraTraffic {
                            known_base: Some(base),
                            ..state
                        })
                        .await?;
                }
                tx.subscriptions().drop_traffic_return(id).await?;
                tx.commit().await?;
                return Ok(false);
            }
            let target = lost.limit_to.saturating_add(landed);
            let after = move_limit(&*remna, &user, target).await?;
            let mut tx = self.services.store().begin().await?;
            if let Some(state) = state.filter(|state| state.window_ends_at.is_none()) {
                tx.subscriptions()
                    .set_extra_traffic(&ExtraTraffic {
                        subscription_id: id,
                        ..self.window_for(&after, state.bytes, now)
                    })
                    .await?;
            }
            tx.subscriptions()
                .save_pending_packs(&packs.moved_to(bytes_of(after.traffic_limit_bytes)))
                .await?;
            tx.subscriptions().drop_traffic_return(id).await?;
            store_user(&mut tx, id, &after, None, now).await?;
            audit(
                &mut tx,
                &subscription,
                actions::EXTRA_TRAFFIC_RETURNED,
                json!({
                    "extra_traffic": lost.bytes,
                    "traffic_limit_before": lost.limit_from,
                    "traffic_limit": bytes_of(after.traffic_limit_bytes),
                }),
                now,
            )
            .await?;
            tx.commit().await?;
            Ok(true)
        })
        .await
    }

    async fn settle_window(&self, id: SubscriptionId, now: DateTime<Utc>) -> ServiceResult<bool> {
        let remna = self.services.remna()?;
        with_subscription_lock(self.services, id, async {
            let mut conn = self.services.store().conn().await?;
            let Some(state) = conn.subscriptions().extra_traffic(id).await? else {
                return Ok(false);
            };
            let Some(ends) = state.window_ends_at.filter(|at| *at <= now) else {
                return Ok(false);
            };
            let subscription = conn.subscriptions().get(id).await?;
            let user = match &subscription.remna {
                Some(link) if subscription.ended_at.is_none() => {
                    match remna.get_user(link.user_id).await {
                        Ok(user) => Some(user),
                        Err(err) if err.is_not_found() => None,
                        Err(err) => return Err(err.into()),
                    }
                }
                _ => None,
            };
            let Some(user) = user else {
                conn.subscriptions().clear_extra_traffic(id).await?;
                return Ok(true);
            };
            if window_mode(user.traffic_limit_strategy).is_none() {
                conn.subscriptions()
                    .set_extra_traffic(&ExtraTraffic {
                        window_started_at: None,
                        window_lifetime: None,
                        window_ends_at: None,
                        ..state
                    })
                    .await?;
                return Ok(true);
            }
            let Some(started) = state.window_started_at else {
                conn.subscriptions()
                    .set_extra_traffic(&ExtraTraffic {
                        subscription_id: id,
                        known_base: state.known_base,
                        ..self.window_for(&user, state.bytes, now)
                    })
                    .await?;
                return Ok(false);
            };
            let start_lifetime = state.window_lifetime.unwrap_or_else(|| lifetime_at_reset(&user));
            let reset_seen = user
                .last_traffic_reset_at
                .is_some_and(|at| at > started + Duration::seconds(1))
                || lifetime_at_reset(&user) > start_lifetime;
            if !reset_seen {
                if now < ends + Duration::hours(RESET_GRACE_HOURS) {
                    return Ok(false);
                }
                let next = self.window_for(&user, state.bytes, now);
                conn.subscriptions()
                    .set_extra_traffic(&ExtraTraffic {
                        window_ends_at: next.window_ends_at,
                        ..state
                    })
                    .await?;
                tracing::warn!(subscription = %id, "Remnawave не сбросила трафик в срок, сверка отложена");
                return Ok(false);
            }
            let limit = bytes_of(user.traffic_limit_bytes);
            let spent = lifetime_at_reset(&user).saturating_sub(start_lifetime);
            let leftover = match subscription.tariff_id {
                Some(tariff_id) => match conn.tariffs().get(tariff_id).await {
                    Ok(tariff) => tariff.traffic_leftover(),
                    Err(err) if err.is_not_found() => TrafficLeftover::Burn,
                    Err(err) => return Err(err.into()),
                },
                None => TrafficLeftover::Burn,
            };
            let packs = PendingPacks::at(limit, conn.subscriptions().pending_packs(id).await?);
            let (base, kept) = state.after_window(limit, spent, leftover.carries());
            let target = with_extra(base, kept);
            if target != limit {
                conn.subscriptions()
                    .set_extra_traffic(&ExtraTraffic {
                        known_base: Some(base),
                        ..state
                    })
                    .await?;
            }
            drop(conn);
            let after = move_limit(&*remna, &user, target).await?;
            let mut tx = self.services.store().begin().await?;
            let next = ExtraTraffic {
                subscription_id: id,
                ..self.window_for(&after, kept, now)
            };
            tx.subscriptions().set_extra_traffic(&next).await?;
            tx.subscriptions()
                .save_pending_packs(&packs.moved_to(bytes_of(after.traffic_limit_bytes)))
                .await?;
            store_user(&mut tx, id, &after, None, now).await?;
            audit(
                &mut tx,
                &subscription,
                actions::EXTRA_TRAFFIC_SETTLED,
                json!({
                    "bought": state.bytes,
                    "spent_in_window": spent,
                    "kept": kept,
                    "burned": state.bytes.saturating_sub(kept),
                    "traffic_limit_before": limit,
                    "traffic_limit": bytes_of(after.traffic_limit_bytes),
                }),
                now,
            )
            .await?;
            tx.commit().await?;
            Ok(true)
        })
        .await
    }
}
