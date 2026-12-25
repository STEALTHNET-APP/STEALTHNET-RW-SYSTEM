mod routes;
mod scope;
mod store;
#[cfg(test)]
mod tests;

use crate::catalog::web::ClientAddr;
use crate::catalog::{db_now, installation_currency};
use crate::context::{GrantRefusal, GrantSpec, GrantTarget, ModuleContext, SubscriptionGrant};
use crate::error::ModuleError;
use crate::module::{BotEntry, Module, QuoteHook, QuoteOrigin, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::client::Locale;
use sn_domain::events::DomainEvent;
use sn_domain::ids::{AdminId, ClientId, OrderId, PeriodId, SubscriptionId, TariffId};
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money, PayCurrency, parse_units};
use sn_domain::order::{Order, PurchaseIntent};
use sn_domain::paging::{Page, PageRequest};
use sn_domain::payment::{Payment, PaymentStatus};
use sn_domain::pricing::{AdjustmentKind, AdjustmentSource, PriceAdjustment, Quote, QuoteLineKind};
use sn_domain::subscription::Subscription;
use sn_domain::tariff::Tariff;
use sn_domain::{format, lang};
use sn_store::{Db, LockSpace, StoreError, Tx};
use std::future::Future;
use std::net::IpAddr;
use tracing::Instrument;

pub use scope::{PromoScope, others_only};
pub use store::ListFilter;

pub const BOT_ENTRY: &str = "promo";
pub const SETTLE_TASK: &str = "settle";
pub const ACTIVATION_HOLD_MINUTES: i64 = 15;
pub const MAX_DAYS: u32 = 3_650;
pub const FAILURE_LIMIT: u32 = 10;
pub const ADDRESS_FAILURE_LIMIT: u32 = 30;
pub const FAILURE_WINDOW_MINUTES: i64 = 15;

const UNKNOWN_CODE: &str = "promo.not_found";
const UNKNOWN_MESSAGE: &str = "Такого промокода нет или он не подходит";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PromoKind {
    Percent { percent: u8 },
    Fixed { amount: Money },
    Days { days: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromoCode {
    pub id: i64,
    pub code: String,
    pub kind: PromoKind,
    pub max_uses: Option<u32>,
    pub per_client: u32,
    pub valid_from: Option<DateTime<Utc>>,
    pub valid_until: Option<DateTime<Utc>>,
    pub first_purchase_only: bool,
    pub tariff_ids: Vec<TariffId>,
    pub active: bool,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub owner: Option<ClientId>,
    pub first_tariff_id: Option<TariffId>,
    pub scope: PromoScope,
    pub others_only: bool,
}

impl PromoCode {
    pub fn shown_label(&self) -> String {
        let locale = lang::current();
        match (locale, self.kind) {
            (Locale::Ru, _) => self.label(),
            (_, PromoKind::Percent { percent }) => {
                format!("Promo code {}, −{percent}%", self.code)
            }
            (_, PromoKind::Fixed { amount }) => format!(
                "Promo code {}, −{}",
                self.code,
                format::money_in(amount, locale)
            ),
            (_, PromoKind::Days { days }) => format!(
                "Promo code {}, +{}",
                self.code,
                format::days_in(days, locale)
            ),
        }
    }

    pub fn label(&self) -> String {
        match self.kind {
            PromoKind::Percent { percent } => format!("Промокод {}, −{percent}%", self.code),
            PromoKind::Fixed { amount } => {
                format!("Промокод {}, −{}", self.code, format::money(amount))
            }
            PromoKind::Days { days } => format!("Промокод {}, +{}", self.code, format::days(days)),
        }
    }

    pub fn adjustment(&self) -> Option<PriceAdjustment> {
        let (kind, label) = match self.kind {
            PromoKind::Percent { percent } => (AdjustmentKind::Percent { percent }, self.label()),
            PromoKind::Fixed { amount } if self.is_sale() => (
                AdjustmentKind::Capped {
                    amount,
                    percent: SALE_PERCENT_MAX,
                },
                format!("Промокод {}", self.code),
            ),
            PromoKind::Fixed { amount } => (AdjustmentKind::Fixed { amount }, self.label()),
            PromoKind::Days { .. } => return None,
        };
        Some(PriceAdjustment {
            source: AdjustmentSource::Promo {
                code: self.code.clone(),
                promo_id: Some(self.id),
            },
            kind,
            label,
        })
    }

    pub fn is_sale(&self) -> bool {
        self.owner.is_some() && self.code.starts_with(SALE_PREFIX)
    }

    pub const fn is_discount(&self) -> bool {
        !matches!(self.kind, PromoKind::Days { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromoListItem {
    #[serde(flatten)]
    pub code: PromoCode,
    pub used: u32,
    pub reserved: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromoRejection {
    NotFound,
    Disabled,
    NotStarted,
    Expired,
    Exhausted,
    AlreadyUsed,
    FirstPurchaseOnly,
    WrongTariff,
    WrongCurrency,
    DaysCode,
    DiscountCode,
    NoSubscription,
    Reserved,
    TooManyAttempts,
    Protected,
    NotYours,
    Personal,
    Preparing,
    ChooseSubscription,
    GiftOnly,
    NotForGifts,
}

impl PromoRejection {
    pub const fn counts_as_failure(self) -> bool {
        matches!(
            self,
            PromoRejection::NotFound
                | PromoRejection::Disabled
                | PromoRejection::NotStarted
                | PromoRejection::Expired
                | PromoRejection::Exhausted
                | PromoRejection::FirstPurchaseOnly
                | PromoRejection::WrongTariff
                | PromoRejection::WrongCurrency
                | PromoRejection::NotYours
                | PromoRejection::Personal
        )
    }

    pub const fn code(self) -> &'static str {
        match self {
            PromoRejection::AlreadyUsed => "promo.already_used",
            PromoRejection::DaysCode => "promo.days_code",
            PromoRejection::DiscountCode => "promo.discount_code",
            PromoRejection::NoSubscription => "promo.no_subscription",
            PromoRejection::Reserved => "promo.reserved",
            PromoRejection::TooManyAttempts => "promo.rate_limited",
            PromoRejection::Protected => "promo.protected",
            PromoRejection::NotYours => "promo.not_yours",
            PromoRejection::Personal => "promo.personal",
            PromoRejection::Preparing => "promo.preparing",
            PromoRejection::ChooseSubscription => "promo.choose_subscription",
            PromoRejection::GiftOnly => "promo.gift_only",
            PromoRejection::NotForGifts => "promo.not_for_gifts",
            PromoRejection::NotFound
            | PromoRejection::Disabled
            | PromoRejection::NotStarted
            | PromoRejection::Expired
            | PromoRejection::Exhausted
            | PromoRejection::FirstPurchaseOnly
            | PromoRejection::WrongTariff
            | PromoRejection::WrongCurrency => UNKNOWN_CODE,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            PromoRejection::AlreadyUsed => lang::pick(
                "Вы уже использовали этот промокод",
                "You've already used this promo code",
            ),
            PromoRejection::DaysCode => lang::pick(
                "Этот промокод добавляет дни к подписке, при оплате он не нужен: активируйте его в разделе «Промокод»",
                "This promo code adds days to a subscription and isn't needed at checkout. Activate it under “Promo code”",
            ),
            PromoRejection::DiscountCode => lang::pick(
                "Это промокод на скидку: введите его при оплате",
                "This is a discount code. Enter it at checkout",
            ),
            PromoRejection::NoSubscription => lang::pick(
                "Промокод добавляет дни к подписке, а подходящей подписки нет",
                "This promo code adds days to a subscription, but you don't have a suitable one",
            ),
            PromoRejection::Reserved => lang::pick(
                "Промокод уже применён к неоплаченному счёту. Оплатите его или подождите, пока счёт истечёт",
                "This promo code is already on an unpaid invoice. Pay it or wait until it expires",
            ),
            PromoRejection::TooManyAttempts => lang::pick(
                "Слишком много неверных промокодов. Попробуйте снова через 15 минут",
                "Too many wrong promo codes. Try again in 15 minutes",
            ),
            PromoRejection::Protected => lang::pick(
                "Промокоды на дни недоступны для этого аккаунта. Если это ошибка, напишите в поддержку",
                "Promo codes for days aren't available for this account. If this is a mistake, contact support",
            ),
            PromoRejection::NotYours => lang::pick(
                "Этот промокод выдан другому клиенту как приз, применить его может только он",
                "This promo code was given to another account as a prize, only that account can use it",
            ),
            PromoRejection::Personal => lang::pick(
                "Этот промокод личный: применить его может только тот, кому он пришёл",
                "This is a personal promo code, only the person who received it can use it",
            ),
            PromoRejection::Preparing => lang::pick(
                "Подписка уже готовится и скоро появится. Другой промокод введите чуть позже",
                "Your subscription is already being set up and will appear soon. Enter another promo code a little later",
            ),
            PromoRejection::ChooseSubscription => lang::pick(
                "Подписок несколько: выберите, к какой добавить дни",
                "You have several subscriptions. Choose which one should get the days",
            ),
            PromoRejection::GiftOnly => lang::pick(
                "Этот промокод действует только на подписку в подарок",
                "This promo code only works for a gift subscription",
            ),
            PromoRejection::NotForGifts => lang::pick(
                "Этот промокод не действует на подарки",
                "This promo code doesn't work for gifts",
            ),
            PromoRejection::NotFound
            | PromoRejection::Disabled
            | PromoRejection::NotStarted
            | PromoRejection::Expired
            | PromoRejection::Exhausted
            | PromoRejection::FirstPurchaseOnly
            | PromoRejection::WrongTariff
            | PromoRejection::WrongCurrency => lang::pick(
                UNKNOWN_MESSAGE,
                "This promo code doesn't exist or doesn't apply here",
            ),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PromoError {
    #[error("{}", .0.message())]
    Rejected(PromoRejection),
    #[error("{}", .0.message)]
    Grant(GrantRefusal),
    #[error(transparent)]
    Module(#[from] ModuleError),
}

impl From<StoreError> for PromoError {
    fn from(err: StoreError) -> Self {
        PromoError::Module(ModuleError::Store(err))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Checkout {
        tariff: TariffId,
        currency: Currency,
    },
    Activate,
    Check {
        tariff: Option<TariffId>,
        currency: Currency,
    },
    Gift {
        tariff: TariffId,
        currency: Currency,
    },
    Enter {
        currency: Currency,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub active_total: u32,
    pub client_active: u32,
    pub client_held: u32,
    pub client_has_purchases: bool,
    pub client_has_gifts: bool,
}

pub const CODE_MIN_CHARS: usize = 3;
pub const CODE_MAX_CHARS: usize = 32;
pub const CODE_RULE: &str = "от 3 до 32 знаков: латинские или русские буквы, цифры, «-» и «_»";

fn code_upper(c: char) -> char {
    match c {
        'a'..='z' => c.to_ascii_uppercase(),
        'а'..='я' | 'ё' => c.to_uppercase().next().unwrap_or(c),
        _ => c,
    }
}

fn code_char(c: char) -> bool {
    c.is_ascii_uppercase()
        || c.is_ascii_digit()
        || c == '_'
        || c == '-'
        || ('А'..='Я').contains(&c)
        || c == 'Ё'
}

pub async fn first_purchase_only(
    db: &mut impl sn_store::Db,
    raw: &str,
) -> sn_store::StoreResult<bool> {
    let Some(code) = normalize_code(raw) else {
        return Ok(false);
    };
    Ok(store::by_code(db, &code, false)
        .await?
        .is_some_and(|found| found.first_purchase_only))
}

pub fn normalize_code(raw: &str) -> Option<String> {
    let code: String = raw.trim().chars().map(code_upper).collect();
    let valid = (CODE_MIN_CHARS..=CODE_MAX_CHARS).contains(&code.chars().count())
        && code.chars().all(code_char);
    valid.then_some(code)
}

fn validity(code: &PromoCode, now: DateTime<Utc>) -> Result<(), PromoRejection> {
    if !code.active {
        return Err(PromoRejection::Disabled);
    }
    if code.valid_from.is_some_and(|from| from > now) {
        return Err(PromoRejection::NotStarted);
    }
    if code.valid_until.is_some_and(|until| until <= now) {
        return Err(PromoRejection::Expired);
    }
    Ok(())
}

fn applicability(code: &PromoCode, purpose: Purpose) -> Result<(), PromoRejection> {
    let (tariff, currency) = match purpose {
        Purpose::Checkout { tariff, currency } | Purpose::Gift { tariff, currency } => {
            (Some(tariff), Some(currency))
        }
        Purpose::Enter { currency } => (None, Some(currency)),
        Purpose::Check { tariff, currency } => (tariff, Some(currency)),
        Purpose::Activate => (None, None),
    };
    if let Some(tariff) = tariff
        && !code.tariff_ids.is_empty()
        && !code.tariff_ids.contains(&tariff)
    {
        return Err(PromoRejection::WrongTariff);
    }
    if let (PromoKind::Fixed { amount }, Some(currency)) = (code.kind, currency)
        && amount.currency != currency
    {
        return Err(PromoRejection::WrongCurrency);
    }
    Ok(())
}

pub fn limits(code: &PromoCode, usage: &Usage) -> Result<(), PromoRejection> {
    let own = if usage.client_held > 0 {
        PromoRejection::Reserved
    } else {
        PromoRejection::AlreadyUsed
    };
    if usage.client_active >= code.per_client {
        return Err(own);
    }
    if code.first_purchase_only && usage.client_has_purchases {
        return Err(if usage.client_held > 0 {
            own
        } else {
            PromoRejection::FirstPurchaseOnly
        });
    }
    if code.max_uses.is_some_and(|max| usage.active_total >= max) {
        return Err(PromoRejection::Exhausted);
    }
    Ok(())
}

fn kind_fits(code: &PromoCode, purpose: Purpose) -> Result<(), PromoRejection> {
    match (purpose, code.kind) {
        (Purpose::Checkout { .. } | Purpose::Gift { .. }, PromoKind::Days { .. }) => {
            Err(PromoRejection::DaysCode)
        }
        (Purpose::Activate, PromoKind::Percent { .. } | PromoKind::Fixed { .. }) => {
            Err(PromoRejection::DiscountCode)
        }
        _ => Ok(()),
    }
}

pub fn owned(code: &PromoCode, client_id: ClientId) -> Result<(), PromoRejection> {
    match code.owner {
        Some(owner) if owner != client_id && code.is_sale() => Err(PromoRejection::Personal),
        Some(owner) if owner != client_id => Err(PromoRejection::NotYours),
        _ => Ok(()),
    }
}

pub fn evaluate(
    code: &PromoCode,
    usage: &Usage,
    now: DateTime<Utc>,
    purpose: Purpose,
) -> Result<(), PromoRejection> {
    validity(code, now)?;
    if matches!(purpose, Purpose::Gift { .. }) {
        kind_fits(code, purpose)?;
        scope::fits(code, purpose)?;
    }
    applicability(code, purpose)?;
    limits(code, &usage.for_purpose(purpose))?;
    kind_fits(code, purpose)?;
    scope::fits(code, purpose)
}

fn attempt_window(now: DateTime<Utc>) -> DateTime<Utc> {
    let seconds = FAILURE_WINDOW_MINUTES * 60;
    let start = now.timestamp().div_euclid(seconds) * seconds;
    DateTime::from_timestamp(start, 0).unwrap_or(now)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Attempt {
    client_id: ClientId,
    network: Option<String>,
    window: DateTime<Utc>,
}

async fn admit(
    db: &mut impl Db,
    client_id: ClientId,
    address: Option<IpAddr>,
    now: DateTime<Utc>,
) -> Result<Attempt, PromoError> {
    let network = match ClientAddr(address).limit_network() {
        Some(network) if !store::paid_before(db, client_id).await? => Some(network),
        _ => None,
    };
    let attempt = Attempt {
        client_id,
        network,
        window: attempt_window(now),
    };
    let forget_before = now - Duration::days(1);
    if store::strike_client(db, client_id, attempt.window, forget_before).await? > FAILURE_LIMIT {
        store::forgive_client(db, client_id, attempt.window).await?;
        return Err(PromoError::Rejected(PromoRejection::TooManyAttempts));
    }
    if let Some(network) = &attempt.network
        && store::strike_address(db, network, attempt.window, forget_before).await?
            > ADDRESS_FAILURE_LIMIT
    {
        store::forgive_address(db, network, attempt.window).await?;
        store::forgive_client(db, client_id, attempt.window).await?;
        return Err(PromoError::Rejected(PromoRejection::TooManyAttempts));
    }
    Ok(attempt)
}

async fn forgive(db: &mut impl Db, attempt: &Attempt) -> Result<(), StoreError> {
    store::forgive_client(db, attempt.client_id, attempt.window).await?;
    if let Some(network) = &attempt.network {
        store::forgive_address(db, network, attempt.window).await?;
    }
    Ok(())
}

fn counted<T>(result: &Result<T, PromoError>) -> bool {
    matches!(result, Err(PromoError::Rejected(rejection)) if rejection.counts_as_failure())
}

fn left_counted(attempt: &Attempt, err: &StoreError) {
    tracing::warn!(
        client = %attempt.client_id,
        error = %err,
        "попытка ввода промокода осталась засчитанной"
    );
}

async fn detached<T, F>(work: F) -> Result<T, PromoError>
where
    F: Future<Output = Result<T, PromoError>> + Send + 'static,
    T: Send + 'static,
{
    match tokio::spawn(work.in_current_span()).await {
        Ok(result) => result,
        Err(err) => match err.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(err) => Err(PromoError::Module(ModuleError::Core(format!(
                "операция с промокодом прервана: {err}"
            )))),
        },
    }
}

fn rejected(rejection: PromoRejection) -> ModuleError {
    ModuleError::Invalid(rejection.message().to_string())
}

pub fn promo_in_quote(quote: &Quote) -> Option<(i64, String)> {
    quote.lines.iter().find_map(|line| match &line.kind {
        QuoteLineKind::Adjustment {
            source:
                AdjustmentSource::Promo {
                    code,
                    promo_id: Some(id),
                },
        } => Some((*id, code.clone())),
        _ => None,
    })
}

fn order_tariff(order: &Order) -> Option<TariffId> {
    match &order.intent {
        PurchaseIntent::Subscription { tariff_id, .. } => Some(*tariff_id),
        _ => None,
    }
}

const fn moves_to_new_invoice(purpose: Purpose) -> bool {
    !matches!(purpose, Purpose::Activate)
}

async fn lookup(
    db: &mut impl Db,
    client_id: ClientId,
    code: &str,
    purpose: Purpose,
    now: DateTime<Utc>,
) -> Result<PromoCode, PromoError> {
    let promo = store::by_code(db, code, false)
        .await?
        .ok_or(PromoError::Rejected(PromoRejection::NotFound))?;
    owned(&promo, client_id).map_err(PromoError::Rejected)?;
    let usage = store::usage(db, promo.id, client_id, now, &[]).await?;
    let Err(rejection) = evaluate(&promo, &usage, now, purpose) else {
        return Ok(promo);
    };
    let unpaid = if moves_to_new_invoice(purpose) {
        store::unpaid_holds(db, promo.id, client_id, now, None).await?
    } else {
        Vec::new()
    };
    if unpaid.is_empty() {
        return Err(refused(db, &promo, client_id, rejection).await?);
    }
    let usage = store::usage(db, promo.id, client_id, now, &unpaid).await?;
    admissible(db, &promo, &usage, client_id, now, purpose).await?;
    Ok(promo)
}

async fn refused(
    db: &mut impl Db,
    promo: &PromoCode,
    client_id: ClientId,
    rejection: PromoRejection,
) -> Result<PromoError, StoreError> {
    let delivering = rejection == PromoRejection::AlreadyUsed
        && store::delivering(db, promo.id, client_id).await?;
    Ok(PromoError::Rejected(if delivering {
        PromoRejection::Preparing
    } else {
        rejection
    }))
}

async fn admissible(
    db: &mut impl Db,
    promo: &PromoCode,
    usage: &Usage,
    client_id: ClientId,
    now: DateTime<Utc>,
    purpose: Purpose,
) -> Result<(), PromoError> {
    match evaluate(promo, usage, now, purpose) {
        Ok(()) => Ok(()),
        Err(rejection) => Err(refused(db, promo, client_id, rejection).await?),
    }
}

pub async fn mine(
    ctx: &ModuleContext,
    client_id: ClientId,
    tariff: Option<TariffId>,
) -> Result<Option<PromoCode>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let now = db_now(&mut conn).await?;
    let codes = store::mailed(&mut conn, client_id, now).await?;
    if codes.is_empty() {
        return Ok(None);
    }
    let purpose = Purpose::Check {
        tariff,
        currency: installation_currency(&mut conn).await?,
    };
    for code in codes.into_iter().filter(PromoCode::is_discount) {
        match lookup(&mut conn, client_id, &code.code, purpose, now).await {
            Ok(code) => return Ok(Some(code)),
            Err(PromoError::Rejected(_) | PromoError::Grant(_)) => {}
            Err(PromoError::Module(err)) => return Err(err),
        }
    }
    Ok(None)
}

pub async fn superseded(tx: &mut Tx, order: &Order) -> Result<Vec<OrderId>, ModuleError> {
    let Some((promo_id, _)) = promo_in_quote(&order.quote) else {
        return Ok(Vec::new());
    };
    tx.lock(LockSpace::Client, order.client_id.0).await?;
    let Some(promo) = store::lock(tx, promo_id).await? else {
        return Ok(Vec::new());
    };
    if store::redemption_for_order(tx, order.id).await?.is_some() {
        return Ok(Vec::new());
    }
    let now = db_now(tx).await?;
    let purpose = order_purpose(order);
    let mut skipped = vec![order.id];
    let usage = store::usage(tx, promo.id, order.client_id, now, &skipped).await?;
    if evaluate(&promo, &usage, now, purpose).is_ok() {
        return Ok(Vec::new());
    }
    for unpaid in store::unpaid_holds(tx, promo.id, order.client_id, now, Some(order.id)).await? {
        skipped.push(unpaid);
        let usage = store::usage(tx, promo.id, order.client_id, now, &skipped).await?;
        if evaluate(&promo, &usage, now, purpose).is_ok() {
            return Ok(skipped.split_off(1));
        }
    }
    Ok(Vec::new())
}

pub const OVER_LIMIT_AUDIT: &str = "promo.over_limit";

pub async fn replacement_candidates(
    tx: &mut Tx,
    order: &Order,
) -> Result<Vec<OrderId>, ModuleError> {
    let Some((promo_id, _)) = promo_in_quote(&order.quote) else {
        return Ok(Vec::new());
    };
    let now = db_now(tx).await?;
    Ok(store::unpaid_holds(tx, promo_id, order.client_id, now, Some(order.id)).await?)
}

pub async fn release_held(tx: &mut Tx, orders: &[OrderId]) -> Result<(), ModuleError> {
    for order in orders {
        store::release_order(tx, *order, store::RedemptionStatus::Reserved).await?;
    }
    Ok(())
}

pub async fn restore_held(tx: &mut Tx, orders: &[OrderId]) -> Result<(), ModuleError> {
    for order in orders {
        store::restore_order(tx, *order).await?;
    }
    Ok(())
}

pub async fn check(
    ctx: &ModuleContext,
    client_id: ClientId,
    raw: &str,
    purpose: Purpose,
) -> Result<PromoCode, PromoError> {
    check_from(ctx, client_id, None, raw, purpose).await
}

pub async fn check_from(
    ctx: &ModuleContext,
    client_id: ClientId,
    address: Option<IpAddr>,
    raw: &str,
    purpose: Purpose,
) -> Result<PromoCode, PromoError> {
    let code = normalize_code(raw).ok_or(PromoError::Rejected(PromoRejection::NotFound))?;
    let ctx = ctx.clone();
    detached(async move { check_now(&ctx, client_id, address, &code, purpose).await }).await
}

async fn check_now(
    ctx: &ModuleContext,
    client_id: ClientId,
    address: Option<IpAddr>,
    code: &str,
    purpose: Purpose,
) -> Result<PromoCode, PromoError> {
    let mut conn = ctx.store.conn().await?;
    let now = db_now(&mut conn).await?;
    let attempt = admit(&mut conn, client_id, address, now).await?;
    let result = lookup(&mut conn, client_id, code, purpose, now).await;
    if !counted(&result)
        && let Err(err) = forgive(&mut conn, &attempt).await
    {
        left_counted(&attempt, &err);
    }
    result
}

pub async fn settle(ctx: &ModuleContext, limit: i64) -> Result<usize, ModuleError> {
    let orders = {
        let mut conn = ctx.store.conn().await?;
        store::paid_orders_without_use(&mut conn, limit).await?
    };
    for order_id in &orders {
        on_paid(ctx, *order_id).await?;
    }
    Ok(orders.len())
}

fn order_purpose(order: &Order) -> Purpose {
    if let Some(tariff) = scope::gift_tariff(order) {
        return Purpose::Gift {
            tariff,
            currency: order.quote.currency,
        };
    }
    match order_tariff(order) {
        Some(tariff) => Purpose::Checkout {
            tariff,
            currency: order.quote.currency,
        },
        None => Purpose::Check {
            tariff: None,
            currency: order.quote.currency,
        },
    }
}

async fn hold(
    tx: &mut Tx,
    order: &Order,
    until: Option<DateTime<Utc>>,
) -> Result<Option<i64>, ModuleError> {
    let Some((promo_id, _)) = promo_in_quote(&order.quote) else {
        return Ok(None);
    };
    tx.lock(LockSpace::Client, order.client_id.0).await?;
    let promo = store::lock(tx, promo_id)
        .await?
        .ok_or(ModuleError::NotFound("промокод"))?;
    if let Some(existing) = store::redemption_for_order(tx, order.id).await? {
        return Ok(Some(existing));
    }
    owned(&promo, order.client_id).map_err(rejected)?;
    let now = db_now(tx).await?;
    let usage = store::usage(tx, promo.id, order.client_id, now, &[order.id]).await?;
    evaluate(&promo, &usage, now, order_purpose(order)).map_err(rejected)?;
    Ok(store::insert_redemption(
        tx,
        &store::NewRedemption {
            promo_id: promo.id,
            client_id: order.client_id,
            order_id: Some(order.id),
            subscription_id: None,
            status: store::RedemptionStatus::Reserved,
            reserved_until: until,
        },
    )
    .await?)
}

async fn confirm(tx: &mut Tx, order: &Order, payment: &Payment) -> Result<(), ModuleError> {
    let Some((promo_id, _)) = promo_in_quote(&order.quote) else {
        return Ok(());
    };
    tx.lock(LockSpace::Client, order.client_id.0).await?;
    let promo = store::lock(tx, promo_id)
        .await?
        .ok_or(ModuleError::NotFound("промокод"))?;
    let existing = store::redemption_state(tx, order.id).await?;
    let now = db_now(tx).await?;
    if let Some(held) = &existing {
        if held.status == store::RedemptionStatus::Used {
            return Ok(());
        }
        let live = held.status == store::RedemptionStatus::Reserved
            && (held.reserved_until.is_none_or(|until| until > now)
                || payment.expires_at.is_none_or(|expires| expires > now));
        if live {
            store::set_status(tx, held.id, store::RedemptionStatus::Used).await?;
            return Ok(());
        }
    }
    tracing::info!(
        order = %order.id,
        code = %promo.code,
        "оплата пришла после брони промокода: заказ выдаётся по цене счёта"
    );
    let usage = store::usage(tx, promo.id, order.client_id, now, &[order.id]).await?;
    if let Err(rejection) = limits(&promo, &usage.for_purpose(order_purpose(order))) {
        tracing::warn!(order = %order.id, code = %promo.code, "промокод использован сверх лимита поздней оплатой счёта");
        tx.audit()
            .record(&sn_store::AuditEntry {
                actor_kind: sn_store::ActorKind::System,
                actor_id: None,
                action: OVER_LIMIT_AUDIT.into(),
                entity_kind: Some(sn_store::audit_entity::ORDER.into()),
                entity_id: Some(order.id.0),
                details: serde_json::json!({
                    "promo_id": promo.id,
                    "code": promo.code,
                    "client_id": order.client_id,
                    "payment_id": payment.id,
                    "max_uses": promo.max_uses,
                    "per_client": promo.per_client,
                    "used": usage.active_total,
                    "reason": rejection.code(),
                }),
                ip: None,
            })
            .await?;
    }
    match existing {
        Some(held) => store::set_status(tx, held.id, store::RedemptionStatus::Used).await?,
        None => {
            store::insert_redemption(
                tx,
                &store::NewRedemption {
                    promo_id: promo.id,
                    client_id: order.client_id,
                    order_id: Some(order.id),
                    subscription_id: None,
                    status: store::RedemptionStatus::Used,
                    reserved_until: None,
                },
            )
            .await?;
        }
    }
    Ok(())
}

pub async fn reserve(
    ctx: &ModuleContext,
    order: &Order,
    until: DateTime<Utc>,
) -> Result<Option<i64>, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let id = hold(&mut tx, order, Some(until)).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn release(ctx: &ModuleContext, order_id: OrderId) -> Result<bool, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    Ok(store::release_order(&mut conn, order_id, store::RedemptionStatus::Reserved).await? > 0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Activation {
    pub code: String,
    pub days: u32,
    pub subscription_id: Option<SubscriptionId>,
}

async fn hold_days(
    ctx: &ModuleContext,
    client_id: ClientId,
    code: &str,
    subscription_id: SubscriptionId,
) -> Result<(PromoCode, u32, i64), PromoError> {
    let mut tx = ctx.store.begin().await?;
    let subscription = match tx.subscriptions().get(subscription_id).await {
        Ok(subscription) => subscription,
        Err(StoreError::NotFound(_)) => {
            return Err(PromoError::Rejected(PromoRejection::NoSubscription));
        }
        Err(err) => return Err(err.into()),
    };
    if subscription.client_id != client_id
        || subscription.ended_at.is_some()
        || subscription.remna.is_none()
    {
        return Err(PromoError::Rejected(PromoRejection::NoSubscription));
    }
    let promo = store::by_code(&mut tx, code, true)
        .await?
        .ok_or(PromoError::Rejected(PromoRejection::NotFound))?;
    owned(&promo, client_id).map_err(PromoError::Rejected)?;
    let now = db_now(&mut tx).await?;
    let usage = store::usage(&mut tx, promo.id, client_id, now, &[]).await?;
    admissible(&mut tx, &promo, &usage, client_id, now, Purpose::Activate).await?;
    let PromoKind::Days { days } = promo.kind else {
        return Err(PromoError::Rejected(PromoRejection::DiscountCode));
    };
    let redemption = store::insert_redemption(
        &mut tx,
        &store::NewRedemption {
            promo_id: promo.id,
            client_id,
            order_id: None,
            subscription_id: Some(subscription_id),
            status: store::RedemptionStatus::Reserved,
            reserved_until: Some(now + Duration::minutes(ACTIVATION_HOLD_MINUTES)),
        },
    )
    .await?
    .ok_or(ModuleError::Core("промокод не зарезервирован".into()))?;
    tx.commit().await?;
    Ok((promo, days, redemption))
}

pub async fn activate(
    ctx: &ModuleContext,
    client_id: ClientId,
    raw: &str,
    subscription_id: SubscriptionId,
) -> Result<Activation, PromoError> {
    activate_from(ctx, client_id, None, raw, subscription_id).await
}

pub async fn activate_from(
    ctx: &ModuleContext,
    client_id: ClientId,
    address: Option<IpAddr>,
    raw: &str,
    subscription_id: SubscriptionId,
) -> Result<Activation, PromoError> {
    let code = normalize_code(raw).ok_or(PromoError::Rejected(PromoRejection::NotFound))?;
    let ctx = ctx.clone();
    detached(async move { activate_now(&ctx, client_id, address, &code, subscription_id).await })
        .await
}

async fn activate_now(
    ctx: &ModuleContext,
    client_id: ClientId,
    address: Option<IpAddr>,
    code: &str,
    subscription_id: SubscriptionId,
) -> Result<Activation, PromoError> {
    if !crate::catalog::antibot::promo_allowed(ctx, client_id).await? {
        return Err(PromoError::Rejected(PromoRejection::Protected));
    }
    let attempt = {
        let mut conn = ctx.store.conn().await?;
        let now = db_now(&mut conn).await?;
        admit(&mut conn, client_id, address, now).await?
    };
    let held = hold_days(ctx, client_id, code, subscription_id).await;
    settle_attempt(ctx, &attempt, &held).await;
    let (promo, days, redemption) = held?;
    let applied = ctx
        .core
        .add_days(subscription_id, days, &format!("промокод {}", promo.code))
        .await;
    let mut conn = ctx.store.conn().await?;
    match applied {
        Ok(()) => {
            store::set_status(&mut conn, redemption, store::RedemptionStatus::Used).await?;
            Ok(Activation {
                code: promo.code,
                days,
                subscription_id: Some(subscription_id),
            })
        }
        Err(err) => {
            store::set_status(&mut conn, redemption, store::RedemptionStatus::Released).await?;
            Err(PromoError::Module(err))
        }
    }
}

async fn settle_attempt<T>(ctx: &ModuleContext, attempt: &Attempt, result: &Result<T, PromoError>) {
    if counted(result) {
        return;
    }
    let forgiven = match ctx.store.conn().await {
        Ok(mut conn) => forgive(&mut conn, attempt).await,
        Err(err) => Err(err),
    };
    if let Err(err) = forgiven {
        left_counted(attempt, &err);
    }
}

pub async fn activate_first(
    ctx: &ModuleContext,
    client_id: ClientId,
    raw: &str,
) -> Result<Activation, PromoError> {
    activate_first_from(ctx, client_id, None, raw).await
}

pub async fn activate_first_from(
    ctx: &ModuleContext,
    client_id: ClientId,
    address: Option<IpAddr>,
    raw: &str,
) -> Result<Activation, PromoError> {
    let code = normalize_code(raw).ok_or(PromoError::Rejected(PromoRejection::NotFound))?;
    let ctx = ctx.clone();
    detached(async move { activate_first_now(&ctx, client_id, address, &code).await }).await
}

async fn live_subscriptions(
    db: &mut impl Db,
    client_id: ClientId,
) -> Result<Vec<Subscription>, StoreError> {
    Ok(db
        .subscriptions()
        .by_client(client_id)
        .await?
        .into_iter()
        .filter(|s| s.ended_at.is_none())
        .collect())
}

async fn activate_first_now(
    ctx: &ModuleContext,
    client_id: ClientId,
    address: Option<IpAddr>,
    code: &str,
) -> Result<Activation, PromoError> {
    let ready: Vec<SubscriptionId> = {
        let mut conn = ctx.store.conn().await?;
        live_subscriptions(&mut conn, client_id)
            .await?
            .into_iter()
            .filter(|s| s.remna.is_some())
            .map(|s| s.id)
            .collect()
    };
    match ready.as_slice() {
        [] => {}
        [only] => return activate_now(ctx, client_id, address, code, *only).await,
        _ => return Err(PromoError::Rejected(PromoRejection::ChooseSubscription)),
    }
    if !crate::catalog::antibot::promo_allowed(ctx, client_id).await? {
        return Err(PromoError::Rejected(PromoRejection::Protected));
    }
    let attempt = {
        let mut conn = ctx.store.conn().await?;
        let now = db_now(&mut conn).await?;
        admit(&mut conn, client_id, address, now).await?
    };
    let started = start_subscription(ctx, client_id, code).await;
    settle_attempt(ctx, &attempt, &started).await;
    started
}

async fn start_subscription(
    ctx: &ModuleContext,
    client_id: ClientId,
    code: &str,
) -> Result<Activation, PromoError> {
    let mut tx = ctx.store.begin().await?;
    tx.lock(LockSpace::Client, client_id.0).await?;
    let promo = store::by_code(&mut tx, code, true)
        .await?
        .ok_or(PromoError::Rejected(PromoRejection::NotFound))?;
    owned(&promo, client_id).map_err(PromoError::Rejected)?;
    let now = db_now(&mut tx).await?;
    let usage = store::usage(&mut tx, promo.id, client_id, now, &[]).await?;
    admissible(&mut tx, &promo, &usage, client_id, now, Purpose::Activate).await?;
    let PromoKind::Days { days } = promo.kind else {
        return Err(PromoError::Rejected(PromoRejection::DiscountCode));
    };
    let Some(tariff_id) = promo.first_tariff_id else {
        return Err(PromoError::Rejected(PromoRejection::NoSubscription));
    };
    if !live_subscriptions(&mut tx, client_id).await?.is_empty()
        || store::subscription_coming(&mut tx, client_id).await?
    {
        return Err(PromoError::Rejected(PromoRejection::Preparing));
    }
    let period_id = match tx.tariffs().get(tariff_id).await {
        Ok(tariff) => first_period(&tariff).unwrap_or(PeriodId(0)),
        Err(StoreError::NotFound(_)) => PeriodId(0),
        Err(err) => return Err(err.into()),
    };
    let grant = SubscriptionGrant {
        client_id,
        module: ModuleId::Promo,
        reference: format!("promo_code:{}", promo.id),
        label: promo.label(),
        spec: GrantSpec::Tariff {
            tariff_id,
            period_id,
            days,
        },
        target: GrantTarget::New,
    };
    let granted = ctx
        .core
        .grant_subscription(&mut tx, &grant)
        .await?
        .map_err(PromoError::Grant)?;
    store::insert_redemption(
        &mut tx,
        &store::NewRedemption {
            promo_id: promo.id,
            client_id,
            order_id: Some(granted.order_id),
            subscription_id: granted.subscription_id,
            status: store::RedemptionStatus::Used,
            reserved_until: None,
        },
    )
    .await?
    .ok_or(ModuleError::Core("промокод не записан".into()))?;
    tx.commit().await?;
    Ok(Activation {
        code: promo.code,
        days,
        subscription_id: granted.subscription_id,
    })
}

fn first_period(tariff: &Tariff) -> Option<PeriodId> {
    tariff
        .periods
        .iter()
        .find(|p| p.active)
        .or_else(|| tariff.periods.first())
        .map(|p| p.id)
}

pub fn from_promo_code(order: &Order) -> bool {
    matches!(
        order.intent,
        PurchaseIntent::ModuleGrant {
            module: ModuleId::Promo,
            ..
        }
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewPromoValue {
    Percent { percent: u8 },
    Fixed { amount: String },
    Days { days: u32 },
}

fn default_per_client() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NewPromo {
    pub code: String,
    #[serde(flatten)]
    pub value: NewPromoValue,
    #[serde(default)]
    pub max_uses: Option<u32>,
    #[serde(default = "default_per_client")]
    pub per_client: u32,
    #[serde(default)]
    pub valid_from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub valid_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub first_purchase_only: bool,
    #[serde(default)]
    pub tariff_ids: Vec<TariffId>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub first_tariff_id: Option<TariffId>,
    #[serde(default)]
    pub scope: PromoScope,
    #[serde(default)]
    pub others_only: bool,
}

fn invalid(message: impl Into<String>) -> ModuleError {
    ModuleError::Invalid(message.into())
}

pub fn validate_new(
    new: &NewPromo,
    currency: Currency,
) -> Result<(String, PromoKind), ModuleError> {
    let code = normalize_code(&new.code).ok_or_else(|| invalid(format!("код — {CODE_RULE}")))?;
    let kind = match &new.value {
        NewPromoValue::Percent { percent } if (1..=100).contains(percent) => {
            PromoKind::Percent { percent: *percent }
        }
        NewPromoValue::Percent { .. } => return Err(invalid("скидка — от 1 до 100 %")),
        NewPromoValue::Fixed { amount } => {
            let minor = parse_units(amount.trim(), PayCurrency::from(currency))
                .filter(|m| *m > 0)
                .ok_or_else(|| invalid("сумма скидки указана неверно"))?;
            if minor % currency.rounding_step() != 0 {
                return Err(invalid("в рублях скидка задаётся целыми рублями"));
            }
            PromoKind::Fixed {
                amount: Money::new(minor, currency),
            }
        }
        NewPromoValue::Days { days } if (1..=MAX_DAYS).contains(days) => {
            PromoKind::Days { days: *days }
        }
        NewPromoValue::Days { .. } => return Err(invalid("дней — от 1 до 3650")),
    };
    if new.max_uses == Some(0) {
        return Err(invalid("лимит использований должен быть больше нуля"));
    }
    if new.per_client == 0 {
        return Err(invalid("лимит на клиента должен быть больше нуля"));
    }
    if let (Some(from), Some(until)) = (new.valid_from, new.valid_until)
        && until <= from
    {
        return Err(invalid("срок окончания раньше начала"));
    }
    if new.note.as_deref().is_some_and(|n| n.chars().count() > 500) {
        return Err(invalid("заметка длиннее 500 символов"));
    }
    if matches!(kind, PromoKind::Days { .. }) && !new.tariff_ids.is_empty() {
        return Err(invalid("промокод на дни не привязывается к тарифам"));
    }
    if new.first_tariff_id.is_some() && !matches!(kind, PromoKind::Days { .. }) {
        return Err(invalid(
            "тариф для первой подписки задаётся только промокоду на дни",
        ));
    }
    scope::validate(new, kind)?;
    Ok((code, kind))
}

pub async fn create(
    ctx: &ModuleContext,
    new: &NewPromo,
    by: Option<AdminId>,
) -> Result<PromoCode, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let currency = installation_currency(&mut tx).await?;
    let (code, kind) = validate_new(new, currency)?;
    if store::by_code(&mut tx, &code, false).await?.is_some() {
        return Err(invalid(format!("промокод {code} уже есть")));
    }
    if !store::tariffs_exist(&mut tx, &new.tariff_ids).await? {
        return Err(invalid("среди тарифов есть несуществующий"));
    }
    if let Some(id) = new.first_tariff_id {
        let tariff = match tx.tariffs().get(id).await {
            Ok(tariff) => tariff,
            Err(StoreError::NotFound(_)) => {
                return Err(invalid("тарифа для первой подписки нет, выберите другой"));
            }
            Err(err) => return Err(err.into()),
        };
        if tariff.squads.is_empty() || first_period(&tariff).is_none() {
            return Err(invalid(
                "у тарифа для первой подписки нет серверов или сроков, выберите другой",
            ));
        }
    }
    let created = store::create(&mut tx, &code, kind, new, by).await?;
    tx.commit().await?;
    Ok(created)
}

pub const PRIZE_PREFIX: &str = "WIN-";
pub const SALE_PREFIX: &str = "SALE-";
pub const SALE_PERCENT_MAX: u8 = 90;
const PERSONAL_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn personal_code_text(prefix: &str) -> String {
    use rand::Rng;
    let mut rng = rand::rngs::OsRng;
    let tail: String = (0..8)
        .map(|_| char::from(PERSONAL_ALPHABET[rng.gen_range(0..PERSONAL_ALPHABET.len())]))
        .collect();
    format!("{prefix}{tail}")
}

pub async fn issue_personal(
    db: &mut impl Db,
    kind: PromoKind,
    valid_until: Option<DateTime<Utc>>,
    note: &str,
    owner: ClientId,
) -> Result<PromoCode, ModuleError> {
    issue_owned(db, PRIZE_PREFIX, kind, valid_until, note, owner).await
}

pub async fn issue_sale(
    db: &mut impl Db,
    kind: PromoKind,
    valid_until: DateTime<Utc>,
    note: &str,
    owner: ClientId,
) -> Result<PromoCode, ModuleError> {
    issue_owned(db, SALE_PREFIX, kind, Some(valid_until), note, owner).await
}

async fn issue_owned(
    db: &mut impl Db,
    prefix: &str,
    kind: PromoKind,
    valid_until: Option<DateTime<Utc>>,
    note: &str,
    owner: ClientId,
) -> Result<PromoCode, ModuleError> {
    let value = match kind {
        PromoKind::Percent { percent } => NewPromoValue::Percent { percent },
        PromoKind::Fixed { amount } => NewPromoValue::Fixed {
            amount: amount.minor.to_string(),
        },
        PromoKind::Days { days } => NewPromoValue::Days { days },
    };
    for _ in 0..8 {
        let code = personal_code_text(prefix);
        let new = NewPromo {
            code: code.clone(),
            value: value.clone(),
            max_uses: Some(1),
            per_client: 1,
            valid_from: None,
            valid_until,
            first_purchase_only: false,
            tariff_ids: Vec::new(),
            note: Some(note.chars().take(500).collect()),
            first_tariff_id: None,
            scope: PromoScope::Own,
            others_only: false,
        };
        if let Some(created) = store::create_if_free(db, &code, kind, &new, owner).await? {
            return Ok(created);
        }
    }
    Err(ModuleError::Core(
        "не удалось придумать свободный промокод".into(),
    ))
}

pub async fn list(
    ctx: &ModuleContext,
    filter: ListFilter,
    page: PageRequest,
) -> Result<Page<PromoListItem>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let now = db_now(&mut conn).await?;
    Ok(store::list(&mut conn, filter, page, now).await?)
}

pub async fn set_active(
    ctx: &ModuleContext,
    id: i64,
    active: bool,
) -> Result<PromoCode, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    store::set_active(&mut conn, id, active)
        .await?
        .ok_or(ModuleError::NotFound("промокод"))
}

async fn on_paid(ctx: &ModuleContext, order_id: OrderId) -> Result<(), ModuleError> {
    let mut tx = ctx.store.begin().await?;
    if store::mark_order_used(&mut tx, order_id).await? == 0
        && store::redemption_for_order(&mut tx, order_id)
            .await?
            .is_none()
    {
        let order = tx.orders().get(order_id).await?;
        if let Some((promo_id, _)) = promo_in_quote(&order.quote) {
            store::insert_redemption(
                &mut tx,
                &store::NewRedemption {
                    promo_id,
                    client_id: order.client_id,
                    order_id: Some(order_id),
                    subscription_id: None,
                    status: store::RedemptionStatus::Used,
                    reserved_until: None,
                },
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

async fn on_refunded(
    ctx: &ModuleContext,
    payment_id: sn_domain::ids::PaymentId,
    order_id: OrderId,
) -> Result<(), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let payment = conn.payments().get(payment_id).await?;
    if payment.status == PaymentStatus::Refunded {
        store::release_order(&mut conn, order_id, store::RedemptionStatus::Used).await?;
    }
    Ok(())
}

pub struct PromoModule;

#[async_trait]
impl Module for PromoModule {
    fn id(&self) -> ModuleId {
        ModuleId::Promo
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn client_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::client(ctx))
    }

    fn bot_entries(&self) -> Vec<BotEntry> {
        vec![BotEntry {
            key: BOT_ENTRY,
            label: "Промокод",
            order: 30,
        }]
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![ScheduledTask {
            name: SETTLE_TASK,
            every: std::time::Duration::from_secs(600),
        }]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        if task != SETTLE_TASK {
            return Err(ModuleError::Invalid(format!("у модуля нет задачи {task}")));
        }
        let fixed = settle(ctx, 200).await?;
        if fixed > 0 {
            tracing::info!(
                orders = fixed,
                "промокоды: использования по оплаченным заказам досведены"
            );
        }
        Ok(())
    }

    async fn on_order_created(
        &self,
        _ctx: &ModuleContext,
        tx: &mut Tx,
        order: &Order,
        payment: &Payment,
    ) -> Result<(), ModuleError> {
        hold(tx, order, payment.expires_at).await.map(|_| ())
    }

    async fn on_order_paid(
        &self,
        _ctx: &ModuleContext,
        tx: &mut Tx,
        order: &Order,
        payment: &Payment,
    ) -> Result<(), ModuleError> {
        confirm(tx, order, payment).await
    }

    async fn on_order_canceled(
        &self,
        _ctx: &ModuleContext,
        tx: &mut Tx,
        order: &Order,
    ) -> Result<(), ModuleError> {
        let held = if from_promo_code(order) {
            store::RedemptionStatus::Used
        } else {
            store::RedemptionStatus::Reserved
        };
        store::release_order(tx, order.id, held).await?;
        Ok(())
    }

    async fn on_event(&self, ctx: &ModuleContext, event: &DomainEvent) -> Result<(), ModuleError> {
        match event {
            DomainEvent::PaymentPaid { order_id, .. } => on_paid(ctx, *order_id).await,
            DomainEvent::PaymentRefunded {
                payment_id,
                order_id,
                ..
            } => on_refunded(ctx, *payment_id, *order_id).await,
            _ => Ok(()),
        }
    }

    async fn quote_adjustments(
        &self,
        ctx: &ModuleContext,
        hook: &QuoteHook,
    ) -> Result<Vec<PriceAdjustment>, ModuleError> {
        self.quote_adjustments_from(ctx, hook, &QuoteOrigin::default())
            .await
    }

    async fn quote_adjustments_from(
        &self,
        ctx: &ModuleContext,
        hook: &QuoteHook,
        origin: &QuoteOrigin,
    ) -> Result<Vec<PriceAdjustment>, ModuleError> {
        let Some(raw) = hook
            .promo_code
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        else {
            return Ok(Vec::new());
        };
        let purpose = Purpose::Checkout {
            tariff: hook.tariff_id,
            currency: hook.currency,
        };
        match check_from(ctx, hook.client_id, origin.address, raw, purpose).await {
            Ok(promo) => Ok(promo.adjustment().into_iter().collect()),
            Err(PromoError::Rejected(rejection)) => {
                Err(ModuleError::Invalid(rejection.message().to_string()))
            }
            Err(PromoError::Grant(refusal)) => Err(ModuleError::Invalid(refusal.message)),
            Err(PromoError::Module(err)) => Err(err),
        }
    }
}
