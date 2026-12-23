#[cfg(test)]
mod first_tests;
pub mod friend_discount;
#[cfg(test)]
mod gift_tests;
pub mod invited;
#[cfg(test)]
mod invited_tests;
mod numbers;
pub mod rewards;
mod routes;
mod store;
pub mod terms;
#[cfg(test)]
mod tests;
pub mod welcome;

use crate::catalog::{
    antibot, config_flag, db_now, installation_currency, module_config, start_param,
};
use crate::context::{BalanceChange, ModuleContext, Notification};
use crate::error::ModuleError;
use crate::module::{BotEntry, Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use serde::{Deserialize, Serialize};
use sn_domain::bot_content::{REFERRAL_CREDIT, REFERRAL_LEVEL1, REFERRAL_LEVEL2};
use sn_domain::client::Locale;
use sn_domain::events::DomainEvent;
use sn_domain::ids::{AdminId, ClientId, PaymentId};
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::module::ModuleId;
use sn_domain::money::{Amount, Currency, Money, PayCurrency, parse_units};
use sn_domain::paging::PageRequest;
use sn_domain::payment::{PaymentStatus, ProviderId, providers};
use sn_domain::settings::{SettingField, keys};
use sn_domain::{format, lang};
use sn_store::{
    ActorKind, AuditEntry, Db, ReferralLevel, StoreError, Tx, audit_entity, referral_audit,
};
use std::sync::LazyLock;
use std::time::Duration;
use uuid::Uuid;

pub use friend_discount::{FriendDiscount, FriendView, InvitationOffer};
pub use rewards::{TEMPLATE_REWARD, TEMPLATE_REWARD_WAITING};
pub use store::{Transfer, Withdrawal, WithdrawalFilter, WithdrawalStatus};
pub use terms::{FirstPayments, FriendBonus, Gift, Model, Terms, gift_label};
pub use welcome::{TEMPLATE_WELCOME, TEMPLATE_WELCOME_DAYS, WelcomeOffer};

pub const BOT_ENTRY: &str = "referral";
pub const LEVELS: usize = 3;
pub const SETTLE_TASK: &str = "settle";
pub const TEMPLATE_CREDIT: &str = "referral_credit";
pub const TEMPLATE_JOINED: &str = "referral_joined";
pub const TEMPLATE_ADMIN_CREDIT: &str = "referral_admin_credit";
pub const TEMPLATE_WITHDRAWAL_PAID: &str = "referral_withdrawal_paid";
pub const TEMPLATE_WITHDRAWAL_REJECTED: &str = "referral_withdrawal_rejected";
const DEFAULT_LEVELS: [u8; LEVELS] = [30, 10, 10];
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_MIN_LEN: usize = 4;
pub const CODE_MAX_LEN: usize = 32;

pub const PAYOUT_METHODS_KEY: &str = "payout_methods";
pub const PAYOUT_METHODS_MAX: usize = 10;
pub const PAYOUT_ID_MAX: usize = 20;
pub const PAYOUT_TITLE_MAX: usize = 40;
pub const PAYOUT_HINT_MAX: usize = 120;
pub const DETAILS_MAX: usize = 200;
pub const CARD_RECIPIENT_KEY: &str = "card_recipient";
pub const NOTIFY_JOINED_KEY: &str = "notify_joined";
pub const BANK_MAX: usize = 60;
pub const RECIPIENT_MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReferralSettings {
    pub levels: [u8; LEVELS],
    pub withdraw_min: Option<Money>,
    pub withdrawals: bool,
    pub card_recipient: bool,
    pub payout_methods: Vec<PayoutMethod>,
}

fn percent_field(config: &ModuleConfig, key: &str, default: u8) -> Result<u8, String> {
    match config.get(key) {
        None | Some(serde_json::Value::Null) => Ok(default),
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => Ok(default),
        Some(_) => crate::catalog::config_number(config, key)
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| *n <= 100)
            .ok_or_else(|| format!("{key}: процент от 0 до 100")),
    }
}

fn money_value(value: Option<&serde_json::Value>, currency: Currency) -> Result<Option<Money>, ()> {
    let raw = match value {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(_) => return Err(()),
    };
    if raw.is_empty() {
        return Ok(None);
    }
    parse_units(&raw, PayCurrency::from(currency))
        .map(|minor| Some(Money::new(minor, currency)))
        .ok_or(())
}

fn money_field(
    config: &ModuleConfig,
    key: &str,
    currency: Currency,
) -> Result<Option<Money>, String> {
    money_value(config.get(key), currency).map_err(|()| format!("{key}: сумма указана неверно"))
}

fn base_settings(
    config: &ModuleConfig,
    currency: Currency,
) -> Result<([u8; LEVELS], Option<Money>, bool), String> {
    let levels = [
        percent_field(config, "level1_percent", DEFAULT_LEVELS[0])?,
        percent_field(config, "level2_percent", DEFAULT_LEVELS[1])?,
        percent_field(config, "level3_percent", DEFAULT_LEVELS[2])?,
    ];
    if levels.iter().map(|l| u32::from(*l)).sum::<u32>() > 100 {
        return Err("сумма процентов всех уровней больше 100".into());
    }
    Ok((
        levels,
        money_field(config, "withdraw_min", currency)?,
        config_flag(config, "withdrawals").unwrap_or(true),
    ))
}

fn card_recipient(config: &ModuleConfig) -> bool {
    config_flag(config, CARD_RECIPIENT_KEY).unwrap_or(false)
}

impl ReferralSettings {
    pub fn parse(config: &ModuleConfig, currency: Currency) -> Result<Self, String> {
        let (levels, withdraw_min, withdrawals) = base_settings(config, currency)?;
        let payout_methods = payout_methods(config, currency)?;
        if withdrawals && !payout_methods.iter().any(|m| m.enabled) {
            return Err(
                "заявки на вывод принимаются, а все способы вывода выключены: включите хотя бы один способ или выключите приём заявок"
                    .into(),
            );
        }
        Ok(ReferralSettings {
            levels,
            withdraw_min,
            withdrawals,
            card_recipient: card_recipient(config),
            payout_methods,
        })
    }

    pub fn lenient(config: &ModuleConfig, currency: Currency) -> Self {
        let (levels, withdraw_min, withdrawals) = base_settings(config, currency)
            .unwrap_or_else(|reason| {
                tracing::warn!(%reason, "настройки рефералов не разобраны, взяты значения по умолчанию");
                (DEFAULT_LEVELS, None, true)
            });
        let payout_methods = payout_methods(config, currency).unwrap_or_else(|reason| {
            tracing::warn!(%reason, "способы вывода не разобраны, взяты встроенные");
            PayoutMethod::builtin()
        });
        ReferralSettings {
            levels,
            withdraw_min,
            withdrawals,
            card_recipient: card_recipient(config),
            payout_methods,
        }
    }

    pub fn asks_recipient(&self, method: &PayoutMethod) -> bool {
        self.card_recipient && method.check == DetailsCheck::Card
    }

    pub fn minimum_for(&self, method: &PayoutMethod) -> Option<Money> {
        method.min.or(self.withdraw_min)
    }

    pub fn payout_method(&self, id: &str) -> Option<&PayoutMethod> {
        self.payout_methods.iter().find(|m| m.enabled && m.id == id)
    }

    pub fn payout_options(&self) -> Vec<PayoutOption> {
        self.payout_methods
            .iter()
            .filter(|m| m.enabled)
            .map(|m| PayoutOption {
                id: m.id.clone(),
                title: m.title.clone(),
                hint: m.hint.clone(),
                min: self.minimum_for(m),
                recipient: self.asks_recipient(m),
            })
            .collect()
    }
}

async fn settings(db: &mut impl Db, currency: Currency) -> Result<ReferralSettings, StoreError> {
    let config = module_config(db, ModuleId::Referral).await?;
    Ok(ReferralSettings::lenient(&config, currency))
}

pub fn clean_code(raw: &str) -> Option<String> {
    let code = raw.trim().replace(['-', '_'], "").to_ascii_uppercase();
    ((CODE_MIN_LEN..=CODE_MAX_LEN).contains(&code.len())
        && code.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some(code)
}

pub fn generate_code() -> String {
    Uuid::new_v4()
        .as_bytes()
        .iter()
        .take(8)
        .map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char)
        .collect()
}

pub fn invite_link(bot_username: &str, code: &str) -> String {
    format!(
        "https://t.me/{}?start=ref_{code}",
        bot_username.trim_start_matches('@')
    )
}

pub fn earns_referral(provider: &ProviderId, amount: Amount) -> bool {
    !provider.is_internal() && provider.as_str() != providers::STARS && amount.as_money().is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailsCheck {
    Phone,
    Card,
    Trc20,
    Text,
}

impl DetailsCheck {
    pub const ALL: [DetailsCheck; 4] = [
        DetailsCheck::Phone,
        DetailsCheck::Card,
        DetailsCheck::Trc20,
        DetailsCheck::Text,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            DetailsCheck::Phone => "phone",
            DetailsCheck::Card => "card",
            DetailsCheck::Trc20 => "trc20",
            DetailsCheck::Text => "text",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value)
    }

    pub fn normalize(self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.chars().count() > DETAILS_MAX {
            return None;
        }
        let spaced = || trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        match self {
            DetailsCheck::Phone => {
                let digits = trimmed.chars().filter(char::is_ascii_digit).count();
                (10..=15).contains(&digits).then(spaced)
            }
            DetailsCheck::Card => {
                let digits: String = trimmed
                    .chars()
                    .filter(|c| !matches!(c, ' ' | '-'))
                    .collect();
                ((13..=19).contains(&digits.len()) && luhn(&digits)).then_some(digits)
            }
            DetailsCheck::Trc20 => {
                let valid = trimmed.len() == 34
                    && trimmed.starts_with('T')
                    && trimmed.bytes().all(|b| {
                        b.is_ascii_alphanumeric() && !matches!(b, b'0' | b'O' | b'I' | b'l')
                    });
                valid.then(|| trimmed.to_string())
            }
            DetailsCheck::Text => Some(spaced()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PayoutMethod {
    pub id: String,
    pub title: String,
    pub hint: String,
    pub check: DetailsCheck,
    pub min: Option<Money>,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PayoutOption {
    pub id: String,
    pub title: String,
    pub hint: String,
    pub min: Option<Money>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recipient: bool,
}

pub fn clean_bank(raw: &str) -> Option<String> {
    clean_line(raw, BANK_MAX)
}

pub fn clean_recipient(raw: &str) -> Option<String> {
    clean_line(raw, RECIPIENT_MAX)
}

fn clean_line(raw: &str, max: usize) -> Option<String> {
    let line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = line.chars().count();
    ((2..=max).contains(&length)
        && line.chars().any(char::is_alphabetic)
        && !line.chars().any(char::is_control)
        && line.chars().filter(char::is_ascii_digit).count() < CARD_DIGITS_MIN)
        .then_some(line)
}

const CARD_DIGITS_MIN: usize = 13;

const BUILTIN_METHODS: [(&str, &str, &str, DetailsCheck); 3] = [
    (
        "sbp",
        "СБП",
        "Номер телефона и банк, например: +7 900 123-45-67, Т-Банк",
        DetailsCheck::Phone,
    ),
    (
        "card",
        "Банковская карта",
        "Номер карты, 16 цифр",
        DetailsCheck::Card,
    ),
    (
        "usdt_trc20",
        "USDT (TRC20)",
        "Адрес кошелька TRC20, начинается с T",
        DetailsCheck::Trc20,
    ),
];

static BUILTIN_CONFIG: LazyLock<String> = LazyLock::new(|| {
    let methods: Vec<serde_json::Value> = BUILTIN_METHODS
        .iter()
        .map(|(id, title, hint, check)| {
            serde_json::json!({
                "id": id,
                "title": title,
                "hint": hint,
                "check": check.as_str(),
                "min": null,
                "enabled": true,
            })
        })
        .collect();
    serde_json::Value::Array(methods).to_string()
});

pub fn builtin_title(id: &str) -> Option<&'static str> {
    BUILTIN_METHODS
        .iter()
        .find(|(code, ..)| *code == id)
        .map(|(_, title, ..)| *title)
}

pub fn payout_title(id: &str, stored: Option<&str>) -> String {
    stored
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| builtin_title(id))
        .unwrap_or(id)
        .to_string()
}

pub fn valid_payout_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= PAYOUT_ID_MAX
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl PayoutMethod {
    pub fn builtin() -> Vec<PayoutMethod> {
        BUILTIN_METHODS
            .iter()
            .map(|(id, title, hint, check)| PayoutMethod {
                id: (*id).to_string(),
                title: (*title).to_string(),
                hint: (*hint).to_string(),
                check: *check,
                min: None,
                enabled: true,
            })
            .collect()
    }

    pub fn normalize_details(&self, raw: &str) -> Option<String> {
        self.check.normalize(raw)
    }
}

fn method_text(map: &serde_json::Map<String, serde_json::Value>, key: &str) -> Result<String, ()> {
    match map.get(key) {
        None | Some(serde_json::Value::Null) => Ok(String::new()),
        Some(serde_json::Value::String(s)) => Ok(s.trim().to_string()),
        Some(_) => Err(()),
    }
}

fn payout_method(
    item: &serde_json::Value,
    n: usize,
    currency: Currency,
) -> Result<PayoutMethod, String> {
    let serde_json::Value::Object(map) = item else {
        return Err(format!("способ вывода №{n} указан неверно"));
    };
    let id = method_text(map, "id").unwrap_or_default();
    if !valid_payout_id(&id) {
        return Err(format!(
            "способ вывода №{n}: код — строчная латиница, цифры и _, до {PAYOUT_ID_MAX} символов"
        ));
    }
    let title = method_text(map, "title").unwrap_or_default();
    if !(1..=PAYOUT_TITLE_MAX).contains(&title.chars().count()) {
        return Err(format!(
            "способ вывода №{n}: название от 1 до {PAYOUT_TITLE_MAX} символов"
        ));
    }
    let hint = method_text(map, "hint")
        .ok()
        .filter(|h| h.chars().count() <= PAYOUT_HINT_MAX)
        .ok_or_else(|| {
            format!("способ вывода «{title}»: подсказка не длиннее {PAYOUT_HINT_MAX} символов")
        })?;
    let check = map
        .get("check")
        .and_then(serde_json::Value::as_str)
        .and_then(|c| DetailsCheck::parse(c.trim()))
        .ok_or_else(|| {
            format!("способ вывода «{title}»: проверка реквизитов — phone, card, trc20 или text")
        })?;
    let min = money_value(map.get("min"), currency)
        .map_err(|()| format!("способ вывода «{title}»: минимум указан неверно"))?;
    let enabled = match map.get("enabled") {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::Bool(on)) => *on,
        Some(_) => return Err(format!("способ вывода «{title}»: включён — да или нет")),
    };
    Ok(PayoutMethod {
        id,
        title,
        hint,
        check,
        min,
        enabled,
    })
}

fn payout_methods(config: &ModuleConfig, currency: Currency) -> Result<Vec<PayoutMethod>, String> {
    let items = match config.get(PAYOUT_METHODS_KEY) {
        None | Some(serde_json::Value::Null) => return Ok(PayoutMethod::builtin()),
        Some(serde_json::Value::Array(items)) => items,
        Some(_) => return Err("способы вывода: ожидается список".into()),
    };
    if items.len() > PAYOUT_METHODS_MAX {
        return Err(format!("способов вывода не больше {PAYOUT_METHODS_MAX}"));
    }
    let mut methods: Vec<PayoutMethod> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let method = payout_method(item, index + 1, currency)?;
        if methods.iter().any(|m| m.id == method.id) {
            return Err(format!(
                "код «{}» стоит у двух способов вывода, коды должны быть разными",
                method.id
            ));
        }
        methods.push(method);
    }
    Ok(methods)
}

pub fn luhn(digits: &str) -> bool {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 1 {
                let doubled = d * 2;
                if doubled > 9 { doubled - 9 } else { doubled }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ReferralRejection {
    WithdrawalsOff,
    MethodUnavailable,
    BadAmount,
    BelowMinimum { min: Money },
    NotEnough { balance: Money },
    BadDetails,
    NeedBank,
    NeedRecipient,
    AlreadyDecided,
    NeedComment,
    NothingToTransfer,
    Blocked,
}

impl ReferralRejection {
    pub const fn code(self) -> &'static str {
        match self {
            ReferralRejection::WithdrawalsOff => "referral.withdrawals_off",
            ReferralRejection::MethodUnavailable => "referral.method_unavailable",
            ReferralRejection::BadAmount => "referral.bad_amount",
            ReferralRejection::BelowMinimum { .. } => "referral.below_minimum",
            ReferralRejection::NotEnough { .. } => "referral.not_enough",
            ReferralRejection::BadDetails => "referral.bad_details",
            ReferralRejection::NeedBank => "referral.need_bank",
            ReferralRejection::NeedRecipient => "referral.need_recipient",
            ReferralRejection::AlreadyDecided => "referral.already_decided",
            ReferralRejection::NeedComment => "referral.need_comment",
            ReferralRejection::NothingToTransfer => "referral.nothing_to_transfer",
            ReferralRejection::Blocked => "referral.blocked",
        }
    }

    pub fn message(self) -> String {
        let locale = lang::current();
        if locale == Locale::En {
            return match self {
                ReferralRejection::WithdrawalsOff => "Withdrawals aren't accepted right now".into(),
                ReferralRejection::MethodUnavailable => {
                    "This withdrawal method isn't available right now, choose another one".into()
                }
                ReferralRejection::BadAmount => "The amount looks wrong".into(),
                ReferralRejection::BelowMinimum { min } => format!(
                    "The minimum withdrawal is {}",
                    format::money_exact_in(min, locale)
                ),
                ReferralRejection::NotEnough { balance } => format!(
                    "Your referral balance is {}, that's not enough",
                    format::money_exact_in(balance, locale)
                ),
                ReferralRejection::BadDetails => "The payout details look wrong".into(),
                ReferralRejection::NeedBank => "Enter the name of the bank".into(),
                ReferralRejection::NeedRecipient => "Enter the recipient's name".into(),
                ReferralRejection::AlreadyDecided => {
                    "This request has already been processed".into()
                }
                ReferralRejection::NeedComment => "Give a reason for declining".into(),
                ReferralRejection::NothingToTransfer => {
                    "There's nothing to transfer: your referral balance is empty".into()
                }
                ReferralRejection::Blocked => "Your account is blocked".into(),
            };
        }
        match self {
            ReferralRejection::WithdrawalsOff => "Вывод сейчас не принимается".into(),
            ReferralRejection::MethodUnavailable => {
                "Этот способ вывода сейчас недоступен, выберите другой".into()
            }
            ReferralRejection::BadAmount => "Сумма указана неверно".into(),
            ReferralRejection::BelowMinimum { min } => {
                format!("Минимальная сумма вывода — {}", format::money_exact(min))
            }
            ReferralRejection::NotEnough { balance } => format!(
                "На реферальном балансе {}, этого не хватает",
                format::money_exact(balance)
            ),
            ReferralRejection::BadDetails => "Реквизиты указаны неверно".into(),
            ReferralRejection::NeedBank => "Укажите название банка".into(),
            ReferralRejection::NeedRecipient => "Укажите имя получателя".into(),
            ReferralRejection::AlreadyDecided => "Заявка уже обработана".into(),
            ReferralRejection::NeedComment => "Укажите причину отказа".into(),
            ReferralRejection::NothingToTransfer => {
                "Переводить нечего: реферальный баланс пуст".into()
            }
            ReferralRejection::Blocked => "Аккаунт заблокирован".into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReferralError {
    #[error("{}", .0.message())]
    Rejected(ReferralRejection),
    #[error(transparent)]
    Module(#[from] ModuleError),
}

impl From<StoreError> for ReferralError {
    fn from(err: StoreError) -> Self {
        ReferralError::Module(ModuleError::Store(err))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReferralOverview {
    pub code: String,
    pub bot_link: Option<String>,
    pub invited: u32,
    pub earned: Money,
    pub balance: Money,
    pub levels: [u8; LEVELS],
    pub withdraw_min: Option<Money>,
    pub withdrawals_enabled: bool,
    pub payout_methods: Vec<PayoutOption>,
    pub withdrawals: Vec<Withdrawal>,
    pub transferred: Money,
    pub transfers: Vec<Transfer>,
    pub model: Model,
    pub gift: Option<GiftOverview>,
    pub first: Option<FirstPayments>,
    pub friend: Option<FriendBonus>,
    pub welcome: Option<WelcomeOffer>,
    pub friend_discount: Option<FriendView>,
    pub invitation: Option<InvitationOffer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GiftOverview {
    pub kind: &'static str,
    pub days: u32,
    pub plan: Option<String>,
    pub skip_promo: bool,
    pub received: u32,
    pub waiting: u32,
}

impl GiftOverview {
    pub fn label(&self) -> String {
        gift_label(self.plan.as_deref(), self.days)
    }
}

async fn gift_overview(db: &mut impl Db, terms: &Terms) -> Result<GiftOverview, ModuleError> {
    let mut gift = terms.gift.clone();
    terms::refresh_name(db, &mut gift).await?;
    Ok(GiftOverview {
        kind: gift.kind(),
        days: gift.days(),
        plan: gift.plan().map(str::to_string),
        skip_promo: terms.skip_promo,
        received: 0,
        waiting: 0,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BonusTerms {
    pub first: Option<FirstPayments>,
    pub friend: Option<FriendBonus>,
}

pub async fn bonus_terms(ctx: &ModuleContext) -> Result<BonusTerms, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let terms = terms::current(&mut conn).await?;
    Ok(BonusTerms {
        first: first_for(&terms, None),
        friend: terms.friend,
    })
}

pub async fn gift_terms(ctx: &ModuleContext) -> Result<Option<GiftOverview>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let terms = terms::current(&mut conn).await?;
    match terms.model {
        Model::Percent => Ok(None),
        Model::Gift => gift_overview(&mut conn, &terms).await.map(Some),
    }
}

pub async fn ensure_code(db: &mut impl Db, client_id: ClientId) -> Result<String, StoreError> {
    if let Some(code) = store::code_of(db, client_id).await? {
        return Ok(code);
    }
    for _ in 0..8 {
        if let Some(code) = store::insert_code(db, client_id, &generate_code()).await? {
            return Ok(code);
        }
        if let Some(code) = store::code_of(db, client_id).await? {
            return Ok(code);
        }
    }
    Err(StoreError::Conflict {
        constraint: Some("referral_codes_code_key".into()),
        message: "не удалось подобрать свободный реферальный код".into(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PersonalPercent {
    pub personal: Option<u8>,
    pub general: u8,
}

fn first_for(terms: &Terms, personal: Option<u8>) -> Option<FirstPayments> {
    terms
        .first
        .filter(|_| terms.model == Model::Percent && personal.is_none())
}

pub async fn percent_of(
    db: &mut impl Db,
    client_id: ClientId,
) -> Result<Option<PersonalPercent>, StoreError> {
    if terms::current(db).await?.model != Model::Percent {
        return Ok(None);
    }
    let currency = installation_currency(db).await?;
    Ok(Some(PersonalPercent {
        personal: store::personal_percent(db, client_id).await?,
        general: settings(db, currency).await?.levels[0],
    }))
}

pub async fn set_percent(
    ctx: &ModuleContext,
    client_id: ClientId,
    percent: Option<u8>,
    admin_id: AdminId,
) -> Result<Option<store::Referrer>, StoreError> {
    let mut tx = ctx.store.begin().await?;
    tx.clients().get(client_id).await?;
    ensure_code(&mut tx, client_id).await?;
    change_percent(&mut tx, client_id, percent, admin_id).await?;
    tx.commit().await?;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let offset = ctx.core.core_settings().remna_offset();
    store::referrer(&mut conn, client_id, currency, offset).await
}

async fn change_percent(
    tx: &mut Tx,
    client_id: ClientId,
    percent: Option<u8>,
    admin_id: AdminId,
) -> Result<(), StoreError> {
    let before = store::replace_percent(tx, client_id, percent).await?;
    if before != percent {
        tx.audit()
            .record(&AuditEntry {
                actor_kind: ActorKind::Admin,
                actor_id: Some(admin_id.0),
                action: referral_audit::PERCENT_CHANGED.into(),
                entity_kind: Some(audit_entity::CLIENT.into()),
                entity_id: Some(client_id.0),
                details: serde_json::json!({ "from": before, "to": percent }),
                ip: None,
            })
            .await?;
    }
    Ok(())
}

pub async fn bot_invite(db: &mut impl Db, code: &str) -> Result<Option<String>, StoreError> {
    Ok(db
        .settings()
        .get(keys::BOT_USERNAME)
        .await?
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|u| !u.trim().is_empty())
        .map(|username| invite_link(&username, code)))
}

pub async fn overview(
    ctx: &ModuleContext,
    client_id: ClientId,
) -> Result<ReferralOverview, ModuleError> {
    friend_discount::finish_joining(ctx, client_id).await?;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let settings = settings(&mut conn, currency).await?;
    let code = ensure_code(&mut conn, client_id).await?;
    let personal = store::personal_percent(&mut conn, client_id).await?;
    let bot_link = bot_invite(&mut conn, &code).await?;
    let invited = store::invited_count(&mut conn, client_id).await?;
    let earned = store::earned(&mut conn, client_id, currency).await?;
    let balance = conn
        .ledger()
        .balance(client_id, Wallet::Referral, currency)
        .await?;
    let withdrawals = store::client_withdrawals(&mut conn, client_id, 10).await?;
    let transferred = store::transferred(&mut conn, client_id, currency).await?;
    let transfers = store::client_transfers(&mut conn, client_id, 10).await?;
    let mut levels = settings.levels;
    if let Some(personal) = personal {
        levels[0] = personal;
    }
    let payout_methods = settings.payout_options();
    let terms = terms::current(&mut conn).await?;
    let gift = match terms.model {
        Model::Percent => None,
        Model::Gift => {
            levels = [0; LEVELS];
            let mut gift = gift_overview(&mut conn, &terms).await?;
            let counts = rewards::counts(&mut conn, Some(client_id)).await?;
            gift.received = counts.issued;
            gift.waiting = counts.waiting + counts.failed;
            Some(gift)
        }
    };
    let now = db_now(&mut conn).await?;
    let offset = ctx.core.core_settings().remna_offset();
    let friend_discount = friend_discount::friend_discount(&mut conn, client_id)
        .await?
        .filter(|terms| terms.ends_at.is_none_or(|end| end > now))
        .map(|terms| terms.view(offset, now));
    let invitation = friend_discount::invitation(&mut conn, client_id, offset).await?;
    drop(conn);
    let welcome = welcome::offer(ctx, client_id).await?;
    Ok(ReferralOverview {
        friend_discount,
        invitation,
        code,
        bot_link,
        invited,
        earned,
        balance,
        levels,
        withdraw_min: settings.withdraw_min,
        withdrawals_enabled: settings.withdrawals && !payout_methods.is_empty(),
        payout_methods,
        withdrawals,
        transferred,
        transfers,
        first: first_for(&terms, personal),
        friend: terms.friend,
        welcome,
        model: terms.model,
        gift,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferralDetails {
    pub buyers: i64,
    pub withdrawn: Money,
    pub levels: [ReferralLevel; LEVELS],
}

impl ReferralOverview {
    pub fn smallest_withdrawal(&self) -> Option<Money> {
        smallest(&self.payout_methods)
    }
}

pub fn smallest(methods: &[PayoutOption]) -> Option<Money> {
    let mut least: Option<Money> = None;
    for method in methods {
        let min = method.min.filter(|min| min.minor > 0)?;
        if least.is_none_or(|known| min.minor < known.minor) {
            least = Some(min);
        }
    }
    least
}

pub async fn details(
    ctx: &ModuleContext,
    client_id: ClientId,
) -> Result<ReferralDetails, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let totals = conn.referrals().totals(client_id, currency).await?;
    let levels = conn.referrals().levels(client_id, currency).await?;
    Ok(ReferralDetails {
        buyers: totals.invited_paid,
        withdrawn: totals.withdrawn,
        levels,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReferralConditions {
    pub currency: Currency,
    pub levels: [u8; LEVELS],
    pub withdrawals: bool,
    pub minimum: Option<Money>,
    pub gift: Option<GiftOverview>,
    pub first: Option<FirstPayments>,
    pub friend: Option<FriendBonus>,
}

pub async fn conditions(ctx: &ModuleContext) -> Result<ReferralConditions, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let settings = settings(&mut conn, currency).await?;
    let terms = terms::current(&mut conn).await?;
    let methods = settings.payout_options();
    Ok(ReferralConditions {
        currency,
        levels: settings.levels,
        withdrawals: settings.withdrawals && !methods.is_empty(),
        minimum: smallest(&methods),
        first: first_for(&terms, None),
        friend: terms.friend,
        gift: match terms.model {
            Model::Percent => None,
            Model::Gift => Some(gift_overview(&mut conn, &terms).await?),
        },
    })
}

pub async fn payout_options(ctx: &ModuleContext) -> Result<Vec<PayoutOption>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let settings = settings(&mut conn, currency).await?;
    Ok(if settings.withdrawals {
        settings.payout_options()
    } else {
        Vec::new()
    })
}

pub async fn link_by_start_param(
    ctx: &ModuleContext,
    client_id: ClientId,
    start_param: &str,
) -> Result<bool, ModuleError> {
    let Some(code) = start_param::referral_code(start_param) else {
        return Ok(false);
    };
    let mut tx = ctx.store.begin().await?;
    let Some(referrer) = store::owner_of_code(&mut tx, &code).await? else {
        tx.commit().await?;
        return Ok(false);
    };
    if referrer == client_id {
        tx.commit().await?;
        return Ok(false);
    }
    let ancestors = store::ancestors(&mut tx, referrer, 16).await?;
    if ancestors.iter().any(|a| a.referrer_id == client_id) {
        tx.commit().await?;
        return Ok(false);
    }
    let linked = store::link(&mut tx, client_id, referrer).await?;
    let granted = linked && friend_discount::grant(&mut tx, referrer, client_id).await?;
    tx.commit().await?;
    if granted {
        friend_discount::check(ctx, client_id).await?;
    }
    Ok(linked)
}

fn joined_notice(config: &ModuleConfig) -> bool {
    config_flag(config, NOTIFY_JOINED_KEY).unwrap_or(false)
}

pub const fn credit_text_key(level: i64) -> &'static str {
    match level {
        1 => REFERRAL_LEVEL1,
        2 => REFERRAL_LEVEL2,
        _ => REFERRAL_CREDIT,
    }
}

async fn tell_joined(ctx: &ModuleContext, invited: ClientId) -> Result<bool, ModuleError> {
    let (referrer, percent) = {
        let mut conn = ctx.store.conn().await?;
        if !joined_notice(&module_config(&mut conn, ModuleId::Referral).await?) {
            return Ok(false);
        }
        let ancestors = store::ancestors(&mut conn, invited, 1).await?;
        let Some(direct) = ancestors.first().filter(|a| !a.blocked) else {
            return Ok(false);
        };
        let terms = terms::current(&mut conn).await?;
        let percent = percent_of(&mut conn, direct.referrer_id)
            .await?
            .map(|p| {
                first_for(&terms, p.personal)
                    .map_or(p.personal.unwrap_or(p.general), |first| first.percent)
            })
            .filter(|percent| *percent > 0);
        (direct.referrer_id, percent)
    };
    if !antibot::referral_counts_now(ctx, invited).await? {
        return Ok(false);
    }
    ctx.core
        .notify(
            referrer,
            Notification {
                template: TEMPLATE_JOINED.into(),
                params: serde_json::json!({
                    "referral_id": invited,
                    "level": 1,
                    "percent": percent,
                }),
            },
        )
        .await?;
    Ok(true)
}

pub async fn accrue(
    ctx: &ModuleContext,
    payment_id: PaymentId,
    payer: ClientId,
    amount: Amount,
    provider: &ProviderId,
) -> Result<usize, ModuleError> {
    if !earns_referral(provider, amount) {
        return Ok(0);
    }
    let Some(base) = amount.as_money().filter(|m| m.minor > 0) else {
        return Ok(0);
    };
    let gate = antibot::referral_gate(ctx, payer).await?;
    let mut tx = ctx.store.begin().await?;
    if !store::mark_processed(&mut tx, payment_id).await? {
        tx.commit().await?;
        settle_payment(ctx, payment_id).await?;
        return Ok(0);
    }
    let first = terms::at_payment(&mut tx, payment_id).await?.first;
    let mut skipped: Vec<i32> = Vec::new();
    let settings = settings(&mut tx, base.currency).await?;
    let ancestors = store::ancestors(&mut tx, payer, LEVELS as i32).await?;
    let first = match first {
        Some(first) if !ancestors.is_empty() => numbers::take(&mut tx, payment_id, payer)
            .await?
            .filter(|number| *number <= first.payments)
            .map(|_| first.percent),
        _ => None,
    };
    let mut seen = vec![payer];
    let mut created = 0;
    for ancestor in ancestors {
        if seen.contains(&ancestor.referrer_id) {
            break;
        }
        seen.push(ancestor.referrer_id);
        let index = (ancestor.level as usize).saturating_sub(1);
        if index >= LEVELS {
            break;
        }
        let percent = match (index, ancestor.personal_percent) {
            (0, Some(personal)) => personal,
            (0, None) => first.unwrap_or(settings.levels[0]),
            _ => settings.levels[index],
        };
        if percent == 0 || ancestor.blocked {
            continue;
        }
        let withheld = match gate {
            antibot::ReferralGate::Allow => false,
            antibot::ReferralGate::NoDirect(_) => ancestor.level == 1,
            antibot::ReferralGate::NoBonus => true,
        };
        if withheld {
            skipped.push(ancestor.level);
            continue;
        }
        let credit = base
            .percent(percent)
            .map_err(|e| ModuleError::Invalid(e.to_string()))?;
        if credit.minor <= 0 {
            continue;
        }
        if store::insert_credit(
            &mut tx,
            &store::NewCredit {
                payment_id,
                level: ancestor.level,
                referrer_id: ancestor.referrer_id,
                referral_id: payer,
                base,
                percent,
                amount: credit,
            },
        )
        .await?
        {
            created += 1;
        }
    }
    tx.commit().await?;
    if !skipped.is_empty() {
        antibot::record_no_bonus(ctx, payer, payment_id, &gate, &skipped).await?;
    }
    settle_payment(ctx, payment_id).await?;
    Ok(created)
}

fn reversal_for(
    amount_minor: i64,
    base_minor: i64,
    refunded_minor: i64,
    currency: Currency,
) -> i64 {
    if base_minor <= 0 || refunded_minor <= 0 {
        return 0;
    }
    if refunded_minor >= base_minor {
        return amount_minor;
    }
    let step = i128::from(currency.rounding_step());
    let raw = i128::from(amount_minor) * i128::from(refunded_minor);
    let denominator = i128::from(base_minor) * step;
    let units = (2 * raw + denominator) / (2 * denominator);
    i64::try_from(units * step)
        .unwrap_or(amount_minor)
        .min(amount_minor)
}

pub async fn schedule_reversal(
    ctx: &ModuleContext,
    payment_id: PaymentId,
) -> Result<usize, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let payment = tx.payments().get(payment_id).await?;
    let refunded = match payment.status {
        PaymentStatus::Refunded => payment.amount.minor,
        _ => store::refunded_minor(&mut tx, payment_id).await?,
    };
    let credits = store::credits_for_payment(&mut tx, payment_id).await?;
    let mut changed = 0;
    for credit in &credits {
        let target = reversal_for(
            credit.amount.minor,
            credit.base_minor,
            refunded,
            credit.amount.currency,
        );
        if target > credit.reversal_target_minor {
            store::set_reversal_target(&mut tx, credit.id, target).await?;
            changed += 1;
        }
    }
    tx.commit().await?;
    settle_payment(ctx, payment_id).await?;
    Ok(changed)
}

async fn settle_payment(ctx: &ModuleContext, payment_id: PaymentId) -> Result<(), ModuleError> {
    let ids = {
        let mut conn = ctx.store.conn().await?;
        store::unsettled_for_payment(&mut conn, payment_id).await?
    };
    for id in ids {
        settle_credit(ctx, id).await?;
    }
    Ok(())
}

async fn reverse_step(ctx: &ModuleContext, credit: &store::Credit) -> Result<i64, ModuleError> {
    let base = credit.reversed_minor;
    let wanted = credit.reversal_target_minor - base;
    if wanted <= 0 {
        return Ok(base);
    }
    let currency = credit.amount.currency;
    let key = format!(
        "referral_reversal:{}:{}:{}",
        credit.payment_id, credit.level, base
    );
    let (known, available) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::reversal_applied(&mut conn, &key).await?,
            conn.ledger()
                .balance(credit.referrer_id, Wallet::Referral, currency)
                .await?,
        )
    };
    let charged = match known {
        Some(_) => None,
        None => {
            let take = wanted.min(available.minor);
            if take <= 0 {
                return Ok(base);
            }
            Some(
                ctx.core
                    .change_balance(BalanceChange {
                        client_id: credit.referrer_id,
                        wallet: Wallet::Referral,
                        amount: Money::new(-take, currency),
                        kind: LedgerKind::ReferralReversal,
                        comment: Some(format!(
                            "Возврат оплаты: сторно реферального начисления, уровень {}",
                            credit.level
                        )),
                        idempotency_key: key.clone(),
                        order_id: None,
                        payment_id: Some(credit.payment_id),
                    })
                    .await,
            )
        }
    };
    let mut conn = ctx.store.conn().await?;
    let applied = match (known, charged) {
        (Some(applied), _) => applied,
        (None, charged) => match (store::reversal_applied(&mut conn, &key).await?, charged) {
            (Some(applied), _) => applied,
            (None, Some(Err(err))) => return Err(err),
            (None, _) => {
                return Err(ModuleError::Core(
                    "сторно реферального начисления не записано в журнал баланса".into(),
                ));
            }
        },
    };
    let reversed = base + applied;
    store::advance_reversed(&mut conn, credit.id, base, reversed).await?;
    Ok(reversed)
}

pub async fn settle_credit(ctx: &ModuleContext, id: i64) -> Result<bool, ModuleError> {
    let found = {
        let mut conn = ctx.store.conn().await?;
        store::credit(&mut conn, id).await?
    };
    let Some(credit) = found else {
        return Ok(false);
    };
    if credit.credited_at.is_none() {
        ctx.core
            .change_balance(BalanceChange {
                client_id: credit.referrer_id,
                wallet: Wallet::Referral,
                amount: credit.amount,
                kind: LedgerKind::ReferralCredit,
                comment: Some(format!("Реферальное начисление, уровень {}", credit.level)),
                idempotency_key: format!("referral:{}:{}", credit.payment_id, credit.level),
                order_id: None,
                payment_id: Some(credit.payment_id),
            })
            .await?;
        let first = {
            let mut conn = ctx.store.conn().await?;
            store::mark_credited(&mut conn, credit.id).await?
        };
        if first
            && let Err(err) = ctx
                .core
                .notify(
                    credit.referrer_id,
                    Notification {
                        template: TEMPLATE_CREDIT.into(),
                        params: serde_json::json!({
                            "amount": format::money_exact(credit.amount),
                            "level": credit.level,
                            "referral_id": credit.referral_id,
                            "payment": format::money_exact(Money::new(
                                credit.base_minor,
                                credit.amount.currency,
                            )),
                            "percent": credit.percent,
                        }),
                    },
                )
                .await
        {
            tracing::warn!(error = %err, "уведомление о реферальном начислении не поставлено");
        }
    }
    let reversed = reverse_step(ctx, &credit).await?;
    Ok(reversed >= credit.reversal_target_minor)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct WithdrawalRequest {
    pub amount: String,
    pub method: String,
    pub details: String,
    #[serde(default)]
    pub bank: Option<String>,
    #[serde(default)]
    pub recipient: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayoutTarget {
    pub details: String,
    pub bank: Option<String>,
    pub recipient: Option<String>,
}

pub async fn request_withdrawal(
    ctx: &ModuleContext,
    client_id: ClientId,
    request: &WithdrawalRequest,
) -> Result<Withdrawal, ReferralError> {
    let rejected = ReferralError::Rejected;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let settings = settings(&mut conn, currency).await?;
    if !settings.withdrawals {
        return Err(rejected(ReferralRejection::WithdrawalsOff));
    }
    let method = settings
        .payout_method(request.method.trim())
        .ok_or(rejected(ReferralRejection::MethodUnavailable))?;
    let minor = parse_units(request.amount.trim(), PayCurrency::from(currency))
        .filter(|m| *m > 0)
        .ok_or(rejected(ReferralRejection::BadAmount))?;
    let amount = Money::new(minor, currency);
    if let Some(min) = settings.minimum_for(method)
        && amount.minor < min.minor
    {
        return Err(rejected(ReferralRejection::BelowMinimum { min }));
    }
    let (bank, recipient) = if settings.asks_recipient(method) {
        let bank = request
            .bank
            .as_deref()
            .and_then(clean_bank)
            .ok_or(rejected(ReferralRejection::NeedBank))?;
        let recipient = request
            .recipient
            .as_deref()
            .and_then(clean_recipient)
            .ok_or(rejected(ReferralRejection::NeedRecipient))?;
        (Some(bank), Some(recipient))
    } else {
        (None, None)
    };
    let target = PayoutTarget {
        details: method
            .normalize_details(&request.details)
            .ok_or(rejected(ReferralRejection::BadDetails))?,
        bank,
        recipient,
    };
    let balance = conn
        .ledger()
        .balance(client_id, Wallet::Referral, currency)
        .await?;
    if balance.minor < amount.minor {
        return Err(rejected(ReferralRejection::NotEnough { balance }));
    }
    let created = store::insert_withdrawal(&mut conn, client_id, amount, method, &target).await?;
    drop(conn);
    match hold(ctx, &created).await {
        Ok(withdrawal) => Ok(withdrawal),
        Err(HoldError::NotEnough) => Err(rejected(ReferralRejection::NotEnough { balance })),
        Err(HoldError::Module(err)) => Err(err.into()),
    }
}

enum HoldError {
    NotEnough,
    Module(ModuleError),
}

async fn hold(ctx: &ModuleContext, withdrawal: &Withdrawal) -> Result<Withdrawal, HoldError> {
    let held = ctx
        .core
        .change_balance(BalanceChange {
            client_id: withdrawal.client_id,
            wallet: Wallet::Referral,
            amount: Money::new(-withdrawal.amount.minor, withdrawal.amount.currency),
            kind: LedgerKind::WithdrawalHold,
            comment: Some(format!("Заявка на вывод №{}", withdrawal.id)),
            idempotency_key: format!("withdrawal:{}:hold", withdrawal.id),
            order_id: None,
            payment_id: None,
        })
        .await;
    let mut conn = ctx
        .store
        .conn()
        .await
        .map_err(|e| HoldError::Module(e.into()))?;
    match held {
        Ok(_) => store::mark_held(&mut conn, withdrawal.id)
            .await
            .map_err(|e| HoldError::Module(e.into())),
        Err(ModuleError::Core(reason)) => {
            store::cancel_unheld(&mut conn, withdrawal.id, &reason)
                .await
                .map_err(|e| HoldError::Module(e.into()))?;
            Err(HoldError::NotEnough)
        }
        Err(err) => Err(HoldError::Module(err)),
    }
}

async fn release(ctx: &ModuleContext, withdrawal: &Withdrawal) -> Result<(), ModuleError> {
    ctx.core
        .change_balance(BalanceChange {
            client_id: withdrawal.client_id,
            wallet: Wallet::Referral,
            amount: withdrawal.amount,
            kind: LedgerKind::WithdrawalRelease,
            comment: Some(format!("Возврат заявки на вывод №{}", withdrawal.id)),
            idempotency_key: format!("withdrawal:{}:release", withdrawal.id),
            order_id: None,
            payment_id: None,
        })
        .await?;
    let mut conn = ctx.store.conn().await?;
    store::mark_released(&mut conn, withdrawal.id).await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TransferRequest {
    #[serde(default)]
    pub amount: Option<String>,
    pub request_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransferDone {
    pub transfer: Transfer,
    pub balance: Money,
    pub referral_balance: Money,
    pub repeated: bool,
}

fn transfer_amount(
    raw: Option<&str>,
    free: i64,
    currency: Currency,
) -> Result<i64, ReferralRejection> {
    let wanted = match raw.map(str::trim).filter(|a| !a.is_empty()) {
        Some(raw) => parse_units(raw, PayCurrency::from(currency))
            .filter(|m| *m > 0)
            .ok_or(ReferralRejection::BadAmount)?,
        None if free > 0 => free,
        None => return Err(ReferralRejection::NothingToTransfer),
    };
    if wanted > free {
        return Err(ReferralRejection::NotEnough {
            balance: Money::new(free.max(0), currency),
        });
    }
    Ok(wanted)
}

async fn transfer_result(
    db: &mut impl Db,
    client_id: ClientId,
    currency: Currency,
    transfer: Transfer,
    repeated: bool,
) -> Result<TransferDone, ReferralError> {
    let balance = db
        .ledger()
        .balance(client_id, Wallet::Main, currency)
        .await?;
    let referral_balance = db
        .ledger()
        .balance(client_id, Wallet::Referral, currency)
        .await?;
    Ok(TransferDone {
        transfer,
        balance,
        referral_balance,
        repeated,
    })
}

fn ledger_error(err: StoreError, free: i64, currency: Currency) -> ReferralError {
    match err {
        StoreError::InsufficientFunds => ReferralError::Rejected(ReferralRejection::NotEnough {
            balance: Money::new(free.max(0), currency),
        }),
        other => other.into(),
    }
}

pub async fn lock_free(
    db: &mut impl Db,
    client_id: ClientId,
    currency: Currency,
) -> Result<Money, StoreError> {
    let wallet = store::lock_referral_balance(db, client_id, currency).await?;
    let unheld = store::unheld_minor(db, client_id, currency).await?;
    Ok(Money::new(wallet - unheld, currency))
}

pub async fn unheld(
    db: &mut impl Db,
    client_id: ClientId,
    currency: Currency,
) -> Result<Money, StoreError> {
    Ok(Money::new(
        store::unheld_minor(db, client_id, currency).await?,
        currency,
    ))
}

pub async fn transfer_to_balance(
    ctx: &ModuleContext,
    client_id: ClientId,
    request: &TransferRequest,
) -> Result<TransferDone, ReferralError> {
    let rejected = ReferralError::Rejected;
    let mut tx = ctx.store.begin().await?;
    let currency = installation_currency(&mut tx).await?;
    match store::client_state(&mut tx, client_id).await? {
        Some((status, false)) if status == "active" => {}
        Some(_) => return Err(rejected(ReferralRejection::Blocked)),
        None => return Err(ModuleError::NotFound("клиент").into()),
    }
    let wallet = store::lock_referral_balance(&mut tx, client_id, currency).await?;
    if let Some(found) = store::transfer_by_request(&mut tx, client_id, request.request_id).await? {
        let done = transfer_result(&mut tx, client_id, currency, found, true).await?;
        tx.commit().await?;
        return Ok(done);
    }
    let free = wallet - store::unheld_minor(&mut tx, client_id, currency).await?;
    let minor = transfer_amount(request.amount.as_deref(), free, currency).map_err(rejected)?;
    let amount = Money::new(minor, currency);
    let Some(transfer) =
        store::insert_transfer(&mut tx, client_id, amount, request.request_id).await?
    else {
        let found = store::transfer_by_request(&mut tx, client_id, request.request_id)
            .await?
            .ok_or(ModuleError::NotFound("перевод"))?;
        let done = transfer_result(&mut tx, client_id, currency, found, true).await?;
        tx.commit().await?;
        return Ok(done);
    };
    let outgoing = Money::new(-minor, currency);
    for (wallet, delta, kind, side, comment) in [
        (
            Wallet::Referral,
            outgoing,
            LedgerKind::ReferralTransferOut,
            "out",
            format!("Перевод на основной баланс №{}", transfer.id),
        ),
        (
            Wallet::Main,
            amount,
            LedgerKind::ReferralTransferIn,
            "in",
            format!("Перевод с реферального баланса №{}", transfer.id),
        ),
    ] {
        tx.ledger()
            .append(&NewLedgerEntry {
                client_id,
                wallet,
                amount: delta,
                kind,
                order_id: None,
                payment_id: None,
                admin_id: None,
                comment: Some(comment),
                idempotency_key: Some(format!("referral_transfer:{}:{side}", transfer.id)),
            })
            .await
            .map_err(|err| ledger_error(err, free, currency))?;
        tx.events()
            .push(&DomainEvent::BalanceChanged {
                client_id,
                wallet,
                kind,
                delta,
            })
            .await?;
    }
    let done = transfer_result(&mut tx, client_id, currency, transfer, false).await?;
    tx.commit().await?;
    Ok(done)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Paid { comment: Option<String> },
    Rejected { comment: String },
}

pub async fn decide(
    ctx: &ModuleContext,
    id: i64,
    decision: &Decision,
    admin: Option<AdminId>,
) -> Result<Withdrawal, ReferralError> {
    let (status, comment) = match decision {
        Decision::Paid { comment } => (
            WithdrawalStatus::Paid,
            comment.as_deref().map(str::trim).filter(|c| !c.is_empty()),
        ),
        Decision::Rejected { comment } => {
            let comment = comment.trim();
            if comment.is_empty() {
                return Err(ReferralError::Rejected(ReferralRejection::NeedComment));
            }
            (WithdrawalStatus::Rejected, Some(comment))
        }
    };
    let decided = {
        let mut conn = ctx.store.conn().await?;
        store::decide(&mut conn, id, None, status, comment, admin).await?
    };
    let Some(withdrawal) = decided else {
        let mut conn = ctx.store.conn().await?;
        return match store::withdrawal(&mut conn, id).await? {
            Some(_) => Err(ReferralError::Rejected(ReferralRejection::AlreadyDecided)),
            None => Err(ModuleError::NotFound("заявка на вывод").into()),
        };
    };
    if status == WithdrawalStatus::Rejected {
        release(ctx, &withdrawal).await?;
    }
    let template = match status {
        WithdrawalStatus::Paid => TEMPLATE_WITHDRAWAL_PAID,
        _ => TEMPLATE_WITHDRAWAL_REJECTED,
    };
    if let Err(err) = ctx
        .core
        .notify(
            withdrawal.client_id,
            Notification {
                template: template.into(),
                params: serde_json::json!({
                    "amount": format::money_exact(withdrawal.amount),
                    "comment": withdrawal.comment,
                }),
            },
        )
        .await
    {
        tracing::warn!(error = %err, "уведомление о заявке на вывод не поставлено");
    }
    Ok(withdrawal)
}

pub async fn cancel_withdrawal(
    ctx: &ModuleContext,
    client_id: ClientId,
    id: i64,
) -> Result<Withdrawal, ReferralError> {
    let canceled = {
        let mut conn = ctx.store.conn().await?;
        store::decide(
            &mut conn,
            id,
            Some(client_id),
            WithdrawalStatus::Canceled,
            Some("Отменена клиентом"),
            None,
        )
        .await?
    };
    let Some(withdrawal) = canceled else {
        let mut conn = ctx.store.conn().await?;
        return match store::withdrawal(&mut conn, id).await? {
            Some(w) if w.client_id == client_id => {
                Err(ReferralError::Rejected(ReferralRejection::AlreadyDecided))
            }
            _ => Err(ModuleError::NotFound("заявка на вывод").into()),
        };
    };
    release(ctx, &withdrawal).await?;
    Ok(withdrawal)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SettleReport {
    pub payments: usize,
    pub credits: usize,
    pub holds: usize,
    pub releases: usize,
    pub welcomes: usize,
}

pub async fn settle(ctx: &ModuleContext, limit: i64) -> Result<SettleReport, ModuleError> {
    let mut report = SettleReport::default();
    let missed = {
        let mut conn = ctx.store.conn().await?;
        store::unprocessed_payments(&mut conn, limit).await?
    };
    for payment in missed {
        accrue(
            ctx,
            payment.payment_id,
            payment.client_id,
            payment.amount,
            &payment.provider,
        )
        .await?;
        if payment.status != PaymentStatus::Paid {
            schedule_reversal(ctx, payment.payment_id).await?;
        }
        report.payments += 1;
    }
    let (credits, holding, unreleased) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::unsettled_credits(&mut conn, limit).await?,
            store::stale_holding(&mut conn, limit).await?,
            store::unreleased(&mut conn, limit).await?,
        )
    };
    for id in credits {
        if settle_credit(ctx, id).await? {
            report.credits += 1;
        }
    }
    for withdrawal in holding {
        match hold(ctx, &withdrawal).await {
            Ok(_) | Err(HoldError::NotEnough) => report.holds += 1,
            Err(HoldError::Module(err)) => return Err(err),
        }
    }
    for withdrawal in unreleased {
        release(ctx, &withdrawal).await?;
        report.releases += 1;
    }
    report.welcomes = welcome::settle(ctx, limit).await?;
    Ok(report)
}

async fn reward_payment(
    ctx: &ModuleContext,
    payment_id: PaymentId,
    payer: ClientId,
    amount: Amount,
    provider: &ProviderId,
) -> Result<(), ModuleError> {
    let terms = {
        let mut conn = ctx.store.conn().await?;
        terms::at_payment(&mut conn, payment_id).await?
    };
    match terms.model {
        Model::Percent => {
            accrue(ctx, payment_id, payer, amount, provider).await?;
        }
        Model::Gift => {
            rewards::earn(ctx, payment_id, payer, &terms).await?;
        }
    }
    welcome::earn(ctx, payment_id, payer, amount, provider, &terms).await?;
    friend_discount::check(ctx, payer).await?;
    Ok(())
}

pub async fn guest_entered(
    ctx: &ModuleContext,
    client_id: ClientId,
    code: &str,
) -> Result<(), ModuleError> {
    let Some(param) = start_param::with_referral(None, Some(code)) else {
        return Ok(());
    };
    if !friend_discount::join(ctx, client_id, &param).await? {
        return Ok(());
    }
    let payments = {
        let mut conn = ctx.store.conn().await?;
        conn.payments()
            .for_client(client_id, PageRequest::new(None, None))
            .await?
            .items
    };
    for payment in payments
        .iter()
        .filter(|payment| payment.status == PaymentStatus::Paid)
    {
        reward_payment(
            ctx,
            payment.id,
            client_id,
            payment.amount,
            &payment.provider,
        )
        .await?;
    }
    Ok(())
}

pub struct ReferralModule;

#[async_trait]
impl Module for ReferralModule {
    fn id(&self) -> ModuleId {
        ModuleId::Referral
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::number(
                "level1_percent",
                "Процент с оплат приглашённых",
                "Сколько процентов от каждой оплаты друга получает пригласивший",
            )
            .with_default("30"),
            SettingField::number(
                "level2_percent",
                "Второй уровень",
                "Процент с оплат тех, кого пригласили друзья; 0 — без второго уровня",
            )
            .with_default("10"),
            SettingField::number(
                "level3_percent",
                "Третий уровень",
                "0 — без третьего уровня",
            )
            .with_default("10"),
            SettingField::number(
                "withdraw_min",
                "Минимальная сумма вывода",
                "Для способов вывода без своего минимума, в валюте сервиса; пусто — без минимума",
            ),
            SettingField::flag("withdrawals", "Принимать заявки на вывод", "").with_default("true"),
            SettingField::list(
                PAYOUT_METHODS_KEY,
                "Куда выводить",
                "Способы, из которых клиент выбирает, куда получить деньги. Кнопки идут в этом порядке",
            )
            .with_default(BUILTIN_CONFIG.as_str()),
            SettingField::flag(
                CARD_RECIPIENT_KEY,
                "Спрашивать банк и имя получателя",
                "Для способов, где проверяется номер карты: клиент указывает банк и имя при заявке, \
                 вы видите их рядом с номером. Старые заявки остаются без этих данных",
            )
            .with_default("false"),
            SettingField::flag(
                NOTIFY_JOINED_KEY,
                "Писать пригласившему о новом реферале",
                "Сообщение придёт, когда по его ссылке зарегистрируется новый клиент. Текст — «Новый реферал» в текстах бота",
            )
            .with_default("false"),
            invited::setting(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        invited::check(config).map_err(ModuleError::Invalid)?;
        ReferralSettings::parse(config, Currency::Usd)
            .map(|_| ())
            .map_err(ModuleError::Invalid)
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn client_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::client(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![ScheduledTask {
            name: SETTLE_TASK,
            every: Duration::from_secs(600),
        }]
    }

    fn bot_entries(&self) -> Vec<BotEntry> {
        vec![BotEntry {
            key: BOT_ENTRY,
            label: "Пригласить друга",
            order: 50,
        }]
    }

    async fn on_event(&self, ctx: &ModuleContext, event: &DomainEvent) -> Result<(), ModuleError> {
        match event {
            DomainEvent::ClientRegistered {
                client_id,
                start_param: Some(param),
                ..
            } => friend_discount::join(ctx, *client_id, param)
                .await
                .map(|_| ()),
            DomainEvent::PaymentPaid {
                payment_id,
                client_id,
                amount,
                provider,
                ..
            } => {
                let mut conn = ctx.store.conn().await?;
                let waits = conn.guest_purchases().is_open(*client_id).await?;
                drop(conn);
                if waits {
                    return Ok(());
                }
                reward_payment(ctx, *payment_id, *client_id, *amount, provider).await
            }
            DomainEvent::PaymentRefunded { payment_id, .. } => {
                rewards::cancel_refunded(ctx, *payment_id).await?;
                welcome::reverse(ctx, *payment_id).await?;
                schedule_reversal(ctx, *payment_id).await.map(|_| ())
            }
            _ => Ok(()),
        }
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        if task != SETTLE_TASK && task != rewards::REWARD_TASK {
            return Err(ModuleError::Invalid(format!("у модуля нет задачи {task}")));
        }
        let settled = if task == SETTLE_TASK {
            settle(ctx, 200).await
        } else {
            Ok(SettleReport::default())
        };
        let given = rewards::run(ctx, 200).await?;
        if given != rewards::RewardReport::default() {
            tracing::info!(?given, "рефералы: подарки за друзей выданы");
        }
        let report = settled?;
        if report != SettleReport::default() {
            tracing::info!(?report, "рефералы: начисления и заявки досведены");
        }
        Ok(())
    }
}
