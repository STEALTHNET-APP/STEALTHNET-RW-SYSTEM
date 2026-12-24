use crate::checkout::{TariffOffer, held_subscriptions};
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::Serialize;
use sn_domain::access::ClientChannel;
use sn_domain::ids::{CategoryId, ClientId, PeriodId, SquadId, SubscriptionId, TariffId};
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_domain::money::{Money, Stars};
use sn_domain::settings::RenewalScope;
use sn_domain::subscription::{Subscription, SubscriptionKind};
use sn_domain::tariff::{DeviceDiscount, ExtraDevices, Tariff};
use sn_domain::traffic::TrafficPolicy;
use sn_store::Db;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

pub const OTHER_TARIFF: &str = "renewal.other_tariff";

#[derive(PartialEq)]
struct PlanTerms {
    included: u32,
    extra: Option<(u32, Money, Option<Stars>, Vec<DeviceDiscount>)>,
    traffic: Option<TrafficPolicy>,
    squads: BTreeSet<SquadId>,
    external_squad: Option<SquadId>,
}

impl PlanTerms {
    fn of(services: &Services, tariff: &Tariff, period: PeriodId) -> PlanTerms {
        let traffic = tariff.traffic_for(Some(period));
        PlanTerms {
            included: tariff.devices.included,
            extra: sellable(services, tariff).map(|(extra, monthly)| {
                (
                    extra.max,
                    monthly,
                    extra.monthly_stars,
                    tariff.device_discounts.clone(),
                )
            }),
            traffic: traffic.is_limited().then_some(traffic),
            squads: tariff.squads.iter().copied().collect(),
            external_squad: tariff.external_squad,
        }
    }
}

pub fn sellable(services: &Services, tariff: &Tariff) -> Option<(ExtraDevices, Money)> {
    let extra = tariff
        .devices
        .extra
        .clone()
        .filter(|e| e.max > 0 && services.modules().is_enabled(ModuleId::Options))?;
    let monthly = extra.monthly.get(services.settings().currency)?;
    Some((extra, monthly))
}

pub fn same_plan(
    services: &Services,
    own: &TariffOffer,
    offers: &[TariffOffer],
) -> Vec<TariffOffer> {
    let [period] = own.periods.as_slice() else {
        return vec![own.clone()];
    };
    let terms = PlanTerms::of(services, &own.tariff, period.period_id);
    let mut lengths = BTreeSet::from([period.days]);
    offers
        .iter()
        .filter(|offer| {
            if offer.tariff.id == own.tariff.id {
                return true;
            }
            let [only] = offer.periods.as_slice() else {
                return false;
            };
            offer.category.id == own.category.id
                && PlanTerms::of(services, &offer.tariff, only.period_id) == terms
                && lengths.insert(only.days)
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenewalPlans {
    pub subscriptions: BTreeMap<SubscriptionId, Vec<TariffId>>,
    pub fresh: Vec<TariffId>,
    #[serde(skip)]
    extends: Vec<TariffId>,
}

impl RenewalPlans {
    pub fn allows(&self, subscription: SubscriptionId, tariff: TariffId) -> bool {
        self.subscriptions
            .get(&subscription)
            .is_none_or(|tariffs| tariffs.contains(&tariff))
    }

    pub fn keep(
        &self,
        target: Option<SubscriptionId>,
        offers: Vec<TariffOffer>,
    ) -> Vec<TariffOffer> {
        offers
            .into_iter()
            .filter(|offer| match target {
                Some(id) => offer.is_for(target) && self.allows(id, offer.tariff.id),
                None => {
                    self.fresh.contains(&offer.tariff.id) || self.extends.contains(&offer.tariff.id)
                }
            })
            .collect()
    }
}

struct Room<'a> {
    offers: &'a [TariffOffer],
    held: BTreeMap<CategoryId, Vec<SubscriptionId>>,
}

impl Room<'_> {
    fn full(&self, offer: &TariffOffer) -> Option<&[SubscriptionId]> {
        let held = self.held.get(&offer.category.id)?;
        offer
            .category
            .is_full(true, held.len())
            .then_some(held.as_slice())
    }

    fn takes(&self, offer: &TariffOffer, subscription: SubscriptionId) -> bool {
        self.full(offer)
            .is_none_or(|held| held.contains(&subscription))
    }
}

fn allowed(
    services: &Services,
    scope: RenewalScope,
    room: &Room<'_>,
    blocked: &BTreeSet<TariffId>,
    subscription: SubscriptionId,
    tariff: TariffId,
    category: Option<CategoryId>,
) -> Option<Vec<TariffId>> {
    let usable: Vec<TariffOffer> = room
        .offers
        .iter()
        .filter(|o| {
            o.is_for(Some(subscription))
                && !blocked.contains(&o.tariff.id)
                && room.takes(o, subscription)
        })
        .cloned()
        .collect();
    let own = usable.iter().find(|o| o.tariff.id == tariff);
    let found = match (own, scope) {
        (_, RenewalScope::Any) => return None,
        (Some(own), RenewalScope::Own) => same_plan(services, own, &usable),
        _ => usable
            .iter()
            .filter(|o| Some(o.category.id) == category)
            .cloned()
            .collect(),
    };
    (!found.is_empty()).then(|| found.into_iter().map(|o| o.tariff.id).collect())
}

async fn last_category(db: &mut impl Db, tariff: TariffId) -> ServiceResult<Option<CategoryId>> {
    let found: Option<i64> = sqlx::query_scalar("SELECT category_id FROM tariffs WHERE id = $1")
        .bind(tariff.0)
        .fetch_optional(db.conn())
        .await?;
    Ok(found.map(CategoryId))
}

pub async fn plans(
    services: &Services,
    client_id: ClientId,
    offers: &[TariffOffer],
) -> ServiceResult<Option<RenewalPlans>> {
    let scope = services.settings().renewal_rule();
    if scope.is_any() {
        return Ok(None);
    }
    let mut conn = services.store().conn().await?;
    let live: Vec<Subscription> = conn
        .subscriptions()
        .by_client(client_id)
        .await?
        .into_iter()
        .filter(|s| s.ended_at.is_none())
        .collect();
    let blocked: BTreeSet<TariffId> = conn
        .client_tariff_blocks()
        .list(client_id)
        .await?
        .into_iter()
        .map(|block| block.tariff_id)
        .collect();
    let mut held: BTreeMap<CategoryId, Vec<SubscriptionId>> = BTreeMap::new();
    for item in held_subscriptions(&mut conn, &live).await? {
        if let Some(category) = item.category_id {
            held.entry(category).or_default().push(item.id);
        }
    }
    let room = Room { offers, held };
    let mut subscriptions = BTreeMap::new();
    for subscription in &live {
        let Some(tariff) = subscription
            .tariff_id
            .filter(|_| subscription.kind != SubscriptionKind::Trial)
        else {
            continue;
        };
        let category = last_category(&mut conn, tariff).await?;
        if let Some(tariffs) = allowed(
            services,
            scope,
            &room,
            &blocked,
            subscription.id,
            tariff,
            category,
        ) {
            subscriptions.insert(subscription.id, tariffs);
        }
    }
    let trial = |id: SubscriptionId| {
        live.iter()
            .any(|s| s.id == id && s.kind == SubscriptionKind::Trial)
    };
    let mut found = RenewalPlans {
        subscriptions,
        fresh: Vec::new(),
        extends: Vec::new(),
    };
    for offer in offers.iter().filter(|offer| offer.is_for(None)) {
        let id = offer.tariff.id;
        match room.full(offer) {
            None => found.fresh.push(id),
            Some([only]) if trial(*only) => found.fresh.push(id),
            Some(held) if held.iter().any(|sub| found.allows(*sub, id)) => found.extends.push(id),
            Some(_) => {}
        }
    }
    Ok(Some(found))
}

fn refusal(own: bool, fresh: bool) -> ServiceError {
    let (ru, en) = if own {
        (
            "Эту подписку можно продлить только по её тарифу.",
            "This subscription can only be renewed on its own plan.",
        )
    } else {
        (
            "Эту подписку можно продлить только по тарифам её категории.",
            "This subscription can only be renewed on plans from its category.",
        )
    };
    let mut text = lang::pick(ru, en).to_string();
    if fresh {
        text.push_str(lang::pick(
            " Другой тариф можно оформить новой подпиской.",
            " You can get another plan as a new subscription.",
        ));
    }
    ServiceError::rejected(OTHER_TARIFF, text)
}

pub(crate) async fn allow(
    services: &Services,
    client_id: ClientId,
    current: Option<&Subscription>,
    tariff: &Tariff,
    channel: Option<ClientChannel>,
) -> ServiceResult<()> {
    let settings = services.settings();
    let scope = settings.renewal_rule();
    if scope.is_any() || !tariff.is_offered(settings.currency) {
        return Ok(());
    }
    let Some((current, own)) = current
        .filter(|s| s.kind != SubscriptionKind::Trial)
        .and_then(|s| s.tariff_id.map(|own| (s, own)))
        .filter(|(_, own)| *own != tariff.id)
    else {
        return Ok(());
    };
    let offers = services
        .checkout()
        .catalog_in(channel, Some(client_id))
        .await?;
    let Some(plans) = plans(services, client_id, &offers).await? else {
        return Ok(());
    };
    if plans.allows(current.id, tariff.id) {
        return Ok(());
    }
    let holds_own = plans
        .subscriptions
        .get(&current.id)
        .is_some_and(|tariffs| tariffs.contains(&own));
    Err(refusal(
        scope == RenewalScope::Own && holds_own,
        plans.fresh.contains(&tariff.id),
    ))
}
