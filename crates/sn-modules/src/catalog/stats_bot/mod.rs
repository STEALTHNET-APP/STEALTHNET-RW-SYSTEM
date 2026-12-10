pub mod request;
mod routes;
pub mod store;

#[cfg(test)]
mod tests;

use crate::catalog::analytics::query::local_day;
use crate::catalog::analytics::{campaigns, offset};
use crate::catalog::db_now;
use crate::catalog::utm::sources;
use crate::context::{ModuleContext, RateLimit};
use crate::error::ModuleError;
use crate::module::Module;
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, FixedOffset, Utc};
use request::{Quick, Span};
use sn_domain::access::same_source;
use sn_domain::module::ModuleId;
use store::{Person, Visitor};

pub const TOKEN_FIELD: &str = "token";
pub const STATUS_KEY: &str = "stats_bot.status";
pub const OFFSET_KEY: &str = "stats_bot.offset";
pub const SOURCE_MAX: usize = 64;
pub const NAME_MAX: usize = 60;
pub const PEOPLE_MAX: i64 = 500;

const FILES_PER_MINUTE: RateLimit = RateLimit {
    scope: "stats_bot",
    limit: 10,
    window_seconds: 60,
};

const HELLOS_PER_MINUTE: RateLimit = RateLimit {
    scope: "stats_bot_start",
    limit: 5,
    window_seconds: 60,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub bytes: Vec<u8>,
    pub name: String,
    pub period: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Silent,
    TooOften,
    Preparing,
    File(Report),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guide {
    pub sources: Vec<String>,
    pub example: String,
    pub zone: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hello {
    Silent,
    Stranger,
    Guide(Guide),
}

fn open(person: Option<Person>) -> Option<Person> {
    person.filter(|p| !p.paused && !p.sources.is_empty())
}

pub fn zone_text(offset: FixedOffset) -> String {
    let minutes = offset.local_minus_utc() / 60;
    let sign = if minutes < 0 { '−' } else { '+' };
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    if rest == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{rest:02}")
    }
}

fn file_name(span: &Span, sources: &[String]) -> String {
    let tag = match sources {
        [one] => one
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect(),
        _ => "sources".to_string(),
    };
    format!(
        "{tag}-{}-{}.xlsx",
        span.from.format("%Y-%m-%d"),
        span.to.format("%Y-%m-%d")
    )
}

async fn report(
    ctx: &ModuleContext,
    person: &Person,
    username: Option<&str>,
    span: Span,
    asked: &[String],
    (now, offset): (DateTime<Utc>, FixedOffset),
) -> Result<Reply, ModuleError> {
    if !ctx
        .core
        .within_rate_limit(FILES_PER_MINUTE, &person.telegram_id.to_string())
        .await?
    {
        return Ok(Reply::TooOften);
    }
    let names = {
        let mut conn = ctx.store.conn().await?;
        sources::spellings(&mut conn, asked).await?
    };
    let (start, end) = span.bounds(offset);
    let Some(mut rows) = campaigns::collect_sources(&ctx.store, start, end, now, &names).await?
    else {
        return Ok(Reply::Preparing);
    };
    sources::drop_twins(&mut rows);
    let bytes = campaigns::workbook(&rows)
        .map_err(|err| ModuleError::Core(format!("файл Excel не собрался: {err}")))?;
    let period = span.text();
    let mut conn = ctx.store.conn().await?;
    store::answered(
        &mut conn,
        person.telegram_id,
        username,
        &format!("{}: {period}", asked.join(", ")),
    )
    .await?;
    Ok(Reply::File(Report {
        bytes,
        name: file_name(&span, asked),
        period,
        sources: asked.to_vec(),
    }))
}

async fn clock(ctx: &ModuleContext) -> Result<(DateTime<Utc>, FixedOffset), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    Ok((db_now(&mut conn).await?, offset(&mut conn).await?))
}

async fn known(ctx: &ModuleContext, telegram_id: i64) -> Result<Option<Person>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    Ok(open(store::person(&mut conn, telegram_id).await?))
}

pub async fn by_text(
    ctx: &ModuleContext,
    visitor: &Visitor,
    text: &str,
) -> Result<Reply, ModuleError> {
    let Some(asked) = request::parse(text) else {
        return Ok(Reply::Silent);
    };
    if !ctx.core.module_enabled(ModuleId::StatsBot) {
        return Ok(Reply::Silent);
    }
    let Some(person) = known(ctx, visitor.telegram_id).await? else {
        return Ok(Reply::Silent);
    };
    let Some(source) = person
        .sources
        .iter()
        .find(|own| same_source(own, &asked.source))
        .cloned()
    else {
        return Ok(Reply::Silent);
    };
    let at = clock(ctx).await?;
    report(
        ctx,
        &person,
        visitor.username.as_deref(),
        asked.span,
        &[source],
        at,
    )
    .await
}

pub async fn by_button(
    ctx: &ModuleContext,
    visitor: &Visitor,
    quick: Quick,
) -> Result<Reply, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::StatsBot) {
        return Ok(Reply::Silent);
    }
    let Some(person) = known(ctx, visitor.telegram_id).await? else {
        return Ok(Reply::Silent);
    };
    let (now, offset) = clock(ctx).await?;
    let span = quick.span(local_day(now, offset));
    report(
        ctx,
        &person,
        visitor.username.as_deref(),
        span,
        &person.sources,
        (now, offset),
    )
    .await
}

pub async fn hello(ctx: &ModuleContext, visitor: &Visitor) -> Result<Hello, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::StatsBot)
        || !ctx
            .core
            .within_rate_limit(HELLOS_PER_MINUTE, &visitor.telegram_id.to_string())
            .await?
    {
        return Ok(Hello::Silent);
    }
    let mut conn = ctx.store.conn().await?;
    let found = store::person(&mut conn, visitor.telegram_id).await?;
    let listed = found.is_some();
    let Some(person) = open(found) else {
        if !listed {
            store::wait(&mut conn, visitor).await?;
        }
        return Ok(Hello::Stranger);
    };
    let (now, offset) = (db_now(&mut conn).await?, offset(&mut conn).await?);
    let source = person.sources.first().cloned().unwrap_or_default();
    Ok(Hello::Guide(Guide {
        example: Quick::Month.span(local_day(now, offset)).request(&source),
        sources: person.sources,
        zone: zone_text(offset),
    }))
}

pub async fn has_own_bot(ctx: &ModuleContext) -> Result<bool, ModuleError> {
    Ok(ctx
        .core
        .module_secret(ModuleId::StatsBot, TOKEN_FIELD)
        .await?
        .is_some())
}

pub struct StatsBotModule;

#[async_trait]
impl Module for StatsBotModule {
    fn id(&self) -> ModuleId {
        ModuleId::StatsBot
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::router(ctx))
    }
}
