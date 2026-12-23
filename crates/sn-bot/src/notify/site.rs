use super::{canonical, render, templates};
use crate::telegram::Keyboard;
use sn_domain::ids::ClientId;
use sn_modules::catalog::antishare::measures as sharing;
use sn_modules::catalog::broadcast::notices::{self, Copy};
use sn_modules::catalog::limits::quotas;
use sn_modules::catalog::{carryover, contests, gifts, limits, oauth, referral, torrents};
use sn_services::Services;
use std::hash::{DefaultHasher, Hash, Hasher};

pub fn kind_of(template: &str, params: &serde_json::Value) -> Option<&'static str> {
    Some(match canonical(template, params) {
        templates::PAYMENT_PAID => "payment_paid",
        templates::TOPUP_DONE => "topup_done",
        templates::SUBSCRIPTION_READY => "subscription_ready",
        templates::SUBSCRIPTION_RENEWED => "subscription_renewed",
        templates::SUBSCRIPTION_EXPIRING => "subscription_expiring",
        templates::SUBSCRIPTION_GRACE => "subscription_grace",
        templates::SUBSCRIPTION_GRACE_LIMITED => "subscription_grace_limited",
        templates::SUBSCRIPTION_GRACE_ENDING => "subscription_grace_ending",
        templates::SUBSCRIPTION_GRACE_EXHAUSTED => notices::GRACE_EXHAUSTED,
        templates::AUTORENEW_UPCOMING => "autorenew_upcoming",
        templates::AUTORENEW_FAILED => "autorenew_failed",
        templates::AUTORENEW_DISABLED => "autorenew_disabled",
        templates::RENEWAL_CANCELLED => "renewal_cancelled",
        templates::RENEWAL_UPCOMING => "renewal_upcoming",
        templates::RENEWAL_PAST_DUE => "renewal_past_due",
        templates::AUTORENEW_AFTER_OFF => "autorenew_charged_after_off",
        templates::REFUNDED_BLOCKED => "payment_refunded_blocked",
        templates::STARS_REFUNDED => "stars_refunded",
        templates::SUBSCRIPTION_LINK => "subscription_link",
        templates::SUPPORT_REPLY => "support_reply",
        templates::REPEAT_CREDITED | templates::PAYMENT_CREDITED => "payment_credited",
        templates::REPEAT_REVIEW | templates::PAYMENT_REVIEW => "payment_review",
        templates::BALANCE_CREDIT => "balance_admin_credit",
        templates::BALANCE_DEBIT => "balance_admin_debit",
        templates::PERSONAL_DISCOUNT => "personal_discount",
        templates::EMAIL_SET => "email_set",
        templates::EMAIL_REMOVED => "email_removed",
        templates::EMAIL_BONUS => "email_bonus",
        templates::CHANNEL_BONUS => "channel_bonus",
        templates::TELEGRAM_SET => "telegram_set",
        gifts::TEMPLATE_READY => "gift_ready",
        gifts::TEMPLATE_REDEEMED => "gift_redeemed",
        referral::TEMPLATE_JOINED => notices::REFERRAL_JOINED,
        referral::TEMPLATE_CREDIT => {
            match params.get("level").and_then(serde_json::Value::as_i64) {
                Some(2) => notices::REFERRAL_LEVEL2,
                Some(level) if level >= 3 => notices::REFERRAL_LEVEL3,
                _ => notices::REFERRAL_LEVEL1,
            }
        }
        referral::TEMPLATE_ADMIN_CREDIT => "referral_admin_credit",
        referral::TEMPLATE_REWARD => "referral_reward",
        referral::TEMPLATE_REWARD_WAITING => "referral_reward_waiting",
        referral::TEMPLATE_WELCOME => "referral_welcome",
        referral::TEMPLATE_WELCOME_DAYS => "referral_welcome_days",
        referral::TEMPLATE_WITHDRAWAL_PAID => "referral_withdrawal_paid",
        referral::TEMPLATE_WITHDRAWAL_REJECTED => "referral_withdrawal_rejected",
        limits::TEMPLATE_WARNING => "traffic_warning",
        limits::TEMPLATE_RESTRICTED => notices::TRAFFIC_RESTRICTED,
        limits::TEMPLATE_LIFTED => "traffic_lifted",
        quotas::TEMPLATE_WARNING => "node_quota_warning",
        quotas::TEMPLATE_CUT => "node_quota_cut",
        quotas::TEMPLATE_EARLY => "node_quota_early",
        quotas::TEMPLATE_BACK => "node_quota_back",
        torrents::TEMPLATE_WARNING => "torrent_warning",
        torrents::TEMPLATE_RESTRICTED => "torrent_restricted",
        torrents::TEMPLATE_LIFTED => "torrent_lifted",
        sharing::TEMPLATE_WARNING => "sharing_warning",
        sharing::TEMPLATE_SUSPENDED => "sharing_suspended",
        sharing::TEMPLATE_RESUMED => "sharing_resumed",
        oauth::TEMPLATE_LINKED => "oauth_linked",
        oauth::TEMPLATE_UNLINKED => "oauth_unlinked",
        oauth::TEMPLATE_PASSWORD_ISSUED => "password_issued",
        contests::TEMPLATE_WON => "contest_won",
        contests::TEMPLATE_WAITING => "contest_waiting",
        carryover::TEMPLATE_APPROVED => "carryover_approved",
        carryover::TEMPLATE_REJECTED => "carryover_rejected",
        _ => return None,
    })
}

pub fn cabinet_path(data: &str) -> Option<String> {
    Some(match data {
        "subs" => "/cabinet".into(),
        "bal" => "/cabinet/topup".into(),
        "buy" | crate::buy::RENEW => "/cabinet/pay".into(),
        "x:referral" => "/cabinet/friends".into(),
        "gl" => "/cabinet/gifts".into(),
        "em" => "/cabinet/security".into(),
        "sup" => "/cabinet/help".into(),
        _ => match data.split_once(':') {
            Some(("sup", id)) if id.parse::<u64>().is_ok_and(|id| id > 0) => {
                format!("/cabinet/help/{id}")
            }
            Some(("opt", _)) => "/cabinet/addons".into(),
            _ => return None,
        },
    })
}

fn button(keyboard: &Keyboard) -> Option<(String, String)> {
    let first = keyboard.inline_keyboard.first()?.first()?;
    let path = cabinet_path(first.callback_data.as_deref()?)?;
    Some((first.text.clone(), path))
}

pub fn origin(template: &str, params: &serde_json::Value) -> String {
    match sn_worker::current_job() {
        Some(job) => format!("job:{job}"),
        None => {
            let mut hasher = DefaultHasher::new();
            template.hash(&mut hasher);
            params.to_string().hash(&mut hasher);
            format!("same:{:016x}", hasher.finish())
        }
    }
}

pub fn compose(
    content: &sn_domain::bot_content::Content,
    template: &str,
    params: &serde_json::Value,
    offset: chrono::FixedOffset,
) -> Option<(String, Option<(String, String)>)> {
    let rendered = render(content, template, params, offset)?;
    if rendered.text.trim().is_empty() {
        return None;
    }
    let button = button(&rendered.keyboard);
    Some((rendered.text, button))
}

pub async fn keep(
    services: &Services,
    client: ClientId,
    template: &str,
    params: &serde_json::Value,
    origin: String,
) {
    let Some(kind) = kind_of(template, params) else {
        return;
    };
    let mut conn = match services.store().conn().await {
        Ok(conn) => conn,
        Err(err) => {
            tracing::warn!(client = %client, template, error = %err, "копия уведомления на сайт не записана");
            return;
        }
    };
    let card = match notices::wanted(&mut conn, kind).await {
        Ok(Some(card)) => card,
        Ok(None) => return,
        Err(err) => {
            tracing::warn!(client = %client, template, error = %err, "копия уведомления на сайт не записана");
            return;
        }
    };
    let content = services.bot_content_in(sn_domain::lang::current());
    let offset = services.settings().remna_offset();
    let Some((text, button)) = compose(&content.content, template, params, offset) else {
        tracing::debug!(client = %client, template, "уведомление без текста, на сайт не записано");
        return;
    };
    let copy = Copy {
        client,
        kind,
        origin,
        text,
        button,
        card,
    };
    if let Err(err) = notices::record(&mut conn, &copy).await {
        tracing::warn!(client = %client, template, error = %err, "копия уведомления на сайт не записана");
    }
}
