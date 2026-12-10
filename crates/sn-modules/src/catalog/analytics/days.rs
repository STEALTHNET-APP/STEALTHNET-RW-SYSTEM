use super::metric::{
    DayColumn, DayRow, Days, Detail, Group, ListRef, Metric, TabReport, Unit, ratio, round1,
};
use super::query::{
    CLIENT_DIMS, Dates, PAYMENT_DIMS, Range, SUBSCRIPTION_DIMS, Step, fit_rows, local_day,
    month_end,
};
use super::spans::GRACE_DAYS;
use super::tab::{Ctx, both};
use super::{clients, labels, money, retention};
use crate::xlsx::{Cell, Column as XColumn, Sheet};
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use sn_store::StoreResult;

pub const KEY: &str = "days";

const REVENUE: usize = 0;
const CHECK: usize = 2;
const LEFT: usize = 7;

pub fn rows_range(range: Range, wanted: Option<Step>) -> Range {
    Range {
        step: fit_rows(range.dates, wanted),
        prev: None,
        ..range
    }
}

fn buckets(c: &Ctx<'_>) -> Vec<Dates> {
    let from = c.range.labels();
    let last = c.range.dates.to;
    from.iter()
        .enumerate()
        .map(|(i, start)| Dates {
            from: *start,
            to: from
                .get(i + 1)
                .and_then(NaiveDate::pred_opt)
                .unwrap_or(last),
        })
        .collect()
}

fn whole(b: Dates, step: Step, today: NaiveDate) -> bool {
    b.to < today
        && match step {
            Step::Day => true,
            Step::Week => b.from.weekday() == Weekday::Mon && b.to.weekday() == Weekday::Sun,
            Step::Month => b.from.day() == 1 && month_end(b.from) == Some(b.to),
        }
}

fn columns() -> Vec<DayColumn> {
    let column = |title, unit, list| DayColumn { title, unit, list };
    vec![
        column("Выручка", Unit::Money, Some(ListRef::payments("revenue"))),
        column("Оплат", Unit::Count, Some(ListRef::payments("revenue"))),
        column("Средний чек", Unit::Money, None),
        column(
            "Новые клиенты",
            Unit::Count,
            Some(ListRef::clients("registered")),
        ),
        column("Пробные", Unit::Count, Some(ListRef::clients("trials"))),
        column(
            "Первые оплаты",
            Unit::Count,
            Some(ListRef::clients("first_paid")),
        ),
        column("Продления", Unit::Count, Some(ListRef::clients("renewed"))),
        column("Ушли", Unit::Count, Some(ListRef::clients("churned"))),
    ]
}

fn note(c: &Ctx<'_>) -> String {
    let mut parts = vec![format!(
        "Выручка — за вычетом возвратов, без звёзд и покупок с баланса. Ушедшие видны через {} после конца подписки, если клиент её не продлил.",
        labels::count(GRACE_DAYS, "день", "дня", "дней")
    )];
    let sets: [(&str, &[super::query::Dim]); 4] = [
        ("Выручка, оплаты и чек", &PAYMENT_DIMS),
        ("Новые, пробные и первые оплаты", &CLIENT_DIMS),
        ("Продления", &SUBSCRIPTION_DIMS),
        ("Ушедшие", &CLIENT_DIMS),
    ];
    for (title, dims) in sets {
        if let Some(text) = c.filters.ignored(dims) {
            parts.push(format!("{title} — {text}."));
        }
    }
    parts.join(" ")
}

fn sum(rows: &[&DayRow], i: usize) -> Option<f64> {
    rows.iter().filter_map(|r| r.cells[i]).reduce(|a, b| a + b)
}

fn totals(rows: &[&DayRow], width: usize) -> Vec<Option<f64>> {
    (0..width)
        .map(|i| match i {
            CHECK => ratio(
                sum(rows, REVENUE).unwrap_or(0.0),
                sum(rows, REVENUE + 1).unwrap_or(0.0),
            ),
            _ => sum(rows, i),
        })
        .collect()
}

fn averages(rows: &[&DayRow], columns: &[DayColumn]) -> Vec<Option<f64>> {
    totals(rows, columns.len())
        .into_iter()
        .enumerate()
        .map(|(i, total)| {
            if i == CHECK {
                return total;
            }
            let known = rows.iter().filter(|r| r.cells[i].is_some()).count();
            total.filter(|_| known > 0).map(|t| {
                let value = t / known as f64;
                match columns[i].unit {
                    Unit::Count => round1(value),
                    _ => value.round(),
                }
            })
        })
        .collect()
}

pub async fn table(c: &Ctx<'_>) -> StoreResult<Days> {
    let ((facts, _), (regs, _), (trials, _), (first, _), (renewed, _), (left, _)) = tokio::try_join!(
        money::facts_series(c),
        clients::registrations(c),
        clients::trial_starts(c),
        both(
            c,
            "analytics_clients ac",
            "ac.first_paid_at",
            |sql| c.filters.source_cond(sql, "ac"),
            &["count(*)"],
        ),
        retention::renewed(c),
        retention::churned(c),
    )?;
    let columns = columns();
    let settled = local_day(c.range.now - Duration::days(GRACE_DAYS), c.range.offset);
    let at = |series: &super::tab::Series, column: usize, i: usize| {
        series
            .columns
            .get(column)
            .and_then(|v| v.get(i))
            .copied()
            .unwrap_or(0.0)
    };
    let spans = buckets(c);
    let mut rows: Vec<DayRow> = spans
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let (revenue, pays) = (at(&facts, money::NET, i), at(&facts, money::PAYS, i));
            let mut cells = vec![
                Some(revenue),
                Some(pays),
                ratio(revenue, pays),
                Some(at(&regs, 0, i)),
                Some(at(&trials, 0, i)),
                Some(at(&first, 0, i)),
                Some(at(&renewed, 0, i)),
                Some(at(&left, 0, i)),
            ];
            if b.from >= settled {
                cells[LEFT] = None;
            }
            DayRow {
                from: b.from,
                to: b.to,
                live: b.contains(c.range.today),
                cells,
            }
        })
        .collect();
    let all: Vec<&DayRow> = rows.iter().collect();
    let total = totals(&all, columns.len());
    let done: Vec<&DayRow> = rows
        .iter()
        .zip(&spans)
        .filter(|(_, b)| whole(**b, c.range.step, c.range.today))
        .map(|(r, _)| r)
        .collect();
    let average = (rows.len() > 1 && !done.is_empty()).then(|| averages(&done, &columns));
    rows.reverse();
    Ok(Days {
        columns,
        rows,
        total,
        average,
        note: Some(note(c)),
    })
}

pub async fn build(c: &Ctx<'_>) -> StoreResult<Vec<Group>> {
    let days = table(c).await?;
    Ok(vec![Group::new(
        None,
        vec![
            Metric::new(KEY, "По дням", Unit::Money, days.total[REVENUE])
                .detail(Detail::Days(Box::new(days))),
        ],
    )])
}

fn heads(step: Step) -> (&'static str, &'static str) {
    match step {
        Step::Day => ("День", "В среднем за день"),
        Step::Week => ("Неделя", "В среднем за неделю"),
        Step::Month => ("Месяц", "В среднем за месяц"),
    }
}

fn row_title(row: &DayRow, step: Step) -> String {
    let text = match step {
        Step::Day => labels::date_text(row.from),
        Step::Week if row.from == row.to => labels::date_text(row.from),
        Step::Week => format!(
            "{} – {}",
            labels::date_text(row.from),
            labels::date_text(row.to)
        ),
        Step::Month => labels::month_title(row.from),
    };
    if row.live {
        format!("{text} (ещё идёт)")
    } else {
        text
    }
}

pub fn workbook(report: &TabReport) -> std::io::Result<Vec<u8>> {
    let found = report.metric(KEY).map(|m| &m.detail);
    let Some(Detail::Days(days)) = found else {
        return Err(std::io::Error::other("нет таблицы по дням"));
    };
    let step = report.range.step;
    let (head, average) = heads(step);
    let line = |title: String, cells: &[Option<f64>]| {
        std::iter::once(Cell::Text(title))
            .chain(
                cells
                    .iter()
                    .zip(&days.columns)
                    .map(|(v, column)| match (v, column.unit) {
                        (None, _) => Cell::Text(String::new()),
                        (Some(v), Unit::Money) => Cell::Hundredths(v.round() as i64),
                        (Some(v), _) if v.fract() == 0.0 => Cell::Number(*v as i64),
                        (Some(v), _) => Cell::Hundredths((v * 100.0).round() as i64),
                    }),
            )
            .collect::<Vec<Cell>>()
    };
    let mut rows: Vec<Vec<Cell>> = Vec::with_capacity(days.rows.len() + 1);
    if let Some(cells) = &days.average {
        rows.push(line(average.into(), cells));
    }
    rows.extend(days.rows.iter().map(|r| line(row_title(r, step), &r.cells)));
    rows.insert(0, line(super::metric::TOTAL.into(), &days.total));
    Sheet {
        name: "По дням".into(),
        columns: std::iter::once(XColumn::new(head, 28))
            .chain(days.columns.iter().map(|c| XColumn::new(c.title, 16)))
            .collect(),
        rows,
        total: None,
    }
    .bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn в_среднее_идут_только_законченные_полные_отрезки() {
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let span = |from, to| Dates { from, to };
        let today = d(4, 15);
        assert!(whole(span(d(4, 14), d(4, 14)), Step::Day, today));
        assert!(!whole(span(d(4, 15), d(4, 15)), Step::Day, today));
        assert!(whole(span(d(4, 6), d(4, 12)), Step::Week, today));
        assert!(!whole(span(d(4, 1), d(4, 5)), Step::Week, today));
        assert!(!whole(span(d(4, 13), d(4, 15)), Step::Week, today));
        assert!(whole(span(d(3, 1), d(3, 31)), Step::Month, today));
        assert!(!whole(span(d(3, 2), d(3, 31)), Step::Month, today));
    }
}
