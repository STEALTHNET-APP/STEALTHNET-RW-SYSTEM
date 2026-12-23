use super::form::{self, DAYS_MAX, FORM_KEY, Form, OPTIONS_MAX, OPTIONS_MIN, REPLY_MAX};
use super::store::{self, CatchUp, CountRow, PeopleFilter, Person, Sending, Span, Window};
use super::{AGAIN_DAYS, english_on};
use crate::catalog::broadcast::BUTTON_TEXT_MAX;
use crate::catalog::db_now;
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use sn_store::{ActorKind, AuditEntry, Db};
use std::collections::{BTreeMap, HashMap};

const PAGE: i64 = 50;
const EARLIER_DAYS: [i64; 4] = [30, 90, 180, 365];
const REPORT_DAYS_MAX: i64 = 3660;
const GROWTH_MIN: i64 = 100;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/state", get(state))
        .route("/form", get(defaults).put(save))
        .route("/report", get(report))
        .route("/people", get(people))
        .route("/earlier", get(earlier).post(start))
        .route("/earlier/stop", post(stop))
        .with_state(ctx)
}

fn person(admin: &Admin) -> Result<(), WebError> {
    if admin.0.api_key.is_some() {
        return Err(WebError::new(
            StatusCode::FORBIDDEN,
            "leaving.admins_only",
            "Ответы клиентов видит только администратор в админке, ключам API они недоступны",
        ));
    }
    Ok(())
}

pub(super) fn reads(admin: &Admin) -> Result<(), WebError> {
    person(admin)?;
    admin.require(Permission::ClientsRead)
}

pub(super) fn writes(admin: &Admin) -> Result<(), WebError> {
    reads(admin)?;
    admin.require(Permission::Broadcast)
}

pub(super) fn audit(admin: &Admin, action: &str, details: serde_json::Value) -> AuditEntry {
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

#[derive(Serialize)]
struct Limits {
    days: u16,
    options_min: usize,
    options_max: usize,
    title: usize,
    reply: usize,
    again_days: i64,
    earlier_days: [i64; 4],
}

#[derive(Serialize)]
struct EarlierRun {
    #[serde(flatten)]
    run: CatchUp,
    #[serde(flatten)]
    sending: Sending,
    wait: Option<String>,
}

#[derive(Serialize)]
struct StateView {
    form: Form,
    english: bool,
    broadcasts: bool,
    earlier: Option<EarlierRun>,
    limits: Limits,
}

async fn wait_reason(
    ctx: &ModuleContext,
    db: &mut impl Db,
    sending: &Sending,
) -> Result<Option<String>, WebError> {
    if sending.waiting == 0 {
        return Ok(None);
    }
    if ctx.core.core_settings().maintenance.enabled {
        return Ok(Some(
            "Идут технические работы: вопрос уйдёт, когда они закончатся".into(),
        ));
    }
    let obstacle = store::obstacle(db).await?.unwrap_or_default();
    let retry = sending
        .error
        .as_ref()
        .map(|error| format!("{error}, пробуем ещё раз"));
    Ok(obstacle.notice.or(retry).or_else(|| {
        obstacle
            .behind
            .then(|| "Сначала уйдёт рассылка, которая отправляется сейчас".into())
    }))
}

async fn earlier_run(
    ctx: &ModuleContext,
    db: &mut impl Db,
) -> Result<Option<EarlierRun>, WebError> {
    let Some(run) = store::catch_up(db).await? else {
        return Ok(None);
    };
    let sending = store::sending(db).await?;
    let wait = wait_reason(ctx, db, &sending).await?;
    Ok(Some(EarlierRun { run, sending, wait }))
}

async fn view(ctx: &ModuleContext) -> Result<StateView, WebError> {
    let mut conn = ctx.store.conn().await?;
    Ok(StateView {
        form: form::load(&mut conn).await?,
        english: english_on(&mut conn).await?,
        broadcasts: ctx.core.module_enabled(ModuleId::Broadcast),
        earlier: earlier_run(ctx, &mut conn).await?,
        limits: Limits {
            days: DAYS_MAX,
            options_min: OPTIONS_MIN,
            options_max: OPTIONS_MAX,
            title: BUTTON_TEXT_MAX,
            reply: REPLY_MAX,
            again_days: AGAIN_DAYS,
            earlier_days: EARLIER_DAYS,
        },
    })
}

async fn state(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<StateView>, WebError> {
    reads(&admin)?;
    Ok(Json(view(&ctx).await?))
}

async fn defaults(admin: Admin) -> Result<Json<Form>, WebError> {
    reads(&admin)?;
    Ok(Json(Form::default()))
}

async fn save(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<Form>,
) -> Result<Json<StateView>, WebError> {
    writes(&admin)?;
    let form = body.check()?;
    let mut tx = ctx.store.begin().await?;
    tx.settings()
        .set_as(FORM_KEY, &form, Some(admin.0.admin_id))
        .await?;
    tx.audit()
        .record(&audit(
            &admin,
            "leaving.form_saved",
            serde_json::json!({ "options": form.options.len(), "days": form.days, "trials": form.trials }),
        ))
        .await?;
    tx.commit().await?;
    Ok(Json(view(&ctx).await?))
}

#[derive(Deserialize, Default)]
struct PeriodQuery {
    days: Option<i64>,
}

async fn span(ctx: &ModuleContext, db: &mut impl Db, days: Option<i64>) -> Result<Span, WebError> {
    let from = match days {
        Some(days) => Some(db_now(db).await? - Duration::days(days.clamp(1, REPORT_DAYS_MAX))),
        None => None,
    };
    Ok(Span {
        from,
        to: None,
        offset_seconds: ctx.core.core_settings().remna_offset().local_minus_utc(),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Slice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tariff_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tariff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub month: Option<NaiveDate>,
    pub asked: i64,
    pub answered: i64,
    pub answers: BTreeMap<String, i64>,
}

impl Slice {
    fn add(&mut self, row: &CountRow) {
        self.asked += row.asked;
        if let Some(answer) = &row.answer {
            self.answered += row.asked;
            *self.answers.entry(answer.clone()).or_default() += row.asked;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AnswerCount {
    pub key: String,
    pub title: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportView {
    pub asked: i64,
    pub answered: i64,
    pub answers: Vec<AnswerCount>,
    pub tariffs: Vec<Slice>,
    pub months: Vec<Slice>,
}

pub fn summary(rows: &[CountRow], form: &Form) -> ReportView {
    let mut total = Slice::default();
    let mut titles: HashMap<&str, &str> = HashMap::new();
    let mut tariffs: BTreeMap<Option<i64>, Slice> = BTreeMap::new();
    let mut months: BTreeMap<NaiveDate, Slice> = BTreeMap::new();
    for row in rows {
        total.add(row);
        if let (Some(key), Some(title)) = (&row.answer, &row.title) {
            titles.entry(key).or_insert(title);
        }
        let tariff = tariffs.entry(row.tariff_id).or_insert_with(|| Slice {
            tariff_id: Some(row.tariff_id.unwrap_or(0)),
            tariff: Some(
                row.tariff
                    .clone()
                    .unwrap_or_else(|| "Без тарифа".to_string()),
            ),
            ..Slice::default()
        });
        tariff.add(row);
        months
            .entry(row.month)
            .or_insert_with(|| Slice {
                month: Some(row.month),
                ..Slice::default()
            })
            .add(row);
    }
    for option in &form.options {
        titles.insert(&option.key, &option.title.ru);
    }
    let mut answers: Vec<AnswerCount> = total
        .answers
        .iter()
        .map(|(key, count)| AnswerCount {
            key: key.clone(),
            title: titles
                .get(key.as_str())
                .unwrap_or(&key.as_str())
                .to_string(),
            count: *count,
        })
        .collect();
    answers.extend(
        form.options
            .iter()
            .filter(|o| !total.answers.contains_key(&o.key))
            .map(|o| AnswerCount {
                key: o.key.clone(),
                title: o.title.ru.clone(),
                count: 0,
            }),
    );
    let place = |key: &str| form.options.iter().position(|o| o.key == key);
    answers.sort_by_key(|a| (-a.count, place(&a.key).unwrap_or(usize::MAX)));
    let mut tariffs: Vec<Slice> = tariffs.into_values().collect();
    tariffs.sort_by_key(|t| (-t.answered, -t.asked));
    ReportView {
        asked: total.asked,
        answered: total.answered,
        answers,
        tariffs,
        months: months.into_values().rev().collect(),
    }
}

async fn report(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<PeriodQuery>,
) -> Result<Json<ReportView>, WebError> {
    reads(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let span = span(&ctx, &mut conn, query.days).await?;
    let rows = store::counts(&mut conn, span).await?;
    let form = form::load(&mut conn).await?;
    Ok(Json(summary(&rows, &form)))
}

#[derive(Deserialize, Default)]
struct PeopleQuery {
    days: Option<i64>,
    answer: Option<String>,
    tariff: Option<i64>,
    month: Option<NaiveDate>,
    #[serde(default)]
    words: bool,
    page: Option<i64>,
}

#[derive(Serialize)]
struct PeopleView {
    total: i64,
    page: i64,
    more: bool,
    items: Vec<Person>,
}

async fn people(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<PeopleQuery>,
) -> Result<Json<PeopleView>, WebError> {
    reads(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let span = span(&ctx, &mut conn, query.days).await?;
    let page = query.page.unwrap_or(0).max(0);
    let filter = PeopleFilter {
        answer: query.answer,
        tariff: query.tariff,
        month: query.month,
        words: query.words,
    };
    let items = store::people(&mut conn, span, &filter, page, PAGE).await?;
    let total = items.first().map_or(0, |p| p.total);
    Ok(Json(PeopleView {
        total,
        page,
        more: (page + 1) * PAGE < total,
        items,
    }))
}

struct Earlier {
    after: DateTime<Utc>,
    total: i64,
    now: DateTime<Utc>,
}

async fn count_earlier(db: &mut impl Db, days: i64) -> Result<Earlier, WebError> {
    if !EARLIER_DAYS.contains(&days) {
        return Err(WebError::rejected(
            "leaving.earlier",
            "За сколько дней: выберите срок из списка",
        ));
    }
    let since = store::since(db).await?.ok_or_else(|| {
        WebError::new(
            StatusCode::CONFLICT,
            "leaving.off",
            "Вопрос «Почему уходят» выключен",
        )
    })?;
    let now = db_now(db).await?;
    let form = form::load(db).await?;
    let after = now - Duration::days(days);
    let window = Window::earlier(after, since, form.days, now, None);
    Ok(Earlier {
        after,
        total: store::left_count(db, window, form.trials, now).await?,
        now,
    })
}

#[derive(Deserialize)]
struct EarlierQuery {
    days: i64,
}

#[derive(Serialize)]
struct EarlierView {
    total: i64,
}

async fn earlier(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<EarlierQuery>,
) -> Result<Json<EarlierView>, WebError> {
    writes(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let found = count_earlier(&mut conn, query.days).await?;
    Ok(Json(EarlierView { total: found.total }))
}

#[derive(Deserialize)]
struct StartBody {
    days: i64,
    expected: i64,
}

async fn start(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<StartBody>,
) -> Result<Json<StateView>, WebError> {
    writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let running = store::catch_up(&mut tx)
        .await?
        .is_some_and(|run| run.state == "running");
    if running {
        return Err(WebError::new(
            StatusCode::CONFLICT,
            "leaving.running",
            "Вопросы ушедшим раньше уже отправляются",
        ));
    }
    let found = count_earlier(&mut tx, body.days).await?;
    if found.total == 0 {
        return Err(WebError::rejected("leaving.nobody", "Спрашивать некого"));
    }
    let expected = body.expected.max(0);
    if found.total > expected.saturating_add(GROWTH_MIN.max(expected / 10)) {
        return Err(WebError::new(
            StatusCode::CONFLICT,
            "leaving.grew",
            format!(
                "Клиентов стало больше: {}. Проверьте число и подтвердите ещё раз",
                found.total
            ),
        ));
    }
    store::start_catch_up(&mut tx, found.after, found.total, found.now).await?;
    tx.audit()
        .record(&audit(
            &admin,
            "leaving.earlier_started",
            serde_json::json!({ "days": body.days, "total": found.total }),
        ))
        .await?;
    tx.commit().await?;
    if let Err(err) = super::earlier(&ctx).await {
        tracing::warn!(error = %err, "почему уходят: вопросы ушедшим раньше поставит фоновая задача");
    }
    Ok(Json(view(&ctx).await?))
}

async fn stop(State(ctx): State<ModuleContext>, admin: Admin) -> Result<Json<StateView>, WebError> {
    writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    let stopped = store::stop_catch_up(&mut tx).await?;
    let canceled = store::cancel_waiting(&mut tx).await?;
    if stopped || canceled > 0 {
        tx.audit()
            .record(&audit(
                &admin,
                "leaving.earlier_stopped",
                serde_json::json!({ "canceled": canceled }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(Json(view(&ctx).await?))
}
