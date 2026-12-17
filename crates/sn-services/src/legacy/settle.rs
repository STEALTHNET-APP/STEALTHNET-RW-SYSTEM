use super::matcher::{Matched, RemnaIndex};
use super::model::*;
use super::stealthnet_carry::{only, variant_period};
use sn_domain::subscription::SubscriptionKind;
use std::collections::{HashMap, HashSet};

const SAME_VOLUME: &str = "у нескольких вариантов такой же объём, а оплаты не показывают, какой из них куплен. Сверьте тариф в карточке клиента";
const BY_PAYMENT: &str = "вариант взят по оплате: объём в Remnawave не совпадает ни с одним вариантом, например из-за докупки или остатка. Сверьте тариф в карточке клиента";
const GROWN: &str = "вариант взят по объёму в Remnawave, а он мог накопиться из нескольких покупок. По оплатам вариант не виден. Сверьте тариф в карточке клиента";

struct Volume {
    name: String,
    limit: Option<u64>,
    delta: i64,
}

struct Evidence<'a> {
    history: &'a [LPaidVolume],
    held: Option<Option<u64>>,
    reset: OldReset,
    topped: bool,
}

struct Chosen {
    variant: Option<String>,
    doubt: Option<String>,
}

fn sure(variant: &str) -> Chosen {
    Chosen {
        variant: Some(variant.to_string()),
        doubt: None,
    }
}

fn unsure(variant: &str, doubt: impl Into<String>) -> Chosen {
    Chosen {
        variant: Some(variant.to_string()),
        doubt: Some(doubt.into()),
    }
}

fn choose(choices: &[LChoice], volumes: &HashMap<String, Volume>, seen: &Evidence<'_>) -> Chosen {
    let manual = seen.history.iter().find(|p| !p.auto);
    let bought = manual.and_then(only);
    let own = seen
        .history
        .iter()
        .filter(|p| !p.auto)
        .position(|p| p.linked)
        .and_then(|at| {
            let mut manual = seen.history.iter().filter(|p| !p.auto);
            let later: Vec<&LPaidVolume> = manual.by_ref().take(at).collect();
            let paid = manual.next().filter(|p| p.by_id)?;
            Some((only(paid)?, later))
        });
    if let Some((variant, later)) = own {
        let other = later.into_iter().filter_map(only).find(|v| *v != variant);
        return match other {
            None => sure(variant),
            Some(other) => unsure(
                variant,
                format!(
                    "вариант взят из последней оплаты этой подписки. Более поздняя оплата того же тарифа, «{}», к подписке не привязана и могла быть за другую. Сверьте тариф в карточке клиента",
                    volumes.get(other).map_or("", |v| v.name.as_str())
                ),
            ),
        };
    }
    let same: Vec<&str> = choices
        .iter()
        .map(|c| c.tariff_old_id.as_str())
        .filter(|id| {
            seen.held
                .is_some_and(|held| volumes.get(*id).is_some_and(|v| v.limit == held))
        })
        .collect();
    let Some(first) = same.first().copied() else {
        let known = bought.or_else(|| seen.history.iter().find_map(only));
        return match known {
            Some(variant) => unsure(variant, BY_PAYMENT),
            None => nothing(seen.history.is_empty()),
        };
    };
    let grows = seen.topped
        || match seen.reset {
            OldReset::Adds => true,
            OldReset::Carries => seen.held == Some(None),
            OldReset::Fresh => false,
        };
    if let Some(paid) = bought {
        if same.contains(&paid.as_str()) {
            return sure(paid);
        }
        let more = match (volumes.get(paid).and_then(|v| v.limit), seen.held.flatten()) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(paid), Some(held)) => paid > held,
        };
        if !more {
            let name = |id: &str| volumes.get(id).map_or("", |v| v.name.as_str());
            let (taken, why) = if grows {
                (
                    paid.as_str(),
                    "взят оплаченный, потому что объём в Remnawave мог накопиться",
                )
            } else {
                (first, "взят тот, чей объём стоит у клиента")
            };
            return unsure(
                taken,
                format!(
                    "по оплате это «{}», а по объёму в Remnawave «{}»: {why}. Сверьте тариф в карточке клиента",
                    name(paid),
                    name(first)
                ),
            );
        }
    }
    let picked = match same.as_slice() {
        [variant] => Some(*variant),
        _ => seen.history.iter().find_map(|paid| {
            let mut fits = paid
                .fits
                .iter()
                .map(String::as_str)
                .filter(|v| same.contains(v));
            match (fits.next(), fits.next()) {
                (Some(variant), None) => Some(variant),
                _ => None,
            }
        }),
    };
    match picked {
        None => unsure(first, SAME_VOLUME),
        Some(variant) if bought.is_none() && grows && (seen.topped || seen.history.len() > 1) => {
            unsure(variant, GROWN)
        }
        Some(variant) => sure(variant),
    }
}

fn nothing(no_payments: bool) -> Chosen {
    let why = if no_payments {
        "оплат этой подписки в копии нет"
    } else {
        "сумма оплаты не подходит ни одному варианту или подходит сразу нескольким"
    };
    Chosen {
        variant: None,
        doubt: Some(format!(
            "вариант объёма не определён: объём в Remnawave не совпадает ни с одним, {why}. Подписка перенесётся на основной вариант, при продлении клиент получит его объём и цену. Если у клиента другой, смените тариф в карточке клиента"
        )),
    }
}

struct Renewal {
    option: Option<String>,
    days: u32,
    free: bool,
}

fn renewal(terms: &LTerms, wish: &LRenewWish, delta: i64) -> Renewal {
    let saved = wish
        .option
        .as_ref()
        .and_then(|id| terms.options.iter().find(|o| o.old_id == *id));
    let by_price = || {
        let price = wish.custom_minor?;
        terms
            .options
            .iter()
            .find(|o| o.price_minor.and_then(|p| p.checked_add(delta)) == Some(price))
    };
    let cheapest = || {
        terms
            .options
            .iter()
            .filter(|_| wish.cheapest)
            .min_by_key(|o| o.price_minor.unwrap_or(i64::MAX))
    };
    let option = saved.or_else(by_price).or_else(cheapest);
    let days = option.map_or(terms.days, |o| o.days);
    let base = match option {
        Some(option) => option.price_minor,
        None => wish
            .custom_minor
            .filter(|_| terms.options.is_empty() && wish.devices_minor <= 0)
            .or(terms.price_minor),
    };
    Renewal {
        option: option.map(|o| o.old_id.clone()),
        days,
        free: base.is_some_and(|base| old_price(base.saturating_add(delta), days, wish) <= 0.0),
    }
}

fn old_price(base_minor: i64, days: u32, wish: &LRenewWish) -> f64 {
    let devices = if wish.devices_minor > 0 {
        (wish.devices_minor as f64 / 100.0 * (f64::from(days) / 30.0)).floor()
    } else {
        0.0
    };
    let full = base_minor as f64 / 100.0 + devices;
    if wish.discount > 0.0 {
        (full * (1.0 - wish.discount / 100.0)).floor()
    } else {
        full
    }
}

pub const CODES: [&str; 7] = [
    "variant_unclear",
    "autorenew_client",
    "subscription_changed",
    "subscription_differs",
    "subscription_gone",
    "subscription_owner",
    super::follow::REFRESHED,
];

pub struct Before {
    subscriptions: Vec<LSubscription>,
    invoices: Vec<LInvoice>,
    skipped: Vec<Skip>,
    problems: usize,
}

impl Before {
    pub fn of(legacy: &Legacy) -> Self {
        Before {
            subscriptions: legacy.subscriptions.clone(),
            invoices: legacy.invoices.clone(),
            skipped: legacy.skipped.clone(),
            problems: legacy.problems.len(),
        }
    }

    pub fn restore(self, legacy: &mut Legacy) {
        legacy.subscriptions = self.subscriptions;
        legacy.invoices = self.invoices;
        legacy.skipped = self.skipped;
        legacy.problems.truncate(self.problems);
        legacy.carried.doubts.clear();
    }
}

pub fn settle(
    legacy: &mut Legacy,
    index: Option<&RemnaIndex>,
    matched: &[Matched],
    moved: &HashSet<String>,
) {
    let carried = &legacy.carried;
    if carried.volumes.is_empty()
        && carried.renewals.is_empty()
        && carried.client_renewals.is_empty()
    {
        return;
    }
    let limits: HashMap<&str, Option<u64>> = legacy
        .tariffs
        .iter()
        .map(|t| (t.old_id.as_str(), t.traffic_limit_bytes))
        .collect();
    let names: HashMap<String, String> = legacy
        .tariffs
        .iter()
        .map(|t| (t.old_id.clone(), t.name.clone()))
        .collect();
    let volumes: HashMap<String, Volume> = legacy
        .carried
        .choices
        .values()
        .flatten()
        .map(|choice| {
            let volume = Volume {
                name: names
                    .get(&choice.tariff_old_id)
                    .cloned()
                    .unwrap_or_default(),
                limit: limits.get(choice.tariff_old_id.as_str()).copied().flatten(),
                delta: choice.delta_minor,
            };
            (choice.tariff_old_id.clone(), volume)
        })
        .collect();
    let who: HashMap<String, String> = legacy
        .clients
        .iter()
        .map(|c| (c.old_id.clone(), c.who()))
        .collect();
    let mut subscriptions = std::mem::take(&mut legacy.subscriptions);
    let mut chosen: HashMap<String, String> = HashMap::new();
    let mut doubts: HashMap<String, String> = HashMap::new();
    let mut unclear = 0u64;
    let mut hidden = 0u64;
    let mut free = 0u64;
    for (at, sub) in subscriptions.iter_mut().enumerate() {
        let Some(base) = sub.tariff_old_id.clone() else {
            continue;
        };
        let found = match (index, matched.get(at)) {
            (Some(index), Some(Matched::Found(i, _))) => Some(&index.users[*i]),
            _ => None,
        };
        let fresh = found.is_some() && !moved.contains(&sub.old_id);
        if fresh
            && sub.ordinal == 0
            && !sub.autorenew
            && legacy.carried.client_renewals.contains(&sub.client_old_id)
        {
            hidden += 1;
            legacy.problem(
                "autorenew_client",
                "client",
                Some(sub.client_old_id.clone()),
                who.get(&sub.client_old_id).cloned(),
                "Автопродление в старой панели включено в профиле клиента, а у самой подписки выключено. Здесь оно останется выключенным. Если оно нужно, включите его в карточке клиента",
            );
        }
        if sub.kind != SubscriptionKind::Trial
            && let Some(history) = legacy.carried.volumes.get(&sub.old_id)
            && let Some(choices) = legacy.carried.choices.get(&base)
        {
            let held = found.map(|user| {
                u64::try_from(user.traffic_limit_bytes)
                    .ok()
                    .filter(|limit| *limit > 0)
            });
            let seen = Evidence {
                history,
                held,
                reset: legacy
                    .carried
                    .resets
                    .get(&base)
                    .copied()
                    .unwrap_or(OldReset::Adds),
                topped: legacy.carried.topped.contains(&sub.old_id),
            };
            let Chosen { variant, doubt } = choose(choices, &volumes, &seen);
            if let Some(variant) = variant {
                sub.tariff_old_id = Some(variant.clone());
                chosen.insert(sub.old_id.clone(), variant);
            }
            let tariff = sub.tariff_old_id.as_deref().unwrap_or(&base);
            if let Some(doubt) = &doubt {
                doubts.insert(sub.old_id.clone(), doubt.clone());
            }
            if let Some(doubt) = doubt.filter(|_| fresh) {
                unclear += 1;
                legacy.problem(
                    "variant_unclear",
                    "subscription",
                    Some(sub.old_id.clone()),
                    who.get(&sub.client_old_id).cloned(),
                    format!(
                        "Тариф «{}»: {doubt}",
                        names.get(tariff).map(String::as_str).unwrap_or_default()
                    ),
                );
            }
        }
        if let Some(wish) = legacy.carried.renewals.get(&sub.old_id)
            && let Some(terms) = legacy.carried.terms.get(&base)
        {
            let variant = sub.tariff_old_id.as_deref().unwrap_or(&base);
            let delta = volumes.get(variant).map_or(0, |v| v.delta);
            let plan = renewal(terms, wish, delta);
            sub.autorenew_period_old_id = variant_period(&base, variant, plan.option);
            sub.autorenew_days = Some(plan.days);
            if plan.free && sub.autorenew {
                sub.autorenew = false;
                free += u64::from(fresh);
            }
        }
    }
    legacy.subscriptions = subscriptions;
    legacy.carried.doubts = doubts;
    legacy.skip(
        "autorenew_client",
        hidden,
        ["клиент, у которого", "клиента, у которых", "клиентов, у которых"],
        " автопродление включено в профиле, а у самой подписки выключено: здесь оно останется выключенным. Список в отчёте.",
    );
    legacy.skip(
        "autorenew_free",
        free,
        [
            "подписка с автопродлением",
            "подписки с автопродлением",
            "подписок с автопродлением",
        ],
        " и ценой продления 0. Старая панель такие не продлевала, поэтому здесь автопродление будет выключено.",
    );
    legacy.skip(
        "variant_unclear",
        unclear,
        ["подписка, у которой", "подписки, у которых", "подписок, у которых"],
        " вариант объёма не определяется точно. Перенос это не остановит, но тариф нужно сверить: список в отчёте.",
    );
    for invoice in &mut legacy.invoices {
        if !legacy.carried.volume_invoices.contains(&invoice.old_id) {
            continue;
        }
        if let InvoicePurpose::Tariff {
            tariff_old_id,
            period_old_id,
            subscription_old_id: Some(sub),
            ..
        } = &mut invoice.purpose
            && let Some(variant) = chosen.get(sub)
        {
            *period_old_id = variant_period(tariff_old_id, variant, period_old_id.take());
            *tariff_old_id = variant.clone();
        }
    }
}

pub fn shorter(days: u32, offered: &[u32]) -> Option<u32> {
    offered
        .iter()
        .copied()
        .filter(|d| *d <= days)
        .max()
        .or_else(|| offered.iter().copied().min())
}
