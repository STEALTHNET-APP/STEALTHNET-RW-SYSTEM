use crate::ids::TariffId;
use crate::subscription::{Subscription, SubscriptionKind};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurrentDevices {
    SameTariff { limit: Option<u32>, extra: u32 },
    Other { total: u32 },
}

impl CurrentDevices {
    pub fn of(
        subscription: &Subscription,
        tariff: TariffId,
        own_included: Option<u32>,
    ) -> Option<Self> {
        if subscription.kind == SubscriptionKind::Trial {
            return None;
        }
        if subscription.tariff_id == Some(tariff) {
            return Some(CurrentDevices::SameTariff {
                limit: subscription.device_limit,
                extra: subscription.extra_devices,
            });
        }
        current_total(subscription, own_included).map(|total| CurrentDevices::Other { total })
    }

    pub fn total(self, included: u32) -> u32 {
        match self {
            CurrentDevices::SameTariff { limit, extra } => {
                limit.unwrap_or_else(|| included.saturating_add(extra))
            }
            CurrentDevices::Other { total } => total,
        }
    }
}

pub fn current_total(subscription: &Subscription, own_included: Option<u32>) -> Option<u32> {
    if subscription.kind == SubscriptionKind::Trial {
        return None;
    }
    subscription
        .device_limit
        .or_else(|| {
            own_included.map(|included| included.saturating_add(subscription.extra_devices))
        })
        .or(subscription.mirror.hwid_limit)
        .filter(|total| *total > 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DeviceChoice {
    pub free: u32,
    pub sellable: u32,
    pub suggested: u32,
}

impl DeviceChoice {
    pub fn new(included: u32, sellable: u32, current: Option<CurrentDevices>) -> Self {
        match current {
            None => DeviceChoice {
                free: included,
                sellable,
                suggested: 0,
            },
            Some(CurrentDevices::SameTariff { limit, extra }) => {
                let held = limit.unwrap_or_else(|| included.saturating_add(extra));
                let suggested = extra.min(sellable).min(held.saturating_sub(1));
                DeviceChoice {
                    free: held - suggested,
                    sellable,
                    suggested,
                }
            }
            Some(CurrentDevices::Other { total }) => DeviceChoice {
                free: included,
                sellable,
                suggested: total.saturating_sub(included).min(sellable),
            },
        }
    }

    pub fn total(&self, extra: u32) -> u32 {
        self.free.saturating_add(extra)
    }

    pub fn suggested_total(&self) -> u32 {
        self.total(self.suggested)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ClientId, SubscriptionId};
    use crate::money::Currency;
    use crate::subscription::{AutoRenewState, RemnaMirror};
    use chrono::Utc;
    use uuid::Uuid;

    fn subscription(tariff: Option<i64>, extra: u32, limit: Option<u32>) -> Subscription {
        Subscription {
            id: SubscriptionId(1),
            public_id: Uuid::nil(),
            client_id: ClientId(1),
            tariff_id: tariff.map(TariffId),
            kind: SubscriptionKind::Paid,
            remna: None,
            extra_devices: extra,
            period_started_at: None,
            period_days: None,
            autorenew: AutoRenewState::default(),
            mirror: RemnaMirror::default(),
            created_at: Utc::now(),
            ended_at: None,
            device_limit: limit,
            device_price: None,
            client_name: None,
            archived_at: None,
            deleted_by_client_at: None,
        }
    }

    fn same(limit: Option<u32>, extra: u32) -> Option<CurrentDevices> {
        Some(CurrentDevices::SameTariff { limit, extra })
    }

    #[test]
    fn новая_подписка_начинается_с_устройств_тарифа() {
        let choice = DeviceChoice::new(3, 5, None);
        assert_eq!((choice.free, choice.suggested), (3, 0));
        assert_eq!(choice.total(2), 5);
    }

    #[test]
    fn продление_того_же_тарифа_подставляет_докупленные() {
        let choice = DeviceChoice::new(3, 5, same(None, 2));
        assert_eq!((choice.free, choice.suggested), (3, 2));
        assert_eq!(choice.suggested_total(), 5);
        assert_eq!(choice.total(0), 3);
    }

    #[test]
    fn устройства_сверх_продаваемых_остаются_без_доплаты() {
        let off = DeviceChoice::new(3, 0, same(None, 7));
        assert_eq!((off.free, off.suggested), (10, 0));
        assert_eq!(off.total(0), 10);
        let lowered = DeviceChoice::new(3, 5, same(None, 9));
        assert_eq!((lowered.free, lowered.suggested), (7, 5));
        assert_eq!(lowered.suggested_total(), 12);
        assert_eq!(lowered.total(2), 9);
    }

    #[test]
    fn ручной_лимит_показывается_и_сохраняется() {
        let manual = DeviceChoice::new(3, 5, same(Some(10), 0));
        assert_eq!((manual.free, manual.suggested), (10, 0));
        assert_eq!(manual.total(5), 15);
        let bought = DeviceChoice::new(3, 5, same(Some(10), 2));
        assert_eq!((bought.free, bought.suggested), (8, 2));
        assert_eq!(bought.suggested_total(), 10);
        let narrow = DeviceChoice::new(3, 5, same(Some(2), 2));
        assert_eq!((narrow.free, narrow.suggested), (1, 1));
        assert_eq!(narrow.total(0), 1);
    }

    #[test]
    fn другой_тариф_подставляет_нынешнее_число_в_пределах_тарифа() {
        let other = Some(CurrentDevices::Other { total: 10 });
        let roomy = DeviceChoice::new(3, 10, other);
        assert_eq!((roomy.free, roomy.suggested), (3, 7));
        let tight = DeviceChoice::new(3, 4, other);
        assert_eq!(tight.suggested_total(), 7);
        let closed = DeviceChoice::new(3, 0, other);
        assert_eq!(closed.suggested_total(), 3);
        let bigger = DeviceChoice::new(12, 5, other);
        assert_eq!((bigger.free, bigger.suggested), (12, 0));
    }

    #[test]
    fn докупка_продаётся_только_с_модулем_и_ценой_в_валюте() {
        let mut tariff = crate::tariff::fixtures::standard();
        assert_eq!(tariff.devices.sellable(true, Currency::Usd), 2);
        assert_eq!(tariff.devices.sellable(false, Currency::Usd), 0);
        if let Some(extra) = tariff.devices.extra.as_mut() {
            extra.monthly.rub = None;
        }
        assert_eq!(tariff.devices.sellable(true, Currency::Rub), 0);
        tariff.devices.extra = None;
        assert_eq!(tariff.devices.sellable(true, Currency::Usd), 0);
    }

    #[test]
    fn нынешнее_число_устройств_берётся_из_подписки() {
        let tariff = TariffId(7);
        let own = subscription(Some(7), 2, None);
        assert_eq!(CurrentDevices::of(&own, tariff, Some(3)), same(None, 2));
        let switched = subscription(Some(5), 2, None);
        assert_eq!(
            CurrentDevices::of(&switched, tariff, Some(4)),
            Some(CurrentDevices::Other { total: 6 })
        );
        let manual = subscription(Some(5), 2, Some(9));
        assert_eq!(
            CurrentDevices::of(&manual, tariff, Some(4)),
            Some(CurrentDevices::Other { total: 9 })
        );
        let mut imported = subscription(None, 0, None);
        assert_eq!(CurrentDevices::of(&imported, tariff, None), None);
        imported.mirror.hwid_limit = Some(10);
        assert_eq!(
            CurrentDevices::of(&imported, tariff, None),
            Some(CurrentDevices::Other { total: 10 })
        );
        let mut trial = subscription(None, 0, None);
        trial.kind = SubscriptionKind::Trial;
        trial.mirror.hwid_limit = Some(5);
        assert_eq!(CurrentDevices::of(&trial, tariff, None), None);
        assert_eq!(current_total(&trial, None), None);
        assert_eq!(same(Some(10), 2).unwrap().total(3), 10);
        assert_eq!(same(None, 2).unwrap().total(3), 5);
    }
}
