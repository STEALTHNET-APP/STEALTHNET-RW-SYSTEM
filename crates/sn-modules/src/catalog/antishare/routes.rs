use super::evidence::{self, Evidence, Facts};
use super::geo::{self, Geography, Period};
use super::measure_store::{self, Measure};
use super::measures::{self, Change, Measures, MeasuresInput, Step};
use super::store::{self, Case, Decision, DeviceOwner, Filter, Forecast};
use super::{KEEP_RANGE, Settings, THRESHOLD_RANGE, round};
use crate::catalog::limits::store::offset_minutes;
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::ip_networks::IpBookState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, ClientPerson, Db};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;

pub const PAGE: i64 = 30;
pub const DISMISS_DAYS: [i64; 2] = [7, 30];
const CLIENTS_PER_IP_HOURS: i64 = 24;
const HISTORY_MAX: usize = 200;
const PREVIEW_CLIENTS: usize = 10;

pub fn admin(ctx: ModuleContext, geo: Arc<geo::Shelf>) -> Router {
    let geography = Router::new()
        .route("/geography", get(geography))
        .with_state((ctx.clone(), geo));
    Router::new()
        .route("/summary", get(state))
        .route("/preview", get(preview))
        .route("/cases", get(cases))
        .route("/cases/{id}", get(case))
        .route("/cases/{id}/warn", post(warn))
        .route("/cases/{id}/drop", post(drop_connections))
        .route("/cases/{id}/dismiss", post(dismiss))
        .route("/cases/{id}/reopen", post(reopen))
        .route("/clients/{id}", get(client))
        .route("/measures", get(measures_state).put(save_measures))
        .route("/measures/preview", post(preview_measures))
        .route("/measures/resume", post(resume_measures))
        .route("/measures/{id}/lift", post(lift))
        .route("/skips", get(skips).post(skip))
        .route("/skips/{client}", delete(unskip))
        .with_state(ctx)
        .merge(geography)
}

fn look(admin: &Admin) -> Result<(), WebError> {
    admin.require_client_module()?;
    if admin.0.api_key.is_some() {
        return Err(WebError::forbidden());
    }
    Ok(())
}

fn act(admin: &Admin) -> Result<AdminId, WebError> {
    look(admin)?;
    admin.require(Permission::ClientsWrite)?;
    Ok(admin.0.admin_id)
}

fn settings(ctx: &ModuleContext) -> Settings {
    Settings::from_config(&ctx.core.module_config(ModuleId::Antishare))
}

fn entry(admin: AdminId, action: &str, client: i64, details: serde_json::Value) -> AuditEntry {
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0),
        action: action.into(),
        entity_kind: Some("client".into()),
        entity_id: Some(client),
        details,
        ip: None,
    }
}

async fn people(
    db: &mut impl Db,
    ids: impl Iterator<Item = i64>,
) -> Result<HashMap<ClientId, ClientPerson>, WebError> {
    let ids: Vec<ClientId> = ids
        .collect::<HashSet<i64>>()
        .into_iter()
        .map(ClientId)
        .collect();
    Ok(db.clients().people(&ids).await?)
}

#[derive(Serialize)]
struct StateView {
    since: Option<DateTime<Utc>>,
    started_at: Option<DateTime<Utc>>,
    checked_at: Option<DateTime<Utc>>,
    nodes: i32,
    silent: i32,
    online: i32,
    problem: Option<String>,
    devices_problem: Option<String>,
    networks: IpBookState,
    threshold: i32,
    interval_minutes: i64,
    keep_days: i64,
    open: i64,
    done: i64,
    skipped: usize,
    offset_minutes: i32,
}

async fn state(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<StateView>, WebError> {
    look(&admin)?;
    let settings = settings(&ctx);
    let networks = ctx.core.ip_book().await?;
    let mut conn = ctx.store.conn().await?;
    let round = store::round_state(&mut conn).await?;
    let (open, done) = store::case_counts(&mut conn, settings.threshold).await?;
    Ok(Json(StateView {
        since: round.since,
        started_at: round.started_at,
        checked_at: round.finished_at,
        nodes: round.nodes,
        silent: round.nodes_silent,
        online: round.online,
        problem: round.problem,
        devices_problem: round.devices_problem,
        networks,
        threshold: settings.threshold,
        interval_minutes: settings.interval.num_minutes(),
        keep_days: settings.keep.num_days(),
        open,
        done,
        skipped: store::skips(&mut conn).await?.len(),
        offset_minutes: offset_minutes(&mut conn).await?,
    }))
}

#[derive(Serialize)]
struct PreviewView {
    since: Option<DateTime<Utc>>,
    week: Vec<Forecast>,
    month: Vec<Forecast>,
}

async fn preview(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<PreviewView>, WebError> {
    look(&admin)?;
    let range = (
        i32::try_from(THRESHOLD_RANGE.0).unwrap_or_default(),
        i32::try_from(THRESHOLD_RANGE.1).unwrap_or_default(),
    );
    let mut conn = ctx.store.conn().await?;
    let offset = round::offset(&mut conn).await?;
    let found = store::forecasts(&mut conn, ctx.core.now(), offset, range).await?;
    Ok(Json(PreviewView {
        since: store::round_state(&mut conn).await?.since,
        week: found.week,
        month: found.month,
    }))
}

#[derive(Serialize)]
struct MeasureView {
    id: i64,
    step: Step,
    at: DateTime<Utc>,
    done: bool,
    until: Option<DateTime<Utc>>,
    closed_at: Option<DateTime<Utc>>,
    close_reason: Option<String>,
}

impl From<Measure> for MeasureView {
    fn from(measure: Measure) -> Self {
        MeasureView {
            id: measure.id,
            step: measure.step,
            at: measure.done_at.unwrap_or(measure.created_at),
            done: measure.done_at.is_some(),
            until: measure.due_at.filter(|_| measure.holding()),
            closed_at: measure.closed_at,
            close_reason: measure.close_reason,
        }
    }
}

#[derive(Serialize)]
struct CaseView {
    #[serde(flatten)]
    case: Case,
    client: Option<ClientPerson>,
    measure: Option<MeasureView>,
}

async fn views(db: &mut impl Db, cases: Vec<Case>) -> Result<Vec<CaseView>, WebError> {
    let people = people(db, cases.iter().map(|case| case.client_id)).await?;
    let ids: Vec<i64> = cases.iter().map(|case| case.subscription_id).collect();
    let mut taken = measure_store::latest(db, &ids).await?;
    Ok(cases
        .into_iter()
        .map(|case| CaseView {
            client: people.get(&ClientId(case.client_id)).cloned(),
            measure: taken.remove(&case.subscription_id).map(MeasureView::from),
            case,
        })
        .collect())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Shown {
    #[default]
    Open,
    Done,
}

#[derive(Deserialize)]
struct CasesQuery {
    #[serde(default)]
    state: Shown,
    #[serde(default)]
    after: Option<i64>,
}

#[derive(Serialize)]
struct CasesView {
    items: Vec<CaseView>,
    next: Option<i64>,
}

async fn cases(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<CasesQuery>,
) -> Result<Json<CasesView>, WebError> {
    look(&admin)?;
    let filter = match query.state {
        Shown::Open => Filter::Open,
        Shown::Done => Filter::Done,
    };
    let from = query.after.unwrap_or(0).clamp(0, 1_000_000);
    let mut conn = ctx.store.conn().await?;
    let mut found =
        store::cases(&mut conn, filter, settings(&ctx).threshold, PAGE + 1, from).await?;
    let next = (found.len() as i64 > PAGE).then_some(from + PAGE);
    found.truncate(PAGE as usize);
    Ok(Json(CasesView {
        items: views(&mut conn, found).await?,
        next,
    }))
}

#[derive(Serialize)]
struct DeviceView {
    name: Option<String>,
    hwid: Option<String>,
    owners: Vec<OwnerView>,
}

#[derive(Serialize)]
struct OwnerView {
    client_id: i64,
    client: Option<ClientPerson>,
    active: bool,
}

async fn devices(db: &mut impl Db, owners: Vec<DeviceOwner>) -> Result<Vec<DeviceView>, WebError> {
    let people = people(db, owners.iter().map(|owner| owner.client_id)).await?;
    let mut out: BTreeMap<String, DeviceView> = BTreeMap::new();
    for owner in owners {
        let device = out.entry(owner.device).or_insert_with(|| DeviceView {
            name: owner.model.or(owner.platform),
            hwid: owner.hwid,
            owners: Vec::new(),
        });
        device.owners.push(OwnerView {
            client_id: owner.client_id,
            client: people.get(&ClientId(owner.client_id)).cloned(),
            active: matches!(owner.status.as_deref(), Some("active" | "limited")),
        });
    }
    Ok(out.into_values().collect())
}

#[derive(Deserialize)]
struct CaseQuery {
    #[serde(default)]
    hours: Option<i64>,
}

#[derive(Serialize)]
struct CaseDetails {
    #[serde(flatten)]
    view: CaseView,
    evidence: Evidence,
    devices: Vec<DeviceView>,
    networks_ready: bool,
    keep_days: i64,
    offset_minutes: i32,
}

async fn found(db: &mut impl Db, id: i64) -> Result<Case, WebError> {
    Ok(store::case(db, id)
        .await?
        .ok_or(ModuleError::NotFound("подозрение"))?)
}

async fn case(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Query(query): Query<CaseQuery>,
) -> Result<Json<CaseDetails>, WebError> {
    look(&admin)?;
    let settings = settings(&ctx);
    let now = ctx.core.now();
    let hours = query
        .hours
        .unwrap_or(24)
        .clamp(1, KEEP_RANGE.1 * 24)
        .min(settings.keep.num_hours());
    let from = now - Duration::hours(hours);
    let mut conn = ctx.store.conn().await?;
    let case = found(&mut conn, id).await?;
    let seen = store::seen(&mut conn, id, from).await?;
    let mut history = conn
        .client_ips()
        .by_subscription(SubscriptionId(id), from)
        .await?;
    history.truncate(HISTORY_MAX);
    let mut ips: Vec<IpAddr> = seen
        .iter()
        .map(|seen| seen.ip)
        .chain(history.iter().map(|known| known.ip))
        .collect();
    ips.sort_unstable();
    ips.dedup();
    let clients = conn
        .client_ips()
        .clients_on(&ips, now - Duration::hours(CLIENTS_PER_IP_HOURS))
        .await?;
    let episodes = store::episodes(&mut conn, id, from).await?;
    let nodes = store::node_names(&mut conn).await?;
    let round = store::round_state(&mut conn).await?;
    let owners = store::device_owners(&mut conn, id).await?;
    let devices = devices(&mut conn, owners).await?;
    let offset_minutes = offset_minutes(&mut conn).await?;
    let view = views(&mut conn, vec![case])
        .await?
        .pop()
        .ok_or(ModuleError::NotFound("подозрение"))?;
    drop(conn);
    let networks: HashMap<IpAddr, _> = ips
        .iter()
        .copied()
        .zip(ctx.core.ip_networks(&ips).await?)
        .collect();
    let book = ctx.core.ip_book().await?;
    Ok(Json(CaseDetails {
        evidence: evidence::evidence(&Facts {
            from,
            to: now,
            gap: settings.window(),
            checked_at: round
                .finished_at
                .filter(|at| *at >= now - settings.window()),
            seen: &seen,
            history: &history,
            networks: &networks,
            clients: &clients,
            nodes: &nodes,
            episodes: &episodes,
        }),
        view,
        devices,
        networks_ready: book.ready,
        keep_days: settings.keep.num_days(),
        offset_minutes,
    }))
}

#[derive(Serialize)]
struct Done {
    ok: bool,
}

const DONE: Json<Done> = Json(Done { ok: true });

#[derive(Deserialize)]
struct WarnBody {
    text: String,
}

async fn warn(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<WarnBody>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    let case = {
        let mut conn = ctx.store.conn().await?;
        found(&mut conn, id).await?
    };
    ctx.core
        .message_client(ClientId(case.client_id), &body.text, admin)
        .await?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    store::decide(
        &mut tx,
        id,
        Decision::Warned,
        Some(now + Duration::hours(store::WARNED_HOURS)),
        admin,
        now,
    )
    .await?;
    tx.audit()
        .record(&entry(
            admin,
            "antishare.warned",
            case.client_id,
            serde_json::json!({ "subscription_id": id, "score": case.score }),
        ))
        .await?;
    tx.commit().await?;
    Ok(DONE)
}

async fn drop_connections(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    {
        let mut conn = ctx.store.conn().await?;
        found(&mut conn, id).await?;
    }
    ctx.core
        .drop_connections(SubscriptionId(id), Some(admin))
        .await?;
    let mut conn = ctx.store.conn().await?;
    store::dropped(&mut conn, id, ctx.core.now()).await?;
    Ok(DONE)
}

#[derive(Deserialize)]
struct DismissBody {
    days: i64,
}

async fn dismiss(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<DismissBody>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    if !DISMISS_DAYS.contains(&body.days) {
        return Err(WebError::rejected(
            "antishare.days",
            "не показывать можно 7 или 30 дней",
        ));
    }
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let case = found(&mut tx, id).await?;
    store::decide(
        &mut tx,
        id,
        Decision::Dismissed,
        Some(now + Duration::days(body.days)),
        admin,
        now,
    )
    .await?;
    tx.audit()
        .record(&entry(
            admin,
            "antishare.dismissed",
            case.client_id,
            serde_json::json!({ "subscription_id": id, "days": body.days }),
        ))
        .await?;
    tx.commit().await?;
    measures::forgive(&ctx, &[id], admin).await?;
    Ok(DONE)
}

async fn again(ctx: &ModuleContext, db: &mut impl Db, ids: &[i64]) -> Result<(), WebError> {
    let refresh = round::refresh(db, &settings(ctx), ctx.core.now()).await?;
    store::refresh_cases(db, ids, &refresh).await?;
    Ok(())
}

async fn reopen(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let case = found(&mut tx, id).await?;
    let mut ids = vec![id];
    if case.decision == Some(Decision::Skipped) {
        ids = store::cases_of(&mut tx, case.client_id).await?;
        store::unskip(&mut tx, case.client_id).await?;
    }
    store::reopen(&mut tx, id).await?;
    again(&ctx, &mut tx, &ids).await?;
    tx.audit()
        .record(&entry(
            admin,
            "antishare.reopened",
            case.client_id,
            serde_json::json!({ "subscription_id": id }),
        ))
        .await?;
    tx.commit().await?;
    Ok(DONE)
}

#[derive(Serialize)]
struct ClientView {
    skipped: bool,
    cases: Vec<CaseView>,
    suspended: Vec<SuspendedView>,
}

#[derive(Serialize)]
struct SuspendedView {
    id: i64,
    subscription_id: i64,
    until: Option<DateTime<Utc>>,
}

async fn client(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<ClientView>, WebError> {
    look(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let cases = store::client_cases(&mut conn, ClientId(id), settings(&ctx).threshold).await?;
    Ok(Json(ClientView {
        skipped: store::is_skipped(&mut conn, id).await?,
        cases: views(&mut conn, cases).await?,
        suspended: measure_store::holding_client(&mut conn, id)
            .await?
            .into_iter()
            .map(|measure| SuspendedView {
                id: measure.id,
                subscription_id: measure.subscription_id,
                until: measure.due_at,
            })
            .collect(),
    }))
}

#[derive(Serialize)]
struct SkipView {
    client_id: i64,
    client: Option<ClientPerson>,
    created_at: DateTime<Utc>,
}

async fn skips(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Vec<SkipView>>, WebError> {
    look(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let list = store::skips(&mut conn).await?;
    let people = people(&mut conn, list.iter().map(|skip| skip.client_id)).await?;
    Ok(Json(
        list.into_iter()
            .map(|skip| SkipView {
                client: people.get(&ClientId(skip.client_id)).cloned(),
                client_id: skip.client_id,
                created_at: skip.created_at,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
struct SkipBody {
    client_id: i64,
}

async fn skip(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<SkipBody>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    let client = tx.clients().get(ClientId(body.client_id)).await?;
    let ids = store::cases_of(&mut tx, client.id.0).await?;
    if store::skip(&mut tx, client.id.0, admin, now).await? {
        for id in &ids {
            store::decide(&mut tx, *id, Decision::Skipped, None, admin, now).await?;
        }
        tx.audit()
            .record(&entry(
                admin,
                "antishare.skipped",
                client.id.0,
                serde_json::json!({}),
            ))
            .await?;
    }
    tx.commit().await?;
    measures::forgive(&ctx, &ids, admin).await?;
    Ok(DONE)
}

async fn unskip(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client): Path<i64>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let ids = store::cases_of(&mut tx, client).await?;
    if store::unskip(&mut tx, client).await? {
        again(&ctx, &mut tx, &ids).await?;
        tx.audit()
            .record(&entry(
                admin,
                "antishare.unskipped",
                client,
                serde_json::json!({}),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(DONE)
}

#[derive(Serialize)]
struct MeasuresView {
    score: i32,
    warn: bool,
    drop: bool,
    suspend: bool,
    hours: u32,
    pause_hours: u32,
    spare_paying: bool,
    hourly: u32,
    halted_at: Option<DateTime<Utc>>,
    waiting: usize,
    suspended: i64,
    month: Vec<Forecast>,
    since: Option<DateTime<Utc>>,
}

async fn measures_view(ctx: &ModuleContext) -> Result<Json<MeasuresView>, WebError> {
    let settings = settings(ctx);
    let now = ctx.core.now();
    let mut conn = ctx.store.conn().await?;
    let offset = round::offset(&mut conn).await?;
    let rules = Measures::load(&mut conn).await?;
    let waiting = match rules.halted {
        Some(_) => measures::waiting(&mut conn, &settings, now).await?,
        None => 0,
    };
    Ok(Json(MeasuresView {
        score: rules.score(&settings),
        warn: rules.warn,
        drop: rules.drop,
        suspend: rules.suspend,
        hours: rules.hours,
        pause_hours: rules.pause_hours,
        spare_paying: rules.spare_paying,
        hourly: rules.hourly,
        halted_at: rules.halted.map(|halt| halt.at),
        waiting,
        suspended: measure_store::holding_count(&mut conn).await?,
        month: store::measure_forecast(&mut conn, now, offset, measures::SCORE_RANGE).await?,
        since: store::round_state(&mut conn).await?.since,
    }))
}

async fn measures_state(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<MeasuresView>, WebError> {
    look(&admin)?;
    measures_view(&ctx).await
}

#[derive(Serialize)]
struct TargetView {
    subscription_id: i64,
    client_id: i64,
    client: Option<ClientPerson>,
    score: i32,
    paying: bool,
}

#[derive(Serialize)]
struct MeasuresPreview {
    confirm: bool,
    now: usize,
    now_paying: usize,
    month: u32,
    month_paying: u32,
    clients: Vec<TargetView>,
}

async fn preview_measures(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<MeasuresInput>,
) -> Result<Json<MeasuresPreview>, WebError> {
    look(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let found = measures::preview(&mut conn, &settings(&ctx), &body, ctx.core.now()).await?;
    let mut clients: HashMap<i64, bool> = HashMap::new();
    for target in &found.now {
        *clients.entry(target.client_id).or_default() |= target.paying;
    }
    let shown = &found.now[..found.now.len().min(PREVIEW_CLIENTS)];
    let people = people(&mut conn, shown.iter().map(|target| target.client_id)).await?;
    Ok(Json(MeasuresPreview {
        confirm: found.confirm,
        now: clients.len(),
        now_paying: clients.values().filter(|paying| **paying).count(),
        month: found.month.clients,
        month_paying: found.month.paying,
        clients: shown
            .iter()
            .map(|target| TargetView {
                subscription_id: target.subscription_id,
                client_id: target.client_id,
                client: people.get(&ClientId(target.client_id)).cloned(),
                score: target.score,
                paying: target.paying,
            })
            .collect(),
    }))
}

async fn save_measures(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<MeasuresInput>,
) -> Result<Json<MeasuresView>, WebError> {
    let admin = act(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let change = measures::change(&mut tx, &settings(&ctx), &body, admin, ctx.core.now()).await?;
    if change == Change::Unconfirmed {
        return Err(WebError::new(
            StatusCode::CONFLICT,
            "antishare.confirm_required",
            "Мера коснётся клиентов: подтвердите, что её нужно включить",
        ));
    }
    tx.commit().await?;
    measures_view(&ctx).await
}

async fn resume_measures(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<MeasuresView>, WebError> {
    let admin = act(&admin)?;
    let mut tx = ctx.store.begin().await?;
    measures::resume(&mut tx, &settings(&ctx), admin, ctx.core.now()).await?;
    tx.commit().await?;
    measures_view(&ctx).await
}

async fn lift(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Done>, WebError> {
    let admin = act(&admin)?;
    if !measures::give_back(&ctx, id, admin).await? {
        return Err(WebError::rejected(
            "antishare.not_suspended",
            "Подписка уже работает: доступ вернули или срок вышел",
        ));
    }
    Ok(DONE)
}

#[derive(Deserialize)]
struct GeographyQuery {
    #[serde(default)]
    period: Period,
}

#[derive(Serialize)]
struct GeographyView {
    #[serde(flatten)]
    found: Geography,
    since: Option<DateTime<Utc>>,
    keep_days: i64,
    ready: bool,
    problem: Option<String>,
}

async fn geography(
    State((ctx, shelf)): State<(ModuleContext, Arc<geo::Shelf>)>,
    admin: Admin,
    Query(query): Query<GeographyQuery>,
) -> Result<Json<GeographyView>, WebError> {
    look(&admin)?;
    let settings = settings(&ctx);
    let book = ctx.core.ip_book().await?;
    let since = {
        let mut conn = ctx.store.conn().await?;
        store::round_state(&mut conn).await?.since
    };
    let tally = shelf.tally(&ctx, &settings, book.loaded_at).await?;
    Ok(Json(GeographyView {
        found: tally.shown(query.period),
        since,
        keep_days: settings.keep.num_days(),
        ready: book.ready,
        problem: book.problem,
    }))
}
