use crate::ids::TariffId;
use crate::money::{Currency, Money};
use crate::subscription::{Subscription, SubscriptionKind};
use crate::tariff::{CurrencyPrices, DevicePolicy, ExtraDevices, Tariff};

pub const MAX_DEVICE_PRICE_MINOR: i64 = 1_000_000_000;

pub fn own_device_price(
    subscription: &Subscription,
    tariff: TariffId,
    currency: Currency,
) -> Option<Money> {
    if subscription.kind == SubscriptionKind::Trial || subscription.tariff_id != Some(tariff) {
        return None;
    }
    subscription
        .device_price
        .filter(|price| price.currency == currency)
}

pub fn devices_for(
    devices: DevicePolicy,
    tariff: TariffId,
    subscription: Option<&Subscription>,
    currency: Currency,
) -> DevicePolicy {
    let Some((subscription, price)) =
        subscription.and_then(|s| own_device_price(s, tariff, currency).map(|price| (s, price)))
    else {
        return devices;
    };
    let max = devices
        .extra
        .as_ref()
        .map_or(0, |extra| extra.max)
        .max(subscription.extra_devices);
    if max == 0 {
        return devices;
    }
    let offer_new = devices.extra.as_ref().is_none_or(|extra| extra.offer_new);
    let mut monthly = CurrencyPrices::default();
    monthly.set(currency, Some(price.minor));
    DevicePolicy {
        included: devices.included,
        extra: Some(ExtraDevices {
            max,
            monthly,
            monthly_stars: None,
            offer_new,
        }),
    }
}

pub fn tariff_for(
    mut tariff: Tariff,
    subscription: Option<&Subscription>,
    currency: Currency,
) -> Tariff {
    tariff.devices = devices_for(tariff.devices, tariff.id, subscription, currency);
    tariff
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ClientId, SubscriptionId};
    use crate::money::Stars;
    use crate::subscription::{AutoRenewState, RemnaMirror};
    use chrono::Utc;
    use uuid::Uuid;

    fn held(extra: u32, price: Option<Money>) -> Subscription {
        Subscription {
            id: SubscriptionId(1),
            public_id: Uuid::nil(),
            client_id: ClientId(1),
            tariff_id: Some(TariffId(1)),
            kind: SubscriptionKind::Paid,
            remna: None,
            extra_devices: extra,
            period_started_at: None,
            period_days: None,
            autorenew: AutoRenewState::default(),
            mirror: RemnaMirror::default(),
            created_at: Utc::now(),
            ended_at: None,
            device_limit: None,
            device_price: price,
            client_name: None,
            archived_at: None,
            deleted_by_client_at: None,
        }
    }

    fn sold(max: u32) -> DevicePolicy {
        DevicePolicy {
            included: 3,
            extra: Some(ExtraDevices {
                max,
                monthly: CurrencyPrices {
                    usd: Some(100),
                    rub: Some(9_000),
                },
                monthly_stars: Some(Stars(50)),
                offer_new: true,
            }),
        }
    }

    fn rub(minor: i64) -> Option<Money> {
        Some(Money::new(minor, Currency::Rub))
    }

    #[test]
    fn без_своей_цены_устройства_как_в_тарифе() {
        let own = held(2, None);
        assert_eq!(
            devices_for(sold(5), TariffId(1), Some(&own), Currency::Rub),
            sold(5)
        );
        assert_eq!(
            devices_for(sold(5), TariffId(1), None, Currency::Rub),
            sold(5)
        );
    }

    #[test]
    fn своя_цена_заменяет_цену_тарифа_и_убирает_звёзды() {
        let own = held(2, rub(4_000));
        let extra = devices_for(sold(5), TariffId(1), Some(&own), Currency::Rub)
            .extra
            .unwrap();
        assert_eq!(extra.max, 5);
        assert_eq!(extra.monthly.get(Currency::Rub), rub(4_000));
        assert_eq!(extra.monthly.get(Currency::Usd), None);
        assert_eq!(extra.monthly_stars, None);
    }

    #[test]
    fn своя_цена_берётся_за_все_доп_устройства_подписки() {
        let own = held(4, rub(4_000));
        let not_sold = DevicePolicy {
            included: 3,
            extra: None,
        };
        let devices = devices_for(not_sold.clone(), TariffId(1), Some(&own), Currency::Rub);
        assert_eq!(devices.sellable(true, Currency::Rub), 4);
        let devices = devices_for(sold(2), TariffId(1), Some(&own), Currency::Rub);
        assert_eq!(devices.sellable(true, Currency::Rub), 4);
        let empty = held(0, rub(4_000));
        assert_eq!(
            devices_for(not_sold.clone(), TariffId(1), Some(&empty), Currency::Rub),
            not_sold
        );
    }

    #[test]
    fn другой_тариф_валюта_и_пробный_период_считаются_по_тарифу() {
        let own = held(2, rub(4_000));
        assert_eq!(own_device_price(&own, TariffId(2), Currency::Rub), None);
        assert_eq!(own_device_price(&own, TariffId(1), Currency::Usd), None);
        let trial = Subscription {
            kind: SubscriptionKind::Trial,
            ..own
        };
        assert_eq!(own_device_price(&trial, TariffId(1), Currency::Rub), None);
    }
}
