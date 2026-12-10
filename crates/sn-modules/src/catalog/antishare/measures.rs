use super::measure_store::{self as rows, Measure, Opened, Target};
use super::store::{self, EPISODE_DAYS, Forecast};
use super::{Settings, round};
use crate::catalog::automations::{self, store as automation_store};
use crate::catalog::limits::{offset_of, store::offset_minutes, until_text};
use crate::context::{Lifted, ModuleContext, Notification, SuspendCause, Suspended};
use crate::error::ModuleError;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, Db, StoreResult, audit_entity};
use std::collections::HashSet;
use std::time::Instant;

pub const SETTINGS_KEY: &str = "antishare.measures";
pub const TEMPLATE_WARNING: &str = "sharing_warning";
pub const TEMPLATE_SUSPENDED: &str = "sharing_suspended";
pub const TEMPLATE_RESUMED: &str = "sharing_resumed";
pub const SCORE_RANGE: (i32, i32) = (50, 95);
pub const HOURS_RANGE: (u32, u32) = (1, 720);
pub const PAUSE_RANGE: (u32, u32) = (1, 168);
pub const HOURLY_RANGE: (u32, u32) = (1, 500);
pub const LADDER_DAYS: i64 = EPISODE_DAYS;
pub const WARN_AGAIN_DAYS: i64 = 7;
pub const WROTE_DAYS: i64 = 3;
pub const TRIES_MAX: i32 = 5;
pub const PER_ROUND: usize = 50;
const APPROVAL_HOURS: i64 = 24;
const LATE_HOURS: i64 = 2;
const ROUND_SECONDS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Warn,
    Drop,
    Suspend,
}

impl Step {
    pub const ALL: [Step; 3] = [Step::Warn, Step::Drop, Step::Suspend];

    pub const fn as_str(self) -> &'static str {
        match self {
            Step::Warn => "warn",
            Step::Drop => "drop",
            Step::Suspend => "suspend",
        }
    }

    pub fn parse(raw: &str) -> Option<Step> {
        Step::ALL.into_iter().find(|step| step.as_str() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub at: DateTime<Utc>,
    pub clients: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Halt {
    pub at: DateTime<Utc>,
    pub told: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Measures {
    pub score: i32,
    pub warn: bool,
    pub drop: bool,
    pub suspend: bool,
    pub hours: u32,
    pub pause_hours: u32,
    pub spare_paying: bool,
    pub hourly: u32,
    pub halted: Option<Halt>,
    pub approval: Option<Approval>,
}

impl Default for Measures {
    fn default() -> Self {
        Measures {
            score: 80,
            warn: false,
            drop: false,
            suspend: false,
            hours: 24,
            pause_hours: 24,
            spare_paying: true,
            hourly: 20,
            halted: None,
            approval: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MeasuresInput {
    pub score: i32,
    pub warn: bool,
    pub drop: bool,
    pub suspend: bool,
    pub hours: u32,
    pub pause_hours: u32,
    pub spare_paying: bool,
    pub hourly: u32,
    #[serde(default)]
    pub confirmed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Past {
    pub warned: Option<DateTime<Utc>>,
    pub dropped: Option<DateTime<Utc>>,
    pub suspended: Option<DateTime<Utc>>,
    pub failed: Option<DateTime<Utc>>,
}

impl Past {
    fn of(&self, step: Step) -> Option<DateTime<Utc>> {
        match step {
            Step::Warn => self.warned,
            Step::Drop => self.dropped,
            Step::Suspend => self.suspended,
        }
    }

    pub fn latest(&self) -> Option<DateTime<Utc>> {
        self.warned
            .max(self.dropped)
            .max(self.suspended)
            .max(self.failed)
    }

    fn opening(&self, now: DateTime<Utc>) -> bool {
        self.latest()
            .is_none_or(|at| now - at >= Duration::days(LADDER_DAYS))
    }
}

fn check(value: u32, range: (u32, u32), label: &str) -> Result<(), ModuleError> {
    if (range.0..=range.1).contains(&value) {
        Ok(())
    } else {
        Err(ModuleError::Invalid(format!(
            "{label}: целое число от {} до {}",
            range.0, range.1
        )))
    }
}

impl Measures {
    fn read(value: Option<serde_json::Value>) -> Measures {
        value
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }

    pub async fn load(db: &mut impl Db) -> StoreResult<Measures> {
        Ok(Measures::read(db.settings().get(SETTINGS_KEY).await?))
    }

    async fn locked(db: &mut impl Db) -> StoreResult<Measures> {
        Ok(Measures::read(
            sqlx::query_scalar("SELECT value FROM settings WHERE key = $1 FOR UPDATE")
                .bind(SETTINGS_KEY)
                .fetch_optional(db.conn())
                .await?,
        ))
    }

    async fn save(&self, db: &mut impl Db, admin: Option<AdminId>) -> StoreResult<()> {
        db.settings().set_as(SETTINGS_KEY, self, admin).await
    }

    pub fn enabled(&self, step: Step) -> bool {
        match step {
            Step::Warn => self.warn,
            Step::Drop => self.drop,
            Step::Suspend => self.suspend,
        }
    }

    pub fn any(&self) -> bool {
        self.warn || self.drop || self.suspend
    }

    fn off(self) -> Measures {
        Measures {
            warn: false,
            drop: false,
            suspend: false,
            halted: None,
            approval: None,
            ..self
        }
    }

    fn working(&self) -> bool {
        self.any() && self.halted.is_none()
    }

    pub fn score(&self, settings: &Settings) -> i32 {
        self.score.max(settings.threshold)
    }

    pub fn next(&self, past: &Past, now: DateTime<Utc>) -> Option<Step> {
        let pause = Duration::hours(i64::from(self.pause_hours));
        if past.latest().is_some_and(|at| now - at < pause) {
            return None;
        }
        let steps = || Step::ALL.into_iter().filter(|step| self.enabled(*step));
        let within = |step: Step, days: i64| {
            past.of(step)
                .is_some_and(|at| now - at < Duration::days(days))
        };
        steps()
            .find(|step| !within(*step, LADDER_DAYS))
            .or_else(|| steps().next_back())
            .filter(|step| *step != Step::Warn || !within(Step::Warn, WARN_AGAIN_DAYS))
    }

    fn step_for(
        &self,
        settings: &Settings,
        spared: &HashSet<i64>,
        target: &Target,
        now: DateTime<Utc>,
    ) -> Option<Step> {
        if target.score < self.score(settings)
            || (self.spare_paying && target.paying)
            || spared.contains(&target.client_id)
        {
            return None;
        }
        self.next(&target.past, now)
    }

    async fn opened(&self, db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<Opened> {
        let hour = now - Duration::hours(1);
        let approved = self.approval.map_or(hour, |approval| approval.at);
        rows::opened(db, hour.max(approved), approved).await
    }

    fn allows(&self, opened: Opened, now: DateTime<Utc>) -> bool {
        let hourly = i64::from(self.hourly);
        opened.hour < hourly
            || self.approval.is_some_and(|approval| {
                now - approval.at < Duration::hours(APPROVAL_HOURS)
                    && opened.approved < approval.clients.saturating_add(hourly)
            })
    }

    fn approved(self, clients: usize, now: DateTime<Utc>) -> Measures {
        Measures {
            halted: None,
            approval: Some(Approval {
                at: now,
                clients: i64::try_from(clients).unwrap_or(i64::MAX),
            }),
            ..self
        }
    }

    pub fn changed(
        &self,
        settings: &Settings,
        input: &MeasuresInput,
    ) -> Result<Measures, ModuleError> {
        if !(SCORE_RANGE.0..=SCORE_RANGE.1).contains(&input.score) {
            return Err(ModuleError::Invalid(format!(
                "Меры начинаются с балла от {} до {}",
                SCORE_RANGE.0, SCORE_RANGE.1
            )));
        }
        check(input.hours, HOURS_RANGE, "На сколько часов выключать")?;
        check(
            input.pause_hours,
            PAUSE_RANGE,
            "Перерыв между мерами, часов",
        )?;
        check(input.hourly, HOURLY_RANGE, "Новых нарушителей за час")?;
        Ok(Measures {
            score: input.score.max(settings.threshold),
            warn: input.warn,
            drop: input.drop,
            suspend: input.suspend,
            hours: input.hours,
            pause_hours: input.pause_hours,
            spare_paying: input.spare_paying,
            hourly: input.hourly,
            ..*self
        })
    }

    pub fn stricter(&self, before: &Measures) -> bool {
        let added = Step::ALL
            .into_iter()
            .any(|step| self.enabled(step) && !before.enabled(step));
        let wider = self.score < before.score || (before.spare_paying && !self.spare_paying);
        added || (self.any() && wider)
    }

    pub fn describe(&self) -> serde_json::Value {
        let state = |on: bool| {
            if on {
                "включено"
            } else {
                "выключено"
            }
        };
        serde_json::json!({
            "warn": state(self.warn),
            "drop": state(self.drop),
            "suspend": state(self.suspend),
            "score": self.score,
            "hours": self.hours,
            "pause_hours": self.pause_hours,
            "spare_paying": state(self.spare_paying),
            "hourly": self.hourly,
        })
    }
}

fn audit(
    admin: Option<AdminId>,
    action: &str,
    client: Option<i64>,
    details: serde_json::Value,
) -> AuditEntry {
    AuditEntry {
        actor_kind: if admin.is_some() {
            ActorKind::Admin
        } else {
            ActorKind::System
        },
        actor_id: admin.map(|admin| admin.0),
        action: action.to_string(),
        entity_kind: client.map(|_| audit_entity::CLIENT.to_string()),
        entity_id: client,
        details,
        ip: None,
    }
}

async fn spared(db: &mut impl Db) -> Result<HashSet<i64>, ModuleError> {
    Ok(automations::state(db).await?.settings.skip)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub confirm: bool,
    pub now: Vec<Target>,
    pub month: Forecast,
}

pub async fn preview(
    db: &mut impl Db,
    settings: &Settings,
    input: &MeasuresInput,
    now: DateTime<Utc>,
) -> Result<Preview, ModuleError> {
    let before = Measures::load(db).await?;
    let after = before.changed(settings, input)?;
    let spared = spared(db).await?;
    let score = after.score(settings);
    let found = rows::targets(db, score, now - settings.window()).await?;
    let offset = round::offset(db).await?;
    let month = store::measure_forecast(db, now, offset, (score, score))
        .await?
        .pop()
        .unwrap_or(Forecast {
            threshold: score,
            clients: 0,
            paying: 0,
        });
    Ok(Preview {
        confirm: after.stricter(&before),
        now: found
            .into_iter()
            .filter(|target| {
                let step = after.step_for(settings, &spared, target, now);
                let was = before
                    .step_for(settings, &spared, target, now)
                    .filter(|_| before.halted.is_none());
                step.is_some() && step != was
            })
            .collect(),
        month: if after.spare_paying {
            Forecast {
                clients: month.clients.saturating_sub(month.paying),
                paying: 0,
                ..month
            }
        } else {
            month
        },
    })
}

async fn touching(
    db: &mut impl Db,
    measures: &Measures,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<usize, ModuleError> {
    let spared = spared(db).await?;
    Ok(
        rows::targets(db, measures.score(settings), now - settings.window())
            .await?
            .iter()
            .filter(|target| measures.step_for(settings, &spared, target, now).is_some())
            .count(),
    )
}

pub async fn waiting(
    db: &mut impl Db,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<usize, ModuleError> {
    let measures = Measures::load(db).await?;
    touching(db, &measures, settings, now).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Unconfirmed,
    Same,
    Saved,
}

pub async fn change(
    db: &mut impl Db,
    settings: &Settings,
    input: &MeasuresInput,
    admin: AdminId,
    now: DateTime<Utc>,
) -> Result<Change, ModuleError> {
    let before = Measures::locked(db).await?;
    let mut after = before.changed(settings, input)?;
    if after.stricter(&before) {
        if !input.confirmed {
            return Ok(Change::Unconfirmed);
        }
        let clients = touching(db, &after, settings, now).await?;
        after = after.approved(clients, now);
    }
    if !after.any() {
        after = after.off();
    }
    if after == before {
        return Ok(Change::Same);
    }
    after.save(db, Some(admin)).await?;
    for step in Step::ALL {
        if before.enabled(step) && !after.enabled(step) {
            rows::let_go(db, step, now).await?;
        }
    }
    let (from, to) = (before.describe(), after.describe());
    if from != to {
        db.audit()
            .record(&audit(
                Some(admin),
                "antishare.measures",
                None,
                serde_json::json!({ "from": from, "to": to }),
            ))
            .await?;
    }
    Ok(Change::Saved)
}

pub async fn resume(
    db: &mut impl Db,
    settings: &Settings,
    admin: AdminId,
    now: DateTime<Utc>,
) -> Result<bool, ModuleError> {
    let measures = Measures::locked(db).await?;
    if measures.halted.is_none() {
        return Ok(false);
    }
    let clients = touching(db, &measures, settings, now).await?;
    measures
        .approved(clients, now)
        .save(db, Some(admin))
        .await?;
    db.audit()
        .record(&audit(
            Some(admin),
            "antishare.resumed",
            None,
            serde_json::json!({}),
        ))
        .await?;
    Ok(true)
}

async fn halt(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<()> {
    let measures = Measures::locked(db).await?;
    if !measures.working() {
        return Ok(());
    }
    let hourly = measures.hourly;
    Measures {
        halted: Some(Halt {
            at: now,
            told: false,
        }),
        ..measures
    }
    .save(db, None)
    .await?;
    db.audit()
        .record(&audit(
            None,
            "antishare.halted",
            None,
            serde_json::json!({ "hourly": hourly }),
        ))
        .await?;
    Ok(())
}

pub async fn take_halt(db: &mut impl Db) -> StoreResult<Option<u32>> {
    let measures = Measures::locked(db).await?;
    let Some(Halt { at, told: false }) = measures.halted else {
        return Ok(None);
    };
    Measures {
        halted: Some(Halt { at, told: true }),
        ..measures
    }
    .save(db, None)
    .await?;
    Ok(Some(measures.hourly))
}

pub async fn apply(
    ctx: &ModuleContext,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<usize, ModuleError> {
    if ctx.core.paused() {
        return Ok(0);
    }
    let mut conn = ctx.store.conn().await?;
    let measures = Measures::load(&mut conn).await?;
    if !measures.working() {
        return Ok(0);
    }
    let minutes = offset_minutes(&mut conn).await?;
    let guard = automations::state(&mut conn).await?;
    if guard.enabled && guard.settings.quiet_until(now, minutes).is_some() {
        return Ok(0);
    }
    let unfinished = rows::pending(&mut conn).await?;
    let found = rows::targets(
        &mut conn,
        measures.score(settings),
        now - Duration::seconds(1),
    )
    .await?;
    let mut opened = measures.opened(&mut conn, now).await?;
    drop(conn);

    let started = Instant::now();
    let pause = Duration::hours(i64::from(measures.pause_hours));
    let offset = offset_of(minutes);
    let (mut taken, mut done) = (0, 0);
    let full = |taken: usize| {
        taken >= PER_ROUND || started.elapsed().as_secs() >= ROUND_SECONDS || ctx.core.paused()
    };
    for measure in unfinished {
        if now - measure.created_at > Duration::hours(LATE_HOURS) {
            give_up(ctx, &measure, now, "late").await?;
        } else if measures.enabled(measure.step) && !full(taken) {
            taken += 1;
            done += usize::from(perform(ctx, &measure, pause, now, offset).await?);
        }
    }
    for target in found {
        if full(taken) {
            break;
        }
        if measures
            .step_for(settings, &guard.settings.skip, &target, now)
            .is_none()
        {
            continue;
        }
        let opening = target.past.opening(now);
        let mut tx = ctx.store.begin().await?;
        let current = Measures::locked(&mut tx).await?;
        if !current.working() {
            break;
        }
        let Some(step) = current.step_for(settings, &guard.settings.skip, &target, now) else {
            continue;
        };
        if held(&mut tx, &target, step, now).await? {
            continue;
        }
        if opening && !current.allows(opened, now) {
            halt(&mut tx, now).await?;
            tx.commit().await?;
            break;
        }
        let added = rows::add(&mut tx, &target, step, opening, current.hours, now).await?;
        tx.commit().await?;
        let Some(measure) = added else { continue };
        if opening {
            opened.add();
        }
        taken += 1;
        done += usize::from(perform(ctx, &measure, pause, now, offset).await?);
    }
    Ok(done)
}

async fn held(
    db: &mut impl Db,
    target: &Target,
    step: Step,
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    if let Some(at) = target.past.latest() {
        let after = at.max(now - Duration::days(WROTE_DAYS));
        if automation_store::wrote_after(db, target.client_id, after).await? {
            return Ok(true);
        }
    }
    if step != Step::Suspend {
        return Ok(false);
    }
    let id = target.subscription_id;
    let disable = automation_store::MeasureKind::Disable;
    Ok(automation_store::active_measure(db, id, disable)
        .await?
        .is_some()
        || automation_store::other_holds(db, id).await?.is_some())
}

async fn act(ctx: &ModuleContext, measure: &Measure) -> Result<Option<String>, ModuleError> {
    let id = SubscriptionId(measure.subscription_id);
    match measure.step {
        Step::Warn => Ok(None),
        Step::Drop => ctx.core.drop_connections(id, None).await.map(|()| None),
        Step::Suspend => Ok(
            match ctx
                .core
                .suspend_subscription(id, SuspendCause::Sharing)
                .await?
            {
                Suspended::Applied => None,
                Suspended::AlreadyOff if measure.tries > 0 => None,
                Suspended::AlreadyOff => Some("подписка уже выключена".to_string()),
                Suspended::Skipped(reason) => Some(reason),
            },
        ),
    }
}

async fn perform(
    ctx: &ModuleContext,
    measure: &Measure,
    pause: Duration,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Result<bool, ModuleError> {
    {
        let mut conn = ctx.store.conn().await?;
        if !rows::mark_tried(&mut conn, measure.id).await? {
            return Ok(false);
        }
    }
    let result = match act(ctx, measure).await {
        Ok(None) => finish(ctx, measure, pause, now, offset).await,
        Ok(Some(reason)) => {
            let mut conn = ctx.store.conn().await?;
            rows::close(&mut conn, measure.id, now, "skipped", Some(&reason)).await?;
            return Ok(false);
        }
        Err(err) => Err(err),
    };
    match result {
        Ok(done) => Ok(done),
        Err(err) => {
            tracing::warn!(measure = measure.id, error = %err, "анти-шаринг: мера не удалась");
            {
                let mut conn = ctx.store.conn().await?;
                rows::set_note(&mut conn, measure.id, &err.to_string()).await?;
            }
            if measure.tries + 1 >= TRIES_MAX {
                give_up(ctx, measure, now, "failed").await?;
            }
            Ok(false)
        }
    }
}

async fn give_up(
    ctx: &ModuleContext,
    measure: &Measure,
    now: DateTime<Utc>,
    reason: &str,
) -> Result<(), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    if measure.step == Step::Suspend {
        rows::lift_soon(&mut conn, measure.id, now).await?;
    } else {
        rows::close(&mut conn, measure.id, now, reason, None).await?;
    }
    Ok(())
}

async fn finish(
    ctx: &ModuleContext,
    measure: &Measure,
    pause: Duration,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Result<bool, ModuleError> {
    let until = (measure.step == Step::Suspend).then(|| now + Duration::hours(measure.hours));
    let mut tx = ctx.store.begin().await?;
    if !rows::mark_done(&mut tx, measure.id, now, until).await? {
        rows::take_back(&mut tx, measure.id, now).await?;
        tx.commit().await?;
        return Ok(false);
    }
    let quiet = until.unwrap_or(now + pause);
    store::settle(&mut tx, measure.subscription_id, measure.step, quiet, now).await?;
    let template = match measure.step {
        Step::Warn => Some(TEMPLATE_WARNING),
        Step::Drop => None,
        Step::Suspend => Some(TEMPLATE_SUSPENDED),
    };
    if let Some(template) = template {
        ctx.core
            .notify_in(
                &mut tx,
                ClientId(measure.client_id),
                notice(template, until, offset),
            )
            .await?;
        rows::mark_told(&mut tx, measure.id).await?;
    }
    if measure.step == Step::Warn {
        tx.audit()
            .record(&audit(
                None,
                "antishare.auto_warned",
                Some(measure.client_id),
                serde_json::json!({
                    "subscription_id": measure.subscription_id,
                    "score": measure.score,
                }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(true)
}

pub fn notice(template: &str, until: Option<DateTime<Utc>>, offset: FixedOffset) -> Notification {
    let mut params = serde_json::json!({ "also_mail": template != TEMPLATE_RESUMED });
    if let Some(until) = until {
        params["until"] = serde_json::json!(until_text(until, offset));
        params["until_at"] = serde_json::json!(until);
    }
    Notification {
        template: template.to_string(),
        params,
    }
}

pub async fn lift_task(ctx: &ModuleContext) -> Result<usize, ModuleError> {
    let now = ctx.core.now();
    let (list, everything, offset) = {
        let mut tx = ctx.store.begin().await?;
        let enabled: Option<bool> =
            sqlx::query_scalar("SELECT enabled FROM module_states WHERE module = $1")
                .bind(ModuleId::Antishare.as_str())
                .fetch_optional(tx.conn())
                .await
                .map_err(sn_store::StoreError::from)?;
        let everything = !enabled.unwrap_or(false);
        if everything {
            let measures = Measures::locked(&mut tx).await?;
            if measures.any() {
                measures.off().save(&mut tx, None).await?;
            }
        }
        let list = rows::due(&mut tx, now, everything).await?;
        let offset = round::offset(&mut tx).await?;
        tx.commit().await?;
        (list, everything, offset)
    };
    let reason = if everything { "off" } else { "time" };
    let mut lifted = 0;
    for measure in list {
        match lift(ctx, &measure, reason, now, offset).await {
            Ok(done) => lifted += usize::from(done),
            Err(err) => {
                tracing::warn!(measure = measure.id, error = %err, "анти-шаринг: доступ пока не вернулся");
            }
        }
    }
    Ok(lifted)
}

async fn lift(
    ctx: &ModuleContext,
    measure: &Measure,
    reason: &str,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Result<bool, ModuleError> {
    let (reason, back) = if measure.touched() {
        match ctx
            .core
            .resume_subscription(
                SubscriptionId(measure.subscription_id),
                SuspendCause::Sharing,
            )
            .await?
        {
            Lifted::Restored => (reason, true),
            Lifted::Changed(_) => ("changed", false),
            Lifted::Blocked => ("blocked", false),
            Lifted::Ended => ("ended", false),
        }
    } else {
        (reason, false)
    };
    let mut tx = ctx.store.begin().await?;
    let closed = rows::close(&mut tx, measure.id, now, reason, None).await?;
    if closed && back && measure.told && reason != "off" {
        ctx.core
            .notify_in(
                &mut tx,
                ClientId(measure.client_id),
                notice(TEMPLATE_RESUMED, None, offset),
            )
            .await?;
    }
    tx.commit().await?;
    Ok(closed)
}

async fn lift_by(
    ctx: &ModuleContext,
    measure: &Measure,
    admin: AdminId,
) -> Result<bool, ModuleError> {
    let now = ctx.core.now();
    let offset = {
        let mut conn = ctx.store.conn().await?;
        round::offset(&mut conn).await?
    };
    let closed = lift(ctx, measure, "admin", now, offset).await?;
    if closed && measure.holding() {
        let mut conn = ctx.store.conn().await?;
        conn.audit()
            .record(&audit(
                Some(admin),
                "antishare.lifted",
                Some(measure.client_id),
                serde_json::json!({ "subscription_id": measure.subscription_id }),
            ))
            .await?;
    }
    Ok(closed)
}

pub async fn give_back(ctx: &ModuleContext, id: i64, admin: AdminId) -> Result<bool, ModuleError> {
    let found = {
        let mut conn = ctx.store.conn().await?;
        rows::measure(&mut conn, id).await?
    };
    match found.filter(Measure::holding) {
        Some(measure) => lift_by(ctx, &measure, admin).await,
        None => Ok(false),
    }
}

pub async fn forgive(
    ctx: &ModuleContext,
    subscriptions: &[i64],
    admin: AdminId,
) -> Result<(), ModuleError> {
    let open = {
        let mut conn = ctx.store.conn().await?;
        rows::open_of(&mut conn, subscriptions).await?
    };
    for measure in open {
        if let Err(err) = lift_by(ctx, &measure, admin).await {
            tracing::warn!(measure = measure.id, error = %err, "анти-шаринг: доступ вернётся чуть позже");
            let mut conn = ctx.store.conn().await?;
            rows::lift_soon(&mut conn, measure.id, ctx.core.now()).await?;
        }
    }
    Ok(())
}
