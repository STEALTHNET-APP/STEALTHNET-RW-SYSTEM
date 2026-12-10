use super::labels;
use super::metric::{BRow, Breakdown, Detail, Metric, Unit, num};
use super::query::Sql;
use super::tab::{Ctx, both, prev_points, prev_total};
use crate::catalog::enabled_in_base;
use crate::catalog::leaving::{self, ReportView, form, store};
use chrono::{Datelike, NaiveDate};
use sn_domain::module::ModuleId;
use sn_store::StoreResult;

pub async fn build(c: &Ctx<'_>) -> StoreResult<Option<Metric>> {
    let view = {
        let mut conn = c.store.conn().await?;
        if !enabled_in_base(&mut conn, ModuleId::Leaving).await? {
            return Ok(None);
        }
        let span = store::Span {
            from: Some(c.range.start()),
            to: Some(c.range.end()),
            offset_seconds: c.range.offset.local_minus_utc(),
        };
        let rows = store::counts(&mut conn, span).await?;
        leaving::summary(&rows, &form::load(&mut conn).await?)
    };
    let (now, before) = both(
        c,
        "leaving_asks a",
        "a.queued_at",
        |_: &mut Sql| "a.answer IS NOT NULL".to_string(),
        &["count(*)"],
    )
    .await?;
    let metric = Metric::new(
        "leaving",
        "Почему уходят",
        Unit::Count,
        Some(num(view.answered)),
    )
    .prev(prev_total(&before, 0))
    .note_opt((view.asked > 0).then(|| {
        format!(
            "из {}",
            labels::count(view.asked, "спрошенного", "спрошенных", "спрошенных")
        )
    }))
    .note_opt(c.filters.ignored(&[]))
    .detail(Detail::Series {
        points: now.points(0),
        prev: prev_points(&before, 0),
        breakdowns: breakdowns(&view),
        list: None,
    });
    Ok(Some(metric))
}

fn month_text(month: NaiveDate) -> String {
    const NAMES: [&str; 12] = [
        "Январь",
        "Февраль",
        "Март",
        "Апрель",
        "Май",
        "Июнь",
        "Июль",
        "Август",
        "Сентябрь",
        "Октябрь",
        "Ноябрь",
        "Декабрь",
    ];
    format!("{} {}", NAMES[month.month0() as usize], month.year())
}

fn row(key: String, label: String, value: i64) -> BRow {
    BRow {
        key,
        label,
        value: num(value),
        count: None,
        prev: None,
        list: None,
    }
}

fn breakdowns(view: &ReportView) -> Vec<Breakdown> {
    let mut found = vec![
        Breakdown::new(
            "answer",
            "Причина",
            view.answers
                .iter()
                .map(|a| row(a.key.clone(), a.title.clone(), a.count))
                .collect(),
        )
        .summed(None),
        Breakdown::new(
            "tariff",
            "Тариф",
            view.tariffs
                .iter()
                .filter(|t| t.answered > 0)
                .map(|t| {
                    row(
                        t.tariff_id.unwrap_or(0).to_string(),
                        t.tariff.clone().unwrap_or_default(),
                        t.answered,
                    )
                })
                .collect(),
        )
        .summed(None),
    ];
    if view.months.len() > 1 {
        found.push(
            Breakdown::new(
                "month",
                "Месяц",
                view.months
                    .iter()
                    .filter_map(|m| {
                        let month = m.month?;
                        Some(row(month.to_string(), month_text(month), m.answered))
                    })
                    .collect(),
            )
            .summed(None),
        );
    }
    found
}
