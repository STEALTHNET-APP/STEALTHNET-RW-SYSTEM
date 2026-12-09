use super::store::{self, RegistrationRow, Round, Source, TargetRow};
use super::{Settings, State, names};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::State as Shared;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, Db};

pub const MANUAL_MAX: i64 = 100;
pub const HIDDEN_MAX: i64 = 500;
pub const ADDED_AUDIT: &str = "infra.domain_added";
pub const REMOVED_AUDIT: &str = "infra.domain_removed";
pub const HIDDEN_AUDIT: &str = "infra.domain_hidden";
pub const SHOWN_AUDIT: &str = "infra.domain_shown";

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/status", get(status))
        .route("/check", post(check))
        .route("/domains", post(add))
        .route("/domains/remove", post(remove))
        .route("/hidden", post(hide))
        .route("/hidden/remove", post(show))
        .with_state(ctx)
}

#[derive(Debug, Serialize)]
pub struct RoundView {
    pub started_at: Option<DateTime<Utc>>,
    pub checked_at: Option<DateTime<Utc>>,
    pub requested_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
    pub running: bool,
    pub waiting: bool,
}

impl RoundView {
    fn of(round: Round, now: DateTime<Utc>) -> Self {
        let running = round.running(now);
        let waiting = !running
            && round
                .requested_at
                .is_some_and(|at| round.checked_at.is_none_or(|checked| at > checked));
        RoundView {
            started_at: round.started_at,
            checked_at: round.checked_at,
            requested_at: round.requested_at,
            problem: round.problem,
            running,
            waiting,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TargetView {
    pub name: String,
    pub shown: String,
    pub address: Option<String>,
    pub port: u16,
    pub manual: bool,
    pub tls: bool,
    pub domain: Option<String>,
    pub sources: Vec<Source>,
    pub checked_at: Option<DateTime<Utc>>,
    pub state: State,
    pub not_after: Option<DateTime<Utc>>,
    pub issuer: Option<String>,
    pub names: Vec<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RegistrationView {
    pub domain: String,
    pub shown: String,
    pub checked_at: Option<DateTime<Utc>>,
    pub state: State,
    pub expires_at: Option<DateTime<Utc>>,
    pub registrar: Option<String>,
    pub source: Option<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct HiddenView {
    pub name: String,
    pub shown: String,
    pub hidden_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub now: DateTime<Utc>,
    pub soon: i64,
    pub urgent: i64,
    pub round: RoundView,
    pub targets: Vec<TargetView>,
    pub registrations: Vec<RegistrationView>,
    pub hidden: Vec<HiddenView>,
}

fn owner(registrations: &[RegistrationRow], name: &str) -> Option<String> {
    registrations
        .iter()
        .filter(|r| names::covers(&r.domain, name))
        .max_by_key(|r| r.domain.len())
        .map(|r| r.domain.clone())
}

fn target_view(row: TargetRow, registrations: &[RegistrationRow]) -> TargetView {
    TargetView {
        shown: names::shown(&row.name),
        domain: owner(registrations, &row.name),
        address: Some(row.address.clone()).filter(|a| !a.is_empty()),
        port: u16::try_from(row.port).unwrap_or(443),
        manual: row.manual,
        tls: row.tls,
        sources: row.sources.0.clone(),
        checked_at: row.checked_at,
        state: row.state(),
        not_after: row.not_after,
        issuer: row.issuer.clone(),
        names: row.names.0.clone(),
        problem: row.problem.clone(),
        name: row.name,
    }
}

async fn status_of(ctx: &ModuleContext) -> Result<Status, WebError> {
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Domains));
    let now = ctx.core.now();
    let mut conn = ctx.store.conn().await?;
    let round = store::round(&mut conn).await?;
    let targets = store::targets(&mut conn).await?;
    let registrations = store::registrations(&mut conn).await?;
    let hidden = store::hidden(&mut conn).await?;
    Ok(Status {
        now,
        soon: settings.thresholds.soon,
        urgent: settings.thresholds.urgent,
        round: RoundView::of(round, now),
        targets: targets
            .into_iter()
            .map(|row| target_view(row, &registrations))
            .collect(),
        registrations: registrations
            .into_iter()
            .map(|r| RegistrationView {
                shown: names::shown(&r.domain),
                state: State::parse(&r.state),
                domain: r.domain,
                checked_at: r.checked_at,
                expires_at: r.expires_at,
                registrar: r.registrar,
                source: r.source,
                problem: r.problem,
            })
            .collect(),
        hidden: hidden
            .into_iter()
            .map(|h| HiddenView {
                shown: names::shown(&h.name),
                name: h.name,
                hidden_at: h.hidden_at,
            })
            .collect(),
    })
}

async fn status(
    Shared(ctx): Shared<ModuleContext>,
    admin: Admin,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    Ok(Json(status_of(&ctx).await?))
}

async fn check(
    Shared(ctx): Shared<ModuleContext>,
    admin: Admin,
) -> Result<Json<RoundView>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let now = ctx.core.now();
    let mut conn = ctx.store.conn().await?;
    let round = store::round(&mut conn).await?;
    let pending = RoundView::of(round, now);
    if !pending.running && !pending.waiting {
        store::request(&mut conn, now).await?;
    }
    let round = store::round(&mut conn).await?;
    Ok(Json(RoundView::of(round, now)))
}

async fn record(
    db: &mut impl Db,
    admin: &Admin,
    action: &str,
    details: serde_json::Value,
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

#[derive(Debug, Deserialize)]
pub struct AddBody {
    pub address: String,
}

async fn add(
    Shared(ctx): Shared<ModuleContext>,
    admin: Admin,
    Json(body): Json<AddBody>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let Some((name, port)) = names::endpoint(&body.address) else {
        return Err(invalid(
            "Укажите домен, например example.com или vpn.example.com:8443. IP-адреса и внутренние имена модуль не проверяет",
        ));
    };
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    if let Some(cover) = store::hidden_cover(&mut tx, &name).await? {
        let what = if cover == name {
            "скрыт"
        } else {
            "скрыт вместе со всеми поддоменами"
        };
        return Err(invalid(format!(
            "Домен {} {what}. Сначала нажмите «Вернуть» в списке «Скрытые»",
            names::shown(&cover)
        )));
    }
    if store::manual_count(&mut tx).await? >= MANUAL_MAX {
        return Err(invalid(format!(
            "Своих доменов может быть не больше {MANUAL_MAX}"
        )));
    }
    store::add(&mut tx, &name, port, now).await?;
    store::request(&mut tx, now).await?;
    record(
        &mut tx,
        &admin,
        ADDED_AUDIT,
        serde_json::json!({ "name": name, "port": port }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(status_of(&ctx).await?))
}

#[derive(Debug, Deserialize)]
pub struct RemoveBody {
    pub name: String,
    pub port: u16,
}

async fn remove(
    Shared(ctx): Shared<ModuleContext>,
    admin: Admin,
    Json(body): Json<RemoveBody>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let Some(name) = names::domain(&body.name) else {
        return Err(invalid("Такого домена нет в списке"));
    };
    let mut tx = ctx.store.begin().await?;
    if !store::remove(&mut tx, &name, body.port).await? {
        return Err(invalid("Такого своего домена нет в списке"));
    }
    record(
        &mut tx,
        &admin,
        REMOVED_AUDIT,
        serde_json::json!({ "name": name, "port": body.port }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(status_of(&ctx).await?))
}

#[derive(Debug, Deserialize)]
pub struct NameBody {
    pub name: String,
}

async fn hide(
    Shared(ctx): Shared<ModuleContext>,
    admin: Admin,
    Json(body): Json<NameBody>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let Some(name) = names::domain(&body.name) else {
        return Err(invalid("Укажите домен из списка"));
    };
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    if store::hidden_count(&mut tx).await? >= HIDDEN_MAX {
        return Err(invalid(format!(
            "Скрытых доменов может быть не больше {HIDDEN_MAX}"
        )));
    }
    if store::hide(&mut tx, &name, Some(admin.0.admin_id.0), now).await? {
        record(
            &mut tx,
            &admin,
            HIDDEN_AUDIT,
            serde_json::json!({ "name": name }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(status_of(&ctx).await?))
}

async fn show(
    Shared(ctx): Shared<ModuleContext>,
    admin: Admin,
    Json(body): Json<NameBody>,
) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let Some(name) = names::domain(&body.name) else {
        return Err(invalid("Укажите домен из списка скрытых"));
    };
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    if store::show(&mut tx, &name).await? {
        store::request(&mut tx, now).await?;
        record(
            &mut tx,
            &admin,
            SHOWN_AUDIT,
            serde_json::json!({ "name": name }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(status_of(&ctx).await?))
}
