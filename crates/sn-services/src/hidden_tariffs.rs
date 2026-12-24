use crate::checkout::TariffOffer;
use crate::error::ServiceResult;
use crate::services::Services;
use chrono::{DateTime, Utc};
use sn_domain::ids::{ClientId, SubscriptionId, TariffId};
use sn_domain::renewal::hidden_renewal_open;
use sn_domain::subscription::{Subscription, SubscriptionKind};
use sn_domain::tariff::Tariff;
use sn_store::{Db, StoreError};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

pub(crate) fn holds(subscription: &Subscription, tariff: &Tariff) -> bool {
    subscription.tariff_id == Some(tariff.id)
        && subscription.kind != SubscriptionKind::Trial
        && subscription.ended_at.is_none()
}

pub(crate) fn renews(subscription: &Subscription, tariff: &Tariff, now: DateTime<Utc>) -> bool {
    tariff.renews_hidden()
        && holds(subscription, tariff)
        && hidden_renewal_open(subscription.mirror.expire_at, now)
}

pub(crate) async fn held(
    db: &mut impl Db,
    client_id: Option<ClientId>,
    tariffs: &[Tariff],
    now: DateTime<Utc>,
) -> ServiceResult<BTreeMap<TariffId, Vec<SubscriptionId>>> {
    let mut found: BTreeMap<TariffId, Vec<SubscriptionId>> = BTreeMap::new();
    let Some(client_id) = client_id.filter(|_| tariffs.iter().any(Tariff::renews_hidden)) else {
        return Ok(found);
    };
    for subscription in db.subscriptions().by_client(client_id).await? {
        if let Some(tariff) = tariffs.iter().find(|t| renews(&subscription, t, now)) {
            found.entry(tariff.id).or_default().push(subscription.id);
        }
    }
    Ok(found)
}

pub fn keep(
    services: &Services,
    target: Option<SubscriptionId>,
    offers: Vec<TariffOffer>,
) -> Vec<TariffOffer> {
    let any = target.is_none() && !services.settings().multi_subscriptions;
    offers
        .into_iter()
        .filter(|offer| any || offer.is_for(target))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Stays,
    Leaves(String),
}

pub async fn choice(
    services: &Services,
    client_id: ClientId,
    target: Option<SubscriptionId>,
    picked: TariffId,
) -> ServiceResult<Option<Choice>> {
    let Some(target) = target else {
        return Ok(None);
    };
    let mut conn = services.store().conn().await?;
    let subscription = conn.subscriptions().get(target).await?;
    let Some(own) = subscription
        .tariff_id
        .filter(|_| subscription.client_id == client_id)
    else {
        return Ok(None);
    };
    let own = match conn.tariffs().get(own).await {
        Ok(tariff) => tariff,
        Err(StoreError::NotFound(_)) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    Ok(
        renews(&subscription, &own, services.now()).then_some(match own.id == picked {
            true => Choice::Stays,
            false => Choice::Leaves(own.name),
        }),
    )
}
