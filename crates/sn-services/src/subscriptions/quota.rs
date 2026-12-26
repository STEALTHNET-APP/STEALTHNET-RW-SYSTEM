use super::traffic::{actions, squads_of};
use super::{SubscriptionOps, confirm, with_subscription_lock};
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::node_usage;
use crate::remna_sync::store_user;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::json;
use sn_domain::ids::{AdminId, RemnaUserId, SubscriptionId, TariffId};
use sn_modules::catalog::limits::quotas::squads::{self, ActiveCut, CutPlan};
use sn_modules::catalog::limits::quotas::store::{self, Event};
use sn_modules::catalog::limits::store as limits;
use sn_modules::{NodeDay, SquadBack, SquadCut};
use sn_remnawave::{
    DropBy, DropConnectionsRequest, RemnaUser, RemnawaveApi, TargetNodes, UpdateUserRequest,
    UserStatus,
};
use sn_store::{Db, audit_entity};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

const WAIT_HOURS: i64 = 1;

struct Hold {
    table: &'static str,
    id: i64,
    squad: Uuid,
    previous: Vec<Uuid>,
}

async fn holds(db: &mut impl Db, id: SubscriptionId) -> ServiceResult<Vec<Hold>> {
    let rows: Vec<(String, i64, Uuid, Vec<Uuid>)> = sqlx::query_as(
        "SELECT kind, id, squad, previous FROM ( \
         SELECT 'grace' AS kind, g.id, g.squad, COALESCE(g.held_squads, '{}') AS previous, \
                COALESCE(g.granted_at, g.created_at) AS since FROM subscription_grace g \
         WHERE g.subscription_id = $1 AND g.squad IS NOT NULL AND g.restored_at IS NULL \
         UNION ALL \
         SELECT 'limits', e.id, e.squad_uuid, ARRAY(SELECT jsonb_array_elements_text(COALESCE(e.previous_squads, '[]'::jsonb))::uuid), \
                e.restricted_at \
         FROM traffic_exceeds e WHERE e.subscription_id = $1 AND e.restriction = 'squad' AND e.squad_uuid IS NOT NULL \
           AND e.restricted_at IS NOT NULL AND e.lifted_at IS NULL \
         UNION ALL \
         SELECT 'automations', m.id, m.squad_uuid, ARRAY(SELECT jsonb_array_elements_text(m.previous_squads)::uuid), \
                m.applied_at \
         FROM automation_measures m WHERE m.subscription_id = $1 AND m.kind = 'squad' AND m.lifted_at IS NULL) held \
         ORDER BY since, id",
    )
    .bind(id.0)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, id, squad, previous)| Hold {
            table: match kind.as_str() {
                "grace" => "grace",
                "limits" => "limits",
                _ => "automations",
            },
            id,
            squad,
            previous,
        })
        .collect())
}

impl Hold {
    fn over(&self, lower: &Hold) -> bool {
        if self.previous.is_empty() {
            self.squad == lower.squad
        } else {
            self.squad != lower.squad && self.previous == [lower.squad]
        }
    }
}

pub(super) async fn previous_of(
    db: &mut impl Db,
    id: SubscriptionId,
    squad: Uuid,
    known: &[Uuid],
) -> ServiceResult<Vec<Uuid>> {
    let own: Vec<Vec<Uuid>> = holds(db, id)
        .await?
        .into_iter()
        .filter(|hold| hold.table != "grace" && hold.squad == squad && !hold.previous.is_empty())
        .map(|hold| hold.previous)
        .collect();
    if own.iter().any(|previous| previous == known) {
        return Ok(known.to_vec());
    }
    Ok(own.into_iter().next().unwrap_or_else(|| known.to_vec()))
}

fn parked(holds: &[Hold], have: &[Uuid]) -> bool {
    holds.iter().any(|hold| squads::same(have, &[hold.squad]))
}

impl Hold {
    fn undone(&self, have: &[Uuid]) -> bool {
        !have.contains(&self.squad)
            || (!self.previous.is_empty() && self.previous.iter().all(|s| have.contains(s)))
    }
}

pub(super) async fn shared(
    db: &mut impl Db,
    id: SubscriptionId,
    squad: Uuid,
    have: &[Uuid],
) -> ServiceResult<Option<Vec<Uuid>>> {
    let holds = holds(db, id).await?;
    let parked = parked(&holds, have);
    let same: Vec<Hold> = holds
        .into_iter()
        .filter(|hold| {
            hold.table == "limits" && hold.squad == squad && (parked || !hold.undone(have))
        })
        .collect();
    if same.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        same.into_iter()
            .map(|hold| hold.previous)
            .find(|previous| !previous.is_empty())
            .unwrap_or_default(),
    ))
}

pub(super) async fn renew_holds(
    db: &mut impl Db,
    id: SubscriptionId,
    squad: Uuid,
    previous: &[Uuid],
) -> ServiceResult<()> {
    for hold in holds(db, id).await? {
        if hold.table != "grace" && hold.squad == squad {
            save_hold(db, &hold, previous).await?;
        }
    }
    Ok(())
}

pub(crate) async fn beneath(
    db: &mut impl Db,
    id: SubscriptionId,
    current: Vec<Uuid>,
) -> ServiceResult<Vec<Uuid>> {
    let holds = holds(db, id).await?;
    let mut base = current;
    let mut passed: Vec<Uuid> = Vec::new();
    while let Some(hold) = holds.iter().find(|hold| {
        hold.table != "grace"
            && !hold.previous.is_empty()
            && !passed.contains(&hold.squad)
            && squads::same(&base, &[hold.squad])
    }) {
        passed.push(hold.squad);
        base = hold.previous.clone();
    }
    Ok(base)
}

pub(crate) async fn close_undone(
    db: &mut impl Db,
    id: SubscriptionId,
    user: &RemnaUser,
    now: DateTime<Utc>,
) -> ServiceResult<()> {
    let have = squads_of(user);
    let holds = holds(db, id).await?;
    let mut gone: Vec<i64> = if parked(&holds, &have) {
        Vec::new()
    } else {
        holds
            .iter()
            .filter(|hold| hold.table == "limits" && hold.undone(&have))
            .map(|hold| hold.id)
            .collect()
    };
    if user.status == UserStatus::Active {
        let off: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM traffic_exceeds WHERE subscription_id = $1 AND restriction = 'disable' \
             AND restricted_at IS NOT NULL AND lifted_at IS NULL",
        )
        .bind(id.0)
        .fetch_all(db.conn())
        .await?;
        gone.extend(off);
    }
    for exceed in gone {
        limits::mark_lifted(db, exceed, now, "changed", None).await?;
    }
    Ok(())
}

pub(super) async fn hand_over(
    db: &mut impl Db,
    id: SubscriptionId,
    squad: Uuid,
    previous: &[Uuid],
) -> ServiceResult<bool> {
    let upper: Vec<Hold> = holds(db, id)
        .await?
        .into_iter()
        .filter(|hold| hold.squad != squad && hold.previous == [squad])
        .collect();
    for hold in &upper {
        save_hold(db, hold, previous).await?;
    }
    Ok(!upper.is_empty())
}

async fn save_hold(db: &mut impl Db, hold: &Hold, previous: &[Uuid]) -> ServiceResult<()> {
    match hold.table {
        "grace" => {
            sqlx::query("UPDATE subscription_grace SET held_squads = $2 WHERE id = $1")
                .bind(hold.id)
                .bind(previous)
                .execute(db.conn())
                .await?;
        }
        "limits" => {
            sqlx::query("UPDATE traffic_exceeds SET previous_squads = $2 WHERE id = $1")
                .bind(hold.id)
                .bind(json!(previous))
                .execute(db.conn())
                .await?;
        }
        _ => {
            sqlx::query("UPDATE automation_measures SET previous_squads = $2 WHERE id = $1")
                .bind(hold.id)
                .bind(json!(previous))
                .execute(db.conn())
                .await?;
        }
    }
    Ok(())
}

pub(crate) async fn unwind(
    db: &mut impl Db,
    remna: &dyn RemnawaveApi,
    id: SubscriptionId,
    current: Vec<Uuid>,
) -> ServiceResult<Vec<Uuid>> {
    let cuts = store::active_cuts(db, id).await?;
    if cuts.is_empty() {
        return Ok(current);
    }
    let known = known_squads(remna).await?;
    Ok(squads::give_back(&current, &cuts, &[])
        .into_iter()
        .filter(|squad| current.contains(squad) || known.contains(squad))
        .collect())
}

pub(crate) async fn restart(
    db: &mut impl Db,
    id: SubscriptionId,
    planned: &[Uuid],
    have: &[Uuid],
    now: DateTime<Utc>,
) -> ServiceResult<()> {
    let cuts: Vec<i64> = store::active_cuts(db, id)
        .await?
        .iter()
        .filter(|cut| have.contains(&cut.cut_squad) || !planned.contains(&cut.cut_squad))
        .map(|cut| cut.id)
        .collect();
    store::mark_lifted(db, &cuts, now, "renewal", None).await?;
    store::restart(db, id, now).await?;
    Ok(())
}

pub(crate) async fn top_up(
    db: &mut impl Db,
    id: SubscriptionId,
    bytes: u64,
    now: DateTime<Utc>,
) -> ServiceResult<()> {
    Ok(store::top_up(db, id, None, bytes, now).await?)
}

pub(crate) async fn substituted(
    db: &mut impl Db,
    tariff: TariffId,
) -> ServiceResult<Vec<SubscriptionId>> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT s.id FROM subscriptions s WHERE s.tariff_id = $1 AND s.remna_user_id IS NOT NULL \
         AND (EXISTS (SELECT 1 FROM subscription_grace g WHERE g.subscription_id = s.id \
                 AND g.squad IS NOT NULL AND g.restored_at IS NULL AND g.status IN ('pending', 'granted')) \
              OR EXISTS (SELECT 1 FROM node_quota_events e WHERE e.subscription_id = s.id \
                 AND e.cut_started_at IS NOT NULL AND e.lifted_at IS NULL)) ORDER BY s.id",
    )
    .bind(tariff.0)
    .fetch_all(db.conn())
    .await?;
    Ok(ids.into_iter().map(SubscriptionId).collect())
}

pub(crate) async fn show_for_tariff(
    db: &mut impl Db,
    tariff: TariffId,
    subscriptions: &[SubscriptionId],
    target: &[Uuid],
    held: &HashSet<RemnaUserId>,
    now: DateTime<Utc>,
) -> ServiceResult<BTreeMap<Vec<Uuid>, Vec<RemnaUserId>>> {
    let mut by_sub: BTreeMap<i64, Vec<ActiveCut>> = BTreeMap::new();
    for cut in store::active_cuts_of_tariff(db, tariff, subscriptions).await? {
        by_sub.entry(cut.subscription_id).or_default().push(cut);
    }
    let mut out: BTreeMap<Vec<Uuid>, Vec<RemnaUserId>> = BTreeMap::new();
    for (id, cuts) in by_sub {
        let user: Option<i64> =
            sqlx::query_scalar("SELECT remna_user_id FROM subscriptions WHERE id = $1")
                .bind(id)
                .fetch_one(db.conn())
                .await?;
        let Some(user) = user.map(RemnaUserId) else {
            continue;
        };
        let shown = squads::show(target, &cuts);
        for (event, gave) in &shown.kept {
            store::start_cut(db, *event, &shown.squads, *gave, now).await?;
        }
        store::mark_lifted(db, &shown.closed, now, "changed", None).await?;
        if held.contains(&user) {
            sqlx::query(
                "UPDATE subscription_grace SET held_squads = $2 WHERE subscription_id = $1 \
                 AND squad IS NOT NULL AND restored_at IS NULL AND status IN ('pending', 'granted')",
            )
            .bind(id)
            .bind(&shown.squads)
            .execute(db.conn())
            .await?;
        } else {
            out.entry(shown.squads).or_default().push(user);
        }
    }
    Ok(out)
}

async fn known_squads(remna: &dyn RemnawaveApi) -> ServiceResult<HashSet<Uuid>> {
    Ok(remna
        .internal_squads()
        .await?
        .internal_squads
        .into_iter()
        .map(|squad| squad.uuid)
        .collect())
}

async fn put_squads(
    remna: &dyn RemnawaveApi,
    user: RemnaUserId,
    wanted: &[Uuid],
) -> ServiceResult<RemnaUser> {
    let mut request = UpdateUserRequest::new(user);
    request.active_internal_squads = Some(wanted.to_vec());
    match remna.update_user(&request).await {
        Ok(user) => Ok(user),
        Err(err) => confirm(remna, user, err, |u| squads::same(&squads_of(u), wanted)).await,
    }
}

enum Cutting {
    Cut(Box<(RemnaUser, Event)>),
    AlreadyCut,
    Stop(SquadCut),
}

impl SubscriptionOps<'_> {
    pub async fn node_traffic(
        &self,
        nodes: &[Uuid],
        since: NaiveDate,
    ) -> ServiceResult<Vec<NodeDay>> {
        let wanted: HashSet<RemnaUserId> = {
            let mut conn = self.services.store().conn().await?;
            let ids: Vec<i64> = sqlx::query_scalar(
                "SELECT remna_user_id FROM subscriptions \
                 WHERE ended_at IS NULL AND remna_user_id IS NOT NULL",
            )
            .fetch_all(conn.conn())
            .await?;
            ids.into_iter().map(RemnaUserId).collect()
        };
        let remna = self.services.remna()?;
        let mut out = Vec::new();
        for day in node_usage::days(since, self.services.now().date_naive()) {
            let users: HashMap<RemnaUserId, HashMap<Uuid, u64>> =
                node_usage::by_node(&*remna, nodes, day, &wanted).await?;
            out.push(NodeDay { day, users });
        }
        Ok(out)
    }

    pub async fn node_traffic_kept(&self) -> ServiceResult<bool> {
        let remna = self.services.remna()?;
        Ok(!remna
            .configuration()
            .await?
            .service
            .disable_user_usage_records)
    }

    pub async fn squad_nodes(&self, squad: Uuid) -> ServiceResult<Vec<Uuid>> {
        let remna = self.services.remna()?;
        Ok(remna
            .squad_accessible_nodes(squad)
            .await?
            .accessible_nodes
            .into_iter()
            .map(|node| node.uuid)
            .collect())
    }

    async fn quota_event(&self, id: i64) -> ServiceResult<Event> {
        let mut conn = self.services.store().conn().await?;
        store::event(&mut conn, id)
            .await?
            .ok_or(ServiceError::NotFound("превышение"))
    }

    pub async fn cut_squad(&self, event_id: i64, nodes: &[Uuid]) -> ServiceResult<SquadCut> {
        let id = self.quota_event(event_id).await?.subscription_id;
        let Some((_, user_id, blocked)) = self.traffic_target(id).await? else {
            return Ok(SquadCut::Skipped("подписка закончилась".into()));
        };
        if blocked {
            return Ok(SquadCut::Later("клиент заблокирован".into()));
        }
        let remna = self.services.remna()?;
        let outcome = with_subscription_lock(
            self.services,
            id,
            Box::pin(self.cut_locked(&*remna, event_id, user_id)),
        )
        .await?;
        match outcome {
            Cutting::Stop(answer) => return Ok(answer),
            Cutting::AlreadyCut => {}
            Cutting::Cut(done) => self.record_cut(&done.0, &done.1).await?,
        }
        let request = DropConnectionsRequest {
            drop_by: DropBy::UserIds {
                user_ids: vec![user_id],
            },
            target_nodes: TargetNodes::SpecificNodes {
                node_uuids: nodes.to_vec(),
            },
        };
        if !nodes.is_empty()
            && let Err(err) = remna.drop_connections(&request).await
        {
            tracing::warn!(subscription = %id, error = %err, "подключения к снятым серверам не сброшены, повторим позже");
            return Ok(SquadCut::Done);
        }
        let mut conn = self.services.store().conn().await?;
        store::mark_dropped(&mut conn, event_id, self.services.now()).await?;
        Ok(SquadCut::Done)
    }

    async fn cut_locked(
        &self,
        remna: &dyn RemnawaveApi,
        event_id: i64,
        user_id: RemnaUserId,
    ) -> ServiceResult<Cutting> {
        let event = self.quota_event(event_id).await?;
        let id = event.subscription_id;
        let Some(squad) = event.cut_squad.filter(|_| event.lifted_at.is_none()) else {
            return Ok(Cutting::Stop(SquadCut::Skipped(
                "снимать уже нечего".into(),
            )));
        };
        if event.cut_at.is_some() {
            return Ok(Cutting::AlreadyCut);
        }
        let started = event.cut_started_at.is_some();
        let (counter, held, others) = {
            let mut conn = self.services.store().conn().await?;
            (
                store::counter(&mut conn, event.rule_id, id).await?,
                !holds(&mut conn, id).await?.is_empty(),
                store::active_cuts(&mut conn, id)
                    .await?
                    .into_iter()
                    .filter(|cut| cut.id != event.id)
                    .collect::<Vec<_>>(),
            )
        };
        let still = counter.is_some_and(|c| {
            c.over() && c.window_start == event.window_start && c.base == event.base_bytes
        });
        if !still && !started {
            return Ok(Cutting::Stop(SquadCut::Skipped(
                "квота уже началась заново".into(),
            )));
        }
        if held {
            return Ok(Cutting::Stop(SquadCut::Later(
                "доступ уже ограничен другим сквадом, сквад снимется после него".into(),
            )));
        }
        let current = match remna.get_user(user_id).await {
            Ok(user) => user,
            Err(err) if err.is_not_found() => {
                return Ok(Cutting::Stop(SquadCut::Skipped(
                    "подписки нет в Remnawave".into(),
                )));
            }
            Err(err) => return Err(err.into()),
        };
        let have = squads_of(&current);
        if started
            && event
                .planned_squads
                .as_ref()
                .is_some_and(|planned| squads::same(planned, &have))
        {
            return Ok(Cutting::Cut(Box::new((current, event))));
        }
        if current.status != UserStatus::Active && !started {
            return Ok(Cutting::Stop(SquadCut::Later(
                "подписка не активна, снимать сквад не стали".into(),
            )));
        }
        let (wanted, gave) = match squads::plan_cut(&have, squad, event.fallback_squad, &others) {
            CutPlan::Change { squads, gave } => (squads, gave),
            CutPlan::Missing => {
                return Ok(Cutting::Stop(SquadCut::Skipped(
                    "у клиента нет этого сквада".into(),
                )));
            }
            CutPlan::OnlySquad => {
                return Ok(Cutting::Stop(SquadCut::Skipped(
                    "это единственный сквад клиента: выберите в правиле сквад-заглушку".into(),
                )));
            }
        };
        {
            let mut conn = self.services.store().conn().await?;
            store::start_cut(&mut conn, event.id, &wanted, gave, self.services.now()).await?;
        }
        let user = if squads::same(&have, &wanted) {
            current
        } else {
            match put_squads(remna, user_id, &wanted).await {
                Ok(user) => user,
                Err(ServiceError::Remna(err)) if !err.outcome_unknown() && !err.is_retryable() => {
                    let now = remna.get_user(user_id).await?;
                    if !squads::same(&squads_of(&now), &wanted) {
                        let mut conn = self.services.store().conn().await?;
                        store::cancel_cut(&mut conn, event.id).await?;
                        return Ok(Cutting::Stop(SquadCut::Refused(err.to_string())));
                    }
                    now
                }
                Err(err) => return Err(err),
            }
        };
        Ok(Cutting::Cut(Box::new((
            user,
            Event {
                planned_squads: Some(wanted),
                gave_fallback: gave,
                ..event
            },
        ))))
    }

    async fn record_cut(&self, user: &RemnaUser, event: &Event) -> ServiceResult<()> {
        let now = self.services.now();
        let id = event.subscription_id;
        let mut tx = self.services.store().begin().await?;
        store::finish_cut(&mut tx, event.id, now).await?;
        store_user(&mut tx, id, user, None, now).await?;
        tx.audit()
            .record(&Actor::System.audit(
                actions::QUOTA_CUT,
                audit_entity::SUBSCRIPTION,
                Some(id.0),
                json!({
                    "client_id": event.client_id,
                    "rule": event.rule_id,
                    "squad": event.cut_squad,
                    "fallback": event.fallback_squad.filter(|_| event.gave_fallback),
                    "squads": event.planned_squads,
                    "used_bytes": event.used_bytes,
                    "limit_bytes": event.limit_bytes,
                    "until": event.window_end,
                    "at": now,
                }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn return_squad(
        &self,
        event_id: i64,
        reason: &str,
        admin: Option<AdminId>,
    ) -> ServiceResult<SquadBack> {
        let id = self.quota_event(event_id).await?.subscription_id;
        let remna = self.services.remna()?;
        with_subscription_lock(
            self.services,
            id,
            Box::pin(self.return_locked(&*remna, event_id, reason, admin)),
        )
        .await
    }

    async fn close_cut(&self, event: &Event, reason: &str) -> ServiceResult<SquadBack> {
        let mut conn = self.services.store().conn().await?;
        store::mark_lifted(&mut conn, &[event.id], self.services.now(), reason, None).await?;
        Ok(SquadBack::Closed)
    }

    async fn return_locked(
        &self,
        remna: &dyn RemnawaveApi,
        event_id: i64,
        reason: &str,
        admin: Option<AdminId>,
    ) -> ServiceResult<SquadBack> {
        let now = self.services.now();
        let event = self.quota_event(event_id).await?;
        let id = event.subscription_id;
        if event.lifted_at.is_some() || event.cut_started_at.is_none() {
            return Ok(SquadBack::Closed);
        }
        let Some((_, user_id, _)) = self.traffic_target(id).await? else {
            return self.close_cut(&event, "ended").await;
        };
        let (cuts, held) = {
            let mut conn = self.services.store().conn().await?;
            (
                store::active_cuts(&mut conn, id).await?,
                holds(&mut conn, id).await?,
            )
        };
        let (closing, left): (Vec<ActiveCut>, Vec<ActiveCut>) =
            cuts.into_iter().partition(|cut| cut.id == event.id);
        let Some(own) = closing.first() else {
            return Ok(SquadBack::Closed);
        };
        let current = match remna.get_user(user_id).await {
            Ok(user) => user,
            Err(err) if err.is_not_found() => return self.close_cut(&event, "ended").await,
            Err(err) => return Err(err.into()),
        };
        let have = squads_of(&current);
        let parked = held.iter().any(|hold| squads::same(&have, &[hold.squad]));
        let planned = event.planned_squads.as_deref().unwrap_or_default();
        let foreign = !parked
            && !have.is_empty()
            && !have.contains(&own.cut_squad)
            && !have.iter().any(|squad| planned.contains(squad));
        if foreign {
            let waited = event
                .lift_wait_at
                .is_some_and(|at| at <= now - Duration::hours(WAIT_HOURS));
            if waited || admin.is_some() {
                return self.close_cut(&event, "changed").await;
            }
            let mut conn = self.services.store().conn().await?;
            store::wait_lift(&mut conn, event.id, now).await?;
            return Ok(SquadBack::Waiting);
        }
        let mut reason = reason;
        let user = if parked {
            current
        } else {
            let wanted = squads::give_back(&have, &closing, &left);
            if squads::same(&have, &wanted) {
                current
            } else {
                match put_squads(remna, user_id, &wanted).await {
                    Ok(user) => user,
                    Err(err) => {
                        if known_squads(remna).await?.contains(&own.cut_squad) {
                            return Err(err);
                        }
                        reason = "gone";
                        let rest: Vec<Uuid> = wanted
                            .into_iter()
                            .filter(|squad| *squad != own.cut_squad)
                            .collect();
                        if squads::same(&have, &rest) || rest.is_empty() {
                            current
                        } else {
                            put_squads(remna, user_id, &rest).await?
                        }
                    }
                }
            }
        };
        let mut tx = self.services.store().begin().await?;
        for (at, hold) in held.iter().enumerate() {
            if held[..at].iter().any(|lower| hold.over(lower)) {
                continue;
            }
            let own = match hold.previous.as_slice() {
                [] if parked => vec![hold.squad],
                [] => continue,
                own => own.to_vec(),
            };
            let previous = squads::give_back(&own, &closing, &left);
            if !squads::same(&previous, &own) {
                save_hold(&mut tx, hold, &previous).await?;
            }
        }
        if let Some(heir) = squads::inherits(own, &left) {
            store::set_gave(&mut tx, heir, true).await?;
        }
        store::mark_lifted(&mut tx, &[event.id], now, reason, admin).await?;
        if admin.is_some() {
            store::set_free(&mut tx, event.rule_id, id).await?;
        }
        store_user(&mut tx, id, &user, None, now).await?;
        let actor = admin.map_or(Actor::System, Actor::Admin);
        tx.audit()
            .record(&actor.audit(
                actions::QUOTA_RETURNED,
                audit_entity::SUBSCRIPTION,
                Some(id.0),
                json!({
                    "client_id": event.client_id,
                    "rule": event.rule_id,
                    "squad": event.cut_squad,
                    "squads": squads_of(&user),
                    "reason": reason,
                    "at": now,
                }),
            ))
            .await?;
        tx.commit().await?;
        let still_cut = left.iter().any(|cut| cut.cut_squad == own.cut_squad);
        Ok(if reason == "gone" || parked || still_cut {
            SquadBack::Closed
        } else {
            SquadBack::Returned
        })
    }
}
