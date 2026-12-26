use super::TariffAdmin;
use crate::error::ServiceResult;
use crate::grace;
use crate::subscriptions::quota;
use serde::Serialize;
use sn_domain::ids::{RemnaUserId, SubscriptionId, TariffId};
use sn_domain::settings::SharedRemna;
use sn_domain::tariff::Tariff;
use sn_domain::traffic::with_extra;
use sn_remnawave::{BulkSquadsRequest, BulkUpdateRequest, BulkUserFields, RemnawaveApi};
use sn_store::{Db, LockSpace, TariffLag, TariffParts, TariffUser};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

const APPLY_BATCH: usize = 500;

const SQUADS: TariffParts = TariffParts {
    squads: true,
    ..TariffParts::NONE
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApplyReport {
    pub users: usize,
    pub failed: usize,
    pub squads: bool,
    pub traffic: bool,
    pub devices: bool,
    pub external: bool,
    pub own_traffic: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub resent: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

struct TariffEdit {
    before: Tariff,
    after: Tariff,
    shared: SharedRemna,
    squads: bool,
    traffic: bool,
    devices: bool,
    external: bool,
}

impl TariffEdit {
    fn new(before: &Tariff, after: &Tariff, shared: &SharedRemna) -> TariffEdit {
        let sorted = |tariff: &Tariff| {
            let mut squads = tariff.squads.clone();
            squads.sort();
            squads
        };
        TariffEdit {
            squads: sorted(before) != sorted(after),
            traffic: before.traffic != after.traffic
                || after.periods.iter().any(|p| {
                    before
                        .period(p.id)
                        .is_some_and(|b| b.traffic_limit_bytes != p.traffic_limit_bytes)
                }),
            devices: before.devices.included != after.devices.included,
            external: shared.shared()
                && shared.squad_for(before.external_squad)
                    != shared.squad_for(after.external_squad),
            before: before.clone(),
            after: after.clone(),
            shared: shared.clone(),
        }
    }

    fn any(&self) -> bool {
        self.squads || self.traffic || self.devices || self.external
    }

    fn changes_traffic(&self, user: &TariffUser) -> bool {
        self.traffic
            && self.before.traffic_for(user.period_id) != self.after.traffic_for(user.period_id)
    }

    fn parts(&self, user: &TariffUser) -> TariffParts {
        let traffic = self.changes_traffic(user) && !user.own_traffic;
        TariffParts {
            squads: self.squads,
            traffic,
            reset: traffic && self.before.traffic.reset != self.after.traffic.reset,
            devices: self.devices,
            external: self.external,
        }
    }

    fn due(&self, user: &TariffUser) -> TariffParts {
        let missed = user.lag.map_or(TariffParts::NONE, |lag| lag.parts);
        self.parts(user).with(missed).only(TariffParts {
            traffic: !user.own_traffic,
            reset: !user.own_traffic,
            external: self.shared.shared(),
            ..TariffParts::ALL
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Limits {
    devices: Option<u32>,
    traffic: Option<u64>,
    strategy: bool,
    external: bool,
}

impl Limits {
    fn of(tariff: &Tariff, user: &TariffUser, due: TariffParts) -> Limits {
        let devices = || tariff.devices.included.saturating_add(user.extra_devices);
        let base = || tariff.traffic_for(user.period_id).remna_limit_bytes();
        Limits {
            devices: due
                .devices
                .then(|| user.device_limit.unwrap_or_else(devices)),
            traffic: due.traffic.then(|| with_extra(base(), user.extra_traffic)),
            strategy: due.traffic || due.reset,
            external: due.external,
        }
    }
}

pub(super) struct Rollout {
    edit: TariffEdit,
    users: Vec<TariffUser>,
    substituted: Vec<SubscriptionId>,
}

#[derive(Default)]
struct Tally {
    failed: HashSet<SubscriptionId>,
    resent: HashSet<SubscriptionId>,
}

#[derive(Default)]
struct Outcome {
    missed: Vec<(SubscriptionId, TariffParts)>,
    sent: Vec<(SubscriptionId, TariffLag)>,
}

impl Outcome {
    fn note(
        &mut self,
        tally: &mut Tally,
        edit: &TariffEdit,
        user: &TariffUser,
        parts: TariffParts,
        accepted: bool,
    ) {
        if !accepted {
            self.missed.push((user.id, parts));
            tally.failed.insert(user.id);
            return;
        }
        if let Some(lag) = user.lag {
            self.sent.push((user.id, TariffLag { parts, ..lag }));
        }
        if parts.without(edit.parts(user)).any() {
            tally.resent.insert(user.id);
        }
    }

    async fn save(self, db: &mut impl Db, tariff: TariffId) -> ServiceResult<()> {
        db.tariffs().lock(tariff).await?;
        db.subscriptions().clear_tariff_lags(&self.sent).await?;
        db.subscriptions()
            .mark_tariff_lags(tariff, &self.missed)
            .await?;
        Ok(())
    }
}

impl TariffAdmin<'_> {
    #[cfg(test)]
    pub async fn apply_to_subscribers(
        &self,
        before: &Tariff,
        after: &Tariff,
    ) -> ServiceResult<ApplyReport> {
        let rollout = {
            let mut conn = self.services.store().conn().await?;
            self.rollout(&mut conn, before, after).await?
        };
        Ok(self.send(&rollout).await)
    }

    pub(super) async fn rollout(
        &self,
        db: &mut impl Db,
        before: &Tariff,
        after: &Tariff,
    ) -> ServiceResult<Rollout> {
        let edit = TariffEdit::new(before, after, &self.services.settings().shared_remna);
        Ok(Rollout {
            users: db.subscriptions().linked_for_tariff(after.id, None).await?,
            substituted: quota::substituted(db, after.id).await?,
            edit,
        })
    }

    pub(super) async fn mark_unsent(
        &self,
        db: &mut impl Db,
        rollout: &Rollout,
    ) -> ServiceResult<()> {
        let edit = &rollout.edit;
        let unsent: Vec<(SubscriptionId, TariffParts)> = rollout
            .users
            .iter()
            .map(|user| (user.id, edit.parts(user)))
            .filter(|(_, parts)| parts.any())
            .collect();
        db.subscriptions()
            .mark_tariff_lags(edit.after.id, &unsent)
            .await?;
        Ok(())
    }

    pub(super) async fn send(&self, rollout: &Rollout) -> ApplyReport {
        let Rollout {
            edit,
            users,
            substituted,
        } = rollout;
        let mut report = ApplyReport {
            users: 0,
            failed: 0,
            squads: edit.squads,
            traffic: edit.traffic,
            devices: edit.devices,
            external: edit.external,
            own_traffic: 0,
            resent: 0,
        };
        let mut squads: Vec<SubscriptionId> = Vec::new();
        let mut limits: BTreeMap<Limits, Vec<SubscriptionId>> = BTreeMap::new();
        for user in users {
            let due = edit.due(user);
            let kept = user.own_traffic && edit.changes_traffic(user);
            report.own_traffic += usize::from(kept);
            report.users += usize::from(due.any() || !kept);
            if due.squads {
                squads.push(user.id);
            }
            let due = due.without(SQUADS);
            if due.any() {
                limits
                    .entry(Limits::of(&edit.after, user, due))
                    .or_default()
                    .push(user.id);
            }
        }
        let mut tally = Tally::default();
        if !(squads.is_empty() && limits.is_empty()) {
            self.send_all(edit, squads, limits, substituted, &mut tally)
                .await;
        }
        for user in users {
            let failed = tally.failed.contains(&user.id);
            report.failed += usize::from(failed);
            report.resent += usize::from(!failed && tally.resent.contains(&user.id));
        }
        if !edit.any() {
            report.users = report.failed + report.resent;
        }
        report
    }

    async fn send_all(
        &self,
        edit: &TariffEdit,
        squads: Vec<SubscriptionId>,
        limits: BTreeMap<Limits, Vec<SubscriptionId>>,
        substituted: &[SubscriptionId],
        tally: &mut Tally,
    ) {
        let tariff = edit.after.id;
        let remna = match self.services.remna() {
            Ok(remna) => remna,
            Err(err) => {
                tracing::warn!(%tariff, error = %err, "изменения тарифа не отправлены подписчикам");
                tally.failed.extend(squads);
                tally.failed.extend(limits.into_values().flatten());
                return;
            }
        };
        let (mut apart, usual): (Vec<SubscriptionId>, Vec<SubscriptionId>) = squads
            .into_iter()
            .partition(|id| substituted.binary_search(id).is_ok());
        if edit.squads {
            apart = substituted.to_vec();
        }
        for ids in usual.chunks(APPLY_BATCH).chain(apart.chunks(APPLY_BATCH)) {
            if let Err(err) = self.send_squads(&*remna, edit, ids, tally).await {
                tracing::warn!(%tariff, error = %err, "сквады подписчиков не обновились");
                tally.failed.extend(ids);
            }
        }
        for ids in limits.values().flat_map(|group| group.chunks(APPLY_BATCH)) {
            if let Err(err) = self.send_limits(&*remna, edit, ids, tally).await {
                tracing::warn!(%tariff, error = %err, "лимиты подписчиков не обновились");
                tally.failed.extend(ids);
            }
        }
    }

    async fn send_squads(
        &self,
        remna: &dyn RemnawaveApi,
        edit: &TariffEdit,
        ids: &[SubscriptionId],
        tally: &mut Tally,
    ) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        tx.lock_all(LockSpace::Subscription, ids.iter().map(|id| id.0))
            .await?;
        let tariff = tx.tariffs().get(edit.after.id).await?;
        let target: Vec<Uuid> = tariff.squads.iter().map(|squad| squad.0).collect();
        let mut users = tx
            .subscriptions()
            .linked_for_tariff(tariff.id, Some(ids))
            .await?;
        users.retain(|user| edit.due(user).squads);
        let ids = if edit.squads {
            ids.to_vec()
        } else {
            users.iter().map(|user| user.id).collect()
        };
        let held = grace::hold_for_tariff(&mut tx, tariff.id, &ids, &target).await?;
        let now = self.services.now();
        let cut = quota::show_for_tariff(&mut tx, tariff.id, &ids, &target, &held, now).await?;
        let own: HashSet<RemnaUserId> = cut.values().flatten().copied().collect();
        let movable: Vec<RemnaUserId> = users
            .iter()
            .map(|user| user.user_id)
            .filter(|id| !held.contains(id) && !own.contains(id))
            .collect();
        let mut refused: HashSet<RemnaUserId> = HashSet::new();
        for (squads, user_ids) in std::iter::once((target, movable)).chain(cut) {
            if user_ids.is_empty() {
                continue;
            }
            let request = BulkSquadsRequest {
                user_ids,
                active_internal_squads: squads,
            };
            if let Err(err) = remna.bulk_update_squads(&request).await {
                tracing::warn!(tariff = %tariff.id, error = %err, "сквады подписчиков не обновились");
                refused.extend(request.user_ids);
            }
        }
        let mut outcome = Outcome::default();
        for user in &users {
            let accepted = !refused.contains(&user.user_id);
            outcome.note(tally, edit, user, SQUADS, accepted);
        }
        outcome.save(&mut tx, tariff.id).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn send_limits(
        &self,
        remna: &dyn RemnawaveApi,
        edit: &TariffEdit,
        ids: &[SubscriptionId],
        tally: &mut Tally,
    ) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        tx.lock_all(LockSpace::Subscription, ids.iter().map(|id| id.0))
            .await?;
        let tariff = tx.tariffs().get(edit.after.id).await?;
        let external = edit.shared.squad_for(tariff.external_squad);
        let mut groups: BTreeMap<Limits, Vec<(TariffUser, TariffParts)>> = BTreeMap::new();
        for user in tx
            .subscriptions()
            .linked_for_tariff(tariff.id, Some(ids))
            .await?
        {
            let due = edit.due(&user).without(SQUADS);
            if due.any() {
                groups
                    .entry(Limits::of(&tariff, &user, due))
                    .or_default()
                    .push((user, due));
            }
        }
        let mut outcome = Outcome::default();
        for (limits, users) in groups {
            let of = |wanted: fn(&TariffParts) -> bool| -> Vec<SubscriptionId> {
                let wanted = users.iter().filter(|(_, due)| wanted(due));
                wanted.map(|(user, _)| user.id).collect()
            };
            tx.subscriptions()
                .remeasure_extra_traffic(&of(|due| due.reset), self.services.now())
                .await?;
            let request = BulkUpdateRequest {
                user_ids: users.iter().map(|(user, _)| user.user_id).collect(),
                fields: BulkUserFields {
                    status: None,
                    traffic_limit_bytes: limits
                        .traffic
                        .map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX)),
                    traffic_limit_strategy: limits
                        .strategy
                        .then(|| tariff.traffic.reset.strategy()),
                    expire_at: None,
                    hwid_device_limit: limits
                        .devices
                        .map(|total| (total > 0).then_some(i64::from(total))),
                    tag: None,
                    external_squad_uuid: limits.external.then(|| external.map(|squad| squad.0)),
                },
            };
            let accepted = match remna.bulk_update_users(&request).await {
                Ok(()) => true,
                Err(err) => {
                    tracing::warn!(tariff = %tariff.id, error = %err, "лимиты подписчиков не обновились");
                    false
                }
            };
            if let (true, Some(limit)) = (accepted, limits.traffic) {
                tx.subscriptions()
                    .tariff_traffic_sent(&of(|due| due.traffic), limit)
                    .await?;
            }
            for (user, due) in &users {
                outcome.note(tally, edit, user, *due, accepted);
            }
        }
        outcome.save(&mut tx, tariff.id).await?;
        tx.commit().await?;
        Ok(())
    }
}
