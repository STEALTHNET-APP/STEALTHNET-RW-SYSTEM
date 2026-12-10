pub mod guard;
mod routes;
pub mod store;
#[cfg(test)]
mod tests;

use crate::context::{
    AddressOrder, BlockNode, Lifted, ModuleContext, NodesReply, SuspendCause, Suspended,
};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Duration, Utc};
use guard::Range;
use sn_domain::ids::SubscriptionId;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use store::{Ban, Block, Mark, Notice, Pending};
use uuid::Uuid;

pub const NODES_TASK: &str = "nodes";
pub const DEVICES_TASK: &str = "devices";
pub const SWEEP_TASK: &str = "sweep";
pub const PAGE_PATH: &str = "/admin/clients/blocks";
pub const BLOCKS_MAX: i64 = 1_000;
pub const BANS_MAX: i64 = 500;
pub const HOURS_MAX: i64 = 8_760;
pub const REASON_MAX: usize = 300;
pub const PROTECTED_MAX: usize = 200;
pub const TRIES_MAX: i32 = 5;
pub const ADMIN_DAYS: i64 = 30;
pub const HISTORY_DAYS: i64 = 14;
pub const ALERT_HOURS: i64 = 24;
const ORDER_SIZE: usize = 200;
const RESEND_MINUTES: i64 = 10;
const KEEP_LIFTED_DAYS: i64 = 14;
const FORGET_NODE_HOURS: i64 = 24;
const CHECK_HOURS: i64 = 1;
const AGAIN_MINUTES: i64 = 5;
const CHECKS_PER_RUN: i64 = 20;
const FAILURES_MAX: usize = 3;
const ACTIONS_PER_RUN: i64 = 500;

pub const NOTIFY: &str = "notify";
pub const UNLINK: &str = "unlink";
pub const DISABLE: &str = "disable";
pub const ACTIONS: [&str; 3] = [NOTIFY, UNLINK, DISABLE];

pub fn action_title(action: &str) -> &'static str {
    match action {
        UNLINK => "отвязать устройство",
        DISABLE => "выключить подписку",
        _ => "только сообщить",
    }
}

pub const NEW: &str = "new";
pub const DONE: &str = "done";
pub const OFF: &str = "off";
pub const LIFTED: &str = "lifted";
pub const FAILED: &str = "failed";

fn invalid(message: impl Into<String>) -> ModuleError {
    ModuleError::Invalid(message.into())
}

fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|piece| !piece.is_empty())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub protected: Vec<Range>,
}

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, ModuleError> {
        let text = config.text("protected").unwrap_or_default();
        let mut protected = Vec::new();
        for piece in pieces(text) {
            protected.push(Range::parse(piece).ok_or_else(|| {
                invalid(format!(
                    "«Не блокировать»: «{piece}» — не IP-адрес и не подсеть"
                ))
            })?);
        }
        if protected.len() > PROTECTED_MAX {
            return Err(invalid(format!(
                "«Не блокировать»: не больше {PROTECTED_MAX} адресов"
            )));
        }
        Ok(Settings { protected })
    }

    pub fn of(ctx: &ModuleContext) -> Settings {
        let config = ctx.core.module_config(ModuleId::Blocks);
        Settings {
            protected: config
                .text("protected")
                .map(|text| pieces(text).filter_map(Range::parse).collect())
                .unwrap_or_default(),
        }
    }
}

type Payload = (Vec<String>, Vec<AddressOrder>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub sent: usize,
    pub failed: usize,
}

fn waiting<'a>(
    lifted: &'a [Block],
    mark: &'a Mark,
    touched: Option<i64>,
) -> impl Iterator<Item = &'a Block> {
    lifted.iter().filter(move |block| {
        block.covers(mark.node_uuid)
            && (touched == Some(block.id) || block.lifted_at.is_some_and(|at| at >= mark.synced_at))
    })
}

struct Plan<'a> {
    lifts: Vec<String>,
    orders: Vec<AddressOrder>,
    node: &'a BlockNode,
}

fn plan<'a>(
    node: &'a BlockNode,
    live: &[Block],
    lifted: &[Block],
    mark: Option<&Mark>,
    touched: Option<i64>,
    now: DateTime<Utc>,
) -> Option<Plan<'a>> {
    let here: Vec<&Block> = live
        .iter()
        .filter(|block| block.covers(node.uuid))
        .collect();
    let orders: Vec<AddressOrder> = here
        .iter()
        .filter_map(|block| {
            Some(AddressOrder {
                address: block.address.clone(),
                seconds: block.seconds_left(now)?,
            })
        })
        .collect();
    let blocked: HashSet<&str> = orders.iter().map(|o| o.address.as_str()).collect();
    let lifts: BTreeSet<String> = mark
        .map(|mark| {
            waiting(lifted, mark, touched)
                .filter(|block| {
                    !blocked.contains(block.address.as_str())
                        || block.lifted_at > Some(mark.synced_at)
                })
                .map(|block| block.address.clone())
                .collect()
        })
        .unwrap_or_default();
    let due = match mark {
        None => !orders.is_empty(),
        Some(mark) => {
            !lifts.is_empty()
                || (!orders.is_empty()
                    && (mark.epoch != node.epoch
                        || node.started_at.is_some_and(|at| at > mark.synced_at)
                        || now - mark.synced_at >= Duration::minutes(RESEND_MINUTES)
                        || here.iter().any(|block| {
                            touched == Some(block.id) || block.created_at >= mark.synced_at
                        })))
        }
    };
    due.then(|| Plan {
        lifts: lifts.into_iter().collect(),
        orders,
        node,
    })
}

async fn push(
    ctx: &ModuleContext,
    nodes: &[Uuid],
    lifts: &[String],
    orders: &[AddressOrder],
) -> Result<NodesReply, ModuleError> {
    for part in lifts.chunks(ORDER_SIZE) {
        let reply = ctx
            .core
            .unblock_addresses_on(nodes.to_vec(), part.to_vec())
            .await?;
        if reply != NodesReply::Sent {
            return Ok(reply);
        }
    }
    for part in orders.chunks(ORDER_SIZE) {
        let reply = ctx
            .core
            .block_addresses(nodes.to_vec(), part.to_vec())
            .await?;
        if reply != NodesReply::Sent {
            return Ok(reply);
        }
    }
    Ok(NodesReply::Sent)
}

pub async fn sync(
    ctx: &ModuleContext,
    now: DateTime<Utc>,
    touched: Option<i64>,
) -> Result<SyncReport, ModuleError> {
    let (live, lifted, marks) = {
        let mut conn = ctx.store.conn().await?;
        store::expire(&mut conn, now).await?;
        (
            store::live(&mut conn, now).await?,
            store::lifted_by_hand(&mut conn, now).await?,
            store::marks(&mut conn).await?,
        )
    };
    let mut report = SyncReport::default();
    let idle = live.is_empty()
        && !marks
            .values()
            .any(|mark| waiting(&lifted, mark, touched).next().is_some());
    if idle || ctx.core.paused() {
        return Ok(report);
    }
    let nodes = ctx.core.block_nodes().await?;
    forget_gone(ctx, &marks, &nodes).await?;
    let mut groups: BTreeMap<Payload, Vec<(Uuid, String)>> = BTreeMap::new();
    for node in nodes.iter().filter(|node| node.ready()) {
        let mark = marks.get(&node.uuid);
        if let Some(plan) = plan(node, &live, &lifted, mark, touched, now) {
            groups
                .entry((plan.lifts, plan.orders))
                .or_default()
                .push((plan.node.uuid, plan.node.epoch.clone()));
        }
    }
    let mut broken = None;
    for ((lifts, orders), members) in groups {
        let uuids: Vec<Uuid> = members.iter().map(|(uuid, _)| *uuid).collect();
        match push(ctx, &uuids, &lifts, &orders).await {
            Ok(NodesReply::Sent) => {
                let mut conn = ctx.store.conn().await?;
                store::set_marks(&mut conn, &members, now).await?;
                report.sent += members.len();
            }
            Ok(NodesReply::NoNodes | NodesReply::Unsupported) => report.failed += members.len(),
            Err(err) => {
                report.failed += members.len();
                let unsure: Vec<(Uuid, String)> = members
                    .into_iter()
                    .filter(|(uuid, _)| !marks.contains_key(uuid))
                    .collect();
                let mut conn = ctx.store.conn().await?;
                store::set_marks(&mut conn, &unsure, now - Duration::minutes(RESEND_MINUTES))
                    .await?;
                broken = Some(err);
            }
        }
    }
    match broken {
        Some(err) => Err(err),
        None => Ok(report),
    }
}

async fn forget_gone(
    ctx: &ModuleContext,
    marks: &HashMap<Uuid, Mark>,
    nodes: &[BlockNode],
) -> Result<(), ModuleError> {
    let known: HashSet<Uuid> = nodes.iter().map(|node| node.uuid).collect();
    let gone: Vec<Uuid> = marks
        .keys()
        .copied()
        .filter(|uuid| !known.contains(uuid))
        .collect();
    if gone.is_empty() {
        return Ok(());
    }
    let mut conn = ctx.store.conn().await?;
    store::drop_marks(&mut conn, &gone).await?;
    Ok(())
}

pub async fn release(ctx: &ModuleContext, now: DateTime<Utc>) -> Result<(), ModuleError> {
    let (marks, addresses) = {
        let mut conn = ctx.store.conn().await?;
        let all = store::marks(&mut conn).await?;
        let stale: Vec<Uuid> = all
            .values()
            .filter(|mark| now - mark.synced_at >= Duration::hours(FORGET_NODE_HOURS))
            .map(|mark| mark.node_uuid)
            .collect();
        store::drop_marks(&mut conn, &stale).await?;
        let marks: HashMap<Uuid, Mark> = all
            .into_iter()
            .filter(|(uuid, _)| !stale.contains(uuid))
            .collect();
        if marks.is_empty() {
            return Ok(());
        }
        let mut addresses: BTreeSet<String> = BTreeSet::new();
        for block in store::live(&mut conn, now).await? {
            addresses.insert(block.address);
        }
        for block in store::lifted_by_hand(&mut conn, now).await? {
            addresses.insert(block.address);
        }
        (marks, addresses.into_iter().collect::<Vec<String>>())
    };
    let nodes = ctx.core.block_nodes().await?;
    forget_gone(ctx, &marks, &nodes).await?;
    let ready: Vec<Uuid> = nodes
        .iter()
        .filter(|node| node.ready() && marks.contains_key(&node.uuid))
        .map(|node| node.uuid)
        .collect();
    if !ready.is_empty() && push(ctx, &ready, &addresses, &[]).await? == NodesReply::Sent {
        let mut conn = ctx.store.conn().await?;
        store::drop_marks(&mut conn, &ready).await?;
    }
    Ok(())
}

pub async fn check(
    ctx: &ModuleContext,
    ban: &Ban,
    now: DateTime<Utc>,
    quiet: bool,
) -> Result<u64, ModuleError> {
    let found = ctx.core.device_holders(&ban.hwid).await?;
    let users: Vec<i64> = found.iter().map(|holder| holder.remna_user.0).collect();
    let seen: Vec<(i64, DateTime<Utc>)> = found
        .iter()
        .map(|holder| (holder.remna_user.0, holder.at))
        .collect();
    let mut tx = ctx.store.begin().await?;
    let fresh = store::record_hits(&mut tx, ban.id, &seen, now, quiet).await?;
    store::mark_present(&mut tx, ban.id, &users).await?;
    store::retry_failed(&mut tx, ban.id).await?;
    if let Some(title) = found
        .iter()
        .map(|holder| &holder.title)
        .find(|t| !t.is_empty())
    {
        store::set_title(&mut tx, ban.id, title).await?;
    }
    store::mark_checked(&mut tx, ban.id, now).await?;
    tx.commit().await?;
    Ok(fresh)
}

pub async fn devices(ctx: &ModuleContext, now: DateTime<Utc>) -> Result<(), ModuleError> {
    if ctx.core.paused() {
        return Ok(());
    }
    let bans = {
        let mut conn = ctx.store.conn().await?;
        store::bans_to_check(
            &mut conn,
            now - Duration::hours(CHECK_HOURS),
            CHECKS_PER_RUN,
        )
        .await?
    };
    let mut failures = 0;
    for ban in &bans {
        if let Err(err) = check(ctx, ban, now, false).await {
            tracing::warn!(ban = ban.id, error = %err, "блокировки: устройство проверить не удалось");
            let mut conn = ctx.store.conn().await?;
            let again = now - Duration::hours(CHECK_HOURS) + Duration::minutes(AGAIN_MINUTES);
            store::mark_checked(&mut conn, ban.id, again).await?;
            failures += 1;
            if failures >= FAILURES_MAX {
                break;
            }
        }
    }
    act(ctx, ACTIONS_PER_RUN).await
}

pub async fn act(ctx: &ModuleContext, limit: i64) -> Result<(), ModuleError> {
    if ctx.core.paused() {
        return Ok(());
    }
    let pending = {
        let mut conn = ctx.store.conn().await?;
        store::pending(&mut conn, limit).await?
    };
    let mut failures = 0;
    for hit in &pending {
        match apply(ctx, hit).await {
            Ok((state, note, present)) => {
                let mut conn = ctx.store.conn().await?;
                store::set_state(&mut conn, hit.id, state, note.as_deref(), present).await?;
            }
            Err(err) => {
                tracing::warn!(hit = hit.id, error = %err, "блокировки: с устройством ничего сделать не удалось");
                let mut conn = ctx.store.conn().await?;
                if hit.tries + 1 >= TRIES_MAX {
                    store::set_state(&mut conn, hit.id, FAILED, Some(&err.to_string()), None)
                        .await?;
                } else {
                    store::mark_tried(&mut conn, hit.id, &err.to_string()).await?;
                }
                failures += 1;
                if failures >= FAILURES_MAX {
                    break;
                }
            }
        }
    }
    Ok(())
}

async fn apply(
    ctx: &ModuleContext,
    hit: &Pending,
) -> Result<(&'static str, Option<String>, Option<bool>), ModuleError> {
    let subscription = SubscriptionId(hit.subscription_id);
    match hit.action.as_str() {
        UNLINK => {
            ctx.core.unlink_device(subscription, &hit.hwid).await?;
            Ok((DONE, None, Some(false)))
        }
        DISABLE => match ctx
            .core
            .suspend_subscription(subscription, SuspendCause::Device)
            .await?
        {
            Suspended::Applied => Ok((OFF, None, None)),
            Suspended::AlreadyOff if hit.tries > 0 => Ok((OFF, None, None)),
            Suspended::AlreadyOff => Ok((DONE, Some("подписка уже была выключена".into()), None)),
            Suspended::Skipped(reason) => Ok((DONE, Some(reason), None)),
        },
        _ => Ok((DONE, None, None)),
    }
}

pub async fn give_back(ctx: &ModuleContext, everything: bool) -> Result<(), ModuleError> {
    let found = {
        let mut conn = ctx.store.conn().await?;
        store::to_give_back(&mut conn, everything).await?
    };
    let mut failures = 0;
    for hit in found {
        let outcome = ctx
            .core
            .resume_subscription(SubscriptionId(hit.subscription_id), SuspendCause::Device)
            .await;
        let note = match outcome {
            Ok(Lifted::Restored) => None,
            Ok(Lifted::Changed(note)) => Some(note),
            Ok(Lifted::Blocked) => Some("клиент заблокирован".to_string()),
            Ok(Lifted::Ended) => Some("подписка закончилась".to_string()),
            Err(err) => {
                tracing::warn!(hit = hit.id, error = %err, "блокировки: подписка пока не включена");
                let mut conn = ctx.store.conn().await?;
                store::mark_tried(&mut conn, hit.id, &err.to_string()).await?;
                failures += 1;
                if failures >= FAILURES_MAX {
                    break;
                }
                continue;
            }
        };
        let again = !everything && !hit.removed && hit.action == UNLINK && hit.present;
        let mut conn = ctx.store.conn().await?;
        store::set_state(
            &mut conn,
            hit.id,
            if again { NEW } else { LIFTED },
            note.as_deref(),
            None,
        )
        .await?;
    }
    Ok(())
}

pub async fn sweep(
    ctx: &ModuleContext,
    now: DateTime<Utc>,
    enabled: bool,
) -> Result<(), ModuleError> {
    {
        let mut conn = ctx.store.conn().await?;
        store::expire(&mut conn, now).await?;
        store::prune_blocks(&mut conn, now - Duration::days(KEEP_LIFTED_DAYS)).await?;
    }
    if ctx.core.paused() {
        return Ok(());
    }
    give_back(ctx, !enabled).await?;
    {
        let mut conn = ctx.store.conn().await?;
        store::forget_removed(&mut conn).await?;
    }
    if enabled {
        return Ok(());
    }
    release(ctx, now).await
}

pub fn outcome_text(notice: &Notice) -> String {
    let why = notice.note.as_deref().unwrap_or_default();
    match (notice.action.as_str(), notice.state.as_str()) {
        (UNLINK, FAILED) => format!("Отвязать его не получилось: {why}"),
        (DISABLE, FAILED) => format!("Выключить подписку не получилось: {why}"),
        (UNLINK, _) if !notice.present => "Панель отвязала его".into(),
        (DISABLE, OFF) => "Панель выключила подписку".into(),
        (DISABLE, _) if !why.is_empty() => format!("Подписку панель не выключала: {why}"),
        _ => "Панель только сообщает, клиента не трогает".into(),
    }
}

pub struct BlocksModule;

#[async_trait]
impl Module for BlocksModule {
    fn id(&self) -> ModuleId {
        ModuleId::Blocks
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::text(
                "protected",
                "Не блокировать",
                "IP-адреса и подсети через запятую или с новой строки: ваш офис, сервер панели за CDN. Адреса своих нод, хостов и администраторов панель не даёт заблокировать и без этого списка",
            )
            .optional()
            .large(),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        Settings::parse(config).map(|_| ())
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        [NODES_TASK, DEVICES_TASK]
            .into_iter()
            .map(|name| ScheduledTask {
                name,
                every: std::time::Duration::from_secs(60),
            })
            .collect()
    }

    fn cleanup_tasks(&self) -> Vec<ScheduledTask> {
        vec![ScheduledTask {
            name: SWEEP_TASK,
            every: std::time::Duration::from_secs(120),
        }]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        let now = ctx.core.now();
        match task {
            NODES_TASK => sync(ctx, now, None).await.map(|_| ()),
            DEVICES_TASK => devices(ctx, now).await,
            SWEEP_TASK => {
                let enabled = {
                    let mut conn = ctx.store.conn().await?;
                    super::enabled_in_base(&mut conn, ModuleId::Blocks).await?
                };
                sweep(ctx, now, enabled).await
            }
            other => Err(invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
