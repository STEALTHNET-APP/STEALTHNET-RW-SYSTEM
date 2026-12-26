use super::squads::ActiveCut;
use super::{QuotaPeriod, QuotaRule, quota_window};
use crate::catalog::limits::store::{ExceedFilter, offset_minutes};
use crate::catalog::limits::{Audience, SubFacts, TrafficScope, offset_of};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sn_domain::ids::{AdminId, ClientId, OrderId, RemnaUserId, SubscriptionId, TariffId};
use sn_domain::paging::{Page, PageRequest};
use sn_domain::traffic::{DayMeter, unused_extra};
use sn_store::{ClientPerson, Db, StoreError, StoreResult};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

fn big(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn bytes(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn invalid(what: &str, value: &str) -> StoreError {
    StoreError::Invalid(format!("{what}: неизвестное значение {value}"))
}

#[derive(sqlx::FromRow)]
struct RuleRow {
    id: i64,
    enabled: bool,
    title: String,
    title_en: Option<String>,
    nodes: Vec<Uuid>,
    squad_uuid: Option<Uuid>,
    audience: String,
    traffic: String,
    tariff_ids: Vec<i64>,
    devices_min: Option<i32>,
    period: String,
    limit_bytes: i64,
    per_device: bool,
    warn: bool,
    alert: bool,
    cut_squad: Option<Uuid>,
    fallback_squad: Option<Uuid>,
    message: Option<String>,
    message_en: Option<String>,
    sell: bool,
    carry: bool,
    show_client: bool,
    early_percent: Option<i32>,
    early_message: Option<String>,
    early_message_en: Option<String>,
    note: Option<String>,
    counted_nodes: Vec<Uuid>,
    scanned_at: Option<DateTime<Utc>>,
    problem: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<RuleRow> for QuotaRule {
    type Error = StoreError;

    fn try_from(row: RuleRow) -> Result<Self, Self::Error> {
        Ok(QuotaRule {
            id: row.id,
            enabled: row.enabled,
            title: row.title,
            title_en: row.title_en,
            nodes: row.nodes,
            squad: row.squad_uuid,
            audience: Audience::parse(&row.audience)
                .ok_or_else(|| invalid("audience", &row.audience))?,
            traffic: TrafficScope::parse(&row.traffic)
                .ok_or_else(|| invalid("traffic", &row.traffic))?,
            tariff_ids: row.tariff_ids.into_iter().map(TariffId).collect(),
            devices_min: row.devices_min.and_then(|d| u32::try_from(d).ok()),
            period: QuotaPeriod::parse(&row.period)
                .ok_or_else(|| invalid("period", &row.period))?,
            limit_bytes: bytes(row.limit_bytes),
            per_device: row.per_device,
            warn: row.warn,
            alert: row.alert,
            cut_squad: row.cut_squad,
            fallback_squad: row.fallback_squad,
            message: row.message,
            message_en: row.message_en,
            sell: row.sell,
            carry: row.carry,
            show_client: row.show_client,
            early_percent: row.early_percent.and_then(|p| u8::try_from(p).ok()),
            early_message: row.early_message,
            early_message_en: row.early_message_en,
            note: row.note,
            problem: row.problem,
            scanned_at: row.scanned_at,
            counted_nodes: row.counted_nodes,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

const RULE_COLUMNS: &str = "id, enabled, title, title_en, nodes, squad_uuid, audience, traffic, tariff_ids, \
     devices_min, period, limit_bytes, per_device, warn, alert, cut_squad, fallback_squad, message, message_en, \
     sell, carry, show_client, early_percent, early_message, early_message_en, note, counted_nodes, scanned_at, problem, created_at, updated_at";

pub async fn rules(db: &mut impl Db, only_enabled: bool) -> StoreResult<Vec<QuotaRule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM node_quota_rules \
         WHERE deleted_at IS NULL AND (enabled OR NOT $1) ORDER BY id"
    ))
    .bind(only_enabled)
    .fetch_all(db.conn())
    .await?;
    rows.into_iter().map(QuotaRule::try_from).collect()
}

pub async fn rule(db: &mut impl Db, id: i64, with_deleted: bool) -> StoreResult<Option<QuotaRule>> {
    let row: Option<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM node_quota_rules WHERE id = $1 AND (deleted_at IS NULL OR $2)"
    ))
    .bind(id)
    .bind(with_deleted)
    .fetch_optional(db.conn())
    .await?;
    row.map(QuotaRule::try_from).transpose()
}

pub async fn save_rule(
    db: &mut impl Db,
    id: Option<i64>,
    rule: &QuotaRule,
    recount: bool,
    admin: Option<AdminId>,
    now: DateTime<Utc>,
) -> StoreResult<Option<QuotaRule>> {
    let tariffs: Vec<i64> = rule.tariff_ids.iter().map(|id| id.0).collect();
    let devices = rule
        .devices_min
        .map(|d| i32::try_from(d).unwrap_or(i32::MAX));
    let sql = if id.is_some() {
        format!(
            "UPDATE node_quota_rules SET enabled = $3, title = $4, title_en = $5, nodes = $6, squad_uuid = $7, \
                 audience = $8, traffic = $9, tariff_ids = $10, devices_min = $11, period = $12, limit_bytes = $13, \
                 per_device = $14, warn = $15, alert = $16, cut_squad = $17, fallback_squad = $18, message = $19, \
                 message_en = $20, note = $21, updated_at = $22, \
                 scanned_at = CASE WHEN $23 THEN NULL ELSE scanned_at END, \
                 problem = CASE WHEN $23 THEN NULL ELSE problem END, \
                 sell = $24, show_client = $25, early_percent = $26, early_message = $27, early_message_en = $28, carry = $29 \
             WHERE id = $1 AND deleted_at IS NULL AND $2::bigint IS NOT DISTINCT FROM $2 RETURNING {RULE_COLUMNS}"
        )
    } else {
        format!(
            "INSERT INTO node_quota_rules (created_by, enabled, title, title_en, nodes, squad_uuid, audience, traffic, \
                 tariff_ids, devices_min, period, limit_bytes, per_device, warn, alert, cut_squad, fallback_squad, \
                 message, message_en, note, updated_at, sell, show_client, early_percent, early_message, early_message_en, carry) \
             SELECT $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, \
                 $24, $25, $26, $27, $28, $29 \
             WHERE $1::bigint IS NULL AND $23::boolean IS NOT NULL RETURNING {RULE_COLUMNS}"
        )
    };
    let row: Option<RuleRow> = sqlx::query_as(&sql)
        .bind(id)
        .bind(admin.map(|a| a.0))
        .bind(rule.enabled)
        .bind(&rule.title)
        .bind(rule.title_en.as_deref())
        .bind(&rule.nodes)
        .bind(rule.squad)
        .bind(rule.audience.as_str())
        .bind(rule.traffic.as_str())
        .bind(&tariffs)
        .bind(devices)
        .bind(rule.period.as_str())
        .bind(big(rule.limit_bytes))
        .bind(rule.per_device)
        .bind(rule.warn)
        .bind(rule.alert)
        .bind(rule.cut_squad)
        .bind(rule.fallback_squad)
        .bind(rule.message.as_deref())
        .bind(rule.message_en.as_deref())
        .bind(rule.note.as_deref())
        .bind(now)
        .bind(recount)
        .bind(rule.sell)
        .bind(rule.show_client)
        .bind(rule.early_percent.map(i32::from))
        .bind(rule.early_message.as_deref())
        .bind(rule.early_message_en.as_deref())
        .bind(rule.carry)
        .fetch_optional(db.conn())
        .await?;
    row.map(QuotaRule::try_from).transpose()
}

pub async fn module_on(db: &mut impl Db, module: &str) -> StoreResult<bool> {
    let on: Option<bool> =
        sqlx::query_scalar("SELECT enabled FROM module_states WHERE module = $1")
            .bind(module)
            .fetch_optional(db.conn())
            .await?;
    Ok(on.unwrap_or(false))
}

pub async fn open_rules(db: &mut impl Db) -> StoreResult<Vec<QuotaRule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM node_quota_rules \
         WHERE deleted_at IS NULL AND enabled AND (sell OR show_client) \
           AND EXISTS (SELECT 1 FROM module_states m WHERE m.module = 'limits' AND m.enabled) ORDER BY id"
    ))
    .fetch_all(db.conn())
    .await?;
    rows.into_iter().map(QuotaRule::try_from).collect()
}

pub async fn lock_rules(db: &mut impl Db, ids: &[i64]) -> StoreResult<Vec<QuotaRule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM node_quota_rules WHERE deleted_at IS NULL AND id = ANY($1) ORDER BY id FOR SHARE"
    ))
    .bind(ids)
    .fetch_all(db.conn())
    .await?;
    rows.into_iter().map(QuotaRule::try_from).collect()
}

pub async fn delete_rule(db: &mut impl Db, id: i64) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE node_quota_rules SET deleted_at = now(), enabled = false WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

pub async fn pause(db: &mut impl Db) -> StoreResult<()> {
    sqlx::query("UPDATE node_quota_rules SET scanned_at = NULL WHERE scanned_at IS NOT NULL")
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn due(db: &mut impl Db, before: DateTime<Utc>) -> StoreResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) > 0 AND COALESCE(max(scanned_at) <= $1, true) FROM node_quota_rules \
         WHERE enabled AND deleted_at IS NULL",
    )
    .bind(before)
    .fetch_one(db.conn())
    .await?)
}

pub async fn set_problem(db: &mut impl Db, id: i64, text: Option<&str>) -> StoreResult<()> {
    sqlx::query("UPDATE node_quota_rules SET problem = $2 WHERE id = $1")
        .bind(id)
        .bind(text)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn mark_scanned(
    db: &mut impl Db,
    rule: &QuotaRule,
    nodes: &[Uuid],
    now: DateTime<Utc>,
) -> StoreResult<bool> {
    Ok(sqlx::query(
        "UPDATE node_quota_rules SET scanned_at = $3, counted_nodes = $4, problem = NULL \
         WHERE id = $1 AND updated_at = $2 AND enabled AND deleted_at IS NULL",
    )
    .bind(rule.id)
    .bind(rule.updated_at)
    .bind(now)
    .bind(nodes)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sub {
    pub facts: SubFacts,
    pub remna_user_id: RemnaUserId,
    pub active: bool,
    pub anchor: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct SubRow {
    id: i64,
    client_id: i64,
    tariff_id: Option<i64>,
    kind: String,
    traffic_limit_bytes: Option<i64>,
    hwid_limit: Option<i32>,
    remna_user_id: i64,
    active: bool,
    anchor: DateTime<Utc>,
}

impl From<SubRow> for Sub {
    fn from(row: SubRow) -> Self {
        Sub {
            facts: SubFacts {
                subscription_id: SubscriptionId(row.id),
                client_id: ClientId(row.client_id),
                tariff_id: row.tariff_id.map(TariffId),
                trial: row.kind == "trial",
                unlimited: row.traffic_limit_bytes.is_none_or(|l| l <= 0),
                devices: row
                    .hwid_limit
                    .and_then(|d| u32::try_from(d).ok())
                    .filter(|d| *d > 0),
            },
            remna_user_id: RemnaUserId(row.remna_user_id),
            active: row.active,
            anchor: row.anchor,
        }
    }
}

const SUB_COLUMNS: &str = "id, client_id, tariff_id, kind, traffic_limit_bytes, hwid_limit, remna_user_id, \
     COALESCE(status, 'active') = 'active' AS active, COALESCE(period_started_at, created_at) AS anchor";

pub async fn subs(db: &mut impl Db) -> StoreResult<Vec<Sub>> {
    let rows: Vec<SubRow> = sqlx::query_as(&format!(
        "SELECT {SUB_COLUMNS} FROM subscriptions WHERE ended_at IS NULL AND remna_user_id IS NOT NULL ORDER BY id"
    ))
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(Sub::from).collect())
}

fn raw(ids: &[SubscriptionId]) -> Vec<i64> {
    ids.iter().map(|id| id.0).collect()
}

pub async fn subs_of(db: &mut impl Db, ids: &[SubscriptionId]) -> StoreResult<Vec<Sub>> {
    let rows: Vec<SubRow> = sqlx::query_as(&format!(
        "SELECT {SUB_COLUMNS} FROM subscriptions \
         WHERE id = ANY($1) AND ended_at IS NULL AND remna_user_id IS NOT NULL ORDER BY id"
    ))
    .bind(raw(ids))
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(Sub::from).collect())
}

pub async fn counters_of(
    db: &mut impl Db,
    ids: &[SubscriptionId],
) -> StoreResult<HashMap<(i64, SubscriptionId), Counter>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        rule_id: i64,
        #[sqlx(flatten)]
        counter: CounterRow,
    }
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT rule_id, {COUNTER_COLUMNS} FROM node_quota_counters WHERE subscription_id = ANY($1)"
    ))
    .bind(raw(ids))
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let counter = Counter::from(row.counter);
            ((row.rule_id, counter.subscription_id), counter)
        })
        .collect())
}

pub async fn cuts_of(
    db: &mut impl Db,
    ids: &[SubscriptionId],
) -> StoreResult<HashSet<(i64, SubscriptionId)>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT rule_id, subscription_id FROM node_quota_events \
         WHERE subscription_id = ANY($1) AND cut_at IS NOT NULL AND lifted_at IS NULL",
    )
    .bind(raw(ids))
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(rule, sub)| (rule, SubscriptionId(sub)))
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pack {
    pub rule_id: Option<i64>,
    pub subscription_id: SubscriptionId,
    pub applied_at: DateTime<Utc>,
    pub bytes: u64,
}

const PACKS: &str = "SELECT NULL::bigint AS rule_id, subscription_id, applied_at, bytes FROM extra_traffic_orders \
         WHERE applied_at IS NOT NULL \
     UNION ALL \
     SELECT rule_id, subscription_id, applied_at, bytes FROM node_quota_orders \
         WHERE settled_at IS NULL AND revoked_at IS NULL";

fn packs(rows: Vec<(Option<i64>, i64, DateTime<Utc>, i64)>) -> Vec<Pack> {
    rows.into_iter()
        .map(|(rule_id, sub, applied_at, got)| Pack {
            rule_id,
            subscription_id: SubscriptionId(sub),
            applied_at,
            bytes: bytes(got),
        })
        .collect()
}

pub async fn packs_of(db: &mut impl Db, ids: &[SubscriptionId]) -> StoreResult<Vec<Pack>> {
    Ok(packs(
        sqlx::query_as(&format!(
            "SELECT rule_id, subscription_id, applied_at, bytes FROM ({PACKS}) p WHERE subscription_id = ANY($1)"
        ))
        .bind(raw(ids))
        .fetch_all(db.conn())
        .await?,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counter {
    pub subscription_id: SubscriptionId,
    pub meter: DayMeter,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub base: u64,
    pub extra: u64,
    pub free: bool,
    pub limit: u64,
    pub early_at: Option<DateTime<Utc>>,
}

impl Counter {
    pub const fn used(&self) -> u64 {
        self.meter.total.saturating_sub(self.base)
    }

    pub const fn allowance(&self) -> u64 {
        self.limit.saturating_add(self.extra)
    }

    pub const fn unspent(&self) -> u64 {
        unused_extra(self.allowance(), self.used(), self.extra)
    }

    pub const fn over(&self) -> bool {
        !self.free && self.used() >= self.allowance()
    }

    pub fn near(&self, percent: u8) -> bool {
        !self.free
            && self.early_at.is_none()
            && u128::from(self.used()) * 100 >= u128::from(self.allowance()) * u128::from(percent)
    }
}

#[derive(sqlx::FromRow)]
struct CounterRow {
    subscription_id: i64,
    day: NaiveDate,
    day_bytes: i64,
    total_bytes: i64,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
    base_bytes: i64,
    extra_bytes: i64,
    limit_bytes: i64,
    free: bool,
    early_at: Option<DateTime<Utc>>,
}

impl From<CounterRow> for Counter {
    fn from(row: CounterRow) -> Self {
        Counter {
            subscription_id: SubscriptionId(row.subscription_id),
            meter: DayMeter {
                day: row.day,
                day_bytes: bytes(row.day_bytes),
                total: bytes(row.total_bytes),
            },
            window_start: row.window_start,
            window_end: row.window_end,
            base: bytes(row.base_bytes),
            extra: bytes(row.extra_bytes),
            free: row.free,
            limit: bytes(row.limit_bytes),
            early_at: row.early_at,
        }
    }
}

const COUNTER_COLUMNS: &str = "subscription_id, day, day_bytes, total_bytes, window_start, window_end, \
     base_bytes, extra_bytes, limit_bytes, free, early_at";

pub async fn counters(
    db: &mut impl Db,
    rule: i64,
) -> StoreResult<HashMap<SubscriptionId, Counter>> {
    let rows: Vec<CounterRow> = sqlx::query_as(&format!(
        "SELECT {COUNTER_COLUMNS} FROM node_quota_counters WHERE rule_id = $1"
    ))
    .bind(rule)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(Counter::from)
        .map(|c| (c.subscription_id, c))
        .collect())
}

pub async fn counter(
    db: &mut impl Db,
    rule: i64,
    subscription: SubscriptionId,
) -> StoreResult<Option<Counter>> {
    let row: Option<CounterRow> = sqlx::query_as(&format!(
        "SELECT {COUNTER_COLUMNS} FROM node_quota_counters WHERE rule_id = $1 AND subscription_id = $2"
    ))
    .bind(rule)
    .bind(subscription.0)
    .fetch_optional(db.conn())
    .await?;
    Ok(row.map(Counter::from))
}

pub async fn save_counters(db: &mut impl Db, rule: i64, counters: &[Counter]) -> StoreResult<()> {
    for part in counters.chunks(5_000) {
        let ids: Vec<i64> = part.iter().map(|c| c.subscription_id.0).collect();
        let days: Vec<NaiveDate> = part.iter().map(|c| c.meter.day).collect();
        let day_bytes: Vec<i64> = part.iter().map(|c| big(c.meter.day_bytes)).collect();
        let totals: Vec<i64> = part.iter().map(|c| big(c.meter.total)).collect();
        let starts: Vec<DateTime<Utc>> = part.iter().map(|c| c.window_start).collect();
        let ends: Vec<DateTime<Utc>> = part.iter().map(|c| c.window_end).collect();
        let bases: Vec<i64> = part.iter().map(|c| big(c.base)).collect();
        let limits: Vec<i64> = part.iter().map(|c| big(c.limit)).collect();
        let extras: Vec<i64> = part.iter().map(|c| big(c.extra)).collect();
        let early: Vec<Option<DateTime<Utc>>> = part.iter().map(|c| c.early_at).collect();
        sqlx::query(
            "INSERT INTO node_quota_counters AS c (rule_id, subscription_id, day, day_bytes, total_bytes, \
                 window_start, window_end, base_bytes, limit_bytes, extra_bytes, early_at) \
             SELECT $1, v.* FROM unnest($2::bigint[], $3::date[], $4::bigint[], $5::bigint[], $6::timestamptz[], \
                 $7::timestamptz[], $8::bigint[], $9::bigint[], $10::bigint[], $11::timestamptz[]) \
                 AS v(id, day, day_bytes, total, starts, ends, base, lim, extra, early) \
             WHERE EXISTS (SELECT 1 FROM subscriptions s WHERE s.id = v.id) \
             ON CONFLICT (rule_id, subscription_id) DO UPDATE SET day = EXCLUDED.day, \
                 day_bytes = EXCLUDED.day_bytes, total_bytes = EXCLUDED.total_bytes, limit_bytes = EXCLUDED.limit_bytes, \
                 base_bytes = CASE WHEN c.window_start = EXCLUDED.window_start THEN c.base_bytes ELSE EXCLUDED.base_bytes END, \
                 extra_bytes = CASE WHEN c.window_start = EXCLUDED.window_start THEN c.extra_bytes ELSE EXCLUDED.extra_bytes END, \
                 free = c.free AND c.window_start = EXCLUDED.window_start, \
                 early_at = CASE WHEN c.window_start = EXCLUDED.window_start THEN COALESCE(c.early_at, EXCLUDED.early_at) \
                                 ELSE EXCLUDED.early_at END, \
                 window_start = EXCLUDED.window_start, window_end = EXCLUDED.window_end",
        )
        .bind(rule)
        .bind(&ids)
        .bind(&days)
        .bind(&day_bytes)
        .bind(&totals)
        .bind(&starts)
        .bind(&ends)
        .bind(&bases)
        .bind(&limits)
        .bind(&extras)
        .bind(&early)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn bought(
    db: &mut impl Db,
    rule: i64,
    since: DateTime<Utc>,
) -> StoreResult<HashMap<SubscriptionId, Vec<(DateTime<Utc>, u64)>>> {
    let found = packs(
        sqlx::query_as(&format!(
            "SELECT rule_id, subscription_id, applied_at, bytes FROM ({PACKS}) p \
             WHERE applied_at > $1 AND (rule_id IS NULL OR rule_id = $2)"
        ))
        .bind(since)
        .bind(rule)
        .fetch_all(db.conn())
        .await?,
    );
    let mut out: HashMap<SubscriptionId, Vec<(DateTime<Utc>, u64)>> = HashMap::new();
    for pack in found {
        out.entry(pack.subscription_id)
            .or_default()
            .push((pack.applied_at, pack.bytes));
    }
    Ok(out)
}

pub async fn clear_early(
    db: &mut impl Db,
    rule: i64,
    subscription: SubscriptionId,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_counters SET early_at = NULL WHERE rule_id = $1 AND subscription_id = $2",
    )
    .bind(rule)
    .bind(subscription.0)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn set_free(
    db: &mut impl Db,
    rule: i64,
    subscription: SubscriptionId,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_counters SET free = true WHERE rule_id = $1 AND subscription_id = $2",
    )
    .bind(rule)
    .bind(subscription.0)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn restart(
    db: &mut impl Db,
    subscription: SubscriptionId,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_counters c SET base_bytes = c.total_bytes, free = false, early_at = NULL, \
             extra_bytes = CASE WHEN r.carry THEN GREATEST(LEAST(c.extra_bytes, \
                 c.limit_bytes + c.extra_bytes - (c.total_bytes - c.base_bytes)), 0) ELSE 0 END \
         FROM node_quota_rules r WHERE r.id = c.rule_id AND c.subscription_id = $1",
    )
    .bind(subscription.0)
    .execute(db.conn())
    .await?;
    sqlx::query(
        "UPDATE node_quota_orders o SET settled_at = $2 FROM node_quota_rules r \
         WHERE r.id = o.rule_id AND NOT r.carry AND o.subscription_id = $1 AND o.settled_at IS NULL",
    )
    .bind(subscription.0)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn top_up(
    db: &mut impl Db,
    subscription: SubscriptionId,
    only: Option<&[i64]>,
    bought: u64,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "SELECT r.id FROM node_quota_rules r WHERE r.deleted_at IS NULL AND ($1::bigint[] IS NULL OR r.id = ANY($1)) \
         ORDER BY r.id FOR SHARE",
    )
    .bind(only)
    .execute(db.conn())
    .await?;
    sqlx::query(
        "UPDATE node_quota_counters \
         SET extra_bytes = GREATEST(extra_bytes, total_bytes - base_bytes - limit_bytes) + $2 \
         WHERE subscription_id = $1 AND window_end > $3 AND ($4::bigint[] IS NULL OR rule_id = ANY($4))",
    )
    .bind(subscription.0)
    .bind(big(bought))
    .bind(now)
    .bind(only)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn sale_of(db: &mut impl Db, order: OrderId) -> StoreResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM node_quota_orders WHERE order_id = $1)")
            .bind(order.0)
            .fetch_one(db.conn())
            .await?,
    )
}

pub async fn sell(
    db: &mut impl Db,
    order: OrderId,
    subscription: SubscriptionId,
    rules: &[i64],
    bought: u64,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    open_counters(db, subscription, rules, now).await?;
    let added: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO node_quota_orders (order_id, rule_id, subscription_id, bytes, applied_at) \
         SELECT $1, r, $3, $4, $5 FROM unnest($2::bigint[]) r ON CONFLICT (order_id, rule_id) DO NOTHING RETURNING rule_id",
    )
    .bind(order.0)
    .bind(rules)
    .bind(subscription.0)
    .bind(big(bought))
    .bind(now)
    .fetch_all(db.conn())
    .await?;
    if added.is_empty() {
        return Ok(());
    }
    top_up(db, subscription, Some(&added), bought, now).await
}

async fn open_counters(
    db: &mut impl Db,
    subscription: SubscriptionId,
    rules: &[i64],
    now: DateTime<Utc>,
) -> StoreResult<()> {
    let rules: Vec<QuotaRule> = lock_rules(db, rules)
        .await?
        .into_iter()
        .filter(|rule| rule.carry)
        .collect();
    if rules.is_empty() {
        return Ok(());
    }
    let Some(sub) = subs_of(db, &[subscription]).await?.pop() else {
        return Ok(());
    };
    let offset = offset_of(offset_minutes(db).await?);
    let packs = packs_of(db, &[subscription]).await?;
    for rule in rules {
        let window = quota_window(rule.period, sub.anchor, now, offset);
        let extra = packs
            .iter()
            .filter(|pack| pack.rule_id.is_none_or(|of| of == rule.id))
            .filter(|pack| pack.applied_at >= window.starts_at)
            .map(|pack| pack.bytes)
            .fold(0, u64::saturating_add);
        sqlx::query(
            "INSERT INTO node_quota_counters (rule_id, subscription_id, day, day_bytes, total_bytes, window_start, \
                 window_end, base_bytes, limit_bytes, extra_bytes) \
             VALUES ($1, $2, $3, 0, 0, $4, $5, 0, $6, $7) ON CONFLICT (rule_id, subscription_id) DO NOTHING",
        )
        .bind(rule.id)
        .bind(subscription.0)
        .bind(rule.scanned_at.unwrap_or(now).date_naive())
        .bind(window.starts_at)
        .bind(window.ends_at)
        .bind(big(rule.scope().threshold(&sub.facts)))
        .bind(big(extra))
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Sale {
    pub rule_id: i64,
    pub subscription_id: i64,
    pub title: String,
    pub bytes: i64,
    pub open: bool,
}

pub async fn sales(db: &mut impl Db, order: OrderId) -> StoreResult<Vec<Sale>> {
    Ok(sqlx::query_as(
        "SELECT o.rule_id, o.subscription_id, r.title, o.bytes, \
                o.settled_at IS NULL AND (r.carry OR NOT EXISTS (SELECT 1 FROM node_quota_counters c \
                    WHERE c.rule_id = o.rule_id AND c.subscription_id = o.subscription_id \
                      AND c.window_start > o.applied_at)) AS open \
         FROM node_quota_orders o JOIN node_quota_rules r ON r.id = o.rule_id \
         WHERE o.order_id = $1 AND o.revoked_at IS NULL ORDER BY o.rule_id",
    )
    .bind(order.0)
    .fetch_all(db.conn())
    .await?)
}

pub async fn revoke_sale(
    db: &mut impl Db,
    order: OrderId,
    now: DateTime<Utc>,
) -> StoreResult<Vec<Sale>> {
    let rules: Vec<i64> =
        sqlx::query_scalar("SELECT rule_id FROM node_quota_orders WHERE order_id = $1")
            .bind(order.0)
            .fetch_all(db.conn())
            .await?;
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query("SELECT id FROM node_quota_rules WHERE id = ANY($1) ORDER BY id FOR SHARE")
        .bind(&rules)
        .execute(db.conn())
        .await?;
    let sales = sales(db, order).await?;
    sqlx::query(&format!(
        "UPDATE node_quota_counters c SET extra_bytes = c.extra_bytes - LEAST(o.bytes, GREATEST(LEAST(c.extra_bytes, \
                 c.limit_bytes + c.extra_bytes - (c.total_bytes - c.base_bytes)) - o.later, 0)) \
         FROM (SELECT s.rule_id, s.subscription_id, s.bytes, s.applied_at, r.carry, \
                      (SELECT COALESCE(sum(p.bytes), 0)::bigint FROM ({PACKS}) p \
                       WHERE p.subscription_id = s.subscription_id AND (p.rule_id IS NULL OR p.rule_id = s.rule_id) \
                         AND p.applied_at > s.applied_at) AS later \
               FROM node_quota_orders s JOIN node_quota_rules r ON r.id = s.rule_id \
               WHERE s.order_id = $1 AND s.revoked_at IS NULL AND s.settled_at IS NULL) o \
         WHERE c.rule_id = o.rule_id AND c.subscription_id = o.subscription_id \
           AND (o.carry OR c.window_start <= o.applied_at)"
    ))
    .bind(order.0)
    .execute(db.conn())
    .await?;
    sqlx::query(
        "UPDATE node_quota_orders SET revoked_at = $2 WHERE order_id = $1 AND revoked_at IS NULL",
    )
    .bind(order.0)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(sales)
}

pub struct NewEvent<'a> {
    pub rule: &'a QuotaRule,
    pub sub: &'a SubFacts,
    pub counter: &'a Counter,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Event {
    pub id: i64,
    pub rule_id: i64,
    pub subscription_id: SubscriptionId,
    pub client_id: ClientId,
    pub period: QuotaPeriod,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    #[serde(skip)]
    pub base_bytes: u64,
    pub limit_bytes: u64,
    pub used_bytes: u64,
    pub warn: bool,
    pub alert: bool,
    pub cut_squad: Option<Uuid>,
    pub fallback_squad: Option<Uuid>,
    pub tries: i32,
    pub note: Option<String>,
    pub exceeded_at: DateTime<Utc>,
    pub warned_at: Option<DateTime<Utc>>,
    pub cut_started_at: Option<DateTime<Utc>>,
    pub cut_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub planned_squads: Option<Vec<Uuid>>,
    pub gave_fallback: bool,
    #[serde(skip)]
    pub dropped_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub lift_wait_at: Option<DateTime<Utc>>,
    pub lifted_at: Option<DateTime<Utc>>,
    pub lift_reason: Option<String>,
}

#[derive(sqlx::FromRow)]
struct EventRow {
    id: i64,
    rule_id: i64,
    subscription_id: i64,
    client_id: i64,
    period: String,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
    base_bytes: i64,
    limit_bytes: i64,
    used_bytes: i64,
    warn: bool,
    alert: bool,
    cut_squad: Option<Uuid>,
    fallback_squad: Option<Uuid>,
    tries: i32,
    note: Option<String>,
    exceeded_at: DateTime<Utc>,
    warned_at: Option<DateTime<Utc>>,
    cut_started_at: Option<DateTime<Utc>>,
    cut_at: Option<DateTime<Utc>>,
    planned_squads: Option<Vec<Uuid>>,
    gave_fallback: bool,
    dropped_at: Option<DateTime<Utc>>,
    lift_wait_at: Option<DateTime<Utc>>,
    lifted_at: Option<DateTime<Utc>>,
    lift_reason: Option<String>,
}

impl TryFrom<EventRow> for Event {
    type Error = StoreError;

    fn try_from(row: EventRow) -> Result<Self, Self::Error> {
        Ok(Event {
            id: row.id,
            rule_id: row.rule_id,
            subscription_id: SubscriptionId(row.subscription_id),
            client_id: ClientId(row.client_id),
            period: QuotaPeriod::parse(&row.period)
                .ok_or_else(|| invalid("period", &row.period))?,
            window_start: row.window_start,
            window_end: row.window_end,
            base_bytes: bytes(row.base_bytes),
            limit_bytes: bytes(row.limit_bytes),
            used_bytes: bytes(row.used_bytes),
            warn: row.warn,
            alert: row.alert,
            cut_squad: row.cut_squad,
            fallback_squad: row.fallback_squad,
            tries: row.tries,
            note: row.note,
            exceeded_at: row.exceeded_at,
            warned_at: row.warned_at,
            cut_started_at: row.cut_started_at,
            cut_at: row.cut_at,
            planned_squads: row.planned_squads,
            gave_fallback: row.gave_fallback,
            dropped_at: row.dropped_at,
            lift_wait_at: row.lift_wait_at,
            lifted_at: row.lifted_at,
            lift_reason: row.lift_reason,
        })
    }
}

const EVENT_COLUMNS: &str = "e.id, e.rule_id, e.subscription_id, e.client_id, e.period, e.window_start, \
     e.window_end, e.base_bytes, e.limit_bytes, e.used_bytes, e.warn, e.alert, e.cut_squad, e.fallback_squad, \
     e.tries, e.note, e.exceeded_at, e.warned_at, e.cut_started_at, e.cut_at, e.planned_squads, e.gave_fallback, \
     e.dropped_at, e.lift_wait_at, e.lifted_at, e.lift_reason";

pub async fn upsert_event(db: &mut impl Db, new: &NewEvent<'_>) -> StoreResult<(Event, bool)> {
    let counter = new.counter;
    let reopened = sqlx::query(
        "UPDATE node_quota_events SET lifted_at = NULL, lift_reason = NULL, lifted_by = NULL, lift_wait_at = NULL, \
             cut_started_at = NULL, cut_at = NULL, planned_squads = NULL, gave_fallback = false, dropped_at = NULL, \
             warned_at = NULL, tries = 0, note = NULL, cut_squad = $6, fallback_squad = $7, warn = $8, alert = $9 \
         WHERE rule_id = $1 AND subscription_id = $2 AND window_start = $3 AND base_bytes = $4 AND limit_bytes = $5 \
           AND ((lifted_at IS NOT NULL AND lift_reason IN ('off', 'rule', 'topup')) \
                OR (lifted_at IS NULL AND cut_started_at IS NULL AND tries > 0 \
                    AND (cut_squad IS DISTINCT FROM $6 OR fallback_squad IS DISTINCT FROM $7)))",
    )
    .bind(new.rule.id)
    .bind(new.sub.subscription_id.0)
    .bind(counter.window_start)
    .bind(big(counter.base))
    .bind(big(counter.allowance()))
    .bind(new.rule.cut_squad)
    .bind(new.rule.fallback_squad)
    .bind(new.rule.warn)
    .bind(new.rule.alert)
    .execute(db.conn())
    .await?
    .rows_affected()
        > 0;
    let (id, inserted): (i64, bool) = sqlx::query_as(
        "INSERT INTO node_quota_events (rule_id, subscription_id, client_id, period, window_start, window_end, \
             base_bytes, limit_bytes, used_bytes, warn, alert, cut_squad, fallback_squad, exceeded_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) \
         ON CONFLICT (rule_id, subscription_id, window_start, base_bytes, limit_bytes) \
         DO UPDATE SET used_bytes = GREATEST(node_quota_events.used_bytes, EXCLUDED.used_bytes) \
         RETURNING id, (xmax = 0)",
    )
    .bind(new.rule.id)
    .bind(new.sub.subscription_id.0)
    .bind(new.sub.client_id.0)
    .bind(new.rule.period.as_str())
    .bind(counter.window_start)
    .bind(counter.window_end)
    .bind(big(counter.base))
    .bind(big(counter.allowance()))
    .bind(big(counter.used()))
    .bind(new.rule.warn)
    .bind(new.rule.alert)
    .bind(new.rule.cut_squad)
    .bind(new.rule.fallback_squad)
    .bind(new.at)
    .fetch_one(db.conn())
    .await?;
    let event = event(db, id)
        .await?
        .ok_or_else(|| StoreError::Invalid("превышение квоты пропало".into()))?;
    Ok((event, inserted || reopened))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EventKey {
    pub subscription_id: SubscriptionId,
    pub window_start: DateTime<Utc>,
    pub base: u64,
    pub limit: u64,
}

impl From<&Counter> for EventKey {
    fn from(counter: &Counter) -> Self {
        EventKey {
            subscription_id: counter.subscription_id,
            window_start: counter.window_start,
            base: counter.base,
            limit: counter.allowance(),
        }
    }
}

pub async fn settled(
    db: &mut impl Db,
    rule: &QuotaRule,
    now: DateTime<Utc>,
    dropped_before: DateTime<Utc>,
) -> StoreResult<HashMap<EventKey, (i64, u64)>> {
    let rows: Vec<(i64, i64, DateTime<Utc>, i64, i64, i64)> = sqlx::query_as(
        "SELECT id, subscription_id, window_start, base_bytes, limit_bytes, used_bytes FROM node_quota_events \
         WHERE rule_id = $1 AND window_end > $2 \
           AND ((lifted_at IS NULL AND cut_at IS NOT NULL AND (dropped_at IS NOT NULL OR cut_at < $3)) \
                OR (lifted_at IS NULL AND cut_at IS NULL AND cut_started_at IS NULL AND tries >= $4 \
                    AND cut_squad IS NOT DISTINCT FROM $5 AND fallback_squad IS NOT DISTINCT FROM $6) \
                OR (lifted_at IS NOT NULL AND lift_reason NOT IN ('off', 'rule', 'topup')) \
                OR (lifted_at IS NULL AND cut_squad IS NULL AND tries = 0))",
    )
    .bind(rule.id)
    .bind(now)
    .bind(dropped_before)
    .bind(super::CUT_TRIES)
    .bind(rule.cut_squad)
    .bind(rule.fallback_squad)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, sub, window_start, base, limit, used)| {
            (
                EventKey {
                    subscription_id: SubscriptionId(sub),
                    window_start,
                    base: bytes(base),
                    limit: bytes(limit),
                },
                (id, bytes(used)),
            )
        })
        .collect())
}

pub async fn save_used(db: &mut impl Db, used: &[(i64, u64)]) -> StoreResult<()> {
    for part in used.chunks(5_000) {
        let ids: Vec<i64> = part.iter().map(|(id, _)| *id).collect();
        let used: Vec<i64> = part.iter().map(|(_, used)| big(*used)).collect();
        sqlx::query(
            "UPDATE node_quota_events e SET used_bytes = GREATEST(e.used_bytes, v.used) \
             FROM unnest($1::bigint[], $2::bigint[]) AS v(id, used) WHERE e.id = v.id",
        )
        .bind(&ids)
        .bind(&used)
        .execute(db.conn())
        .await?;
    }
    Ok(())
}

pub async fn event(db: &mut impl Db, id: i64) -> StoreResult<Option<Event>> {
    let row: Option<EventRow> = sqlx::query_as(&format!(
        "SELECT {EVENT_COLUMNS} FROM node_quota_events e WHERE e.id = $1"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?;
    row.map(Event::try_from).transpose()
}

pub async fn note(db: &mut impl Db, id: i64, text: &str, tries: i32) -> StoreResult<()> {
    sqlx::query("UPDATE node_quota_events SET note = $2, tries = $3 WHERE id = $1")
        .bind(id)
        .bind(text.chars().take(300).collect::<String>())
        .bind(tries)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn mark_warned(db: &mut impl Db, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query("UPDATE node_quota_events SET warned_at = $2 WHERE id = $1 AND warned_at IS NULL")
        .bind(id)
        .bind(at)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn active_of_rule(
    db: &mut impl Db,
    rule: i64,
) -> StoreResult<HashMap<SubscriptionId, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT subscription_id, id FROM node_quota_events \
         WHERE rule_id = $1 AND cut_started_at IS NOT NULL AND lifted_at IS NULL",
    )
    .bind(rule)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(sub, id)| (SubscriptionId(sub), id))
        .collect())
}

pub async fn active_cuts(
    db: &mut impl Db,
    subscription: SubscriptionId,
) -> StoreResult<Vec<ActiveCut>> {
    Ok(sqlx::query_as(
        "SELECT id, subscription_id, cut_squad, fallback_squad, gave_fallback FROM node_quota_events \
         WHERE subscription_id = $1 AND cut_started_at IS NOT NULL AND lifted_at IS NULL ORDER BY id",
    )
    .bind(subscription.0)
    .fetch_all(db.conn())
    .await?)
}

pub async fn active_cuts_of_tariff(
    db: &mut impl Db,
    tariff: TariffId,
    subscriptions: &[SubscriptionId],
) -> StoreResult<Vec<ActiveCut>> {
    let ids: Vec<i64> = subscriptions.iter().map(|id| id.0).collect();
    Ok(sqlx::query_as(
        "SELECT e.id, e.subscription_id, e.cut_squad, e.fallback_squad, e.gave_fallback FROM node_quota_events e \
         JOIN subscriptions s ON s.id = e.subscription_id \
         WHERE s.tariff_id = $1 AND s.id = ANY($2) AND s.remna_user_id IS NOT NULL \
           AND e.cut_started_at IS NOT NULL AND e.lifted_at IS NULL ORDER BY e.subscription_id, e.id",
    )
    .bind(tariff.0)
    .bind(ids)
    .fetch_all(db.conn())
    .await?)
}

pub async fn start_cut(
    db: &mut impl Db,
    id: i64,
    planned: &[Uuid],
    gave: bool,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_events SET cut_started_at = COALESCE(cut_started_at, $4), planned_squads = $2, \
             gave_fallback = $3 WHERE id = $1 AND lifted_at IS NULL",
    )
    .bind(id)
    .bind(planned)
    .bind(gave)
    .bind(at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn cancel_cut(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_events SET cut_started_at = NULL, planned_squads = NULL, gave_fallback = false \
         WHERE id = $1 AND cut_at IS NULL AND lifted_at IS NULL",
    )
    .bind(id)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn refused(
    db: &mut impl Db,
    rule: i64,
    now: DateTime<Utc>,
) -> StoreResult<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT note FROM node_quota_events WHERE rule_id = $1 AND window_end > $2 AND cut_squad IS NOT NULL \
             AND cut_started_at IS NULL AND lifted_at IS NULL AND starts_with(note, $3) ORDER BY id DESC LIMIT 1",
    )
    .bind(rule)
    .bind(now)
    .bind(super::REFUSED)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn finish_cut(db: &mut impl Db, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_events SET cut_at = $2, note = NULL WHERE id = $1 AND cut_at IS NULL",
    )
    .bind(id)
    .bind(at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn mark_dropped(db: &mut impl Db, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query("UPDATE node_quota_events SET dropped_at = $2 WHERE id = $1")
        .bind(id)
        .bind(at)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn set_gave(db: &mut impl Db, id: i64, gave: bool) -> StoreResult<()> {
    sqlx::query("UPDATE node_quota_events SET gave_fallback = $2 WHERE id = $1")
        .bind(id)
        .bind(gave)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn wait_lift(db: &mut impl Db, id: i64, at: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE node_quota_events SET lift_wait_at = $2 WHERE id = $1 AND lift_wait_at IS NULL",
    )
    .bind(id)
    .bind(at)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn mark_lifted(
    db: &mut impl Db,
    ids: &[i64],
    at: DateTime<Utc>,
    reason: &str,
    admin: Option<AdminId>,
) -> StoreResult<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    Ok(sqlx::query(
        "UPDATE node_quota_events SET lifted_at = $2, lift_reason = $3, lifted_by = $4 \
         WHERE id = ANY($1) AND lifted_at IS NULL",
    )
    .bind(ids)
    .bind(at)
    .bind(reason)
    .bind(admin.map(|a| a.0))
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub async fn due_lifts(
    db: &mut impl Db,
    now: DateTime<Utc>,
    everything: bool,
) -> StoreResult<Vec<(i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT id, reason FROM ( \
             SELECT e.id, e.lift_wait_at, CASE \
                 WHEN $2 THEN 'off' \
                 WHEN e.window_end <= $1 THEN 'window' \
                 WHEN r.deleted_at IS NOT NULL OR NOT r.enabled OR r.cut_squad IS DISTINCT FROM e.cut_squad \
                      OR r.fallback_squad IS DISTINCT FROM e.fallback_squad THEN 'rule' \
                 WHEN c.free OR c.total_bytes - c.base_bytes < c.limit_bytes + c.extra_bytes \
                      THEN CASE WHEN c.base_bytes > e.base_bytes THEN 'renewal' ELSE 'topup' END \
             END AS reason \
             FROM node_quota_events e JOIN node_quota_rules r ON r.id = e.rule_id \
             LEFT JOIN node_quota_counters c ON c.rule_id = e.rule_id AND c.subscription_id = e.subscription_id \
             WHERE e.cut_started_at IS NOT NULL AND e.lifted_at IS NULL) due \
         WHERE reason IS NOT NULL ORDER BY lift_wait_at NULLS FIRST, id LIMIT 5000",
    )
    .bind(now)
    .bind(everything)
    .fetch_all(db.conn())
    .await?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventItem {
    #[serde(flatten)]
    pub event: Event,
    pub client: Option<ClientPerson>,
    pub tariff: Option<String>,
    pub title: String,
}

#[derive(sqlx::FromRow)]
struct EventRowWithNames {
    #[sqlx(flatten)]
    row: EventRow,
    tariff: Option<String>,
    title: String,
}

pub async fn events(
    db: &mut impl Db,
    filter: ExceedFilter,
    client: Option<ClientId>,
    now: DateTime<Utc>,
    page: PageRequest,
) -> StoreResult<Page<EventItem>> {
    let found: Vec<EventRowWithNames> = sqlx::query_as(&format!(
        "SELECT {EVENT_COLUMNS}, t.name AS tariff, r.title FROM node_quota_events e \
         JOIN node_quota_rules r ON r.id = e.rule_id \
         LEFT JOIN subscriptions s ON s.id = e.subscription_id LEFT JOIN tariffs t ON t.id = s.tariff_id \
         WHERE ($1::bigint IS NULL OR e.client_id = $1) \
           AND ($2 = ((e.cut_started_at IS NOT NULL AND e.lifted_at IS NULL) \
                      OR (e.window_end > $3 AND e.lifted_at IS NULL))) \
           AND ($4::bigint IS NULL OR e.id < $4) \
         ORDER BY e.id DESC LIMIT $5"
    ))
    .bind(client.map(|c| c.0))
    .bind(filter == ExceedFilter::Current)
    .bind(now)
    .bind(page.after)
    .bind(page.fetch_limit())
    .fetch_all(db.conn())
    .await?;
    let mut items = Vec::with_capacity(found.len());
    for found in found {
        items.push(EventItem {
            event: Event::try_from(found.row)?,
            client: None,
            tariff: found.tariff,
            title: found.title,
        });
    }
    let mut page = Page::from_overfetch(items, page, |i| i.event.id);
    let ids: Vec<ClientId> = page.items.iter().map(|i| i.event.client_id).collect();
    let people = db.clients().people(&ids).await?;
    for item in &mut page.items {
        item.client = people.get(&item.event.client_id).cloned();
    }
    Ok(page)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ClientQuota {
    pub rule_id: i64,
    pub title: String,
    pub subscription_id: i64,
    pub period: String,
    pub used_bytes: i64,
    pub limit_bytes: i64,
    pub extra_bytes: i64,
    pub window_end: DateTime<Utc>,
    pub free: bool,
    pub event_id: Option<i64>,
    pub cut_at: Option<DateTime<Utc>>,
}

pub async fn client_quotas(
    db: &mut impl Db,
    client: ClientId,
    now: DateTime<Utc>,
) -> StoreResult<Vec<ClientQuota>> {
    Ok(sqlx::query_as(
        "SELECT r.id AS rule_id, r.title, s.id AS subscription_id, r.period, \
                GREATEST(c.total_bytes - c.base_bytes, 0) AS used_bytes, c.limit_bytes, c.extra_bytes, c.window_end, \
                c.free, e.id AS event_id, e.cut_at \
         FROM node_quota_counters c JOIN node_quota_rules r ON r.id = c.rule_id \
         JOIN subscriptions s ON s.id = c.subscription_id \
         LEFT JOIN LATERAL (SELECT id, cut_at FROM node_quota_events e WHERE e.rule_id = c.rule_id \
             AND e.subscription_id = c.subscription_id AND e.cut_started_at IS NOT NULL AND e.lifted_at IS NULL \
             ORDER BY e.id DESC LIMIT 1) e ON true \
         WHERE s.client_id = $1 AND s.ended_at IS NULL AND r.deleted_at IS NULL AND r.enabled AND c.window_end > $2 \
           AND (cardinality(r.tariff_ids) = 0 OR s.tariff_id = ANY(r.tariff_ids)) \
           AND (r.audience = 'all' OR (r.audience = 'trial') = (s.kind = 'trial')) \
           AND (r.traffic = 'any' OR (r.traffic = 'unlimited') = (COALESCE(s.traffic_limit_bytes, 0) <= 0)) \
           AND (r.devices_min IS NULL OR s.hwid_limit >= r.devices_min) \
         ORDER BY s.id, r.id",
    )
    .bind(client.0)
    .bind(now)
    .fetch_all(db.conn())
    .await?)
}
