use super::matcher::{Matched, RemnaIndex};
use super::model::*;
use super::stealthnet_carry::{only, variant_period};
use sn_domain::subscription::SubscriptionKind;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const SAME_VOLUME: &str = "у нескольких вариантов такой же объём, а оплаты не показывают, какой из них куплен. Сверьте тариф в карточке клиента";
const BY_AMOUNT: &str = "вариант взят по сумме оплаты: объём в Remnawave не совпадает ни с одним вариантом, например из-за докупки или остатка. Сверьте тариф в карточке клиента";

struct Volume {
    limit: Option<u64>,
    delta: i64,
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

fn choose(
    choices: &[LChoice],
    volumes: &HashMap<String, Volume>,
    history: &[LPaidVolume],
    held: Option<Option<u64>>,
) -> Chosen {
    if let Some(last) = history.first().filter(|p| p.by_id)
        && let Some(variant) = only(last)
    {
        return sure(variant);
    }
    let same: Vec<&str> = choices
        .iter()
        .map(|c| c.tariff_old_id.as_str())
        .filter(|id| held.is_some_and(|held| volumes.get(*id).is_some_and(|v| v.limit == held)))
        .collect();
    if let [variant] = same.as_slice() {
        return sure(variant);
    }
    if let Some(first) = same.first() {
        let paid = history.iter().find_map(|paid| {
            let mut fits = paid.fits.iter().filter(|v| same.contains(&v.as_str()));
            match (fits.next(), fits.next()) {
                (Some(variant), None) => Some(variant),
                _ => None,
            }
        });
        return match paid {
            Some(variant) => sure(variant),
            None => Chosen {
                variant: Some((*first).to_string()),
                doubt: Some(SAME_VOLUME.into()),
            },
        };
    }
    if let Some(variant) = history.iter().find_map(only) {
        return Chosen {
            variant: Some(variant.clone()),
            doubt: Some(BY_AMOUNT.into()),
        };
    }
    let why = if history.is_empty() {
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

fn renewal(terms: &LTerms, wish: &LRenewWish, delta: i64) -> (Option<String>, u32) {
    if let Some(option) = wish
        .option
        .as_ref()
        .and_then(|id| terms.options.iter().find(|o| o.old_id == *id))
    {
        return (Some(option.old_id.clone()), option.days);
    }
    if let Some(price) = wish.custom_minor
        && let Some(option) = terms
            .options
            .iter()
            .find(|o| o.price_minor.and_then(|p| p.checked_add(delta)) == Some(price))
    {
        return (Some(option.old_id.clone()), option.days);
    }
    if wish.cheapest
        && let Some(option) = terms
            .options
            .iter()
            .min_by_key(|o| o.price_minor.unwrap_or(i64::MAX))
    {
        return (Some(option.old_id.clone()), option.days);
    }
    (None, terms.days)
}

pub fn settle<'a>(
    legacy: &'a Legacy,
    index: Option<&RemnaIndex>,
    matched: &[Matched],
    moved: &HashSet<&str>,
) -> Cow<'a, Legacy> {
    let carried = &legacy.carried;
    if carried.volumes.is_empty()
        && carried.renewals.is_empty()
        && carried.client_renewals.is_empty()
    {
        return Cow::Borrowed(legacy);
    }
    let mut legacy = legacy.clone();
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
    let mut unclear = 0u64;
    let mut hidden = 0u64;
    for (at, sub) in subscriptions.iter_mut().enumerate() {
        let Some(base) = sub.tariff_old_id.clone() else {
            continue;
        };
        let found = match (index, matched.get(at)) {
            (Some(index), Some(Matched::Found(i, _))) => Some(&index.users[*i]),
            _ => None,
        };
        let fresh = found.is_some() && !moved.contains(sub.old_id.as_str());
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
            let Chosen { variant, doubt } = choose(choices, &volumes, history, held);
            if let Some(variant) = variant {
                sub.tariff_old_id = Some(variant.clone());
                chosen.insert(sub.old_id.clone(), variant);
            }
            if let Some(doubt) = doubt.filter(|_| fresh) {
                unclear += 1;
                let tariff = sub.tariff_old_id.as_deref().unwrap_or(&base);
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
            let (option, days) = renewal(terms, wish, delta);
            sub.autorenew_period_old_id = variant_period(&base, variant, option);
            sub.autorenew_days = Some(days);
        }
    }
    legacy.subscriptions = subscriptions;
    legacy.skip(
        "autorenew_client",
        hidden,
        ["клиент, у которого", "клиента, у которых", "клиентов, у которых"],
        " автопродление включено в профиле, а у самой подписки выключено: здесь оно останется выключенным. Список в отчёте.",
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
    Cow::Owned(legacy)
}

pub fn shorter(days: u32, offered: &[u32]) -> Option<u32> {
    offered
        .iter()
        .copied()
        .filter(|d| *d <= days)
        .max()
        .or_else(|| offered.iter().copied().min())
}
