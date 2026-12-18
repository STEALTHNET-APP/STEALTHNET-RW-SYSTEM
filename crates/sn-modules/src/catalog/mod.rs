pub mod ai;
pub mod alert_channels;
pub mod analytics;
pub mod antibot;
pub mod antishare;
pub mod app_api;
pub mod automations;
pub mod blocks;
pub mod broadcast;
pub mod carryover;
pub mod clerk;
pub mod contests;
pub mod domains;
pub mod gifts;
pub mod leaving;
pub mod limits;
pub mod mail;
pub mod oauth;
pub mod options;
pub mod prize;
pub mod promo;
pub mod promolinks;
pub mod reach;
pub mod referral;
pub mod roulette;
pub mod server_finance;
pub mod servers;
pub mod start_param;
pub mod stats_bot;
pub mod support_queue;
pub mod ticket_files;
pub mod torrents;
pub mod utm;
pub mod web;
pub mod webhooks;

#[cfg(test)]
mod testing;

use crate::module::{Module, ModuleConfig};
use chrono::{DateTime, Utc};
use sn_domain::module::ModuleId;
use sn_domain::money::Currency;
use sn_domain::settings::keys;
use sn_store::{Db, StoreResult};
use std::sync::Arc;

pub fn all() -> Vec<Arc<dyn Module>> {
    vec![
        Arc::new(promo::PromoModule),
        Arc::new(options::OptionsModule),
        Arc::new(referral::ReferralModule),
        Arc::new(utm::UtmModule),
        Arc::new(mail::MailModule),
        Arc::new(broadcast::BroadcastModule),
        Arc::new(gifts::GiftsModule),
        Arc::new(promolinks::PromolinksModule),
        Arc::new(antibot::AntibotModule),
        Arc::new(limits::LimitsModule),
        Arc::new(contests::ContestsModule),
        Arc::new(roulette::RouletteModule),
        Arc::new(analytics::AnalyticsModule),
        Arc::new(oauth::OauthModule),
        Arc::new(ai::AiModule),
        Arc::new(ticket_files::TicketFilesModule),
        Arc::new(reach::ReachModule),
        Arc::new(webhooks::WebhooksModule),
        Arc::new(domains::DomainsModule),
        Arc::new(support_queue::SupportQueueModule::default()),
        Arc::new(automations::AutomationsModule),
        Arc::new(alert_channels::AlertChannelsModule),
        Arc::new(server_finance::ServerFinanceModule),
        Arc::new(app_api::AppApiModule),
        Arc::new(servers::ServersModule::default()),
        Arc::new(torrents::TorrentsModule),
        Arc::new(antishare::AntishareModule::default()),
        Arc::new(blocks::BlocksModule),
        Arc::new(leaving::LeavingModule),
        Arc::new(stats_bot::StatsBotModule),
        Arc::new(clerk::ClerkModule),
        Arc::new(carryover::CarryoverModule),
    ]
}

pub async fn module_config(db: &mut impl Db, id: ModuleId) -> StoreResult<ModuleConfig> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT config FROM module_states WHERE module = $1")
            .bind(id.as_str())
            .fetch_optional(db.conn())
            .await?;
    Ok(value
        .map(|v| ModuleConfig::from_value(&v))
        .unwrap_or_default())
}

pub async fn enabled_in_base(db: &mut impl Db, id: ModuleId) -> StoreResult<bool> {
    let enabled: Option<bool> =
        sqlx::query_scalar("SELECT enabled FROM module_states WHERE module = $1")
            .bind(id.as_str())
            .fetch_optional(db.conn())
            .await?;
    Ok(enabled.unwrap_or(false))
}

pub async fn installation_currency(db: &mut impl Db) -> StoreResult<Currency> {
    Ok(db
        .settings()
        .get(keys::CURRENCY)
        .await?
        .and_then(|v| serde_json::from_value::<Currency>(v).ok())
        .unwrap_or_default())
}

pub async fn db_now(db: &mut impl Db) -> StoreResult<DateTime<Utc>> {
    Ok(sqlx::query_scalar("SELECT now()")
        .fetch_one(db.conn())
        .await?)
}

pub fn config_number(config: &ModuleConfig, key: &str) -> Option<i64> {
    match config.get(key)? {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn config_flag(config: &ModuleConfig, key: &str) -> Option<bool> {
    match config.get(key)? {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::String(s) => match s.trim() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::ModuleRegistry;

    #[test]
    fn каталог_подменяет_заглушки_реализованными_модулями() {
        let modules = all();
        let ids: Vec<ModuleId> = modules.iter().map(|m| m.id()).collect();
        assert_eq!(
            ids,
            [
                ModuleId::Promo,
                ModuleId::Options,
                ModuleId::Referral,
                ModuleId::Utm,
                ModuleId::Mail,
                ModuleId::Broadcast,
                ModuleId::Gifts,
                ModuleId::Promolinks,
                ModuleId::Antibot,
                ModuleId::Limits,
                ModuleId::Contests,
                ModuleId::Roulette,
                ModuleId::Analytics,
                ModuleId::Oauth,
                ModuleId::Ai,
                ModuleId::TicketFiles,
                ModuleId::Reach,
                ModuleId::Webhooks,
                ModuleId::Domains,
                ModuleId::SupportQueue,
                ModuleId::Automations,
                ModuleId::AlertChannels,
                ModuleId::ServerFinance,
                ModuleId::AppApi,
                ModuleId::Servers,
                ModuleId::Torrents,
                ModuleId::Antishare,
                ModuleId::Blocks,
                ModuleId::Leaving,
                ModuleId::StatsBot,
                ModuleId::Clerk,
                ModuleId::Carryover
            ]
        );
        let registry = ModuleRegistry::new(modules).unwrap();
        let referral = registry
            .views()
            .into_iter()
            .find(|v| v.info.id == ModuleId::Referral)
            .unwrap();
        assert!(referral.has_settings);
    }

    #[test]
    fn у_каждого_поля_выбора_встроенного_модуля_есть_подписи() {
        for module in all() {
            for field in module.settings_schema() {
                if let sn_domain::settings::FieldKind::Select { options } = field.kind {
                    let labels = field.labels.unwrap_or_else(|| {
                        panic!("{:?}: у поля {} нет подписей", module.id(), field.key)
                    });
                    assert_eq!(
                        labels.len(),
                        options.len(),
                        "{:?}: {}",
                        module.id(),
                        field.key
                    );
                    for (option, label) in options.iter().zip(labels) {
                        assert!(
                            !field.hint.contains(&format!("{option} —")),
                            "{:?}: {}",
                            module.id(),
                            field.key
                        );
                        assert_ne!(option, label, "{:?}: {}", module.id(), field.key);
                    }
                }
            }
        }
    }

    #[test]
    fn числа_и_флаги_из_настроек_модуля() {
        let config = ModuleConfig::from_value(&serde_json::json!({
            "a": 30, "b": " 12 ", "c": "x", "d": true, "e": "false"
        }));
        assert_eq!(config_number(&config, "a"), Some(30));
        assert_eq!(config_number(&config, "b"), Some(12));
        assert_eq!(config_number(&config, "c"), None);
        assert_eq!(config_number(&config, "zz"), None);
        assert_eq!(config_flag(&config, "d"), Some(true));
        assert_eq!(config_flag(&config, "e"), Some(false));
    }
}
