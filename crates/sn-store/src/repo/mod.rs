mod account_marks;
mod admins;
mod api_keys;
mod app_devices;
mod app_free;
mod app_page;
mod audit;
mod audit_journal;
mod balance_operations;
mod billing;
mod bot_images;
mod channel;
mod client_delete;
mod client_discounts;
mod client_filter;
mod client_history;
mod client_ips;
mod client_name;
mod client_path;
mod client_photos;
mod client_purge;
mod client_search;
mod client_sort;
mod client_tariff_blocks;
mod client_views;
mod clients;
mod document_pages;
mod events;
mod guest_purchases;
mod ip_book;
mod jobs;
mod ledger;
mod modules;
mod multi_bots;
mod notices;
mod orders;
mod own_site;
mod payments;
mod promotions;
mod referral_network;
mod referrals;
mod remna_events;
mod secrets;
mod sessions;
mod settings;
mod site_assets;
mod subscription_list;
mod subscription_traffic;
mod subscriptions;
mod tariff_lags;
mod tariff_texts;
mod tariffs;
mod themes;
mod ticket_files;
mod tickets;
mod trials;
mod webhooks;

pub use account_marks::*;
pub use admins::*;
pub use api_keys::*;
pub use app_devices::*;
pub use app_free::*;
pub use app_page::*;
pub use audit::*;
pub use audit_journal::*;
pub use balance_operations::*;
pub use billing::*;
pub use bot_images::*;
pub use channel::*;
pub use client_delete::*;
pub use client_discounts::*;
pub use client_filter::*;
pub use client_history::*;
pub use client_ips::*;
pub use client_path::*;
pub use client_photos::*;
pub use client_purge::*;
pub use client_search::*;
pub use client_sort::*;
pub use client_tariff_blocks::*;
pub use client_views::*;
pub use clients::*;
pub use document_pages::*;
pub use events::*;
pub use guest_purchases::*;
pub use ip_book::*;
pub use jobs::*;
pub use ledger::*;
pub use modules::*;
pub use multi_bots::*;
pub use notices::*;
pub use orders::*;
pub use own_site::*;
pub use payments::*;
pub use promotions::*;
pub use referral_network::*;
pub use referrals::*;
pub use remna_events::*;
pub use secrets::*;
pub use sessions::*;
pub use settings::*;
pub use site_assets::*;
pub use subscription_list::*;
pub use subscription_traffic::*;
pub use subscriptions::*;
pub use tariff_lags::*;
pub use tariffs::*;
pub use themes::*;
pub use ticket_files::{FileOwner, NewTicketFile, StoredFile, TicketFilesRepo};
pub use tickets::*;
pub use trials::*;
pub use webhooks::*;

use crate::error::{StoreError, StoreResult};

pub(crate) fn non_negative_u32(value: i32, field: &'static str) -> StoreResult<u32> {
    u32::try_from(value).map_err(|_| StoreError::Decode(format!("{field}: отрицательное значение")))
}

pub(crate) fn non_negative_u64(value: i64, field: &'static str) -> StoreResult<u64> {
    u64::try_from(value).map_err(|_| StoreError::Decode(format!("{field}: отрицательное значение")))
}

pub(crate) fn to_i32(value: u32, field: &'static str) -> StoreResult<i32> {
    i32::try_from(value)
        .map_err(|_| StoreError::Invalid(format!("{field}: слишком большое значение")))
}

pub(crate) fn to_i64(value: u64, field: &'static str) -> StoreResult<i64> {
    i64::try_from(value)
        .map_err(|_| StoreError::Invalid(format!("{field}: слишком большое значение")))
}
