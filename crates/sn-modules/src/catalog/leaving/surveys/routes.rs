use super::body::{
    Body, NOTE_MAX, OPTIONS_MAX, OPTIONS_MIN, Occasion, QUESTION_MAX, QUESTIONS_MAX, THANKS_MAX,
    TITLE_MAX, Template, clean_title, templates,
};
use super::report::{self, Report};
use super::store::{self, PAUSE_KEY, PAUSE_MAX, PeopleFilter, Person, Survey};
use crate::catalog::broadcast::{self, Audience, BUTTON_TEXT_MAX, Channel};
use crate::catalog::db_now;
use crate::catalog::leaving::{english_on, form, routes as leaving, store as why};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;
use sn_store::Db;

const PAGE: i64 = 50;
const SURVEYS_MAX: i64 = 50;
const DAYS_MAX: i32 = 365;
const REPORT_DAYS_MAX: i64 = 3660;
const SAMPLES: i64 = 3;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/switch", put(switch))
        .route("/surveys", get(list).post(create))
        .route("/surveys/pause", put(pause))
        .route("/surveys/{id}", get(one).put(save).delete(remove))
        .route("/surveys/{id}/enabled", put(enable))
        .route("/surveys/{id}/copy", post(copy))
        .route("/surveys/{id}/report", get(report))
        .route("/surveys/{id}/people", get(people))
        .route("/surveys/{id}/export", get(export))
        .route("/surveys/{id}/skipped", post(skipped))
        .with_state(ctx)
}

fn rejected(message: impl Into<String>) -> WebError {
    WebError::rejected("survey.invalid", message)
}

fn conflict(code: &'static str, message: impl Into<String>) -> WebError {
    WebError::new(StatusCode::CONFLICT, code, message)
}

#[derive(Serialize)]
struct Limits {
    questions: usize,
    options_min: usize,
    options_max: usize,
    question: usize,
    note: usize,
    option: usize,
    thanks: usize,
    title: usize,
    days: i32,
    pause: i32,
    answer_days: i64,
    words: usize,
}

const LIMITS: Limits = Limits {
    questions: QUESTIONS_MAX,
    options_min: OPTIONS_MIN,
    options_max: OPTIONS_MAX,
    question: QUESTION_MAX,
    note: NOTE_MAX,
    option: BUTTON_TEXT_MAX,
    thanks: THANKS_MAX,
    title: TITLE_MAX,
    days: DAYS_MAX,
    pause: PAUSE_MAX,
    answer_days: store::ANSWER_DAYS,
    words: super::WORDS_MAX,
};

#[derive(Serialize)]
struct WhyRow {
    enabled: bool,
    days: u16,
    asked: i64,
    answered: i64,
}

#[derive(Serialize)]
struct ListView {
    why: WhyRow,
    surveys: Vec<Survey>,
    pause_days: i32,
    english: bool,
    broadcasts: bool,
    templates: Vec<Template>,
    limits: Limits,
}

async fn listing(ctx: &ModuleContext) -> Result<ListView, WebError> {
    let mut conn = ctx.store.conn().await?;
    let whole = why::Span {
        from: None,
        to: None,
        offset_seconds: 0,
    };
    let rows = why::counts(&mut conn, whole).await?;
    let form = form::load(&mut conn).await?;
    let total = leaving::summary(&rows, &form);
    Ok(ListView {
        why: WhyRow {
            enabled: why::switched_on(&mut conn).await?,
            days: form.days,
            asked: total.asked,
            answered: total.answered,
        },
        surveys: store::list(&mut conn).await?,
        pause_days: store::pause_days(&mut conn).await?,
        english: english_on(&mut conn).await?,
        broadcasts: ctx.core.module_enabled(ModuleId::Broadcast),
        templates: templates(),
        limits: LIMITS,
    })
}

async fn list(State(ctx): State<ModuleContext>, admin: Admin) -> Result<Json<ListView>, WebError> {
    leaving::reads(&admin)?;
    Ok(Json(listing(&ctx).await?))
}

#[derive(Deserialize)]
struct SwitchBody {
    enabled: bool,
}

async fn switch(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<SwitchBody>,
) -> Result<Json<ListView>, WebError> {
    leaving::writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    if why::switch(&mut tx, body.enabled).await? {
        let action = if body.enabled {
            "leaving.switched_on"
        } else {
            "leaving.switched_off"
        };
        tx.audit()
            .record(&leaving::audit(&admin, action, serde_json::json!({})))
            .await?;
    }
    tx.commit().await?;
    Ok(Json(listing(&ctx).await?))
}

#[derive(Deserialize)]
struct PauseBody {
    days: i32,
}

async fn pause(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<PauseBody>,
) -> Result<Json<ListView>, WebError> {
    leaving::writes(&admin)?;
    if !(0..=PAUSE_MAX).contains(&body.days) {
        return Err(rejected(format!(
            "Не чаще одного опроса: число дней от 0 до {PAUSE_MAX}"
        )));
    }
    let mut tx = ctx.store.begin().await?;
    let was = store::pause_days(&mut tx).await?;
    if was != body.days {
        tx.settings()
            .set_as(PAUSE_KEY, &body.days, Some(admin.0.admin_id))
            .await?;
        tx.audit()
            .record(&leaving::audit(
                &admin,
                "survey.pause_saved",
                serde_json::json!({ "from": was, "to": body.days }),
            ))
            .await?;
    }
    tx.commit().await?;
    Ok(Json(listing(&ctx).await?))
}

#[derive(Deserialize)]
struct SurveyBody {
    title: String,
    occasion: Occasion,
    days: i32,
    #[serde(default)]
    version: Option<i32>,
    body: Body,
}

struct Checked {
    title: String,
    occasion: Occasion,
    days: i32,
    body: Body,
}

impl SurveyBody {
    fn check(self, earlier: &[Body]) -> Result<Checked, WebError> {
        if !(1..=DAYS_MAX).contains(&self.days) {
            return Err(rejected(format!(
                "Когда спрашивать: число дней от 1 до {DAYS_MAX}"
            )));
        }
        Ok(Checked {
            title: clean_title(&self.title)?,
            occasion: self.occasion,
            days: self.days,
            body: self.body.check(earlier)?,
        })
    }
}

fn details(survey: &Survey) -> serde_json::Value {
    serde_json::json!({
        "title": survey.title,
        "questions": survey.body.questions.len(),
        "occasion": survey.occasion,
    })
}

async fn note(
    db: &mut impl Db,
    admin: &Admin,
    action: &str,
    survey: &Survey,
) -> Result<(), WebError> {
    db.audit()
        .record(&leaving::audit(admin, action, details(survey)))
        .await?;
    Ok(())
}

async fn room(db: &mut impl Db) -> Result<(), WebError> {
    if store::total(db).await? >= SURVEYS_MAX {
        return Err(rejected(format!(
            "Опросов уже {SURVEYS_MAX}: удалите ненужные"
        )));
    }
    Ok(())
}

async fn create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<SurveyBody>,
) -> Result<Json<Survey>, WebError> {
    leaving::writes(&admin)?;
    let new = body.check(&[])?;
    let mut tx = ctx.store.begin().await?;
    room(&mut tx).await?;
    let id = store::create(&mut tx, &new.title, new.occasion, new.days, &new.body).await?;
    let survey = store::get(&mut tx, id).await?;
    note(&mut tx, &admin, "survey.created", &survey).await?;
    tx.commit().await?;
    Ok(Json(survey))
}

async fn one(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Survey>, WebError> {
    leaving::reads(&admin)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(store::get(&mut conn, id).await?))
}

async fn no_rival(db: &mut impl Db, id: i64, occasion: Occasion) -> Result<(), WebError> {
    match store::rival(db, id, occasion).await? {
        Some(title) => Err(conflict(
            "survey.rival",
            format!("Для этого повода уже включён опрос «{title}». Сначала выключите его"),
        )),
        None => Ok(()),
    }
}

async fn save(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<SurveyBody>,
) -> Result<Json<Survey>, WebError> {
    leaving::writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    store::lock(&mut tx, id).await?;
    let current = store::get(&mut tx, id).await?;
    if body.version.is_some_and(|v| v != current.version) {
        return Err(conflict(
            "survey.changed",
            "Опрос уже изменили в другом окне. Обновите страницу",
        ));
    }
    let earlier = if current.locked {
        store::versions(&mut tx, id).await?
    } else {
        Vec::new()
    };
    let new = body.check(&earlier)?;
    if new.occasion != current.occasion {
        if store::sending(&mut tx, id).await? {
            return Err(busy());
        }
        if current.enabled {
            no_rival(&mut tx, id, new.occasion).await?;
        }
    }
    store::update(
        &mut tx,
        &current,
        &new.title,
        new.occasion,
        new.days,
        &new.body,
    )
    .await?;
    if new.occasion != current.occasion {
        store::drop_waiting(&mut tx, id).await?;
        if current.enabled {
            store::enable(&mut tx, id).await?;
        }
    }
    let survey = store::get(&mut tx, id).await?;
    note(&mut tx, &admin, "survey.saved", &survey).await?;
    tx.commit().await?;
    Ok(Json(survey))
}

fn busy() -> WebError {
    conflict(
        "survey.sending",
        "Рассылка с этим опросом идёт или запланирована. Дождитесь конца или остановите её",
    )
}

async fn enable(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<SwitchBody>,
) -> Result<Json<Survey>, WebError> {
    leaving::writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    store::lock(&mut tx, id).await?;
    let current = store::get(&mut tx, id).await?;
    if current.enabled != body.enabled {
        if body.enabled {
            no_rival(&mut tx, id, current.occasion).await?;
            store::enable(&mut tx, id).await?;
            note(&mut tx, &admin, "survey.enabled", &current).await?;
        } else {
            if store::mailing(&mut tx, id).await? {
                return Err(busy());
            }
            store::disable(&mut tx, id).await?;
            note(&mut tx, &admin, "survey.disabled", &current).await?;
        }
    }
    let survey = store::get(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(survey))
}

async fn copy(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Survey>, WebError> {
    leaving::writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    room(&mut tx).await?;
    let source = store::get(&mut tx, id).await?;
    let title: String = format!("{} (копия)", source.title)
        .chars()
        .take(TITLE_MAX)
        .collect();
    let id = store::create(&mut tx, &title, source.occasion, source.days, &source.body).await?;
    let survey = store::get(&mut tx, id).await?;
    note(&mut tx, &admin, "survey.created", &survey).await?;
    tx.commit().await?;
    Ok(Json(survey))
}

async fn remove(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<StatusCode, WebError> {
    leaving::writes(&admin)?;
    let mut tx = ctx.store.begin().await?;
    store::lock(&mut tx, id).await?;
    let survey = store::get(&mut tx, id).await?;
    if store::sending(&mut tx, id).await? {
        return Err(busy());
    }
    store::delete(&mut tx, id).await?;
    note(&mut tx, &admin, "survey.deleted", &survey).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
struct PeriodQuery {
    days: Option<i64>,
}

async fn since(db: &mut impl Db, days: Option<i64>) -> Result<Option<DateTime<Utc>>, WebError> {
    Ok(match days {
        Some(days) => Some(db_now(db).await? - Duration::days(days.clamp(1, REPORT_DAYS_MAX))),
        None => None,
    })
}

#[derive(Serialize)]
struct Sample {
    question: String,
    items: Vec<Person>,
}

#[derive(Serialize)]
struct ReportView {
    #[serde(flatten)]
    report: Report,
    samples: Vec<Sample>,
    names_in_file: bool,
}

async fn report(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Query(query): Query<PeriodQuery>,
) -> Result<Json<ReportView>, WebError> {
    leaving::reads(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let from = since(&mut conn, query.days).await?;
    let versions = store::versions(&mut conn, id).await?;
    if versions.is_empty() {
        return Err(sn_store::StoreError::NotFound("опрос").into());
    }
    let totals = store::totals(&mut conn, id, from).await?;
    let counts = store::counts(&mut conn, id, from).await?;
    let report = report::summary(&versions, totals, &counts);
    let mut samples = Vec::new();
    for question in &report.questions {
        if question.kind == super::Kind::Text && question.answered > 0 {
            let filter = PeopleFilter {
                question: &question.key,
                option: None,
                from,
            };
            samples.push(Sample {
                question: question.key.clone(),
                items: store::people(&mut conn, id, &filter, 0, SAMPLES).await?,
            });
        }
    }
    Ok(Json(ReportView {
        report,
        samples,
        names_in_file: admin.0.can(Permission::ClientsExport),
    }))
}

#[derive(Deserialize)]
struct PeopleQuery {
    days: Option<i64>,
    question: String,
    option: Option<String>,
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
    Path(id): Path<i64>,
    Query(query): Query<PeopleQuery>,
) -> Result<Json<PeopleView>, WebError> {
    leaving::reads(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let filter = PeopleFilter {
        question: &query.question,
        option: query.option.as_deref(),
        from: since(&mut conn, query.days).await?,
    };
    let page = query.page.unwrap_or(0).clamp(0, 100_000);
    let items = store::people(&mut conn, id, &filter, page, PAGE).await?;
    let total = items.first().map_or(0, |p| p.total);
    Ok(Json(PeopleView {
        total,
        page,
        more: (page + 1) * PAGE < total,
        items,
    }))
}

async fn export(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Query(query): Query<PeriodQuery>,
) -> Result<Response, WebError> {
    leaving::reads(&admin)?;
    let names = admin.0.can(Permission::ClientsExport);
    let mut tx = ctx.store.begin().await?;
    let survey = store::get(&mut tx, id).await?;
    let from = since(&mut tx, query.days).await?;
    let versions = store::versions(&mut tx, id).await?;
    let sheets = store::sheets(&mut tx, id, from).await?;
    let offset = ctx.core.core_settings().remna_offset();
    let table = report::table(&versions, &sheets, names, offset);
    let rows = table.matches("\r\n").count().saturating_sub(1);
    tx.audit()
        .record(&leaving::audit(
            &admin,
            "survey.exported",
            serde_json::json!({ "title": survey.title, "rows": rows, "names": names }),
        ))
        .await?;
    tx.commit().await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"survey-{id}.csv\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        table,
    )
        .into_response())
}

#[derive(Deserialize)]
struct SkippedBody {
    audience: Audience,
    #[serde(default)]
    channel: Channel,
}

#[derive(Serialize)]
struct SkippedView {
    skipped: i64,
}

async fn skipped(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<SkippedBody>,
) -> Result<Json<SkippedView>, WebError> {
    leaving::writes(&admin)?;
    let mut conn = ctx.store.conn().await?;
    let days = store::pause_days(&mut conn).await?;
    let skipped = broadcast::survey_skipped(
        &mut conn,
        body.audience.check()?,
        body.channel,
        &store::ready("c.id", id, days),
    )
    .await?;
    Ok(Json(SkippedView { skipped }))
}
