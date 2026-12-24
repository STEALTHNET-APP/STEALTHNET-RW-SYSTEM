use super::model::*;
use super::stealthnet::{currency_of, format_minor};
use super::table::{Dump, Row, minor_from_float};
use chrono::{DateTime, Utc};
use sn_domain::format;
use sn_domain::renewal::{MAX_PAUSE_DAYS, RenewalRules, RenewalTraffic, TrafficAfterEnd};
use sn_domain::settings::{TRIAL_NAME_MAX, TRIAL_VARIANTS_MAX};
use sn_domain::subscription::SubscriptionKind;
use sn_domain::tariff::device_discount;
use sn_domain::traffic::GIB;
use sn_modules::catalog::limits::HOLD_HOURS_MAX;
use sn_modules::catalog::promo::SALE_PERCENT_MAX;
use sn_store::BLOCK_REASON_MAX;
use std::collections::{HashMap, HashSet};

const TARIFF_NAME_MAX: usize = 64;
const LABEL_MAX: usize = 40;
const DISCOUNT_MAX: f64 = 90.0;
const USUAL_DAYS: u32 = 30;

struct VolumeOption {
    old_id: String,
    label: String,
    limit: Option<u64>,
    delta: i64,
    active: bool,
    sort: i64,
}

fn note(tariff: &mut LTariff, text: impl AsRef<str>) {
    match &mut tariff.note {
        Some(note) => {
            note.push_str("; ");
            note.push_str(text.as_ref());
        }
        None => tariff.note = Some(text.as_ref().to_string()),
    }
}

fn cut(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
}

fn limit_of(row: &Row<'_>) -> Option<u64> {
    row.i64("traffic_limit_bytes")
        .and_then(|v| u64::try_from(v).ok())
        .filter(|v| *v > 0)
}

fn volume(limit: Option<u64>) -> String {
    limit.map_or_else(|| "безлимит".into(), format::traffic)
}

fn volume_options(dump: &Dump) -> HashMap<String, Vec<VolumeOption>> {
    let mut out: HashMap<String, Vec<VolumeOption>> = HashMap::new();
    for row in dump.rows("tariff_traffic_options") {
        let (Some(old_id), Some(tariff)) = (row.string("id"), row.string("tariff_id")) else {
            continue;
        };
        let limit = limit_of(&row);
        let delta = ["price_delta", "extra_price"]
            .iter()
            .find_map(|column| row.f64(column))
            .and_then(minor_from_float)
            .unwrap_or(0);
        out.entry(tariff).or_default().push(VolumeOption {
            label: row
                .text("label")
                .or_else(|| row.text("name"))
                .map_or_else(|| volume(limit), |label| cut(label, LABEL_MAX)),
            limit,
            delta,
            active: row
                .bool("enabled")
                .or_else(|| row.bool("is_active"))
                .unwrap_or(true),
            sort: row.i64("sort_order").unwrap_or(0),
            old_id,
        });
    }
    for options in out.values_mut() {
        options.sort_by_key(|o| (o.sort, o.delta, o.limit.unwrap_or(u64::MAX)));
    }
    out
}

fn named(tariff: &str, label: &str) -> String {
    let tail = format!(" · {label}");
    let room = TARIFF_NAME_MAX.saturating_sub(tail.chars().count());
    format!("{}{tail}", cut(tariff, room).trim_end())
}

fn pause(row: &Row<'_>, tariff: &mut LTariff) -> Option<u32> {
    let days = row
        .i64("purchase_cooldown_days")
        .and_then(|d| u32::try_from(d).ok())
        .filter(|d| *d > 0)?;
    let shortest = tariff.periods.iter().map(|p| p.days).min();
    let rules = RenewalRules {
        min_days: Some(days),
        ..RenewalRules::default()
    };
    if rules.validate(shortest).is_ok() {
        return Some(days);
    }
    let why = if days > MAX_PAUSE_DAYS {
        format!("больше {MAX_PAUSE_DAYS} дней пауза не бывает")
    } else {
        "пауза должна быть короче самого короткого срока тарифа, иначе клиент не успеет продлить"
            .into()
    };
    note(
        tariff,
        format!(
            "пауза между покупками ({}) не перенесена: {why}. Решите, нужна ли она, и задайте в тарифе",
            format::days(days)
        ),
    );
    None
}

pub fn tariffs(dump: &Dump, legacy: &mut Legacy) {
    let rows: HashMap<String, Row<'_>> = dump
        .rows("tariffs")
        .filter_map(|row| Some((row.string("id")?, row)))
        .collect();
    let can_burn = dump
        .table("tariffs")
        .is_some_and(|table| table.has("carry_over_when_expired"));
    let mut options = volume_options(dump);
    let mut out = Vec::with_capacity(legacy.tariffs.len());
    for mut tariff in std::mem::take(&mut legacy.tariffs) {
        let Some(row) = rows.get(&tariff.old_id) else {
            out.push(tariff);
            continue;
        };
        let min_days = pause(row, &mut tariff);
        let carries = row
            .text("traffic_reset_mode")
            .is_some_and(|mode| mode.eq_ignore_ascii_case("carry_over"));
        let burns = can_burn && !row.flag("carry_over_when_expired");
        if row.text("menu_emoji").is_some() {
            note(
                &mut tariff,
                "значок тарифа для меню бота не перенесён: при желании добавьте его в название или в подпись кнопки",
            );
        }
        if row.text("lavatop_offer_id").is_some() {
            note(
                &mut tariff,
                "свой оффер Lava.top не перенесён: укажите его заново в настройках Lava.top",
            );
        }
        let rules = |limit: Option<u64>| {
            let carries = carries && limit.is_some();
            RenewalRules {
                traffic: if carries {
                    RenewalTraffic::Transfer
                } else {
                    RenewalTraffic::Grow
                },
                after_end: if carries && burns {
                    TrafficAfterEnd::Burn
                } else {
                    TrafficAfterEnd::Keep
                },
                min_days,
                from_other: carries,
                when_hidden: false,
            }
        };
        let locations = row.string("locations");
        let family = with_volumes(
            legacy,
            tariff,
            options.remove(row.text("id").unwrap_or_default()),
        );
        for tariff in &family {
            let rules = rules(tariff.traffic_limit_bytes);
            if !rules.is_default() {
                legacy.carried.renewal.insert(tariff.old_id.clone(), rules);
            }
            if let Some(locations) = &locations {
                legacy
                    .carried
                    .locations
                    .insert(tariff.old_id.clone(), locations.clone());
            }
        }
        out.extend(family);
    }
    legacy.tariffs = out;
}

fn with_volumes(
    legacy: &mut Legacy,
    mut base: LTariff,
    options: Option<Vec<VolumeOption>>,
) -> Vec<LTariff> {
    let options = options.unwrap_or_default();
    if options.is_empty() {
        return vec![base];
    }
    let name = base.name.clone();
    let mut choices = vec![LChoice {
        tariff_old_id: base.old_id.clone(),
        delta_minor: 0,
    }];
    let mut variants: Vec<LTariff> = Vec::new();
    let mut plain = None;
    for option in &options {
        if option.delta == 0 && option.limit == base.traffic_limit_bytes {
            plain.get_or_insert(option);
            legacy
                .carried
                .option_tariff
                .insert(option.old_id.clone(), base.old_id.clone());
            continue;
        }
        let mut variant = base.clone();
        variant.old_id = format!("{}:{}", base.old_id, option.old_id);
        variant.name = named(&name, &option.label);
        variant.note = None;
        variant.on_sale &= option.active;
        variant.traffic_limit_bytes = option.limit;
        for period in &mut variant.periods {
            period.old_id = period
                .old_id
                .as_ref()
                .map(|id| format!("{id}:{}", option.old_id));
            period.price_minor = period
                .price_minor
                .and_then(|price| price.checked_add(option.delta))
                .filter(|price| *price >= 0);
        }
        if let Some(ladder) = legacy.device_discounts.get(&base.old_id).cloned() {
            legacy
                .device_discounts
                .insert(variant.old_id.clone(), ladder);
        }
        legacy
            .carried
            .option_tariff
            .insert(option.old_id.clone(), variant.old_id.clone());
        choices.push(LChoice {
            tariff_old_id: variant.old_id.clone(),
            delta_minor: option.delta,
        });
        variants.push(variant);
    }
    let own_volume = volume(base.traffic_limit_bytes);
    match plain {
        Some(option) => {
            base.name = named(&name, &option.label);
            base.on_sale &= option.active;
        }
        None => note(
            &mut base,
            format!(
                "объём самого тарифа ({own_volume}) не входит в варианты старой панели: тариф перенесён вместе с ними, снимите его с продажи, если он не нужен"
            ),
        ),
    }
    if !variants.is_empty() {
        let names = variants
            .iter()
            .map(|v| format!("«{}»", v.name))
            .collect::<Vec<_>>()
            .join(", ");
        note(
            &mut base,
            format!("варианты объёма стали отдельными тарифами: {names}"),
        );
        legacy.carried.choices.insert(base.old_id.clone(), choices);
    }
    std::iter::once(base).chain(variants).collect()
}

struct Paid {
    id: String,
    tariff: String,
    client: String,
    subscription: Option<String>,
    option: Option<String>,
    period: Option<String>,
    amount: Option<i64>,
    at: Option<DateTime<Utc>>,
    paid: bool,
    auto: bool,
}

fn text_of(meta: &serde_json::Value, key: &str) -> Option<String> {
    meta.get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn paid_rows(dump: &Dump, legacy: &Legacy) -> Vec<Paid> {
    let choices = &legacy.carried.choices;
    let mut out: Vec<Paid> = dump
        .rows("payments")
        .filter_map(|row| {
            let tariff = row
                .string("tariff_id")
                .filter(|t| choices.contains_key(t))?;
            let meta = row.json("metadata").unwrap_or(serde_json::Value::Null);
            let full = ["originalAmount", "originalPrice"]
                .iter()
                .find_map(|key| meta.get(*key).and_then(serde_json::Value::as_f64))
                .or_else(|| row.f64("amount"));
            let same_currency = currency_of(row.text("currency")) == Some(legacy.currency);
            Some(Paid {
                id: row.string("id")?,
                client: row.string("client_id")?,
                subscription: row
                    .string("subscription_id")
                    .or_else(|| text_of(&meta, "extendsSecondarySubId"))
                    .or_else(|| text_of(&meta, "targetSubscriptionId")),
                option: row
                    .string("tariff_traffic_option_id")
                    .or_else(|| text_of(&meta, "tariffTrafficOptionId")),
                period: row.string("tariff_price_option_id"),
                amount: full.and_then(minor_from_float).filter(|_| same_currency),
                at: row.time("paid_at").or_else(|| row.time("created_at")),
                paid: row
                    .text("status")
                    .is_some_and(|s| s.eq_ignore_ascii_case("PAID")),
                auto: meta.get("autoRenew").and_then(serde_json::Value::as_bool) == Some(true),
                tariff,
            })
        })
        .collect();
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
    out
}

struct TopUp {
    client: String,
    subscription: Option<String>,
    at: Option<DateTime<Utc>>,
}

fn top_ups(dump: &Dump) -> Vec<TopUp> {
    dump.rows("payments")
        .filter(|row| {
            row.text("status")
                .is_some_and(|s| s.eq_ignore_ascii_case("PAID"))
        })
        .filter_map(|row| {
            let meta = row.json("metadata")?;
            meta.get("extraOption")?
                .get("trafficBytes")?
                .as_f64()
                .filter(|bytes| *bytes > 0.0)?;
            Some(TopUp {
                client: row.string("client_id")?,
                subscription: row
                    .string("subscription_id")
                    .or_else(|| text_of(&meta, "targetSubscriptionId")),
                at: row.time("paid_at").or_else(|| row.time("created_at")),
            })
        })
        .collect()
}

fn latest(dump: &Dump) -> Option<DateTime<Utc>> {
    let dates = ["created_at", "updated_at", "paid_at"];
    ["payments", "subscriptions", "clients"]
        .iter()
        .flat_map(|table| dump.rows(table))
        .flat_map(|row| dates.iter().filter_map(move |column| row.time(column)))
        .max()
}

fn resets(dump: &Dump) -> HashMap<String, OldReset> {
    dump.rows("tariffs")
        .filter_map(|row| {
            let mode = row
                .text("traffic_reset_mode")
                .unwrap_or("no_reset")
                .to_ascii_lowercase();
            let reset = match mode.as_str() {
                "on_purchase" | "monthly" => OldReset::Fresh,
                "carry_over" => OldReset::Carries,
                _ => OldReset::Adds,
            };
            Some((row.string("id")?, reset))
        })
        .collect()
}

fn volumes_paid(
    legacy: &Legacy,
    prices: &HashMap<&str, &LTariff>,
    paid: &Paid,
    devices_monthly: i64,
) -> LPaidVolume {
    if let Some(variant) = paid
        .option
        .as_ref()
        .and_then(|o| legacy.carried.option_tariff.get(o))
    {
        return LPaidVolume {
            by_id: true,
            linked: paid.subscription.is_some(),
            auto: paid.auto,
            fits: vec![variant.clone()],
        };
    }
    let mut fits: Vec<String> = Vec::new();
    let periods = prices
        .get(paid.tariff.as_str())
        .map_or(&[][..], |t| t.periods.as_slice());
    for period in periods {
        if paid.period.is_some() && period.old_id != paid.period {
            continue;
        }
        let (Some(price), Some(amount)) = (period.price_minor, paid.amount) else {
            continue;
        };
        let devices = devices_monthly.saturating_mul(i64::from(period.days)) / 30;
        for choice in legacy
            .carried
            .choices
            .get(&paid.tariff)
            .into_iter()
            .flatten()
        {
            let plain = price.saturating_add(choice.delta_minor);
            if (plain == amount || plain.saturating_add(devices) == amount)
                && !fits.contains(&choice.tariff_old_id)
            {
                fits.push(choice.tariff_old_id.clone());
            }
        }
    }
    LPaidVolume {
        by_id: false,
        linked: paid.subscription.is_some(),
        auto: paid.auto,
        fits,
    }
}

pub fn variant_period(base: &str, variant: &str, period: Option<String>) -> Option<String> {
    let period = period?;
    Some(match variant.strip_prefix(&format!("{base}:")) {
        Some(option) => format!("{period}:{option}"),
        None => period,
    })
}

pub fn only(paid: &LPaidVolume) -> Option<&String> {
    match paid.fits.as_slice() {
        [variant] => Some(variant),
        _ => None,
    }
}

pub fn variants(dump: &Dump, legacy: &mut Legacy) {
    if legacy.carried.choices.is_empty() {
        return;
    }
    let paid = paid_rows(dump, legacy);
    let tops = top_ups(dump);
    let prices: HashMap<&str, &LTariff> = legacy
        .tariffs
        .iter()
        .map(|t| (t.old_id.as_str(), t))
        .collect();
    let moving: HashMap<&str, &LSubscription> = legacy
        .subscriptions
        .iter()
        .map(|s| (s.old_id.as_str(), s))
        .collect();
    let mut held: Vec<(String, String, String)> = legacy
        .subscriptions
        .iter()
        .filter_map(|s| {
            Some((
                s.old_id.clone(),
                s.client_old_id.clone(),
                s.tariff_old_id.clone()?,
            ))
        })
        .collect();
    let mut devices: HashMap<String, i64> = HashMap::new();
    for row in dump.rows("subscriptions") {
        let (Some(id), Some(owner)) = (row.string("id"), row.string("owner_id")) else {
            continue;
        };
        if let Some(monthly) = row
            .f64("extra_devices_monthly_price")
            .and_then(minor_from_float)
        {
            devices.insert(id.clone(), monthly);
        }
        if let Some(tariff) = row.string("tariff_id")
            && !moving.contains_key(id.as_str())
        {
            held.push((id, owner, tariff));
        }
    }
    held.retain(|(_, _, tariff)| legacy.carried.choices.contains_key(tariff));
    let mut same: HashMap<(&str, &str), u32> = HashMap::new();
    for (_, client, tariff) in &held {
        *same.entry((client.as_str(), tariff.as_str())).or_default() += 1;
    }
    let mut of_sub: HashMap<&str, Vec<&Paid>> = HashMap::new();
    let mut of_client: HashMap<(&str, &str), Vec<&Paid>> = HashMap::new();
    let mut by_payment: HashMap<&str, LPaidVolume> = HashMap::new();
    for paid in &paid {
        let monthly = paid
            .subscription
            .as_deref()
            .and_then(|s| devices.get(s).copied())
            .unwrap_or(0);
        by_payment.insert(&paid.id, volumes_paid(legacy, &prices, paid, monthly));
        if !paid.paid {
            continue;
        }
        match &paid.subscription {
            Some(sub) => of_sub.entry(sub.as_str()).or_default().push(paid),
            None => of_client
                .entry((paid.client.as_str(), paid.tariff.as_str()))
                .or_default()
                .push(paid),
        }
    }
    let mut top_of_sub: HashMap<&str, Option<DateTime<Utc>>> = HashMap::new();
    let mut top_of_client: HashMap<&str, Option<DateTime<Utc>>> = HashMap::new();
    for top in &tops {
        let last = match &top.subscription {
            Some(sub) => top_of_sub.entry(sub).or_default(),
            None => top_of_client.entry(&top.client).or_default(),
        };
        *last = (*last).max(top.at);
    }
    let mut parked: HashMap<String, String> = HashMap::new();
    let mut volumes: HashMap<String, Vec<LPaidVolume>> = HashMap::new();
    for (id, client, tariff) in &held {
        let alone = same.get(&(client.as_str(), tariff.as_str())) == Some(&1);
        let mut history: Vec<&Paid> = of_sub
            .get(id.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(|p| p.tariff == *tariff)
            .collect();
        if alone {
            history.extend(
                of_client
                    .get(&(client.as_str(), tariff.as_str()))
                    .into_iter()
                    .flatten(),
            );
            history.sort_by_key(|p| std::cmp::Reverse(p.at));
        }
        let last = history.first().and_then(|p| p.at);
        let topped = [
            top_of_sub.get(id.as_str()),
            top_of_client.get(client.as_str()),
        ]
        .into_iter()
        .flatten()
        .any(|top| last.is_none() || *top > last);
        if topped {
            legacy.carried.topped.insert(id.clone());
        }
        let history: Vec<LPaidVolume> = history
            .iter()
            .filter_map(|p| by_payment.get(p.id.as_str()).cloned())
            .collect();
        match moving.get(id.as_str()) {
            Some(sub) if sub.kind == SubscriptionKind::Trial => {}
            Some(_) => {
                volumes.insert(id.clone(), history);
            }
            None => {
                if let Some(variant) = history.iter().find_map(only) {
                    parked.insert(id.clone(), variant.clone());
                }
            }
        }
    }
    let by_payment: HashMap<String, String> = by_payment
        .into_iter()
        .filter_map(|(id, paid)| Some((id.to_string(), only(&paid)?.clone())))
        .collect();
    for payment in &mut legacy.payments {
        if let Some(variant) = by_payment.get(payment.old_id.as_str()) {
            payment.tariff_old_id = Some(variant.clone());
        }
    }
    for invoice in &mut legacy.invoices {
        let InvoicePurpose::Tariff {
            tariff_old_id,
            period_old_id,
            subscription_old_id,
            ..
        } = &mut invoice.purpose
        else {
            continue;
        };
        if !legacy.carried.choices.contains_key(tariff_old_id.as_str()) {
            continue;
        }
        let payment = invoice
            .old_id
            .strip_prefix("contract:")
            .unwrap_or(&invoice.old_id);
        if let Some(variant) = by_payment.get(payment) {
            *period_old_id = variant_period(tariff_old_id, variant, period_old_id.take());
            *tariff_old_id = variant.clone();
        } else if subscription_old_id
            .as_ref()
            .is_some_and(|sub| volumes.contains_key(sub))
        {
            legacy
                .carried
                .volume_invoices
                .insert(invoice.old_id.clone());
        }
    }
    legacy.carried.sub_variant = parked;
    legacy.carried.volumes = volumes;
}

pub fn rule_offer(row: &Row<'_>, promos: &[LPromo]) -> (Option<LRuleOffer>, Vec<String>) {
    let mut notes = Vec::new();
    if let Some(id) = row.text("promo_code_id") {
        let Some(promo) = promos.iter().find(|p| p.old_id == id) else {
            return (None, notes);
        };
        if !promo.active {
            notes.push("Промокод этого правила выключен: включите его вместе с правилом.".into());
        }
        let percent = match promo.value {
            PromoValue::Percent(percent) => Some(percent),
            PromoValue::Fixed(_) | PromoValue::Days(_) => None,
        };
        let offer = LRuleOffer::Code {
            code: promo.code.clone(),
            percent,
        };
        return (Some(offer), notes);
    }
    let Some(percent) = row
        .f64("personal_discount_percent")
        .map(f64::round)
        .filter(|p| *p >= 1.0)
    else {
        return (None, notes);
    };
    let most = f64::from(SALE_PERCENT_MAX);
    if percent > most {
        notes.push(format!(
            "Личная скидка {percent} % уменьшена до {SALE_PERCENT_MAX} %: больше новая панель не даёт."
        ));
    }
    let offer = LRuleOffer::Personal {
        percent: percent.min(most) as u16,
        once: row.bool("personal_discount_is_one_time").unwrap_or(true),
    };
    (Some(offer), notes)
}

pub fn rule_schedule(row: &Row<'_>) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(most) = row.i64("max_recipients").filter(|n| *n > 0) {
        notes.push(format!(
            "В старой панели правило останавливалось на {most} получателях, здесь такого предела нет."
        ));
    }
    if row.text("cron_expression").is_some() {
        notes.push(
            "Своё расписание не перенесено: новая панель отправляет, как только наступает срок."
                .into(),
        );
    }
    if row.flag("event_driven") {
        notes.push(
            "В старой панели правило запускал бот по событию, здесь оно сработает по сроку.".into(),
        );
    }
    notes
}

pub fn rest(dump: &Dump, legacy: &mut Legacy) {
    legacy.carried.resets = resets(dump);
    legacy.carried.latest = latest(dump);
    legacy.carried.partial = dump.table("subscriptions").is_none();
    let who: HashMap<String, String> = legacy
        .clients
        .iter()
        .map(|c| (c.old_id.clone(), c.who()))
        .collect();
    terms(dump, legacy);
    people(dump, legacy, &who);
    trials(dump, legacy);
    subscriptions(dump, legacy, &who);
    limits(dump, legacy, &who);
    promos(dump, legacy);
    broadcasts(dump, legacy);
    leftovers(dump, legacy);
}

fn plain(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut tag = false;
    for c in raw.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => out.push(if c.is_control() { ' ' } else { c }),
            _ => {}
        }
    }
    cut(
        &out.split_whitespace().collect::<Vec<_>>().join(" "),
        BLOCK_REASON_MAX,
    )
}

fn people(dump: &Dump, legacy: &mut Legacy, who: &HashMap<String, String>) {
    legacy.carried.people = dump
        .table("clients")
        .is_some_and(|t| t.has("personal_discount_percent") || t.has("restricted_tariff_ids"));
    let names: HashMap<String, String> = legacy
        .tariffs
        .iter()
        .map(|t| (t.old_id.clone(), t.name.clone()))
        .collect();
    let common = legacy
        .settings
        .get("tariff_restriction_message")
        .map(|text| plain(text))
        .filter(|text| !text.is_empty());
    let cards: HashMap<String, String> = legacy
        .subscriptions
        .iter()
        .filter(|s| s.from_client_card())
        .filter_map(|s| Some((s.client_old_id.clone(), s.tariff_old_id.clone()?)))
        .collect();
    let primary: HashMap<String, String> = legacy
        .subscriptions
        .iter()
        .filter(|s| s.ordinal == 0 && !s.autorenew && !s.from_client_card())
        .filter_map(|s| {
            let user = s.remna_id.map(|id| id.to_string());
            Some((s.client_old_id.clone(), user.or(s.remna_uuid.clone())?))
        })
        .collect();
    let mut lowered = 0u64;
    let mut gone = 0u64;
    for row in dump.rows("clients") {
        let Some(id) = row.string("id").filter(|id| who.contains_key(id)) else {
            continue;
        };
        if let Some(percent) = row
            .f64("personal_discount_percent")
            .map(f64::round)
            .filter(|p| *p >= 1.0)
        {
            if percent > DISCOUNT_MAX {
                lowered += 1;
                legacy.problem(
                    "client_discount",
                    "client",
                    Some(id.clone()),
                    who.get(&id).cloned(),
                    format!(
                        "Личная скидка {percent} % перенесётся как {DISCOUNT_MAX} %: больше новая панель не даёт. Решите, что делать с этим клиентом"
                    ),
                );
            }
            legacy.carried.discounts.push(LDiscount {
                client_old_id: id.clone(),
                percent: percent.min(DISCOUNT_MAX) as u8,
                once: row.flag("personal_discount_is_one_time"),
            });
        }
        let reason = row
            .text("tariff_restriction_reason")
            .map(plain)
            .filter(|text| !text.is_empty())
            .or_else(|| common.clone());
        let mut seen = HashSet::new();
        for tariff in row.list("restricted_tariff_ids") {
            if !names.contains_key(&tariff) {
                gone += 1;
                legacy.problem(
                    "tariff_block",
                    "client",
                    Some(id.clone()),
                    who.get(&id).cloned(),
                    format!("Запрет не перенесётся: тарифа {tariff} в старой панели уже нет"),
                );
                continue;
            }
            for tariff in legacy.carried.family(&tariff) {
                if seen.insert(tariff.clone()) {
                    legacy.carried.blocks.push(LBlock {
                        client_old_id: id.clone(),
                        tariff_old_id: tariff,
                        reason: reason.clone(),
                    });
                }
            }
        }
        let tariff = cards.get(&id).map(String::as_str);
        if let Some(price) = own_price(legacy, &row, tariff, "custom_primary_price") {
            custom_price(legacy, "client", id.clone(), who.get(&id).cloned(), price);
        }
        if row.flag("auto_renew_enabled") && row.text("auto_renew_promo_code").is_some() {
            autorenew_promo(legacy, "client", id.clone(), who.get(&id).cloned());
        }
        if row
            .text("auto_renew_tariff_id")
            .is_some_and(|tariff| names.contains_key(tariff))
            && row.flag("auto_renew_enabled")
            && !row.flag("is_blocked")
            && let Some(user) = row.text("remnawave_uuid")
            && primary.get(&id).is_some_and(|own| own == user)
        {
            legacy.carried.client_renewals.insert(id.clone());
        }
    }
    legacy.skip(
        "client_discount",
        lowered,
        [
            "личная скидка больше 90 %",
            "личные скидки больше 90 %",
            "личных скидок больше 90 %",
        ],
        ": в новой панели будет 90 %, список в отчёте.",
    );
    legacy.skip(
        "tariff_block",
        gone,
        [
            "запрет на тарифы",
            "запрета на тарифы",
            "запретов на тарифы",
        ],
        ", которых в старой панели уже нет.",
    );
    if !legacy.carried.discounts.is_empty() {
        legacy.problem(
            "client_discount_rule",
            "client",
            None,
            None,
            "Личные скидки: в старой панели личная скидка складывалась с промокодом, в новой действует одна, большая из двух",
        );
    }
}

fn own_price(legacy: &Legacy, row: &Row<'_>, tariff: Option<&str>, column: &str) -> Option<i64> {
    let price = row
        .f64(column)
        .and_then(minor_from_float)
        .filter(|p| *p > 0)?;
    let tariff = tariff?;
    let devices = row
        .f64("extra_devices_monthly_price")
        .is_some_and(|monthly| monthly > 0.0);
    let terms = legacy.carried.terms.get(tariff)?;
    let usual = legacy
        .tariffs
        .iter()
        .find(|t| t.old_id == tariff)?
        .periods
        .iter()
        .any(|p| p.price_minor == Some(price));
    (terms.options.is_empty() && !devices && !usual).then_some(price)
}

fn custom_price(
    legacy: &mut Legacy,
    entity: &'static str,
    old_id: String,
    who: Option<String>,
    price: i64,
) {
    legacy.problem(
        "custom_price",
        entity,
        Some(old_id),
        who,
        format!(
            "Своя цена подписки {} не перенесётся: новая панель продлевает по цене тарифа. Если цену нужно сохранить, дайте клиенту личную скидку",
            format_minor(price)
        ),
    );
    legacy.skip(
        "custom_price",
        1,
        [
            "подписка со своей ценой",
            "подписки со своей ценой",
            "подписок со своей ценой",
        ],
        ": новая панель продлевает по цене тарифа. Список в отчёте.",
    );
}

fn autorenew_promo(legacy: &mut Legacy, entity: &'static str, old_id: String, who: Option<String>) {
    legacy.problem(
        "autorenew_promo",
        entity,
        Some(old_id),
        who,
        "Промокод, привязанный к автопродлению, не перенесётся: автопродление спишет полную цену. Если скидку нужно сохранить, дайте клиенту личную скидку",
    );
    legacy.skip(
        "autorenew_promo",
        1,
        [
            "промокод, привязанный",
            "промокода, привязанных",
            "промокодов, привязанных",
        ],
        " к автопродлению: оно спишет полную цену. Список в отчёте.",
    );
}

fn trials(dump: &Dump, legacy: &mut Legacy) {
    struct Found {
        trial: LTrial,
        sort: i64,
    }
    let tariffs: HashMap<String, LTariff> = legacy
        .tariffs
        .iter()
        .map(|t| (t.old_id.clone(), t.clone()))
        .collect();
    let mut found: Vec<Found> = Vec::new();
    for row in dump.rows("trials") {
        let (Some(old_id), Some(name)) = (row.string("id"), row.string("name")) else {
            continue;
        };
        let Some(tariff) = row.text("tariff_id").and_then(|t| tariffs.get(t)) else {
            legacy.problem(
                "trial_skipped",
                "trial",
                Some(old_id),
                Some(name),
                "Вариант пробного не перенесётся: его тарифа нет в копии",
            );
            continue;
        };
        let days = row
            .i64("duration_days")
            .and_then(|d| u32::try_from(d).ok())
            .unwrap_or(0);
        let mut enabled = row.bool("enabled").unwrap_or(true);
        let mut notes = Vec::new();
        if !(1..=90).contains(&days) {
            notes.push(format!(
                "срок {} изменён: пробный бывает от 1 до 90 дней",
                format::days(days)
            ));
        }
        if tariff.squads.is_empty() && enabled {
            enabled = false;
            notes.push(
                "перенесётся выключенным: у его тарифа нет сквадов, выберите их и включите".into(),
            );
        }
        if row.text("description").is_some() {
            notes.push("описание не перенесётся: у вариантов пробного его нет".into());
        }
        if !notes.is_empty() {
            legacy.problem(
                "trial_note",
                "trial",
                Some(old_id.clone()),
                Some(name.clone()),
                format!("Пробный «{name}»: {}", notes.join("; ")),
            );
        }
        found.push(Found {
            sort: row.i64("sort_order").unwrap_or(0),
            trial: LTrial {
                name: cut(&name, TRIAL_NAME_MAX),
                enabled,
                days: days.clamp(1, 90),
                limit_bytes: match row.i64("traffic_limit_bytes") {
                    Some(limit) => u64::try_from(limit).ok().filter(|v| *v > 0),
                    None => tariff.traffic_limit_bytes,
                },
                reset: tariff.traffic_reset,
                squads: tariff.squads.clone(),
                devices: tariff.devices_included.clamp(1, 100),
                old_id,
            },
        });
    }
    if !found.iter().any(|f| f.trial.enabled) {
        legacy.skip(
            "trials_off",
            found.len() as u64,
            [
                "вариант пробного выключен",
                "варианта пробного выключены",
                "вариантов пробного выключены",
            ],
            " в старой панели: не переносим, пробный останется как в её общих настройках.",
        );
        found.clear();
    }
    found.sort_by_key(|f| (!f.trial.enabled, f.sort));
    for extra in found.iter().skip(TRIAL_VARIANTS_MAX) {
        let details = format!(
            "Пробный «{}» не перенесётся: вариантов может быть не больше {TRIAL_VARIANTS_MAX}",
            extra.trial.name
        );
        legacy.problems.push(Problem {
            code: "trial_skipped",
            entity: "trial",
            old_id: Some(extra.trial.old_id.clone()),
            who: Some(extra.trial.name.clone()),
            details,
        });
    }
    found.truncate(TRIAL_VARIANTS_MAX);
    found.sort_by_key(|f| f.sort);
    let mut names = HashSet::new();
    for Found { mut trial, .. } in found {
        let mut name = trial.name.clone();
        let mut number = 2;
        while !names.insert(name.to_lowercase()) {
            let tail = format!(" {number}");
            name = format!(
                "{}{tail}",
                cut(&trial.name, TRIAL_NAME_MAX - tail.chars().count())
            );
            number += 1;
        }
        trial.name = name;
        legacy.carried.trials.push(trial);
    }
    let every: HashSet<String> = dump
        .rows("trials")
        .filter_map(|row| row.string("id"))
        .collect();
    let mut seen = HashSet::new();
    let uses = dump
        .rows("client_trial_usages")
        .filter_map(|r| {
            Some((
                r.string("client_id")?,
                r.string("trial_id"),
                r.time("activated_at"),
            ))
        })
        .chain(dump.rows("subscriptions").filter_map(|r| {
            Some((
                r.string("owner_id")?,
                Some(r.string("trial_id")?),
                r.time("created_at"),
            ))
        }));
    for (client_old_id, trial, used_at) in uses {
        let Some(trial_old_id) = trial else {
            legacy.carried.trial_unknown.insert(client_old_id);
            continue;
        };
        if seen.insert((client_old_id.clone(), trial_old_id.clone())) {
            legacy.carried.trial_uses.push(LTrialUse {
                client_old_id,
                listed: every.contains(&trial_old_id),
                trial_old_id,
                used_at,
            });
        }
    }
    let named: HashSet<&str> = legacy
        .carried
        .trial_uses
        .iter()
        .map(|u| u.client_old_id.as_str())
        .collect();
    let unknown: Vec<String> = legacy
        .clients
        .iter()
        .filter(|c| c.trial_used)
        .map(|c| c.old_id.as_str())
        .chain(
            legacy
                .subscriptions
                .iter()
                .filter(|s| s.kind == SubscriptionKind::Trial)
                .map(|s| s.client_old_id.as_str()),
        )
        .filter(|client| !named.contains(client))
        .map(str::to_string)
        .collect();
    legacy.carried.trial_unknown.extend(unknown);
}

fn terms(dump: &Dump, legacy: &mut Legacy) {
    for row in dump.rows("tariffs") {
        let Some(id) = row.string("id") else { continue };
        let days = row
            .i64("duration_days")
            .and_then(|d| u32::try_from(d).ok())
            .filter(|d| *d > 0)
            .unwrap_or(USUAL_DAYS);
        legacy.carried.terms.insert(
            id,
            LTerms {
                days,
                price_minor: row.f64("price").and_then(minor_from_float),
                options: Vec::new(),
            },
        );
    }
    let mut rows: Vec<(i64, String, LPriceOption)> = dump
        .rows("tariff_price_options")
        .filter_map(|row| {
            Some((
                row.i64("sort_order").unwrap_or(0),
                row.string("tariff_id")?,
                LPriceOption {
                    old_id: row.string("id")?,
                    days: row
                        .i64("duration_days")
                        .and_then(|d| u32::try_from(d).ok())
                        .filter(|d| *d > 0)?,
                    price_minor: row.f64("price").and_then(minor_from_float),
                },
            ))
        })
        .collect();
    rows.sort_by_key(|(sort, _, option)| (*sort, option.days));
    for (_, tariff, option) in rows {
        if let Some(terms) = legacy.carried.terms.get_mut(&tariff) {
            terms.options.push(option);
        }
    }
}

fn subscriptions(dump: &Dump, legacy: &mut Legacy, who: &HashMap<String, String>) {
    let now = legacy.dumped_at.unwrap_or_else(Utc::now);
    let at: HashMap<String, usize> = legacy
        .subscriptions
        .iter()
        .enumerate()
        .map(|(i, s)| (s.old_id.clone(), i))
        .collect();
    let tariffs: HashMap<String, LTariff> = legacy
        .tariffs
        .iter()
        .map(|t| (t.old_id.clone(), t.clone()))
        .collect();
    let priced = dump
        .table("subscriptions")
        .is_some_and(|t| t.has("extra_devices_monthly_price"));
    let mut discounts: HashMap<String, f64> = HashMap::new();
    for row in dump.rows("clients") {
        let Some(id) = row.string("id") else { continue };
        let card = format!("client:{id}");
        let discount = row.f64("personal_discount_percent").unwrap_or(0.0);
        if discount > 0.0 {
            discounts.insert(id, discount);
        }
        if at.contains_key(&card) && row.flag("auto_renew_enabled") {
            legacy.carried.renewals.insert(
                card,
                LRenewWish {
                    option: row.string("auto_renew_price_option_id"),
                    custom_minor: None,
                    cheapest: true,
                    devices_minor: 0,
                    discount,
                },
            );
        }
    }
    for row in dump.rows("subscriptions") {
        let Some(id) = row.string("id") else { continue };
        let Some(index) = at.get(&id).copied() else {
            continue;
        };
        let sub = legacy.subscriptions[index].clone();
        let who = who.get(&sub.client_old_id).cloned();
        let tariff = sub.tariff_old_id.as_ref().and_then(|t| tariffs.get(t));
        if priced
            && sub.kind != SubscriptionKind::Trial
            && let Some(tariff) = tariff
        {
            device_price(legacy, &row, &sub, tariff, who.clone());
        }
        if sub.kind != SubscriptionKind::Trial
            && let Some(price) =
                own_price(legacy, &row, sub.tariff_old_id.as_deref(), "custom_price")
        {
            custom_price(legacy, "subscription", id.clone(), who.clone(), price);
        }
        if sub.autorenew {
            if row.text("auto_renew_promo_code").is_some() {
                autorenew_promo(legacy, "subscription", id.clone(), who.clone());
            }
            legacy.carried.renewals.insert(
                id.clone(),
                LRenewWish {
                    option: row.string("auto_renew_price_option_id"),
                    custom_minor: row
                        .f64("custom_price")
                        .and_then(minor_from_float)
                        .filter(|p| *p > 0),
                    cheapest: false,
                    devices_minor: row
                        .f64("extra_devices_monthly_price")
                        .and_then(minor_from_float)
                        .unwrap_or(0),
                    discount: discounts.get(&sub.client_old_id).copied().unwrap_or(0.0),
                },
            );
        }
        if let Some(until) = row.time("banned_until").filter(|until| *until > now) {
            legacy.problem(
                "abuse_ban",
                "subscription",
                Some(id),
                who,
                format!(
                    "Подписка отключена правилом лимита трафика до {}. Блокировка не перенесётся, сама подписка не включится: включите её в карточке клиента, когда решите",
                    until.format("%d.%m.%Y %H:%M UTC")
                ),
            );
            legacy.skip(
                "abuse_ban",
                1,
                ["блокировка за трафик ещё действует", "блокировки за трафик ещё действуют", "блокировок за трафик ещё действуют"],
". Срок не переносим: подписки останутся отключёнными, пока вы их не включите. Список в отчёте.",
            );
        }
    }
}

fn device_price(
    legacy: &mut Legacy,
    row: &Row<'_>,
    sub: &LSubscription,
    tariff: &LTariff,
    who: Option<String>,
) {
    let count = i64::from(sub.extra_devices);
    let Some(total) = row
        .f64("extra_devices_monthly_price")
        .and_then(minor_from_float)
        .filter(|total| count > 0 && *total >= 0)
    else {
        return;
    };
    let ladder = legacy
        .device_discounts
        .get(&tariff.old_id)
        .map_or(&[][..], Vec::as_slice);
    let left = 100 - device_discount(ladder, sub.extra_devices).map_or(0, |d| i64::from(d.percent));
    let usual = tariff
        .extra_device_monthly_minor
        .unwrap_or(0)
        .saturating_mul(count)
        .saturating_mul(left)
        / 100;
    if (usual - total).abs() <= 1 {
        return;
    }
    if total == 0 {
        legacy.carried.device_limits.insert(
            sub.old_id.clone(),
            (
                tariff.devices_included.saturating_add(sub.extra_devices),
                sub.extra_devices,
            ),
        );
        return;
    }
    let shares = count * left;
    let scaled = total.saturating_mul(100);
    let each = scaled / shares;
    let exact = scaled % shares == 0 && each % legacy.currency.rounding_step() == 0;
    if exact && tariff.currency == legacy.currency {
        legacy
            .carried
            .device_prices
            .insert(sub.old_id.clone(), each);
        return;
    }
    legacy.problem(
        "device_price",
        "subscription",
        Some(sub.old_id.clone()),
        who,
        format!(
            "Своя цена доп. устройств не перенесётся: {} в месяц за {count} шт. не делится на целую цену одного устройства. Пока действует цена тарифа, {} в месяц. Задайте цену в карточке клиента: «Изменить лимиты»",
            format_minor(total),
            format_minor(usual)
        ),
    );
    legacy.skip(
        "device_price",
        1,
        [
            "подписка, у которой",
            "подписки, у которых",
            "подписок, у которых",
        ],
        " своя цена доп. устройств не делится ровно: действует цена тарифа. Список в отчёте.",
    );
}

fn ids(row: &Row<'_>, column: &str) -> Vec<String> {
    row.list(column)
}

fn limit_text(raw: &str, block: bool) -> Option<String> {
    let text = raw
        .replace("{period}", "{per}")
        .replace("\r\n", "\n")
        .trim()
        .to_string();
    let allowed: &[&str] = if block {
        &[
            "when",
            "used",
            "limit",
            "per",
            "until",
            "tariff",
            "sub_index",
        ]
    } else {
        &["when", "used", "limit", "per", "tariff", "sub_index"]
    };
    let key = if block {
        "notify.traffic_restricted"
    } else {
        "notify.traffic_warning"
    };
    let mut rest = text.as_str();
    while let Some(at) = rest.find('{') {
        rest = &rest[at + 1..];
        let end = rest.find('}')?;
        if !allowed.contains(&&rest[..end]) {
            return None;
        }
        rest = &rest[end + 1..];
    }
    sn_domain::bot_content::clean_own(key, &text, sn_modules::catalog::limits::MESSAGE_MAX)
        .ok()
        .flatten()
}

fn limits(dump: &Dump, legacy: &mut Legacy, who: &HashMap<String, String>) {
    let owners: HashMap<&str, &str> = dump
        .table("subscriptions")
        .into_iter()
        .flat_map(super::table::Table::rows)
        .filter_map(|r| Some((r.text("id")?, r.text("owner_id")?)))
        .collect();
    let mut left = 0u64;
    let mut skip: Vec<String> = Vec::new();
    for row in dump.rows("traffic_abuse_rules") {
        let Some(old_id) = row.string("id") else {
            continue;
        };
        let name = row.string("name").unwrap_or_else(|| "без названия".into());
        let mut notes: Vec<String> = Vec::new();
        for sub in ids(&row, "exclude_subscription_ids") {
            match owners.get(sub.as_str()).filter(|o| who.contains_key(**o)) {
                Some(owner) if !skip.iter().any(|s| s == owner) => skip.push(owner.to_string()),
                Some(_) => {}
                None => notes.push(format!("исключение {sub} потеряно: такой подписки нет")),
            }
        }
        match limit_rule(&row, legacy, &old_id, &name, &mut notes) {
            Ok(rule) => {
                legacy.carried.limit_rules.push(rule);
                let tail = if notes.is_empty() {
                    String::new()
                } else {
                    format!(": {}", notes.join("; "))
                };
                legacy.problem(
                    "limit_rule",
                    "limit_rule",
                    Some(old_id),
                    Some(name.clone()),
                    format!(
                        "Правило «{name}» перенесётся выключенным{tail}. Проверьте его и включите в «Лимитах трафика»"
                    ),
                );
            }
            Err(why) => {
                left += 1;
                legacy.problem(
                    "limit_rule_skipped",
                    "limit_rule",
                    Some(old_id),
                    Some(name.clone()),
                    format!("Правило «{name}» не перенесётся: {why}"),
                );
            }
        }
    }
    if !skip.is_empty() {
        let names = skip
            .iter()
            .filter_map(|id| who.get(id).cloned())
            .collect::<Vec<_>>()
            .join(", ");
        legacy.problem(
            "limit_skip",
            "limit_rule",
            None,
            None,
            format!(
                "Исключения из правил лимитов перенесутся в общий список «Не трогать». В старой панели исключалась подписка в одном правиле, здесь — клиент целиком во всех правилах: {names}"
            ),
        );
    }
    legacy.carried.limit_skip = skip;
    legacy.skip(
        "limit_rules",
        left,
        ["правило лимита", "правила лимита", "правил лимита"],
        " трафика новая панель не умеет: список с причинами в отчёте.",
    );
}

fn limit_rule(
    row: &Row<'_>,
    legacy: &Legacy,
    old_id: &str,
    name: &str,
    notes: &mut Vec<String>,
) -> Result<LLimitRule, String> {
    let kind = row
        .text("window_kind")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let hours = row.i64("window_value_hours");
    let weekly = match (kind.as_str(), hours) {
        ("day", _) | ("custom", Some(24)) => false,
        ("week", _) | ("custom", Some(168)) => true,
        ("hour", _) => {
            return Err("трафик за час здесь не считается, только за день или неделю".into());
        }
        (_, hours) => {
            return Err(format!(
                "трафик за {} ч. здесь не считается, только за день или неделю",
                hours.unwrap_or(0)
            ));
        }
    };
    if kind == "custom" {
        notes.push(format!(
            "период считается {}, а не последние {} ч.",
            if weekly {
                "с понедельника"
            } else {
                "с полуночи"
            },
            hours.unwrap_or(0)
        ));
    }
    let limit = row
        .i64("limit_bytes")
        .filter(|l| *l > 0)
        .ok_or_else(|| "у него нет порога трафика".to_string())?;
    let tariffs = match row
        .text("scope_kind")
        .unwrap_or("all")
        .to_ascii_lowercase()
        .as_str()
    {
        "tariff" => {
            let mut out = Vec::new();
            for tariff in ids(row, "scope_values") {
                if !legacy.tariffs.iter().any(|t| t.old_id == tariff) {
                    notes.push(format!("тарифа {tariff} в старой панели уже нет"));
                    continue;
                }
                for tariff in legacy.carried.family(&tariff) {
                    if !out.contains(&tariff) {
                        out.push(tariff);
                    }
                }
            }
            if out.is_empty() {
                return Err("тарифов, для которых оно работало, больше нет".into());
            }
            out
        }
        "squad" => {
            let wanted = super::stealthnet::uuids(ids(row, "scope_values"));
            let out: Vec<String> = legacy
                .tariffs
                .iter()
                .filter(|t| t.squads.iter().any(|s| wanted.contains(s)))
                .map(|t| t.old_id.clone())
                .collect();
            if out.is_empty() {
                return Err(
                    "оно работало для сквада, а тарифов с этим сквадом нет. Здесь правила ставятся на тарифы"
                        .into(),
                );
            }
            notes.push("вместо сквада выбраны тарифы с этим сквадом".into());
            out
        }
        _ => Vec::new(),
    };
    let block = row
        .text("action")
        .is_some_and(|a| a.eq_ignore_ascii_case("BAN"));
    let hold_hours = if block
        && row
            .text("ban_duration_kind")
            .is_some_and(|k| k.eq_ignore_ascii_case("fixed"))
    {
        let hours = row
            .i64("ban_duration_hours")
            .and_then(|h| u32::try_from(h).ok())
            .filter(|h| *h > 0);
        if hours.is_some_and(|h| h > HOLD_HOURS_MAX) {
            notes.push(format!(
                "срок блокировки уменьшен до {HOLD_HOURS_MAX} часов, дольше не бывает"
            ));
        }
        hours.map(|h| h.min(HOLD_HOURS_MAX))
    } else {
        None
    };
    let message = row.text("message_text").and_then(|raw| {
        let text = limit_text(raw, block);
        match &text {
            None => notes.push(
                "свой текст не подошёл (в нём подстановки, которых здесь нет, или ошибка в разметке), клиенту уйдёт общий текст"
                    .into(),
            ),
            Some(_) if raw.contains("{period}") => {
                notes.push("в тексте заменена подстановка периода, прочитайте его".into());
            }
            Some(_) => {}
        }
        text
    });
    if row.i64("resend_after_hours").is_some_and(|h| h > 0) {
        notes.push("повторных напоминаний нет: одно сообщение за день или неделю".into());
    }
    if !row.bool("enabled").unwrap_or(true) {
        notes.push("в старой панели было выключено".into());
    }
    let per_device = row.flag("scale_with_devices");
    if per_device {
        notes.push("порог умножается на число устройств, сверьте его".into());
    }
    Ok(LLimitRule {
        per_device,
        old_id: old_id.to_string(),
        name: cut(name, 120),
        tariffs,
        weekly,
        limit_gb: limit as f64 / GIB as f64,
        block,
        hold_hours,
        message,
    })
}

fn promos(dump: &Dump, legacy: &mut Legacy) {
    for row in dump.rows("promo_codes") {
        let own = row.text("squad_uuid").is_some()
            || row.i64("traffic_limit_bytes").is_some_and(|v| v > 0)
            || row.i64("device_limit").is_some_and(|v| v > 0);
        if !own
            || !row
                .text("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("FREE_DAYS"))
        {
            continue;
        }
        let code = row.string("code");
        legacy.problem(
            "promo_days",
            "promo",
            row.string("id"),
            code.clone(),
            format!(
                "Промокод «{}» в старой панели выдавал дни со своим сквадом, трафиком или числом устройств. Здесь он добавит только дни",
                code.unwrap_or_default()
            ),
        );
    }
    for row in dump.rows("promo_groups") {
        let name = row
            .string("name")
            .or_else(|| row.string("code"))
            .unwrap_or_default();
        legacy.problem(
            "promo_link",
            "promo",
            row.string("id"),
            Some(name.clone()),
            format!(
                "Промо-ссылка «{name}» ({}{}) не перенесётся: заведите вместо неё промокод на дни или промо-ссылку новой панели",
                row.i64("duration_days")
                    .and_then(|d| u32::try_from(d).ok())
                    .map_or_else(|| "срок не указан".into(), format::days),
                if row.bool("is_active").unwrap_or(true) {
                    ""
                } else {
                    ", выключена"
                }
            ),
        );
    }
}

fn broadcasts(dump: &Dump, legacy: &mut Legacy) {
    let mut stopped = 0u64;
    for row in dump.rows("broadcast_history") {
        let count = |column: &str| row.i64(column).unwrap_or(0).max(0);
        let total = count("total_telegram") + count("total_email");
        let sent = count("sent_telegram") + count("sent_email");
        let failed = count("failed_telegram") + count("failed_email");
        let status = row.text("status").unwrap_or_default().to_ascii_lowercase();
        let open = matches!(status.as_str(), "pending" | "running");
        let cancelled = status.starts_with("cancel") || row.flag("cancel_requested");
        let unfinished = cancelled && sent + failed < total;
        if !(open || unfinished) {
            continue;
        }
        stopped += 1;
        let text = plain(row.text("message").unwrap_or_default());
        let mut start = cut(&text, 50);
        if text.chars().count() > 50 {
            start.push('…');
        }
        legacy.problem(
            "broadcast_stopped",
            "broadcast",
            row.string("id"),
            Some(start.clone()),
            format!(
                "Рассылка «{start}»{} не дошла до конца: отправлено {sent} из {total}. Кому она не ушла, старая панель не записывает, поэтому остаток не переносится. Если сообщение ещё нужно, создайте новую рассылку",
                row.time("started_at")
                    .map(|at| format!(" от {}", at.format("%d.%m.%Y")))
                    .unwrap_or_default()
            ),
        );
    }
    legacy.skip(
        "broadcast_stopped",
        stopped,
        [
            "рассылка остановлена или ещё идёт",
            "рассылки остановлены или ещё идут",
            "рассылок остановлены или ещё идут",
        ],
        ". Остаток получателей не переносим: список в отчёте.",
    );
}

fn leftovers(dump: &Dump, legacy: &mut Legacy) {
    legacy.skip(
        "autorenew_texts",
        dump.count("auto_renew_notifications") as u64,
        ["текст об", "текста об", "текстов об"],
" автопродлении. У новой панели свои тексты: поправьте их в «Настройки → Бот», вкладка «Тексты и кнопки».",
    );
    let admins = legacy
        .settings
        .get("bot_admin_telegram_ids")
        .map_or(0, |raw| {
            raw.split(|c: char| !c.is_ascii_digit())
                .filter(|part| !part.is_empty())
                .count()
        });
    legacy.skip(
        "bot_admins",
        admins as u64,
        ["администратор бота", "администратора бота", "администраторов бота"],
". Доступ к админке в боте не переносится: каждый администратор привязывает Telegram сам в «Безопасности».",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn название_варианта_помещается_и_не_теряет_объём() {
        assert_eq!(named("Стандарт", "300 ГБ"), "Стандарт · 300 ГБ");
        let long = named(&"я".repeat(80), "300 ГБ");
        assert_eq!(long.chars().count(), 64);
        assert!(long.ends_with(" · 300 ГБ"));
    }

    #[test]
    fn причина_запрета_становится_простым_текстом() {
        assert_eq!(plain("<b>Тариф</b>\nзакрыт  > всё"), "Тариф закрыт всё");
        assert_eq!(plain(&"я".repeat(400)).chars().count(), BLOCK_REASON_MAX);
    }

    #[test]
    fn текст_лимита_переносится_только_с_известными_подстановками() {
        assert_eq!(
            limit_text("Прошло {used} из {limit} {period}", false).as_deref(),
            Some("Прошло {used} из {limit} {per}")
        );
        for block in [false, true] {
            assert_eq!(
                limit_text(
                    "<b>{tariff}</b>, подписка №{sub_index}: {used} {period}",
                    block
                )
                .as_deref(),
                Some("<b>{tariff}</b>, подписка №{sub_index}: {used} {per}")
            );
            assert_eq!(limit_text("{tariff} {sub_index}: {balance}", block), None);
        }
        assert_eq!(limit_text("Пауза до {until}", false), None);
        assert!(limit_text("Пауза до {until}", true).is_some());
        assert_eq!(limit_text("<b>без конца", false), None);
    }
}
