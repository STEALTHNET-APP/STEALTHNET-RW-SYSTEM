mod engine;
pub mod model;
mod routes;
pub mod store;
#[cfg(test)]
mod tests;

use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Duration, FixedOffset, TimeZone, Timelike, Utc};
use sn_domain::events::DomainEvent;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_store::Db;
use std::collections::HashSet;

pub use engine::{
    DryRun, LiftOutcome, Released, RunOutcome, ScanReport, TickReport, dry_run, lift, on_event,
    release, run_now, scan, tick,
};
pub use store::{Notice, take_notices};

pub const SCAN_TASK: &str = "scan";
pub const TICK_TASK: &str = "tick";
pub const RULE_ENTITY: &str = "automation_rule";
pub const KEEP_DAYS: i64 = 90;
pub const CATCH_UP_HOURS: i64 = 24;
pub const STALE_HOURS: i64 = 24;
pub const SKIP_MAX: usize = 1000;
pub const PAGE_PATH: &str = "/admin/m/automations";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub quiet: Option<(u32, u32)>,
    pub skip: HashSet<i64>,
}

fn hour(config: &ModuleConfig, key: &str, title: &str) -> Result<Option<u32>, ModuleError> {
    match config.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(_) => match crate::catalog::config_number(config, key) {
            Some(h) if (0..=23).contains(&h) => Ok(u32::try_from(h).ok()),
            _ => Err(ModuleError::Invalid(format!(
                "{title}: укажите час от 0 до 23"
            ))),
        },
    }
}

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, ModuleError> {
        let from = hour(config, "quiet_from", "начало тихих часов")?;
        let to = hour(config, "quiet_to", "конец тихих часов")?;
        let quiet = match (from, to) {
            (None, None) => None,
            (Some(from), Some(to)) if from == to => {
                return Err(ModuleError::Invalid(
                    "начало и конец тихих часов совпадают".into(),
                ));
            }
            (Some(from), Some(to)) => Some((from, to)),
            _ => {
                return Err(ModuleError::Invalid(
                    "укажите и начало, и конец тихих часов или оставьте оба поля пустыми".into(),
                ));
            }
        };
        let mut skip = HashSet::new();
        if let Some(text) = config.text("skip") {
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
                        return Err(ModuleError::Invalid(format!(
                            "«Не трогать»: «{part}» — не номер клиента"
                        )));
                    }
                }
            }
        }
        if skip.len() > SKIP_MAX {
            return Err(ModuleError::Invalid(format!(
                "«Не трогать»: не больше {SKIP_MAX} клиентов"
            )));
        }
        Ok(Settings { quiet, skip })
    }

    pub fn lenient(config: &ModuleConfig) -> Settings {
        Settings::parse(config).unwrap_or_else(|_| Settings {
            quiet: None,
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

    pub fn quiet_until(&self, now: DateTime<Utc>, offset_minutes: i32) -> Option<DateTime<Utc>> {
        let (from, to) = self.quiet?;
        let offset = FixedOffset::east_opt(offset_minutes.saturating_mul(60))?;
        let local = now.with_timezone(&offset);
        let hour = local.hour();
        let inside = if from < to {
            hour >= from && hour < to
        } else {
            hour >= from || hour < to
        };
        if !inside {
            return None;
        }
        let date = local.date_naive();
        let day = if hour < to { date } else { date.succ_opt()? };
        let end = offset
            .from_local_datetime(&day.and_hms_opt(to, 0, 0)?)
            .single()?;
        Some(end.with_timezone(&Utc).max(now + Duration::minutes(1)))
    }
}

pub struct State {
    pub enabled: bool,
    pub settings: Settings,
}

pub async fn state(db: &mut impl Db) -> Result<State, ModuleError> {
    let row: Option<(bool, serde_json::Value)> =
        sqlx::query_as("SELECT enabled, config FROM module_states WHERE module = $1")
            .bind(ModuleId::Automations.as_str())
            .fetch_optional(db.conn())
            .await
            .map_err(sn_store::StoreError::from)?;
    Ok(match row {
        Some((enabled, config)) => State {
            enabled,
            settings: Settings::lenient(&ModuleConfig::from_value(&config)),
        },
        None => State {
            enabled: false,
            settings: Settings::default(),
        },
    })
}

pub struct AutomationsModule;

#[async_trait]
impl Module for AutomationsModule {
    fn id(&self) -> ModuleId {
        ModuleId::Automations
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::number(
                "quiet_from",
                "Тихие часы: с",
                "Час от 0 до 23 по часовому поясу панели. В тихие часы правила не выключают подписки, не переводят в сквад и не шлют уведомлений: шаги ждут конца тихих часов. Снятие мер идёт и в тихие часы",
            )
            .optional(),
            SettingField::number(
                "quiet_to",
                "Тихие часы: до",
                "Час от 0 до 23. Оба поля пустые — без тихих часов",
            )
            .optional(),
            SettingField::text(
                "skip",
                "Не трогать",
                "Номера клиентов через запятую или с новой строки. Правила их пропускают",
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

    fn setup_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::setup(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: SCAN_TASK,
                every: std::time::Duration::from_secs(600),
            },
            ScheduledTask {
                name: TICK_TASK,
                every: std::time::Duration::from_secs(60),
            },
        ]
    }

    async fn on_event(&self, ctx: &ModuleContext, event: &DomainEvent) -> Result<(), ModuleError> {
        engine::on_event(ctx, event).await
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            SCAN_TASK => {
                let report = engine::scan(ctx).await?;
                if report.fired > 0 || report.paused > 0 {
                    tracing::info!(?report, "автоматизации: прогон по расписанию");
                }
                Ok(())
            }
            TICK_TASK => {
                let report = engine::tick(ctx).await?;
                if report.done + report.skipped + report.failed > 0 {
                    tracing::info!(?report, "автоматизации: выполнены шаги");
                }
                Ok(())
            }
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
