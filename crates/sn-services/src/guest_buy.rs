use crate::Actor;
use crate::auth::{RequestMeta, new_token, token_hash};
use crate::checkout::{
    CartRequest, Channel, CheckoutRequest, CheckoutResult, ORDER_PLACEHOLDER, PublicOffer,
    parse_payer_phone, reachable,
};
use crate::device_links::{DeviceLink, LinkSource};
use crate::error::{ServiceError, ServiceResult};
use crate::limits::rules;
use crate::services::Services;
use crate::site_signup;
use crate::two_factor::{CabinetLogin, cabinet_session};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::ClientChannel;
use sn_domain::client::{
    IdentityKind, Locale, NewIdentity, RegistrationSource, deliverable_email, normalize_identity,
};
use sn_domain::events::DomainEvent;
use sn_domain::format;
use sn_domain::ids::{ClientId, OrderId, PeriodId, SubscriptionId, TariffId};
use sn_domain::jobs::{GuestNote, JobPayload};
use sn_domain::lang;
use sn_domain::mail_letters::{LOGIN_LINK, LetterId, MAIN_LINK, Values};
use sn_domain::money::{Amount, Money};
use sn_domain::order::{Order, OrderStatus, PurchaseIntent};
use sn_domain::payment::{Payment, PaymentStatus, RECURRING_METHOD};
use sn_domain::traffic::TrafficPolicy;
use sn_modules::catalog::antibot::signups::Refusal;
use sn_modules::catalog::promo;
use sn_modules::catalog::start_param::Utm;
use sn_payments::{CheckoutMethod, MethodsContext, PaymentError, ProviderKind};
use sn_store::{Db, GuestDraft, GuestPurchase, LockSpace, NewClient, StoreError, Tx};
use std::net::IpAddr;
use uuid::Uuid;

mod enter;
mod invitation;
mod join;
mod letters;
#[cfg(test)]
mod tests;

pub use enter::Entered;
pub use invitation::GuestInvitation;
pub use join::{JoinOffer, JoinWay};
pub use letters::LetterOutcome;

pub const NOT_FOUND: &str = "guest_buy.not_found";
pub const OFF: &str = "guest_buy.off";
pub const LOGIN_FIRST: &str = "guest_buy.login_first";
pub const SCREEN_HOURS: i64 = 24;
pub const LOGIN_DAYS: i64 = 7;
pub const SECRET_DAYS: i64 = 7;
pub const FORGET_DAYS: i64 = 30;
pub const EMAIL_CHANGES_MAX: i32 = 3;
const REUSE_LEFT: Duration = Duration::minutes(3);
const SECRET_LEN: usize = 64;
const ACCEPTED_MAX: usize = 16;

pub(crate) const REGISTRATION_NOTE: &str = "Покупка без регистрации";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GuestCart {
    pub tariff_id: TariffId,
    pub period_id: PeriodId,
    #[serde(default)]
    pub promo_code: Option<String>,
}

#[derive(Clone, Default)]
pub struct GuestCheckout {
    pub email: String,
    pub provider: String,
    pub method: Option<String>,
    pub accepted: Vec<String>,
    pub consent: Option<String>,
    pub utm: Option<Utm>,
    pub referral: Option<String>,
    pub captcha: Option<String>,
    pub phone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuestQuote {
    pub tariff: String,
    pub days: u32,
    pub devices: u32,
    pub traffic: TrafficPolicy,
    pub price: Money,
    pub total: Money,
    pub promo_code: Option<String>,
    pub methods: Vec<CheckoutMethod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invitation: Option<GuestInvitation>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct GuestStarted {
    pub order_id: Uuid,
    pub pay_url: String,
    #[serde(skip)]
    pub secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestState {
    Waiting,
    Preparing,
    Ready,
    Review,
    Failed,
    Refunded,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LetterState {
    Queued,
    Sent,
    Failed,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct GuestOrder {
    pub state: GuestState,
    pub number: i64,
    pub tariff: Option<String>,
    pub tariff_id: Option<TariffId>,
    pub period_id: Option<PeriodId>,
    pub days: u32,
    pub devices: Option<u32>,
    pub amount: Amount,
    pub email: Option<String>,
    pub payment_id: Option<Uuid>,
    pub pay_url: Option<String>,
    pub expire_at: Option<DateTime<Utc>>,
    pub key: Option<String>,
    pub letter: Option<LetterState>,
    pub can_change: bool,
    pub entered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuestCard {
    pub email: Option<String>,
    pub order_id: Option<OrderId>,
    pub paid_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub letter: Option<LetterState>,
    pub letter_sent_at: Option<DateTime<Utc>>,
    pub letter_error: Option<String>,
    pub entered_at: Option<DateTime<Utc>>,
    pub owner_id: Option<ClientId>,
}

pub(crate) struct Delivered {
    pub id: SubscriptionId,
    pub url: String,
    pub expire_at: Option<DateTime<Utc>>,
}

fn rejected(code: &'static str, message: &'static str) -> ServiceError {
    ServiceError::rejected(code, message)
}

fn not_found() -> ServiceError {
    rejected(
        NOT_FOUND,
        "Эта страница открывается только в том браузере, где оформляли покупку. Ключ можно получить ещё раз на почту",
    )
}

fn login_first(message: &'static str) -> ServiceError {
    rejected(LOGIN_FIRST, message)
}

pub fn delivery_email(raw: &str) -> ServiceResult<String> {
    normalize_identity(IdentityKind::Email, raw)
        .ok()
        .filter(|email| deliverable_email(email))
        .ok_or_else(|| {
            rejected(
                "guest_buy.email",
                "Похоже, в почте опечатка: нужен адрес вида name@example.com",
            )
        })
}

fn secret_of(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim)
        .filter(|raw| raw.len() == SECRET_LEN && raw.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn lock_id(hash: &[u8]) -> i64 {
    let mut head = [0u8; 8];
    for (slot, byte) in head.iter_mut().zip(hash) {
        *slot = *byte;
    }
    i64::from_be_bytes(head)
}

pub(crate) fn letter_state(purchase: &GuestPurchase) -> Option<LetterState> {
    purchase.paid_at?;
    Some(if purchase.letter_error.is_some() {
        LetterState::Failed
    } else if purchase.letter_sent_at.is_some() {
        LetterState::Sent
    } else {
        LetterState::Queued
    })
}

pub(crate) async fn queue_letter(
    tx: &mut Tx,
    purchase_id: i64,
    note: GuestNote,
) -> ServiceResult<()> {
    tx.jobs()
        .enqueue(&JobPayload::GuestLetter { purchase_id, note }, None)
        .await?;
    Ok(())
}

pub(crate) async fn paid(tx: &mut Tx, order: &Order, now: DateTime<Utc>) -> ServiceResult<()> {
    let Some(purchase) = tx.guest_purchases().by_client(order.client_id).await? else {
        return Ok(());
    };
    if !tx.guest_purchases().paid(&purchase, order.id, now).await? {
        return Ok(());
    }
    tx.events()
        .push(&DomainEvent::ClientRegistered {
            client_id: order.client_id,
            source: RegistrationSource::Web,
            start_param: purchase.start_param,
        })
        .await?;
    Ok(())
}

pub(crate) async fn delivered(
    tx: &mut Tx,
    order: &Order,
    now: DateTime<Utc>,
) -> ServiceResult<bool> {
    let Some(purchase) = tx.guest_purchases().by_client(order.client_id).await? else {
        return Ok(false);
    };
    tx.guest_purchases().delivered(purchase.id, now).await?;
    if !purchase.is_open() {
        return Ok(false);
    }
    queue_letter(tx, purchase.id, GuestNote::Key).await?;
    Ok(true)
}

pub(crate) async fn refunded(
    tx: &mut Tx,
    client_id: ClientId,
    amount: Amount,
) -> ServiceResult<()> {
    if let Some(purchase) = tx.guest_purchases().by_client(client_id).await?
        && purchase.is_open()
    {
        queue_letter(tx, purchase.id, GuestNote::Refund { amount }).await?;
    }
    Ok(())
}

pub struct GuestBuy<'a> {
    services: &'a Services,
}

impl<'a> GuestBuy<'a> {
    pub fn new(services: &'a Services) -> Self {
        GuestBuy { services }
    }

    fn external_methods(&self, total: Money) -> Vec<CheckoutMethod> {
        let registry = self.services.payments();
        let found = sn_payments::plain_methods(registry.checkout_methods(&MethodsContext {
            currency: total.currency,
            total,
            stars_total: None,
            balance: None,
            channel: Some(ClientChannel::Cabinet),
        }));
        self.usable(reachable(registry, found, false))
    }

    fn usable(&self, methods: Vec<CheckoutMethod>) -> Vec<CheckoutMethod> {
        let registry = self.services.payments();
        methods
            .into_iter()
            .filter(|m| {
                m.kind == ProviderKind::External
                    && m.unavailable.is_none()
                    && m.method.as_deref() != Some(RECURRING_METHOD)
                    && registry
                        .get(m.provider)
                        .is_none_or(|provider| !provider.needs_telegram())
            })
            .map(|mut m| {
                m.needs_email = false;
                m.receipt_optional = false;
                m
            })
            .collect()
    }

    fn base(&self) -> Option<String> {
        crate::bot_webhook::https_base(self.services.settings().public_url.as_deref())
    }

    pub fn missing(&self) -> Option<&'static str> {
        if !self.services.mail().available() {
            return Some("Сначала настройте отправку писем: ключ приходит на почту");
        }
        if self.base().is_none() {
            return Some("Сначала укажите адрес сервиса с https: на него ведут ссылки из письма");
        }
        let registry = self.services.payments();
        let currency = self.services.settings().currency;
        let ready = registry.providers().iter().any(|provider| {
            provider.kind() == ProviderKind::External
                && !provider.needs_telegram()
                && registry.available_in(provider.id(), Some(ClientChannel::Cabinet), currency)
                && registry.allowed_in(provider.id(), ClientChannel::Cabinet)
        });
        (!ready).then_some(
            "Сначала включите для сайта хотя бы один способ оплаты: баланс и звёзды без входа не работают",
        )
    }

    pub fn open(&self) -> bool {
        self.services.settings().client_access.guest_buy && self.missing().is_none()
    }

    fn ensure_open(&self) -> ServiceResult<()> {
        if self.open() {
            Ok(())
        } else {
            Err(rejected(
                OFF,
                "Покупка без регистрации сейчас недоступна. Войдите в кабинет, чтобы купить подписку",
            ))
        }
    }

    async fn offer(&self, cart: &GuestCart) -> ServiceResult<(PublicOffer, usize)> {
        let offers = self.services.checkout().public_catalog().await?;
        offers
            .into_iter()
            .find(|offer| offer.tariff.id == cart.tariff_id)
            .and_then(|offer| {
                let at = offer
                    .periods
                    .iter()
                    .position(|period| period.period_id == cart.period_id)?;
                Some((offer, at))
            })
            .ok_or_else(|| {
                rejected(
                    "guest_buy.tariff",
                    "Этот тариф больше не продаётся. Обновите страницу и выберите другой",
                )
            })
    }

    async fn admit(&self, captcha: Option<&str>, meta: &RequestMeta) -> ServiceResult<()> {
        let limits = self.services.limits();
        let refusal = if limits.hit(rules::GUEST_BUY_ALL, "panel").await.is_err() {
            Some(Refusal::Minute)
        } else {
            let ip = meta.ip.as_deref();
            let near = limits.hit_ip(rules::GUEST_BUY_IP, ip).await.is_err();
            let wide = limits.hit_wide(rules::GUEST_BUY_WIDE, ip).await.is_err();
            (near || wide).then_some(Refusal::Minute)
        };
        match refusal {
            Some(refusal) => site_signup::over_limit(self.services, refusal, captcha, meta).await,
            None => Ok(()),
        }
    }

    async fn guest_promo(&self, raw: Option<&str>) -> ServiceResult<Option<String>> {
        let Some(code) = raw.map(str::trim).filter(|code| !code.is_empty()) else {
            return Ok(None);
        };
        let mut conn = self.services.store().conn().await?;
        if promo::first_purchase_only(&mut conn, code).await? {
            return Err(login_first(
                "Этот промокод действует только на первую покупку. Войдите или зарегистрируйтесь, чтобы его применить",
            ));
        }
        Ok(Some(code.to_string()))
    }

    async fn draft(
        &self,
        secret: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<(GuestPurchase, String)> {
        let now = self.services.now();
        let (secret, hash) = match secret_of(secret) {
            Some(secret) => (secret.to_string(), token_hash(secret)),
            None => new_token(),
        };
        let mut tx = self.services.store().begin().await?;
        tx.lock(LockSpace::GuestPurchase, lock_id(&hash)).await?;
        if let Some(found) = tx.guest_purchases().draft(&hash).await? {
            tx.commit().await?;
            return Ok((found, secret));
        }
        let client = tx
            .clients()
            .create(&NewClient {
                locale: self.services.locale_of(lang::current()),
                registration_source: RegistrationSource::Web,
                note: Some(REGISTRATION_NOTE.into()),
            })
            .await?;
        let purchase = tx.guest_purchases().create(client.id, &hash, now).await?;
        tx.commit().await?;
        tracing::debug!(client = %client.id, ip = meta.ip.is_some(), "покупка без регистрации начата");
        Ok((purchase, secret))
    }

    pub async fn quote(
        &self,
        cart: &GuestCart,
        secret: Option<&str>,
        captcha: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<(GuestQuote, Option<String>)> {
        self.ensure_open()?;
        let (offer, at) = self.offer(cart).await?;
        let period = &offer.periods[at];
        let promo = self.guest_promo(cart.promo_code.as_deref()).await?;
        let mut quote = GuestQuote {
            tariff: offer.tariff.name.clone(),
            days: period.days,
            devices: offer.tariff.devices.included,
            traffic: TrafficPolicy {
                limit_bytes: period
                    .traffic_limit_bytes
                    .or(offer.tariff.traffic.limit_bytes),
                ..offer.tariff.traffic
            },
            price: period.price,
            total: period.price,
            promo_code: None,
            methods: self.external_methods(period.price),
            invitation: None,
        };
        let Some(code) = promo else {
            return Ok((quote, None));
        };
        self.admit(captcha, meta).await?;
        let (purchase, secret) = self.draft(secret, meta).await?;
        let view = self
            .services
            .checkout()
            .asks_phone()
            .quote_for(
                purchase.client_id,
                &self.cart(cart, Some(code.clone())),
                address(meta),
                Some(ClientChannel::Cabinet),
            )
            .await?;
        if view.quote.is_free() {
            return Err(free());
        }
        quote.total = view.quote.total;
        quote.promo_code = Some(code);
        quote.methods = self.usable(view.methods);
        Ok((quote, Some(secret)))
    }

    fn cart(&self, cart: &GuestCart, promo_code: Option<String>) -> CartRequest {
        CartRequest {
            tariff_id: cart.tariff_id,
            period_id: cart.period_id,
            extra_devices: 0,
            subscription_id: None,
            promo_code,
        }
    }

    pub async fn start(
        &self,
        cart: &GuestCart,
        form: &GuestCheckout,
        secret: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<GuestStarted> {
        self.ensure_open()?;
        let email = delivery_email(&form.email)?;
        self.services
            .consents()
            .check_payment(ClientChannel::Cabinet, &form.accepted)?;
        self.offer(cart).await?;
        let promo = self.guest_promo(cart.promo_code.as_deref()).await?;
        let method = form
            .method
            .as_deref()
            .map(str::trim)
            .filter(|method| !method.is_empty());
        if method == Some(RECURRING_METHOD)
            || self
                .services
                .payments()
                .get(&form.provider)
                .is_none_or(|provider| provider.kind() != ProviderKind::External)
        {
            return Err(rejected(
                "checkout.method_unavailable",
                "Этот способ оплаты сейчас недоступен. Выберите другой",
            ));
        }
        let payer_phone = parse_payer_phone(form.phone.as_deref())?;
        let by_phone = self
            .services
            .payments()
            .get(&form.provider)
            .is_some_and(|provider| provider.needs_phone(method));
        if by_phone && payer_phone.is_none() {
            return Err(PaymentError::PhoneRequired.into());
        }
        self.admit(form.captcha.as_deref(), meta).await?;
        let (purchase, secret) = self.draft(secret, meta).await?;
        let cart = self.cart(cart, promo);
        let view = self
            .services
            .checkout()
            .asks_phone()
            .quote_for(
                purchase.client_id,
                &cart,
                address(meta),
                Some(ClientChannel::Cabinet),
            )
            .await?;
        if view.quote.is_free() {
            return Err(free());
        }
        self.remember(&purchase, &email, form, meta).await?;
        if !by_phone
            && let Some((order_id, pay_url)) = self
                .same_invoice(&purchase, &cart, &form.provider, method, view.quote.total)
                .await?
        {
            return Ok(GuestStarted {
                order_id,
                pay_url,
                secret,
            });
        }
        let request = CheckoutRequest {
            cart,
            provider: form.provider.clone(),
            method: method.map(str::to_string),
            channel: Channel::Cabinet,
            return_url: self
                .base()
                .map(|base| format!("{base}/buy/order/{ORDER_PLACEHOLDER}")),
        };
        let started = Box::pin(
            self.services
                .checkout()
                .forget_card(true)
                .payer_phone(payer_phone)
                .start_from(purchase.client_id, &request, address(meta)),
        )
        .await?;
        let CheckoutResult::Redirect {
            order_id, pay_url, ..
        } = started
        else {
            return Err(ServiceError::Internal(
                "покупка без регистрации завершилась без счёта".into(),
            ));
        };
        let mut conn = self.services.store().conn().await?;
        let order = conn.orders().by_public_id(order_id).await?;
        conn.guest_purchases()
            .attach_order(purchase.id, order.id)
            .await?;
        Ok(GuestStarted {
            order_id,
            pay_url,
            secret,
        })
    }

    async fn remember(
        &self,
        purchase: &GuestPurchase,
        email: &str,
        form: &GuestCheckout,
        meta: &RequestMeta,
    ) -> ServiceResult<()> {
        let start_param = crate::utm_tracking::site_param(form.utm.as_ref());
        let referral = form
            .referral
            .as_deref()
            .and_then(crate::login::referral_code);
        let accepted: Vec<String> = form
            .accepted
            .iter()
            .take(ACCEPTED_MAX)
            .map(|version| version.chars().take(64).collect())
            .collect();
        self.services
            .clients()
            .set_receipt_email(purchase.client_id, email, Actor::Client(purchase.client_id))
            .await?;
        let mut tx = self.services.store().begin().await?;
        tx.guest_purchases()
            .fill(
                purchase.id,
                &GuestDraft {
                    email: Some(email),
                    start_param: start_param.as_deref(),
                    referral: referral.as_deref(),
                    accepted: &accepted,
                },
            )
            .await?;
        self.services
            .consents()
            .signed_up(&mut tx, purchase.client_id, form.consent.as_deref(), meta)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn same_invoice(
        &self,
        purchase: &GuestPurchase,
        cart: &CartRequest,
        provider: &str,
        method: Option<&str>,
        total: Money,
    ) -> ServiceResult<Option<(Uuid, String)>> {
        let mut conn = self.services.store().conn().await?;
        let Some(purchase) = conn
            .guest_purchases()
            .by_client(purchase.client_id)
            .await?
            .filter(|found| found.paid_at.is_none())
        else {
            return Ok(None);
        };
        let Some(order_id) = purchase.order_id else {
            return Ok(None);
        };
        let order = conn.orders().get(order_id).await?;
        let same_cart = matches!(
            &order.intent,
            PurchaseIntent::Subscription { tariff_id, period_id, extra_devices: 0, .. }
                if *tariff_id == cart.tariff_id && *period_id == cart.period_id
        );
        if order.status != OrderStatus::Pending || !same_cart || order.quote.total != total {
            return Ok(None);
        }
        let fresh = self.services.now() + REUSE_LEFT;
        let found = conn
            .payments()
            .for_order(order.id)
            .await?
            .into_iter()
            .find(|payment| {
                payment.status == PaymentStatus::Pending
                    && payment.provider.as_str() == provider
                    && payment.pay_method.as_deref() == method
                    && payment.pay_url.is_some()
                    && payment.expires_at.is_some_and(|at| at > fresh)
            });
        Ok(found.map(|payment| (order.public_id, self.pay_link(&payment))))
    }

    fn pay_link(&self, payment: &Payment) -> String {
        match self.base() {
            Some(base) => format!("{base}/api/pay/{}", payment.public_id),
            None => payment.pay_url.clone().unwrap_or_default(),
        }
    }

    async fn own(
        &self,
        secret: Option<&str>,
        order: Uuid,
    ) -> ServiceResult<(GuestPurchase, Order)> {
        let hash = secret_of(secret).map(token_hash).ok_or_else(not_found)?;
        let mut conn = self.services.store().conn().await?;
        let purchase = conn
            .guest_purchases()
            .by_secret(&hash, order)
            .await?
            .ok_or_else(not_found)?;
        let order = conn.orders().by_public_id(order).await?;
        Ok((purchase, order))
    }

    fn shown(&self, purchase: &GuestPurchase) -> bool {
        purchase
            .paid_at
            .is_none_or(|at| at + Duration::hours(SCREEN_HOURS) > self.services.now())
    }

    pub async fn order(&self, secret: Option<&str>, order: Uuid) -> ServiceResult<GuestOrder> {
        let (purchase, order) = self.own(secret, order).await?;
        let (payment, blocked) = {
            let mut conn = self.services.store().conn().await?;
            let mut payments = conn.payments().for_order(order.id).await?;
            let blocked = conn.clients().get(purchase.client_id).await?.is_blocked();
            payments.sort_by_key(|payment| (payment.status.is_paid_like(), payment.id));
            (payments.pop(), blocked)
        };
        let shown = self.shown(&purchase);
        let open = shown && purchase.entered_at.is_none() && purchase.owner_id.is_none();
        let settled = payment
            .as_ref()
            .is_some_and(|payment| payment.status.is_paid_like());
        let mut state = match order.status {
            OrderStatus::Pending
                if payment
                    .as_ref()
                    .is_some_and(|p| p.status == PaymentStatus::Pending) =>
            {
                GuestState::Waiting
            }
            OrderStatus::Pending | OrderStatus::Canceled if settled => GuestState::Preparing,
            OrderStatus::Pending | OrderStatus::Canceled => GuestState::Failed,
            OrderStatus::Paid => GuestState::Preparing,
            OrderStatus::Review => GuestState::Review,
            OrderStatus::Refunded => GuestState::Refunded,
            OrderStatus::Fulfilled if !open || blocked => GuestState::Closed,
            OrderStatus::Fulfilled => GuestState::Ready,
        };
        let mut delivered = None;
        if state == GuestState::Ready {
            match self.delivered_subscription(&order).await {
                Ok(Some(found)) => delivered = Some(found),
                Ok(None) => state = GuestState::Preparing,
                Err(err) => {
                    tracing::warn!(order = %order.id, error = %err, "ключ гостевой покупки пока не прочитан");
                    state = GuestState::Preparing;
                }
            }
        }
        let waiting = state == GuestState::Waiting;
        let (tariff_id, period_id) = match &order.intent {
            PurchaseIntent::Subscription {
                tariff_id,
                period_id,
                ..
            } => (Some(*tariff_id), Some(*period_id)),
            _ => (None, None),
        };
        Ok(GuestOrder {
            state,
            number: order.id.0,
            tariff: order.snapshot.as_ref().map(|s| s.name.clone()),
            tariff_id,
            period_id,
            days: order.quote.days,
            devices: order.snapshot.as_ref().map(|s| s.devices_included),
            amount: payment
                .as_ref()
                .map_or_else(|| order.quote.total.into(), |payment| payment.amount),
            email: purchase.email.clone().filter(|_| open),
            payment_id: payment
                .as_ref()
                .map(|payment| payment.public_id)
                .filter(|_| waiting),
            pay_url: payment
                .as_ref()
                .filter(|payment| waiting && payment.pay_url.is_some())
                .map(|payment| self.pay_link(payment)),
            expire_at: delivered.as_ref().and_then(|found| found.expire_at),
            key: delivered.map(|found| found.url),
            letter: letter_state(&purchase).filter(|_| open),
            can_change: open
                && purchase.email_changes < EMAIL_CHANGES_MAX
                && !matches!(state, GuestState::Refunded | GuestState::Failed),
            entered: purchase.entered_at.is_some() || purchase.owner_id.is_some(),
        })
    }

    pub(crate) async fn delivered_subscription(
        &self,
        order: &Order,
    ) -> ServiceResult<Option<Delivered>> {
        let Some(id) = order.subscription_id else {
            return Ok(None);
        };
        let view = self
            .services
            .subscriptions()
            .view(id, Actor::System, true)
            .await?;
        Ok(view.subscription_url.map(|url| Delivered {
            id,
            url,
            expire_at: view.subscription.mirror.expire_at,
        }))
    }

    pub async fn open_link(&self, secret: Option<&str>, order: Uuid) -> ServiceResult<DeviceLink> {
        let view = self.order(secret, order).await?;
        let (_, order) = self.own(secret, order).await?;
        let id = order
            .subscription_id
            .filter(|_| view.state == GuestState::Ready)
            .ok_or_else(not_found)?;
        self.services
            .limits()
            .hit(rules::GUEST_OPEN_ORDER, &order.id.0.to_string())
            .await?;
        self.services
            .device_links()
            .issue(id, LinkSource::Checkout)
            .await
    }

    fn ensure_changeable(&self, purchase: &GuestPurchase) -> ServiceResult<()> {
        if purchase.entered_at.is_some() || purchase.owner_id.is_some() {
            return Err(rejected(
                "guest_buy.entered",
                "В кабинет по письму уже вошли, поэтому здесь почту не изменить. Сделайте это в кабинете",
            ));
        }
        if !self.shown(purchase) {
            return Err(not_found());
        }
        Ok(())
    }

    pub async fn resend(&self, secret: Option<&str>, order: Uuid) -> ServiceResult<()> {
        let (purchase, _) = self.own(secret, order).await?;
        self.ensure_changeable(&purchase)?;
        if purchase.delivered_at.is_none() {
            return Err(rejected(
                "guest_buy.not_ready",
                "Подписка ещё готовится. Письмо придёт, как только она будет готова",
            ));
        }
        let email = purchase.email.as_deref().unwrap_or_default();
        self.pace_letters(email).await?;
        let mut tx = self.services.store().begin().await?;
        queue_letter(&mut tx, purchase.id, GuestNote::Key).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn pace_letters(&self, email: &str) -> ServiceResult<()> {
        let limits = self.services.limits();
        limits.hit(rules::GUEST_LETTER_ADDRESS, email).await?;
        limits
            .letters_sent("guest_letters", self.services.mail().codes_per_hour())
            .await
    }

    pub async fn change_email(
        &self,
        secret: Option<&str>,
        order: Uuid,
        raw: &str,
    ) -> ServiceResult<()> {
        let email = delivery_email(raw)?;
        let (purchase, order) = self.own(secret, order).await?;
        self.ensure_changeable(&purchase)?;
        if purchase.email.as_deref() == Some(email.as_str()) {
            return Ok(());
        }
        if purchase.email_changes >= EMAIL_CHANGES_MAX {
            return Err(rejected(
                "guest_buy.changes",
                "Почту уже меняли несколько раз. Напишите в поддержку, поможем получить ключ",
            ));
        }
        self.pace_letters(&email).await?;
        self.replace_email(&purchase, order.subscription_id, &email, Actor::System)
            .await
    }

    async fn replace_email(
        &self,
        purchase: &GuestPurchase,
        subscription: Option<SubscriptionId>,
        email: &str,
        actor: Actor,
    ) -> ServiceResult<()> {
        let delivered = subscription.filter(|_| purchase.delivered_at.is_some());
        if let Some(id) = delivered {
            self.services
                .subscriptions()
                .reissue_link(id, actor)
                .await?;
        }
        let mut tx = self.services.store().begin().await?;
        if !tx
            .guest_purchases()
            .change_email(purchase.id, email)
            .await?
        {
            return Err(rejected(
                "guest_buy.entered",
                "В кабинет по письму уже вошли, поэтому здесь почту не изменить. Сделайте это в кабинете",
            ));
        }
        if delivered.is_some() {
            queue_letter(&mut tx, purchase.id, GuestNote::Key).await?;
        }
        tx.commit().await?;
        self.services
            .clients()
            .set_receipt_email(purchase.client_id, email, actor)
            .await?;
        Ok(())
    }

    pub async fn resend_by_email(
        &self,
        raw: &str,
        captcha: Option<&str>,
        meta: &RequestMeta,
    ) -> ServiceResult<()> {
        let email = delivery_email(raw)?;
        let limits = self.services.limits();
        let ip = meta.ip.as_deref();
        let near = limits.hit_ip(rules::GUEST_RESEND_IP, ip).await.is_err();
        let wide = limits.hit_wide(rules::GUEST_BUY_WIDE, ip).await.is_err();
        if near || wide {
            site_signup::over_limit(self.services, Refusal::Minute, captcha, meta).await?;
        }
        self.pace_letters(&email).await?;
        let mut tx = self.services.store().begin().await?;
        tx.jobs()
            .enqueue(&JobPayload::GuestResend { email }, None)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn run_resend(&self, email: &str) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        let found = tx.guest_purchases().open_by_email(email).await?;
        for purchase in found
            .iter()
            .filter(|p| p.delivered_at.is_some() && p.owner_id.is_none())
            .take(5)
        {
            queue_letter(&mut tx, purchase.id, GuestNote::Key).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn card(&self, client_id: ClientId) -> ServiceResult<Option<GuestCard>> {
        let mut conn = self.services.store().conn().await?;
        let found = conn.guest_purchases().by_client(client_id).await?;
        Ok(found.map(|purchase| GuestCard {
            letter: letter_state(&purchase).filter(|_| purchase.delivered_at.is_some()),
            email: purchase.email,
            order_id: purchase.order_id,
            paid_at: purchase.paid_at,
            delivered_at: purchase.delivered_at,
            letter_sent_at: purchase.letter_sent_at,
            letter_error: purchase.letter_error,
            entered_at: purchase.entered_at,
            owner_id: purchase.owner_id,
        }))
    }

    async fn for_admin(&self, client_id: ClientId) -> ServiceResult<GuestPurchase> {
        let mut conn = self.services.store().conn().await?;
        conn.guest_purchases()
            .by_client(client_id)
            .await?
            .filter(GuestPurchase::is_open)
            .ok_or_else(|| {
                rejected(
                    "guest_buy.entered",
                    "Клиент уже вошёл в кабинет: почта меняется в его карточке как обычно",
                )
            })
    }

    pub async fn admin_resend(&self, client_id: ClientId, actor: Actor) -> ServiceResult<()> {
        let purchase = self.for_admin(client_id).await?;
        if purchase.delivered_at.is_none() {
            return Err(rejected(
                "guest_buy.not_ready",
                "Подписка ещё не выдана: письмо уйдёт само, как только она будет готова",
            ));
        }
        let mut tx = self.services.store().begin().await?;
        queue_letter(&mut tx, purchase.id, GuestNote::Key).await?;
        tx.audit()
            .record(&actor.audit(
                "guest_buy.resend",
                "client",
                Some(client_id.0),
                serde_json::json!({}),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn admin_change_email(
        &self,
        client_id: ClientId,
        raw: &str,
        actor: Actor,
    ) -> ServiceResult<()> {
        let email = delivery_email(raw)?;
        let purchase = self.for_admin(client_id).await?;
        if purchase.email.as_deref() == Some(email.as_str()) {
            return Ok(());
        }
        let subscription = {
            let mut conn = self.services.store().conn().await?;
            match purchase.order_id {
                Some(id) => conn.orders().get(id).await?.subscription_id,
                None => None,
            }
        };
        self.replace_email(&purchase, subscription, &email, actor)
            .await?;
        let mut tx = self.services.store().begin().await?;
        tx.audit()
            .record(&actor.audit(
                "guest_buy.email",
                "client",
                Some(client_id.0),
                serde_json::json!({ "email": sn_domain::client::mask_email(&email) }),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn forget_unpaid(&self) -> ServiceResult<u64> {
        let mut tx = self.services.store().begin().await?;
        let count = tx
            .guest_purchases()
            .forget_unpaid(self.services.now() - Duration::days(FORGET_DAYS))
            .await?;
        tx.commit().await?;
        Ok(count)
    }
}

fn address(meta: &RequestMeta) -> Option<IpAddr> {
    meta.ip.as_deref()?.trim().parse().ok()
}

fn free() -> ServiceError {
    login_first(
        "С этим промокодом платить не нужно. Войдите или зарегистрируйтесь, чтобы получить подписку",
    )
}
