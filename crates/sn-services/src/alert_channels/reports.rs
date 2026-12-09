use super::format::escape_html;
use super::{AlertChannels, store};
use crate::Actor;
use crate::alerts::Alert;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Datelike, Days, Duration, FixedOffset, Months, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sn_domain::access::AdminPrincipal;
use sn_domain::alerts::{AlertKind, AlertsConfig};
use sn_domain::format::{self, NBSP};
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_modules::catalog::analytics::metric::{Metric, Unit};
use sn_modules::catalog::analytics::query::Compare;
use sn_modules::catalog::analytics::{self, TabQuery};
use sn_store::Db;
use std::collections::BTreeMap;

pub const KEY: &str = "alert_channels.reports";
pub const SENT_KEY: &str = "alert_channels.reports_sent";
pub const MANUAL_KEY: &str = "alert_channels.reports_manual";
pub const DEFAULT_HOUR: u8 = 9;
const GRACE_HOURS: i64 = 12;
const MANUAL_MINUTES: i64 = 15;
const RETRY_MINUTES: i64 = 10;
const RETRY_FIELD: &str = "retry_at";

pub(crate) const SECTIONS: [(&str, &str, &[&str]); 4] = [
    ("money", "Деньги", &["revenue", "check", "refunds"]),
    (
        "clients",
        "Клиенты",
        &["registrations", "trials", "trial_bought"],
    ),
    (
        "retention",
        "Продления",
        &["on_time", "churned", "returned"],
    ),
    ("support", "Поддержка", &["tickets", "first_reply"]),
];

const MONTHS_GEN: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
const MONTHS_NOM: [&str; 12] = [
    "январь",
    "февраль",
    "март",
    "апрель",
    "май",
    "июнь",
    "июль",
    "август",
    "сентябрь",
    "октябрь",
    "ноябрь",
    "декабрь",
];
const MONTHS_DAT: [&str; 12] = [
    "январю",
    "февралю",
    "марту",
    "апрелю",
    "маю",
    "июню",
    "июлю",
    "августу",
    "сентябрю",
    "октябрю",
    "ноябрю",
    "декабрю",
];
const WEEKDAYS: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];

fn default_hour() -> u8 {
    DEFAULT_HOUR
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Day,
    Week,
    Month,
}

impl Period {
    pub const ALL: [Period; 3] = [Period::Day, Period::Week, Period::Month];

    pub const fn as_str(self) -> &'static str {
        match self {
            Period::Day => "day",
            Period::Week => "week",
            Period::Month => "month",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Period::Day => "за день",
            Period::Week => "за неделю",
            Period::Month => "за месяц",
        }
    }

    pub const fn path(self) -> &'static str {
        match self {
            Period::Day => "/admin/analytics?period=yesterday",
            Period::Week => "/admin/analytics?period=7",
            Period::Month => "/admin/analytics?period=last_month",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub day: bool,
    #[serde(default)]
    pub week: bool,
    #[serde(default)]
    pub month: bool,
    #[serde(default = "default_hour")]
    pub hour: u8,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            day: false,
            week: false,
            month: false,
            hour: DEFAULT_HOUR,
        }
    }
}

impl Schedule {
    pub const fn on(self, period: Period) -> bool {
        match period {
            Period::Day => self.day,
            Period::Week => self.week,
            Period::Month => self.month,
        }
    }

    pub fn periods(self) -> Vec<Period> {
        Period::ALL.into_iter().filter(|p| self.on(*p)).collect()
    }

    pub fn shown(self) -> Period {
        self.periods().into_iter().next().unwrap_or(Period::Day)
    }

    pub fn checked(self) -> Result<Schedule, String> {
        if self.hour > 23 {
            return Err("Время — от 00:00 до 23:00".to_string());
        }
        Ok(self)
    }

    fn summary(self) -> String {
        let periods = self.periods();
        if periods.is_empty() {
            return "выключены".to_string();
        }
        periods
            .iter()
            .map(|p| p.label())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub prev_from: NaiveDate,
    pub prev_to: NaiveDate,
}

fn monday_of(day: NaiveDate) -> NaiveDate {
    let back = u64::from(day.weekday().num_days_from_monday());
    day.checked_sub_days(Days::new(back)).unwrap_or(day)
}

fn first_of(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

fn back_days(day: NaiveDate, days: u64) -> NaiveDate {
    day.checked_sub_days(Days::new(days)).unwrap_or(day)
}

fn back_months(day: NaiveDate, months: u32) -> NaiveDate {
    day.checked_sub_months(Months::new(months)).unwrap_or(day)
}

impl Span {
    pub fn last(period: Period, today: NaiveDate) -> Span {
        match period {
            Period::Day => {
                let day = back_days(today, 1);
                Span {
                    from: day,
                    to: day,
                    prev_from: back_days(day, 1),
                    prev_to: back_days(day, 1),
                }
            }
            Period::Week => {
                let from = back_days(monday_of(today), 7);
                Span {
                    from,
                    to: from.checked_add_days(Days::new(6)).unwrap_or(from),
                    prev_from: back_days(from, 7),
                    prev_to: back_days(from, 1),
                }
            }
            Period::Month => {
                let from = back_months(first_of(today), 1);
                Span {
                    from,
                    to: back_days(first_of(today), 1),
                    prev_from: back_months(from, 1),
                    prev_to: back_days(from, 1),
                }
            }
        }
    }

    pub fn stamp(&self) -> String {
        self.from.to_string()
    }
}

fn at_hour(day: NaiveDate, hour: u8, offset: FixedOffset) -> DateTime<Utc> {
    day.and_hms_opt(u32::from(hour), 0, 0)
        .and_then(|local| offset.from_local_datetime(&local).single())
        .map_or_else(
            || Utc.from_utc_datetime(&day.and_time(chrono::NaiveTime::MIN)),
            |at| at.with_timezone(&Utc),
        )
}

pub fn scheduled_at(
    period: Period,
    hour: u8,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> DateTime<Utc> {
    let today = now.with_timezone(&offset).date_naive();
    let (day, step) = match period {
        Period::Day => (today, 1),
        Period::Week => (monday_of(today), 7),
        Period::Month => (first_of(today), 0),
    };
    let at = at_hour(day, hour, offset);
    if at <= now {
        return at;
    }
    match step {
        0 => at_hour(back_months(day, 1), hour, offset),
        days => at_hour(back_days(day, days), hour, offset),
    }
}

pub fn due(
    schedule: Schedule,
    sent: &BTreeMap<String, String>,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Vec<(Period, Span)> {
    schedule
        .periods()
        .into_iter()
        .filter_map(|period| {
            let at = scheduled_at(period, schedule.hour, now, offset);
            if now - at > Duration::hours(GRACE_HOURS) {
                return None;
            }
            let span = Span::last(period, at.with_timezone(&offset).date_naive());
            let done = sent.get(period.as_str()) == Some(&span.stamp());
            (!done).then_some((period, span))
        })
        .collect()
}

fn day_text(day: NaiveDate) -> String {
    format!("{}{NBSP}{}", day.day(), MONTHS_GEN[day.month0() as usize])
}

fn span_text(from: NaiveDate, to: NaiveDate) -> String {
    if from == to {
        return day_text(from);
    }
    if (from.year(), from.month()) == (to.year(), to.month()) {
        return format!(
            "{}–{}{NBSP}{}",
            from.day(),
            to.day(),
            MONTHS_GEN[to.month0() as usize]
        );
    }
    format!("{} – {}", day_text(from), day_text(to))
}

pub fn title(period: Period, span: &Span, today: NaiveDate) -> String {
    match period {
        Period::Day => format!(
            "Отчёт за {}, {}",
            day_text(span.from),
            WEEKDAYS[span.from.weekday().num_days_from_monday() as usize]
        ),
        Period::Week => format!("Отчёт за неделю, {}", span_text(span.from, span.to)),
        Period::Month => {
            let month = MONTHS_NOM[span.from.month0() as usize];
            if span.from.year() == today.year() {
                format!("Отчёт за {month}")
            } else {
                format!("Отчёт за {month} {}", span.from.year())
            }
        }
    }
}

pub fn note(period: Period, span: &Span) -> String {
    let before = match period {
        Period::Month => MONTHS_DAT[span.prev_from.month0() as usize].to_string(),
        _ => span_text(span.prev_from, span.prev_to),
    };
    format!("в скобках — изменение к {before}")
}

fn decimal(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}").replace('.', ",")
    }
}

fn whole(value: f64) -> String {
    let rounded = value.round();
    let sign = if rounded < 0.0 { "-" } else { "" };
    format!("{sign}{}", format::group_digits(rounded.abs() as u64))
}

fn duration_text(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s < 60 {
        return format!("{s}{NBSP}с");
    }
    if s < 3600 {
        return format!("{}{NBSP}мин", (s + 30) / 60);
    }
    if s < 86_400 {
        let (hours, minutes) = (s / 3600, (s % 3600 + 30) / 60);
        return if minutes > 0 {
            format!("{hours}{NBSP}ч {minutes}{NBSP}мин")
        } else {
            format!("{hours}{NBSP}ч")
        };
    }
    let (days, hours) = (s / 86_400, (s % 86_400 + 1800) / 3600);
    if hours > 0 {
        format!("{days}{NBSP}дн {hours}{NBSP}ч")
    } else {
        format!(
            "{days}{NBSP}{}",
            format::plural_ru(days, "день", "дня", "дней")
        )
    }
}

pub fn value_text(value: f64, unit: Unit, currency: Currency) -> String {
    match unit {
        Unit::Money => format::money(Money {
            minor: value.round() as i64,
            currency,
        }),
        Unit::Percent => format!("{}{NBSP}%", decimal(value)),
        Unit::Seconds => duration_text(value),
        Unit::Bytes => format::traffic(value.max(0.0).round() as u64),
        Unit::Count | Unit::Stars | Unit::Days => whole(value),
    }
}

pub fn change_text(
    value: f64,
    prev: Option<f64>,
    unit: Unit,
    currency: Currency,
) -> Option<String> {
    let prev = prev?;
    if unit == Unit::Percent {
        let points = ((value - prev) * 10.0).round() / 10.0;
        return Some(if points == 0.0 {
            format!("0{NBSP}п.")
        } else {
            let arrow = if points > 0.0 { "↑" } else { "↓" };
            format!("{arrow}{NBSP}{}{NBSP}п.", decimal(points.abs()))
        });
    }
    if prev == 0.0 {
        return (value != 0.0).then(|| format!("было {}", value_text(0.0, unit, currency)));
    }
    let percent = (value - prev) / prev.abs() * 100.0;
    if percent.abs() < 0.05 {
        return Some(format!("0{NBSP}%"));
    }
    let arrow = if percent > 0.0 { "↑" } else { "↓" };
    let text = if percent.abs() >= 10.0 {
        whole(percent.abs())
    } else {
        decimal(percent.abs())
    };
    Some(format!("{arrow}{NBSP}{text}{NBSP}%"))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub label: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Section {
    pub title: &'static str,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub period: Period,
    pub title: String,
    pub note: String,
    pub path: &'static str,
    pub sections: Vec<Section>,
}

impl Report {
    pub fn html(&self) -> String {
        let mut out = format!(
            "📊 <b>{}</b>\n<i>{}</i>",
            escape_html(&self.title),
            escape_html(&self.note)
        );
        for section in &self.sections {
            out.push_str(&format!("\n\n<b>{}</b>", escape_html(section.title)));
            for line in &section.lines {
                out.push_str(&format!(
                    "\n{}: {}",
                    escape_html(&line.label),
                    escape_html(&line.value)
                ));
                if let Some(change) = &line.change {
                    out.push_str(&format!(" ({})", escape_html(change)));
                }
            }
        }
        out
    }
}

fn line(metric: &Metric, currency: Currency) -> Option<Line> {
    let value = metric.value?;
    Some(Line {
        label: metric.title.clone(),
        value: value_text(value, metric.unit, currency),
        change: change_text(value, metric.prev, metric.unit, currency),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Built {
    Ready(Report),
    Preparing,
}

pub async fn build(services: &Services, period: Period, span: Span) -> ServiceResult<Built> {
    let ctx = services.module_context();
    let now = services.now();
    let today = now
        .with_timezone(&services.settings().remna_offset())
        .date_naive();
    let query = TabQuery {
        from: Some(span.from),
        to: Some(span.to),
        compare: Some(Compare::Prev),
        rolling: Some(period != Period::Month),
        ..TabQuery::default()
    };
    let mut sections = Vec::new();
    for (tab, title, keys) in SECTIONS {
        let report = analytics::report(&ctx, tab, &query, now)
            .await
            .map_err(|err| {
                if err.status.is_server_error() {
                    ServiceError::Internal(err.message)
                } else {
                    ServiceError::rejected(err.code, err.message)
                }
            })?;
        if report.preparing {
            return Ok(Built::Preparing);
        }
        let lines: Vec<Line> = keys
            .iter()
            .filter_map(|key| report.metric(key))
            .filter_map(|metric| line(metric, report.currency))
            .collect();
        if !lines.is_empty() {
            sections.push(Section { title, lines });
        }
    }
    Ok(Built::Ready(Report {
        period,
        title: title(period, &span, today),
        note: note(period, &span),
        path: period.path(),
        sections,
    }))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportsView {
    #[serde(flatten)]
    pub schedule: Schedule,
    pub shown: Period,
    pub analytics: bool,
    pub group: bool,
    pub topic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Saved {
    schedule: Schedule,
    sent: BTreeMap<String, String>,
    manual: Option<Value>,
}

async fn saved(db: &mut impl Db) -> ServiceResult<Saved> {
    let mut out = Saved::default();
    for (key, value) in db.settings().with_prefix(KEY).await? {
        match key.as_str() {
            KEY => out.schedule = serde_json::from_value(value).unwrap_or_default(),
            SENT_KEY => out.sent = serde_json::from_value(value).unwrap_or_default(),
            MANUAL_KEY => out.manual = Some(value),
            _ => {}
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
struct Manual {
    period: Period,
    at: DateTime<Utc>,
}

impl Manual {
    fn fresh(raw: &Value, now: DateTime<Utc>) -> Option<Period> {
        let manual: Manual = serde_json::from_value(raw.clone()).ok()?;
        (now - manual.at <= Duration::minutes(MANUAL_MINUTES)).then_some(manual.period)
    }
}

fn waiting(sent: &BTreeMap<String, String>, now: DateTime<Utc>) -> bool {
    sent.get(RETRY_FIELD)
        .and_then(|at| at.parse::<DateTime<Utc>>().ok())
        .is_some_and(|at| now < at && at - now <= Duration::minutes(RETRY_MINUTES))
}

pub fn for_group(group: &AlertsConfig) -> bool {
    group.chat_id.is_some() && group.route(AlertKind::Reports).on
}

pub async fn wanted(db: &mut impl Db, group: &AlertsConfig) -> ServiceResult<bool> {
    if for_group(group) {
        return Ok(true);
    }
    Ok(store::routes(db).await?.iter().any(|route| {
        route
            .kinds
            .iter()
            .any(|kind| kind == AlertKind::Reports.as_str())
    }))
}

struct Job {
    period: Period,
    span: Span,
    manual: Option<Value>,
}

impl Job {
    async fn claim(&self, db: &mut impl Db) -> ServiceResult<bool> {
        match &self.manual {
            Some(raw) => store::drop_setting(db, MANUAL_KEY, raw).await,
            None => {
                store::claim_stamp(db, SENT_KEY, self.period.as_str(), &self.span.stamp()).await
            }
        }
    }
}

pub async fn take(services: &Services, wanted: bool) -> ServiceResult<Vec<Alert>> {
    let now = services.now();
    let offset = services.settings().remna_offset();
    let mut conn = services.store().conn().await?;
    let saved = saved(&mut conn).await?;
    let mut jobs: Vec<Job> = if waiting(&saved.sent, now) {
        Vec::new()
    } else {
        due(saved.schedule, &saved.sent, now, offset)
            .into_iter()
            .map(|(period, span)| Job {
                period,
                span,
                manual: None,
            })
            .collect()
    };
    if let Some(raw) = saved.manual {
        match Manual::fresh(&raw, now) {
            Some(period) => jobs.push(Job {
                period,
                span: Span::last(period, now.with_timezone(&offset).date_naive()),
                manual: Some(raw),
            }),
            None => {
                store::drop_setting(&mut conn, MANUAL_KEY, &raw).await?;
            }
        }
    }
    if !wanted || !services.modules().is_enabled(ModuleId::Analytics) {
        for job in &jobs {
            job.claim(&mut conn).await?;
        }
        return Ok(Vec::new());
    }
    drop(conn);
    let mut out = Vec::new();
    for job in jobs {
        let report = match build(services, job.period, job.span).await {
            Ok(Built::Ready(report)) => report,
            Ok(Built::Preparing) => {
                tracing::info!(
                    period = job.period.as_str(),
                    "отчёт подождёт: «Бизнес-аналитика» ещё считает данные"
                );
                continue;
            }
            Err(err) => {
                tracing::warn!(error = %err, period = job.period.as_str(), "отчёт не собрался");
                if job.manual.is_none() {
                    let retry = (now + Duration::minutes(RETRY_MINUTES)).to_rfc3339();
                    let mut conn = services.store().conn().await?;
                    store::claim_stamp(&mut conn, SENT_KEY, RETRY_FIELD, &retry).await?;
                }
                continue;
            }
        };
        let mut conn = services.store().conn().await?;
        if job.claim(&mut conn).await? {
            out.push(Alert {
                kind: AlertKind::Reports,
                html: report.html(),
                path: report.path.to_string(),
            });
        }
    }
    Ok(out)
}

impl AlertChannels {
    pub(super) async fn reports_view(
        &self,
        db: &mut impl Db,
        group: &AlertsConfig,
    ) -> ServiceResult<ReportsView> {
        let schedule = saved(db).await?.schedule;
        let on = for_group(group);
        Ok(ReportsView {
            schedule,
            shown: schedule.shown(),
            analytics: self.services.modules().is_enabled(ModuleId::Analytics),
            group: on,
            topic: group.topic_for(AlertKind::Reports).filter(|_| on),
        })
    }

    pub async fn save_reports(
        &self,
        actor: &AdminPrincipal,
        new: Schedule,
    ) -> ServiceResult<ReportsView> {
        self.ensure_enabled()?;
        let new = new.checked().map_err(super::invalid)?;
        let now = self.services.now();
        let offset = self.services.settings().remna_offset();
        let group = self.services.alerts().config().await?;
        let mut tx = self.services.store().begin().await?;
        let before = saved(&mut tx).await?;
        if before.schedule != new {
            tx.settings()
                .set_as(KEY, &new, Some(actor.admin_id))
                .await?;
            for (period, span) in due(new, &before.sent, now, offset) {
                if !before.schedule.on(period) {
                    store::claim_stamp(&mut tx, SENT_KEY, period.as_str(), &span.stamp()).await?;
                }
            }
            tx.audit()
                .record(&Actor::Admin(actor.admin_id).audit(
                    "alert_channels.reports_updated",
                    "alert_channel",
                    None,
                    json!({
                        "reports": new.summary(),
                        "send_at": format!("{:02}:00", new.hour),
                    }),
                ))
                .await?;
        }
        let view = self.reports_view(&mut tx, &group).await?;
        tx.commit().await?;
        Ok(view)
    }

    pub async fn send_report(&self, actor: &AdminPrincipal) -> ServiceResult<Period> {
        self.ensure_enabled()?;
        if !self.services.modules().is_enabled(ModuleId::Analytics) {
            return Err(super::invalid(
                "отчёты берут цифры из «Бизнес-аналитики»: сначала включите этот модуль",
            ));
        }
        let group = self.services.alerts().config().await?;
        let mut tx = self.services.store().begin().await?;
        if !wanted(&mut tx, &group).await? {
            return Err(super::invalid(
                "отчёт некому присылать: отметьте вид «Отчёты по расписанию» в канале или у группы",
            ));
        }
        let period = saved(&mut tx).await?.schedule.shown();
        tx.settings()
            .set(
                MANUAL_KEY,
                &json!({ "period": period, "at": self.services.now() }),
                Some(actor.admin_id),
            )
            .await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "alert_channels.report_requested",
                "alert_channel",
                None,
                json!({ "reports": period.label() }),
            ))
            .await?;
        tx.commit().await?;
        Ok(period)
    }

    pub async fn preview_report(&self) -> ServiceResult<Preview> {
        self.ensure_enabled()?;
        if !self.services.modules().is_enabled(ModuleId::Analytics) {
            return Ok(Preview {
                state: "off",
                report: None,
            });
        }
        let mut conn = self.services.store().conn().await?;
        let shown = saved(&mut conn).await?.schedule.shown();
        drop(conn);
        let today = self
            .services
            .now()
            .with_timezone(&self.services.settings().remna_offset())
            .date_naive();
        Ok(
            match build(&self.services, shown, Span::last(shown, today)).await? {
                Built::Ready(report) => Preview {
                    state: "ready",
                    report: Some(report),
                },
                Built::Preparing => Preview {
                    state: "preparing",
                    report: None,
                },
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, minute, 0)
            .unwrap()
    }

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn moscow() -> FixedOffset {
        FixedOffset::east_opt(3 * 3600).unwrap()
    }

    fn periods(found: &[(Period, Span)]) -> Vec<Period> {
        found.iter().map(|(period, _)| *period).collect()
    }

    #[test]
    fn прошлый_период_для_дня_недели_и_месяца() {
        let today = date(2026, 12, 9);
        let day = Span::last(Period::Day, today);
        assert_eq!((day.from, day.to), (date(2026, 12, 8), date(2026, 12, 8)));
        assert_eq!(day.prev_from, date(2026, 12, 7));
        let week = Span::last(Period::Week, today);
        assert_eq!(
            (week.from, week.to),
            (date(2026, 11, 30), date(2026, 12, 6))
        );
        assert_eq!(
            (week.prev_from, week.prev_to),
            (date(2026, 11, 23), date(2026, 11, 29))
        );
        let month = Span::last(Period::Month, today);
        assert_eq!(
            (month.from, month.to),
            (date(2026, 11, 1), date(2026, 11, 30))
        );
        assert_eq!(
            (month.prev_from, month.prev_to),
            (date(2026, 10, 1), date(2026, 10, 31))
        );
        let january = Span::last(Period::Month, date(2027, 1, 15));
        assert_eq!(january.from, date(2026, 12, 1));
        assert_eq!(january.prev_from, date(2026, 11, 1));
    }

    #[test]
    fn отчёт_уходит_после_своего_часа_и_один_раз() {
        let offset = moscow();
        let all = Schedule {
            day: true,
            week: true,
            month: true,
            hour: 9,
        };
        let none = BTreeMap::new();
        assert!(due(all, &none, utc(2026, 12, 9, 5, 59), offset).is_empty());
        let nine = utc(2026, 12, 9, 6, 0);
        let found = due(all, &none, nine, offset);
        assert_eq!(periods(&found), vec![Period::Day]);
        assert_eq!(found[0].1.from, date(2026, 12, 8));
        let monday = due(all, &none, utc(2026, 12, 7, 6, 30), offset);
        assert_eq!(periods(&monday), vec![Period::Day, Period::Week]);
        assert_eq!(monday[1].1.from, date(2026, 11, 30));
        let first = due(all, &none, utc(2026, 12, 1, 6, 30), offset);
        assert_eq!(periods(&first), vec![Period::Day, Period::Month]);
        let sent = BTreeMap::from([("day".to_string(), "2026-12-08".to_string())]);
        assert!(due(all, &sent, nine, offset).is_empty());
        assert!(due(Schedule::default(), &none, nine, offset).is_empty());
        let late = Schedule {
            day: true,
            hour: 23,
            ..Schedule::default()
        };
        let found = due(late, &none, utc(2026, 12, 9, 21, 30), offset);
        assert_eq!(found[0].1.from, date(2026, 12, 8));
        assert!(due(late, &none, utc(2026, 12, 10, 8, 1), offset).is_empty());
    }

    #[test]
    fn после_сбоя_отчёт_ждёт_десять_минут() {
        let now = utc(2026, 12, 9, 6, 0);
        let stamp =
            |at: DateTime<Utc>| BTreeMap::from([(RETRY_FIELD.to_string(), at.to_rfc3339())]);
        assert!(!waiting(&BTreeMap::new(), now));
        assert!(waiting(&stamp(now + Duration::minutes(10)), now));
        assert!(!waiting(&stamp(now), now));
        assert!(!waiting(&stamp(now + Duration::hours(3)), now));
        let broken = BTreeMap::from([(RETRY_FIELD.to_string(), "завтра".to_string())]);
        assert!(!waiting(&broken, now));
    }

    #[test]
    fn расписание_читается_с_умолчаниями_и_проверяется() {
        let old: Schedule = serde_json::from_value(json!({ "day": true })).unwrap();
        assert_eq!(
            old,
            Schedule {
                day: true,
                ..Schedule::default()
            }
        );
        assert_eq!(old.hour, 9);
        assert_eq!(old.shown(), Period::Day);
        assert_eq!(Schedule::default().shown(), Period::Day);
        let month = Schedule {
            month: true,
            ..Schedule::default()
        };
        assert_eq!(month.shown(), Period::Month);
        assert_eq!(month.summary(), "за месяц");
        assert_eq!(Schedule::default().summary(), "выключены");
        assert!(Schedule { hour: 24, ..month }.checked().is_err());
    }

    #[test]
    fn заголовки_и_прошлый_период_словами() {
        let today = date(2026, 12, 9);
        let day = Span::last(Period::Day, today);
        assert_eq!(
            title(Period::Day, &day, today),
            "Отчёт за 8\u{a0}декабря, вторник"
        );
        assert_eq!(
            note(Period::Day, &day),
            "в скобках — изменение к 7\u{a0}декабря"
        );
        let week = Span::last(Period::Week, today);
        assert_eq!(
            title(Period::Week, &week, today),
            "Отчёт за неделю, 30\u{a0}ноября – 6\u{a0}декабря"
        );
        assert_eq!(
            note(Period::Week, &week),
            "в скобках — изменение к 23–29\u{a0}ноября"
        );
        let month = Span::last(Period::Month, today);
        assert_eq!(title(Period::Month, &month, today), "Отчёт за ноябрь");
        assert_eq!(
            note(Period::Month, &month),
            "в скобках — изменение к октябрю"
        );
        let later = date(2027, 1, 3);
        assert_eq!(
            title(Period::Month, &Span::last(Period::Month, later), later),
            "Отчёт за декабрь 2026"
        );
    }

    #[test]
    fn значения_и_изменение_к_прошлому_периоду() {
        let rub = Currency::Rub;
        let value = |v: f64, unit: Unit| value_text(v, unit, rub);
        assert_eq!(value(4_520_000.0, Unit::Money), "45\u{a0}200\u{a0}₽");
        assert_eq!(value(1_830.0, Unit::Count), "1\u{a0}830");
        assert_eq!(value(15.64, Unit::Percent), "15,6\u{a0}%");
        assert_eq!(value(40.0, Unit::Percent), "40\u{a0}%");
        assert_eq!(value(720.0, Unit::Seconds), "12\u{a0}мин");
        assert_eq!(value(5_400.0, Unit::Seconds), "1\u{a0}ч 30\u{a0}мин");
        let change = |v: f64, prev: Option<f64>, unit: Unit| change_text(v, prev, unit, rub);
        assert_eq!(
            change(112.0, Some(100.0), Unit::Count).as_deref(),
            Some("↑\u{a0}12\u{a0}%")
        );
        assert_eq!(
            change(95.0, Some(100.0), Unit::Count).as_deref(),
            Some("↓\u{a0}5\u{a0}%")
        );
        assert_eq!(
            change(103.2, Some(100.0), Unit::Count).as_deref(),
            Some("↑\u{a0}3,2\u{a0}%")
        );
        assert_eq!(
            change(15.6, Some(13.5), Unit::Percent).as_deref(),
            Some("↑\u{a0}2,1\u{a0}п.")
        );
        assert_eq!(
            change(4.0, Some(0.0), Unit::Count).as_deref(),
            Some("было 0")
        );
        assert_eq!(
            change(120_000.0, Some(0.0), Unit::Money).as_deref(),
            Some("было 0\u{a0}₽")
        );
        assert_eq!(change(0.0, Some(0.0), Unit::Count), None);
        assert_eq!(change(5.0, None, Unit::Count), None);
    }

    #[test]
    fn отчёт_собирается_в_разметку_телеграма() {
        let report = Report {
            period: Period::Day,
            title: "Отчёт за 8\u{a0}декабря, вторник".into(),
            note: "в скобках — изменение к 7\u{a0}декабря".into(),
            path: Period::Day.path(),
            sections: vec![Section {
                title: "Деньги",
                lines: vec![
                    Line {
                        label: "Выручка".into(),
                        value: "45\u{a0}200\u{a0}₽".into(),
                        change: Some("↑\u{a0}12\u{a0}%".into()),
                    },
                    Line {
                        label: "<b>".into(),
                        value: "1".into(),
                        change: None,
                    },
                ],
            }],
        };
        assert_eq!(
            report.html(),
            "📊 <b>Отчёт за 8\u{a0}декабря, вторник</b>\n<i>в скобках — изменение к 7\u{a0}декабря</i>\n\n<b>Деньги</b>\nВыручка: 45\u{a0}200\u{a0}₽ (↑\u{a0}12\u{a0}%)\n&lt;b&gt;: 1"
        );
    }
}
