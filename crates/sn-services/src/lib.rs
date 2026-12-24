pub mod absent;
pub mod access_code;
pub mod admin;
pub mod admin_bot;
pub mod admin_link;
pub mod admins;
pub mod alert_channels;
pub mod alerts;
pub mod api_keys;
pub mod app_api;
pub mod app_links;
pub mod audit_journal;
pub mod auth;
pub mod autorenew;
pub mod backups;
pub mod bot_buttons;
pub mod bot_connect;
pub mod bot_content;
pub mod bot_flood;
pub mod bot_layout;
pub mod bot_runtime;
pub mod bot_screens;
pub mod bot_webhook;
pub mod branding;
pub mod cabinet;
pub mod channel;
pub mod channel_bonus;
pub mod checkout;
pub mod client_discounts;
pub mod client_export;
pub mod client_tariff_blocks;
pub mod client_views;
pub mod clients;
pub mod clock;
pub mod connect_apps;
pub mod consent;
pub mod core_api;
pub mod counters;
pub mod decisions;
pub mod device_links;
pub mod device_price;
pub mod documents;
pub mod domain_sources;
pub mod egress;
pub mod email_admin;
pub mod email_bonus;
pub mod email_change;
pub mod error;
pub mod events;
pub mod ext_modules;
pub mod faq;
pub mod fulfillment;
pub mod grace;
pub mod grants;
pub mod guest_buy;
pub mod happ;
pub mod hidden_tariffs;
pub mod highlights;
pub mod inbox;
pub mod infra;
pub mod ip_book;
pub mod landing;
pub mod legacy;
pub mod limits;
pub mod live_ips;
pub mod login;
pub mod login_admin;
pub mod mail;
pub mod mail_layout;
pub mod mail_letters;
pub mod maintenance;
pub mod miniapp;
pub mod multi_bots;
pub mod node_blocks;
pub mod node_plugins;
pub mod node_reach;
mod node_usage;
pub mod node_watch;
pub mod oauth;
pub mod own_css;
pub mod own_site;
pub mod own_site_fields;
pub mod pause;
pub mod private_files;
pub mod promotions;
pub mod purchase_steps;
pub mod referral_links;
pub mod referral_network;
#[cfg(test)]
mod referral_network_tests;
pub mod remna_contacts;
pub mod remna_journal;
pub mod remna_link;
pub mod remna_page;
pub mod remna_shared;
pub mod remna_sync;
pub mod remna_transfer;
pub mod renewal_plans;
pub mod renewal_rules;
pub mod renewals;
pub mod server_clock;
pub mod server_load;
pub mod services;
pub mod session_sweep;
pub mod settings;
pub mod signup;
mod site_signup;
pub mod squad_countries;
pub mod stars_ledger;
pub mod stars_review;
pub mod stats_bot;
pub mod subscriptions;
pub mod support;
pub mod tariffs;
pub mod telegram;
pub mod telegram_bonus;
pub mod telegram_link;
mod theme_export;
pub mod themes;
pub mod totp;
pub mod two_factor;
pub mod updates;
pub mod user_agents;
pub mod utm_tracking;
pub mod webhooks;

pub use bot_runtime::{BotProblem, BotRuntime, BotState};
pub use clock::{Clock, FixedClock, SystemClock};
pub use error::{ServiceError, ServiceResult};
pub use services::{EnvFallbacks, ExtraBot, RemnaConnection, ServiceDeps, Services};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Actor {
    Admin(sn_domain::ids::AdminId),
    Client(sn_domain::ids::ClientId),
    System,
}

impl Actor {
    pub const fn audit_kind(self) -> (sn_store::ActorKind, Option<i64>) {
        match self {
            Actor::Admin(id) => (sn_store::ActorKind::Admin, Some(id.0)),
            Actor::Client(id) => (sn_store::ActorKind::Client, Some(id.0)),
            Actor::System => (sn_store::ActorKind::System, None),
        }
    }

    pub fn audit(
        self,
        action: &str,
        entity_kind: &str,
        entity_id: Option<i64>,
        details: serde_json::Value,
    ) -> sn_store::AuditEntry {
        let (actor_kind, actor_id) = self.audit_kind();
        sn_store::AuditEntry {
            actor_kind,
            actor_id,
            action: action.to_string(),
            entity_kind: Some(entity_kind.to_string()),
            entity_id,
            details,
            ip: None,
        }
    }
}

#[cfg(test)]
mod scenario_tests;
#[cfg(test)]
mod tests;
