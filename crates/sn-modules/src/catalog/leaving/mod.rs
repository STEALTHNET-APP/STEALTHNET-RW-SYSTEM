pub mod form;
mod routes;
pub mod store;
pub mod surveys;

pub use form::{Form, Then, is_key, key};
pub use routes::{ReportView, summary};
pub use store::buttons;

use crate::catalog::{broadcast, db_now};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::{Module, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Utc};
use sn_domain::client::{Languages, Locale};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::module::ModuleId;
use sn_domain::settings::keys;
use sn_store::{Db, StoreResult};
use std::collections::HashSet;
use std::time::Duration;
use store::{BatchKey, Left, Window};

pub const PRESS: &str = "lv";
pub const SKIP: &str = "lvs";
pub const TASK: &str = "ask";
pub const EARLIER_TASK: &str = "earlier";
pub const AGAIN_DAYS: i64 = 60;
pub const WORDS_MAX: usize = 1000;
const LATE_HOURS: i64 = 72;
const EVERY_SECS: u64 = 300;
const PORTION: i64 = 500;
const PORTION_PAUSE_SECS: i64 = 20;

pub async fn english_on(db: &mut impl Db) -> StoreResult<bool> {
    Ok(db
        .settings()
        .get(keys::LANGUAGES)
        .await?
        .and_then(|value| serde_json::from_value::<Languages>(value).ok())
        .is_some_and(|languages| languages.english))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    pub asked: usize,
    pub earlier: usize,
    pub more: bool,
}

fn earlier_job() -> JobPayload {
    JobPayload::ModuleTask {
        module: ModuleId::Leaving,
        task: EARLIER_TASK.to_string(),
        payload: serde_json::Value::Null,
    }
}

struct Round<'a> {
    form: &'a Form,
    english: bool,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
    offset: chrono::FixedOffset,
}

impl Round<'_> {
    async fn queue(&self, db: &mut impl Db, people: &[Left]) -> Result<usize, ModuleError> {
        let mut queued = 0;
        for locale in [Locale::Ru, Locale::En] {
            let group: Vec<&Left> = people
                .iter()
                .filter(|p| (locale == Locale::En) == (self.english && p.locale == "en"))
                .collect();
            if group.is_empty() {
                continue;
            }
            let key = BatchKey {
                day: self.now.with_timezone(&self.offset).date_naive(),
                locale,
                since: self.since,
            };
            let batch = store::batch(db, &key, self.form).await?;
            let asked: HashSet<i64> = store::ask(db, batch, &group, self.now)
                .await?
                .into_iter()
                .collect();
            let rows: Vec<(ClientId, i64)> = group
                .iter()
                .filter(|p| asked.contains(&p.client_id))
                .map(|p| (ClientId(p.client_id), p.chat))
                .collect();
            if broadcast::queue_bot(db, batch, &rows).await? > 0 {
                broadcast::open_batch(db, batch, self.now).await?;
            }
            queued += rows.len();
        }
        Ok(queued)
    }
}

pub async fn run(ctx: &ModuleContext) -> Result<Report, ModuleError> {
    let mut report = Report::default();
    let mut tx = ctx.store.begin().await?;
    let Some(since) = store::since(&mut tx).await? else {
        return Ok(report);
    };
    store::drop_stale(&mut tx, since).await?;
    let catch_up = store::running(&mut tx).await?;
    if catch_up.as_ref().is_some_and(|run| run.started_at < since) {
        store::stop_catch_up(&mut tx).await?;
    }
    if !ctx.core.module_enabled(ModuleId::Broadcast) {
        tx.commit().await?;
        return Ok(report);
    }
    let now = db_now(&mut tx).await?;
    let form = form::load(&mut tx).await?;
    let round = Round {
        form: &form,
        english: english_on(&mut tx).await?,
        since,
        now,
        offset: ctx.core.core_settings().remna_offset(),
    };
    let window = Window::fresh(since, form.days, now);
    let people = store::left(&mut tx, window, form.trials, now, PORTION).await?;
    report.asked = round.queue(&mut tx, &people).await?;
    if let Some(run) = catch_up.filter(|run| run.started_at >= since) {
        let window = Window::earlier(run.after, since, form.days, now, Some(run.last_client_id));
        let people = store::left(&mut tx, window, form.trials, now, PORTION).await?;
        report.earlier = round.queue(&mut tx, &people).await?;
        let last = (people.len() as i64 == PORTION)
            .then(|| people.last().map(|p| p.client_id))
            .flatten();
        store::advance_catch_up(&mut tx, last, report.earlier as i64).await?;
        report.more = last.is_some();
    }
    tx.commit().await?;
    Ok(report)
}

pub async fn earlier(ctx: &ModuleContext) -> Result<Report, ModuleError> {
    let report = run(ctx).await?;
    if report.more {
        let mut conn = ctx.store.conn().await?;
        let at = db_now(&mut conn).await? + chrono::Duration::seconds(PORTION_PAUSE_SECS);
        conn.jobs().enqueue(&earlier_job(), Some(at)).await?;
    }
    Ok(report)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Over,
    Thanks(String),
    Reply {
        html: String,
        then: Then,
        subscription: SubscriptionId,
    },
}

pub const fn over(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Спасибо, опрос закончен.",
        Locale::En => "Thank you, the survey is over.",
    }
}

pub const fn skip(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Пропустить",
        Locale::En => "Skip",
    }
}

pub async fn press(
    ctx: &ModuleContext,
    client: ClientId,
    broadcast: i64,
    key: &str,
) -> Result<Said, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Leaving) {
        return Ok(Said::Over);
    }
    let mut tx = ctx.store.begin().await?;
    if !store::switched_on(&mut tx).await? {
        return Ok(Said::Over);
    }
    let Some(shown) = store::shown(&mut tx, broadcast).await? else {
        return Ok(Said::Over);
    };
    let Some(ask) = store::find(&mut tx, broadcast, client).await? else {
        return Ok(Said::Over);
    };
    let Some(option) = shown.options.iter().find(|o| o.key == key) else {
        return Ok(Said::Over);
    };
    match &ask.answer {
        None => store::answer(&mut tx, broadcast, client, &option.key, &option.title).await?,
        Some(given) if *given == option.key && ask.words.is_none() => {}
        Some(_) => return Ok(Said::Thanks(shown.thanks)),
    }
    if option.then != Then::Words {
        surveys::after_leaving(&mut tx, client, broadcast).await?;
    }
    tx.commit().await?;
    Ok(Said::Reply {
        html: option.reply.clone(),
        then: option.then,
        subscription: ask.subscription,
    })
}

pub async fn words(
    ctx: &ModuleContext,
    client: ClientId,
    broadcast: i64,
    text: Option<&str>,
) -> Result<Said, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Leaving) {
        return Ok(Said::Over);
    }
    let mut tx = ctx.store.begin().await?;
    if !store::switched_on(&mut tx).await? {
        return Ok(Said::Over);
    }
    let Some(shown) = store::shown(&mut tx, broadcast).await? else {
        return Ok(Said::Over);
    };
    if let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) {
        let text: String = text.chars().take(WORDS_MAX).collect();
        store::words(&mut tx, broadcast, client, &text).await?;
    }
    if store::find(&mut tx, broadcast, client)
        .await?
        .is_some_and(|ask| ask.answer.is_some())
    {
        surveys::after_leaving(&mut tx, client, broadcast).await?;
    }
    tx.commit().await?;
    Ok(Said::Thanks(shown.thanks))
}

pub struct LeavingModule;

#[async_trait]
impl Module for LeavingModule {
    fn id(&self) -> ModuleId {
        ModuleId::Leaving
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx.clone()).merge(surveys::admin(ctx)))
    }

    fn client_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(surveys::client::routes(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: TASK,
                every: Duration::from_secs(EVERY_SECS),
            },
            ScheduledTask {
                name: surveys::TASK,
                every: Duration::from_secs(surveys::EVERY_SECS),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        if task == surveys::TASK {
            let opened = surveys::run(ctx).await?;
            if opened > 0 {
                tracing::info!(opened, "опросы: новые приглашения");
            }
            return Ok(());
        }
        let report = match task {
            TASK => run(ctx).await?,
            EARLIER_TASK => earlier(ctx).await?,
            _ => {
                return Err(ModuleError::Invalid(format!("у модуля нет задачи {task}")));
            }
        };
        if report.asked + report.earlier > 0 {
            tracing::info!(
                asked = report.asked,
                earlier = report.earlier,
                "почему уходят: вопросы в очереди"
            );
        }
        Ok(())
    }
}
