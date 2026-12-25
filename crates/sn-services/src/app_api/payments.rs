use super::page::same_tariff;
use super::status::{AppSubscription, UserType, VpnProfile, limit_of, live};
use super::{AppApi, AppError, AppResult, RETURN_PATH, Refusal, Viewer, stamp};
use crate::Actor;
use crate::checkout::{
    CartRequest, Channel, CheckoutRequest, CheckoutResult, ClientOffer, TariffOffer,
    held_subscriptions,
};
use crate::error::ServiceError;
use crate::hidden_tariffs;
use crate::limits::rules;
use crate::renewal_plans::{self, OTHER_TARIFF};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Number;
use sn_domain::DomainError;
use sn_domain::access::ClientChannel;
use sn_domain::client::Locale;
use sn_domain::ids::{CategoryId, SubscriptionId};
use sn_domain::lang;
use sn_domain::money::{Amount, Money};
use sn_domain::order::{Order, OrderKind, OrderStatus, PurchaseIntent};
use sn_domain::payment::{Payment, PaymentStatus, RECURRING_METHOD};
use sn_domain::plan::{HeldSubscription, single_target};
use sn_domain::subscription::{Subscription, SubscriptionKind};
use sn_domain::tariff::PeriodOffer;
use sn_payments::{CheckoutMethod, MethodsContext, PaymentError, ProviderKind};
use sn_store::{Conn, Db, StoreError};
use std::net::IpAddr;
use uuid::Uuid;

const MONTHS_PRICE_FROM_DAYS: u32 = 60;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppOption {
    pub id: String,
    pub duration_days: u32,
    pub price: Number,
    pub price_per_month: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub traffic_limit_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppPlan {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub category: String,
    pub device_limit: Option<u32>,
    pub traffic_limit_bytes: Option<u64>,
    pub currency: &'static str,
    pub requires_account: bool,
    pub available: bool,
    pub replaces_subscription: bool,
    pub options: Vec<AppOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_extra_devices: Option<WithExtraDevices>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WithExtraDevices {
    pub extra_devices: u32,
    pub device_limit: Option<u32>,
    pub options: Vec<AppOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppMethod {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub needs_email: bool,
    pub min_amount: Option<Number>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plans {
    pub user_type: UserType,
    pub plans: Vec<AppPlan>,
    pub payment_methods: Vec<AppMethod>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaymentRequest {
    pub tariff_id: String,
    pub price_option_id: String,
    pub method: String,
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PaymentCreated {
    pub payment_id: Option<Uuid>,
    pub order_id: Uuid,
    pub status: &'static str,
    pub amount: Number,
    pub currency: &'static str,
    pub payment_url: Option<String>,
    pub tariff_id: String,
    pub price_option_id: String,
    pub duration_days: u32,
    pub device_limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppPayment {
    pub payment_id: Option<Uuid>,
    pub order_id: Uuid,
    pub status: &'static str,
    pub delivered: bool,
    pub amount: Number,
    pub currency: &'static str,
    pub tariff_id: Option<String>,
    pub price_option_id: Option<String>,
    #[serde(serialize_with = "stamp::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "stamp::option::serialize")]
    pub paid_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<AppSubscription>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vpn_profile: Option<VpnProfile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnStatus {
    Success,
    Pending,
    Failed,
}

impl ReturnStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            ReturnStatus::Success => "success",
            ReturnStatus::Pending => "pending",
            ReturnStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaidFor {
    Plan,
    TopUp,
    Items,
}

impl PaidFor {
    const fn of(kind: OrderKind) -> Self {
        match kind {
            OrderKind::TopUp => PaidFor::TopUp,
            OrderKind::Module => PaidFor::Items,
            _ => PaidFor::Plan,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentReturn {
    pub paid_for: PaidFor,
    pub status: ReturnStatus,
    pub link: Option<String>,
    pub locale: Locale,
}

pub(super) struct Picked {
    pub(super) offer: TariffOffer,
    period: PeriodOffer,
    provider: String,
    method: Option<String>,
}

pub(super) struct Basket {
    pub(super) subscription_id: Option<SubscriptionId>,
    pub(super) extra_devices: u32,
    pub(super) devices: u32,
    pub(super) return_path: &'static str,
    pub(super) forget_card: bool,
}

pub fn units(amount: Amount) -> Number {
    let scale = 10_i64.pow(amount.currency.decimals());
    if amount.minor % scale == 0 {
        return Number::from(amount.minor / scale);
    }
    Number::from_f64(amount.minor as f64 / scale as f64)
        .unwrap_or_else(|| Number::from(amount.minor / scale))
}

pub(super) fn price(money: Money) -> Number {
    units(money.into())
}

fn method_id(method: &CheckoutMethod) -> String {
    match &method.method {
        Some(code) => format!("{}:{code}", method.provider),
        None => method.provider.to_string(),
    }
}

fn split_method(id: &str) -> (&str, Option<&str>) {
    match id.trim().split_once(':') {
        Some((provider, code)) => (provider, Some(code)),
        None => (id.trim(), None),
    }
}

fn plan_not_found() -> Refusal {
    Refusal::of(
        404,
        "plan_not_found",
        "Тариф не найден или снят с продажи.",
        "The plan was not found or is no longer sold.",
    )
}

fn plan_not_for_subscription() -> Refusal {
    Refusal::of(
        409,
        "plan_not_for_subscription",
        "Подписку нельзя продлить по этому тарифу. Обновите список тарифов и выберите другой.",
        "The subscription can't be renewed on this plan. Refresh the plans and choose another one.",
    )
}

fn option_not_found() -> Refusal {
    Refusal::of(
        400,
        "plan_option_not_found",
        "У тарифа нет такого срока.",
        "The plan has no such term.",
    )
}

pub(super) fn method_unavailable() -> Refusal {
    Refusal::of(
        400,
        "payment_method_unavailable",
        "Этот способ оплаты сейчас недоступен. Выберите другой.",
        "This payment method is unavailable now. Choose another one.",
    )
}

fn email_required() -> Refusal {
    Refusal::of(
        400,
        "email_required",
        "Для этого способа оплаты укажите почту: на неё придёт чек.",
        "This payment method needs your email for the receipt.",
    )
}

fn provider_error() -> Refusal {
    Refusal::of(
        502,
        "payment_provider_error",
        "Не получилось создать платёж. Повторите попытку или выберите другой способ оплаты.",
        "The payment could not be created. Try again or choose another payment method.",
    )
}

fn payments_unavailable() -> Refusal {
    Refusal::of(
        503,
        "payments_unavailable",
        "Оплата временно недоступна. Повторите попытку позже.",
        "Payments are temporarily unavailable. Try again later.",
    )
}

pub(super) fn explain(err: ServiceError) -> AppError {
    match &err {
        ServiceError::Domain(
            DomainError::PeriodNotFound(_)
            | DomainError::PeriodInactive(_)
            | DomainError::NoPriceInCurrency(_),
        ) => option_not_found().into(),
        ServiceError::Domain(DomainError::TariffNotOnSale(_)) => plan_not_found().into(),
        ServiceError::Payment(PaymentError::EmailRequired) => email_required().into(),
        ServiceError::Payment(PaymentError::PhoneRequired) => method_unavailable().into(),
        ServiceError::Payment(reason) => {
            tracing::warn!(error = %reason, "счёт из приложения не выставлен");
            provider_error().into()
        }
        ServiceError::Rejected { code, .. } => match *code {
            "checkout.method_unavailable" => method_unavailable().into(),
            OTHER_TARIFF => plan_not_for_subscription().into(),
            "config.public_url" => {
                tracing::warn!(error = %err, "счёт из приложения не выставлен");
                payments_unavailable().into()
            }
            _ => err.into(),
        },
        _ => err.into(),
    }
}

const fn payment_word(status: PaymentStatus) -> &'static str {
    match status {
        PaymentStatus::Pending => "pending",
        PaymentStatus::Paid => "paid",
        PaymentStatus::Failed => "failed",
        PaymentStatus::Canceled => "canceled",
        PaymentStatus::Refunded | PaymentStatus::PartiallyRefunded => "refunded",
    }
}

const fn order_word(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::Pending => "pending",
        OrderStatus::Paid | OrderStatus::Fulfilled | OrderStatus::Review => "paid",
        OrderStatus::Canceled => "canceled",
        OrderStatus::Refunded => "refunded",
    }
}

pub(super) fn totals(prices: impl IntoIterator<Item = Money>) -> Vec<Money> {
    let mut totals: Vec<Money> = prices.into_iter().filter(|price| price.minor > 0).collect();
    totals.sort_by_key(|total| total.minor);
    totals.dedup();
    totals
}

pub(super) fn shown(order: &Order, payment: Option<&Payment>) -> AppPayment {
    let amount = payment.map_or_else(|| order.quote.total.into(), |payment| payment.amount);
    let (tariff_id, price_option_id) = match &order.intent {
        PurchaseIntent::Subscription {
            tariff_id,
            period_id,
            ..
        } => (Some(tariff_id.to_string()), Some(period_id.to_string())),
        _ => (None, None),
    };
    AppPayment {
        payment_id: payment.map(|p| p.public_id),
        order_id: order.public_id,
        status: payment.map_or(order_word(order.status), |p| payment_word(p.status)),
        delivered: order.status == OrderStatus::Fulfilled,
        amount: units(amount),
        currency: amount.currency.code(),
        tariff_id,
        price_option_id,
        created_at: payment.map_or(order.created_at, |p| p.created_at),
        paid_at: payment.map_or(order.paid_at, |p| p.paid_at),
        subscription: None,
        vpn_profile: None,
    }
}

pub(super) async fn find(conn: &mut Conn, id: Uuid) -> AppResult<Option<(Order, Option<Payment>)>> {
    match conn.payments().by_public_id(id).await {
        Ok(payment) => {
            let order = conn.orders().get(payment.order_id).await?;
            return Ok(Some((order, Some(payment))));
        }
        Err(StoreError::NotFound(_)) => {}
        Err(err) => return Err(err.into()),
    }
    match conn.orders().by_public_id(id).await {
        Ok(order) => {
            let payment = conn.payments().for_order(order.id).await?.pop();
            Ok(Some((order, payment)))
        }
        Err(StoreError::NotFound(_)) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

impl AppApi<'_> {
    pub async fn plans(&self, viewer: impl Into<Viewer>) -> AppResult<Plans> {
        let viewer = viewer.into();
        let client_id = viewer.client_id;
        let guest = self.is_guest(client_id).await?;
        let offers = self.sold(viewer).await?;
        let totals = totals(
            offers
                .iter()
                .flat_map(|offer| offer.periods.iter().map(|period| period.price)),
        );
        let standing = self.standing(viewer).await?;
        let mut plans = Vec::with_capacity(offers.len());
        for offer in offers {
            let with_extra_devices = match standing.bought_for(viewer, &offer) {
                Some(subscription) => Some(self.with_extra_devices(&offer, subscription).await?),
                None => None,
            };
            let replaces = standing.replaced_by(offer.category.id);
            plans.push(AppPlan {
                with_extra_devices,
                ..plan(ClientOffer::from(offer), guest, replaces)
            });
        }
        Ok(Plans {
            user_type: match (viewer.key, guest) {
                (Some(_), _) => UserType::Key,
                (None, true) => UserType::Guest,
                (None, false) => UserType::Account,
            },
            plans,
            payment_methods: self.methods(viewer, &totals).await?,
        })
    }

    async fn with_extra_devices(
        &self,
        offer: &TariffOffer,
        subscription: &Subscription,
    ) -> AppResult<WithExtraDevices> {
        let mut offer = offer.clone();
        let devices = self.kept_devices(&mut offer, subscription).await?;
        Ok(WithExtraDevices {
            extra_devices: subscription.extra_devices,
            device_limit: limit_of(devices.total),
            options: options(&offer.periods),
        })
    }

    pub(super) async fn sold(&self, viewer: Viewer) -> AppResult<Vec<TariffOffer>> {
        let offers = self
            .services
            .checkout()
            .catalog_in(Some(ClientChannel::Cabinet), Some(viewer.client_id))
            .await?;
        let offers = match renewal_plans::plans(self.services, viewer.client_id, &offers).await? {
            Some(plans) => plans.keep(self.main_of(viewer).await?.map(|main| main.id), offers),
            None => offers,
        };
        self.reachable(viewer, offers).await
    }

    async fn reachable(
        &self,
        viewer: Viewer,
        offers: Vec<TariffOffer>,
    ) -> AppResult<Vec<TariffOffer>> {
        let target = self.target_of(viewer).await?.map(|target| target.id);
        Ok(hidden_tariffs::keep(self.services, target, offers))
    }

    async fn target_of(&self, viewer: Viewer) -> AppResult<Option<Subscription>> {
        match viewer.key.is_some() || self.services.settings().multi_subscriptions {
            true => self.main_of(viewer).await,
            false => Ok(None),
        }
    }

    async fn standing(&self, viewer: Viewer) -> AppResult<Standing> {
        let kept: Vec<Subscription> = match self.target_of(viewer).await? {
            Some(target) => vec![target],
            None if self.services.settings().multi_subscriptions => Vec::new(),
            None => {
                let mut conn = self.services.store().conn().await?;
                let all = conn.subscriptions().by_client(viewer.client_id).await?;
                all.into_iter().filter(|s| s.ended_at.is_none()).collect()
            }
        };
        self.standing_of(&kept).await
    }

    pub(super) async fn standing_of(&self, kept: &[Subscription]) -> AppResult<Standing> {
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        Ok(Standing {
            held: held_subscriptions(&mut conn, kept).await?,
            paid: kept
                .iter()
                .filter(|s| s.kind != SubscriptionKind::Trial && live(s, now))
                .map(|s| s.id)
                .collect(),
            kept: kept.to_vec(),
        })
    }

    pub(super) fn methods_for(&self, total: Money) -> Vec<CheckoutMethod> {
        let registry = self.services.payments();
        let found = sn_payments::plain_methods(registry.checkout_methods(&MethodsContext {
            currency: total.currency,
            total,
            stars_total: None,
            balance: None,
            channel: Some(ClientChannel::Cabinet),
        }));
        crate::checkout::without_phone(crate::checkout::reachable(registry, found, false))
            .into_iter()
            .filter(|method| method.kind == ProviderKind::External && method.unavailable.is_none())
            .collect()
    }

    pub(super) async fn methods(
        &self,
        viewer: Viewer,
        totals: &[Money],
    ) -> AppResult<Vec<AppMethod>> {
        let mut listed: Vec<(CheckoutMethod, Option<Money>)> = Vec::new();
        for (step, total) in totals.iter().enumerate() {
            for method in self.methods_for(*total) {
                let known = listed
                    .iter()
                    .any(|(m, _)| m.provider == method.provider && m.method == method.method);
                if !known {
                    listed.push((method, (step > 0).then_some(*total)));
                }
            }
        }
        let checkout = self.services.checkout();
        let mut methods = Vec::with_capacity(listed.len());
        for (method, from) in listed {
            let needs_email = method.needs_email
                && checkout
                    .email_needed(
                        viewer.client_id,
                        method.provider,
                        method.method.as_deref(),
                        Channel::Cabinet,
                    )
                    .await?;
            if needs_email && viewer.key.is_some() {
                continue;
            }
            methods.push(AppMethod {
                id: method_id(&method),
                name: method.title,
                provider: method.provider.to_string(),
                needs_email,
                min_amount: from.map(price),
            });
        }
        Ok(methods)
    }

    pub async fn pay(
        &self,
        viewer: impl Into<Viewer>,
        request: &PaymentRequest,
        address: Option<IpAddr>,
    ) -> AppResult<PaymentCreated> {
        let viewer = viewer.into();
        let picked = self.pick(viewer, request).await?;
        let basket = self.basket(viewer, &picked).await?;
        self.charge(viewer, &picked, basket, address).await
    }

    pub async fn pay_with_devices(
        &self,
        viewer: impl Into<Viewer>,
        request: &PaymentRequest,
        address: Option<IpAddr>,
    ) -> AppResult<PaymentCreated> {
        let viewer = viewer.into();
        let mut picked = self.pick(viewer, request).await?;
        let standing = self.standing(viewer).await?;
        let basket = match standing.bought_for(viewer, &picked.offer) {
            Some(subscription) => {
                let devices = self.kept_devices(&mut picked.offer, subscription).await?;
                Basket {
                    subscription_id: Some(subscription.id),
                    extra_devices: devices.extra,
                    devices: devices.total,
                    return_path: RETURN_PATH,
                    forget_card: false,
                }
            }
            None => self.basket(viewer, &picked).await?,
        };
        self.charge(viewer, &picked, basket, address).await
    }

    async fn basket(&self, viewer: Viewer, picked: &Picked) -> AppResult<Basket> {
        Ok(Basket {
            subscription_id: self.target_of(viewer).await?.map(|target| target.id),
            extra_devices: 0,
            devices: picked.offer.tariff.devices.included,
            return_path: RETURN_PATH,
            forget_card: false,
        })
    }

    pub(super) async fn pick(&self, viewer: Viewer, request: &PaymentRequest) -> AppResult<Picked> {
        let client_id = viewer.client_id;
        let missing: Vec<&str> = [
            ("tariff_id", &request.tariff_id),
            ("price_option_id", &request.price_option_id),
            ("method", &request.method),
        ]
        .into_iter()
        .filter(|(_, value)| value.trim().is_empty())
        .map(|(field, _)| field)
        .collect();
        if !missing.is_empty() {
            return Err(Refusal::invalid_request(&missing).into());
        }
        self.pace(rules::APP_PAYMENT_CLIENT, &client_id.to_string())
            .await?;
        let offers = self
            .services
            .checkout()
            .catalog_in(Some(ClientChannel::Cabinet), Some(client_id))
            .await?;
        let offer = self
            .reachable(viewer, offers)
            .await?
            .into_iter()
            .find(|offer| offer.tariff.id.to_string() == request.tariff_id.trim())
            .ok_or_else(plan_not_found)?;
        if offer.tariff.devices.included != 1 && self.is_guest(client_id).await? {
            return Err(Refusal::account_required().into());
        }
        let period = offer
            .periods
            .iter()
            .find(|period| period.period_id.to_string() == request.price_option_id.trim())
            .cloned()
            .ok_or_else(option_not_found)?;
        let (provider, method) = self
            .external_method(viewer, &request.method, request.email.as_deref())
            .await?;
        Ok(Picked {
            offer,
            period,
            provider,
            method,
        })
    }

    pub(super) async fn external_method(
        &self,
        viewer: Viewer,
        id: &str,
        email: Option<&str>,
    ) -> AppResult<(String, Option<String>)> {
        let (provider, method) = split_method(id);
        let external = self.services.payments().get(provider).is_some_and(|found| {
            found.kind() == ProviderKind::External && !found.needs_phone(method)
        });
        if !external || method == Some(RECURRING_METHOD) {
            return Err(method_unavailable().into());
        }
        self.receipt_email(viewer, provider, method, email).await?;
        Ok((provider.to_string(), method.map(str::to_string)))
    }

    pub(super) async fn charge(
        &self,
        viewer: Viewer,
        picked: &Picked,
        basket: Basket,
        address: Option<IpAddr>,
    ) -> AppResult<PaymentCreated> {
        let Picked { offer, period, .. } = picked;
        let checkout = CheckoutRequest {
            cart: CartRequest {
                tariff_id: offer.tariff.id,
                period_id: period.period_id,
                extra_devices: basket.extra_devices,
                subscription_id: basket.subscription_id,
                promo_code: None,
            },
            provider: picked.provider.clone(),
            method: picked.method.clone(),
            channel: Channel::Cabinet,
            return_url: self.return_url(basket.return_path),
        };
        let started = Box::pin(
            self.services
                .checkout()
                .forget_card(basket.forget_card)
                .start_from(viewer.client_id, &checkout, address),
        )
        .await
        .map_err(explain)?;
        let (order_id, payment_id, payment_url) = match started {
            CheckoutResult::Redirect {
                order_id,
                payment_id,
                pay_url,
            } => (order_id, Some(payment_id), Some(pay_url)),
            CheckoutResult::Completed { order_id, .. } => (order_id, None, None),
        };
        let (order, payment) = {
            let mut conn = self.services.store().conn().await?;
            find(&mut conn, payment_id.unwrap_or(order_id))
                .await?
                .ok_or_else(Refusal::not_found)?
        };
        self.remember_order(viewer, order.id).await?;
        let amount = payment
            .as_ref()
            .map_or_else(|| order.quote.total.into(), |payment| payment.amount);
        Ok(PaymentCreated {
            payment_id,
            order_id,
            status: payment
                .as_ref()
                .map_or(order_word(order.status), |p| payment_word(p.status)),
            amount: units(amount),
            currency: amount.currency.code(),
            payment_url,
            tariff_id: offer.tariff.id.to_string(),
            price_option_id: period.period_id.to_string(),
            duration_days: period.days,
            device_limit: limit_of(basket.devices),
        })
    }

    async fn receipt_email(
        &self,
        viewer: Viewer,
        provider: &str,
        method: Option<&str>,
        email: Option<&str>,
    ) -> AppResult<()> {
        let needed = self
            .services
            .checkout()
            .email_needed(viewer.client_id, provider, method, Channel::Cabinet)
            .await?;
        if !needed {
            return Ok(());
        }
        if viewer.key.is_some() {
            return Err(method_unavailable().into());
        }
        let email = email
            .map(str::trim)
            .filter(|email| !email.is_empty())
            .ok_or_else(email_required)?;
        self.services
            .clients()
            .set_receipt_email(viewer.client_id, email, Actor::Client(viewer.client_id))
            .await?;
        Ok(())
    }

    pub(super) fn return_url(&self, path: &str) -> Option<String> {
        let settings = self.services.settings();
        let base = settings.public_url.as_deref()?.trim().trim_end_matches('/');
        (!base.is_empty()).then(|| {
            format!(
                "{base}{path}?order_id={}",
                crate::checkout::ORDER_PLACEHOLDER
            )
        })
    }

    pub async fn payment(&self, viewer: impl Into<Viewer>, id: &str) -> AppResult<AppPayment> {
        let viewer = viewer.into();
        let (order, payment) = self.own_payment(viewer, id).await?;
        let mut shown = shown(&order, payment.as_ref());
        if shown.status == "paid" {
            let state = self.status(viewer, None).await?;
            shown.subscription = Some(state.subscription);
            shown.vpn_profile = Some(state.vpn_profile);
        }
        Ok(shown)
    }

    pub(super) async fn own_payment(
        &self,
        viewer: Viewer,
        id: &str,
    ) -> AppResult<(Order, Option<Payment>)> {
        let id: Uuid = id.trim().parse().map_err(|_| Refusal::not_found())?;
        let mut conn = self.services.store().conn().await?;
        find(&mut conn, id)
            .await?
            .filter(|(order, _)| order.client_id == viewer.client_id)
            .ok_or_else(|| Refusal::not_found().into())
    }

    pub async fn payment_return(&self, order_id: Option<&str>) -> AppResult<PaymentReturn> {
        self.returned(order_id, self.settings().return_link).await
    }

    pub(super) async fn returned(
        &self,
        order_id: Option<&str>,
        back: Option<String>,
    ) -> AppResult<PaymentReturn> {
        let wanted: Option<Uuid> = order_id.and_then(|id| id.trim().parse().ok());
        let mut locale = lang::current();
        let found = match wanted {
            Some(id) => {
                let mut conn = self.services.store().conn().await?;
                let found = find(&mut conn, id).await?;
                if let Some((order, _)) = &found {
                    locale = conn.clients().get(order.client_id).await?.locale;
                }
                found
            }
            None => None,
        };
        let status = match &found {
            Some((order, payment)) => {
                let word = payment
                    .as_ref()
                    .map_or(order_word(order.status), |p| payment_word(p.status));
                match word {
                    "paid" => ReturnStatus::Success,
                    "pending" => ReturnStatus::Pending,
                    _ => ReturnStatus::Failed,
                }
            }
            None => ReturnStatus::Pending,
        };
        let link = back.map(|link| {
            let joint = if link.contains('?') { '&' } else { '?' };
            let mut link = format!("{link}{joint}status={}", status.as_str());
            if let Some((order, _)) = &found {
                link.push_str(&format!("&order_id={}", order.public_id));
            }
            link
        });
        Ok(PaymentReturn {
            paid_for: found
                .as_ref()
                .map_or(PaidFor::Plan, |(order, _)| PaidFor::of(order.kind)),
            status,
            link,
            locale: self.services.locale_of(locale),
        })
    }
}

pub(super) struct Standing {
    held: Vec<HeldSubscription>,
    paid: Vec<SubscriptionId>,
    kept: Vec<Subscription>,
}

impl Standing {
    fn bought_for(&self, viewer: Viewer, offer: &TariffOffer) -> Option<&Subscription> {
        let id = match viewer.key {
            Some(key) => key.subscription_id,
            None => single_target(&self.held, offer.category.id)?,
        };
        self.kept
            .iter()
            .find(|s| s.id == id && s.extra_devices > 0 && same_tariff(s, offer))
    }

    pub(super) fn replaced_by(&self, category: CategoryId) -> bool {
        let Some(id) = single_target(&self.held, category) else {
            return false;
        };
        let same = self
            .held
            .iter()
            .any(|held| held.id == id && held.category_id == Some(category));
        !same && self.paid.contains(&id)
    }
}

pub(super) fn plan(offer: ClientOffer, guest: bool, replaces: bool) -> AppPlan {
    let devices = offer.tariff.devices.included;
    let currency = offer
        .periods
        .first()
        .map_or("", |period| period.price.currency.code());
    AppPlan {
        id: offer.tariff.id.to_string(),
        name: offer.tariff.name,
        description: offer.tariff.description,
        category: offer.category.name,
        device_limit: limit_of(devices),
        traffic_limit_bytes: offer.tariff.traffic.limit_bytes,
        currency,
        requires_account: devices != 1,
        available: !guest || devices == 1,
        replaces_subscription: replaces,
        options: options(&offer.periods),
        with_extra_devices: None,
    }
}

fn options(periods: &[PeriodOffer]) -> Vec<AppOption> {
    periods
        .iter()
        .map(|period| AppOption {
            id: period.period_id.to_string(),
            duration_days: period.days,
            price: price(period.price),
            price_per_month: (period.days >= MONTHS_PRICE_FROM_DAYS)
                .then(|| price(period.per_month)),
            traffic_limit_bytes: period.traffic_limit_bytes,
        })
        .collect()
}
