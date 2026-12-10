use crate::error::ServiceResult;
use crate::services::Services;
use serde::{Deserialize, Serialize};
use sn_store::Db;
use std::time::{Duration, Instant};

pub const KEEP_DAYS: i32 = 90;
pub const SWEEP_PORTION: i64 = 1_000;
pub const SWEEP_BUDGET: Duration = Duration::from_secs(5);

const STATE_KEY: &str = "remna_events.sweep";
const CLOCK_AHEAD_SECONDS: i64 = 86_400;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Progress {
    expired: i64,
    scrubbed: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SweepRun {
    pub expired: u64,
    pub scrubbed: u64,
    pub more: bool,
}

pub async fn sweep(services: &Services, portion: i64, budget: Duration) -> ServiceResult<SweepRun> {
    let started = Instant::now();
    let keep_all = services
        .server_clock()
        .drift()
        .is_some_and(|drift| drift.seconds >= CLOCK_AHEAD_SECONDS);
    let mut run = SweepRun::default();
    let mut expiring = !keep_all;
    let mut scrubbing = true;
    loop {
        let mut tx = services.store().begin().await?;
        let before: Progress = tx
            .bot_state()
            .get(STATE_KEY)
            .await?
            .and_then(|state| serde_json::from_value(state).ok())
            .unwrap_or_default();
        let mut progress = before;
        if expiring {
            let done = tx
                .remna_events()
                .expire(progress.expired, KEEP_DAYS, portion)
                .await?;
            progress.expired = done.after;
            run.expired += done.changed;
            expiring = done.more;
        }
        if scrubbing {
            let done = tx
                .remna_events()
                .scrub_addresses(progress.scrubbed, portion)
                .await?;
            progress.scrubbed = done.after;
            run.scrubbed += done.changed;
            scrubbing = done.more;
        }
        if progress != before {
            tx.bot_state()
                .set(
                    STATE_KEY,
                    &serde_json::json!({
                        "expired": progress.expired,
                        "scrubbed": progress.scrubbed,
                    }),
                )
                .await?;
        }
        tx.commit().await?;
        run.more = expiring || scrubbing;
        if !run.more || started.elapsed() >= budget {
            break;
        }
    }
    if run.expired > 0 || run.scrubbed > 0 {
        tracing::info!(
            expired = run.expired,
            scrubbed = run.scrubbed,
            more = run.more,
            "журнал событий Remnawave почищен"
        );
    }
    Ok(run)
}

#[cfg(test)]
mod tests;
