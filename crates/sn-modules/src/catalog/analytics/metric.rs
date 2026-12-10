use super::path::PathReport;
use super::query::{Dates, Range, Step};
use chrono::NaiveDate;
use serde::Serialize;
use sn_domain::money::Currency;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Money,
    Stars,
    Count,
    Percent,
    Seconds,
    Bytes,
    Days,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Payments,
    Clients,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListRef {
    pub kind: ListKind,
    pub set: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<i64>,
}

impl ListRef {
    pub fn payments(set: &str) -> ListRef {
        ListRef {
            kind: ListKind::Payments,
            set: set.into(),
            slice: None,
            from: None,
            to: None,
            title: None,
            client: None,
        }
    }

    pub fn clients(set: &str) -> ListRef {
        ListRef {
            kind: ListKind::Clients,
            set: set.into(),
            slice: None,
            from: None,
            to: None,
            title: None,
            client: None,
        }
    }

    pub fn slice(mut self, slice: impl Into<String>) -> ListRef {
        self.slice = Some(slice.into());
        self
    }

    pub fn dates(mut self, from: NaiveDate, to: NaiveDate) -> ListRef {
        self.from = Some(from);
        self.to = Some(to);
        self
    }

    pub fn client(mut self, client: i64) -> ListRef {
        self.client = Some(client);
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> ListRef {
        self.title = Some(title.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Point {
    pub at: NaiveDate,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BRow {
    pub key: String,
    pub label: String,
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Breakdown {
    pub key: &'static str,
    pub title: &'static str,
    pub rows: Vec<BRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<BTotal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BTotal {
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<f64>,
}

impl Breakdown {
    pub fn new(key: &'static str, title: &'static str, rows: Vec<BRow>) -> Breakdown {
        Breakdown {
            key,
            title,
            rows,
            total: None,
        }
    }

    pub fn total(mut self, total: BTotal) -> Breakdown {
        if self.rows.len() > 1 {
            self.total = Some(total);
        }
        self
    }

    pub fn summed(self, prev: Option<f64>) -> Breakdown {
        let value = self.rows.iter().map(|r| r.value).sum();
        let count = self
            .rows
            .iter()
            .map(|r| r.count)
            .sum::<Option<i64>>()
            .filter(|_| !self.rows.is_empty());
        self.total(BTotal { value, count, prev })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    pub title: String,
    pub unit: Unit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_of: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<&'static str>,
}

impl Column {
    pub fn new(title: impl Into<String>, unit: Unit) -> Column {
        Column {
            title: title.into(),
            unit,
            share_of: None,
            list: None,
        }
    }

    pub fn share_of(mut self, column: usize) -> Column {
        self.share_of = Some(column);
        self
    }

    pub fn list(mut self, set: &'static str) -> Column {
        self.list = Some(set);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    pub cells: Vec<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListRef>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Row>,
}

pub const TOTAL: &str = "Итого";

impl Row {
    pub fn total(cells: Vec<Option<f64>>) -> Row {
        Row {
            label: TOTAL.into(),
            sub: None,
            cells,
            list: None,
            children: Vec::new(),
        }
    }

    pub fn caption(mut self, text: impl Into<String>) -> Row {
        self.sub = Some(text.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bar {
    pub label: String,
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CohortRow {
    pub month: NaiveDate,
    pub size: i64,
    pub kept: Vec<Option<i64>>,
    pub money: Vec<Option<i64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Detail {
    None,
    Series {
        points: Vec<Point>,
        prev: Vec<Point>,
        breakdowns: Vec<Breakdown>,
        #[serde(skip_serializing_if = "Option::is_none")]
        list: Option<ListRef>,
    },
    Table {
        columns: Vec<Column>,
        rows: Vec<Row>,
        #[serde(skip_serializing_if = "Option::is_none")]
        total: Option<Box<Row>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Bars {
        bars: Vec<Bar>,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        list: Option<ListRef>,
    },
    Cohorts {
        columns: usize,
        rows: Vec<CohortRow>,
    },
    Days(Box<Days>),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayColumn {
    pub title: &'static str,
    pub unit: Unit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayRow {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub live: bool,
    pub cells: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Days {
    pub columns: Vec<DayColumn>,
    pub rows: Vec<DayRow>,
    pub total: Vec<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub average: Option<Vec<Option<f64>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Detail {
    pub fn table(columns: Vec<Column>, rows: Vec<Row>) -> Detail {
        Detail::Table {
            columns,
            rows,
            total: None,
            note: None,
        }
    }

    pub fn total(self, line: Row) -> Detail {
        match self {
            Detail::Table {
                columns,
                rows,
                note,
                ..
            } => {
                let total = (rows.len() > 1 && line.cells.iter().any(Option::is_some))
                    .then(|| Box::new(line));
                Detail::Table {
                    columns,
                    rows,
                    total,
                    note,
                }
            }
            other => other,
        }
    }

    pub fn summed(self) -> Detail {
        let cells = match &self {
            Detail::Table { columns, rows, .. } => {
                (0..columns.len()).map(|i| column_sum(rows, i)).collect()
            }
            _ => Vec::new(),
        };
        self.total(Row::total(cells))
    }

    pub fn footnote(mut self, text: Option<String>) -> Detail {
        if let Detail::Table { note, .. } = &mut self {
            *note = text;
        }
        self
    }
}

pub fn column_sum(rows: &[Row], column: usize) -> Option<f64> {
    rows.iter()
        .filter_map(|r| r.cells.get(column).copied().flatten())
        .reduce(|a, b| a + b)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Metric {
    pub key: &'static str,
    pub title: String,
    pub unit: Unit,
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside: Option<String>,
    pub sub: bool,
    pub detail: Detail,
}

impl Metric {
    pub fn new(key: &'static str, title: &str, unit: Unit, value: Option<f64>) -> Metric {
        Metric {
            key,
            title: title.into(),
            unit,
            value,
            prev: None,
            note: None,
            hint: None,
            beside: None,
            sub: false,
            detail: Detail::None,
        }
    }

    pub fn prev(mut self, prev: Option<f64>) -> Metric {
        self.prev = prev;
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Metric {
        self.note = Some(note.into());
        self
    }

    pub fn note_opt(mut self, note: Option<String>) -> Metric {
        if note.is_some() {
            self.note = note;
        }
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Metric {
        self.hint = Some(hint.into());
        self
    }

    pub fn beside(mut self, text: impl Into<String>) -> Metric {
        self.beside = Some(text.into());
        self
    }

    pub fn sub(mut self) -> Metric {
        self.sub = true;
        self
    }

    pub fn detail(mut self, detail: Detail) -> Metric {
        self.detail = detail;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub metrics: Vec<Metric>,
}

impl Group {
    pub fn new(title: Option<&str>, metrics: Vec<Metric>) -> Group {
        Group {
            title: title.map(str::to_string),
            metrics,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RangeInfo {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub step: Step,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<Dates>,
    pub today: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<NaiveDate>,
}

impl RangeInfo {
    pub fn of(range: &Range, first: Option<NaiveDate>) -> RangeInfo {
        RangeInfo {
            from: range.dates.from,
            to: range.dates.to,
            step: range.step,
            prev: range.prev,
            today: range.today,
            first,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TabReport {
    pub tab: &'static str,
    pub currency: Currency,
    pub range: RangeInfo,
    pub groups: Vec<Group>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathReport>,
    pub preparing: bool,
}

impl TabReport {
    pub fn metric(&self, key: &str) -> Option<&Metric> {
        self.groups
            .iter()
            .flat_map(|g| g.metrics.iter())
            .find(|m| m.key == key)
    }

    pub fn hide_people(&mut self) {
        for metric in self.groups.iter_mut().flat_map(|g| g.metrics.iter_mut()) {
            let Detail::Table { rows, total, .. } = &mut metric.detail else {
                continue;
            };
            let named = |row: &Row| row.list.as_ref().is_some_and(|list| list.client.is_some());
            if !rows.iter().any(named) {
                continue;
            }
            let cells = total.take().map_or_else(
                || {
                    rows.first()
                        .map(|row| row.cells.clone())
                        .unwrap_or_default()
                },
                |row| row.cells,
            );
            *rows = vec![Row::total(cells)];
        }
    }

    pub fn hide_lists(&mut self, hidden: impl Fn(&ListRef) -> bool) {
        let clear = |list: &mut Option<ListRef>| {
            if list.as_ref().is_some_and(&hidden) {
                *list = None;
            }
        };
        fn rows(items: &mut [Row], clear: &dyn Fn(&mut Option<ListRef>)) {
            for row in items {
                clear(&mut row.list);
                rows(&mut row.children, clear);
            }
        }
        for metric in self.groups.iter_mut().flat_map(|g| g.metrics.iter_mut()) {
            match &mut metric.detail {
                Detail::Series {
                    breakdowns, list, ..
                } => {
                    clear(list);
                    for b in breakdowns {
                        for row in &mut b.rows {
                            clear(&mut row.list);
                        }
                    }
                }
                Detail::Table {
                    columns,
                    rows: items,
                    ..
                } => {
                    for column in columns {
                        column.list = column.list.filter(|set| !hidden(&ListRef::clients(set)));
                    }
                    rows(items, &clear);
                }
                Detail::Bars { bars, list, .. } => {
                    clear(list);
                    for bar in bars {
                        clear(&mut bar.list);
                    }
                }
                Detail::Days(days) => {
                    for column in &mut days.columns {
                        clear(&mut column.list);
                    }
                }
                Detail::None | Detail::Cohorts { .. } => {}
            }
        }
    }
}

pub fn points(labels: &[NaiveDate], values: &[f64]) -> Vec<Point> {
    labels
        .iter()
        .zip(values.iter())
        .map(|(at, value)| Point {
            at: *at,
            value: *value,
        })
        .collect()
}

pub fn per_bucket(n: usize, rows: impl IntoIterator<Item = (i32, f64)>) -> Vec<f64> {
    let mut out = vec![0.0; n];
    for (bucket, value) in rows {
        if let Ok(i) = usize::try_from(bucket - 1)
            && i < n
        {
            out[i] += value;
        }
    }
    out
}

pub fn share(part: f64, whole: f64) -> Option<f64> {
    (whole > 0.0).then(|| round1(part / whole * 100.0))
}

pub fn ratio(part: f64, whole: f64) -> Option<f64> {
    (whole > 0.0).then(|| (part / whole).round())
}

pub fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn num(value: i64) -> f64 {
    value as f64
}

pub fn pct_text(value: f64) -> String {
    let rounded = round1(value);
    let text = if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}").replace('.', ",")
    };
    format!("{text}\u{a0}%")
}
