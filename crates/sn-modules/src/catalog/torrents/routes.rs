use super::store::{self, ClientAddress, RESTRICT};
use super::{
    LastPoll, Measures, MeasuresInput, POLL_KEY, Settings, check_threshold, lift_by_admin,
};
use crate::catalog::limits::store::offset_minutes;
use crate::catalog::web::{Admin, WebError};
use crate::context::{AlertSwitch, ModuleContext, NodesReply, PluginNodeState};
use crate::error::ModuleError;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::alerts::AlertKind;
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, ClientPerson, Db, audit_entity};
use std::collections::HashMap;
use uuid::Uuid;

const PAGE: i64 = 50;
const PAGE_MAX: i64 = 200;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/summary", get(summary))
        .route("/clients", get(clients))
        .route("/clients/{id}/unblock", post(unblock))
        .route("/nodes", get(nodes))
        .route("/preview", get(preview))
        .route("/measures", put(save_measures))
        .route("/measures/{id}/lift", post(lift))
        .route("/alert", put(save_alert))
        .with_state(ctx)
}

fn audit(
    admin: &Admin,
    action: &str,
    client: Option<i64>,
    details: serde_json::Value,
) -> AuditEntry {
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0.admin_id.0),
        action: action.to_string(),
        entity_kind: client.map(|_| audit_entity::CLIENT.to_string()),
        entity_id: client,
        details,
        ip: None,
    }
}

#[derive(Serialize)]
struct Over {
    warn: i64,
    restrict: i64,
}

#[derive(Serialize)]
struct SummaryView {
    days: i64,
    measures: Measures,
    over: Over,
    restricted: i64,
    alert: AlertSwitch,
    poll: Option<LastPoll>,
    addresses: bool,
    offset_minutes: i32,
}

async fn summary_of(ctx: &ModuleContext, admin: &Admin) -> Result<SummaryView, WebError> {
    let settings = Settings::of(ctx);
    let skip = settings.skipped();
    let now = ctx.core.now();
    let alert = ctx.core.alert_switch(AlertKind::Torrents).await?;
    let mut conn = ctx.store.conn().await?;
    let measures = Measures::load(&mut conn).await?;
    let from = |days: u32| now - Duration::days(i64::from(days));
    let over = Over {
        warn: store::over(
            &mut conn,
            measures.warn.reports,
            from(measures.warn.days),
            &skip,
        )
        .await?,
        restrict: store::over(
            &mut conn,
            measures.restrict.reports,
            from(measures.restrict.days),
            &skip,
        )
        .await?,
    };
    Ok(SummaryView {
        days: settings.days,
        over,
        restricted: store::restricted_now(&mut conn).await?,
        alert,
        poll: conn
            .bot_state()
            .get(POLL_KEY)
            .await?
            .and_then(|v| serde_json::from_value(v).ok()),
        addresses: admin.0.api_key.is_none(),
        offset_minutes: offset_minutes(&mut conn).await?,
        measures,
    })
}

async fn summary(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<SummaryView>, WebError> {
    admin.require_client_module()?;
    Ok(Json(summary_of(&ctx, &admin).await?))
}

#[derive(Deserialize)]
struct ClientsQuery {
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum BlockState {
    Blocked,
    Over,
    Lifted,
    Never,
}

#[derive(Serialize)]
struct AddressView {
    address: String,
    state: BlockState,
    until: Option<DateTime<Utc>>,
    last_at: DateTime<Utc>,
}

impl From<ClientAddress> for AddressView {
    fn from(row: ClientAddress) -> Self {
        let state = if row.blocked_now {
            BlockState::Blocked
        } else if !row.ever_blocked {
            BlockState::Never
        } else if row.lifted {
            BlockState::Lifted
        } else {
            BlockState::Over
        };
        AddressView {
            address: row.address,
            state,
            until: row
                .until
                .filter(|_| state == BlockState::Blocked && !row.forever),
            last_at: row.last_at,
        }
    }
}

#[derive(Serialize)]
struct NodeName {
    uuid: Uuid,
    name: String,
}

#[derive(Serialize)]
struct PausedView {
    id: i64,
    until: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct ClientView {
    client_id: i64,
    client: Option<ClientPerson>,
    reports: i64,
    last_at: Option<DateTime<Utc>>,
    nodes: Vec<NodeName>,
    blocked: bool,
    addresses: Vec<AddressView>,
    paused: Option<PausedView>,
}

#[derive(Serialize)]
struct ClientsPage {
    items: Vec<ClientView>,
    total: i64,
    next: Option<i64>,
    days: i64,
    offset_minutes: i32,
}

async fn clients(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ClientsQuery>,
) -> Result<Json<ClientsPage>, WebError> {
    admin.require_client_module()?;
    let hidden = admin.0.api_key.is_some();
    let keep = Settings::of(&ctx).days;
    let days = query.days.unwrap_or(7).clamp(1, keep);
    let limit = query.limit.unwrap_or(PAGE).clamp(1, PAGE_MAX);
    let offset = query.offset.unwrap_or(0).max(0);
    let now = ctx.core.now();
    let from = now - Duration::days(days);
    let mut conn = ctx.store.conn().await?;
    let mut rows = store::totals(&mut conn, from, limit + 1, offset).await?;
    let more = i64::try_from(rows.len()).unwrap_or(0) > limit;
    rows.truncate(usize::try_from(limit).unwrap_or(0));
    let ids: Vec<i64> = rows.iter().map(|r| r.client_id).collect();
    let people = store::people(&mut conn, &ids).await?;
    let mut paused = store::open_restrictions(&mut conn, &ids).await?;
    let mut nodes: HashMap<i64, Vec<NodeName>> = HashMap::new();
    for node in store::client_nodes(&mut conn, &ids, from).await? {
        nodes.entry(node.client_id).or_default().push(NodeName {
            uuid: node.node_uuid,
            name: node.node_name,
        });
    }
    let mut addresses: HashMap<i64, Vec<ClientAddress>> = HashMap::new();
    for address in store::client_addresses(&mut conn, &ids, from, now).await? {
        addresses
            .entry(address.client_id)
            .or_default()
            .push(address);
    }
    let total = rows.first().map_or(0, |r| r.total);
    let items = rows
        .into_iter()
        .map(|row| {
            let known = addresses.remove(&row.client_id).unwrap_or_default();
            ClientView {
                client_id: row.client_id,
                client: people.get(&ClientId(row.client_id)).cloned(),
                reports: row.reports,
                last_at: row.last_at,
                nodes: nodes.remove(&row.client_id).unwrap_or_default(),
                blocked: known.iter().any(|a| a.blocked_now),
                addresses: if hidden {
                    Vec::new()
                } else {
                    known.into_iter().map(AddressView::from).collect()
                },
                paused: paused.remove(&row.client_id).map(|m| PausedView {
                    id: m.id,
                    until: m.lift_due_at,
                }),
            }
        })
        .collect();
    Ok(Json(ClientsPage {
        items,
        total,
        next: more.then_some(offset + limit),
        days,
        offset_minutes: offset_minutes(&mut conn).await?,
    }))
}

#[derive(Serialize)]
struct UnblockView {
    unblocked: usize,
}

async fn unblock(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<UnblockView>, WebError> {
    admin.require_client_module()?;
    admin.require(Permission::ClientsWrite)?;
    let now = ctx.core.now();
    let (mut addresses, by_hand) = {
        let mut conn = ctx.store.conn().await?;
        let found = store::blocked_addresses(&mut conn, ClientId(id), now).await?;
        let by_hand = if ctx.core.module_enabled(ModuleId::Blocks) {
            crate::catalog::blocks::store::blocked_among(&mut conn, &found, now).await?
        } else {
            Vec::new()
        };
        (found, by_hand)
    };
    addresses.retain(|address| !by_hand.contains(address));
    if addresses.is_empty() && !by_hand.is_empty() {
        return Err(WebError::rejected(
            "torrents.blocked_by_hand",
            "Этот адрес заблокирован вручную. Снимите его на вкладке «Блокировки»",
        ));
    }
    if addresses.is_empty() {
        return Err(WebError::rejected(
            "torrents.not_blocked",
            "Адреса этого клиента сейчас не заблокированы",
        ));
    }
    match ctx.core.unblock_addresses(addresses.clone()).await? {
        NodesReply::Sent => {}
        NodesReply::NoNodes => {
            return Err(WebError::new(
                StatusCode::CONFLICT,
                "torrents.no_nodes",
                "Ни одна нода сейчас не на связи. Снимите блокировку, когда ноды вернутся",
            ));
        }
        NodesReply::Unsupported => {
            return Err(WebError::new(
                StatusCode::CONFLICT,
                "torrents.unsupported",
                "Эта Remnawave не умеет снимать блокировки с нод: нужна версия 2.7.0 или новее",
            ));
        }
    }
    let mut tx = ctx.store.begin().await?;
    store::mark_unblocked(&mut tx, &addresses, now).await?;
    tx.audit()
        .record(&audit(
            &admin,
            "torrents.unblocked",
            Some(id),
            serde_json::json!({ "addresses": addresses.len() }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(UnblockView {
        unblocked: addresses.len(),
    }))
}

#[derive(Serialize)]
struct NodesView {
    supported: bool,
    nodes: Vec<PluginNodeState>,
}

async fn nodes(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<NodesView>, WebError> {
    admin.require_client_module()?;
    let found = ctx.core.plugin_nodes().await?;
    Ok(Json(NodesView {
        supported: found.is_some(),
        nodes: found.unwrap_or_default(),
    }))
}

#[derive(Deserialize)]
struct PreviewQuery {
    reports: u32,
    days: u32,
}

#[derive(Serialize)]
struct PreviewView {
    clients: i64,
}

async fn preview(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<PreviewQuery>,
) -> Result<Json<PreviewView>, WebError> {
    admin.require_client_module()?;
    let settings = Settings::of(&ctx);
    check_threshold(query.reports, query.days, settings.days)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(PreviewView {
        clients: store::over(
            &mut conn,
            query.reports,
            ctx.core.now() - Duration::days(i64::from(query.days)),
            &settings.skipped(),
        )
        .await?,
    }))
}

async fn save_measures(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<MeasuresInput>,
) -> Result<Json<SummaryView>, WebError> {
    admin.require_client_module()?;
    let now = ctx.core.now();
    let keep = Settings::of(&ctx).days;
    let mut tx = ctx.store.begin().await?;
    let before = Measures::load(&mut tx).await?;
    let after = before.changed(&body, keep, now)?;
    if after != before {
        tx.settings()
            .set_as(super::MEASURES_KEY, &after, Some(admin.0.admin_id))
            .await?;
        if before.restrict.on && !after.restrict.on {
            store::lift_soon(&mut tx, now).await?;
        }
        let (from, to) = (before.describe(), after.describe());
        if from != to {
            tx.audit()
                .record(&audit(
                    &admin,
                    "torrents.measures",
                    None,
                    serde_json::json!({ "from": from, "to": to }),
                ))
                .await?;
        }
    }
    tx.commit().await?;
    Ok(Json(summary_of(&ctx, &admin).await?))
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
        .set_alert(AlertKind::Torrents, body.on, admin.0.admin_id)
        .await?;
    let mut conn = ctx.store.conn().await?;
    conn.audit()
        .record(&audit(
            &admin,
            "torrents.alert",
            None,
            serde_json::json!({ "on": body.on }),
        ))
        .await?;
    drop(conn);
    Ok(Json(ctx.core.alert_switch(AlertKind::Torrents).await?))
}

#[derive(Serialize)]
struct LiftView {
    ok: bool,
}

async fn lift(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<LiftView>, WebError> {
    admin.require_client_module()?;
    admin.require(Permission::ClientsWrite)?;
    let measure = lift_by_admin(&ctx, id).await.map_err(|err| match err {
        ModuleError::NotFound(_) => WebError::rejected(
            "torrents.not_paused",
            "Подписка уже работает: мера снята или её срок вышел",
        ),
        other => other.into(),
    })?;
    debug_assert_eq!(measure.kind, RESTRICT);
    let mut conn = ctx.store.conn().await?;
    conn.audit()
        .record(&audit(
            &admin,
            "torrents.lifted",
            Some(measure.client_id),
            serde_json::json!({}),
        ))
        .await?;
    Ok(Json(LiftView { ok: true }))
}
