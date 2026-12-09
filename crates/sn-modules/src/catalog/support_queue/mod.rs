mod presence;
mod routes;
pub mod schedule;
pub mod store;
#[cfg(test)]
mod tests;

pub use presence::Presence;
pub use schedule::{Days, WorkHours};

use crate::catalog::config_number;
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, FixedOffset, Utc};
use serde::Serialize;
use sn_domain::module::ModuleId;
use sn_domain::settings::{FieldCase, SettingField};
use std::sync::Arc;

pub const SLA_DEFAULT: i64 = 60;
pub const SLA_MIN: i64 = 5;
pub const SLA_MAX: i64 = 10_080;
pub const WINDOW_MIN: u32 = 60;
pub const FRESH_MINUTES: i64 = 60;

const HOURS: [&str; 2] = ["always", "work"];
const HOURS_LABELS: [&str; 2] = ["Круглосуточно", "Только в рабочие часы"];
const DAYS: [&str; 3] = ["weekdays", "mon_sat", "all"];
const DAYS_LABELS: [&str; 3] = ["Пн–Пт", "Пн–Сб", "Каждый день"];
const OFF_HINT: &str = "Не нужно: срок идёт круглосуточно";

const FROM_CASES: [FieldCase; 1] = [FieldCase::new("always").hint(OFF_HINT)];
const TO_CASES: [FieldCase; 1] = [FieldCase::new("always").hint(OFF_HINT)];
const DAYS_CASES: [FieldCase; 1] = [FieldCase::new("always").hint(OFF_HINT)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub sla_minutes: i64,
    pub work: Option<WorkHours>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            sla_minutes: SLA_DEFAULT,
            work: None,
        }
    }
}

fn clock(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    let (hours, minutes) = match raw.split_once(':') {
        Some((h, m)) => (h.trim(), m.trim()),
        None => (raw, "0"),
    };
    if hours.is_empty()
        || hours.len() > 2
        || minutes.is_empty()
        || minutes.len() > 2
        || !hours
            .chars()
            .chain(minutes.chars())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let hours: u32 = hours.parse().ok()?;
    let minutes: u32 = minutes.parse().ok()?;
    match (hours, minutes) {
        (24, 0) => Some(24 * 60),
        (0..=23, 0..=59) => Some(hours * 60 + minutes),
        _ => None,
    }
}

fn text_or<'a>(config: &'a ModuleConfig, key: &str, default: &'a str) -> &'a str {
    config.text(key).unwrap_or(default)
}

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, String> {
        let sla_minutes = match config.get("sla_minutes") {
            None | Some(serde_json::Value::Null) => SLA_DEFAULT,
            Some(serde_json::Value::String(s)) if s.trim().is_empty() => SLA_DEFAULT,
            Some(_) => config_number(config, "sla_minutes")
                .ok_or_else(|| "Срок ответа: нужно целое число минут".to_string())?,
        };
        if !(SLA_MIN..=SLA_MAX).contains(&sla_minutes) {
            return Err(format!("Срок ответа: от {SLA_MIN} до {SLA_MAX} минут"));
        }
        let work = match text_or(config, "hours", "always") {
            "always" => None,
            "work" => Some(Self::work(config)?),
            other => return Err(format!("Как считать срок: неизвестный вариант {other}")),
        };
        Ok(Settings { sla_minutes, work })
    }

    fn work(config: &ModuleConfig) -> Result<WorkHours, String> {
        let from = clock(text_or(config, "work_from", "10:00"))
            .filter(|m| *m < 24 * 60)
            .ok_or_else(|| "Начало рабочего дня: время вида 10:00".to_string())?;
        let to = clock(text_or(config, "work_to", "19:00"))
            .ok_or_else(|| "Конец рабочего дня: время вида 19:00 или 24:00".to_string())?;
        let days = match text_or(config, "work_days", "weekdays") {
            "weekdays" => Days::Weekdays,
            "mon_sat" => Days::MonSat,
            "all" => Days::All,
            other => return Err(format!("Рабочие дни: неизвестный вариант {other}")),
        };
        let work = WorkHours { from, to, days };
        if work.length() < WINDOW_MIN {
            return Err(format!(
                "Рабочий день короче {WINDOW_MIN} минут: проверьте начало и конец"
            ));
        }
        Ok(work)
    }

    pub fn of(config: &ModuleConfig) -> Settings {
        Settings::parse(config).unwrap_or_default()
    }

    pub fn due(&self, since: DateTime<Utc>, offset: FixedOffset) -> DateTime<Utc> {
        schedule::due(since, self.sla_minutes, self.work.as_ref(), offset)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueRules {
    pub sla_minutes: i64,
    pub work: bool,
}

impl From<&Settings> for QueueRules {
    fn from(settings: &Settings) -> Self {
        QueueRules {
            sla_minutes: settings.sla_minutes,
            work: settings.work.is_some(),
        }
    }
}

#[derive(Default)]
pub struct SupportQueueModule {
    presence: Arc<Presence>,
}

#[async_trait]
impl Module for SupportQueueModule {
    fn id(&self) -> ModuleId {
        ModuleId::SupportQueue
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::number(
                "sla_minutes",
                "Срок ответа, минут",
                "От 5 до 10080. Столько клиент ждёт ответа, прежде чем обращение считается просроченным",
            )
            .with_default("60"),
            SettingField::select(
                "hours",
                "Как считать срок",
                "В рабочие часы срок идёт только в рабочее время по поясу панели из «Настройки → Общие», ночью и в выходные он стоит",
                &HOURS,
            )
            .labels(&HOURS_LABELS)
            .with_default("always"),
            SettingField::text(
                "work_from",
                "Начало рабочего дня",
                "Время вида 10:00",
            )
            .with_default("10:00")
            .depends("hours", &FROM_CASES, false),
            SettingField::text(
                "work_to",
                "Конец рабочего дня",
                "Время вида 19:00, 24:00 — до полуночи. Если конец раньше начала, рабочий день идёт через полночь",
            )
            .with_default("19:00")
            .depends("hours", &TO_CASES, false),
            SettingField::select(
                "work_days",
                "Рабочие дни",
                "Дни, в которые начинается рабочий день",
                &DAYS,
            )
            .labels(&DAYS_LABELS)
            .with_default("weekdays")
            .depends("hours", &DAYS_CASES, false),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        Settings::parse(config)
            .map(|_| ())
            .map_err(ModuleError::Invalid)
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx, self.presence.clone()))
    }
}
