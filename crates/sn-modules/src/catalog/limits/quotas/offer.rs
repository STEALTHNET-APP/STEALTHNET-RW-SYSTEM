use super::store;
use super::{QuotaPeriod, QuotaRule, quota_window};
use crate::catalog::limits::{offset_of, skip};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sn_domain::client::Locale;
use sn_domain::ids::SubscriptionId;
use sn_domain::lang;
use sn_domain::pricing::QuotaShare;
use sn_store::{Db, StoreResult};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubQuota {
    pub rule_id: i64,
    pub title: String,
    pub period: QuotaPeriod,
    pub used_bytes: u64,
    pub limit_bytes: u64,
    pub resets_at: DateTime<Utc>,
    pub checked_at: Option<DateTime<Utc>>,
    pub cut: bool,
    pub free: bool,
    pub sell: bool,
    pub carry: bool,
    #[serde(skip)]
    pub show: bool,
    #[serde(skip)]
    pub share: QuotaShare,
}

pub async fn of_subscriptions(
    db: &mut impl Db,
    subscriptions: &[SubscriptionId],
    now: DateTime<Utc>,
) -> StoreResult<HashMap<SubscriptionId, Vec<SubQuota>>> {
    let mut out: HashMap<SubscriptionId, Vec<SubQuota>> = HashMap::new();
    if subscriptions.is_empty() {
        return Ok(out);
    }
    let rules: Vec<QuotaRule> = store::open_rules(db).await?;
    if rules.is_empty() {
        return Ok(out);
    }
    let skip = skip::stored(db).await?;
    let offset = offset_of(crate::catalog::limits::store::offset_minutes(db).await?);
    let subs = store::subs_of(db, subscriptions).await?;
    let counters = store::counters_of(db, subscriptions).await?;
    let cuts = store::cuts_of(db, subscriptions).await?;
    let packs = store::packs_of(db, subscriptions).await?;
    for sub in &subs {
        let id = sub.facts.subscription_id;
        for rule in &rules {
            let scope = rule.scope();
            if !scope.matches(&sub.facts) {
                continue;
            }
            let cut = cuts.contains(&(rule.id, id));
            if !cut && skip.contains(&sub.facts.client_id.0) {
                continue;
            }
            let window = quota_window(rule.period, sub.anchor, now, offset);
            let known = counters.get(&(rule.id, id));
            let counter = known.filter(|counter| counter.window_start == window.starts_at);
            let earlier = known.filter(|_| rule.carry && counter.is_none());
            let (left, since) = earlier.map_or((0, window.starts_at), |counter| {
                (counter.unspent(), counter.window_end)
            });
            let threshold = scope.threshold(&sub.facts);
            let extra = match counter {
                Some(counter) => counter.extra,
                None => packs
                    .iter()
                    .filter(|pack| {
                        pack.subscription_id == id
                            && pack.rule_id.is_none_or(|of| of == rule.id)
                            && pack.applied_at >= since
                    })
                    .map(|pack| pack.bytes)
                    .fold(left, u64::saturating_add),
            };
            let free = counter.is_some_and(|counter| counter.free);
            out.entry(id).or_default().push(SubQuota {
                rule_id: rule.id,
                title: match (lang::current(), &rule.title_en) {
                    (Locale::En, Some(title)) => title.clone(),
                    _ => rule.title.clone(),
                },
                period: rule.period,
                used_bytes: counter.map_or(0, store::Counter::used),
                limit_bytes: threshold.saturating_add(extra),
                resets_at: window.ends_at,
                checked_at: rule.scanned_at,
                cut,
                free,
                sell: rule.sells() && !free,
                carry: rule.carry,
                show: rule.show_client,
                share: QuotaShare {
                    id: rule.id,
                    title: rule.title.clone(),
                    title_en: rule.title_en.clone(),
                },
            });
        }
    }
    Ok(out)
}

pub async fn sold(
    db: &mut impl Db,
    subscription: SubscriptionId,
    now: DateTime<Utc>,
) -> StoreResult<Vec<SubQuota>> {
    Ok(of_subscriptions(db, &[subscription], now)
        .await?
        .remove(&subscription)
        .unwrap_or_default()
        .into_iter()
        .filter(|quota| quota.sell)
        .collect())
}

pub async fn still_counted(
    db: &mut impl Db,
    subscription: SubscriptionId,
    promised: &[i64],
) -> StoreResult<Vec<QuotaShare>> {
    let rules = store::lock_rules(db, promised).await?;
    let subs = store::subs_of(db, &[subscription]).await?;
    let on = store::module_on(db, "limits").await?;
    Ok(rules
        .into_iter()
        .filter(|rule| on && rule.enabled && rule.cut_squad.is_some())
        .filter(|rule| subs.iter().any(|sub| rule.scope().matches(&sub.facts)))
        .map(|rule| QuotaShare {
            id: rule.id,
            title: rule.title,
            title_en: rule.title_en,
        })
        .collect())
}
