use super::guard::{self, Refusal};
use super::store::{self, Block, Hit, NewBan, NewBlock, Sources};
use super::{
    ACTIONS, ADMIN_DAYS, BANS_MAX, BLOCKS_MAX, HISTORY_DAYS, HOURS_MAX, NOTIFY, REASON_MAX,
    Settings, act, action_title, check, give_back, sync,
};
use crate::catalog::antishare;
use crate::catalog::web::{Admin, ClientAddr, WebError, address_network};
use crate::context::{AlertSwitch, BlockNode, ClientDevice, ModuleContext};
use crate::error::ModuleError;
use crate::ip_networks::NetworkKind;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::alerts::AlertKind;
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, ClientPerson, Db};
use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use uuid::Uuid;

const PEOPLE_SHOWN: i64 = 5;
const HWID_MAX: usize = 256;
const ACTIONS_AT_ONCE: i64 = 10;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/addresses", get(addresses).post(block))
        .route("/addresses/check", post(check_address))
        .route("/addresses/{id}/lift", post(lift))
        .route("/nodes", get(nodes))
        .route("/devices", get(devices).post(add_device))
        .route("/devices/check", post(check_device))
        .route("/devices/of/{client}", get(devices_of))
        .route("/devices/{id}", put(change_device))
        .route("/devices/{id}/remove", post(remove_device))
        .route("/alert", put(save_alert))
        .with_state(ctx)
}

fn audit(admin: &Admin, action: &str, details: serde_json::Value) -> AuditEntry {
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0.admin_id.0),
        action: action.to_string(),
        entity_kind: None,
        entity_id: None,
        details,
        ip: None,
    }
}

fn sees_addresses(admin: &Admin) -> Result<(), WebError> {
    admin.require_client_module()?;
    if admin.0.api_key.is_some() {
        return Err(WebError::new(
            StatusCode::FORBIDDEN,
            "blocks.admins_only",
            "Адреса видит только администратор в админке, ключам API они недоступны",
        ));
    }
    Ok(())
}

fn changes(admin: &Admin) -> Result<(), WebError> {
    admin.require_client_module()?;
    admin.require(Permission::ClientsWrite)
}

fn changes_addresses(admin: &Admin) -> Result<(), WebError> {
    sees_addresses(admin)?;
    admin.require(Permission::ClientsWrite)
}

fn sources(ctx: &ModuleContext) -> Sources {
    Sources {
        history: ctx.core.module_enabled(ModuleId::Antishare),
        torrents: ctx.core.module_enabled(ModuleId::Torrents),
    }
}

fn short(hwid: &str) -> String {
    let chars: Vec<char> = hwid.chars().collect();
    if chars.len() <= 10 {
        return hwid.to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

fn reason(raw: &str) -> Result<String, WebError> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > REASON_MAX {
        return Err(WebError::rejected(
            "blocks.reason",
            format!("Причина — не длиннее {REASON_MAX} символов"),
        ));
    }
    Ok(text)
}

#[derive(Serialize)]
struct BlockView {
    id: i64,
    address: String,
    reason: String,
    by: Option<String>,
    created_at: DateTime<Utc>,
    until: Option<DateTime<Utc>>,
    nodes: Option<Vec<Uuid>>,
    clients: Option<i64>,
}

#[derive(Serialize)]
struct SourcesView {
    history: bool,
    torrents: bool,
    covered: i64,
}

async fn covered_days(
    ctx: &ModuleContext,
    db: &mut impl Db,
    now: DateTime<Utc>,
) -> Result<i64, WebError> {
    let state = antishare::store::round_state(db).await?;
    let working = state.problem.is_none()
        && state
            .finished_at
            .is_some_and(|at| now - at < Duration::days(1));
    let Some(since) = state.since.filter(|_| working) else {
        return Ok(0);
    };
    let config = ctx.core.module_config(ModuleId::Antishare);
    let keep = antishare::Settings::from_config(&config).keep;
    Ok((now - since).min(keep).num_days().clamp(0, HISTORY_DAYS))
}

async fn sources_view(
    ctx: &ModuleContext,
    db: &mut impl Db,
    sources: Sources,
    now: DateTime<Utc>,
) -> Result<SourcesView, WebError> {
    let covered = if sources.history {
        covered_days(ctx, db, now).await?
    } else {
        0
    };
    Ok(SourcesView {
        history: sources.history,
        torrents: sources.torrents,
        covered,
    })
}

#[derive(Serialize)]
struct AddressesView {
    items: Vec<BlockView>,
    sources: SourcesView,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent: Option<bool>,
}

async fn addresses_of(ctx: &ModuleContext) -> Result<AddressesView, WebError> {
    let now = ctx.core.now();
    let sources = sources(ctx);
    let mut conn = ctx.store.conn().await?;
    let live = store::live(&mut conn, now).await?;
    let known: Vec<String> = live.iter().map(|block| block.address.clone()).collect();
    let counts = store::affected(
        &mut conn,
        &known,
        now - Duration::days(HISTORY_DAYS),
        sources,
    )
    .await?;
    let shown = sources_view(ctx, &mut conn, sources, now).await?;
    let items = live
        .into_iter()
        .map(|block: Block| BlockView {
            clients: sources
                .any()
                .then(|| counts.get(&block.address).copied().unwrap_or(0)),
            id: block.id,
            address: block.address,
            reason: block.reason,
            by: block.admin,
            created_at: block.created_at,
            until: block.until,
            nodes: block.nodes,
        })
        .collect();
    Ok(AddressesView {
        items,
        sources: shown,
        sent: None,
    })
}

async fn addresses(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<AddressesView>, WebError> {
    sees_addresses(&admin)?;
    Ok(Json(addresses_of(&ctx).await?))
}

#[derive(Serialize)]
struct NodeView {
    #[serde(flatten)]
    node: BlockNode,
    synced_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct NodesView {
    supported: bool,
    nodes: Vec<NodeView>,
}

async fn nodes(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<NodesView>, WebError> {
    sees_addresses(&admin)?;
    if !ctx.core.plugins_supported().await? {
        return Ok(Json(NodesView {
            supported: false,
            nodes: Vec::new(),
        }));
    }
    let found = ctx.core.block_nodes().await?;
    let mut conn = ctx.store.conn().await?;
    let marks = store::marks(&mut conn).await?;
    Ok(Json(NodesView {
        supported: true,
        nodes: found
            .into_iter()
            .map(|node| NodeView {
                synced_at: marks.get(&node.uuid).map(|mark| mark.synced_at),
                node,
            })
            .collect(),
    }))
}

#[derive(Deserialize)]
struct CheckBody {
    address: String,
}

#[derive(Serialize)]
struct PersonView {
    client_id: i64,
    client: Option<ClientPerson>,
    seen_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct CheckView {
    address: Option<String>,
    refusal: Option<String>,
    kind: NetworkKind,
    clients: i64,
    people: Vec<PersonView>,
    sources: SourcesView,
    days: i64,
}

async fn refused(
    ctx: &ModuleContext,
    ip: IpAddr,
    yours: Option<IpAddr>,
    now: DateTime<Utc>,
) -> Result<Option<Refusal>, WebError> {
    {
        let mut conn = ctx.store.conn().await?;
        let text = ip.to_string();
        if !store::blocked_among(&mut conn, std::slice::from_ref(&text), now)
            .await?
            .is_empty()
        {
            return Ok(Some(Refusal::Already));
        }
    }
    let own = ctx.core.own_places().await?;
    if let Some(found) = guard::refusal(ip, &Settings::of(ctx), &own, yours) {
        return Ok(Some(found));
    }
    let mut conn = ctx.store.conn().await?;
    Ok(store::admin_network(
        &mut conn,
        &address_network(ip),
        now - Duration::days(ADMIN_DAYS),
    )
    .await?
    .then_some(Refusal::Admin))
}

async fn check_address(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    ClientAddr(yours): ClientAddr,
    Json(body): Json<CheckBody>,
) -> Result<Json<CheckView>, WebError> {
    changes_addresses(&admin)?;
    let now = ctx.core.now();
    let sources = sources(&ctx);
    let (ip, refusal) = match guard::parse(&body.address) {
        Ok(ip) => (Some(ip), refused(&ctx, ip, yours, now).await?),
        Err(refusal) => (None, Some(refusal)),
    };
    let kind = match ip.filter(|_| refusal.is_none()) {
        Some(ip) => ctx
            .core
            .ip_networks(&[ip])
            .await?
            .first()
            .map(|network| network.kind)
            .unwrap_or_default(),
        None => NetworkKind::default(),
    };
    let mut conn = ctx.store.conn().await?;
    let seen = match ip.filter(|_| refusal.is_none()) {
        Some(ip) => {
            store::seen_on(
                &mut conn,
                &ip.to_string(),
                now - Duration::days(HISTORY_DAYS),
                sources,
                PEOPLE_SHOWN,
            )
            .await?
        }
        None => Vec::new(),
    };
    let ids: Vec<i64> = seen.iter().map(|row| row.client_id).collect();
    let people = store::people(&mut conn, &ids).await?;
    let sources = sources_view(&ctx, &mut conn, sources, now).await?;
    Ok(Json(CheckView {
        address: ip.map(|ip| ip.to_string()),
        refusal: refusal.map(|refusal| refusal.text()),
        kind,
        clients: seen.first().map_or(0, |row| row.total),
        people: seen
            .into_iter()
            .map(|row| PersonView {
                client_id: row.client_id,
                client: people.get(&ClientId(row.client_id)).cloned(),
                seen_at: row.seen_at,
            })
            .collect(),
        sources,
        days: HISTORY_DAYS,
    }))
}

#[derive(Deserialize)]
struct BlockBody {
    address: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    hours: Option<i64>,
    #[serde(default)]
    nodes: Option<Vec<Uuid>>,
}

async fn chosen_nodes(
    ctx: &ModuleContext,
    nodes: Option<Vec<Uuid>>,
) -> Result<Option<Vec<Uuid>>, WebError> {
    let Some(nodes) = nodes else {
        return Ok(None);
    };
    let nodes: BTreeSet<Uuid> = nodes.into_iter().collect();
    if nodes.is_empty() {
        return Err(WebError::rejected(
            "blocks.nodes",
            "Выберите хотя бы одну ноду",
        ));
    }
    let known = ctx.core.block_nodes().await?;
    if !nodes
        .iter()
        .all(|uuid| known.iter().any(|node| node.uuid == *uuid))
    {
        return Err(WebError::rejected(
            "blocks.nodes",
            "Одной из нод больше нет в Remnawave. Обновите страницу",
        ));
    }
    Ok(Some(nodes.into_iter().collect()))
}

async fn block(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    ClientAddr(yours): ClientAddr,
    Json(body): Json<BlockBody>,
) -> Result<Json<AddressesView>, WebError> {
    changes_addresses(&admin)?;
    let now = ctx.core.now();
    let reason = reason(&body.reason)?;
    if body
        .hours
        .is_some_and(|hours| !(1..=HOURS_MAX).contains(&hours))
    {
        return Err(WebError::rejected(
            "blocks.hours",
            "Срок — от часа до года или без срока",
        ));
    }
    let deny = |refusal: Refusal| WebError::rejected("blocks.refused", refusal.text());
    let ip = guard::parse(&body.address).map_err(deny)?;
    if !ctx.core.plugins_supported().await? {
        return Err(WebError::new(
            StatusCode::CONFLICT,
            "blocks.unsupported",
            "Эта Remnawave не умеет блокировать адреса: нужна версия 2.7.0 или новее",
        ));
    }
    if let Some(refusal) = refused(&ctx, ip, yours, now).await? {
        return Err(deny(refusal));
    }
    let nodes = chosen_nodes(&ctx, body.nodes).await?;
    let mut tx = ctx.store.begin().await?;
    store::expire(&mut tx, now).await?;
    if store::count_live(&mut tx).await? >= BLOCKS_MAX {
        return Err(WebError::rejected(
            "blocks.full",
            format!("В списке уже {BLOCKS_MAX} адресов. Снимите ненужные блокировки"),
        ));
    }
    let added = store::add_block(
        &mut tx,
        &NewBlock {
            address: &ip.to_string(),
            reason: &reason,
            admin: admin.0.admin_id,
            nodes: nodes.as_deref(),
            until: body.hours.map(|hours| now + Duration::hours(hours)),
        },
        now,
    )
    .await?;
    let Some(id) = added else {
        return Err(deny(Refusal::Already));
    };
    tx.audit()
        .record(&audit(
            &admin,
            "blocks.address_added",
            serde_json::json!({
                "block": id,
                "hours": body.hours,
                "nodes": nodes.as_ref().map(Vec::len),
            }),
        ))
        .await?;
    tx.commit().await?;
    delivered(&ctx, id, now).await
}

async fn delivered(
    ctx: &ModuleContext,
    id: i64,
    now: DateTime<Utc>,
) -> Result<Json<AddressesView>, WebError> {
    let sent = !ctx.core.paused() && deliver(ctx, id, now).await;
    let mut view = addresses_of(ctx).await?;
    view.sent = Some(sent);
    Ok(Json(view))
}

async fn deliver(ctx: &ModuleContext, id: i64, now: DateTime<Utc>) -> bool {
    match sync(ctx, now, Some(id)).await {
        Ok(report) => report.failed == 0,
        Err(err) => {
            tracing::warn!(error = %err, "блокировки: ноды пока не получили изменений");
            false
        }
    }
}

async fn lift(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<AddressesView>, WebError> {
    changes_addresses(&admin)?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let found = store::block(&mut tx, id).await?;
    if !store::lift(&mut tx, id, now).await? {
        return Err(WebError::rejected(
            "blocks.not_blocked",
            "Этот адрес уже не заблокирован",
        ));
    }
    if let Some(block) = found {
        crate::catalog::torrents::store::mark_unblocked(&mut tx, &[block.address], now).await?;
    }
    tx.audit()
        .record(&audit(
            &admin,
            "blocks.address_lifted",
            serde_json::json!({ "block": id }),
        ))
        .await?;
    tx.commit().await?;
    delivered(&ctx, id, now).await
}

#[derive(Serialize)]
struct HolderView {
    client_id: i64,
    client: Option<ClientPerson>,
    present: bool,
    state: String,
    times: i32,
    last_at: DateTime<Utc>,
    note: Option<String>,
}

#[derive(Serialize)]
struct DeviceView {
    id: i64,
    hwid: String,
    title: String,
    action: String,
    reason: String,
    by: Option<String>,
    created_at: DateTime<Utc>,
    checked_at: Option<DateTime<Utc>>,
    holders: Vec<HolderView>,
}

#[derive(Serialize)]
struct DevicesView {
    items: Vec<DeviceView>,
    alert: AlertSwitch,
}

async fn devices_view(ctx: &ModuleContext) -> Result<DevicesView, WebError> {
    let alert = ctx.core.alert_switch(AlertKind::Blocks).await?;
    let mut conn = ctx.store.conn().await?;
    let bans = store::bans(&mut conn).await?;
    let hits = store::hits(&mut conn).await?;
    let ids: BTreeSet<i64> = hits.iter().map(|hit| hit.client_id).collect();
    let people = store::people(&mut conn, &ids.into_iter().collect::<Vec<_>>()).await?;
    let mut holders: HashMap<i64, Vec<HolderView>> = HashMap::new();
    for hit in hits {
        let Hit {
            ban_id,
            client_id,
            present,
            state,
            times,
            last_at,
            note,
            ..
        } = hit;
        holders.entry(ban_id).or_default().push(HolderView {
            client_id,
            client: people.get(&ClientId(client_id)).cloned(),
            present,
            state,
            times,
            last_at,
            note,
        });
    }
    Ok(DevicesView {
        items: bans
            .into_iter()
            .map(|ban| DeviceView {
                holders: holders.remove(&ban.id).unwrap_or_default(),
                id: ban.id,
                hwid: ban.hwid,
                title: ban.title,
                action: ban.action,
                reason: ban.reason,
                by: ban.admin,
                created_at: ban.created_at,
                checked_at: ban.checked_at,
            })
            .collect(),
        alert,
    })
}

async fn devices(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<DevicesView>, WebError> {
    admin.require_client_module()?;
    Ok(Json(devices_view(&ctx).await?))
}

async fn devices_of(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client): Path<i64>,
) -> Result<Json<Vec<ClientDevice>>, WebError> {
    changes(&admin)?;
    Ok(Json(ctx.core.device_list(ClientId(client)).await?))
}

fn hwid(raw: &str) -> Result<&str, WebError> {
    let hwid = raw.trim();
    let plain = !hwid.is_empty()
        && hwid.chars().count() <= HWID_MAX
        && !hwid.chars().any(|c| c.is_control() || c.is_whitespace());
    plain
        .then_some(hwid)
        .ok_or_else(|| WebError::rejected("blocks.hwid", "Впишите HWID устройства целиком"))
}

fn action(raw: &str) -> Result<&str, WebError> {
    ACTIONS
        .contains(&raw)
        .then_some(raw)
        .ok_or_else(|| WebError::rejected("blocks.action", "Выберите, что делать с устройством"))
}

#[derive(Deserialize)]
struct HwidBody {
    hwid: String,
}

#[derive(Serialize)]
struct OwnerView {
    client_id: i64,
    client: Option<ClientPerson>,
}

#[derive(Serialize)]
struct DeviceCheckView {
    title: Option<String>,
    owners: Vec<OwnerView>,
    strangers: usize,
    listed: bool,
}

async fn check_device(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<HwidBody>,
) -> Result<Json<DeviceCheckView>, WebError> {
    changes(&admin)?;
    let hwid = hwid(&body.hwid)?;
    let found = ctx.core.device_holders(hwid).await?;
    let users: Vec<i64> = found.iter().map(|holder| holder.remna_user.0).collect();
    let mut conn = ctx.store.conn().await?;
    let holders = store::holders(&mut conn, &users).await?;
    let free = store::free_holders(&mut conn, &users).await?;
    let clients: BTreeSet<i64> = holders
        .iter()
        .map(|holder| holder.client_id)
        .chain(free.iter().copied())
        .collect();
    let ids: Vec<i64> = clients.into_iter().collect();
    let people = store::people(&mut conn, &ids).await?;
    Ok(Json(DeviceCheckView {
        title: found.first().map(|holder| holder.title.clone()),
        strangers: users.len().saturating_sub(holders.len() + free.len()),
        listed: store::ban_of(&mut conn, hwid).await?.is_some(),
        owners: ids
            .into_iter()
            .map(|id| OwnerView {
                client_id: id,
                client: people.get(&ClientId(id)).cloned(),
            })
            .collect(),
    }))
}

#[derive(Deserialize)]
struct DeviceBody {
    hwid: String,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    reason: String,
}

async fn add_device(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<DeviceBody>,
) -> Result<Json<DevicesView>, WebError> {
    changes(&admin)?;
    let now = ctx.core.now();
    let hwid = hwid(&body.hwid)?;
    let action = action(body.action.as_deref().unwrap_or(NOTIFY))?;
    let reason = reason(&body.reason)?;
    let mut tx = ctx.store.begin().await?;
    if store::count_bans(&mut tx).await? >= BANS_MAX {
        return Err(WebError::rejected(
            "blocks.full",
            format!("В списке уже {BANS_MAX} устройств. Уберите ненужные"),
        ));
    }
    let added = store::add_ban(
        &mut tx,
        &NewBan {
            hwid,
            title: "",
            action,
            reason: &reason,
            admin: admin.0.admin_id,
        },
        now,
    )
    .await?;
    let Some(id) = added else {
        return Err(WebError::rejected(
            "blocks.listed",
            "Это устройство уже в списке",
        ));
    };
    tx.audit()
        .record(&audit(
            &admin,
            "blocks.device_added",
            serde_json::json!({ "hwid": short(hwid), "action": action_title(action) }),
        ))
        .await?;
    tx.commit().await?;
    let ban = {
        let mut conn = ctx.store.conn().await?;
        store::ban(&mut conn, id).await?
    };
    if let Some(ban) = ban
        && let Err(err) = check(&ctx, &ban, now, true).await
    {
        tracing::warn!(ban = id, error = %err, "блокировки: новое устройство пока не проверено");
    }
    act(&ctx, ACTIONS_AT_ONCE).await?;
    Ok(Json(devices_view(&ctx).await?))
}

async fn known_ban(ctx: &ModuleContext, id: i64) -> Result<store::Ban, WebError> {
    let mut conn = ctx.store.conn().await?;
    store::ban(&mut conn, id)
        .await?
        .ok_or_else(|| ModuleError::NotFound("устройство").into())
}

#[derive(Deserialize)]
struct ActionBody {
    action: String,
}

async fn change_device(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<ActionBody>,
) -> Result<Json<DevicesView>, WebError> {
    changes(&admin)?;
    let wanted = action(&body.action)?;
    let ban = known_ban(&ctx, id).await?;
    if ban.action != wanted {
        let mut tx = ctx.store.begin().await?;
        store::set_action(&mut tx, id, wanted).await?;
        tx.audit()
            .record(&audit(
                &admin,
                "blocks.device_changed",
                serde_json::json!({
                    "hwid": short(&ban.hwid),
                    "from": { "action": action_title(&ban.action) },
                    "to": { "action": action_title(wanted) },
                }),
            ))
            .await?;
        tx.commit().await?;
        give_back(&ctx, false).await?;
        act(&ctx, ACTIONS_AT_ONCE).await?;
    }
    Ok(Json(devices_view(&ctx).await?))
}

async fn remove_device(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<DevicesView>, WebError> {
    changes(&admin)?;
    let ban = known_ban(&ctx, id).await?;
    let mut tx = ctx.store.begin().await?;
    if store::remove_ban(&mut tx, id, ctx.core.now()).await? {
        tx.audit()
            .record(&audit(
                &admin,
                "blocks.device_removed",
                serde_json::json!({ "hwid": short(&ban.hwid) }),
            ))
            .await?;
    }
    tx.commit().await?;
    give_back(&ctx, false).await?;
    Ok(Json(devices_view(&ctx).await?))
}

#[derive(Deserialize)]
struct AlertBody {
    on: bool,
}

async fn save_alert(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<AlertBody>,
) -> Result<Json<AlertSwitch>, WebError> {
    admin.require_client_module()?;
    admin.require(Permission::Settings)?;
    ctx.core
        .set_alert(AlertKind::Blocks, body.on, admin.0.admin_id)
        .await?;
    {
        let mut conn = ctx.store.conn().await?;
        conn.audit()
            .record(&audit(
                &admin,
                "blocks.alert",
                serde_json::json!({ "on": body.on }),
            ))
            .await?;
    }
    Ok(Json(ctx.core.alert_switch(AlertKind::Blocks).await?))
}
