use crate::BotConfig;
use crate::gram_wallet;
use crate::telegram::{Button, Keyboard, TelegramApi, TelegramError};
use crate::text::{self, escape};
use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, Utc};
use sn_domain::bot_content::Value::{self, Html, Text};
use sn_domain::bot_content::{
    Content, REFERRAL_JOINED, default_text, fill_html, fill_lines, placeholders,
};
use sn_domain::client::{IdentityKind, Locale};
use sn_domain::ids::ClientId;
use sn_domain::jobs::{JobPayload, retry_delay};
use sn_domain::lang;
use sn_domain::mail_letters::{LetterId, MAIN_LINK, RENEWED, Values};
use sn_domain::money::{Money, Stars};
use sn_domain::recipient::{self, Recipient};
use sn_domain::settings::CoreSettings;
use sn_modules::catalog::antishare::measures as sharing;
use sn_modules::catalog::limits::quotas;
use sn_modules::catalog::{carryover, contests, gifts, limits, oauth, referral, torrents};
use sn_services::bot_layout::Install;
use sn_services::mail::Undelivered;
use sn_services::{ServiceError, Services};
use sn_store::{Db, StoreError};
use sn_worker::{CoreHandlers, JobHandler, JobResult};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

mod limited;
pub mod site;

pub mod templates {
    pub const TEXT: &str = "text";
    pub const PAYMENT_PAID: &str = "payment_paid";
    pub const TOPUP_DONE: &str = sn_services::inbox::TOPUP_TEMPLATE;
    pub const SUBSCRIPTION_READY: &str = "subscription_ready";
    pub const SUBSCRIPTION_RENEWED: &str = "subscription_renewed";
    pub const SUBSCRIPTION_EXPIRING: &str = "subscription_expiring";
    pub const AUTORENEW_UPCOMING: &str = "autorenew_upcoming";
    pub const AUTORENEW_FAILED: &str = "autorenew_failed";
    pub const AUTORENEW_DISABLED: &str = "autorenew_disabled";
    pub const SUPPORT_REPLY: &str = "support_reply";
    pub const ORDER_FULFILLED: &str = "order.fulfilled";
    pub const AUTORENEW_REMINDER: &str = "autorenew.reminder";
    pub const AUTORENEW_CHARGE_FAILED: &str = "autorenew.failed";
    pub const AUTORENEW_TURNED_OFF: &str = "autorenew.disabled";
    pub const REFERRAL_CREDIT: &str = sn_modules::catalog::referral::TEMPLATE_CREDIT;
    pub const REFERRAL_ADMIN_CREDIT: &str = sn_modules::catalog::referral::TEMPLATE_ADMIN_CREDIT;
    pub const BALANCE_CREDIT: &str = sn_services::clients::TEMPLATE_BALANCE_CREDIT;
    pub const BALANCE_DEBIT: &str = sn_services::clients::TEMPLATE_BALANCE_DEBIT;
    pub const PERSONAL_DISCOUNT: &str = sn_modules::client_discount::TEMPLATE;
    pub const REFERRAL_REWARD: &str = sn_modules::catalog::referral::TEMPLATE_REWARD;
    pub const REFERRAL_WELCOME: &str = sn_modules::catalog::referral::TEMPLATE_WELCOME;
    pub const REFERRAL_WELCOME_DAYS: &str = sn_modules::catalog::referral::TEMPLATE_WELCOME_DAYS;
    pub const REFERRAL_REWARD_WAITING: &str =
        sn_modules::catalog::referral::TEMPLATE_REWARD_WAITING;
    pub const WITHDRAWAL_PAID: &str = sn_modules::catalog::referral::TEMPLATE_WITHDRAWAL_PAID;
    pub const CARRYOVER_APPROVED: &str = sn_modules::catalog::carryover::TEMPLATE_APPROVED;
    pub const CARRYOVER_REJECTED: &str = sn_modules::catalog::carryover::TEMPLATE_REJECTED;
    pub const WITHDRAWAL_REJECTED: &str =
        sn_modules::catalog::referral::TEMPLATE_WITHDRAWAL_REJECTED;
    pub const REPEAT_CREDITED: &str = sn_services::inbox::REPEAT_CREDITED_TEMPLATE;
    pub const REPEAT_REVIEW: &str = sn_services::inbox::REPEAT_REVIEW_TEMPLATE;
    pub const REFUNDED_BLOCKED: &str = sn_services::inbox::BLOCKED_REFUND_TEMPLATE;
    pub const STARS_REFUNDED: &str = sn_services::stars_ledger::REFUNDED_TEMPLATE;
    pub const AUTORENEW_AFTER_OFF: &str = sn_services::autorenew::CHARGED_AFTER_OFF_TEMPLATE;
    pub const SUBSCRIPTION_GRACE: &str = sn_services::grace::TEMPLATE;
    pub const SUBSCRIPTION_GRACE_LIMITED: &str = sn_services::grace::TEMPLATE_LIMITED;
    pub const SUBSCRIPTION_GRACE_ENDING: &str = sn_services::grace::TEMPLATE_ENDING;
    pub const SUBSCRIPTION_GRACE_EXHAUSTED: &str = sn_services::grace::TEMPLATE_EXHAUSTED;
    pub const RENEWAL_CANCELLED: &str = sn_services::renewals::CANCELLED_TEMPLATE;
    pub const RENEWAL_UPCOMING: &str = sn_services::renewals::UPCOMING_TEMPLATE;
    pub const RENEWAL_PAST_DUE: &str = sn_services::renewals::PAST_DUE_TEMPLATE;
    pub const PAYMENT_CREDITED: &str = sn_services::inbox::PAYMENT_CREDITED_TEMPLATE;
    pub const PAYMENT_REVIEW: &str = sn_services::inbox::PAYMENT_REVIEW_TEMPLATE;
    pub const SUBSCRIPTION_LINK: &str = sn_services::remna_transfer::LINK_TEMPLATE;
    pub const EMAIL_SET: &str = sn_services::email_admin::TEMPLATE_EMAIL_SET;
    pub const EMAIL_BONUS: &str = sn_services::email_bonus::TEMPLATE;
    pub const CHANNEL_BONUS: &str = sn_services::channel_bonus::TEMPLATE;
    pub const TELEGRAM_LINKED: &str = sn_services::telegram_link::TEMPLATE_LINKED;
    pub const EMAIL_REMOVED: &str = sn_services::email_admin::TEMPLATE_EMAIL_REMOVED;
    pub const TELEGRAM_SET: &str = sn_services::login_admin::TEMPLATE_TELEGRAM_SET;
    pub const TELEGRAM_REMOVED: &str = sn_services::login_admin::TEMPLATE_TELEGRAM_REMOVED;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub keyboard: Keyboard,
}

fn raw(params: &serde_json::Value, key: &str) -> Option<String> {
    match params.get(key)? {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        value @ serde_json::Value::Object(_) => serde_json::from_value::<Money>(value.clone())
            .ok()
            .map(text::money_exact),
        _ => None,
    }
}

fn exact(params: &serde_json::Value, key: &str) -> Option<String> {
    serde_json::from_value::<Money>(params.get(key)?.clone())
        .ok()
        .map(text::money_exact)
}

fn param(params: &serde_json::Value, key: &str) -> Option<String> {
    raw(params, key).map(|v| escape(&v))
}

fn raw_text(params: &serde_json::Value) -> Option<String> {
    match lang::current() {
        Locale::En => raw(params, "text_en").or_else(|| raw(params, "text")),
        Locale::Ru => raw(params, "text"),
    }
}

fn text_param(params: &serde_json::Value) -> Option<String> {
    raw_text(params).map(|v| escape(&v))
}

fn raw_label(params: &serde_json::Value) -> Option<String> {
    match lang::current() {
        Locale::En => raw(params, "label_en").or_else(|| raw(params, "label")),
        Locale::Ru => raw(params, "label"),
    }
}

fn label_param(params: &serde_json::Value) -> Option<String> {
    raw_label(params).map(|v| escape(&v))
}

fn raw_stars(params: &serde_json::Value) -> Option<String> {
    let stars = params
        .get("stars")
        .and_then(serde_json::Value::as_i64)
        .filter(|stars| *stars > 0)?;
    Some(text::stars(Stars(stars)))
}

fn stars_param(params: &serde_json::Value) -> Option<String> {
    raw_stars(params).map(|v| escape(&v))
}

fn raw_term(params: &serde_json::Value) -> Option<String> {
    match params.get("days").and_then(serde_json::Value::as_u64) {
        Some(days) => Some(gifts::term(u32::try_from(days).unwrap_or(u32::MAX))),
        None => raw(params, "term"),
    }
}

fn raw_reward(params: &serde_json::Value) -> Option<String> {
    let days = params.get("days").and_then(serde_json::Value::as_u64)?;
    Some(referral::gift_label(
        raw(params, "plan").as_deref(),
        u32::try_from(days).unwrap_or(u32::MAX),
    ))
}

fn gift_volume(params: &serde_json::Value) -> String {
    crate::text::gift_volume(
        params
            .get("package_bytes")
            .and_then(serde_json::Value::as_u64),
    )
}

fn term_param(params: &serde_json::Value) -> Option<String> {
    raw_term(params).map(|v| escape(&v))
}

fn raw_bytes(params: &serde_json::Value, bytes: &str, shown: &str) -> Option<String> {
    match params.get(bytes).and_then(serde_json::Value::as_u64) {
        Some(value) => Some(text::traffic(value)),
        None => raw(params, shown),
    }
}

fn bytes_param(params: &serde_json::Value, bytes: &str, shown: &str) -> Option<String> {
    raw_bytes(params, bytes, shown).map(|v| escape(&v))
}

async fn with_referral_name(
    services: &Services,
    template: &str,
    params: &serde_json::Value,
) -> Result<Option<serde_json::Value>, StoreError> {
    if !matches!(
        template,
        referral::TEMPLATE_CREDIT | referral::TEMPLATE_JOINED
    ) {
        return Ok(None);
    }
    let Some(id) = params
        .get("referral_id")
        .and_then(serde_json::Value::as_i64)
    else {
        return Ok(None);
    };
    let identities = services
        .store()
        .conn()
        .await?
        .clients()
        .identities(ClientId(id))
        .await?;
    let mut named = params.clone();
    named["referral"] = serde_json::json!(recipient::shown_to_others(&identities));
    Ok(Some(named))
}

fn referral_name(params: &serde_json::Value, locale: Locale) -> Option<String> {
    raw(params, "referral").or_else(|| {
        let id = params.get("referral_id")?.as_i64()?;
        Some(match locale {
            Locale::Ru => format!("Клиент {id}"),
            Locale::En => format!("Client {id}"),
        })
    })
}

fn referral_text(content: &Content, key: &str, params: &serde_json::Value) -> String {
    let known: Vec<(&str, Option<String>)> = vec![
        ("amount", raw(params, "amount")),
        ("referral", referral_name(params, content.locale())),
        ("payment", raw(params, "payment")),
        ("percent", raw(params, "percent")),
        ("level", raw(params, "level")),
    ];
    let vars: Vec<(&str, Option<Value<'_>>)> = known
        .iter()
        .map(|(name, value)| (*name, value.as_deref().map(Text)))
        .collect();
    let template = content.template(key);
    let lacking = placeholders(template).iter().any(|used| {
        known
            .iter()
            .any(|(name, value)| name == used && value.is_none())
    });
    if !lacking {
        let ready: Vec<(&str, Value<'_>)> = vars
            .iter()
            .filter_map(|(name, value)| Some((*name, value.clone()?)))
            .collect();
        return fill_html(template, &ready);
    }
    let filled = fill_lines(template, &vars);
    if !filled.trim().is_empty() {
        return filled;
    }
    fill_lines(
        default_text(key, content.locale()).unwrap_or_default(),
        &vars,
    )
}

fn own_or_common(
    content: &Content,
    params: &serde_json::Value,
    key: &str,
    vars: &[(&str, Value<'_>)],
) -> String {
    match raw_text(params) {
        Some(own) => fill_html(&own, vars),
        None => content.text(key, vars),
    }
}

fn limits_period(params: &serde_json::Value) -> Option<(String, String)> {
    let when = params.get("when")?.as_str()?.to_string();
    let per = params.get("per")?.as_str()?.to_string();
    if lang::current() == Locale::Ru {
        return Some((when, per));
    }
    Some(
        match params.get("period").and_then(serde_json::Value::as_str) {
            Some("week") => ("This week".into(), "per week".into()),
            _ => ("Today".into(), "per day".into()),
        },
    )
}

fn quota_title(params: &serde_json::Value) -> Option<String> {
    let english = raw(params, "title_en").filter(|_| lang::current() == Locale::En);
    english.or_else(|| raw(params, "title"))
}

fn quota_per(params: &serde_json::Value) -> Option<String> {
    if lang::current() == Locale::Ru {
        return raw(params, "per");
    }
    Some(
        match params.get("period").and_then(serde_json::Value::as_str) {
            Some("day") => "per day",
            Some("week") => "per week",
            _ => "per month",
        }
        .to_string(),
    )
}

fn raw_until(params: &serde_json::Value, offset: FixedOffset) -> Option<String> {
    if lang::current() == Locale::En
        && let Some(at) = params
            .get("until_at")
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
    {
        let at = at.with_timezone(&Utc);
        let local = at.with_timezone(&offset);
        return Some(format!(
            "{}, {}",
            text::day_month(at, offset),
            local.format("%H:%M")
        ));
    }
    raw(params, "until")
}

fn until_param(params: &serde_json::Value, offset: FixedOffset) -> Option<String> {
    raw_until(params, offset).map(|v| escape(&v))
}

fn prize_param(params: &serde_json::Value) -> Option<String> {
    params
        .get("prize_data")
        .and_then(|raw| {
            serde_json::from_value::<sn_modules::catalog::prize::Prize>(raw.clone()).ok()
        })
        .map(|prize| escape(&prize.label()))
        .or_else(|| param(params, "prize"))
}

fn place_param(params: &serde_json::Value) -> Option<String> {
    if !params
        .get("tiered")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    params
        .get("place")
        .and_then(serde_json::Value::as_u64)
        .and_then(|place| u32::try_from(place).ok())
        .filter(|place| *place > 0)
        .map(contests::place_word)
}

fn note_param(params: &serde_json::Value) -> Option<String> {
    params
        .get("note")
        .and_then(serde_json::Value::as_str)
        .map(|note| escape(&contests::shown_note(note.trim())))
        .filter(|note| !note.is_empty())
}

fn canonical<'a>(template: &'a str, params: &serde_json::Value) -> &'a str {
    match template {
        templates::ORDER_FULFILLED => {
            match params.get("order_kind").and_then(serde_json::Value::as_str) {
                Some("renewal") => templates::SUBSCRIPTION_RENEWED,
                _ => templates::SUBSCRIPTION_READY,
            }
        }
        templates::AUTORENEW_REMINDER | templates::AUTORENEW_CHARGE_FAILED => {
            templates::AUTORENEW_FAILED
        }
        templates::AUTORENEW_TURNED_OFF => templates::AUTORENEW_DISABLED,
        other => other,
    }
}

fn list_param(params: &serde_json::Value, key: &str) -> Option<String> {
    let names: Vec<&str> = params
        .get(key)?
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

fn date_param(params: &serde_json::Value, key: &str, offset: FixedOffset) -> Option<String> {
    let raw = params.get(key)?.as_str()?;
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|at| text::date(at.with_timezone(&Utc), offset))
}

fn keyboard(content: &Content, button: Option<(&str, &str)>) -> Keyboard {
    let Some((key, data)) = button else {
        return Keyboard::new();
    };
    match content.button(key, &[]) {
        Some(label) => Keyboard::new().row(vec![
            Button::callback(label.text, data)
                .look(label.emoji_id, label.style.map(|s| s.as_str())),
        ]),
        None => Keyboard::new(),
    }
}

fn ticket_button(
    content: &Content,
    settings: &CoreSettings,
    params: &serde_json::Value,
) -> Option<Button> {
    let id = params
        .get("ticket_id")
        .and_then(serde_json::Value::as_i64)
        .filter(|id| *id > 0)?;
    let app = settings.support_app_url()?;
    let label = content.button("notify.btn.ticket", &[])?;
    Some(
        Button::web_app(label.text, format!("{app}/{id}"))
            .look(label.emoji_id, label.style.map(|s| s.as_str())),
    )
}

fn notice_date(params: &serde_json::Value, offset: FixedOffset) -> Option<String> {
    date_param(params, "date", offset).or_else(|| date_param(params, "expire_at", offset))
}

fn ready_key(date: Option<&str>) -> &'static str {
    if date.is_some() {
        "notify.subscription_ready"
    } else {
        "notify.subscription_ready_plain"
    }
}

pub fn render(
    content: &Content,
    template: &str,
    params: &serde_json::Value,
    offset: FixedOffset,
) -> Option<Rendered> {
    render_with_url(content, template, params, offset, None)
}

fn render_with_url(
    content: &Content,
    template: &str,
    params: &serde_json::Value,
    offset: FixedOffset,
    ready_url: Option<&str>,
) -> Option<Rendered> {
    let template = canonical(template, params);
    let amount = param(params, "amount");
    let date = notice_date(params, offset);
    let t = |key: &str, vars: &[(&str, Value<'_>)]| content.text(key, vars);
    let reply = match params.get("ticket_id").and_then(serde_json::Value::as_i64) {
        Some(id) if id > 0 => format!("sup:{id}"),
        _ => "sup".to_string(),
    };
    let extend = if content.buy_ask() {
        crate::buy::RENEW
    } else {
        "buy"
    };
    let buy_traffic = params
        .get("buy")
        .and_then(serde_json::Value::as_i64)
        .map(|id| format!("opt:{id}:t"));
    let (plan, index) = limited::words(params);
    let (text, button): (String, Option<(&str, &str)>) = match template {
        templates::PAYMENT_PAID => (
            match &amount {
                Some(amount) => t("notify.payment_paid", &[("amount", Html(amount))]),
                None => t("notify.payment_paid_plain", &[]),
            },
            Some(("notify.btn.subscription", "subs")),
        ),
        templates::TOPUP_DONE => (
            match (&amount, exact(params, "bonus"), exact(params, "total")) {
                (Some(amount), Some(bonus), Some(total)) => t(
                    "notify.topup_done_bonus",
                    &[
                        ("amount", Html(amount)),
                        ("bonus", Text(&bonus)),
                        ("total", Text(&total)),
                    ],
                ),
                (Some(amount), ..) => t("notify.topup_done", &[("amount", Html(amount))]),
                (None, ..) => t("notify.topup_done_plain", &[]),
            },
            Some(("notify.btn.balance", "bal")),
        ),
        templates::SUBSCRIPTION_READY => {
            let key = ready_key(date.as_deref());
            let template = content.template(key);
            let body = if ready_url.is_none() && template.contains("{url}") {
                default_text(key, content.locale()).unwrap_or_default()
            } else {
                template
            };
            let text = fill_html(
                body,
                &[
                    ("date", Text(date.as_deref().unwrap_or_default())),
                    ("url", Text(ready_url.unwrap_or_default())),
                ],
            );
            (text, Some(("notify.btn.subscription", "subs")))
        }
        templates::SUBSCRIPTION_RENEWED => {
            let body = if params["autorenew"] == true
                && let (Some(date), Some(amount), Some(balance), Some(from_balance)) = (
                    &date,
                    &amount,
                    param(params, "balance"),
                    params["from_balance"].as_bool(),
                ) {
                t(
                    if from_balance {
                        "notify.autorenew_success"
                    } else {
                        "notify.autorenew_success_card"
                    },
                    &[
                        ("date", Text(date)),
                        ("amount", Html(amount)),
                        ("tariff", Text(&plan)),
                        ("balance", Html(&balance)),
                    ],
                )
            } else if let Some(date) = &date {
                t("notify.subscription_renewed", &[("date", Text(date))])
            } else {
                t("notify.subscription_renewed_plain", &[])
            };
            (body, Some(("notify.btn.subscription", "subs")))
        }
        templates::SUBSCRIPTION_EXPIRING => (
            match &date {
                Some(date) => t("notify.subscription_expiring", &[("date", Text(date))]),
                None => t("notify.subscription_expiring_plain", &[]),
            },
            Some(("notify.btn.extend", extend)),
        ),
        templates::SUBSCRIPTION_GRACE => (
            match &date {
                Some(date) => t("notify.subscription_grace", &[("date", Text(date))]),
                None => t("notify.subscription_grace_plain", &[]),
            },
            Some(("notify.btn.extend", extend)),
        ),
        templates::SUBSCRIPTION_GRACE_LIMITED => (
            match &date {
                Some(date) => t("notify.subscription_grace_limited", &[("date", Text(date))]),
                None => t("notify.subscription_grace_limited_plain", &[]),
            },
            Some(("notify.btn.extend", extend)),
        ),
        templates::SUBSCRIPTION_GRACE_ENDING => (
            match &date {
                Some(date) => t("notify.subscription_grace_ending", &[("date", Text(date))]),
                None => t("notify.subscription_grace_ending_plain", &[]),
            },
            Some(("notify.btn.extend", extend)),
        ),
        templates::SUBSCRIPTION_GRACE_EXHAUSTED => (
            t("notify.subscription_grace_exhausted", &[]),
            Some(("notify.btn.extend", extend)),
        ),
        templates::AUTORENEW_UPCOMING => (
            match (&date, &amount) {
                (Some(date), Some(amount)) => t(
                    "notify.autorenew_upcoming",
                    &[
                        ("date", Text(date)),
                        ("amount", Html(amount)),
                        ("tariff", Text(&plan)),
                        (
                            "balance",
                            Html(&param(params, "balance").unwrap_or_default()),
                        ),
                    ],
                ),
                _ => t("notify.autorenew_upcoming_plain", &[]),
            },
            if params["balance_off"] == true {
                Some(("notify.btn.subscription", "subs"))
            } else {
                Some(("notify.btn.balance", "bal"))
            },
        ),
        templates::AUTORENEW_FAILED if params["balance_off"].as_bool() == Some(true) => (
            match &date {
                Some(date) => t("notify.autorenew_pay", &[("date", Text(date))]),
                None => t("notify.autorenew_pay_plain", &[]),
            },
            Some(("notify.btn.extend", extend)),
        ),
        templates::AUTORENEW_FAILED => (
            match param(params, "missing") {
                Some(missing) => t(
                    "notify.autorenew_failed",
                    &[
                        ("missing", Html(&missing)),
                        ("tariff", Text(&plan)),
                        ("amount", Html(amount.as_deref().unwrap_or_default())),
                        (
                            "balance",
                            Html(&param(params, "balance").unwrap_or_default()),
                        ),
                    ],
                ),
                None => t("notify.autorenew_failed_plain", &[]),
            },
            Some(("notify.btn.balance", "bal")),
        ),
        templates::AUTORENEW_DISABLED => (
            t("notify.autorenew_disabled", &[]),
            Some(("notify.btn.extend", extend)),
        ),
        templates::RENEWAL_CANCELLED => {
            let provider = param(params, "provider_title")
                .or_else(|| param(params, "provider"))
                .unwrap_or_default();
            (
                match &date {
                    Some(date) => t(
                        "notify.renewal_cancelled",
                        &[("provider", Text(&provider)), ("date", Text(date))],
                    ),
                    None => t(
                        "notify.renewal_cancelled_plain",
                        &[("provider", Text(&provider))],
                    ),
                },
                Some(("notify.btn.extend", extend)),
            )
        }
        templates::RENEWAL_UPCOMING => {
            let provider = param(params, "provider_title")
                .or_else(|| param(params, "provider"))
                .unwrap_or_default();
            let amount = amount.clone().unwrap_or_default();
            let mut vars = vec![
                ("provider", Text(&provider)),
                ("amount", Html(&amount)),
                ("tariff", Text(&plan)),
            ];
            let key = match &date {
                Some(date) => {
                    vars.push(("date", Text(date)));
                    "notify.renewal_upcoming"
                }
                None => "notify.renewal_upcoming_plain",
            };
            (t(key, &vars), Some(("notify.btn.subscription", "subs")))
        }
        templates::RENEWAL_PAST_DUE => {
            let provider = param(params, "provider_title")
                .or_else(|| param(params, "provider"))
                .unwrap_or_default();
            let amount = amount.clone().unwrap_or_default();
            (
                match &date {
                    Some(date) => t(
                        "notify.renewal_past_due",
                        &[
                            ("provider", Text(&provider)),
                            ("amount", Html(&amount)),
                            ("date", Text(date)),
                        ],
                    ),
                    None => t(
                        "notify.renewal_past_due_plain",
                        &[("provider", Text(&provider)), ("amount", Html(&amount))],
                    ),
                },
                Some(("notify.btn.extend", extend)),
            )
        }
        templates::AUTORENEW_AFTER_OFF => (
            match (&amount, &date) {
                (Some(amount), Some(date)) => t(
                    "notify.autorenew_after_off",
                    &[("amount", Html(amount)), ("date", Text(date))],
                ),
                _ => t("notify.autorenew_after_off_plain", &[]),
            },
            Some(("notify.btn.support", "sup")),
        ),
        templates::REFUNDED_BLOCKED => (
            match &amount {
                Some(amount) => t(
                    "notify.payment_refunded_blocked",
                    &[("amount", Html(amount))],
                ),
                None => t("notify.payment_refunded_blocked_plain", &[]),
            },
            None,
        ),
        templates::STARS_REFUNDED => {
            let stars = stars_param(params)?;
            (
                match label_param(params) {
                    Some(label) => t(
                        "notify.stars_refunded",
                        &[("label", Html(&label)), ("stars", Html(&stars))],
                    ),
                    None => t("notify.stars_refunded_plain", &[("stars", Html(&stars))]),
                },
                None,
            )
        }
        templates::SUBSCRIPTION_LINK => (
            {
                let link = t("sub.reissued", &[("url", Text(&raw(params, "url")?))]);
                match raw(params, "tariff") {
                    Some(tariff) => {
                        let name = t("notify.link_tariff", &[("tariff", Text(&tariff))]);
                        format!("{name}\n{link}").trim().to_string()
                    }
                    None => link,
                }
            },
            Some(("notify.btn.subscription", "subs")),
        ),
        templates::SUPPORT_REPLY => {
            let body = match param(params, "body") {
                Some(body) => body,
                None if !crate::support_files::reply_files(params).is_empty() => String::new(),
                None => return None,
            };
            (
                t("notify.support_reply", &[("body", Html(&body))])
                    .trim_end()
                    .to_string(),
                Some(("notify.btn.reply", reply.as_str())),
            )
        }
        templates::REPEAT_CREDITED | templates::PAYMENT_CREDITED => {
            (text_param(params)?, Some(("notify.btn.balance", "bal")))
        }
        templates::REPEAT_REVIEW | templates::PAYMENT_REVIEW => {
            (text_param(params)?, Some(("notify.btn.support", "sup")))
        }
        gifts::TEMPLATE_READY => {
            let tariff = param(params, "tariff")?;
            let term = term_param(params)?;
            let code = param(params, "code")?;
            let mut lines = vec![t(
                "notify.gift_ready",
                &[
                    ("traffic", Text(&gift_volume(params))),
                    ("tariff", Html(&tariff)),
                    ("term", Html(&term)),
                    ("code", Html(&code)),
                ],
            )];
            if let Some(link) = param(params, "bot_link") {
                lines.push(t("notify.gift_ready_link", &[("link", Html(&link))]));
            }
            if let Some(url) = param(params, "cabinet_link") {
                lines.push(t("notify.gift_ready_cabinet", &[("url", Html(&url))]));
            }
            if let Some(until) = date_param(params, "expire_at", offset) {
                lines.push(t("notify.gift_ready_until", &[("date", Text(&until))]));
            }
            (
                lines
                    .into_iter()
                    .filter(|line| !line.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
                Some(("notify.btn.gifts", "gl")),
            )
        }
        gifts::TEMPLATE_REDEEMED => (
            t(
                "notify.gift_redeemed",
                &[
                    ("traffic", Text(&gift_volume(params))),
                    ("code", Html(&param(params, "code")?)),
                    ("tariff", Html(&param(params, "tariff")?)),
                    ("term", Html(&term_param(params)?)),
                ],
            ),
            Some(("notify.btn.gifts", "gl")),
        ),
        referral::TEMPLATE_CREDIT => {
            amount.as_ref()?;
            let level = params
                .get("level")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or_default();
            (
                referral_text(content, referral::credit_text_key(level), params),
                Some(("notify.btn.referral", "x:referral")),
            )
        }
        referral::TEMPLATE_JOINED => (
            referral_text(content, REFERRAL_JOINED, params),
            Some(("notify.btn.referral", "x:referral")),
        ),
        referral::TEMPLATE_ADMIN_CREDIT => (
            t(
                "notify.referral_admin_credit",
                &[("amount", Text(&exact(params, "amount")?))],
            ),
            Some(("notify.btn.referral", "x:referral")),
        ),
        templates::BALANCE_CREDIT => (
            t(
                "notify.balance_admin_credit",
                &[("amount", Text(&exact(params, "amount")?))],
            ),
            Some(("notify.btn.balance", "bal")),
        ),
        templates::BALANCE_DEBIT => (
            t(
                "notify.balance_admin_debit",
                &[("amount", Text(&exact(params, "amount")?))],
            ),
            Some(("notify.btn.support", "sup")),
        ),
        templates::PERSONAL_DISCOUNT => {
            let percent = params.get("percent").and_then(serde_json::Value::as_u64)?;
            let mut lines = vec![t(
                "notify.personal_discount",
                &[("percent", Text(&percent.to_string()))],
            )];
            if params["once"].as_bool() == Some(true) {
                lines.push(t("notify.personal_discount_once", &[]));
            }
            if let Some(tariffs) = list_param(params, "tariffs") {
                lines.push(t(
                    "notify.personal_discount_tariffs",
                    &[("tariffs", Text(&tariffs))],
                ));
            }
            if let Some(until) = date_param(params, "ends_at", offset) {
                lines.push(t(
                    "notify.personal_discount_until",
                    &[("date", Text(&until))],
                ));
            }
            (
                lines
                    .into_iter()
                    .filter(|line| !line.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
                Some(("notify.btn.plans", "buy")),
            )
        }
        referral::TEMPLATE_REWARD => (
            t(
                "notify.referral_reward",
                &[("gift", Text(&raw_reward(params)?))],
            ),
            Some(("notify.btn.referral", "x:referral")),
        ),
        referral::TEMPLATE_REWARD_WAITING => (
            t(
                "notify.referral_reward_waiting",
                &[("gift", Text(&raw_reward(params)?))],
            ),
            Some(("notify.btn.referral", "x:referral")),
        ),
        referral::TEMPLATE_WELCOME => {
            let given = t(
                "notify.referral_welcome",
                &[("amount", Text(&raw(params, "amount")?))],
            );
            let left = params["left"]
                .as_u64()
                .filter(|left| *left > 0)
                .map(|left| {
                    let left = sn_domain::format::count_in(
                        left,
                        sn_domain::lang::current(),
                        ["оплата", "оплаты", "оплат"],
                        ["payment", "payments"],
                    );
                    t("notify.referral_welcome_left", &[("left", Text(&left))])
                })
                .filter(|line| !line.trim().is_empty());
            (
                match left {
                    Some(left) => format!("{given}\n{left}"),
                    None => given,
                },
                Some(("notify.btn.balance", "bal")),
            )
        }
        referral::TEMPLATE_WELCOME_DAYS => {
            let days = params["days"]
                .as_u64()
                .and_then(|days| u32::try_from(days).ok())?;
            (
                t(
                    "notify.referral_welcome_days",
                    &[("days", Text(&text::days(days)))],
                ),
                None,
            )
        }
        limits::TEMPLATE_WARNING => {
            let (when, per) = limits_period(params)?;
            (
                own_or_common(
                    content,
                    params,
                    "notify.traffic_warning",
                    &[
                        ("when", Text(&when)),
                        ("used", Html(&bytes_param(params, "used_bytes", "used")?)),
                        ("limit", Html(&bytes_param(params, "limit_bytes", "limit")?)),
                        ("per", Text(&per)),
                        ("tariff", Text(&plan)),
                        ("sub_index", Text(&index)),
                    ],
                ),
                Some(("notify.btn.subscription", "subs")),
            )
        }
        limits::TEMPLATE_RESTRICTED => {
            let (when, per) = limits_period(params)?;
            (
                own_or_common(
                    content,
                    params,
                    "notify.traffic_restricted",
                    &[
                        ("when", Text(&when)),
                        ("used", Html(&bytes_param(params, "used_bytes", "used")?)),
                        ("limit", Html(&bytes_param(params, "limit_bytes", "limit")?)),
                        ("per", Text(&per)),
                        ("until", Html(&until_param(params, offset)?)),
                        ("tariff", Text(&plan)),
                        ("sub_index", Text(&index)),
                    ],
                ),
                Some(("notify.btn.subscription", "subs")),
            )
        }
        limits::TEMPLATE_LIFTED => (
            t(
                "notify.traffic_lifted",
                &[("tariff", Text(&plan)), ("sub_index", Text(&index))],
            ),
            Some(("notify.btn.subscription", "subs")),
        ),
        quotas::TEMPLATE_WARNING | quotas::TEMPLATE_CUT | quotas::TEMPLATE_EARLY => (
            own_or_common(
                content,
                params,
                match template {
                    quotas::TEMPLATE_CUT => quotas::KEY_CUT,
                    quotas::TEMPLATE_EARLY => quotas::KEY_EARLY,
                    _ => quotas::KEY_WARNING,
                },
                &[
                    (
                        "left",
                        Html(&bytes_param(params, "left_bytes", "left").unwrap_or_default()),
                    ),
                    ("title", Text(&quota_title(params)?)),
                    ("used", Html(&bytes_param(params, "used_bytes", "used")?)),
                    ("limit", Html(&bytes_param(params, "limit_bytes", "limit")?)),
                    ("per", Text(&quota_per(params)?)),
                    ("until", Html(&until_param(params, offset)?)),
                    ("tariff", Text(&plan)),
                    ("sub_index", Text(&index)),
                ],
            ),
            Some(match &buy_traffic {
                Some(data) => ("notify.btn.buy_traffic", data.as_str()),
                None => ("notify.btn.subscription", "subs"),
            }),
        ),
        quotas::TEMPLATE_BACK => (
            t(
                "notify.node_quota_back",
                &[
                    ("title", Text(&quota_title(params)?)),
                    ("tariff", Text(&plan)),
                    ("sub_index", Text(&index)),
                ],
            ),
            Some(("notify.btn.subscription", "subs")),
        ),
        torrents::TEMPLATE_WARNING => (
            t(
                "notify.torrent_warning",
                &[("tariff", Text(&plan)), ("sub_index", Text(&index))],
            ),
            Some(("notify.btn.support", "sup")),
        ),
        torrents::TEMPLATE_RESTRICTED => (
            t(
                "notify.torrent_restricted",
                &[
                    ("until", Html(&until_param(params, offset)?)),
                    ("tariff", Text(&plan)),
                    ("sub_index", Text(&index)),
                ],
            ),
            Some(("notify.btn.support", "sup")),
        ),
        torrents::TEMPLATE_LIFTED => (
            t(
                "notify.torrent_lifted",
                &[("tariff", Text(&plan)), ("sub_index", Text(&index))],
            ),
            Some(("notify.btn.subscription", "subs")),
        ),
        sharing::TEMPLATE_WARNING => (
            t("notify.sharing_warning", &[]),
            Some(("notify.btn.support", "sup")),
        ),
        sharing::TEMPLATE_SUSPENDED => (
            t(
                "notify.sharing_suspended",
                &[("until", Html(&until_param(params, offset)?))],
            ),
            Some(("notify.btn.support", "sup")),
        ),
        sharing::TEMPLATE_RESUMED => (
            t("notify.sharing_resumed", &[]),
            Some(("notify.btn.subscription", "subs")),
        ),
        oauth::TEMPLATE_UNLINKED => (
            t("notify.oauth_unlinked", &[]),
            Some(("notify.btn.support", "sup")),
        ),
        oauth::TEMPLATE_PASSWORD_ISSUED => (
            t("notify.password_issued", &[]),
            Some(("notify.btn.support", "sup")),
        ),
        templates::EMAIL_SET => (
            t(
                "notify.email_set",
                &[("email", Text(params.get("email")?.as_str()?))],
            ),
            Some(("notify.btn.email", "em")),
        ),
        templates::EMAIL_BONUS => (
            t(
                "notify.email_bonus",
                &[("amount", Text(&exact(params, "amount")?))],
            ),
            Some(("notify.btn.balance", "bal")),
        ),
        templates::CHANNEL_BONUS => (
            t(
                "notify.channel_bonus",
                &[("amount", Text(&exact(params, "amount")?))],
            ),
            Some(("notify.btn.balance", "bal")),
        ),
        templates::EMAIL_REMOVED => (
            t(
                "notify.email_removed",
                &[("email", Text(params.get("email")?.as_str()?))],
            ),
            Some(("notify.btn.support", "sup")),
        ),
        templates::TELEGRAM_SET => (
            t("notify.telegram_set", &[]),
            Some(("notify.btn.support", "sup")),
        ),
        oauth::TEMPLATE_LINKED => (
            t(
                "notify.oauth_linked",
                &[
                    ("provider", Text(params.get("provider")?.as_str()?)),
                    ("account", Text(params.get("account")?.as_str()?)),
                ],
            ),
            Some(("notify.btn.support", "sup")),
        ),
        contests::TEMPLATE_WON => {
            let title = param(params, "title")?;
            let prize = prize_param(params)?;
            let result = note_param(params).unwrap_or_default();
            let mut text = match place_param(params) {
                Some(place) => t(
                    "notify.contest_won_place",
                    &[
                        ("place", Html(&place)),
                        ("title", Html(&title)),
                        ("prize", Html(&prize)),
                        ("result", Html(&result)),
                    ],
                ),
                None => t(
                    "notify.contest_won",
                    &[
                        ("title", Html(&title)),
                        ("prize", Html(&prize)),
                        ("result", Html(&result)),
                    ],
                ),
            };
            if let Some(code) = param(params, "code") {
                text.push('\n');
                text.push_str(&t("notify.contest_won_code", &[("code", Html(&code))]));
            }
            (text, Some(("notify.btn.contests", "x:contests")))
        }
        contests::TEMPLATE_WAITING => {
            let title = param(params, "title")?;
            let prize = prize_param(params)?;
            let text = match place_param(params) {
                Some(place) => t(
                    "notify.contest_waiting_place",
                    &[
                        ("place", Html(&place)),
                        ("title", Html(&title)),
                        ("prize", Html(&prize)),
                    ],
                ),
                None => t(
                    "notify.contest_waiting",
                    &[("title", Html(&title)), ("prize", Html(&prize))],
                ),
            };
            (text, Some(("notify.btn.contests", "x:contests")))
        }
        referral::TEMPLATE_WITHDRAWAL_PAID => (
            t(
                "notify.withdrawal_paid",
                &[("amount", Html(&amount.clone()?))],
            ),
            None,
        ),
        referral::TEMPLATE_WITHDRAWAL_REJECTED => (
            match param(params, "comment") {
                Some(comment) => t(
                    "notify.withdrawal_rejected",
                    &[
                        ("amount", Html(&amount.clone()?)),
                        ("comment", Html(&comment)),
                    ],
                ),
                None => t(
                    "notify.withdrawal_rejected_plain",
                    &[("amount", Html(&amount.clone()?))],
                ),
            },
            Some(("notify.btn.referral", "x:referral")),
        ),
        carryover::TEMPLATE_APPROVED => {
            let service = param(params, "service")?;
            let term = term_param(params)?;
            let mut lines = vec![t(
                "notify.carryover_approved",
                &[("service", Html(&service)), ("term", Html(&term))],
            )];
            if let Some(comment) = param(params, "answer") {
                lines.push(t("notify.carryover_note", &[("comment", Html(&comment))]));
            }
            (
                lines
                    .into_iter()
                    .filter(|line| !line.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
                None,
            )
        }
        carryover::TEMPLATE_REJECTED => (
            t(
                "notify.carryover_rejected",
                &[
                    ("service", Html(&param(params, "service")?)),
                    ("comment", Html(&param(params, "answer")?)),
                ],
            ),
            None,
        ),
        _ => (param(params, "text")?, None),
    };
    let text = match burn_note(content, template, params, offset) {
        Some(note) => format!("{text}\n\n{note}"),
        None => text,
    };
    Some(Rendered {
        text,
        keyboard: keyboard(content, button),
    })
}

fn burn_moment(params: &serde_json::Value, offset: FixedOffset) -> Option<(String, String)> {
    let at = DateTime::parse_from_rfc3339(params.get("burn_at")?.as_str()?)
        .ok()?
        .with_timezone(&Utc);
    let bytes = params
        .get("leftover_bytes")?
        .as_u64()
        .filter(|bytes| *bytes > 0)?;
    Some((
        sn_services::renewal_rules::moment(at, offset, lang::current()),
        text::traffic(bytes),
    ))
}

fn burn_note(
    content: &Content,
    template: &str,
    params: &serde_json::Value,
    offset: FixedOffset,
) -> Option<String> {
    if template != templates::AUTORENEW_FAILED {
        return None;
    }
    let (date, traffic) = burn_moment(params, offset)?;
    let key = if params["balance_off"].as_bool() == Some(true) {
        "notify.autorenew_pay_burn"
    } else {
        "notify.autorenew_burn"
    };
    Some(content.text(key, &[("date", Text(&date)), ("traffic", Text(&traffic))]))
}

pub struct NotifyHandler {
    api_base: String,
    send: crate::SendLimits,
    cache: Mutex<HashMap<String, Cached>>,
}

type Cached = (crate::telegram::Proxy, Arc<TelegramApi>);

const CACHED_BOTS: usize = 64;

fn waiting() -> JobResult {
    JobResult::Wait {
        after: sn_services::egress::WAIT,
        error: "прокси не отвечает, отправим, когда он заработает".into(),
    }
}

impl Default for NotifyHandler {
    fn default() -> Self {
        Self::new(&BotConfig::default())
    }
}

impl NotifyHandler {
    pub fn new(config: &BotConfig) -> Self {
        NotifyHandler {
            api_base: config.api_base.clone(),
            send: config.send,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn api(&self, token: &str, proxy: &crate::telegram::Proxy) -> Arc<TelegramApi> {
        let mut cache = match self.cache.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some((via, api)) = cache.get(token)
            && via == proxy
        {
            return api.clone();
        }
        if cache.len() >= CACHED_BOTS {
            cache.clear();
        }
        let api =
            Arc::new(TelegramApi::paced(&self.api_base, token, self.send, proxy.clone()).bulk());
        cache.insert(token.to_string(), (proxy.clone(), api.clone()));
        api
    }

    pub async fn deliver(
        &self,
        services: &Services,
        client_id: ClientId,
        template: &str,
        params: &serde_json::Value,
        attempt: u32,
    ) -> JobResult {
        let retry = |error: String| JobResult::Retry {
            after: retry_delay(attempt),
            error,
        };
        let mut conn = match services.store().conn().await {
            Ok(conn) => conn,
            Err(err) => return retry(err.to_string()),
        };
        let client = match conn.clients().get(client_id).await {
            Ok(client) => client,
            Err(StoreError::NotFound(_)) => return JobResult::Fail("клиент не найден".into()),
            Err(err) => return retry(err.to_string()),
        };
        let identities = match conn.clients().identities(client_id).await {
            Ok(identities) => identities,
            Err(err) => return retry(err.to_string()),
        };
        drop(conn);
        if template == templates::AUTORENEW_UPCOMING && params.get("subscription_id").is_some() {
            match services.autorenew().notice_current(client_id, params).await {
                Ok(true) if !client.is_blocked() => {}
                Ok(_) => return JobResult::Done,
                Err(err) => return retry(err.to_string()),
            }
        }
        if template == templates::RENEWAL_UPCOMING {
            match services
                .renewals()
                .upcoming_current(client_id, params)
                .await
            {
                Ok(true) if !client.is_blocked() => {}
                Ok(_) => return JobResult::Done,
                Err(err) => return retry(err.to_string()),
            }
        }
        let locale = services.locale_of(client.locale);
        recipient::scope(
            Recipient::of(&identities),
            lang::scope(
                locale,
                self.deliver_to(services, &client, &identities, template, params, attempt),
            ),
        )
        .await
    }

    async fn deliver_to(
        &self,
        services: &Services,
        client: &sn_domain::client::Client,
        identities: &[sn_domain::client::Identity],
        template: &str,
        params: &serde_json::Value,
        attempt: u32,
    ) -> JobResult {
        let client_id = client.id;
        let retry = |error: String| JobResult::Retry {
            after: retry_delay(attempt),
            error,
        };
        let origin = site::origin(template, params);
        let params = &match limited::known(services, client_id, template, params).await {
            Ok(params) => params,
            Err(err) => return retry(err.to_string()),
        };
        match with_referral_name(services, template, params).await {
            Ok(named) => {
                site::keep(
                    services,
                    client_id,
                    template,
                    named.as_ref().unwrap_or(params),
                    origin,
                )
                .await;
            }
            Err(err) => {
                tracing::warn!(client = %client_id, template, error = %err, "копия уведомления на сайт не записана");
            }
        }
        let chat = identities
            .iter()
            .find(|i| i.kind == IdentityKind::Telegram)
            .and_then(|i| i.value.parse::<i64>().ok())
            .filter(|_| {
                !client.bot_unreachable
                    && template != templates::TELEGRAM_LINKED
                    && template != templates::TELEGRAM_REMOVED
            });
        let Some(chat_id) = chat else {
            return match identities.iter().find(|i| i.takes_letters()) {
                Some(email) => mail_notice(services, &email.value, template, params, attempt).await,
                None if identities.is_empty() => {
                    guest_notice(services, client_id, template, params, attempt).await
                }
                None => {
                    tracing::debug!(client = %client_id, template, "клиенту не написать ни в Telegram, ни на почту");
                    JobResult::Done
                }
            };
        };
        let choice = match services.multi_bots().choose(client_id).await {
            Ok(Some(choice)) => choice,
            Ok(None) if services.multi_bot_active() => {
                return match identities.iter().find(|i| i.takes_letters()) {
                    Some(email) => {
                        mail_notice(services, &email.value, template, params, attempt).await
                    }
                    None => JobResult::Done,
                };
            }
            Ok(None) => return retry("токен бота не задан".into()),
            Err(err) => return retry(err.to_string()),
        };
        let token = choice.token;
        let proxy = services
            .egress()
            .proxy_for(sn_egress::Route::Telegram, None);
        let sent = if template == gram_wallet::TEMPLATE {
            let Some(payment) = params
                .get("payment_id")
                .and_then(serde_json::Value::as_str)
                .and_then(|raw| Uuid::parse_str(raw).ok())
            else {
                return JobResult::Fail("в задании нет счёта".into());
            };
            let widget = match gram_wallet::compose_for(services, payment).await {
                Ok(Some(widget)) => widget,
                Ok(None) => return JobResult::Done,
                Err(err) => return retry(err.to_string()),
            };
            self.api(&token, &proxy)
                .send_widget(chat_id, &widget)
                .await
                .map(|_| ())
        } else {
            let content = services.bot_content_in(lang::current());
            let settings = services.settings();
            let named = match with_referral_name(services, template, params).await {
                Ok(named) => named,
                Err(err) => return retry(err.to_string()),
            };
            let params = named.as_ref().unwrap_or(params);
            let offset = settings.remna_offset();
            let activated = canonical(template, params) == templates::SUBSCRIPTION_READY;
            let links = Install::app_links(services);
            let app = crate::ui::app_only(&links).filter(|_| !client.is_blocked());
            let ready = if activated {
                let key = ready_key(notice_date(params, offset).as_deref());
                let url_in_text = content.content.template(key).contains("{url}");
                crate::connect::ready(services, &content.content, client, params, url_in_text, app)
                    .await
            } else {
                Default::default()
            };
            let Some(mut rendered) = render_with_url(
                &content.content,
                template,
                params,
                offset,
                ready.url.as_deref(),
            ) else {
                return JobResult::Fail(format!("уведомление «{template}» без нужных параметров"));
            };
            if template == carryover::TEMPLATE_APPROVED && app.is_some() {
                rendered.keyboard = rendered.keyboard.push(crate::ui::button(
                    &content,
                    "notify.btn.subscription",
                    &[],
                    "subs",
                ));
            }
            rendered.keyboard = crate::ui::in_app(&links, rendered.keyboard);
            if template == templates::SUPPORT_REPLY
                && !client.is_blocked()
                && let Some(button) = ticket_button(&content.content, &settings, params)
            {
                rendered.keyboard = Keyboard::new()
                    .row(vec![button])
                    .rows(rendered.keyboard.inline_keyboard);
            }
            if let Some(button) = ready.button {
                rendered.keyboard = Keyboard::new()
                    .row(vec![button])
                    .rows(rendered.keyboard.inline_keyboard);
            }
            if activated && !client.is_blocked() {
                rendered.keyboard = rendered.keyboard.push(crate::ui::button(
                    &content,
                    "notify.btn.ready_menu",
                    &[],
                    "m",
                ));
            }
            if app.is_some() {
                rendered.keyboard = crate::ui::notice_in_app(&links, rendered.keyboard);
            }
            let files = if template == templates::SUPPORT_REPLY {
                crate::support_files::reply_files(params)
            } else {
                Vec::new()
            };
            if files.is_empty() {
                self.api(&token, &proxy)
                    .send_message(chat_id, &rendered.text, Some(&rendered.keyboard))
                    .await
                    .map(|_| ())
            } else {
                crate::support_files::send_reply(
                    services,
                    &self.api(&token, &proxy),
                    chat_id,
                    &rendered.text,
                    &rendered.keyboard,
                    &files,
                )
                .await
            }
        };
        match sent {
            Ok(()) => {
                also_mail(services, client_id, template, params, attempt).await;
                JobResult::Done
            }
            Err(err) if err.is_forbidden() || chat_missing(&err) => {
                match services
                    .multi_bots()
                    .unreachable(client_id, choice.bot_id)
                    .await
                {
                    Ok(true) => {
                        return JobResult::Retry {
                            after: chrono::Duration::seconds(5),
                            error: "клиент закрыл этого бота, отправим через другого".into(),
                        };
                    }
                    Ok(false) => {}
                    Err(store) => return retry(store.to_string()),
                }
                tracing::info!(client = %client_id, bot = choice.bot_id, "клиент закрыл бота, уведомления через него остановлены");
                JobResult::Done
            }
            Err(err) => match err.retry_after() {
                Some(seconds) => JobResult::Retry {
                    after: chrono::Duration::seconds(i64::try_from(seconds).unwrap_or(60)),
                    error: err.to_string(),
                },
                None if matches!(err, TelegramError::Transport(_))
                    && services.egress().down_for(sn_egress::Route::Telegram) =>
                {
                    waiting()
                }
                None if err.is_retryable() => retry(err.to_string()),
                None => JobResult::Fail(err.to_string()),
            },
        }
    }
}

fn reply_with_files(params: &serde_json::Value) -> Option<String> {
    let names: Vec<String> = params
        .get("files")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.get("name").and_then(serde_json::Value::as_str))
        .map(|name| match lang::current() {
            Locale::Ru => format!("[файл: {name}]"),
            _ => format!("[file: {name}]"),
        })
        .collect();
    let body = raw(params, "body").filter(|b| !b.trim().is_empty());
    if names.is_empty() {
        return body;
    }
    Some(body.into_iter().chain(names).collect::<Vec<_>>().join("\n"))
}

pub fn letter_of(
    template: &str,
    params: &serde_json::Value,
    offset: FixedOffset,
) -> Option<(LetterId, Values)> {
    let date = notice_date(params, offset);
    let balance_off = params
        .get("balance_off")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    let amount = || raw(params, "amount");
    Some(match template {
        templates::ORDER_FULFILLED
        | templates::SUBSCRIPTION_READY
        | templates::SUBSCRIPTION_RENEWED => {
            let id = if canonical(template, params) == templates::SUBSCRIPTION_RENEWED {
                LetterId::SubscriptionRenewed
            } else {
                LetterId::SubscriptionReady
            };
            (
                id,
                Values::new()
                    .maybe("date", date)
                    .maybe("tariff", raw(params, "tariff")),
            )
        }
        templates::TOPUP_DONE => (
            LetterId::TopupDone,
            Values::new()
                .maybe("amount", amount())
                .maybe("bonus", exact(params, "bonus"))
                .maybe("total", exact(params, "total")),
        ),
        templates::PAYMENT_CREDITED | templates::REPEAT_CREDITED => (
            LetterId::PaymentCredited,
            Values::new()
                .maybe("amount", amount())
                .maybe("details", raw_text(params)),
        ),
        templates::PAYMENT_REVIEW | templates::REPEAT_REVIEW => (
            LetterId::PaymentReview,
            Values::new()
                .maybe("amount", amount())
                .maybe("details", raw_text(params)),
        ),
        templates::REFUNDED_BLOCKED => (
            LetterId::PaymentRefunded,
            Values::new().maybe("amount", amount()),
        ),
        templates::STARS_REFUNDED => (
            LetterId::StarsRefunded,
            Values::new()
                .maybe("stars", raw_stars(params))
                .maybe("purchase", raw_label(params)),
        ),
        templates::AUTORENEW_AFTER_OFF => (
            LetterId::ChargedAfterOff,
            Values::new().maybe("amount", amount()).maybe("date", date),
        ),
        gifts::TEMPLATE_READY => (
            LetterId::GiftReady,
            Values::new()
                .maybe("tariff", raw(params, "tariff"))
                .maybe("term", raw_term(params))
                .maybe("code", raw(params, "code"))
                .maybe("link", raw(params, "bot_link"))
                .maybe("url", raw(params, "cabinet_link"))
                .maybe("date", date_param(params, "expire_at", offset)),
        ),
        gifts::TEMPLATE_REDEEMED => (
            LetterId::GiftRedeemed,
            Values::new()
                .maybe("code", raw(params, "code"))
                .maybe("tariff", raw(params, "tariff"))
                .maybe("term", raw_term(params)),
        ),
        templates::AUTORENEW_REMINDER if balance_off => {
            let (until, traffic) = burn_moment(params, offset).unzip();
            (
                LetterId::RenewalManual,
                Values::new()
                    .maybe("date", date)
                    .maybe("until", until)
                    .maybe("traffic", traffic),
            )
        }
        templates::AUTORENEW_REMINDER => {
            let (until, traffic) = burn_moment(params, offset).unzip();
            (
                LetterId::RenewalShort,
                Values::new()
                    .maybe("date", date)
                    .maybe("missing", raw(params, "missing"))
                    .maybe("amount", amount())
                    .maybe("until", until)
                    .maybe("traffic", traffic),
            )
        }
        templates::AUTORENEW_CHARGE_FAILED | templates::AUTORENEW_FAILED if balance_off => {
            (LetterId::RenewalManual, Values::new().maybe("date", date))
        }
        templates::AUTORENEW_CHARGE_FAILED | templates::AUTORENEW_FAILED => (
            LetterId::RenewalFailed,
            Values::new().maybe("date", date).maybe("amount", amount()),
        ),
        templates::AUTORENEW_TURNED_OFF | templates::AUTORENEW_DISABLED => {
            (LetterId::RenewalOff, Values::new().maybe("date", date))
        }
        templates::SUBSCRIPTION_GRACE => (
            LetterId::SubscriptionGrace,
            Values::new().maybe("date", date),
        ),
        templates::SUBSCRIPTION_GRACE_LIMITED => (
            LetterId::SubscriptionGraceLimited,
            Values::new().maybe("date", date),
        ),
        templates::SUBSCRIPTION_GRACE_ENDING => (
            LetterId::SubscriptionGraceEnding,
            Values::new().maybe("date", date),
        ),
        templates::SUBSCRIPTION_GRACE_EXHAUSTED => {
            (LetterId::SubscriptionGraceExhausted, Values::new())
        }
        templates::RENEWAL_UPCOMING => (
            LetterId::RenewalUpcoming,
            Values::new()
                .maybe("date", date)
                .maybe("amount", amount())
                .maybe(
                    "provider",
                    raw(params, "provider_title").or_else(|| raw(params, "provider")),
                ),
        ),
        templates::RENEWAL_PAST_DUE => (
            LetterId::RenewalPastDue,
            Values::new()
                .maybe("date", date)
                .maybe("amount", amount())
                .maybe(
                    "provider",
                    raw(params, "provider_title").or_else(|| raw(params, "provider")),
                ),
        ),
        templates::RENEWAL_CANCELLED => (
            LetterId::RenewalCancelled,
            Values::new().maybe("date", date).maybe(
                "provider",
                raw(params, "provider_title").or_else(|| raw(params, "provider")),
            ),
        ),
        templates::SUPPORT_REPLY => (
            LetterId::SupportReply,
            Values::new()
                .maybe(
                    "ticket",
                    params
                        .get("ticket_id")
                        .and_then(serde_json::Value::as_i64)
                        .filter(|id| *id > 0)
                        .map(|id| id.to_string()),
                )
                .maybe("reply", reply_with_files(params)),
        ),
        oauth::TEMPLATE_UNLINKED => (LetterId::LoginsUnlinked, Values::new()),
        oauth::TEMPLATE_PASSWORD_ISSUED => (LetterId::PasswordIssued, Values::new()),
        oauth::TEMPLATE_LINKED | templates::TELEGRAM_LINKED | templates::TELEGRAM_SET => (
            LetterId::LoginLinked,
            Values::new()
                .maybe("provider", raw(params, "provider"))
                .maybe("account", raw(params, "account")),
        ),
        templates::TELEGRAM_REMOVED => (
            LetterId::LoginUnlinked,
            Values::new()
                .maybe("provider", raw(params, "provider"))
                .maybe("account", raw(params, "account")),
        ),
        limits::TEMPLATE_WARNING | limits::TEMPLATE_RESTRICTED => {
            let (when, per) = limits_period(params)?;
            let values = limited::values(params)
                .with("when", when)
                .with("per", per)
                .maybe("used", raw_bytes(params, "used_bytes", "used"))
                .maybe("limit", raw_bytes(params, "limit_bytes", "limit"));
            if template == limits::TEMPLATE_RESTRICTED {
                (
                    LetterId::TrafficRestricted,
                    values.maybe("until", raw_until(params, offset)),
                )
            } else {
                (LetterId::TrafficWarning, values)
            }
        }
        limits::TEMPLATE_LIFTED => (LetterId::TrafficLifted, limited::values(params)),
        quotas::TEMPLATE_WARNING | quotas::TEMPLATE_CUT | quotas::TEMPLATE_EARLY => (
            match template {
                quotas::TEMPLATE_CUT => LetterId::NodeQuotaCut,
                quotas::TEMPLATE_EARLY => LetterId::NodeQuotaEarly,
                _ => LetterId::NodeQuotaWarning,
            },
            limited::values(params)
                .with("title", quota_title(params)?)
                .with("per", quota_per(params)?)
                .maybe("used", raw_bytes(params, "used_bytes", "used"))
                .maybe("limit", raw_bytes(params, "limit_bytes", "limit"))
                .maybe("left", raw_bytes(params, "left_bytes", "left"))
                .maybe("until", raw_until(params, offset)),
        ),
        quotas::TEMPLATE_BACK => (
            LetterId::NodeQuotaBack,
            limited::values(params).with("title", quota_title(params)?),
        ),
        torrents::TEMPLATE_WARNING => (LetterId::TorrentWarning, limited::values(params)),
        torrents::TEMPLATE_RESTRICTED => (
            LetterId::TorrentRestricted,
            limited::values(params).maybe("until", raw_until(params, offset)),
        ),
        torrents::TEMPLATE_LIFTED => (LetterId::TorrentLifted, limited::values(params)),
        sharing::TEMPLATE_WARNING => (LetterId::SharingWarning, Values::new()),
        sharing::TEMPLATE_SUSPENDED => (
            LetterId::SharingSuspended,
            Values::new().maybe("until", raw_until(params, offset)),
        ),
        sharing::TEMPLATE_RESUMED => (LetterId::SharingResumed, Values::new()),
        carryover::TEMPLATE_APPROVED => (
            LetterId::CarryoverApproved,
            Values::new()
                .maybe("service", raw(params, "service"))
                .maybe("term", raw_term(params))
                .maybe("comment", raw(params, "answer")),
        ),
        carryover::TEMPLATE_REJECTED => (
            LetterId::CarryoverRejected,
            Values::new()
                .maybe("service", raw(params, "service"))
                .maybe("comment", raw(params, "answer")),
        ),
        templates::SUBSCRIPTION_LINK => (
            LetterId::SubscriptionLink,
            Values::new().maybe("url", raw(params, "url")),
        ),
        _ => return None,
    })
}

fn addressed(values: Values, email: &str) -> Values {
    [recipient::ID, recipient::USER]
        .into_iter()
        .fold(values, |values, name| {
            let known = recipient::value(name).filter(|value| !value.trim().is_empty());
            values.with(name, known.unwrap_or_else(|| email.to_string()))
        })
}

fn renewed(settings: &CoreSettings, params: &serde_json::Value) -> Option<String> {
    params
        .get("subscription_id")
        .and_then(serde_json::Value::as_i64)
        .filter(|id| *id > 0 && settings.asks_to_renew())
        .map(|id| id.to_string())
}

async fn guest_notice(
    services: &Services,
    client_id: ClientId,
    template: &str,
    params: &serde_json::Value,
    attempt: u32,
) -> JobResult {
    if template == templates::REFUNDED_BLOCKED {
        return JobResult::Done;
    }
    let found = async {
        let email = {
            let mut conn = services.store().conn().await?;
            conn.guest_purchases().delivery_email(client_id).await?
        };
        let Some(email) = email else {
            return Ok(None);
        };
        let link = services.guest_buy().reminder_link(client_id).await?;
        Ok::<_, ServiceError>(Some((email, link)))
    }
    .await;
    match found {
        Ok(Some((email, link))) => {
            mail_notice_to(services, &email, template, params, attempt, link).await
        }
        Ok(None) => JobResult::Done,
        Err(err) => JobResult::Retry {
            after: retry_delay(attempt),
            error: err.to_string(),
        },
    }
}

async fn mail_notice(
    services: &Services,
    email: &str,
    template: &str,
    params: &serde_json::Value,
    attempt: u32,
) -> JobResult {
    mail_notice_to(services, email, template, params, attempt, None).await
}

async fn mail_notice_to(
    services: &Services,
    email: &str,
    template: &str,
    params: &serde_json::Value,
    attempt: u32,
    link: Option<String>,
) -> JobResult {
    let mail = services.mail();
    let Some(letters) = mail.letters() else {
        return JobResult::Done;
    };
    let settings = services.settings();
    let Some((id, values)) = letter_of(template, params, settings.remna_offset()) else {
        return JobResult::Done;
    };
    if !letters.allows(id.spec().group) {
        return JobResult::Done;
    }
    let values = values
        .maybe(RENEWED, renewed(&settings, params))
        .maybe(MAIN_LINK, link);
    let own = match template {
        limits::TEMPLATE_WARNING
        | limits::TEMPLATE_RESTRICTED
        | quotas::TEMPLATE_WARNING
        | quotas::TEMPLATE_CUT
        | quotas::TEMPLATE_EARLY => raw_text(params),
        _ => None,
    };
    let values = match own {
        Some(_) => addressed(values, email),
        None => values,
    };
    let letter = match services.letters().letter_with(id, email, values, own).await {
        Ok(Some(letter)) => letter,
        Ok(None) => {
            return JobResult::Fail(format!(
                "письмо «{}» по уведомлению «{template}» без нужных данных",
                id.spec().title
            ));
        }
        Err(err) => {
            return JobResult::Retry {
                after: retry_delay(attempt),
                error: err.to_string(),
            };
        }
    };
    match mail.deliver(&letter).await {
        Ok(()) => JobResult::Done,
        Err(Undelivered::Off(_) | Undelivered::Failed(_))
            if services.egress().down_for(sn_egress::Route::Mail) && mail.via_resend() =>
        {
            waiting()
        }
        Err(Undelivered::Off(_)) => JobResult::Done,
        Err(Undelivered::Address(reason)) => {
            tracing::info!(template, reason = %reason, "письмо клиенту не отправлено: адрес не принят");
            JobResult::Done
        }
        Err(Undelivered::Limited(wait)) => JobResult::Retry {
            after: chrono::Duration::from_std(wait)
                .unwrap_or_else(|_| chrono::Duration::seconds(60)),
            error: "почтовый сервис просит подождать".into(),
        },
        Err(Undelivered::Failed(error)) => JobResult::Retry {
            after: retry_delay(attempt),
            error,
        },
    }
}

async fn also_mail(
    services: &Services,
    client_id: ClientId,
    template: &str,
    params: &serde_json::Value,
    attempt: u32,
) {
    if params.get("also_mail").and_then(serde_json::Value::as_bool) != Some(true) {
        return;
    }
    let email = match services.store().conn().await {
        Ok(mut conn) => match conn.clients().identities(client_id).await {
            Ok(identities) => identities
                .into_iter()
                .find(|i| i.takes_letters())
                .map(|i| i.value),
            Err(err) => {
                tracing::warn!(client = %client_id, error = %err, "почта клиента для копии уведомления не прочитана");
                None
            }
        },
        Err(err) => {
            tracing::warn!(client = %client_id, error = %err, "почта клиента для копии уведомления не прочитана");
            None
        }
    };
    let Some(email) = email else {
        return;
    };
    if let JobResult::Retry { error, .. } | JobResult::Fail(error) =
        mail_notice(services, &email, template, params, attempt).await
    {
        tracing::warn!(client = %client_id, template, error = %error, "копия уведомления на почту не отправлена");
    }
}

fn chat_missing(err: &TelegramError) -> bool {
    matches!(err, TelegramError::Api { code: 400, description, .. } if description.contains("chat not found"))
}

#[async_trait]
impl JobHandler for NotifyHandler {
    async fn handle(&self, services: &Services, payload: &JobPayload, attempt: u32) -> JobResult {
        match payload {
            JobPayload::Notify {
                client_id,
                template,
                params,
            } => {
                self.deliver(services, *client_id, template, params, attempt)
                    .await
            }
            other => CoreHandlers.handle(services, other, attempt).await,
        }
    }
}
