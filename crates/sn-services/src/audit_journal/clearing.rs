use super::AuditJournalOps;
use super::labels::{self, Area};
use crate::Actor;
use crate::autorenew::{CHARGE_BLOCKED_AUDIT, CHARGE_UNCLEAR_AUDIT};
use crate::error::{ServiceError, ServiceResult};
use crate::ext_modules::rewards::REWARD_AUDIT;
use crate::inbox::REFUND_REQUESTED_AUDIT;
use crate::inbox::blocked_refund::BLOCKED_REFUND_UNCONFIRMED_AUDIT;
use crate::infra::PAID_ACTION;
use crate::services::Services;
use crate::subscriptions::actions;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sn_domain::access::{AdminPrincipal, AdminRole};
use sn_store::{AuditActionCount, AuditClearScope, Db, LockSpace};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const JOURNAL_CLEARED_AUDIT: &str = "audit.cleared";
pub const JOURNAL_EXPIRED_AUDIT: &str = "audit.expired";
pub const RETENTION_AUDIT: &str = "audit.retention";
pub const RETENTION_KEY: &str = "audit.retention";
pub const RETENTION_CHOICES: [u32; 4] = [30, 90, 180, 365];
pub const CLEAR_DAYS_MAX: u32 = 3_650;
pub const ENTITY: &str = "audit";
pub const RETENTION_SWEEP_START: Duration = Duration::from_secs(15 * 60);
const SWEEP_REST: Duration = Duration::from_secs(24 * 3_600);

pub const KEPT: &[&str] = &[
    JOURNAL_CLEARED_AUDIT,
    JOURNAL_EXPIRED_AUDIT,
    RETENTION_AUDIT,
    actions::ADD_DAYS,
    actions::ADD_DAYS_UNDONE,
    actions::CHANGE_LIMITS,
    actions::BLOCK_ACCESS,
    actions::RESTORE_ACCESS,
    BLOCKED_REFUND_UNCONFIRMED_AUDIT,
    "order.redeliver",
    REFUND_REQUESTED_AUDIT,
    CHARGE_BLOCKED_AUDIT,
    CHARGE_UNCLEAR_AUDIT,
    REWARD_AUDIT,
    PAID_ACTION,
];

pub fn kept(action: &str) -> bool {
    KEPT.contains(&action)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    #[serde(default)]
    pub days: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetentionView {
    pub days: Option<u32>,
    pub choices: [u32; 4],
    pub can_manage: bool,
    pub totp_required: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ClearScope {
    #[serde(default)]
    pub older_than_days: Option<u32>,
    #[serde(default)]
    pub areas: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AreaCount {
    pub id: Area,
    pub title: &'static str,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClearPreview {
    pub removed: i64,
    pub spared: i64,
    pub first: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    pub before: DateTime<Utc>,
    pub areas: Vec<AreaCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClearDone {
    pub removed: i64,
    pub spared: i64,
    pub first: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    pub record: i64,
}

#[derive(Debug, Clone, Default)]
struct Plan {
    removed: i64,
    spared: i64,
    first: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
    only: Vec<String>,
    areas: BTreeMap<usize, i64>,
}

fn plan(counts: &[AuditActionCount], picked: Option<&[Area]>) -> Plan {
    let mut out = Plan::default();
    for row in counts {
        let area = labels::area_of(&row.action);
        let spare = kept(&row.action);
        if let Some(index) = area.and_then(|a| Area::ALL.iter().position(|x| *x == a))
            && !spare
        {
            *out.areas.entry(index).or_default() += row.count;
        }
        let chosen = match picked {
            None => true,
            Some(list) => area.is_some_and(|a| list.contains(&a)),
        };
        if !chosen {
            continue;
        }
        if spare {
            out.spared += row.count;
            continue;
        }
        out.removed += row.count;
        out.only.push(row.action.clone());
        out.first = Some(out.first.map_or(row.oldest, |at| at.min(row.oldest)));
        out.last = Some(out.last.map_or(row.newest, |at| at.max(row.newest)));
    }
    out
}

fn area_counts(plan: &Plan) -> Vec<AreaCount> {
    Area::ALL
        .iter()
        .enumerate()
        .map(|(index, area)| AreaCount {
            id: *area,
            title: area.title(),
            count: plan.areas.get(&index).copied().unwrap_or(0),
        })
        .collect()
}

fn rejected(code: &'static str, message: &str) -> ServiceError {
    ServiceError::rejected(code, message)
}

fn owner_only(actor: &AdminPrincipal) -> ServiceResult<()> {
    if actor.api_key.is_some() || actor.role != AdminRole::Owner {
        Err(ServiceError::Forbidden)
    } else {
        Ok(())
    }
}

fn can_manage(actor: &AdminPrincipal) -> bool {
    owner_only(actor).is_ok()
}

fn picked_areas(scope: &ClearScope) -> ServiceResult<Option<Vec<Area>>> {
    let Some(list) = &scope.areas else {
        return Ok(None);
    };
    let mut areas = Vec::new();
    for raw in list {
        let area = Area::parse(raw.trim())
            .ok_or_else(|| rejected("audit.area", "Неизвестный раздел: обновите страницу"))?;
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    areas.sort_by_key(|area| Area::ALL.iter().position(|x| x == area));
    if areas.is_empty() {
        return Err(rejected(
            "audit.clear_areas",
            "Отметьте хотя бы один раздел журнала",
        ));
    }
    Ok((areas.len() < Area::ALL.len()).then_some(areas))
}

fn clear_days(scope: &ClearScope) -> ServiceResult<Option<u32>> {
    match scope.older_than_days {
        None => Ok(None),
        Some(days) if (1..=CLEAR_DAYS_MAX).contains(&days) => Ok(Some(days)),
        Some(_) => Err(rejected(
            "audit.clear_days",
            "Срок очистки — от 1 дня до 10 лет",
        )),
    }
}

fn retention_days(days: Option<u32>) -> ServiceResult<Option<u32>> {
    match days {
        None => Ok(None),
        Some(days) if RETENTION_CHOICES.contains(&days) => Ok(Some(days)),
        Some(_) => Err(rejected(
            "audit.retention_days",
            "Срок хранения — 30, 90, 180 или 365 дней",
        )),
    }
}

fn area_codes(areas: Option<&[Area]>) -> Value {
    match areas {
        None => json!("all"),
        Some(list) => json!(list.iter().map(|a| a.as_str()).collect::<Vec<_>>()),
    }
}

pub async fn current_retention(db: &mut impl Db) -> ServiceResult<Retention> {
    Ok(db
        .settings()
        .get_as::<Retention>(RETENTION_KEY)
        .await?
        .unwrap_or_default())
}

struct Purge {
    actor: Actor,
    ip: Option<String>,
    days: Option<u32>,
    areas: Option<Vec<Area>>,
}

async fn purge(
    services: &Services,
    action: &'static str,
    run: Purge,
) -> ServiceResult<Option<ClearDone>> {
    let mut tx = services.store().begin().await?;
    tx.lock(LockSpace::AuditJournal, 0).await?;
    let before = tx.audit_journal().boundary(run.days).await?;
    let counts = tx.audit_journal().counts_before(before).await?;
    let plan = plan(&counts, run.areas.as_deref());
    if plan.removed == 0 {
        return Ok(None);
    }
    let scope = match &run.areas {
        None => AuditClearScope::AllExcept(KEPT.iter().map(|a| (*a).to_string()).collect()),
        Some(_) => AuditClearScope::Only(plan.only.clone()),
    };
    let removed = tx.audit_journal().remove_before(before, &scope).await?;
    let mut details = json!({
        "count": removed.removed,
        "first": removed.oldest,
        "last": removed.newest,
        "older_than_days": run.days.unwrap_or(0),
        "spared": plan.spared,
    });
    if action == JOURNAL_CLEARED_AUDIT {
        details["sections"] = area_codes(run.areas.as_deref());
    }
    let mut entry = run.actor.audit(action, ENTITY, None, details);
    entry.ip = run.ip;
    let record = tx.audit().record(&entry).await?;
    tx.commit().await?;
    Ok(Some(ClearDone {
        removed: removed.removed,
        spared: plan.spared,
        first: removed.oldest,
        last: removed.newest,
        record,
    }))
}

impl AuditJournalOps<'_> {
    async fn retention_view(
        &self,
        actor: &AdminPrincipal,
        days: Option<u32>,
    ) -> ServiceResult<RetentionView> {
        let manage = can_manage(actor);
        let totp_required = if manage {
            let mut conn = self.services.store().conn().await?;
            conn.admins().get(actor.admin_id).await?.totp.is_some()
        } else {
            false
        };
        Ok(RetentionView {
            days,
            choices: RETENTION_CHOICES,
            can_manage: manage,
            totp_required,
        })
    }

    pub async fn retention(&self, actor: &AdminPrincipal) -> ServiceResult<RetentionView> {
        let saved = {
            let mut conn = self.services.store().conn().await?;
            current_retention(&mut conn).await?
        };
        self.retention_view(actor, saved.days).await
    }

    pub async fn set_retention(
        &self,
        actor: &AdminPrincipal,
        days: Option<u32>,
        confirm: (&str, Option<&str>),
        ip: Option<String>,
    ) -> ServiceResult<RetentionView> {
        owner_only(actor)?;
        let days = retention_days(days)?;
        self.services
            .auth()
            .confirm_admin(actor.admin_id, confirm.0, confirm.1)
            .await?;
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::AuditJournal, 0).await?;
        let before = current_retention(&mut tx).await?;
        if before.days != days {
            match days {
                Some(_) => {
                    tx.settings()
                        .set_as(RETENTION_KEY, &Retention { days }, Some(actor.admin_id))
                        .await?;
                }
                None => {
                    tx.settings().delete(RETENTION_KEY).await?;
                }
            }
            let mut entry = Actor::Admin(actor.admin_id).audit(
                RETENTION_AUDIT,
                ENTITY,
                None,
                json!({
                    "from": { "retention_days": before.days },
                    "to": { "retention_days": days },
                }),
            );
            entry.ip = ip;
            tx.audit().record(&entry).await?;
        }
        tx.commit().await?;
        self.retention_view(actor, days).await
    }

    pub async fn clear_preview(
        &self,
        actor: &AdminPrincipal,
        scope: &ClearScope,
    ) -> ServiceResult<ClearPreview> {
        owner_only(actor)?;
        let days = clear_days(scope)?;
        let areas = picked_areas(scope)?;
        let mut conn = self.services.store().conn().await?;
        let before = conn.audit_journal().boundary(days).await?;
        let counts = conn.audit_journal().counts_before(before).await?;
        let plan = plan(&counts, areas.as_deref());
        Ok(ClearPreview {
            removed: plan.removed,
            spared: plan.spared,
            first: plan.first,
            last: plan.last,
            before,
            areas: area_counts(&plan),
        })
    }

    pub async fn clear(
        &self,
        actor: &AdminPrincipal,
        scope: &ClearScope,
        confirm: (&str, Option<&str>),
        ip: Option<String>,
    ) -> ServiceResult<ClearDone> {
        owner_only(actor)?;
        let days = clear_days(scope)?;
        let areas = picked_areas(scope)?;
        self.services
            .auth()
            .confirm_admin(actor.admin_id, confirm.0, confirm.1)
            .await?;
        let services = self.services.clone();
        let task = Purge {
            actor: Actor::Admin(actor.admin_id),
            ip,
            days,
            areas,
        };
        let done = tokio::spawn(async move { purge(&services, JOURNAL_CLEARED_AUDIT, task).await })
            .await
            .map_err(|err| ServiceError::Internal(format!("очистка журнала: {err}")))??;
        done.ok_or_else(|| {
            rejected(
                "audit.nothing_to_clear",
                "Под эти условия записей нет: удалять нечего",
            )
        })
    }

    pub async fn expire(&self) -> ServiceResult<Option<ClearDone>> {
        let days = {
            let mut conn = self.services.store().conn().await?;
            current_retention(&mut conn).await?.days
        };
        let Some(days) = days.filter(|d| RETENTION_CHOICES.contains(d)) else {
            return Ok(None);
        };
        let done = purge(
            self.services,
            JOURNAL_EXPIRED_AUDIT,
            Purge {
                actor: Actor::System,
                ip: None,
                days: Some(days),
                areas: None,
            },
        )
        .await?;
        if let Some(done) = &done {
            tracing::info!(
                removed = done.removed,
                days,
                "журнал действий очищен по сроку хранения"
            );
        }
        Ok(done)
    }
}

#[derive(Debug)]
pub struct RetentionSweep {
    wake: Instant,
}

impl RetentionSweep {
    pub fn starting_in(delay: Duration) -> Self {
        RetentionSweep {
            wake: Instant::now() + delay,
        }
    }

    pub async fn run(&mut self, services: &Services) -> ServiceResult<i64> {
        let now = Instant::now();
        if now < self.wake {
            return Ok(0);
        }
        self.wake = now + SWEEP_REST;
        Ok(services
            .audit_journal()
            .expire()
            .await?
            .map_or(0, |done| done.removed))
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;
    use chrono::TimeZone;

    fn row(action: &str, count: i64, day: u32) -> AuditActionCount {
        let at = Utc.with_ymd_and_hms(2026, 10, day, 12, 0, 0).unwrap();
        AuditActionCount {
            action: action.into(),
            count,
            oldest: at,
            newest: at,
        }
    }

    #[test]
    fn нужные_панели_записи_не_попадают_в_удаление() {
        let counts = [
            row("settings.provider_check", 40, 3),
            row("subscription.add_days", 7, 1),
            row("client.block", 2, 9),
            row(JOURNAL_CLEARED_AUDIT, 1, 5),
            row("demo.unknown", 3, 2),
        ];
        let all = plan(&counts, None);
        assert_eq!(all.removed, 45);
        assert_eq!(all.spared, 8);
        assert_eq!(
            all.first,
            Some(Utc.with_ymd_and_hms(2026, 10, 2, 12, 0, 0).unwrap())
        );
        assert_eq!(
            all.last,
            Some(Utc.with_ymd_and_hms(2026, 10, 9, 12, 0, 0).unwrap())
        );
        let settings = plan(&counts, Some(&[Area::Settings]));
        assert_eq!(settings.removed, 40);
        assert_eq!(settings.spared, 0);
        assert_eq!(settings.only, vec!["settings.provider_check".to_string()]);
        let views = area_counts(&settings);
        let count = |area: Area| views.iter().find(|v| v.id == area).unwrap().count;
        assert_eq!(count(Area::Settings), 40);
        assert_eq!(count(Area::Clients), 2);
        assert_eq!(count(Area::Subscriptions), 0);
    }

    #[test]
    fn выбор_разделов_и_сроков_проверяется() {
        let scope = |days: Option<u32>, areas: Option<Vec<&str>>| ClearScope {
            older_than_days: days,
            areas: areas.map(|list| list.into_iter().map(str::to_string).collect()),
        };
        assert_eq!(picked_areas(&scope(None, None)).unwrap(), None);
        let every: Vec<&str> = Area::ALL.iter().map(|a| a.as_str()).collect();
        assert_eq!(picked_areas(&scope(None, Some(every))).unwrap(), None);
        assert_eq!(
            picked_areas(&scope(None, Some(vec!["money", "money"]))).unwrap(),
            Some(vec![Area::Money])
        );
        assert_eq!(
            picked_areas(&scope(None, Some(vec![]))).unwrap_err().code(),
            "audit.clear_areas"
        );
        assert_eq!(
            picked_areas(&scope(None, Some(vec!["nope"])))
                .unwrap_err()
                .code(),
            "audit.area"
        );
        assert_eq!(clear_days(&scope(Some(30), None)).unwrap(), Some(30));
        assert_eq!(clear_days(&scope(None, None)).unwrap(), None);
        assert!(clear_days(&scope(Some(0), None)).is_err());
        assert!(clear_days(&scope(Some(CLEAR_DAYS_MAX + 1), None)).is_err());
        assert_eq!(retention_days(Some(90)).unwrap(), Some(90));
        assert_eq!(retention_days(None).unwrap(), None);
        assert!(retention_days(Some(60)).is_err());
    }
}
