mod intake;
mod judge;
mod limits;
mod quality;
mod report;
mod routes;
mod secret;
mod setup;
pub mod store;
#[cfg(test)]
mod tests;

pub use intake::ENROLLED_AUDIT;
pub use judge::{Kind, Sign};
pub use routes::{ADDED_AUDIT, CHANGED_AUDIT, CODE_AUDIT, REMOVED_AUDIT, REVOKED_AUDIT};
pub use store::{Notice, ServerNotice, take_notices};

use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Utc};
use intake::Intake;
use judge::{Point, Verdict};
use limits::Limits;
use setup::Files;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_store::{Db, StoreResult};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use store::Incident;

pub const AGENT: &str = "1.1.0";
pub const PACE: u64 = 60;
pub const CHECK_TASK: &str = "check";
pub const CLEAN_TASK: &str = "clean";
pub const QUALITY_TASK: &str = "quality";
pub const PAGE_PATH: &str = "/admin/infra/servers";
const WATCH_GAP_SECONDS: i64 = 180;
const GRACE_MINUTES: i64 = 20;
const BLIND_MINUTES: i64 = 60;
const RECENT_MINUTES: i64 = 5;

#[derive(Default)]
struct Watch(Mutex<Option<(DateTime<Utc>, DateTime<Utc>)>>);

impl Watch {
    fn since(&self, now: DateTime<Utc>) -> DateTime<Utc> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let since = match *slot {
            Some((since, last)) if (now - last).num_seconds() <= WATCH_GAP_SECONDS => since,
            _ => now,
        };
        *slot = Some((since, now));
        since
    }
}

#[derive(Default)]
pub struct ServersModule {
    watch: Watch,
    aim: quality::Aim,
    files: Arc<Files>,
}

impl ServersModule {
    fn intake(&self, ctx: ModuleContext) -> Intake {
        Intake {
            ctx,
            files: self.files.clone(),
        }
    }
}

async fn settle(
    db: &mut impl Db,
    server: i64,
    kind: Kind,
    open: Option<&Incident>,
    verdict: Verdict,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    match (verdict, open) {
        (Verdict::Open(finding), None) => store::begin(db, server, kind, &finding).await,
        (Verdict::Hold(finding), Some(incident)) if kind != Kind::Lost => {
            store::hold(db, incident.id, &finding).await
        }
        (Verdict::Close, Some(incident)) => store::end(db, incident.id, now, true).await,
        _ => Ok(()),
    }
}

async fn check(ctx: &ModuleContext, watch: &Watch) -> Result<(), ModuleError> {
    let now = ctx.core.now();
    let since = watch.since(now);
    let common = Limits::from_config(&ctx.core.module_config(ModuleId::Servers));
    let mut tx = ctx.store.begin().await?;
    let servers = store::watched(&mut tx).await?;
    let window = now - chrono::Duration::minutes(judge::WINDOW_MINUTES);
    let mut samples = store::points(&mut tx, window).await?;
    let open = store::open(&mut tx).await?;
    for server in servers {
        let Some(last_at) = server.last_at else {
            continue;
        };
        let id = server.id;
        let limits = common.with(&server.limits);
        let points = samples.remove(&id).unwrap_or_default();
        let current = |kind| open.iter().find(|i| i.server_id == id && i.kind == kind);

        let quiet = last_at < since && now - since < chrono::Duration::minutes(GRACE_MINUTES);
        let recent = points
            .iter()
            .filter(|p| now - p.at <= chrono::Duration::minutes(RECENT_MINUTES))
            .count();
        let lost = current(Kind::Lost);
        let verdict = judge::lost(
            last_at,
            recent,
            limits.offline,
            lost.map(|i| i.since),
            quiet,
            now,
        );
        settle(&mut tx, id, Kind::Lost, lost, verdict, now).await?;

        if now - last_at > chrono::Duration::minutes(BLIND_MINUTES) {
            for incident in open
                .iter()
                .filter(|i| i.server_id == id && i.kind != Kind::Lost)
            {
                store::end(&mut tx, incident.id, incident.seen_at, false).await?;
            }
            continue;
        }

        let loud = points.iter().take(2).any(|p| judge::loud(p, &limits));
        let usual = if loud {
            store::usual(
                &mut tx,
                id,
                now - chrono::Duration::hours(judge::HISTORY_HOURS),
                now - chrono::Duration::minutes(judge::FRESH_MINUTES),
                judge::HISTORY_LEAST,
            )
            .await?
        } else {
            None
        };
        let attack = current(Kind::Attack);
        let verdict = judge::attack(
            &points,
            usual,
            &limits,
            attack.map(|i| (i.since, i.seen_at)),
        );
        let attacked = match verdict {
            Verdict::Open(_) | Verdict::Hold(_) => true,
            Verdict::Calm => attack.is_some(),
            Verdict::Close => false,
        };
        settle(&mut tx, id, Kind::Attack, attack, verdict, now).await?;

        type Value = fn(&Point) -> Option<f64>;
        let loads: [(Kind, i64, Value); 3] = [
            (Kind::Cpu, limits.cpu, |p| p.cpu),
            (Kind::Steal, limits.steal, |p| p.steal),
            (Kind::Memory, limits.memory, |p| p.memory),
        ];
        for (kind, limit, value) in loads {
            let incident = current(kind);
            if attacked && incident.is_none() {
                continue;
            }
            let verdict = judge::load(&points, limit, value, incident.map(|i| i.since), now);
            settle(&mut tx, id, kind, incident, verdict, now).await?;
        }
        let incident = current(Kind::Disk);
        let verdict = judge::disk(&points, limits.disk, incident.map(|i| i.since));
        settle(&mut tx, id, Kind::Disk, incident, verdict, now).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn clean(ctx: &ModuleContext) -> Result<(), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    store::forget(&mut conn, ctx.core.now()).await?;
    quality::store::forget(&mut conn, ctx.core.now()).await?;
    Ok(())
}

#[async_trait]
impl Module for ServersModule {
    fn id(&self) -> ModuleId {
        ModuleId::Servers
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        let mut fields = vec![quality::field()];
        fields.extend(limits::fields());
        fields
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        let problems = limits::problems(config);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ModuleError::Invalid(problems.join("; ")))
        }
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(self.intake(ctx)))
    }

    fn public_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(intake::public(self.intake(ctx)))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: CHECK_TASK,
                every: Duration::from_secs(60),
            },
            ScheduledTask {
                name: CLEAN_TASK,
                every: Duration::from_secs(3600),
            },
            ScheduledTask {
                name: QUALITY_TASK,
                every: Duration::from_secs(60),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            CHECK_TASK => check(ctx, &self.watch).await,
            CLEAN_TASK => clean(ctx).await,
            QUALITY_TASK => quality::aim(ctx, &self.aim).await,
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
