use super::page::{Gate, PAGE_RETURN_PATH, Page, PageSubscription};
use super::payments::{explain, find, method_unavailable, price, totals};
use super::turns::Turns;
use super::{AppApi, AppError, AppMethod, AppResult, Refusal, Viewer};
use crate::auth::RequestMeta;
use crate::checkout::{Channel, CheckoutResult, ItemCheckoutRequest, ItemRequest};
use crate::error::{ServiceError, ServiceResult};
use crate::limits::rules;
use chrono::Duration;
use serde::Serialize;
use serde_json::Number;
use sn_domain::access::ClientChannel;
use sn_domain::ids::SubscriptionId;
use sn_domain::module::ModuleId;
use sn_domain::money::{Money, parse_units};
use sn_domain::pricing::Quote;
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_domain::tariff::DeviceDiscount;
use sn_modules::ModuleError;
use sn_modules::catalog::options::{
    self, Availability, DevicesOffer, DevicesRequest, ITEM_DEVICES, ITEM_TRAFFIC, OptionsError,
    TrafficOffer, TrafficRequest,
};
use sn_payments::{CheckoutMethod, ProviderKind};
use sn_store::Db;
use uuid::Uuid;

const REUSE_MARGIN: Duration = Duration::minutes(2);

pub(crate) type PageGate = Turns<SubscriptionId>;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageBonus {
    pub percent: u8,
    pub min_amount: Option<Number>,
    pub max_amount: Option<Number>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TopUpWay {
    #[serde(flatten)]
    pub method: AppMethod,
    pub amounts: Option<Vec<Number>>,
    pub bonus: Option<PageBonus>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageTopUp {
    pub currency: &'static str,
    pub min_amount: Number,
    pub max_amount: Number,
    pub amounts: Vec<Number>,
    pub payment_methods: Vec<TopUpWay>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageReason {
    pub error: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrafficItem {
    pub id: String,
    pub name: String,
    pub gb: u32,
    pub price: Number,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageTraffic {
    pub available: bool,
    pub reason: Option<PageReason>,
    pub leftover: Option<&'static str>,
    pub options: Vec<TrafficItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DevicesItem {
    pub id: String,
    pub name: String,
    pub count: u32,
    pub price: Number,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageDevices {
    pub available: bool,
    pub reason: Option<PageReason>,
    pub max_count: u32,
    pub days: Option<u32>,
    pub price_per_month: Option<Number>,
    pub discounts: Vec<DeviceDiscount>,
    pub options: Vec<DevicesItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageItems {
    pub subscription: PageSubscription,
    pub currency: &'static str,
    pub traffic: PageTraffic,
    pub devices: PageDevices,
    pub payment_methods: Vec<AppMethod>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageInvoice {
    pub payment_id: Option<Uuid>,
    pub order_id: Uuid,
    pub status: &'static str,
    pub amount: Number,
    pub currency: &'static str,
    pub payment_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
}

type Offered<T> = Result<T, Refusal>;

struct Shelf {
    traffic: Offered<TrafficOffer>,
    devices: Offered<DevicesOffer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Traffic(u32),
    Devices(u32),
}

impl Item {
    fn parse(id: &str) -> Option<Item> {
        let (kind, size) = id.trim().split_once(':')?;
        let size = size.parse().ok().filter(|size| *size > 0)?;
        match kind {
            ITEM_TRAFFIC => Some(Item::Traffic(size)),
            ITEM_DEVICES => Some(Item::Devices(size)),
            _ => None,
        }
    }

    fn id(self) -> String {
        match self {
            Item::Traffic(gb) => format!("{ITEM_TRAFFIC}:{gb}"),
            Item::Devices(count) => format!("{ITEM_DEVICES}:{count}"),
        }
    }

    fn request(self, subscription_id: SubscriptionId) -> ItemRequest {
        let (kind, payload) = match self {
            Item::Traffic(gb) => (
                ITEM_TRAFFIC,
                TrafficRequest {
                    subscription_id,
                    gb,
                }
                .payload(),
            ),
            Item::Devices(count) => (
                ITEM_DEVICES,
                DevicesRequest {
                    subscription_id,
                    count,
                }
                .payload(),
            ),
        };
        ItemRequest {
            module: ModuleId::Options,
            kind: kind.into(),
            payload,
            subscription_id: Some(subscription_id),
            promo_code: None,
        }
    }
}

fn topup_disabled() -> Refusal {
    Refusal::of(
        403,
        "key_topup_disabled",
        "Пополнение баланса на странице подписки сейчас выключено. Пополните баланс в боте или личном кабинете.",
        "Topping up on the subscription page is turned off now. Top up in the bot or your account.",
    )
}

fn items_disabled() -> Refusal {
    Refusal::of(
        403,
        "key_items_disabled",
        "Докупить трафик и устройства на странице подписки сейчас нельзя. Откройте бот или личный кабинет.",
        "Extra traffic and devices are not sold on the subscription page now. Open the bot or your account.",
    )
}

fn topup_needs_account() -> Refusal {
    Refusal::of(
        403,
        "account_required",
        "Баланс доступен после создания личного кабинета по почте.",
        "The balance becomes available after you create an account with your email.",
    )
}

fn subscription_disabled() -> Refusal {
    Refusal::of(
        400,
        "subscription_disabled",
        "Подписка заблокирована, оплата недоступна. Напишите в поддержку.",
        "The subscription is blocked, so it can't be paid for. Contact support.",
    )
}

fn devices_taken() -> Refusal {
    Refusal::of(
        409,
        "renewal_devices",
        "Пока у подписки включено автопродление, доп. устройства не докупить.",
        "Extra devices can't be added while the subscription renews automatically.",
    )
}

fn subscription_missing() -> Refusal {
    Refusal::of(
        409,
        "options_no_subscription",
        "Подписка сейчас не работает. Сначала продлите её или напишите в поддержку.",
        "The subscription doesn't work now. Renew it first or contact support.",
    )
}

fn item_not_found() -> Refusal {
    Refusal::of(
        404,
        "item_not_found",
        "Такой опции нет. Обновите список и выберите другую.",
        "There is no such option. Refresh the list and choose another one.",
    )
}

fn amount_out_of_range(min: Money, max: Money) -> Refusal {
    Refusal::of(
        400,
        "topup_amount_out_of_range",
        "Такую сумму внести нельзя. Выберите сумму в допустимых пределах.",
        "This amount isn't allowed. Choose an amount within the limits.",
    )
    .with("min_amount", price(min))
    .with("max_amount", price(max))
}

fn held_back(code: &str, message: String) -> Refusal {
    Refusal::new(409, code.replace('.', "_"), message)
}

fn offered<T>(found: Availability<T>) -> Offered<T> {
    match (found.offer, found.unavailable) {
        (Some(offer), _) => Ok(offer),
        (None, Some(why)) => Err(held_back(why.code, why.message)),
        (None, None) => Err(item_not_found()),
    }
}

fn quoted(result: Result<Quote, OptionsError>) -> AppResult<Quote> {
    match result {
        Ok(quote) => Ok(quote),
        Err(OptionsError::Rejected(why)) => Err(held_back(why.code(), why.message()).into()),
        Err(OptionsError::Module(err)) => Err(err.into()),
    }
}

fn reason<T>(offer: &Offered<T>) -> Option<PageReason> {
    offer.as_ref().err().map(|refusal| PageReason {
        error: refusal.code.to_string(),
        message: refusal.message.clone(),
    })
}

fn name(quote: &Quote) -> String {
    quote
        .lines
        .first()
        .map(|line| line.shown_label())
        .unwrap_or_default()
}

fn traffic_shown(offer: &Offered<TrafficOffer>) -> AppResult<(PageTraffic, Vec<Money>)> {
    let mut shown = PageTraffic {
        available: offer.is_ok(),
        reason: reason(offer),
        leftover: None,
        options: Vec::new(),
    };
    let mut prices = Vec::new();
    if let Ok(offer) = offer {
        shown.leftover = Some(offer.leftover.as_str());
        for pack in &offer.packs {
            let quote = quoted(options::traffic_quote(offer, pack.gb))?;
            prices.push(quote.total);
            shown.options.push(TrafficItem {
                id: Item::Traffic(pack.gb).id(),
                name: name(&quote),
                gb: pack.gb,
                price: price(quote.total),
            });
        }
    }
    Ok((shown, prices))
}

fn devices_shown(offer: &Offered<DevicesOffer>) -> AppResult<(PageDevices, Vec<Money>)> {
    let mut shown = PageDevices {
        available: offer.is_ok(),
        reason: reason(offer),
        max_count: 0,
        days: None,
        price_per_month: None,
        discounts: Vec::new(),
        options: Vec::new(),
    };
    let mut prices = Vec::new();
    if let Ok(offer) = offer {
        shown.max_count = offer.can_add;
        shown.days = Some(offer.days);
        shown.price_per_month = Some(price(offer.monthly));
        shown.discounts = offer.discounts.clone();
        for count in 1..=offer.can_add {
            let quote = quoted(options::devices_quote(offer, count))?;
            prices.push(quote.total);
            shown.options.push(DevicesItem {
                id: Item::Devices(count).id(),
                name: name(&quote),
                count,
                price: price(quote.total),
            });
        }
    }
    Ok((shown, prices))
}

impl AppApi<'_> {
    pub async fn page_topup_options(&self, key: &str, meta: &RequestMeta) -> AppResult<PageTopUp> {
        let page = self.topup_page(key, meta).await?;
        let settings = self.services.settings();
        let limits = settings.topup_limits();
        let presets = settings.topup_presets();
        let registry = self.services.payments();
        let fixed = |provider: &str| -> Option<Vec<Money>> {
            let mut amounts = registry.get(provider)?.fixed_amounts(
                &registry.config(registry.shop_for(provider, Some(ClientChannel::Cabinet))),
                settings.currency,
            )?;
            amounts.retain(|a| (limits.min.minor..=limits.max.minor).contains(&a.minor));
            Some(amounts)
        };
        let steps = registry
            .providers()
            .iter()
            .filter_map(|provider| fixed(provider.id()))
            .flatten()
            .chain([limits.min, limits.max])
            .chain(presets.iter().copied());
        let ways = self
            .methods(page.viewer, &totals(steps))
            .await?
            .into_iter()
            .filter_map(|method| {
                let amounts = fixed(&method.provider);
                if amounts.as_ref().is_some_and(Vec::is_empty) {
                    return None;
                }
                let code = method.id.split_once(':').map(|(_, code)| code);
                let money = |minor: i64| price(Money::new(minor, settings.currency));
                let bonus = registry
                    .topup_bonus(&method.provider, code, settings.currency)
                    .map(|terms| PageBonus {
                        percent: terms.percent,
                        min_amount: terms.min_minor.map(money),
                        max_amount: terms.max_minor.map(money),
                    });
                Some(TopUpWay {
                    amounts: amounts.map(|list| list.into_iter().map(price).collect()),
                    bonus,
                    method,
                })
            })
            .collect();
        Ok(PageTopUp {
            currency: settings.currency.code(),
            min_amount: price(limits.min),
            max_amount: price(limits.max),
            amounts: presets.into_iter().map(price).collect(),
            payment_methods: ways,
        })
    }

    pub async fn page_topup(
        &self,
        key: &str,
        amount: &str,
        method: &str,
        meta: &RequestMeta,
    ) -> AppResult<PageInvoice> {
        let Page {
            viewer,
            subscription,
        } = self.topup_page(key, meta).await?;
        self.pace(rules::APP_PAGE_INVOICE, &subscription.id.to_string())
            .await?;
        let settings = self.services.settings();
        let limits = settings.topup_limits();
        let minor = parse_units(&amount.trim().replace(',', "."), settings.currency.into())
            .ok_or_else(|| Refusal::invalid_request(&["amount"]))?;
        if !(limits.min.minor..=limits.max.minor).contains(&minor) {
            return Err(amount_out_of_range(limits.min, limits.max).into());
        }
        let amount = Money::new(minor, settings.currency);
        let method = self.page_method(viewer, method, amount).await?;
        let (provider, code) = (method.provider, method.method.as_deref());
        let request = asked("topup", amount, provider, code);
        let checkout = self.services.checkout().forget_card(true);
        self.invoiced(viewer, &subscription, &request, None, async {
            Box::pin(checkout.topup_from(
                viewer.client_id,
                amount,
                provider,
                code,
                Channel::Cabinet,
                self.return_url(PAGE_RETURN_PATH),
            ))
            .await
        })
        .await
    }

    pub async fn page_items(&self, key: &str, meta: &RequestMeta) -> AppResult<PageItems> {
        let Page {
            viewer,
            subscription,
        } = self.items_page(key, meta).await?;
        let shelf = self.shelf(viewer, &subscription).await?;
        let (traffic, mut prices) = traffic_shown(&shelf.traffic)?;
        let (devices, more) = devices_shown(&shelf.devices)?;
        prices.extend(more);
        Ok(PageItems {
            subscription: self.page_subscription(&subscription).await?,
            currency: self.services.settings().currency.code(),
            traffic,
            devices,
            payment_methods: self.methods(viewer, &totals(prices)).await?,
        })
    }

    pub async fn page_item(
        &self,
        key: &str,
        item_id: &str,
        method: &str,
        meta: &RequestMeta,
    ) -> AppResult<PageInvoice> {
        let Page {
            viewer,
            subscription,
        } = self.items_page(key, meta).await?;
        self.pace(rules::APP_PAGE_INVOICE, &subscription.id.to_string())
            .await?;
        let item = Item::parse(item_id).ok_or_else(item_not_found)?;
        let shelf = self.shelf(viewer, &subscription).await?;
        let total = match item {
            Item::Traffic(gb) => quoted(options::traffic_quote(&shelf.traffic?, gb))?,
            Item::Devices(count) => quoted(options::devices_quote(&shelf.devices?, count))?,
        }
        .total;
        let method = self.page_method(viewer, method, total).await?;
        let checkout_request = ItemCheckoutRequest {
            item: item.request(subscription.id),
            provider: method.provider.to_string(),
            method: method.method.clone(),
            channel: Channel::Cabinet,
            return_url: self.return_url(PAGE_RETURN_PATH),
        };
        let request = asked(&item.id(), total, method.provider, method.method.as_deref());
        let checkout = self.services.checkout().forget_card(true);
        self.invoiced(viewer, &subscription, &request, Some(item.id()), async {
            Box::pin(checkout.start_item(viewer.client_id, &checkout_request)).await
        })
        .await
    }

    async fn topup_page(&self, key: &str, meta: &RequestMeta) -> AppResult<Page> {
        if !self.settings().key_topup || !self.services.payments().balance_enabled() {
            return Err(topup_disabled().into());
        }
        let page = self.page(key, meta, Gate::Extras).await?;
        if page.subscription.mirror.status == Some(SubscriptionStatus::Disabled) {
            return Err(subscription_disabled().into());
        }
        if self.is_guest(page.viewer.client_id).await? {
            return Err(topup_needs_account().into());
        }
        Ok(page)
    }

    async fn items_page(&self, key: &str, meta: &RequestMeta) -> AppResult<Page> {
        if !self.settings().key_items || !self.services.modules().is_enabled(ModuleId::Options) {
            return Err(items_disabled().into());
        }
        self.page(key, meta, Gate::Extras).await
    }

    async fn shelf(&self, viewer: Viewer, subscription: &Subscription) -> AppResult<Shelf> {
        let guest = self.is_guest(viewer.client_id).await?;
        let mut conn = self.services.store().conn().await?;
        let missing = conn.subscriptions().missing_since(subscription.id).await?;
        if missing.is_some() {
            return Ok(Shelf {
                traffic: Err(subscription_missing()),
                devices: Err(subscription_missing()),
            });
        }
        let found = options::addons_offer(
            &mut conn,
            viewer.client_id,
            subscription.id,
            self.services.settings().currency,
            self.services.now(),
        )
        .await
        .map_err(|err| ServiceError::from(ModuleError::from(err)))?;
        let renews = crate::renewals::live_link(&mut conn, subscription.id)
            .await?
            .is_some();
        let devices = match offered(found.devices) {
            Ok(_) if guest => Err(Refusal::devices_need_account()),
            Ok(_) if renews => Err(devices_taken()),
            Ok(offer) if offer.can_add == 0 => {
                let full = options::OptionsRejection::TooMany { can_add: 0 };
                Err(held_back(full.code(), full.message()))
            }
            other => other,
        };
        Ok(Shelf {
            traffic: offered(found.traffic),
            devices,
        })
    }

    async fn page_method(
        &self,
        viewer: Viewer,
        id: &str,
        total: Money,
    ) -> AppResult<CheckoutMethod> {
        let (provider, code) = self.external_method(viewer, id, None).await?;
        self.methods_for(total)
            .into_iter()
            .find(|m| {
                m.kind == ProviderKind::External
                    && m.provider == provider
                    && (code.is_none() || m.method == code)
            })
            .ok_or_else(|| method_unavailable().into())
    }

    async fn invoiced(
        &self,
        viewer: Viewer,
        subscription: &Subscription,
        request: &str,
        item_id: Option<String>,
        start: impl Future<Output = ServiceResult<CheckoutResult>>,
    ) -> AppResult<PageInvoice> {
        let slot = self.services.page_gate().slot(subscription.id);
        let _turn = slot.lock().await;
        let open = {
            let mut conn = self.services.store().conn().await?;
            conn.app_page()
                .unpaid(subscription.id, request, self.services.now() + REUSE_MARGIN)
                .await?
        };
        let (id, paid) = match open {
            Some(id) => (id, false),
            None => match start.await.map_err(not_started)? {
                CheckoutResult::Redirect { payment_id, .. } => (payment_id, false),
                CheckoutResult::Completed { order_id, .. } => (order_id, true),
            },
        };
        let mut conn = self.services.store().conn().await?;
        let (order, payment) = find(&mut conn, id)
            .await?
            .filter(|(order, _)| order.client_id == viewer.client_id)
            .ok_or_else(Refusal::not_found)?;
        if open.is_none() {
            conn.app_page()
                .add(order.id, subscription.id, request)
                .await?;
        }
        let shown = super::payments::shown(&order, payment.as_ref());
        Ok(PageInvoice {
            payment_id: shown.payment_id,
            order_id: shown.order_id,
            status: shown.status,
            amount: shown.amount,
            currency: shown.currency,
            payment_url: match paid {
                true => None,
                false => payment.and_then(|payment| self.pay_link(&payment)),
            },
            item_id,
        })
    }

    fn pay_link(&self, payment: &sn_domain::payment::Payment) -> Option<String> {
        let settings = self.services.settings();
        let base = settings
            .public_url
            .as_deref()
            .map(|url| url.trim().trim_end_matches('/'))
            .filter(|url| !url.is_empty());
        match base {
            Some(base) => Some(format!("{base}/api/pay/{}", payment.public_id)),
            None => payment.pay_url.clone(),
        }
    }
}

fn not_started(err: ServiceError) -> AppError {
    match err {
        ServiceError::Module(ModuleError::Invalid(message)) => {
            held_back("options_unavailable", message).into()
        }
        err => explain(err),
    }
}

fn asked(what: &str, amount: Money, provider: &str, method: Option<&str>) -> String {
    format!(
        "{what}|{}|{}|{provider}|{}",
        amount.minor,
        amount.currency.code(),
        method.unwrap_or_default()
    )
}
