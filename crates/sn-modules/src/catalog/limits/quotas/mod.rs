pub mod offer;
pub mod routes;
pub mod squads;
pub mod store;
#[cfg(test)]
mod tests;

use super::{
    Audience, Period, Restriction, Rule, RuleInput, SubFacts, TrafficScope, invalid, offset_of,
    until_text, window,
};
use crate::context::{ModuleContext, NodeDay, Notification, SquadBack, SquadCut};
use crate::error::ModuleError;
use chrono::{DateTime, Datelike, Duration, FixedOffset, Months, NaiveDate, NaiveTime, Utc};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use sn_domain::bot_content::clean_own;
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId, RemnaUserId, SubscriptionId, TariffId};
use sn_domain::module::ModuleId;
use sn_domain::traffic::{DayMeter, unused_extra};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use store::{Counter, Event, NewEvent, Sub};
use uuid::Uuid;

pub const TEMPLATE_WARNING: &str = "node_quota_warning";
pub const TEMPLATE_CUT: &str = "node_quota_cut";
pub const TEMPLATE_EARLY: &str = "node_quota_early";
pub const TEMPLATE_BACK: &str = "node_quota_back";
pub const KEY_WARNING: &str = "notify.node_quota_warning";
pub const KEY_CUT: &str = "notify.node_quota_cut";
pub const KEY_EARLY: &str = "notify.node_quota_early";
pub const CUT_TRIES: i32 = 5;
pub const MAX_NODES: usize = 200;
pub const REFUSED: &str = "Remnawave отказала снять сквад";
const PARALLEL_MAX: u32 = 4;
const CONNECTIONS_PER_CHANGE: u32 = 4;
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(60);
const TITLE_MAX: usize = 60;
const DROP_RETRY_HOURS: i64 = 1;
pub const USUAL_MINUTES: u32 = 10;
const EARLY_SECONDS: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaPeriod {
    Day,
    Week,
    Month,
    Billing,
}

impl QuotaPeriod {
    pub const fn as_str(self) -> &'static str {
        match self {
            QuotaPeriod::Day => "day",
            QuotaPeriod::Week => "week",
            QuotaPeriod::Month => "month",
            QuotaPeriod::Billing => "billing",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "day" => Some(QuotaPeriod::Day),
            "week" => Some(QuotaPeriod::Week),
            "month" => Some(QuotaPeriod::Month),
            "billing" => Some(QuotaPeriod::Billing),
            _ => None,
        }
    }

    pub const fn per_ru(self) -> &'static str {
        match self {
            QuotaPeriod::Day => "в сутки",
            QuotaPeriod::Week => "в неделю",
            QuotaPeriod::Month | QuotaPeriod::Billing => "в месяц",
        }
    }

    pub const fn rule_ru(self) -> &'static str {
        match self {
            QuotaPeriod::Day => "в сутки",
            QuotaPeriod::Week => "в неделю",
            QuotaPeriod::Month => "в месяц",
            QuotaPeriod::Billing => "в месяц со дня оплаты",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaWindow {
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
}

fn past(anchor: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    (0..)
        .map_while(|n| anchor.checked_sub_months(Months::new(n)))
        .find(|at| *at <= now)
        .unwrap_or(now)
}

fn billing_window(anchor: DateTime<Utc>, now: DateTime<Utc>) -> QuotaWindow {
    let step = |n: u32| anchor.checked_add_months(Months::new(n));
    let guess = (now.year() - anchor.year()) * 12 + now.month() as i32 - anchor.month() as i32;
    let mut n = u32::try_from(guess).unwrap_or(0);
    while n > 0 && step(n).is_none_or(|at| at > now) {
        n -= 1;
    }
    let starts_at = step(n).unwrap_or(anchor);
    QuotaWindow {
        starts_at,
        ends_at: step(n + 1).unwrap_or(starts_at + Duration::days(30)),
    }
}

pub fn quota_window(
    period: QuotaPeriod,
    anchor: DateTime<Utc>,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> QuotaWindow {
    let calendar = |period| {
        let found = window(period, now, offset);
        QuotaWindow {
            starts_at: found.starts_at,
            ends_at: found.ends_at,
        }
    };
    match period {
        QuotaPeriod::Day => calendar(Period::Day),
        QuotaPeriod::Week => calendar(Period::Week),
        QuotaPeriod::Month => {
            let today = now.with_timezone(&offset).date_naive();
            let first = today.with_day(1).unwrap_or(today);
            let next = first
                .checked_add_months(Months::new(1))
                .unwrap_or(first + Duration::days(31));
            QuotaWindow {
                starts_at: super::local_midnight(offset, first),
                ends_at: super::local_midnight(offset, next),
            }
        }
        QuotaPeriod::Billing => billing_window(past(anchor, now), now),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuotaRule {
    pub id: i64,
    pub enabled: bool,
    pub title: String,
    pub title_en: Option<String>,
    pub nodes: Vec<Uuid>,
    pub squad: Option<Uuid>,
    pub audience: Audience,
    pub traffic: TrafficScope,
    pub tariff_ids: Vec<TariffId>,
    pub devices_min: Option<u32>,
    pub period: QuotaPeriod,
    pub limit_bytes: u64,
    pub per_device: bool,
    pub warn: bool,
    pub alert: bool,
    pub cut_squad: Option<Uuid>,
    pub fallback_squad: Option<Uuid>,
    pub message: Option<String>,
    pub message_en: Option<String>,
    pub sell: bool,
    pub carry: bool,
    pub show_client: bool,
    pub early_percent: Option<u8>,
    pub early_message: Option<String>,
    pub early_message_en: Option<String>,
    pub note: Option<String>,
    pub problem: Option<String>,
    pub scanned_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub counted_nodes: Vec<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl QuotaRule {
    pub fn scope(&self) -> Rule {
        Rule {
            id: self.id,
            enabled: self.enabled,
            audience: self.audience,
            traffic: self.traffic,
            tariff_ids: self.tariff_ids.clone(),
            client_ids: Vec::new(),
            devices_min: self.devices_min,
            period: Period::Day,
            limit_bytes: self.limit_bytes,
            per_device: self.per_device,
            warn: self.warn,
            alert: self.alert,
            restriction: Restriction::None,
            squad: None,
            hold_hours: None,
            message: None,
            message_en: None,
            note: None,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    pub fn describe(&self, names: &super::TariffNames) -> String {
        format!(
            "{} · {}{} {}",
            self.scope().group(names),
            format::traffic(self.limit_bytes),
            if self.per_device {
                " на устройство"
            } else {
                ""
            },
            self.period.rule_ru()
        )
    }

    pub const fn sells(&self) -> bool {
        self.sell && self.cut_squad.is_some()
    }

    const fn text_key(&self) -> &'static str {
        if self.cut_squad.is_some() {
            KEY_CUT
        } else {
            KEY_WARNING
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct QuotaInput {
    #[serde(default = "super::yes")]
    pub enabled: bool,
    pub title: String,
    #[serde(default)]
    pub title_en: Option<String>,
    #[serde(default)]
    pub nodes: Vec<Uuid>,
    #[serde(default)]
    pub squad: Option<Uuid>,
    pub audience: Audience,
    pub traffic: TrafficScope,
    #[serde(default)]
    pub tariff_ids: Vec<TariffId>,
    #[serde(default)]
    pub devices_min: Option<u32>,
    pub period: QuotaPeriod,
    pub limit_gb: f64,
    #[serde(default)]
    pub per_device: bool,
    #[serde(default)]
    pub warn: bool,
    #[serde(default)]
    pub alert: bool,
    #[serde(default)]
    pub cut_squad: Option<Uuid>,
    #[serde(default)]
    pub fallback_squad: Option<Uuid>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub message_en: Option<String>,
    #[serde(default)]
    pub sell: bool,
    #[serde(default)]
    pub carry: bool,
    #[serde(default)]
    pub show_client: bool,
    #[serde(default)]
    pub early_percent: Option<u8>,
    #[serde(default)]
    pub early_message: Option<String>,
    #[serde(default)]
    pub early_message_en: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

fn name_text(raw: &str, whose: &str) -> Result<Option<String>, ModuleError> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > TITLE_MAX {
        return Err(ModuleError::Invalid(format!(
            "{whose} — не длиннее {TITLE_MAX} символов"
        )));
    }
    Ok(Some(name).filter(|n| !n.is_empty()))
}

pub fn validate(input: &QuotaInput, now: DateTime<Utc>) -> Result<QuotaRule, ModuleError> {
    let scope = super::validate(
        &RuleInput {
            enabled: input.enabled,
            audience: input.audience,
            traffic: input.traffic,
            tariff_ids: input.tariff_ids.clone(),
            client_ids: Vec::new(),
            devices_min: input.devices_min,
            period: Period::Day,
            limit_gb: input.limit_gb,
            per_device: input.per_device,
            warn: input.warn,
            alert: true,
            restriction: Restriction::None,
            squad: None,
            hold_hours: None,
            message: None,
            message_en: None,
            note: input.note.clone(),
        },
        now,
    )?;
    let title = name_text(&input.title, "Название для клиента")?
        .ok_or_else(|| invalid("Напишите, как назвать эти серверы для клиента"))?;
    let title_en = name_text(
        input.title_en.as_deref().unwrap_or_default(),
        "Название на английском",
    )?;
    let mut nodes: Vec<Uuid> = Vec::new();
    if input.squad.is_none() {
        for node in &input.nodes {
            if !nodes.contains(node) {
                nodes.push(*node);
            }
        }
        if nodes.is_empty() {
            return Err(invalid(
                "Выберите ноды или сквад, по которым считать трафик",
            ));
        }
        if nodes.len() > MAX_NODES {
            return Err(ModuleError::Invalid(format!(
                "Нод в одном правиле — не больше {MAX_NODES}"
            )));
        }
    }
    let fallback_squad = input.fallback_squad.filter(|_| input.cut_squad.is_some());
    if fallback_squad.is_some() && fallback_squad == input.cut_squad {
        return Err(invalid(
            "Сквад-заглушка должен отличаться от сквада, который снимается",
        ));
    }
    if input.cut_squad.is_none() && !input.warn && !input.alert {
        return Err(invalid(
            "Выберите хотя бы одно действие: снять сквад, сообщить клиенту или админам",
        ));
    }
    if input.sell && input.cut_squad.is_none() {
        return Err(invalid(
            "Гигабайты продаются только к квоте, которая снимает сквад: иначе клиент заплатит ни за что",
        ));
    }
    if input.early_percent.is_some_and(|p| !(1..=99).contains(&p)) {
        return Err(invalid("Предупредить заранее можно на 1–99% квоты"));
    }
    let mut rule = QuotaRule {
        id: 0,
        enabled: input.enabled,
        title,
        title_en,
        nodes,
        squad: input.squad,
        audience: scope.audience,
        traffic: scope.traffic,
        tariff_ids: scope.tariff_ids,
        devices_min: scope.devices_min,
        period: input.period,
        limit_bytes: scope.limit_bytes,
        per_device: scope.per_device,
        warn: input.warn,
        alert: input.alert,
        cut_squad: input.cut_squad,
        fallback_squad,
        message: None,
        message_en: None,
        sell: input.sell,
        carry: input.carry,
        show_client: input.show_client,
        early_percent: input.early_percent,
        early_message: None,
        early_message_en: None,
        note: scope.note,
        problem: None,
        scanned_at: None,
        counted_nodes: Vec::new(),
        created_at: now,
        updated_at: now,
    };
    let own = |key: &str, raw: &Option<String>, whose: &str| {
        clean_own(key, raw.as_deref().unwrap_or_default(), super::MESSAGE_MAX)
            .map_err(|err| ModuleError::Invalid(format!("{whose}: {}", err.message)))
    };
    let message = own(rule.text_key(), &input.message, "Сообщение клиенту")?;
    let message_en = own(
        rule.text_key(),
        &input.message_en,
        "Сообщение клиенту на английском",
    )?;
    if message.is_none() && message_en.is_some() {
        return Err(invalid("Напишите сообщение клиенту на русском"));
    }
    if input.early_percent.is_some() {
        rule.early_message = own(KEY_EARLY, &input.early_message, "Предупреждение заранее")?;
        rule.early_message_en = own(
            KEY_EARLY,
            &input.early_message_en,
            "Предупреждение заранее на английском",
        )?;
        if rule.early_message.is_none() && rule.early_message_en.is_some() {
            return Err(invalid("Напишите предупреждение заранее на русском"));
        }
    }
    rule.message = message;
    rule.message_en = message_en;
    Ok(rule)
}

pub fn clashes(rule: &QuotaRule, others: &[QuotaRule]) -> bool {
    others.iter().filter(|o| o.id != rule.id).any(|other| {
        let hits = |cut: Option<Uuid>, fallback: Option<Uuid>| cut.is_some() && cut == fallback;
        hits(rule.cut_squad, other.fallback_squad) || hits(other.cut_squad, rule.fallback_squad)
    })
}

pub async fn save(
    ctx: &ModuleContext,
    id: Option<i64>,
    input: &QuotaInput,
    admin: Option<AdminId>,
) -> Result<QuotaRule, ModuleError> {
    let now = ctx.core.now();
    let mut rule = validate(input, now)?;
    let mut tx = ctx.store.begin().await?;
    let rules = store::rules(&mut tx, false).await?;
    let kept = match id {
        Some(id) => Some(
            rules
                .iter()
                .find(|r| r.id == id)
                .ok_or(ModuleError::NotFound("правило"))?
                .clone(),
        ),
        None => None,
    };
    rule.id = id.unwrap_or(0);
    if clashes(&rule, &rules) {
        return Err(invalid(
            "Сквад-заглушка одного правила не может быть сквадом, который снимает другое правило",
        ));
    }
    let known: &[TariffId] = kept.as_ref().map_or(&[], |k| &k.tariff_ids);
    super::check_tariffs(&mut tx, &rule.tariff_ids, known).await?;
    let fresh = kept
        .as_ref()
        .is_none_or(|k| k.nodes != rule.nodes || k.squad != rule.squad || !k.enabled);
    let saved = store::save_rule(&mut tx, id, &rule, fresh, admin, now)
        .await?
        .ok_or(ModuleError::NotFound("правило"))?;
    tx.commit().await?;
    Ok(saved)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct QuotaReport {
    pub rules: usize,
    pub exceeded: usize,
    pub cut: usize,
    pub returned: usize,
}

fn parallel(ctx: &ModuleContext) -> usize {
    let pool = ctx.store.pool().options().get_max_connections();
    usize::try_from((pool / CONNECTIONS_PER_CHANGE).clamp(1, PARALLEL_MAX)).unwrap_or(1)
}

fn seen_on(day: &NodeDay, user: RemnaUserId, nodes: &HashSet<Uuid>) -> Option<u64> {
    day.users.get(&user).map(|usage| {
        usage
            .iter()
            .filter(|(node, _)| nodes.contains(node))
            .map(|(_, bytes)| *bytes)
            .fold(0, u64::saturating_add)
    })
}

fn total_at(
    start: DateTime<Utc>,
    marks: &[(DateTime<Utc>, u64)],
    latest: (DateTime<Utc>, u64),
    grace: Duration,
) -> u64 {
    let after = marks
        .iter()
        .copied()
        .find(|(at, _)| *at >= start)
        .unwrap_or(latest);
    let before = marks.iter().copied().rev().find(|(at, _)| *at < start);
    match before {
        Some((at, total)) if start - at < after.0 - start && start - at <= grace => total,
        _ => after.1,
    }
}

type Bought = HashMap<SubscriptionId, Vec<(DateTime<Utc>, u64)>>;

struct Pass<'a> {
    rule: &'a QuotaRule,
    counted: HashSet<Uuid>,
    nodes: HashSet<Uuid>,
    days: &'a [NodeDay],
    bought: &'a Bought,
    today: NaiveDate,
    now: DateTime<Utc>,
    offset: FixedOffset,
    grace: Duration,
}

impl Pass<'_> {
    fn bought(
        &self,
        subscription: SubscriptionId,
        from: DateTime<Utc>,
        until: Option<DateTime<Utc>>,
    ) -> u64 {
        self.bought
            .get(&subscription)
            .into_iter()
            .flatten()
            .filter(|(at, _)| *at >= from && until.is_none_or(|until| *at < until))
            .map(|(_, bytes)| *bytes)
            .fold(0, u64::saturating_add)
    }

    fn carried(
        &self,
        sub: &Sub,
        previous: &Counter,
        starts_at: DateTime<Utc>,
        total: impl Fn(DateTime<Utc>) -> u64,
    ) -> u64 {
        let id = sub.facts.subscription_id;
        let mut until = previous.window_end.min(starts_at);
        let mut base = previous.base;
        let mut extra = previous.extra;
        loop {
            let seen = total(until);
            extra = unused_extra(
                previous.limit.saturating_add(extra),
                seen.saturating_sub(base),
                extra,
            );
            if until >= starts_at {
                break;
            }
            let ends_at = quota_window(self.rule.period, sub.anchor, until, self.offset)
                .ends_at
                .min(starts_at);
            extra = extra.saturating_add(self.bought(id, until, Some(ends_at)));
            base = seen;
            until = ends_at;
        }
        extra.saturating_add(self.bought(id, until.max(previous.window_end), None))
    }

    fn advance(&self, sub: &Sub, previous: Option<&Counter>, limit: u64) -> Option<Counter> {
        let since = self.rule.scanned_at.map(|at| at.date_naive());
        let today_now = self
            .days
            .iter()
            .filter(|day| day.day == self.today)
            .find_map(|day| seen_on(day, sub.remna_user_id, &self.nodes))
            .filter(|seen| *seen > 0);
        let mut meter = match (previous, since) {
            (Some(counter), _) => counter.meter,
            (None, Some(since)) => DayMeter::start(since, 0),
            (None, None) => DayMeter::start(self.today, 0),
        };
        let mut marks: Vec<(DateTime<Utc>, u64)> = self
            .rule
            .scanned_at
            .map(|at| (at, meter.total))
            .into_iter()
            .collect();
        let mut touched = false;
        match since {
            Some(since) => {
                for day in self.days.iter().filter(|day| day.day >= since) {
                    if let Some(seen) = seen_on(day, sub.remna_user_id, &self.counted)
                        && (seen > 0 || previous.is_some())
                    {
                        meter.step(day.day, seen);
                        touched = true;
                    }
                    if day.day < self.today
                        && let Some(next) = day.day.succ_opt()
                    {
                        marks.push((next.and_time(NaiveTime::MIN).and_utc(), meter.total));
                    }
                }
                if self.counted != self.nodes && (previous.is_some() || today_now.is_some()) {
                    meter = DayMeter {
                        total: meter.total,
                        ..DayMeter::start(self.today, today_now.unwrap_or(0))
                    };
                    touched = true;
                }
            }
            None if previous.is_some() || today_now.is_some() => {
                meter = DayMeter {
                    total: meter.total,
                    ..DayMeter::start(self.today, today_now.unwrap_or(0))
                };
                touched = true;
            }
            None => {}
        }
        if previous.is_none() && !touched {
            return None;
        }
        let current = quota_window(self.rule.period, sub.anchor, self.now, self.offset);
        let kept = previous.filter(|c| c.window_start == current.starts_at);
        let total = |at| total_at(at, &marks, (self.now, meter.total), self.grace);
        let base = kept.map_or_else(|| total(current.starts_at), |counter| counter.base);
        let extra = match (kept, previous.filter(|_| self.rule.carry)) {
            (Some(counter), _) => counter.extra,
            (None, Some(previous)) => self.carried(sub, previous, current.starts_at, total),
            (None, None) => self.bought(sub.facts.subscription_id, current.starts_at, None),
        };
        Some(Counter {
            subscription_id: sub.facts.subscription_id,
            meter,
            window_start: current.starts_at,
            window_end: current.ends_at,
            base,
            extra,
            free: kept.is_some_and(|c| c.free),
            limit,
            early_at: kept.and_then(|c| c.early_at),
        })
    }
}

pub fn interval(ctx: &ModuleContext) -> u32 {
    match ctx
        .core
        .module_config(ModuleId::Limits)
        .text(super::QUOTA_MINUTES)
    {
        Some("5") => 5,
        Some("2") => 2,
        _ => USUAL_MINUTES,
    }
}

pub async fn scan_often(
    ctx: &ModuleContext,
    now: DateTime<Utc>,
) -> Result<QuotaReport, ModuleError> {
    let minutes = interval(ctx);
    let due = minutes != USUAL_MINUTES && {
        let mut conn = ctx.store.conn().await?;
        let before = now - Duration::minutes(i64::from(minutes)) + Duration::seconds(EARLY_SECONDS);
        store::due(&mut conn, before).await?
    };
    if due {
        scan_at(ctx, now).await
    } else {
        Ok(QuotaReport::default())
    }
}

pub async fn scan_at(ctx: &ModuleContext, now: DateTime<Utc>) -> Result<QuotaReport, ModuleError> {
    let (rules, offset) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::rules(&mut conn, true).await?,
            offset_of(super::store::offset_minutes(&mut conn).await?),
        )
    };
    let mut report = QuotaReport::default();
    if rules.is_empty() {
        return Ok(report);
    }
    let today = now.date_naive();
    let mut squad_nodes: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut ready: Vec<(QuotaRule, Vec<Uuid>)> = Vec::with_capacity(rules.len());
    for rule in rules {
        match nodes_of(ctx, &rule, &mut squad_nodes).await {
            Ok(nodes) if nodes.is_empty() => {
                problem(
                    ctx,
                    &rule,
                    "У сквада нет нод, трафик не считается. Проверьте сквад в Remnawave",
                )
                .await?;
            }
            Ok(nodes) => ready.push((rule, nodes)),
            Err(err) => {
                tracing::warn!(rule = rule.id, error = %err, "квоты на серверы: ноды правила не получены");
                problem(ctx, &rule, "Remnawave не отдала ноды сквада").await?;
            }
        }
    }
    if ready.is_empty() {
        return Ok(report);
    }
    let mut wanted: Vec<Uuid> = ready
        .iter()
        .flat_map(|(rule, nodes)| nodes.iter().chain(&rule.counted_nodes).copied())
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let since = ready
        .iter()
        .filter_map(|(rule, _)| rule.scanned_at)
        .map(|at| at.date_naive())
        .min()
        .unwrap_or(today);
    let days = match ctx.core.node_traffic(&wanted, since.min(today)).await {
        Ok(days) => days,
        Err(err) => {
            for (rule, _) in &ready {
                problem(ctx, rule, "Remnawave не отдала расход по нодам").await?;
            }
            return Err(err);
        }
    };
    let subs = {
        let mut conn = ctx.store.conn().await?;
        store::subs(&mut conn).await?
    };
    let data = Data {
        days: &days,
        subs: &subs,
        now,
        offset,
        until: Instant::now() + BUDGET,
        grace: Duration::minutes(i64::from(interval(ctx)) * 2),
    };
    for (rule, nodes) in &ready {
        report.rules += 1;
        let done = run_rule(ctx, rule, nodes, &data, &mut squad_nodes).await?;
        report.exceeded += done.exceeded;
        report.cut += done.cut;
        report.returned += done.returned;
    }
    Ok(report)
}

async fn problem(ctx: &ModuleContext, rule: &QuotaRule, text: &str) -> Result<(), ModuleError> {
    if rule.problem.as_deref() == Some(text) {
        return Ok(());
    }
    let mut conn = ctx.store.conn().await?;
    Ok(store::set_problem(&mut conn, rule.id, Some(text)).await?)
}

async fn nodes_of(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    cache: &mut HashMap<Uuid, Vec<Uuid>>,
) -> Result<Vec<Uuid>, ModuleError> {
    match rule.squad {
        None => Ok(rule.nodes.clone()),
        Some(squad) => squad_nodes_of(ctx, squad, cache).await,
    }
}

async fn squad_nodes_of(
    ctx: &ModuleContext,
    squad: Uuid,
    cache: &mut HashMap<Uuid, Vec<Uuid>>,
) -> Result<Vec<Uuid>, ModuleError> {
    if let Some(nodes) = cache.get(&squad) {
        return Ok(nodes.clone());
    }
    let nodes = ctx.core.squad_nodes(squad).await?;
    cache.insert(squad, nodes.clone());
    Ok(nodes)
}

struct Data<'a> {
    days: &'a [NodeDay],
    subs: &'a [Sub],
    now: DateTime<Utc>,
    offset: FixedOffset,
    until: Instant,
    grace: Duration,
}

async fn run_rule(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    nodes: &[Uuid],
    data: &Data<'_>,
    squad_nodes: &mut HashMap<Uuid, Vec<Uuid>>,
) -> Result<QuotaReport, ModuleError> {
    let mut report = QuotaReport::default();
    let Data {
        days,
        subs,
        now,
        offset,
        until,
        grace,
    } = *data;
    let mut tx = ctx.store.begin().await?;
    if !store::mark_scanned(&mut tx, rule, nodes, now).await? {
        tx.rollback().await?;
        return Ok(report);
    }
    let counters = store::counters(&mut tx, rule.id).await?;
    let active = store::active_of_rule(&mut tx, rule.id).await?;
    let bought = store::bought(&mut tx, rule.id, now - Duration::days(32)).await?;
    let pass = Pass {
        rule,
        counted: rule.counted_nodes.iter().copied().collect(),
        nodes: nodes.iter().copied().collect(),
        days,
        bought: &bought,
        today: now.date_naive(),
        now,
        offset,
        grace,
    };
    let scope = rule.scope();
    let skip = super::skip::of(ctx);
    let mut changed: Vec<Counter> = Vec::new();
    let mut over: Vec<(&Sub, Counter)> = Vec::new();
    let mut near: Vec<(&Sub, Counter)> = Vec::new();
    let mut foreign: Vec<i64> = Vec::new();
    for sub in subs {
        let id = sub.facts.subscription_id;
        let previous = counters.get(&id);
        let matches = scope.matches(&sub.facts);
        if !matches && let Some(event) = active.get(&id) {
            foreign.push(*event);
        }
        let Some(mut counter) = pass.advance(sub, previous, scope.threshold(&sub.facts)) else {
            continue;
        };
        let acts = matches && !skip.contains(&sub.facts.client_id.0);
        if acts
            && let Some(percent) = rule.early_percent
            && counter.near(percent)
        {
            counter.early_at = Some(now);
            if !counter.over() {
                near.push((sub, counter));
            }
        }
        if acts && counter.over() {
            over.push((sub, counter));
        }
        if previous != Some(&counter) {
            changed.push(counter);
        }
    }
    store::save_counters(&mut tx, rule.id, &changed).await?;
    tx.commit().await?;
    for event in foreign {
        if lift(ctx, event, "rule", None, offset).await? {
            report.returned += 1;
        }
    }
    if !over.is_empty() {
        let settled = {
            let mut conn = ctx.store.conn().await?;
            store::settled(
                &mut conn,
                rule,
                now,
                now - Duration::hours(DROP_RETRY_HOURS),
            )
            .await?
        };
        let mut used: Vec<(i64, u64)> = Vec::new();
        over.retain(|(_, counter)| match settled.get(&counter.into()) {
            Some((event, seen)) => {
                if counter.used() > *seen {
                    used.push((*event, counter.used()));
                }
                false
            }
            None => true,
        });
        let mut conn = ctx.store.conn().await?;
        store::save_used(&mut conn, &used).await?;
    }
    let drop_on = match rule.cut_squad.filter(|_| !over.is_empty()) {
        Some(squad) => cut_nodes(ctx, squad, nodes, squad_nodes).await,
        None => nodes.to_vec(),
    };
    let drop_on = &drop_on;
    let mut work = Vec::with_capacity(over.len());
    for (sub, counter) in over {
        work.push(async move {
            if Instant::now() >= until {
                return Ok((false, false));
            }
            exceed(ctx, rule, sub, &counter, drop_on, data).await
        });
    }
    let outcomes: Vec<Result<(bool, bool), ModuleError>> = stream::iter(work)
        .buffer_unordered(parallel(ctx))
        .collect()
        .await;
    for outcome in outcomes {
        let (fresh, cut) = outcome?;
        report.exceeded += usize::from(fresh);
        report.cut += usize::from(cut);
    }
    for (sub, counter) in near {
        tell_early(ctx, rule, sub, &counter, offset).await;
    }
    let mut conn = ctx.store.conn().await?;
    if let Some(note) = store::refused(&mut conn, rule.id, now).await? {
        store::set_problem(&mut conn, rule.id, Some(&note)).await?;
    }
    Ok(report)
}

async fn cut_nodes(
    ctx: &ModuleContext,
    squad: Uuid,
    nodes: &[Uuid],
    cache: &mut HashMap<Uuid, Vec<Uuid>>,
) -> Vec<Uuid> {
    squad_nodes_of(ctx, squad, cache)
        .await
        .ok()
        .filter(|found| !found.is_empty())
        .unwrap_or_else(|| nodes.to_vec())
}

async fn exceed(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    sub: &Sub,
    counter: &Counter,
    drop_on: &[Uuid],
    data: &Data<'_>,
) -> Result<(bool, bool), ModuleError> {
    let (event, fresh) = {
        let mut conn = ctx.store.conn().await?;
        store::upsert_event(
            &mut conn,
            &NewEvent {
                rule,
                sub: &sub.facts,
                counter,
                at: data.now,
            },
        )
        .await?
    };
    if event.cut_squad.is_some() {
        return Ok((fresh, try_cut(ctx, rule, &event, sub, drop_on, data).await?));
    }
    if fresh && event.warn {
        tell(ctx, rule, &event, TEMPLATE_WARNING, data.offset).await;
    }
    Ok((fresh, false))
}

async fn try_cut(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    event: &Event,
    sub: &Sub,
    nodes: &[Uuid],
    data: &Data<'_>,
) -> Result<bool, ModuleError> {
    if event.lifted_at.is_some() {
        return Ok(false);
    }
    if let Some(at) = event.cut_at
        && (event.dropped_at.is_some() || at < data.now - Duration::hours(DROP_RETRY_HOURS))
    {
        return Ok(false);
    }
    if event.cut_at.is_none() {
        if event.tries >= CUT_TRIES {
            return Ok(false);
        }
        if !sub.active && event.cut_started_at.is_none() {
            return later(ctx, event, "подписка не активна, снимать сквад не стали").await;
        }
    }
    let drop_on = match event
        .cut_squad
        .filter(|squad| rule.cut_squad != Some(*squad))
    {
        Some(squad) => cut_nodes(ctx, squad, nodes, &mut HashMap::new()).await,
        None => nodes.to_vec(),
    };
    match ctx.core.cut_squad(event.id, &drop_on).await {
        Ok(SquadCut::Done) => {
            if event.cut_at.is_none() && event.warn {
                tell(ctx, rule, event, TEMPLATE_CUT, data.offset).await;
            }
            Ok(event.cut_at.is_none())
        }
        Ok(SquadCut::Later(reason)) => later(ctx, event, &reason).await,
        Ok(SquadCut::Skipped(reason)) => {
            let mut conn = ctx.store.conn().await?;
            store::note(&mut conn, event.id, &reason, CUT_TRIES).await?;
            Ok(false)
        }
        Ok(SquadCut::Refused(reason)) => {
            tracing::warn!(
                event = event.id,
                reason,
                "квоты на серверы: Remnawave отказала снять сквад"
            );
            let mut conn = ctx.store.conn().await?;
            store::note(
                &mut conn,
                event.id,
                &format!("{REFUSED}: {reason}"),
                event.tries + 1,
            )
            .await?;
            Ok(false)
        }
        Err(err) => {
            tracing::warn!(event = event.id, error = %err, "квоты на серверы: сквад пока не снят");
            let mut conn = ctx.store.conn().await?;
            store::note(
                &mut conn,
                event.id,
                "Remnawave не ответила, повторим при следующей проверке",
                event.tries,
            )
            .await?;
            Ok(false)
        }
    }
}

async fn later(ctx: &ModuleContext, event: &Event, reason: &str) -> Result<bool, ModuleError> {
    if event.note.as_deref() != Some(reason) {
        let mut conn = ctx.store.conn().await?;
        store::note(&mut conn, event.id, reason, event.tries).await?;
    }
    Ok(false)
}

struct Told<'a> {
    template: &'a str,
    subscription: SubscriptionId,
    period: QuotaPeriod,
    used: u64,
    limit: u64,
    until: DateTime<Utc>,
    buy: Option<SubscriptionId>,
}

fn notice(rule: &QuotaRule, told: &Told<'_>, offset: FixedOffset) -> Notification {
    let left = told.limit.saturating_sub(told.used);
    let mut params = serde_json::json!({
        "title": rule.title,
        "title_en": rule.title_en,
        "used": format::traffic(told.used),
        "limit": format::traffic(told.limit),
        "used_bytes": told.used,
        "limit_bytes": told.limit,
        "period": told.period.as_str(),
        "per": told.period.per_ru(),
        "until": until_text(told.until, offset),
        "until_at": told.until,
        "subscription_id": told.subscription,
        "also_mail": told.template != TEMPLATE_BACK,
    });
    let texts = match told.template {
        TEMPLATE_BACK => (&None, &None),
        TEMPLATE_EARLY => (&rule.early_message, &rule.early_message_en),
        _ => (&rule.message, &rule.message_en),
    };
    if let (Some(text), text_en) = texts {
        params["text"] = serde_json::json!(text);
        if let Some(text) = text_en {
            params["text_en"] = serde_json::json!(text);
        }
    }
    if told.template == TEMPLATE_EARLY {
        params["left"] = serde_json::json!(format::traffic(left));
        params["left_bytes"] = serde_json::json!(left);
    }
    if let Some(subscription) = told.buy {
        params["buy"] = serde_json::json!(subscription.0);
    }
    Notification {
        template: told.template.to_string(),
        params,
    }
}

async fn for_sale(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    client: ClientId,
    subscription: SubscriptionId,
) -> Option<SubscriptionId> {
    if !rule.sells() {
        return None;
    }
    let mut conn = ctx.store.conn().await.ok()?;
    if !store::module_on(&mut conn, "options").await.ok()? {
        return None;
    }
    crate::catalog::options::traffic_offer(
        &mut conn,
        client,
        subscription,
        ctx.currency,
        ctx.core.now(),
    )
    .await
    .ok()
    .map(|_| subscription)
}

async fn tell_early(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    sub: &Sub,
    counter: &Counter,
    offset: FixedOffset,
) {
    let SubFacts {
        client_id,
        subscription_id,
        ..
    } = sub.facts;
    let told = Told {
        template: TEMPLATE_EARLY,
        subscription: subscription_id,
        period: rule.period,
        used: counter.used(),
        limit: counter.allowance(),
        until: counter.window_end,
        buy: for_sale(ctx, rule, client_id, subscription_id).await,
    };
    let Err(err) = ctx
        .core
        .notify(client_id, notice(rule, &told, offset))
        .await
    else {
        return;
    };
    tracing::warn!(rule = rule.id, error = %err, "квоты на серверы: предупреждение не поставлено");
    if let Ok(mut conn) = ctx.store.conn().await
        && let Err(err) = store::clear_early(&mut conn, rule.id, subscription_id).await
    {
        tracing::warn!(rule = rule.id, error = %err, "квоты на серверы: предупреждение не отложено");
    }
}

async fn tell(
    ctx: &ModuleContext,
    rule: &QuotaRule,
    event: &Event,
    template: &str,
    offset: FixedOffset,
) {
    let told = Told {
        template,
        subscription: event.subscription_id,
        period: event.period,
        used: event.used_bytes,
        limit: event.limit_bytes,
        until: event.window_end,
        buy: match template {
            TEMPLATE_CUT => for_sale(ctx, rule, event.client_id, event.subscription_id).await,
            _ => None,
        },
    };
    let sent = ctx
        .core
        .notify(event.client_id, notice(rule, &told, offset))
        .await;
    let marked = match sent {
        Ok(()) if template != TEMPLATE_BACK => match ctx.store.conn().await {
            Ok(mut conn) => store::mark_warned(&mut conn, event.id, ctx.core.now())
                .await
                .map_err(ModuleError::from),
            Err(err) => Err(err.into()),
        },
        other => other,
    };
    if let Err(err) = marked {
        tracing::warn!(event = event.id, error = %err, "квоты на серверы: сообщение клиенту не поставлено");
    }
}

pub async fn lift_due(
    ctx: &ModuleContext,
    now: DateTime<Utc>,
    everything: bool,
) -> Result<super::LiftReport, ModuleError> {
    let (due, offset) = {
        let mut conn = ctx.store.conn().await?;
        if everything {
            store::pause(&mut conn).await?;
        }
        (
            store::due_lifts(&mut conn, now, everything).await?,
            offset_of(super::store::offset_minutes(&mut conn).await?),
        )
    };
    let mut report = super::LiftReport::default();
    let until = Instant::now() + BUDGET;
    let mut work = Vec::with_capacity(due.len());
    for (event, reason) in due {
        work.push(async move {
            if Instant::now() >= until {
                return (event, None);
            }
            (event, Some(lift(ctx, event, &reason, None, offset).await))
        });
    }
    let outcomes: Vec<(i64, Option<Result<bool, ModuleError>>)> = stream::iter(work)
        .buffer_unordered(parallel(ctx))
        .collect()
        .await;
    for (event, outcome) in outcomes {
        match outcome {
            Some(Ok(true)) => report.lifted += 1,
            Some(Ok(false)) | None => {}
            Some(Err(err)) => {
                report.failed += 1;
                tracing::warn!(event, error = %err, "квоты на серверы: сквад пока не возвращён");
            }
        }
    }
    Ok(report)
}

async fn lift(
    ctx: &ModuleContext,
    event: i64,
    reason: &str,
    admin: Option<AdminId>,
    offset: FixedOffset,
) -> Result<bool, ModuleError> {
    let outcome = ctx.core.return_squad(event, reason, admin).await?;
    if outcome != SquadBack::Returned {
        return Ok(outcome == SquadBack::Closed);
    }
    let found = {
        let mut conn = ctx.store.conn().await?;
        match store::event(&mut conn, event).await? {
            Some(event) => store::rule(&mut conn, event.rule_id, true)
                .await?
                .map(|rule| (rule, event)),
            None => None,
        }
    };
    if let Some((rule, event)) = found
        && event.warn
        && event.warned_at.is_some()
    {
        tell(ctx, &rule, &event, TEMPLATE_BACK, offset).await;
    }
    Ok(true)
}

pub async fn lift_by_admin(
    ctx: &ModuleContext,
    id: i64,
    admin: AdminId,
) -> Result<Event, ModuleError> {
    let (event, offset) = {
        let mut conn = ctx.store.conn().await?;
        (
            store::event(&mut conn, id)
                .await?
                .ok_or(ModuleError::NotFound("превышение"))?,
            offset_of(super::store::offset_minutes(&mut conn).await?),
        )
    };
    if event.cut_started_at.is_none() || event.lifted_at.is_some() {
        return Err(invalid("Сквад не снят или уже возвращён"));
    }
    lift(ctx, id, "admin", Some(admin), offset).await?;
    let mut conn = ctx.store.conn().await?;
    store::event(&mut conn, id)
        .await?
        .ok_or(ModuleError::NotFound("превышение"))
}
