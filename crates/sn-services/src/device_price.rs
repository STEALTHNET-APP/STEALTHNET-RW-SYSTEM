use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::Serialize;
use sn_domain::device_price::{MAX_DEVICE_PRICE_MINOR, devices_for, own_device_price};
use sn_domain::format;
use sn_domain::money::{Currency, Money};
use sn_domain::subscription::{Subscription, SubscriptionKind};
use sn_store::{Db, audit_entity};

#[cfg(test)]
mod tests;

pub const PRICE_CHANGED: &str = "subscription.device_price";
pub const INVALID: &str = "subscription.device_price";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnDevices {
    pub price: Money,
    pub applies: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renewal: Option<Money>,
}

pub(crate) fn target(
    services: &Services,
    subscription: &Subscription,
    minor: Option<Option<i64>>,
) -> ServiceResult<Option<Option<Money>>> {
    let Some(minor) = minor else {
        return Ok(None);
    };
    let Some(minor) = minor else {
        return Ok(Some(None));
    };
    if subscription.kind == SubscriptionKind::Trial || subscription.tariff_id.is_none() {
        return Err(ServiceError::rejected(
            INVALID,
            "Своя цена устройств ставится подписке с тарифом, а у этой тарифа нет",
        ));
    }
    if !(0..=MAX_DEVICE_PRICE_MINOR).contains(&minor) {
        return Err(ServiceError::rejected(
            INVALID,
            "Цена устройства указана неверно",
        ));
    }
    let currency = services.settings().currency;
    if minor % currency.rounding_step() != 0 {
        return Err(ServiceError::rejected(
            INVALID,
            "Цена в рублях задаётся целыми рублями",
        ));
    }
    Ok(Some(Some(Money::new(minor, currency))))
}

pub(crate) fn applies(
    subscription: &Subscription,
    price: Option<Money>,
    currency: Currency,
) -> bool {
    subscription.kind != SubscriptionKind::Trial
        && subscription.tariff_id.is_some()
        && price.is_some_and(|price| price.currency == currency)
}

pub(crate) async fn save(
    services: &Services,
    subscription: &Subscription,
    price: Option<Money>,
    actor: Actor,
) -> ServiceResult<()> {
    if subscription.device_price == price {
        return Ok(());
    }
    let mut tx = services.store().begin().await?;
    if !tx
        .subscriptions()
        .set_device_price(subscription.id, subscription.tariff_id, price)
        .await?
    {
        return Err(ServiceError::rejected(
            INVALID,
            "У подписки сменился тариф, цена устройств не сохранена. Обновите карточку",
        ));
    }
    let shown = |price: Option<Money>| {
        price.map_or_else(|| "как в тарифе".to_string(), format::money_compact)
    };
    tx.audit()
        .record(&actor.audit(
            PRICE_CHANGED,
            audit_entity::SUBSCRIPTION,
            Some(subscription.id.0),
            serde_json::json!({
                "client_id": subscription.client_id,
                "before": shown(subscription.device_price),
                "after": shown(price),
            }),
        ))
        .await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) fn personal_brief(
    tariff: &mut Option<crate::clients::TariffBrief>,
    subscription: &Subscription,
    currency: Currency,
) -> Option<OwnDevices> {
    let price = subscription.device_price?;
    let brief = tariff.as_mut()?;
    let applies = own_device_price(subscription, brief.id, currency).is_some();
    if applies {
        brief.devices = devices_for(
            brief.devices.clone(),
            brief.id,
            Some(subscription),
            currency,
        );
    }
    Some(OwnDevices {
        price,
        applies,
        renewal: None,
    })
}
