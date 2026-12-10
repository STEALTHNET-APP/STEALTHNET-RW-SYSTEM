use super::quality::{self, measure::Batch};
use super::report::{Report, System};
use super::setup::{self, Files};
use super::{PACE, secret, store};
use crate::catalog::web::ClientAddr;
use crate::context::{ModuleContext, RateLimit};
use crate::error::ModuleError;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State as Shared};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, Db};
use std::sync::Arc;

pub const REPORT_MAX: usize = 64 * 1024;
pub const QUALITY_MAX: usize = 128 * 1024;
const CODE_MAX: usize = 256;
pub const ENROLLED_AUDIT: &str = "infra.server_enrolled";

const REPORTS_FROM_ADDRESS: RateLimit = RateLimit {
    scope: "agent_reports",
    limit: 600,
    window_seconds: 60,
};
const REPORTS_FROM_SERVER: RateLimit = RateLimit {
    scope: "agent_server",
    limit: 6,
    window_seconds: 60,
};
const QUALITY_FROM_SERVER: RateLimit = RateLimit {
    scope: "agent_quality",
    limit: 20,
    window_seconds: 60,
};
const CODES_FROM_ADDRESS: RateLimit = RateLimit {
    scope: "agent_codes",
    limit: 10,
    window_seconds: 60,
};
const FILES_FROM_ADDRESS: RateLimit = RateLimit {
    scope: "agent_files",
    limit: 40,
    window_seconds: 600,
};

#[derive(Clone)]
pub struct Intake {
    pub ctx: ModuleContext,
    pub files: Arc<Files>,
}

pub fn public(intake: Intake) -> Router {
    Router::new()
        .route("/install", get(install))
        .route("/agent/{arch}", get(agent))
        .route(
            "/enroll",
            post(enroll).layer(DefaultBodyLimit::max(CODE_MAX)),
        )
        .route(
            "/report",
            post(report).layer(DefaultBodyLimit::max(REPORT_MAX)),
        )
        .route(
            "/quality",
            post(quality).layer(DefaultBodyLimit::max(QUALITY_MAX)),
        )
        .with_state(intake)
}

pub struct Refused(StatusCode);

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        self.0.into_response()
    }
}

impl From<ModuleError> for Refused {
    fn from(err: ModuleError) -> Self {
        tracing::error!(error = %err, "запрос агента не обработан");
        Refused(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl From<sn_store::StoreError> for Refused {
    fn from(err: sn_store::StoreError) -> Self {
        ModuleError::Store(err).into()
    }
}

async fn within(ctx: &ModuleContext, limit: RateLimit, key: Option<String>) -> Result<(), Refused> {
    let Some(key) = key else {
        return Ok(());
    };
    if ctx.core.within_rate_limit(limit, &key).await? {
        Ok(())
    } else {
        Err(Refused(StatusCode::TOO_MANY_REQUESTS))
    }
}

fn plain(body: String) -> Response {
    (
        [
            (CONTENT_TYPE, "text/plain; charset=utf-8"),
            (CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

async fn install(Shared(intake): Shared<Intake>) -> Response {
    let ctx = &intake.ctx;
    let sums = intake.files.sums(ctx.core.agent_dir().as_deref()).await;
    let script = match setup::address(ctx) {
        Some(address) if !sums.is_empty() => setup::script(&address, &sums),
        _ => setup::refusal(!sums.is_empty()),
    };
    plain(script)
}

async fn agent(
    Shared(intake): Shared<Intake>,
    addr: ClientAddr,
    Path(arch): Path<String>,
) -> Result<Response, Refused> {
    let ctx = &intake.ctx;
    within(ctx, FILES_FROM_ADDRESS, addr.limit_network()).await?;
    let file = setup::binary(ctx.core.agent_dir().as_deref(), &arch)
        .await
        .ok_or(Refused(StatusCode::NOT_FOUND))?;
    Ok((
        [
            (CONTENT_TYPE, "application/octet-stream"),
            (CACHE_CONTROL, "no-store"),
        ],
        file,
    )
        .into_response())
}

async fn enroll(
    Shared(intake): Shared<Intake>,
    addr: ClientAddr,
    body: Bytes,
) -> Result<Response, Refused> {
    let ctx = &intake.ctx;
    within(ctx, CODES_FROM_ADDRESS, addr.limit_network()).await?;
    let address = setup::address(ctx).ok_or(Refused(StatusCode::SERVICE_UNAVAILABLE))?;
    let code = std::str::from_utf8(&body)
        .ok()
        .and_then(secret::read_code)
        .ok_or(Refused(StatusCode::FORBIDDEN))?;
    let token = secret::token();
    let mut tx = ctx.store.begin().await?;
    let (id, name) = store::enroll(
        &mut tx,
        &secret::hash(&code),
        &secret::hash(&token),
        ctx.core.now(),
    )
    .await?
    .ok_or(Refused(StatusCode::FORBIDDEN))?;
    tx.audit()
        .record(&AuditEntry {
            actor_kind: ActorKind::System,
            actor_id: None,
            action: ENROLLED_AUDIT.to_string(),
            entity_kind: None,
            entity_id: None,
            details: serde_json::json!({ "server_id": id, "server": name }),
            ip: None,
        })
        .await?;
    tx.commit().await?;
    Ok(plain(format!("panel={address}\ntoken={token}\n")))
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| secret::looks_like_token(token))
}

async fn sender(
    ctx: &ModuleContext,
    addr: &ClientAddr,
    headers: &HeaderMap,
    limit: RateLimit,
) -> Result<(i64, System), Refused> {
    within(ctx, REPORTS_FROM_ADDRESS, addr.limit_network()).await?;
    let token = bearer(headers).ok_or(Refused(StatusCode::UNAUTHORIZED))?;
    let mut conn = ctx.store.conn().await?;
    let (id, system) = store::by_token(&mut conn, &secret::hash(token))
        .await?
        .ok_or(Refused(StatusCode::UNAUTHORIZED))?;
    drop(conn);
    within(ctx, limit, Some(id.to_string())).await?;
    Ok((id, system))
}

fn measuring(ctx: &ModuleContext) -> bool {
    quality::on(&ctx.core.module_config(ModuleId::Servers))
}

async fn report(
    Shared(intake): Shared<Intake>,
    addr: ClientAddr,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    let ctx = &intake.ctx;
    let (id, system) = sender(ctx, &addr, &headers, REPORTS_FROM_SERVER).await?;
    let report = Report::parse(&body).ok_or(Refused(StatusCode::BAD_REQUEST))?;
    let mut tx = ctx.store.begin().await?;
    if report.system != system {
        store::describe(&mut tx, id, &report.system).await?;
    }
    store::keep(&mut tx, id, ctx.core.now(), &report).await?;
    let ports = if measuring(ctx) {
        quality::store::one(&mut tx, id).await?.ports().to_vec()
    } else {
        Vec::new()
    };
    tx.commit().await?;
    let mut reply = format!("interval={PACE}\n");
    if !ports.is_empty() {
        let list: Vec<String> = ports.iter().map(u16::to_string).collect();
        reply.push_str(&format!("ports={}\n", list.join(",")));
    }
    Ok(plain(reply))
}

async fn quality(
    Shared(intake): Shared<Intake>,
    addr: ClientAddr,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refused> {
    let ctx = &intake.ctx;
    let (id, _) = sender(ctx, &addr, &headers, QUALITY_FROM_SERVER).await?;
    if !measuring(ctx) {
        return Err(Refused(StatusCode::NOT_FOUND));
    }
    let batch = Batch::parse(&body).ok_or(Refused(StatusCode::BAD_REQUEST))?;
    quality::accept(ctx, id, &batch).await?;
    Ok(plain(String::new()))
}
