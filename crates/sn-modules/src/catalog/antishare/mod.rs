pub mod devices;
pub mod evidence;
#[cfg(test)]
mod evidence_tests;
pub mod geo;
#[cfg(test)]
mod geo_tests;
pub mod judge;
#[cfg(test)]
mod judge_tests;
pub mod measure_store;
pub mod measures;
pub mod round;
mod routes;
pub mod store;
#[cfg(test)]
mod tests;

pub use measures::{Step, take_halt};
pub use store::{Notice, take_notices};

use crate::catalog::config_number;
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::ip_networks;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_store::{KEEP_DAYS_DEFAULT, KEEP_DAYS_MAX};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

pub const ROUND_TASK: &str = "round";
pub const DEVICES_TASK: &str = "devices";
pub const NETWORKS_TASK: &str = "networks";
pub const PRUNE_TASK: &str = "prune";
pub const LIFT_TASK: &str = "lift";
pub const PAGE_PATH: &str = "/admin/clients/antishare";

pub const THRESHOLD_DEFAULT: i64 = 50;
pub const THRESHOLD_RANGE: (i64, i64) = (20, 80);
pub const INTERVAL_DEFAULT: i64 = 5;
pub const INTERVAL_RANGE: (i64, i64) = (3, 60);
pub const KEEP_RANGE: (i64, i64) = (1, KEEP_DAYS_MAX);
const OWN_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subnet {
    address: IpAddr,
    prefix: u8,
}

impl Subnet {
    pub fn parse(raw: &str) -> Option<Subnet> {
        let (address, prefix) = match raw.trim().split_once('/') {
            Some((address, prefix)) => (address.parse().ok()?, Some(prefix.parse().ok()?)),
            None => (raw.trim().parse().ok()?, None),
        };
        let address = ip_networks::plain(address);
        let longest = if address.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(longest);
        let shortest = if address.is_ipv4() { 8 } else { 16 };
        (shortest..=longest)
            .contains(&prefix)
            .then_some(Subnet { address, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.address, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                (u32::from(net) ^ u32::from(ip)).leading_zeros() >= u32::from(self.prefix)
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                (u128::from(net) ^ u128::from(ip)).leading_zeros() >= u32::from(self.prefix)
            }
            _ => false,
        }
    }
}

fn own_words(config: &ModuleConfig) -> impl Iterator<Item = &str> {
    config
        .text("own_networks")
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|word| !word.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub threshold: i32,
    pub interval: chrono::Duration,
    pub keep: chrono::Duration,
    pub own: Vec<Subnet>,
}

impl Settings {
    pub fn from_config(config: &ModuleConfig) -> Self {
        let number = |key: &str, range: (i64, i64), default: i64| {
            config_number(config, key)
                .filter(|n| (range.0..=range.1).contains(n))
                .unwrap_or(default)
        };
        Settings {
            threshold: i32::try_from(number("threshold", THRESHOLD_RANGE, THRESHOLD_DEFAULT))
                .unwrap_or(THRESHOLD_DEFAULT as i32),
            interval: chrono::Duration::minutes(number(
                "interval",
                INTERVAL_RANGE,
                INTERVAL_DEFAULT,
            )),
            keep: chrono::Duration::days(number("keep_days", KEEP_RANGE, KEEP_DAYS_DEFAULT)),
            own: own_words(config).filter_map(Subnet::parse).collect(),
        }
    }

    pub fn window(&self) -> chrono::Duration {
        self.interval * 2 + chrono::Duration::minutes(2)
    }
}

fn range_problem(
    config: &ModuleConfig,
    key: &str,
    label: &str,
    range: (i64, i64),
) -> Option<String> {
    match config.get(key) {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => None,
        Some(_) => {
            let ok = config_number(config, key).is_some_and(|n| (range.0..=range.1).contains(&n));
            (!ok).then(|| format!("«{label}»: целое число от {} до {}", range.0, range.1))
        }
    }
}

fn own_problem(config: &ModuleConfig) -> Option<String> {
    let words: Vec<&str> = own_words(config).collect();
    if words.len() > OWN_MAX {
        return Some(format!("«Свои адреса»: не больше {OWN_MAX} записей"));
    }
    words
        .into_iter()
        .find(|word| Subnet::parse(word).is_none())
        .map(|_| {
            "«Свои адреса»: нужны IP-адреса или подсети вида 192.0.2.0/24, через пробел или с новой строки"
                .to_string()
        })
}

#[derive(Default)]
pub struct AntishareModule {
    memory: round::Memory,
    geo: Arc<geo::Shelf>,
}

#[async_trait]
impl Module for AntishareModule {
    fn id(&self) -> ModuleId {
        ModuleId::Antishare
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::number(
                "threshold",
                "Порог, баллов",
                "Подозрения слабее этого в списке не показываются. От 20 до 80.",
            )
            .with_default("50"),
            SettingField::number(
                "interval",
                "Интервал проверки, минут",
                "Как часто спрашивать у Remnawave, кто сейчас подключён. От 3 до 60.",
            )
            .with_default("5"),
            SettingField::number(
                "keep_days",
                "Хранить адреса, дней",
                "IP-адреса клиентов старше этого срока панель удаляет сама. От 1 до 30. Сбор адресов стоит упомянуть в политике конфиденциальности.",
            )
            .with_default("14"),
            SettingField::text(
                "own_networks",
                "Свои адреса",
                "Адреса мостов и прокси, через которые клиенты идут к нодам: уликой они не считаются. Ноды и хосты из Remnawave панель находит сама. IP или подсеть, по одному в строке.",
            )
            .optional()
            .large(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        let problems: Vec<String> = [
            range_problem(config, "threshold", "Порог, баллов", THRESHOLD_RANGE),
            range_problem(
                config,
                "interval",
                "Интервал проверки, минут",
                INTERVAL_RANGE,
            ),
            range_problem(config, "keep_days", "Хранить адреса, дней", KEEP_RANGE),
            own_problem(config),
        ]
        .into_iter()
        .flatten()
        .collect();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ModuleError::Invalid(problems.join("; ")))
        }
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx, self.geo.clone()))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: ROUND_TASK,
                every: Duration::from_secs(60),
            },
            ScheduledTask {
                name: DEVICES_TASK,
                every: Duration::from_secs(30 * 60),
            },
            ScheduledTask {
                name: NETWORKS_TASK,
                every: Duration::from_secs(30 * 60),
            },
        ]
    }

    fn cleanup_tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: PRUNE_TASK,
                every: Duration::from_secs(60 * 60),
            },
            ScheduledTask {
                name: LIFT_TASK,
                every: Duration::from_secs(120),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            ROUND_TASK => round::round(ctx, &self.memory).await.map(|_| ()),
            DEVICES_TASK => devices::check(ctx, &self.memory).await.map(|_| ()),
            NETWORKS_TASK if !ctx.core.module_enabled(ModuleId::Antishare) => Ok(()),
            NETWORKS_TASK => ctx.core.refresh_ip_book().await.map(|_| ()),
            PRUNE_TASK => round::prune(ctx).await,
            LIFT_TASK => measures::lift_task(ctx).await.map(|_| ()),
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
