use super::payments::{Basket, plan, shown, totals};
use super::status::{AppTariff, limit_of, live};
use super::{
    AppApi, AppMethod, AppPayment, AppPlan, AppResult, KeyAccess, PaymentCreated, PaymentRequest,
    PaymentReturn, Refusal, Viewer, stamp,
};
use crate::auth::RequestMeta;
use crate::checkout::{ClientOffer, TariffOffer};
use crate::limits::{address_key, rules};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::DomainError;
use sn_domain::device_price::tariff_for;
use sn_domain::devices::{CurrentDevices, DeviceChoice};
use sn_domain::module::ModuleId;
use sn_domain::pricing::{QuoteRequest, quote};
use sn_domain::subscription::{Subscription, SubscriptionKind, SubscriptionStatus};
use sn_domain::tariff::month_price;
use sn_modules::client_discount;
use sn_store::{Db, StoreError};

pub const PAGE_RETURN_PATH: &str = "/api/client/app/key/payment-return";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageSubscription {
    pub status: &'static str,
    #[serde(serialize_with = "stamp::option::serialize")]
    pub expires_at: Option<DateTime<Utc>>,
    pub tariff: Option<AppTariff>,
    pub device_limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PagePlan {
    #[serde(flatten)]
    pub plan: AppPlan,
    pub current: bool,
    pub extra_devices: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PagePlans {
    pub subscription: PageSubscription,
    pub plans: Vec<PagePlan>,
    pub payment_methods: Vec<AppMethod>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PagePayment {
    #[serde(flatten)]
    pub payment: AppPayment,
    pub subscription: PageSubscription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gate {
    Plans,
    Extras,
    Status,
}

pub(super) struct Page {
    pub(super) viewer: Viewer,
    pub(super) subscription: Subscription,
}

pub(super) struct Devices {
    pub(super) extra: u32,
    pub(super) total: u32,
}

pub(super) fn same_tariff(subscription: &Subscription, offer: &TariffOffer) -> bool {
    subscription.kind != SubscriptionKind::Trial && subscription.tariff_id == Some(offer.tariff.id)
}

impl AppApi<'_> {
    pub async fn page_plans(&self, key: &str, meta: &RequestMeta) -> AppResult<PagePlans> {
        let Page {
            viewer,
            subscription,
        } = self.page(key, meta, Gate::Plans).await?;
        let guest = self.is_guest(viewer.client_id).await?;
        let standing = self
            .standing_of(std::slice::from_ref(&subscription))
            .await?;
        let mut plans = Vec::new();
        let mut prices = Vec::new();
        for mut offer in self.sold(viewer).await? {
            let devices = self.kept_devices(&mut offer, &subscription).await?;
            prices.extend(offer.periods.iter().map(|period| period.price));
            let current = same_tariff(&subscription, &offer);
            let replaces = standing.replaced_by(offer.category.id);
            plans.push(PagePlan {
                plan: AppPlan {
                    device_limit: limit_of(devices.total),
                    ..plan(ClientOffer::from(offer), guest, replaces)
                },
                current,
                extra_devices: devices.extra,
            });
        }
        Ok(PagePlans {
            subscription: self.page_subscription(&subscription).await?,
            plans,
            payment_methods: self.methods(viewer, &totals(prices)).await?,
        })
    }

    pub async fn page_pay(
        &self,
        key: &str,
        request: &PaymentRequest,
        meta: &RequestMeta,
    ) -> AppResult<PaymentCreated> {
        let Page {
            viewer,
            subscription,
        } = self.page(key, meta, Gate::Plans).await?;
        let mut picked = self.pick(viewer, request).await?;
        let devices = self.kept_devices(&mut picked.offer, &subscription).await?;
        let basket = Basket {
            subscription_id: Some(subscription.id),
            extra_devices: devices.extra,
            devices: devices.total,
            return_path: PAGE_RETURN_PATH,
            forget_card: true,
        };
        self.charge(viewer, &picked, basket, None).await
    }

    pub async fn page_payment(
        &self,
        key: &str,
        id: &str,
        meta: &RequestMeta,
    ) -> AppResult<PagePayment> {
        let Page {
            viewer,
            subscription,
        } = self.page(key, meta, Gate::Status).await?;
        let (order, payment) = self.own_payment(viewer, id).await?;
        let own = order.subscription_id == Some(subscription.id) || {
            let mut conn = self.services.store().conn().await?;
            conn.app_page().made_for(order.id, subscription.id).await?
        };
        if !own {
            return Err(Refusal::not_found().into());
        }
        Ok(PagePayment {
            payment: shown(&order, payment.as_ref()),
            subscription: self.page_subscription(&subscription).await?,
        })
    }

    pub async fn page_return(&self, order_id: Option<&str>) -> AppResult<PaymentReturn> {
        self.returned(order_id, self.settings().page_link).await
    }

    pub(super) async fn page(&self, key: &str, meta: &RequestMeta, gate: Gate) -> AppResult<Page> {
        let settings = self.settings();
        let extras = settings.key_topup || settings.key_items;
        let open = match gate {
            Gate::Plans => settings.key_page,
            Gate::Extras => extras,
            Gate::Status => settings.key_page || extras,
        };
        if !open {
            return Err(Refusal::key_page_disabled().into());
        }
        self.pace(rules::APP_PAGE_IP, &address_key(meta.ip.as_deref()))
            .await?;
        let (client_id, held) = self.key_holder(key).await?;
        self.pace(
            rules::APP_PAGE_SUBSCRIPTION,
            &held.subscription_id.to_string(),
        )
        .await?;
        let viewer = Viewer {
            client_id,
            key: Some(KeyAccess {
                session_id: None,
                subscription_id: held.subscription_id,
            }),
        };
        let subscription = self
            .main_of(viewer)
            .await?
            .ok_or_else(Refusal::subscription_closed)?;
        Ok(Page {
            viewer,
            subscription,
        })
    }

    pub(super) async fn page_subscription(
        &self,
        subscription: &Subscription,
    ) -> AppResult<PageSubscription> {
        let tariff = match subscription.tariff_id {
            Some(id) => {
                let mut conn = self.services.store().conn().await?;
                match conn.tariffs().get(id).await {
                    Ok(tariff) => Some(tariff),
                    Err(StoreError::NotFound(_)) => None,
                    Err(err) => return Err(err.into()),
                }
            }
            None => None,
        };
        let mirror = &subscription.mirror;
        Ok(PageSubscription {
            status: match mirror.status {
                Some(SubscriptionStatus::Disabled) => "disabled",
                _ if !live(subscription, self.services.now()) => "expired",
                _ if subscription.kind == SubscriptionKind::Trial => "trial",
                _ => "active",
            },
            expires_at: mirror.expire_at,
            tariff: tariff.map(|tariff| AppTariff {
                id: tariff.id.to_string(),
                name: tariff.name,
                device_limit: limit_of(tariff.devices.included)
                    .map(|included| included.saturating_add(subscription.extra_devices)),
            }),
            device_limit: mirror.hwid_limit.and_then(limit_of),
        })
    }

    pub(super) async fn kept_devices(
        &self,
        offer: &mut TariffOffer,
        subscription: &Subscription,
    ) -> AppResult<Devices> {
        if !same_tariff(subscription, offer) {
            return Ok(Devices {
                extra: 0,
                total: offer.tariff.devices.included,
            });
        }
        let currency = self.services.settings().currency;
        let tariff = tariff_for(offer.tariff.clone(), Some(subscription), currency);
        let selling = self.services.modules().is_enabled(ModuleId::Options);
        let choice = DeviceChoice::new(
            tariff.devices.included,
            tariff.devices.sellable(selling, currency),
            CurrentDevices::of(subscription, tariff.id, None),
        );
        let devices = Devices {
            extra: choice.suggested,
            total: choice.suggested_total(),
        };
        if devices.extra == 0 {
            return Ok(devices);
        }
        let now = self.services.now();
        let (promotion, personal) = {
            let mut conn = self.services.store().conn().await?;
            (
                crate::promotions::running_terms(&mut conn, tariff.id, now).await?,
                client_discount::terms_for(&mut conn, subscription.client_id, tariff.id, now)
                    .await?,
            )
        };
        for period in &mut offer.periods {
            period.price = quote(&QuoteRequest {
                currency,
                tariff: &tariff,
                period_id: period.period_id,
                extra_devices: devices.extra,
                sell_extra_devices: selling,
                adjustments: &[],
                promotion: promotion.as_ref(),
                personal: personal.as_ref(),
            })?
            .total;
            period.per_month = month_price(period.price, period.days, period.months)
                .ok_or(DomainError::AmountOverflow)?;
        }
        Ok(devices)
    }
}
