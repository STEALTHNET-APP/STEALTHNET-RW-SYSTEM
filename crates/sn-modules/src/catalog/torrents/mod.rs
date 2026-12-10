mod routes;
pub mod store;
#[cfg(test)]
mod tests;

use crate::catalog::limits::{offset_of, store::offset_minutes, until_text};
use crate::context::{Lifted, ModuleContext, Notification, SuspendCause, Suspended};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::format::plural_ru;
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_store::{Db, StoreResult};
use std::collections::{BTreeSet, HashSet};
use store::{Case, Measure, RESTRICT, WARN};

pub const POLL_TASK: &str = "poll";
pub const LIFT_TASK: &str = "lift";
pub const PRUNE_TASK: &str = "prune";
pub const TEMPLATE_WARNING: &str = "torrent_warning";
pub const TEMPLATE_RESTRICTED: &str = "torrent_restricted";
pub const TEMPLATE_LIFTED: &str = "torrent_lifted";
pub const MEASURES_KEY: &str = "torrents.measures";
pub const CURSOR_KEY: &str = "torrents.cursor";
pub const POLL_KEY: &str = "torrents.poll";
pub const PAGE_PATH: &str = "/admin/clients/torrents";
pub const DAYS_DEFAULT: i64 = 14;
pub const DAYS_MAX: i64 = 30;
pub const REPORTS_MAX: u32 = 1_000;
pub const HOURS_MAX: u32 = 720;
pub const SKIP_MAX: usize = 1_000;
pub const TRIES_MAX: i32 = 5;
const POLL_SIZE: u32 = 500;
const POLL_PAGES: u32 = 200;
const ANALYZE_AFTER: u64 = 1_000;

fn invalid(message: impl Into<String>) -> ModuleError {
    ModuleError::Invalid(message.into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub days: i64,
    pub skip: BTreeSet<i64>,
}

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, ModuleError> {
        let days = match config.get("retention_days") {
            None | Some(serde_json::Value::Null) => DAYS_DEFAULT,
            Some(serde_json::Value::String(s)) if s.trim().is_empty() => DAYS_DEFAULT,
            Some(_) => crate::catalog::config_number(config, "retention_days")
                .filter(|days| (1..=DAYS_MAX).contains(days))
                .ok_or_else(|| {
                    invalid(format!("Сколько хранить отчёты: от 1 до {DAYS_MAX} дней"))
                })?,
        };
        let mut skip = BTreeSet::new();
        let text = config.text("skip").unwrap_or_default();
        for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
            let part = part.trim().trim_start_matches(['№', '#']);
            if part.is_empty() {
                continue;
            }
            match part.parse::<i64>() {
                Ok(id) if id > 0 => {
                    skip.insert(id);
                }
                _ => {
                    return Err(invalid(format!(
                        "«Не трогать»: «{part}» — не номер клиента"
                    )));
                }
            }
        }
        if skip.len() > SKIP_MAX {
            return Err(invalid(format!(
                "«Не трогать»: не больше {SKIP_MAX} клиентов"
            )));
        }
        Ok(Settings { days, skip })
    }

    pub fn lenient(config: &ModuleConfig) -> Settings {
        Settings::parse(config).unwrap_or_else(|_| Settings {
            days: crate::catalog::config_number(config, "retention_days")
                .unwrap_or(DAYS_DEFAULT)
                .clamp(1, DAYS_MAX),
            skip: config
                .text("skip")
                .map(|text| {
                    text.split(|c: char| !c.is_ascii_digit())
                        .filter_map(|p| p.parse().ok())
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    pub fn of(ctx: &ModuleContext) -> Settings {
        Settings::lenient(&ctx.core.module_config(ModuleId::Torrents))
    }

    fn skipped(&self) -> Vec<i64> {
        self.skip.iter().copied().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Warn {
    pub on: bool,
    pub reports: u32,
    pub days: u32,
    pub since: Option<DateTime<Utc>>,
}

impl Default for Warn {
    fn default() -> Self {
        Warn {
            on: false,
            reports: 3,
            days: 7,
            since: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Restrict {
    pub on: bool,
    pub reports: u32,
    pub days: u32,
    pub hours: u32,
    pub since: Option<DateTime<Utc>>,
}

impl Default for Restrict {
    fn default() -> Self {
        Restrict {
            on: false,
            reports: 10,
            days: 7,
            hours: 24,
            since: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Measures {
    pub warn: Warn,
    pub restrict: Restrict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct WarnInput {
    pub on: bool,
    pub reports: u32,
    pub days: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct RestrictInput {
    pub on: bool,
    pub reports: u32,
    pub days: u32,
    pub hours: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MeasuresInput {
    pub warn: WarnInput,
    pub restrict: RestrictInput,
}

fn started(on: bool, was: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    on.then(|| was.unwrap_or(now))
}

pub(crate) fn check_threshold(reports: u32, days: u32, keep: i64) -> Result<(), ModuleError> {
    if reports == 0 || reports > REPORTS_MAX {
        return Err(invalid(format!("Число отчётов — от 1 до {REPORTS_MAX}")));
    }
    if days == 0 || i64::from(days) > keep {
        return Err(invalid(format!(
            "Срок — от 1 до {keep} дней: дольше панель отчёты не хранит"
        )));
    }
    Ok(())
}

fn after(reports: u32, days: u32) -> String {
    format!(
        "после {reports} {} за {days} {}",
        plural_ru(u64::from(reports), "отчёта", "отчётов", "отчётов"),
        plural_ru(u64::from(days), "день", "дня", "дней")
    )
}

impl Measures {
    pub async fn load(db: &mut impl Db) -> StoreResult<Measures> {
        Ok(db
            .settings()
            .get(MEASURES_KEY)
            .await?
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default())
    }

    pub fn changed(
        &self,
        input: &MeasuresInput,
        keep: i64,
        now: DateTime<Utc>,
    ) -> Result<Measures, ModuleError> {
        check_threshold(input.warn.reports, input.warn.days, keep)?;
        check_threshold(input.restrict.reports, input.restrict.days, keep)?;
        if input.restrict.hours == 0 || input.restrict.hours > HOURS_MAX {
            return Err(invalid(format!(
                "Выключить можно на срок от 1 до {HOURS_MAX} часов"
            )));
        }
        Ok(Measures {
            warn: Warn {
                on: input.warn.on,
                reports: input.warn.reports,
                days: input.warn.days,
                since: started(input.warn.on, self.warn.since, now),
            },
            restrict: Restrict {
                on: input.restrict.on,
                reports: input.restrict.reports,
                days: input.restrict.days,
                hours: input.restrict.hours,
                since: started(input.restrict.on, self.restrict.since, now),
            },
        })
    }

    pub fn describe(&self) -> serde_json::Value {
        let off = |text: String, on: bool| {
            if on {
                text
            } else {
                format!("выключено, порог: {text}")
            }
        };
        serde_json::json!({
            "warn": off(after(self.warn.reports, self.warn.days), self.warn.on),
            "restrict": off(
                format!("{}, на {} ч", after(self.restrict.reports, self.restrict.days), self.restrict.hours),
                self.restrict.on,
            ),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PollReport {
    pub added: u64,
    pub supported: bool,
}

async fn read_reports(
    ctx: &ModuleContext,
    days: i64,
    now: DateTime<Utc>,
) -> Result<PollReport, ModuleError> {
    let since = now - Duration::days(days);
    let cursor = {
        let mut conn = ctx.store.conn().await?;
        conn.bot_state()
            .get(CURSOR_KEY)
            .await?
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
    };
    let mut report = PollReport {
        added: 0,
        supported: true,
    };
    let mut floor = cursor;
    let mut newest = None;
    for page in 0..POLL_PAGES {
        let Some(found) = ctx
            .core
            .torrent_sightings(page * POLL_SIZE, POLL_SIZE)
            .await?
        else {
            report.supported = false;
            return Ok(report);
        };
        if page == 0
            && let Some(top) = found.iter().map(|s| s.id).max()
        {
            if top < cursor {
                floor = 0;
            }
            newest = Some(top);
        }
        let got = found.len();
        let fresh: Vec<_> = found.into_iter().filter(|s| s.id > floor).collect();
        let more =
            got == POLL_SIZE as usize && fresh.len() == got && fresh.iter().all(|s| s.at >= since);
        if !fresh.is_empty() {
            let mut conn = ctx.store.conn().await?;
            report.added += store::insert(&mut conn, &fresh, since).await?;
        }
        if !more {
            break;
        }
    }
    if let Some(newest) = newest.filter(|id| *id != cursor) {
        let mut conn = ctx.store.conn().await?;
        conn.bot_state()
            .set(CURSOR_KEY, &serde_json::json!(newest))
            .await?;
    }
    if report.added >= ANALYZE_AFTER {
        let mut conn = ctx.store.conn().await?;
        store::refresh_statistics(&mut conn).await?;
    }
    Ok(report)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastPoll {
    pub at: DateTime<Utc>,
    pub ok: bool,
    pub supported: bool,
}

pub async fn poll(ctx: &ModuleContext, now: DateTime<Utc>) -> Result<PollReport, ModuleError> {
    let settings = Settings::of(ctx);
    let read = read_reports(ctx, settings.days, now).await;
    let last = LastPoll {
        at: now,
        ok: read.is_ok(),
        supported: read.as_ref().is_ok_and(|r| r.supported),
    };
    {
        let mut conn = ctx.store.conn().await?;
        conn.bot_state()
            .set(POLL_KEY, &serde_json::json!(last))
            .await?;
    }
    let report = read.unwrap_or_else(|err| {
        tracing::warn!(error = %err, "торренты: отчёты из Remnawave прочитать не удалось");
        PollReport::default()
    });
    apply(ctx, &settings, now).await?;
    Ok(report)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ApplyReport {
    pub restricted: usize,
    pub warned: usize,
}

pub async fn apply(
    ctx: &ModuleContext,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<ApplyReport, ModuleError> {
    let mut report = ApplyReport::default();
    if ctx.core.paused() {
        return Ok(report);
    }
    let (measures, offset) = {
        let mut conn = ctx.store.conn().await?;
        (
            Measures::load(&mut conn).await?,
            offset_of(offset_minutes(&mut conn).await?),
        )
    };
    let mut held: HashSet<i64> = HashSet::new();
    if measures.restrict.on {
        let unfinished = {
            let mut conn = ctx.store.conn().await?;
            store::unfinished(&mut conn).await?
        };
        for measure in unfinished {
            held.insert(measure.subscription_id);
            if restrict(ctx, &measure, now, offset).await? {
                report.restricted += 1;
            }
        }
        let rule = measures.restrict;
        for case in cases(
            ctx,
            RESTRICT,
            rule.reports,
            rule.days,
            rule.since,
            settings,
            now,
        )
        .await?
        {
            held.insert(case.subscription_id);
            let added = {
                let mut conn = ctx.store.conn().await?;
                store::add_measure(&mut conn, RESTRICT, &case, Some(rule.hours), now).await?
            };
            if let Some(measure) = added
                && restrict(ctx, &measure, now, offset).await?
            {
                report.restricted += 1;
            }
        }
    }
    if measures.warn.on {
        let rule = measures.warn;
        for case in cases(
            ctx,
            WARN,
            rule.reports,
            rule.days,
            rule.since,
            settings,
            now,
        )
        .await?
        {
            if held.contains(&case.subscription_id) {
                continue;
            }
            let added = {
                let mut conn = ctx.store.conn().await?;
                store::add_measure(&mut conn, WARN, &case, None, now).await?
            };
            if let Some(measure) = added
                && tell(ctx, measure.client_id, TEMPLATE_WARNING, None, offset).await
            {
                let mut conn = ctx.store.conn().await?;
                store::mark_told(&mut conn, measure.id, now).await?;
                report.warned += 1;
            }
        }
    }
    Ok(report)
}

async fn cases(
    ctx: &ModuleContext,
    kind: &str,
    reports: u32,
    days: u32,
    since: Option<DateTime<Utc>>,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<Vec<Case>, ModuleError> {
    let window = now - Duration::days(i64::from(days));
    let from = since.map_or(now, |since| since.max(window));
    let quiet_after = (kind == WARN).then_some(window);
    let mut conn = ctx.store.conn().await?;
    Ok(store::cases(
        &mut conn,
        kind,
        reports,
        from,
        quiet_after,
        &settings.skipped(),
    )
    .await?)
}

async fn restrict(
    ctx: &ModuleContext,
    measure: &Measure,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Result<bool, ModuleError> {
    let subscription = SubscriptionId(measure.subscription_id);
    let outcome = ctx
        .core
        .suspend_subscription(subscription, SuspendCause::Torrents)
        .await;
    let off = match outcome {
        Ok(Suspended::Applied) => true,
        Ok(Suspended::AlreadyOff) => measure.tries > 0,
        Ok(Suspended::Skipped(reason)) => {
            let mut conn = ctx.store.conn().await?;
            store::close(&mut conn, measure.id, now, "skipped", Some(&reason)).await?;
            return Ok(false);
        }
        Err(err) => {
            tracing::warn!(subscription = %subscription, error = %err, "торренты: выключить подписку не удалось");
            let mut conn = ctx.store.conn().await?;
            store::mark_tried(&mut conn, measure.id, &err.to_string()).await?;
            if measure.tries + 1 >= TRIES_MAX {
                store::mark_done(&mut conn, measure.id, now, now).await?;
            }
            return Ok(false);
        }
    };
    if !off {
        let mut conn = ctx.store.conn().await?;
        store::close(
            &mut conn,
            measure.id,
            now,
            "skipped",
            Some("подписка уже выключена"),
        )
        .await?;
        return Ok(false);
    }
    let until = now + Duration::hours(i64::from(measure.hours.unwrap_or(1).max(1)));
    {
        let mut conn = ctx.store.conn().await?;
        store::mark_done(&mut conn, measure.id, now, until).await?;
    }
    if tell(
        ctx,
        measure.client_id,
        TEMPLATE_RESTRICTED,
        Some(until),
        offset,
    )
    .await
    {
        let mut conn = ctx.store.conn().await?;
        store::mark_told(&mut conn, measure.id, now).await?;
    }
    Ok(true)
}

pub fn notice(template: &str, until: Option<DateTime<Utc>>, offset: FixedOffset) -> Notification {
    let mut params = serde_json::json!({ "also_mail": template != TEMPLATE_LIFTED });
    if let Some(until) = until {
        params["until"] = serde_json::json!(until_text(until, offset));
        params["until_at"] = serde_json::json!(until);
    }
    Notification {
        template: template.to_string(),
        params,
    }
}

async fn tell(
    ctx: &ModuleContext,
    client: i64,
    template: &str,
    until: Option<DateTime<Utc>>,
    offset: FixedOffset,
) -> bool {
    match ctx
        .core
        .notify(ClientId(client), notice(template, until, offset))
        .await
    {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(client, error = %err, "торренты: сообщение клиенту не поставлено");
            false
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LiftReport {
    pub lifted: usize,
    pub failed: usize,
}

pub async fn lift_due(
    ctx: &ModuleContext,
    now: DateTime<Utc>,
    everything: bool,
) -> Result<LiftReport, ModuleError> {
    let (due, offset) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::due(&mut conn, now, everything).await?,
            offset_of(offset_minutes(&mut conn).await?),
        )
    };
    let mut report = LiftReport::default();
    let reason = if everything { "off" } else { "time" };
    for measure in due {
        match lift_one(ctx, &measure, now, reason, offset).await {
            Ok(true) => report.lifted += 1,
            Ok(false) => {}
            Err(err) => {
                report.failed += 1;
                tracing::warn!(measure = measure.id, error = %err, "торренты: подписка пока не включена");
            }
        }
    }
    Ok(report)
}

async fn lift_one(
    ctx: &ModuleContext,
    measure: &Measure,
    now: DateTime<Utc>,
    reason: &str,
    offset: FixedOffset,
) -> Result<bool, ModuleError> {
    let outcome = if measure.done_at.is_some() || measure.tries > 0 {
        ctx.core
            .resume_subscription(
                SubscriptionId(measure.subscription_id),
                SuspendCause::Torrents,
            )
            .await?
    } else {
        Lifted::Changed(String::new())
    };
    let (reason, back) = match outcome {
        Lifted::Restored => (reason, true),
        Lifted::Changed(_) => ("changed", false),
        Lifted::Blocked => ("blocked", false),
        Lifted::Ended => ("ended", false),
    };
    let closed = {
        let mut conn = ctx.store.conn().await?;
        store::close(&mut conn, measure.id, now, reason, None).await?
    };
    if closed && back && measure.told && reason != "off" {
        tell(ctx, measure.client_id, TEMPLATE_LIFTED, None, offset).await;
    }
    Ok(closed)
}

pub async fn lift_by_admin(ctx: &ModuleContext, id: i64) -> Result<Measure, ModuleError> {
    let (measure, offset) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::measure(&mut conn, id).await?,
            offset_of(offset_minutes(&mut conn).await?),
        )
    };
    let measure = measure
        .filter(|m| m.kind == RESTRICT && m.done_at.is_some() && m.lifted_at.is_none())
        .ok_or(ModuleError::NotFound("мера"))?;
    lift_one(ctx, &measure, ctx.core.now(), "admin", offset).await?;
    Ok(measure)
}

async fn module_enabled(ctx: &ModuleContext) -> Result<bool, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let enabled: Option<bool> =
        sqlx::query_scalar("SELECT enabled FROM module_states WHERE module = $1")
            .bind(ModuleId::Torrents.as_str())
            .fetch_optional(conn.conn())
            .await
            .map_err(sn_store::StoreError::from)?;
    Ok(enabled.unwrap_or(false))
}

pub async fn prune(ctx: &ModuleContext, now: DateTime<Utc>) -> Result<u64, ModuleError> {
    let settings = Settings::of(ctx);
    let mut conn = ctx.store.conn().await?;
    let removed = store::prune(&mut conn, now - Duration::days(settings.days)).await?;
    store::prune_measures(&mut conn, now - Duration::days(store::MEASURES_KEEP_DAYS)).await?;
    Ok(removed)
}

pub struct TorrentsModule;

#[async_trait]
impl Module for TorrentsModule {
    fn id(&self) -> ModuleId {
        ModuleId::Torrents
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::number(
                "retention_days",
                "Сколько дней хранить отчёты",
                "От 1 до 30, обычно 14. В отчётах есть IP-адреса клиентов, старые панель удаляет сама. Упомяните их сбор в политике конфиденциальности",
            )
            .with_default("14"),
            SettingField::text(
                "skip",
                "Не трогать",
                "Номера клиентов через запятую или с новой строки. В списке они видны, но сообщений не получают и подписка не выключается",
            )
            .optional()
            .large(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        Settings::parse(config).map(|_| ())
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![ScheduledTask {
            name: POLL_TASK,
            every: std::time::Duration::from_secs(300),
        }]
    }

    fn cleanup_tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: LIFT_TASK,
                every: std::time::Duration::from_secs(120),
            },
            ScheduledTask {
                name: PRUNE_TASK,
                every: std::time::Duration::from_secs(3_600),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        let now = ctx.core.now();
        match task {
            POLL_TASK => {
                let report = poll(ctx, now).await?;
                if report.added > 0 {
                    tracing::info!(added = report.added, "торренты: новые отчёты");
                }
                Ok(())
            }
            LIFT_TASK => {
                let everything = !module_enabled(ctx).await?;
                let report = lift_due(ctx, now, everything).await?;
                if report.lifted > 0 {
                    tracing::info!(?report, "торренты: подписки снова включены");
                }
                Ok(())
            }
            PRUNE_TASK => prune(ctx, now).await.map(|_| ()),
            other => Err(invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
