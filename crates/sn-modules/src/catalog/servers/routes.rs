use super::intake::Intake;
use super::judge::{Kind, Sign};
use super::limits::{self, Limits};
use super::quality::store::Watched;
use super::report::System;
use super::store::{self, DaySlot, Incident, Place, Reading, ServerRow};
use super::{AGENT, quality, secret, setup};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::{Path, State as Shared};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration, DurationRound, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, Db};
use uuid::Uuid;

pub const ADDED_AUDIT: &str = "infra.server_added";
pub const CHANGED_AUDIT: &str = "infra.server_changed";
pub const CODE_AUDIT: &str = "infra.server_code";
pub const REVOKED_AUDIT: &str = "infra.server_revoked";
pub const REMOVED_AUDIT: &str = "infra.server_removed";
pub const NAME_MAX: usize = 40;
pub const CODE_MINUTES: i64 = 60;

pub fn admin(intake: Intake) -> Router {
    Router::new()
        .route("/status", get(status))
        .route("/add", post(add))
        .route("/{id}", put(change).delete(remove))
        .route("/{id}/day", get(day))
        .route("/{id}/code", post(code))
        .route("/{id}/revoke", post(revoke))
        .merge(quality::routes::admin())
        .with_state(intake)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Ok,
    Lost,
    Revoked,
}

#[derive(Debug, Serialize)]
pub struct Trouble {
    pub kind: Kind,
    pub since: DateTime<Utc>,
    pub value: f64,
    pub usual: Option<f64>,
    pub signs: Vec<Sign>,
}

#[derive(Debug, Serialize)]
pub struct ServerView {
    pub id: i64,
    pub name: String,
    pub node: Option<Uuid>,
    pub node_name: Option<String>,
    pub state: State,
    pub enrolled: bool,
    pub lost_since: Option<DateTime<Utc>>,
    pub code_until: Option<DateTime<Utc>>,
    pub muted: bool,
    pub troubles: Vec<Trouble>,
    pub system: Option<System>,
    pub last: Option<Reading>,
    pub line: Vec<Option<i64>>,
    pub limits: Map<String, Value>,
    pub ports: Vec<u16>,
    pub node_ports: Vec<u16>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub now: DateTime<Utc>,
    pub address: Option<String>,
    pub ready: bool,
    pub agent: &'static str,
    pub quality: bool,
    pub limits: Limits,
    pub servers: Vec<ServerView>,
}

#[derive(Debug, Serialize)]
pub struct Install {
    pub id: i64,
    pub command: String,
    pub expires_at: DateTime<Utc>,
}

fn floor(now: DateTime<Utc>, step: i64) -> DateTime<Utc> {
    now.duration_trunc(Duration::seconds(step)).unwrap_or(now)
}

fn window(now: DateTime<Utc>, step: i64, slots: usize) -> DateTime<Utc> {
    let back = i64::try_from(slots).unwrap_or(0).saturating_sub(1);
    floor(now, step) - Duration::seconds(step.saturating_mul(back))
}

pub fn state(
    row: &ServerRow,
    last: Option<&Reading>,
    limits: &Limits,
    now: DateTime<Utc>,
) -> State {
    let patience = match limits.offline {
        0 => Limits::default().offline,
        minutes => minutes,
    };
    match last {
        _ if row.revoked_at.is_some() => State::Revoked,
        None => State::Waiting,
        Some(last) if now - last.at > Duration::minutes(patience) => State::Lost,
        Some(_) => State::Ok,
    }
}

fn view(
    row: ServerRow,
    last: Option<Reading>,
    line: Option<Vec<Option<i64>>>,
    open: &[Incident],
    watched: Watched,
    common: &Limits,
    now: DateTime<Utc>,
) -> ServerView {
    let limits = common.with(&row.limits);
    let state = state(&row, last.as_ref(), &limits, now);
    let troubles = open
        .iter()
        .filter(|i| i.server_id == row.id && i.kind != Kind::Lost)
        .map(|i| Trouble {
            kind: i.kind,
            since: i.since,
            value: i.value.unwrap_or(0.0),
            usual: i.usual,
            signs: i.signs.clone(),
        })
        .collect();
    ServerView {
        id: row.id,
        name: row.name,
        node: row.node,
        node_name: row.node_name,
        state,
        enrolled: row.enrolled_at.is_some(),
        lost_since: last
            .as_ref()
            .filter(|_| state == State::Lost)
            .map(|last| last.at),
        code_until: row.code_until.filter(|until| *until > now),
        muted: row.muted,
        troubles,
        system: Some(row.system.0).filter(|s| *s != System::default()),
        last,
        line: line.unwrap_or_else(|| vec![None; store::LINE_SLOTS]),
        limits: row.limits.0,
        ports: watched.own,
        node_ports: watched.node,
    }
}

async fn status_of(intake: &Intake) -> Result<Status, WebError> {
    let ctx = &intake.ctx;
    let now = ctx.core.now();
    let config = ctx.core.module_config(ModuleId::Servers);
    let common = Limits::from_config(&config);
    let sums = intake.files.sums(ctx.core.agent_dir().as_deref()).await;
    let mut conn = ctx.store.conn().await?;
    let rows = store::all(&mut conn).await?;
    let mut last = store::latest(&mut conn).await?;
    let from = window(now, store::LINE_STEP, store::LINE_SLOTS);
    let mut lines = store::lines(&mut conn, from).await?;
    let open = store::open(&mut conn).await?;
    let mut watched = quality::store::all(&mut conn).await?;
    Ok(Status {
        now,
        address: setup::address(ctx),
        ready: !sums.is_empty(),
        agent: AGENT,
        quality: quality::on(&config),
        limits: common,
        servers: rows
            .into_iter()
            .map(|row| {
                let id = row.id;
                view(
                    row,
                    last.remove(&id),
                    lines.remove(&id),
                    &open,
                    watched.remove(&id).unwrap_or_default(),
                    &common,
                    now,
                )
            })
            .collect(),
    })
}

async fn status(Shared(intake): Shared<Intake>, admin: Admin) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    Ok(Json(status_of(&intake).await?))
}

async fn record(
    db: &mut impl Db,
    admin: &Admin,
    action: &str,
    details: Value,
) -> Result<(), WebError> {
    db.audit()
        .record(&AuditEntry {
            actor_kind: ActorKind::Admin,
            actor_id: Some(admin.0.admin_id.0),
            action: action.to_string(),
            entity_kind: None,
            entity_id: None,
            details,
            ip: None,
        })
        .await?;
    Ok(())
}

fn invalid(message: impl Into<String>) -> WebError {
    WebError::rejected("invalid", message)
}

fn named(raw: &str) -> Result<String, WebError> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(invalid("Впишите название сервера"));
    }
    if name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(invalid(format!(
            "Название сервера — не длиннее {NAME_MAX} символов"
        )));
    }
    Ok(name)
}

async fn node_name(ctx: &ModuleContext, node: Uuid) -> Result<String, WebError> {
    ctx.core
        .nodes_online()
        .await?
        .into_iter()
        .find(|n| n.uuid == node)
        .map(|n| n.name)
        .ok_or_else(|| invalid("Такой ноды в Remnawave нет, обновите страницу"))
}

async fn free(db: &mut impl Db, node: Uuid, except: i64) -> Result<(), WebError> {
    match store::node_taken(db, node, except).await? {
        Some(name) => Err(invalid(format!(
            "Эта нода уже привязана к серверу «{name}»"
        ))),
        None => Ok(()),
    }
}

async fn found(db: &mut impl Db, id: i64) -> Result<ServerRow, WebError> {
    store::one(db, id).await?.ok_or_else(|| {
        WebError::new(
            axum::http::StatusCode::NOT_FOUND,
            "not_found",
            "Этого сервера уже нет, обновите страницу",
        )
    })
}

async fn ready(intake: &Intake) -> Result<String, WebError> {
    let sums = intake
        .files
        .sums(intake.ctx.core.agent_dir().as_deref())
        .await;
    if sums.is_empty() {
        return Err(invalid(
            "В этой сборке панели нет файлов агента. Обновите панель до последнего выпуска",
        ));
    }
    setup::address(&intake.ctx).ok_or_else(|| {
        invalid("Укажите в настройках адрес панели с https: на него агент отправляет данные")
    })
}

async fn offer(
    db: &mut impl Db,
    id: i64,
    address: &str,
    now: DateTime<Utc>,
) -> Result<Install, WebError> {
    let code = secret::code();
    let expires_at = now + Duration::minutes(CODE_MINUTES);
    store::offer(db, id, &secret::hash(&code), expires_at).await?;
    Ok(Install {
        id,
        command: setup::command(address, &secret::shown(&code)),
        expires_at,
    })
}

#[derive(Debug, Deserialize)]
pub struct AddBody {
    pub name: String,
    #[serde(default)]
    pub node: Option<Uuid>,
}

async fn add(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Json(body): Json<AddBody>,
) -> Result<Json<Install>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let name = named(&body.name)?;
    let address = ready(&intake).await?;
    let title = match body.node {
        Some(node) => Some(node_name(ctx, node).await?),
        None => None,
    };
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    if store::count(&mut tx).await? >= store::SERVERS_MAX {
        return Err(invalid(format!(
            "Серверов может быть не больше {}",
            store::SERVERS_MAX
        )));
    }
    if let Some(node) = body.node {
        free(&mut tx, node, 0).await?;
    }
    let place = Place {
        name: &name,
        node: body.node,
        node_name: title.as_deref(),
    };
    let id = store::add(&mut tx, place, now).await?;
    let install = offer(&mut tx, id, &address, now).await?;
    record(
        &mut tx,
        &admin,
        ADDED_AUDIT,
        json!({ "server_id": id, "server": name, "node": title }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(install))
}

async fn code(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Install>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let address = ready(&intake).await?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let row = found(&mut tx, id).await?;
    let install = offer(&mut tx, id, &address, now).await?;
    record(
        &mut tx,
        &admin,
        CODE_AUDIT,
        json!({ "server_id": id, "server": row.name }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(install))
}

fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<Uuid>>, D::Error> {
    Option::<Uuid>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Default, Deserialize)]
pub struct ChangeBody {
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub limits: Option<Map<String, Value>>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub node: Option<Option<Uuid>>,
    #[serde(default)]
    pub ports: Option<Vec<i64>>,
}

fn checked(raw: &[i64]) -> Result<Vec<u16>, WebError> {
    let mut ports = raw
        .iter()
        .map(|port| u16::try_from(*port).ok().filter(|port| *port > 0))
        .collect::<Option<Vec<u16>>>()
        .ok_or_else(|| invalid("Порт — число от 1 до 65535"))?;
    ports.sort_unstable();
    ports.dedup();
    if ports.len() > quality::PORTS_MOST {
        return Err(invalid(format!(
            "Портов может быть не больше {}",
            quality::PORTS_MOST
        )));
    }
    Ok(ports)
}

fn listed(ports: &[u16]) -> Option<String> {
    let list: Vec<String> = ports.iter().map(u16::to_string).collect();
    (!list.is_empty()).then(|| list.join(", "))
}

#[derive(Default)]
struct Diff {
    from: Map<String, Value>,
    to: Map<String, Value>,
}

impl Diff {
    fn note(&mut self, key: &str, before: impl Into<Value>, after: impl Into<Value>) {
        let (before, after) = (before.into(), after.into());
        if before != after {
            self.from.insert(key.to_string(), before);
            self.to.insert(key.to_string(), after);
        }
    }
}

async fn change(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<ChangeBody>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let name = body.name.as_deref().map(named).transpose()?;
    let own = match &body.limits {
        Some(raw) => Some(limits::own(raw).map_err(invalid)?),
        None => None,
    };
    let ports = body.ports.as_deref().map(checked).transpose()?;
    let title = {
        let mut conn = ctx.store.conn().await?;
        let before = store::all(&mut conn)
            .await?
            .into_iter()
            .find(|row| row.id == id);
        drop(conn);
        match (body.node.flatten(), before) {
            (Some(node), Some(row)) if row.node == Some(node) => row.node_name,
            (Some(node), _) => Some(node_name(ctx, node).await?),
            (None, _) => None,
        }
    };
    let mut tx = ctx.store.begin().await?;
    let row = found(&mut tx, id).await?;
    let mut diff = Diff::default();
    if let Some(muted) = body.muted.filter(|muted| *muted != row.muted) {
        store::mute(&mut tx, id, muted).await?;
        diff.note("muted", row.muted, muted);
    }
    if let Some(own) = own.filter(|own| *own != row.limits.0) {
        store::limit(&mut tx, id, &own).await?;
        for rule in &limits::RULES {
            diff.note(
                rule.key,
                row.limits.0.get(rule.key).cloned(),
                own.get(rule.key).cloned(),
            );
        }
    }
    if let Some(ports) = ports {
        let before = quality::store::one(&mut tx, id).await?.own;
        if ports != before {
            quality::store::set_own(&mut tx, id, &ports).await?;
            diff.note("ports", listed(&before), listed(&ports));
        }
    }
    let renamed = name.filter(|name| *name != row.name);
    let moved = body.node.filter(|node| *node != row.node);
    if renamed.is_some() || moved.is_some() {
        if let Some(Some(node)) = moved {
            free(&mut tx, node, id).await?;
        }
        let place = Place {
            name: renamed.as_deref().unwrap_or(&row.name),
            node: moved.unwrap_or(row.node),
            node_name: match moved {
                Some(_) => title.as_deref(),
                None => row.node_name.as_deref(),
            },
        };
        store::rename(&mut tx, id, place).await?;
        diff.note("name", row.name.as_str(), place.name);
        if moved.is_some() {
            diff.note("node", row.node_name.as_deref(), title.as_deref());
        }
    }
    if !diff.to.is_empty() {
        record(
            &mut tx,
            &admin,
            CHANGED_AUDIT,
            json!({ "server_id": id, "server": row.name, "from": diff.from, "to": diff.to }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(status_of(&intake).await?))
}

async fn revoke(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let mut tx = ctx.store.begin().await?;
    let row = found(&mut tx, id).await?;
    store::revoke(&mut tx, id, ctx.core.now()).await?;
    record(
        &mut tx,
        &admin,
        REVOKED_AUDIT,
        json!({ "server_id": id, "server": row.name }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(status_of(&intake).await?))
}

async fn remove(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let mut tx = intake.ctx.store.begin().await?;
    if let Some(row) = store::one(&mut tx, id).await? {
        store::remove(&mut tx, id).await?;
        record(
            &mut tx,
            &admin,
            REMOVED_AUDIT,
            json!({ "server_id": id, "server": row.name }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(status_of(&intake).await?))
}

#[derive(Debug, Serialize)]
pub struct Span {
    pub kind: Kind,
    pub from: DateTime<Utc>,
    pub to: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct Day {
    pub from: DateTime<Utc>,
    pub step: i64,
    pub cpu: Vec<Option<f64>>,
    pub cpu_peak: Vec<Option<f64>>,
    pub steal: Vec<Option<f64>>,
    pub memory: Vec<Option<f64>>,
    pub rx: Vec<Option<f64>>,
    pub tx: Vec<Option<f64>>,
    pub rx_peak: Vec<Option<f64>>,
    pub packets: Vec<Option<f64>>,
    pub spans: Vec<Span>,
}

fn series(
    slots: &[DaySlot],
    digits: i32,
    value: impl Fn(&DaySlot) -> Option<f64>,
) -> Vec<Option<f64>> {
    let scale = 10f64.powi(digits);
    let mut out = vec![None; store::DAY_SLOTS];
    for slot in slots {
        if let Some(cell) = usize::try_from(slot.slot).ok().and_then(|i| out.get_mut(i)) {
            *cell = value(slot).map(|v| (v * scale).round() / scale);
        }
    }
    out
}

async fn day(
    Shared(intake): Shared<Intake>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Day>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let ctx = &intake.ctx;
    let from = window(ctx.core.now(), store::DAY_STEP, store::DAY_SLOTS);
    let mut conn = ctx.store.conn().await?;
    let slots = store::day(&mut conn, id, from).await?;
    let spans = store::since(&mut conn, id, from).await?;
    Ok(Json(Day {
        from,
        step: store::DAY_STEP,
        cpu: series(&slots, 1, |s| s.cpu),
        cpu_peak: series(&slots, 1, |s| s.cpu_peak),
        steal: series(&slots, 1, |s| s.steal),
        memory: series(&slots, 1, |s| s.memory),
        rx: series(&slots, 0, |s| s.rx),
        tx: series(&slots, 0, |s| s.tx),
        rx_peak: series(&slots, 0, |s| s.rx_peak.map(|v| v as f64)),
        packets: series(&slots, 0, |s| s.packets),
        spans: spans
            .into_iter()
            .map(|i| Span {
                kind: i.kind,
                from: i.since.max(from),
                to: match i.kind {
                    Kind::Attack => i.ended_at.map(|_| i.seen_at),
                    _ => i.ended_at,
                },
            })
            .collect(),
    }))
}
