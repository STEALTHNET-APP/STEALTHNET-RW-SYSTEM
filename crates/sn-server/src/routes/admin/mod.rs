mod admin_bot;
mod admin_link;
mod admins;
mod alert_channels;
mod alerts;
mod api_keys;
mod audit;
mod auth;
mod backups;
mod bot_content;
mod bot_screens;
mod bulk_balance;
mod cabinet;
mod catalog;
mod client_discounts;
mod client_links;
mod client_tariff_blocks;
mod client_views;
mod clients;
mod connect_apps;
mod counters;
#[cfg(test)]
mod decisions_tests;
mod delivery;
mod documents;
mod ext_modules;
mod faq;
mod highlights;
mod import;
mod infra;
mod landing;
mod mail;
mod miniapp;
mod money;
mod multi_bots;
mod outgoing_webhooks;
mod overview;
mod own_site;
pub(crate) mod photos;
mod referral_network;
mod referrals;
mod remna_link;
mod remna_sync;
#[cfg(test)]
mod review_tests;
mod settings;
mod stars;
mod subscription_list;
mod subscription_traffic;
mod support;
mod system;
mod themes;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Router;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sn_domain::paging::PageRequest;

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(auth::routes())
        .merge(admins::routes())
        .merge(admin_bot::routes())
        .merge(admin_link::routes())
        .merge(api_keys::routes())
        .merge(audit::routes())
        .merge(ext_modules::routes())
        .merge(mail::routes())
        .merge(multi_bots::routes())
        .merge(alerts::routes())
        .merge(overview::routes())
        .merge(clients::routes())
        .merge(subscription_list::routes())
        .merge(subscription_traffic::routes())
        .merge(bulk_balance::routes())
        .merge(client_links::routes())
        .merge(referral_network::routes())
        .merge(referrals::routes())
        .merge(client_discounts::routes())
        .merge(client_tariff_blocks::routes())
        .merge(photos::routes())
        .merge(money::routes())
        .merge(stars::routes())
        .merge(delivery::routes())
        .merge(catalog::routes())
        .merge(infra::routes())
        .merge(support::routes())
        .merge(settings::routes())
        .merge(landing::routes())
        .merge(own_site::routes())
        .merge(themes::routes())
        .merge(miniapp::routes())
        .merge(cabinet::routes())
        .merge(connect_apps::routes())
        .merge(system::routes())
        .merge(backups::routes())
        .merge(bot_content::routes())
        .merge(bot_screens::routes())
        .merge(documents::routes())
        .merge(counters::routes())
        .merge(faq::routes())
        .merge(highlights::routes())
        .merge(import::routes())
        .merge(remna_sync::routes())
        .merge(remna_link::routes())
        .merge(outgoing_webhooks::routes())
        .merge(client_views::routes())
        .merge(alert_channels::routes())
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub(crate) struct Paging {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub after: Option<i64>,
}

impl Paging {
    pub(crate) fn request(self) -> PageRequest {
        PageRequest::new(self.limit, self.after)
    }
}

pub(crate) fn decode<T: DeserializeOwned>(value: serde_json::Value) -> ApiResult<T> {
    serde_json::from_value(value)
        .map_err(|e| ApiError::bad_request("validation.invalid_body", e.to_string()))
}

pub(crate) fn json<T: serde::Serialize>(value: &T) -> ApiResult<serde_json::Value> {
    serde_json::to_value(value)
        .map_err(|e| ApiError::from(sn_services::ServiceError::Internal(e.to_string())))
}
