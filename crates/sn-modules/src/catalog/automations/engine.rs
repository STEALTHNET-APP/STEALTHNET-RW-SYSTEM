use super::model::{Action, Facts, RuleInput, Trigger};
use super::store::{
    self, Candidate, DueStep, Leased, Loaded, Measure, MeasureKind, NewFire, NewMeasure, NewNotice,
    Rule,
};
use super::{CATCH_UP_HOURS, RULE_ENTITY, STALE_HOURS, Settings, State, state};
use crate::catalog::limits;
use crate::context::{Lifted, ModuleContext, Restricted, TrafficRestriction};
use crate::error::ModuleError;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_domain::events::DomainEvent;
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::money::{Amount, Currency, Money};
use sn_domain::subscription::SubscriptionStatus;
use sn_store::{ActorKind, AuditEntry, ClientPerson, Db};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

const LEASE_MINUTES: i64 = 10;
const RETRY_MINUTES: i64 = 5;
const MAX_ATTEMPTS: i16 = 5;
const TICK_MAX: usize = 100;
const CANDIDATES_MAX: i64 = 5000;
const SAMPLE_MAX: usize = 50;
const EVENT_DAYS: i64 = 7;
const RELEASE_BATCH: i64 = 50;
const ECHO_MINUTES: i64 = 10;
const NOTE_MAX: usize = 300;

fn audit(
    action: &str,
    admin: Option<AdminId>,
    entity: Option<(&str, i64)>,
    details: serde_json::Value,
) -> AuditEntry {
    AuditEntry {
        actor_kind: if admin.is_some() {
            ActorKind::Admin
        } else {
            ActorKind::System
        },
        actor_id: admin.map(|a| a.0),
        action: action.into(),
        entity_kind: entity.map(|(kind, _)| kind.to_string()),
        entity_id: entity.map(|(_, id)| id),
        details,
        ip: None,
    }
}

fn cut(text: &str) -> String {
    text.chars().take(NOTE_MAX).collect()
}

enum Hint {
    None,
    Subscription(i64),
    Order(i64),
    Ticket(i64),
}

struct EventCase {
    trigger: Trigger,
    client_id: i64,
    hint: Hint,
    case_key: Option<String>,
    amount: Option<i64>,
    provider: Option<String>,
}

fn same_currency(amount: &Amount, currency: Currency) -> Option<i64> {
    (amount.currency.as_currency() == Some(currency)).then_some(amount.minor)
}

fn event_case(event: &DomainEvent, currency: Currency) -> Option<EventCase> {
    Some(match event {
        DomainEvent::PaymentPaid {
            payment_id,
            order_id,
            client_id,
            amount,
            provider,
            ..
        } => EventCase {
            trigger: Trigger::PaymentPaid,
            client_id: client_id.0,
            hint: Hint::Order(order_id.0),
            case_key: Some(format!("payment:{}", payment_id.0)),
            amount: same_currency(amount, currency),
            provider: Some(provider.0.clone()),
        },
        DomainEvent::PaymentRefunded {
            payment_id,
            order_id,
            client_id,
            amount,
        } => EventCase {
            trigger: Trigger::PaymentRefunded,
            client_id: client_id.0,
            hint: Hint::Order(order_id.0),
            case_key: Some(format!("refund:{}:{}", payment_id.0, amount.minor)),
            amount: same_currency(amount, currency),
            provider: None,
        },
        DomainEvent::ClientRegistered { client_id, .. } => EventCase {
            trigger: Trigger::ClientRegistered,
            client_id: client_id.0,
            hint: Hint::None,
            case_key: Some(format!("client:{}", client_id.0)),
            amount: None,
            provider: None,
        },
        DomainEvent::TicketOpened {
            ticket_id,
            client_id,
        } => EventCase {
            trigger: Trigger::TicketOpened,
            client_id: client_id.0,
            hint: Hint::Ticket(ticket_id.0),
            case_key: Some(format!("ticket:{}", ticket_id.0)),
            amount: None,
            provider: None,
        },
        DomainEvent::SubscriptionStatusChanged {
            subscription_id,
            client_id,
            from,
            to,
        } => {
            if *from == Some(*to) {
                return None;
            }
            EventCase {
                trigger: Trigger::StatusChanged { status: *to },
                client_id: client_id.0,
                hint: Hint::Subscription(subscription_id.0),
                case_key: None,
                amount: None,
                provider: None,
            }
        }
        _ => return None,
    })
}

async fn echo(
    db: &mut impl Db,
    subscription: i64,
    status: SubscriptionStatus,
    now: DateTime<Utc>,
) -> Result<bool, ModuleError> {
    Ok(match status {
        SubscriptionStatus::Disabled => {
            store::active_measure(db, subscription, MeasureKind::Disable)
                .await?
                .is_some()
        }
        SubscriptionStatus::Active => {
            store::lifted_recently(db, subscription, now - Duration::minutes(ECHO_MINUTES)).await?
        }
        _ => false,
    })
}

async fn over_limit(
    db: &mut impl Db,
    rule: &Rule,
    reason: &str,
    now: DateTime<Utc>,
) -> Result<bool, ModuleError> {
    if rule.input.has_measures() {
        if store::pause_rule(db, rule.id, reason, now).await? {
            store::cancel_rule_steps(
                db,
                rule.id,
                "правило остановлено: упёрлось в предел срабатываний",
                now,
            )
            .await?;
            store::add_notice(
                db,
                &NewNotice {
                    kind: "paused",
                    rule_id: Some(rule.id),
                    rule_name: &rule.input.name,
                    client_id: None,
                    subscription_id: None,
                    note: Some(reason),
                    at: now,
                },
            )
            .await?;
            db.audit()
                .record(&audit(
                    "automation.rule_paused",
                    None,
                    Some((RULE_ENTITY, rule.id)),
                    serde_json::json!({ "name": rule.input.name, "reason": reason }),
                ))
                .await?;
        }
        return Ok(true);
    }
    if !store::noticed_since(db, rule.id, "limited", now - Duration::hours(1)).await? {
        store::add_notice(
            db,
            &NewNotice {
                kind: "limited",
                rule_id: Some(rule.id),
                rule_name: &rule.input.name,
                client_id: None,
                subscription_id: None,
                note: Some(reason),
                at: now,
            },
        )
        .await?;
    }
    Ok(false)
}

pub async fn on_event(ctx: &ModuleContext, event: &DomainEvent) -> Result<(), ModuleError> {
    let Some(case) = event_case(event, ctx.currency) else {
        return Ok(());
    };
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let State { enabled, settings } = state(&mut tx).await?;
    if !enabled {
        tx.commit().await?;
        return Ok(());
    }
    let rules: Vec<Rule> = store::active_rules(&mut tx)
        .await?
        .into_iter()
        .filter(|r| r.input.trigger == case.trigger)
        .collect();
    if rules.is_empty() {
        tx.commit().await?;
        return Ok(());
    }
    let subscription = match case.hint {
        Hint::None => None,
        Hint::Subscription(id) => Some(id),
        Hint::Order(order) => {
            let hint = store::order_subscription(&mut tx, order).await?;
            store::event_subscription(&mut tx, case.client_id, hint).await?
        }
        Hint::Ticket(ticket) => {
            let hint = store::ticket_subscription(&mut tx, ticket).await?;
            store::event_subscription(&mut tx, case.client_id, hint).await?
        }
    };
    if let (Trigger::StatusChanged { status }, Some(sub)) = (case.trigger, subscription)
        && echo(&mut tx, sub, status, now).await?
    {
        tx.commit().await?;
        return Ok(());
    }
    let key = (case.client_id, subscription);
    let loaded = store::load_facts(&mut tx, &[key], ctx.currency.code(), now).await?;
    let Some(loaded) = loaded.get(&key) else {
        tx.commit().await?;
        return Ok(());
    };
    if !loaded.active || settings.skip.contains(&case.client_id) {
        tx.commit().await?;
        return Ok(());
    }
    let mut facts = loaded.facts.clone();
    facts.amount = case.amount;
    facts.provider = case.provider.clone();
    for rule in &rules {
        if !facts.check(&rule.input.conditions) {
            continue;
        }
        if rule.input.cooldown_hours > 0 {
            let since = now - Duration::hours(i64::from(rule.input.cooldown_hours));
            if !store::fired_since(&mut tx, rule.id, &[case.client_id], since)
                .await?
                .is_empty()
            {
                continue;
            }
        }
        let hourly =
            store::count_fires(&mut tx, rule.id, "event", now - Duration::hours(1)).await?;
        if hourly >= i64::from(rule.input.run_limit) {
            let reason = format!(
                "за час правило сработало {hourly} {} при пределе {}",
                format::plural_ru(hourly.unsigned_abs(), "раз", "раза", "раз"),
                rule.input.run_limit
            );
            over_limit(&mut tx, rule, &reason, now).await?;
            continue;
        }
        store::insert_fire(
            &mut tx,
            &NewFire {
                rule,
                client_id: case.client_id,
                subscription_id: subscription.filter(|_| rule.input.trigger.has_subscription()),
                case_key: case.case_key.clone(),
                source: "event",
                facts: &facts,
                at: now,
            },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub struct Hit {
    pub candidate: Candidate,
    pub facts: Facts,
}

pub struct Evaluated {
    pub considered: usize,
    pub hits: Vec<Hit>,
    pub skipped: BTreeMap<&'static str, usize>,
}

const SKIP_SEEN: &str = "уже срабатывало на этот случай";
const SKIP_INACTIVE: &str = "клиент заблокирован или удалён";
const SKIP_LIST: &str = "в списке «Не трогать»";
const SKIP_CONDITIONS: &str = "не подходит по условиям";
const SKIP_COOLDOWN: &str = "пауза на клиента после прошлого срабатывания";

async fn evaluate(
    db: &mut impl Db,
    currency: &str,
    rule_id: i64,
    input: &RuleInput,
    candidates: Vec<Candidate>,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<Evaluated, ModuleError> {
    let considered = candidates.len();
    let keys: Vec<String> = candidates
        .iter()
        .filter_map(|c| c.case_key.clone())
        .collect();
    let seen = if rule_id > 0 {
        store::seen_keys(db, rule_id, &keys).await?
    } else {
        HashSet::new()
    };
    let mut pairs: Vec<(i64, Option<i64>)> = candidates
        .iter()
        .map(|c| (c.client_id, c.subscription_id))
        .collect();
    pairs.sort_unstable();
    pairs.dedup();
    let loaded = store::load_facts(db, &pairs, currency, now).await?;
    let mut clients: Vec<i64> = candidates.iter().map(|c| c.client_id).collect();
    clients.sort_unstable();
    clients.dedup();
    let cooled = if rule_id > 0 && input.cooldown_hours > 0 {
        let since = now - Duration::hours(i64::from(input.cooldown_hours));
        store::fired_since(db, rule_id, &clients, since).await?
    } else {
        HashSet::new()
    };
    let mut taken: HashSet<i64> = HashSet::new();
    let mut hits = Vec::new();
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    for candidate in candidates {
        let reason = 'check: {
            if candidate
                .case_key
                .as_ref()
                .is_some_and(|key| seen.contains(key))
            {
                break 'check Some(SKIP_SEEN);
            }
            let Some(found) = loaded.get(&(candidate.client_id, candidate.subscription_id)) else {
                break 'check Some(SKIP_INACTIVE);
            };
            if !found.active {
                break 'check Some(SKIP_INACTIVE);
            }
            if settings.skip.contains(&candidate.client_id) {
                break 'check Some(SKIP_LIST);
            }
            let mut facts = found.facts.clone();
            facts.amount = candidate.amount;
            facts.provider = candidate.provider.clone();
            if !facts.check(&input.conditions) {
                break 'check Some(SKIP_CONDITIONS);
            }
            if input.cooldown_hours > 0
                && (cooled.contains(&candidate.client_id) || taken.contains(&candidate.client_id))
            {
                break 'check Some(SKIP_COOLDOWN);
            }
            taken.insert(candidate.client_id);
            hits.push(Hit { candidate, facts });
            None
        };
        if let Some(reason) = reason {
            *skipped.entry(reason).or_default() += 1;
        }
    }
    Ok(Evaluated {
        considered,
        hits,
        skipped,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RunOutcome {
    Fired { found: usize, fired: usize },
    Paused { found: usize },
}

async fn run_rule(
    ctx: &ModuleContext,
    rule: &Rule,
    settings: &Settings,
    now: DateTime<Utc>,
    source: &str,
) -> Result<RunOutcome, ModuleError> {
    let from = now - Duration::hours(CATCH_UP_HOURS);
    let found = {
        let mut conn = ctx.store.conn().await?;
        let candidates = store::scan_candidates(
            &mut conn,
            rule.input.trigger,
            rule.id,
            now,
            from,
            CANDIDATES_MAX,
        )
        .await?;
        evaluate(
            &mut conn,
            ctx.currency.code(),
            rule.id,
            &rule.input,
            candidates,
            settings,
            now,
        )
        .await?
    };
    let limit = usize::try_from(rule.input.run_limit).unwrap_or(usize::MAX);
    let mut tx = ctx.store.begin().await?;
    if found.hits.len() > limit && rule.input.has_measures() {
        let reason = format!(
            "за прогон подошло {} {} при пределе {limit}: правило с мерами остановлено, ничего не сделано",
            found.hits.len(),
            format::plural_ru(found.hits.len() as u64, "клиент", "клиента", "клиентов"),
        );
        over_limit(&mut tx, rule, &reason, now).await?;
        tx.commit().await?;
        return Ok(RunOutcome::Paused {
            found: found.hits.len(),
        });
    }
    let mut fired = 0;
    for hit in found.hits.iter().take(limit) {
        let inserted = store::insert_fire(
            &mut tx,
            &NewFire {
                rule,
                client_id: hit.candidate.client_id,
                subscription_id: hit.candidate.subscription_id,
                case_key: hit.candidate.case_key.clone(),
                source,
                facts: &hit.facts,
                at: now,
            },
        )
        .await?;
        if inserted.is_some() {
            fired += 1;
        }
    }
    tx.commit().await?;
    Ok(RunOutcome::Fired {
        found: found.hits.len(),
        fired,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ScanReport {
    pub rules: usize,
    pub fired: usize,
    pub paused: usize,
    pub pruned: u64,
}

pub async fn scan(ctx: &ModuleContext) -> Result<ScanReport, ModuleError> {
    let mut report = ScanReport::default();
    if ctx.core.paused() {
        return Ok(report);
    }
    let now = ctx.core.now();
    let (state, rules) = {
        let mut conn = ctx.store.conn().await?;
        let state = state(&mut conn).await?;
        if !state.enabled {
            return Ok(report);
        }
        let rules = store::active_rules(&mut conn).await?;
        (state, rules)
    };
    for rule in rules.iter().filter(|r| r.input.trigger.is_scan()) {
        report.rules += 1;
        match run_rule(ctx, rule, &state.settings, now, "scan").await? {
            RunOutcome::Fired { fired, .. } => report.fired += fired,
            RunOutcome::Paused { .. } => report.paused += 1,
        }
    }
    let mut conn = ctx.store.conn().await?;
    report.pruned = store::prune(&mut conn, now).await?;
    Ok(report)
}

pub async fn run_now(
    ctx: &ModuleContext,
    rule_id: i64,
    admin: AdminId,
) -> Result<RunOutcome, ModuleError> {
    if ctx.core.paused() {
        return Err(ModuleError::Invalid(
            "панель на паузе: запустить правило нельзя".into(),
        ));
    }
    let now = ctx.core.now();
    let (state, rule) = {
        let mut conn = ctx.store.conn().await?;
        (
            state(&mut conn).await?,
            store::rule(&mut conn, rule_id).await?,
        )
    };
    let rule = rule.ok_or(ModuleError::NotFound("правило"))?;
    if !state.enabled {
        return Err(ModuleError::Invalid("модуль выключен".into()));
    }
    if !rule.input.trigger.is_scan() {
        return Err(ModuleError::Invalid(
            "«Запустить сейчас» есть только у правил по расписанию: правила на события срабатывают сами".into(),
        ));
    }
    if !rule.active() {
        return Err(ModuleError::Invalid("сначала включите правило".into()));
    }
    let outcome = run_rule(ctx, &rule, &state.settings, now, "manual").await?;
    let (found, fired, paused) = match outcome {
        RunOutcome::Fired { found, fired } => (found, fired, false),
        RunOutcome::Paused { found } => (found, 0, true),
    };
    let mut conn = ctx.store.conn().await?;
    conn.audit()
        .record(&audit(
            "automation.run_now",
            Some(admin),
            Some((RULE_ENTITY, rule.id)),
            serde_json::json!({
                "name": rule.input.name,
                "found": found,
                "fired": fired,
                "paused": paused,
            }),
        ))
        .await?;
    Ok(outcome)
}

#[derive(Debug, Clone, Serialize)]
pub struct DryHit {
    pub client_id: i64,
    pub client: Option<ClientPerson>,
    pub subscription_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DrySkip {
    pub reason: &'static str,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DryRun {
    pub window: &'static str,
    pub considered: usize,
    pub matched: usize,
    pub limit: u32,
    pub per_hour: bool,
    pub would_pause: bool,
    pub sample: Vec<DryHit>,
    pub skipped: Vec<DrySkip>,
}

pub async fn dry_run(
    ctx: &ModuleContext,
    input: &RuleInput,
    rule_id: Option<i64>,
) -> Result<DryRun, ModuleError> {
    let now = ctx.core.now();
    let currency = ctx.currency.code();
    let mut conn = ctx.store.conn().await?;
    let State { settings, .. } = state(&mut conn).await?;
    let id = rule_id.unwrap_or(0);
    let (candidates, window) = if input.trigger.is_scan() {
        (
            store::scan_candidates(
                &mut conn,
                input.trigger,
                id,
                now,
                now - Duration::hours(CATCH_UP_HOURS),
                CANDIDATES_MAX,
            )
            .await?,
            if matches!(
                input.trigger,
                Trigger::Traffic { .. } | Trigger::Torrents { .. } | Trigger::Sharing { .. }
            ) {
                "подписки, которые сейчас выше порога"
            } else {
                "срок наступил за последние сутки"
            },
        )
    } else if matches!(input.trigger, Trigger::StatusChanged { .. }) {
        (
            store::recent_events(&mut conn, input.trigger, currency, now, now, CANDIDATES_MAX)
                .await?,
            "подписки, которые сейчас в этом состоянии",
        )
    } else {
        (
            store::recent_events(
                &mut conn,
                input.trigger,
                currency,
                now,
                now - Duration::days(EVENT_DAYS),
                CANDIDATES_MAX,
            )
            .await?,
            "события за последние 7 дней",
        )
    };
    let found = evaluate(&mut conn, currency, id, input, candidates, &settings, now).await?;
    let ids: Vec<ClientId> = found
        .hits
        .iter()
        .take(SAMPLE_MAX)
        .map(|h| ClientId(h.candidate.client_id))
        .collect();
    let people = conn.clients().people(&ids).await?;
    let per_hour = !input.trigger.is_scan();
    let limit = usize::try_from(input.run_limit).unwrap_or(usize::MAX);
    Ok(DryRun {
        window,
        considered: found.considered,
        matched: found.hits.len(),
        limit: input.run_limit,
        per_hour,
        would_pause: !per_hour && input.has_measures() && found.hits.len() > limit,
        sample: found
            .hits
            .iter()
            .take(SAMPLE_MAX)
            .map(|h| DryHit {
                client_id: h.candidate.client_id,
                client: people.get(&ClientId(h.candidate.client_id)).cloned(),
                subscription_id: h.candidate.subscription_id,
            })
            .collect(),
        skipped: found
            .skipped
            .into_iter()
            .map(|(reason, count)| DrySkip { reason, count })
            .collect(),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TickReport {
    pub done: usize,
    pub skipped: usize,
    pub canceled: usize,
    pub failed: usize,
    pub postponed: usize,
    pub retried: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepOutcome {
    Done,
    Skipped,
    Canceled,
    Failed,
    Postponed,
    Retried,
}

impl TickReport {
    fn count(&mut self, outcome: StepOutcome) {
        match outcome {
            StepOutcome::Done => self.done += 1,
            StepOutcome::Skipped => self.skipped += 1,
            StepOutcome::Canceled => self.canceled += 1,
            StepOutcome::Failed => self.failed += 1,
            StepOutcome::Postponed => self.postponed += 1,
            StepOutcome::Retried => self.retried += 1,
        }
    }
}

pub async fn tick(ctx: &ModuleContext) -> Result<TickReport, ModuleError> {
    let mut report = TickReport::default();
    if ctx.core.paused() {
        return Ok(report);
    }
    let (state, rules, offset) = {
        let mut conn = ctx.store.conn().await?;
        let state = state(&mut conn).await?;
        if !state.enabled {
            return Ok(report);
        }
        let rules = store::rules(&mut conn).await?;
        let offset = crate::catalog::limits::store::offset_minutes(&mut conn).await?;
        (state, rules, offset)
    };
    let rules: HashMap<i64, Rule> = rules.into_iter().map(|r| (r.id, r)).collect();
    for _ in 0..TICK_MAX {
        let now = ctx.core.now();
        let leased = {
            let mut tx = ctx.store.begin().await?;
            let leased =
                store::lease_due(&mut tx, now, now + Duration::minutes(LEASE_MINUTES)).await?;
            tx.commit().await?;
            leased
        };
        let step = match leased {
            Leased::Nothing => break,
            Leased::Broken(id) => {
                let mut conn = ctx.store.conn().await?;
                store::finish_step(
                    &mut conn,
                    id,
                    "failed",
                    Some("шаг не читается этой версией панели"),
                    now,
                )
                .await?;
                report.count(StepOutcome::Failed);
                continue;
            }
            Leased::Step(step) => step,
        };
        let outcome = run_step(ctx, &step, &rules, &state.settings, offset, now).await?;
        report.count(outcome);
    }
    Ok(report)
}

fn still_triggered(trigger: Trigger, loaded: &Loaded, facts: &Facts, now: DateTime<Utc>) -> bool {
    match trigger {
        Trigger::Expiring { days } => {
            loaded.live_subscription
                && loaded
                    .expire_at
                    .is_some_and(|at| at > now && at <= now + Duration::days(i64::from(days)))
        }
        Trigger::Expired { .. } => {
            loaded.expire_at.is_some_and(|at| at <= now)
                && facts.status.as_deref() != Some(SubscriptionStatus::Active.as_str())
        }
        Trigger::Idle { days } => {
            loaded.live_subscription && facts.idle_days.is_some_and(|d| d >= i64::from(days))
        }
        Trigger::Traffic { percent } => {
            loaded.live_subscription
                && facts
                    .traffic_percent
                    .is_some_and(|p| p >= i64::from(percent))
        }
        Trigger::StatusChanged { status } => facts.status.as_deref() == Some(status.as_str()),
        Trigger::Torrents { .. } | Trigger::Sharing { .. } => loaded.live_subscription,
        _ => true,
    }
}

async fn finish(
    ctx: &ModuleContext,
    step: &DueStep,
    state: &str,
    note: Option<&str>,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    store::finish_step(&mut conn, step.id, state, note.map(cut).as_deref(), now).await?;
    Ok(match state {
        "done" => StepOutcome::Done,
        "failed" => StepOutcome::Failed,
        "canceled" => StepOutcome::Canceled,
        _ => StepOutcome::Skipped,
    })
}

async fn stop(
    ctx: &ModuleContext,
    step: &DueStep,
    state: &str,
    note: &str,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    let mut tx = ctx.store.begin().await?;
    store::finish_step(&mut tx, step.id, state, Some(note), now).await?;
    store::cancel_chain(
        &mut tx,
        step.fire_id,
        step.position,
        &format!("цепочка остановлена: {note}"),
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(if state == "canceled" {
        StepOutcome::Canceled
    } else {
        StepOutcome::Skipped
    })
}

async fn failed(
    ctx: &ModuleContext,
    step: &DueStep,
    err: ModuleError,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    let transient = matches!(err, ModuleError::Core(_) | ModuleError::Store(_));
    let note = cut(&err.to_string());
    if transient && step.attempts < MAX_ATTEMPTS {
        let mut conn = ctx.store.conn().await?;
        store::reschedule_step(
            &mut conn,
            step.id,
            now + Duration::minutes(RETRY_MINUTES),
            Some(&note),
            true,
        )
        .await?;
        return Ok(StepOutcome::Retried);
    }
    tracing::warn!(step = step.id, error = %err, "автоматизации: шаг не выполнен");
    finish(ctx, step, "failed", Some(&note), now).await
}

async fn run_step(
    ctx: &ModuleContext,
    step: &DueStep,
    rules: &HashMap<i64, Rule>,
    settings: &Settings,
    offset: i32,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    match step.action {
        Action::Enable => return unapply(ctx, step, MeasureKind::Disable, now).await,
        Action::Unsquad => return unapply(ctx, step, MeasureKind::Squad, now).await,
        _ => {}
    }
    let found = step.rule_id.and_then(|id| rules.get(&id));
    let Some(rule) = found.filter(|r| r.active()) else {
        let note = match found {
            None => "правило удалено",
            Some(r) if !r.enabled => "правило выключено",
            Some(_) => "правило на паузе",
        };
        return stop(ctx, step, "canceled", note, now).await;
    };
    if now - step.due_at > Duration::hours(STALE_HOURS) {
        return stop(
            ctx,
            step,
            "skipped",
            "шаг опоздал больше чем на сутки: панель или модуль не работали",
            now,
        )
        .await;
    }
    if let Some(until) = settings.quiet_until(now, offset) {
        let mut conn = ctx.store.conn().await?;
        store::reschedule_step(
            &mut conn,
            step.id,
            until,
            Some("ждёт конца тихих часов"),
            false,
        )
        .await?;
        return Ok(StepOutcome::Postponed);
    }
    if settings.skip.contains(&step.client_id) {
        return stop(ctx, step, "skipped", "клиент в списке «Не трогать»", now).await;
    }
    let verdict = {
        let mut conn = ctx.store.conn().await?;
        if rule.input.stop_if_paid
            && store::paid_after(&mut conn, step.client_id, step.fired_at).await?
        {
            Some("клиент оплатил")
        } else if rule.input.stop_if_support
            && store::wrote_after(&mut conn, step.client_id, step.fired_at).await?
        {
            Some("клиент написал в поддержку")
        } else if matches!(rule.input.trigger, Trigger::Sharing { .. })
            && store::sharing_cleared(
                &mut conn,
                step.client_id,
                step.subscription_id,
                step.fired_at,
            )
            .await?
        {
            Some("подозрение на шаринг снято")
        } else if step.due_at > step.fired_at
            && !store::chain_acted(&mut conn, step.fire_id, step.position).await?
        {
            let key = (step.client_id, step.subscription_id);
            let loaded = store::load_facts(&mut conn, &[key], ctx.currency.code(), now).await?;
            let holds = loaded.get(&key).is_some_and(|l| {
                let mut facts = l.facts.clone();
                facts.amount = step.facts.amount;
                facts.provider = step.facts.provider.clone();
                l.active
                    && still_triggered(rule.input.trigger, l, &facts, now)
                    && facts.check(&rule.input.conditions)
            });
            (!holds).then_some("условия правила больше не выполняются")
        } else {
            None
        }
    };
    if let Some(note) = verdict {
        return stop(ctx, step, "canceled", note, now).await;
    }
    match &step.action {
        Action::Notify { note } => notify(ctx, step, rule, note.as_deref(), now).await,
        Action::Disable => apply(ctx, step, MeasureKind::Disable, None, now).await,
        Action::Squad { squad, .. } => {
            apply(ctx, step, MeasureKind::Squad, Some(*squad), now).await
        }
        Action::Enable | Action::Unsquad => Ok(StepOutcome::Skipped),
    }
}

fn state_text(state: &str) -> &'static str {
    match state {
        "done" => "сделано",
        "skipped" => "пропущено",
        "canceled" => "отменено",
        "failed" => "не выполнено",
        _ => "ждёт",
    }
}

async fn notify(
    ctx: &ModuleContext,
    step: &DueStep,
    rule: &Rule,
    note: Option<&str>,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    let mut lines = Vec::new();
    let what = rule.input.trigger.describe();
    lines.push(match step.facts.amount {
        Some(minor) if rule.input.trigger.key().starts_with("payment") => {
            format!("{what}: {}", format::money(Money::new(minor, ctx.currency)))
        }
        _ => what,
    });
    if let Some(note) = note {
        lines.push(note.to_string());
    }
    let mut tx = ctx.store.begin().await?;
    for (position, action, state, done_note) in
        store::chain_steps(&mut tx, step.fire_id, step.position).await?
    {
        let mut line = format!(
            "Шаг {position}, {}: {}",
            action.describe(),
            state_text(&state)
        );
        if let Some(done_note) = done_note.filter(|n| !n.trim().is_empty()) {
            line.push_str(&format!(" — {done_note}"));
        }
        lines.push(line);
    }
    let text = lines.join("\n");
    store::add_notice(
        &mut tx,
        &NewNotice {
            kind: "step",
            rule_id: step.rule_id,
            rule_name: &step.rule_name,
            client_id: Some(step.client_id),
            subscription_id: step.subscription_id,
            note: Some(&text),
            at: now,
        },
    )
    .await?;
    store::finish_step(&mut tx, step.id, "done", None, now).await?;
    tx.commit().await?;
    Ok(StepOutcome::Done)
}

async fn apply(
    ctx: &ModuleContext,
    step: &DueStep,
    kind: MeasureKind,
    squad: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    let Some(sub) = step.subscription_id else {
        return finish(ctx, step, "skipped", Some("у клиента нет подписки"), now).await;
    };
    let hold = {
        let mut conn = ctx.store.conn().await?;
        if store::active_measure(&mut conn, sub, kind).await?.is_some() {
            Some("мера автоматизаций уже действует")
        } else {
            store::other_holds(&mut conn, sub).await?
        }
    };
    if let Some(hold) = hold {
        return finish(ctx, step, "skipped", Some(hold), now).await;
    }
    let restriction = match (kind, squad) {
        (MeasureKind::Squad, Some(squad)) => TrafficRestriction::Squad {
            squad,
            previous: Vec::new(),
        },
        _ => TrafficRestriction::Disable,
    };
    match ctx
        .core
        .restrict_traffic(SubscriptionId(sub), &restriction)
        .await
    {
        Ok(Restricted::Applied { previous_squads }) => {
            if kind == MeasureKind::Squad && previous_squads.is_empty() {
                return finish(
                    ctx,
                    step,
                    "skipped",
                    Some("подписка уже в этом скваде"),
                    now,
                )
                .await;
            }
            let mut tx = ctx.store.begin().await?;
            store::insert_measure(
                &mut tx,
                &NewMeasure {
                    step_id: step.id,
                    rule_id: step.rule_id,
                    rule_name: &step.rule_name,
                    subscription_id: sub,
                    client_id: step.client_id,
                    kind,
                    squad,
                    previous: &previous_squads,
                    at: now,
                },
            )
            .await?;
            store::finish_step(&mut tx, step.id, "done", None, now).await?;
            tx.audit()
                .record(&audit(
                    "automation.measure_applied",
                    None,
                    Some(("subscription", sub)),
                    serde_json::json!({
                        "rule": step.rule_id,
                        "name": step.rule_name,
                        "measure": kind.as_str(),
                        "squad": squad,
                        "client": step.client_id,
                    }),
                ))
                .await?;
            tx.commit().await?;
            Ok(StepOutcome::Done)
        }
        Ok(Restricted::Skipped(reason)) => finish(ctx, step, "skipped", Some(&reason), now).await,
        Err(err) => failed(ctx, step, err, now).await,
    }
}

async fn unapply(
    ctx: &ModuleContext,
    step: &DueStep,
    kind: MeasureKind,
    now: DateTime<Utc>,
) -> Result<StepOutcome, ModuleError> {
    let Some(sub) = step.subscription_id else {
        return finish(ctx, step, "skipped", Some("у клиента нет подписки"), now).await;
    };
    let measure = {
        let mut conn = ctx.store.conn().await?;
        store::active_measure(&mut conn, sub, kind).await?
    };
    let Some(measure) = measure else {
        let note = match kind {
            MeasureKind::Disable => "снимать нечего: подписку автоматизации не выключали",
            MeasureKind::Squad => "снимать нечего: в сквад подписку автоматизации не переводили",
        };
        return finish(ctx, step, "skipped", Some(note), now).await;
    };
    let note = format!("снято правилом «{}»", step.rule_name);
    match lift(ctx, &measure, &note, None).await {
        Ok(LiftOutcome::Restored) => finish(ctx, step, "done", None, now).await,
        Ok(other) => finish(ctx, step, "skipped", other.note(), now).await,
        Err(err) => failed(ctx, step, err, now).await,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", content = "note", rename_all = "snake_case")]
pub enum LiftOutcome {
    Restored,
    Changed(String),
    Blocked,
    Ended,
    Gone,
}

impl LiftOutcome {
    pub fn note(&self) -> Option<&str> {
        match self {
            LiftOutcome::Restored => None,
            LiftOutcome::Changed(reason) => Some(reason),
            LiftOutcome::Blocked => Some("клиент заблокирован: доступ вернёт разблокировка"),
            LiftOutcome::Ended => Some("подписка закончилась"),
            LiftOutcome::Gone => Some("мера уже снята"),
        }
    }
}

pub async fn lift(
    ctx: &ModuleContext,
    measure: &Measure,
    note: &str,
    admin: Option<AdminId>,
) -> Result<LiftOutcome, ModuleError> {
    if measure.lifted_at.is_some() {
        return Ok(LiftOutcome::Gone);
    }
    let sub = SubscriptionId(measure.subscription_id);
    let lifted = match measure.kind {
        MeasureKind::Squad if measure.previous_squads.is_empty() => {
            Lifted::Changed("прежние сквады подписки неизвестны".into())
        }
        MeasureKind::Squad => {
            let squad = measure.squad.unwrap_or_default();
            let kept = {
                let mut conn = ctx.store.conn().await?;
                limits::store::keep_squad(&mut conn, sub, squad, &measure.previous_squads).await?
            };
            if kept {
                Lifted::Changed(
                    "доступ ещё ограничен правилом «Лимитов трафика», прежние сквады вернутся после него"
                        .into(),
                )
            } else {
                ctx.core
                    .lift_traffic(
                        sub,
                        &TrafficRestriction::Squad {
                            squad,
                            previous: measure.previous_squads.clone(),
                        },
                    )
                    .await?
            }
        }
        MeasureKind::Disable => {
            ctx.core
                .lift_traffic(sub, &TrafficRestriction::Disable)
                .await?
        }
    };
    let outcome = match lifted {
        Lifted::Restored => LiftOutcome::Restored,
        Lifted::Changed(reason) => LiftOutcome::Changed(reason),
        Lifted::Blocked => LiftOutcome::Blocked,
        Lifted::Ended => LiftOutcome::Ended,
    };
    let lift_note = outcome.note().unwrap_or(note).to_string();
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    if store::lift_measure(&mut tx, measure.id, &lift_note, now).await? {
        tx.audit()
            .record(&audit(
                "automation.measure_lifted",
                admin,
                Some(("subscription", measure.subscription_id)),
                serde_json::json!({
                    "name": measure.rule_name,
                    "measure": measure.kind.as_str(),
                    "client": measure.client_id,
                    "note": lift_note,
                }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(outcome)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Released {
    pub lifted: usize,
    pub failed: usize,
    pub left: i64,
    pub canceled: u64,
}

pub async fn release(ctx: &ModuleContext, admin: AdminId) -> Result<Released, ModuleError> {
    let now = ctx.core.now();
    let mut out = Released::default();
    let measures = {
        let mut tx = ctx.store.begin().await?;
        out.canceled =
            store::cancel_all_steps(&mut tx, "сняли все меры автоматизаций", now).await?;
        let measures = store::active_measures(&mut tx, RELEASE_BATCH).await?;
        tx.commit().await?;
        measures
    };
    for measure in &measures {
        match lift(ctx, measure, "снято кнопкой «Снять все меры»", Some(admin)).await
        {
            Ok(_) => out.lifted += 1,
            Err(err) => {
                out.failed += 1;
                tracing::warn!(measure = measure.id, error = %err, "автоматизации: меру снять не удалось");
            }
        }
    }
    let mut conn = ctx.store.conn().await?;
    out.left = store::totals(&mut conn).await?.measures;
    if out.lifted + out.failed > 0 || out.canceled > 0 {
        conn.audit()
            .record(&audit(
                "automation.released",
                Some(admin),
                None,
                serde_json::json!({
                    "lifted": out.lifted,
                    "failed": out.failed,
                    "left": out.left,
                    "canceled": out.canceled,
                }),
            ))
            .await?;
    }
    Ok(out)
}
