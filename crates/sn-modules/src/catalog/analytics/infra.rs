use super::labels;
use super::metric::{BRow, Breakdown, Column, Detail, Group, Metric, Row, Unit, num, points};
use super::nodes::{self, Online, Outage, Peak, UNREACHABLE, row};
use super::tab::Ctx;
use crate::catalog::reach::store::{Block, blocks};
use crate::context::{CoreApi, NodeDaily};
use crate::error::ModuleError;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use sn_domain::module::ModuleId;
use sn_store::StoreResult;

pub const LIST_MAX: usize = 100;
const FROM_EVENTS: &str = "По событиям Remnawave о потере связи с нодой";
const REACH_OFF: &str = "Включите модуль «Проверка из РФ» в разделе «Модули»: панель начнёт проверять ноды через прокси в России";

#[derive(Debug, Clone, Copy)]
struct Window {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

impl Window {
    fn seconds(&self) -> i64 {
        (self.end - self.start).num_seconds().max(0)
    }

    fn overlap(&self, from: DateTime<Utc>, to: Option<DateTime<Utc>>) -> i64 {
        let a = from.max(self.start);
        let b = to.unwrap_or(self.end).min(self.end);
        (b - a).num_seconds().max(0)
    }
}

pub fn floor1(value: f64) -> f64 {
    (value * 10.0).floor() / 10.0
}

fn uptime(down: i64, length: i64) -> f64 {
    if length <= 0 {
        return 100.0;
    }
    100.0 * (1.0 - down.clamp(0, length) as f64 / length as f64)
}

fn lasted(from: DateTime<Utc>, to: Option<DateTime<Utc>>, now: DateTime<Utc>) -> i64 {
    (to.unwrap_or(now) - from).num_seconds().max(0)
}

fn push_node(out: &mut Vec<(String, String)>, key: String, name: &str) {
    if !out.iter().any(|(k, _)| *k == key) {
        out.push((key, name.to_string()));
    }
}

fn roster(online: &Online, peak: &[Peak], outages: &[Outage], w: Window) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(list) = online {
        for n in list {
            push_node(&mut out, n.uuid.to_string(), &n.name);
        }
    }
    for p in peak {
        push_node(&mut out, p.0.to_string(), &p.1);
    }
    for o in outages
        .iter()
        .filter(|o| w.overlap(o.started_at, o.ended_at) > 0)
    {
        push_node(&mut out, o.node.clone(), &o.name);
    }
    out
}

fn average(roster: &[(String, String)], outages: &[Outage], w: Window) -> Option<f64> {
    if roster.is_empty() {
        return None;
    }
    let down = nodes::downtime(outages, w.start, w.end);
    let length = w.seconds();
    let sum: f64 = roster
        .iter()
        .map(|(key, _)| {
            uptime(
                down.iter()
                    .find(|d| d.node == *key)
                    .map_or(0, |d| d.seconds),
                length,
            )
        })
        .sum();
    Some(floor1(sum / roster.len() as f64))
}

fn uptime_metric(
    roster: &[(String, String)],
    outages: &[Outage],
    now: Window,
    prev: Option<Window>,
    online: &Online,
) -> Metric {
    let down = nodes::downtime(outages, now.start, now.end);
    let length = now.seconds();
    let mut lines: Vec<(String, f64, i64, i64)> = roster
        .iter()
        .map(|(key, name)| {
            let d = down.iter().find(|d| d.node == *key);
            let seconds = d.map_or(0, |d| d.seconds);
            (
                name.clone(),
                uptime(seconds, length),
                seconds,
                d.map_or(0, |d| d.times),
            )
        })
        .collect();
    lines.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let seconds: f64 = lines.iter().map(|l| num(l.2)).sum();
    let times: f64 = lines.iter().map(|l| num(l.3)).sum();
    let note = if online.is_err() {
        UNREACHABLE.to_string()
    } else {
        labels::count(roster.len() as i64, "нода", "ноды", "нод")
    };
    Metric::new(
        "uptime",
        "Аптайм нод",
        Unit::Percent,
        average(roster, outages, now),
    )
    .prev(prev.and_then(|w| average(roster, outages, w)))
    .note(note)
    .hint(FROM_EVENTS)
    .detail(
        Detail::table(
            vec![
                Column::new("Аптайм", Unit::Percent),
                Column::new("Не отвечала", Unit::Seconds),
                Column::new("Раз", Unit::Count),
            ],
            lines
                .into_iter()
                .map(|(name, up, seconds, times)| {
                    row(
                        name,
                        None,
                        vec![
                            Some(floor1(up)),
                            (seconds > 0).then(|| num(seconds)),
                            (times > 0).then(|| num(times)),
                        ],
                    )
                })
                .collect(),
        )
        .total(Row::total(vec![
            None,
            (seconds > 0.0).then_some(seconds),
            (times > 0.0).then_some(times),
        ]))
        .footnote(Some("Аптайм вкладки — среднее по нодам".into())),
    )
}

fn more_note(shown: usize, all: usize) -> Option<String> {
    (all > shown).then(|| format!("Показаны последние {shown} из {all}"))
}

fn period_total(inside: i64, whole: i64) -> Row {
    let line = Row::total(vec![Some(num(inside))]);
    if inside == whole {
        line
    } else {
        line.caption("только время внутри периода")
    }
}

fn outages_metric(c: &Ctx<'_>, outages: &[Outage], now: Window, prev: Option<Window>) -> Metric {
    let current: Vec<&Outage> = outages
        .iter()
        .filter(|o| now.overlap(o.started_at, o.ended_at) > 0)
        .collect();
    let total: i64 = current
        .iter()
        .map(|o| now.overlap(o.started_at, o.ended_at))
        .sum();
    let prev_total = prev.map(|w| {
        outages
            .iter()
            .map(|o| w.overlap(o.started_at, o.ended_at))
            .sum::<i64>()
    });
    let whole: i64 = current
        .iter()
        .map(|o| lasted(o.started_at, o.ended_at, c.range.now))
        .sum();
    let year = c.range.today.year();
    let rows = current
        .iter()
        .take(LIST_MAX)
        .map(|o| {
            row(
                o.name.clone(),
                Some(labels::span_text(
                    o.started_at,
                    o.ended_at,
                    c.range.offset,
                    year,
                )),
                vec![Some(num(lasted(o.started_at, o.ended_at, c.range.now)))],
            )
        })
        .collect();
    Metric::new("outages", "Простои", Unit::Seconds, Some(num(total)))
        .prev(prev_total.map(num))
        .note(labels::count(current.len() as i64, "раз", "раза", "раз"))
        .hint(FROM_EVENTS)
        .detail(
            Detail::table(vec![Column::new("Длительность", Unit::Seconds)], rows)
                .total(period_total(total, whole))
                .footnote(more_note(LIST_MAX, current.len())),
        )
}

fn reach_metric(c: &Ctx<'_>, found: &[Block], enabled: bool, now: Window) -> Metric {
    let title = "Недоступность из РФ";
    if !enabled && found.is_empty() {
        return Metric::new("reach", title, Unit::Seconds, None)
            .note("модуль выключен")
            .hint(REACH_OFF)
            .detail(Detail::None);
    }
    let mut sorted: Vec<&Block> = found.iter().collect();
    sorted.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.name.cmp(&b.name))
    });
    let total: i64 = sorted
        .iter()
        .map(|b| now.overlap(b.started_at, b.ended_at))
        .sum();
    let whole: i64 = sorted
        .iter()
        .map(|b| lasted(b.started_at, b.ended_at, c.range.now))
        .sum();
    let year = c.range.today.year();
    let rows = sorted
        .iter()
        .take(LIST_MAX)
        .map(|b| {
            let when = labels::span_text(b.started_at, b.ended_at, c.range.offset, year);
            let sub = match b.problem.as_deref().map(str::trim) {
                Some(problem) if !problem.is_empty() => format!("{when} · {problem}"),
                _ => when,
            };
            row(
                b.name.clone(),
                Some(sub),
                vec![Some(num(lasted(b.started_at, b.ended_at, c.range.now)))],
            )
        })
        .collect();
    let note = if sorted.is_empty() {
        "не было".to_string()
    } else {
        labels::count(sorted.len() as i64, "раз", "раза", "раз")
    };
    Metric::new("reach", title, Unit::Seconds, Some(num(total)))
        .note(note)
        .hint("Проверка через прокси в России, модуль «Проверка из РФ»")
        .detail(
            Detail::table(vec![Column::new("Длительность", Unit::Seconds)], rows)
                .total(period_total(total, whole))
                .footnote(more_note(LIST_MAX, sorted.len()).or_else(|| {
                    (!enabled).then(|| "Модуль «Проверка из РФ» сейчас выключен".to_string())
                })),
        )
}

struct Spread {
    values: Vec<f64>,
    nodes: Vec<(String, String, f64)>,
}

fn spread(daily: &[NodeDaily], labels: &[NaiveDate], from: NaiveDate, to: NaiveDate) -> Spread {
    let mut values = vec![0.0; labels.len()];
    let mut nodes = Vec::new();
    for node in daily {
        let mut sum = 0.0;
        for (day, bytes) in &node.days {
            if *day < from || *day > to {
                continue;
            }
            if let Some(i) = labels.iter().rposition(|l| l <= day) {
                values[i] += num(*bytes);
                sum += num(*bytes);
            }
        }
        nodes.push((node.uuid.to_string(), node.name.clone(), sum));
    }
    Spread { values, nodes }
}

fn traffic_metric(
    c: &Ctx<'_>,
    traffic: &Result<Vec<NodeDaily>, ModuleError>,
    prev: &Option<Result<Vec<NodeDaily>, ModuleError>>,
) -> Metric {
    let title = "Трафик";
    let Ok(daily) = traffic else {
        return Metric::new("traffic", title, Unit::Bytes, None)
            .note(UNREACHABLE)
            .detail(Detail::None);
    };
    let labels = c.range.labels();
    let now = spread(daily, &labels, c.range.dates.from, c.range.dates.to);
    let before: Option<(Vec<NaiveDate>, Spread)> = match (c.range.prev, prev) {
        (Some(dates), Some(Ok(found))) => {
            let labels = c.range.prev_labels().unwrap_or_default();
            let s = spread(found, &labels, dates.from, dates.to);
            Some((labels, s))
        }
        _ => None,
    };
    let mut rows: Vec<BRow> = now
        .nodes
        .iter()
        .map(|(key, name, value)| BRow {
            key: key.clone(),
            label: name.clone(),
            value: *value,
            count: None,
            prev: before
                .as_ref()
                .map(|(_, b)| b.nodes.iter().find(|n| n.0 == *key).map_or(0.0, |n| n.2)),
            list: None,
        })
        .filter(|r| r.value > 0.0 || r.prev.is_some_and(|p| p > 0.0))
        .collect();
    rows.sort_by(|a, b| {
        b.value
            .total_cmp(&a.value)
            .then_with(|| a.label.cmp(&b.label))
    });
    Metric::new("traffic", title, Unit::Bytes, Some(now.values.iter().sum()))
        .prev(before.as_ref().map(|(_, b)| b.values.iter().sum()))
        .hint("По данным Remnawave за каждый день")
        .detail(Detail::Series {
            points: points(&labels, &now.values),
            prev: before
                .as_ref()
                .map(|(l, b)| points(l, &b.values))
                .unwrap_or_default(),
            breakdowns: vec![
                Breakdown::new("node", "По нодам", rows).summed(
                    before
                        .as_ref()
                        .map(|(_, b)| b.nodes.iter().map(|n| n.2).sum()),
                ),
            ],
            list: None,
        })
}

async fn reach_blocks(c: &Ctx<'_>, w: Window) -> StoreResult<Vec<Block>> {
    let mut conn = c.store.conn().await?;
    blocks(&mut conn, w.start, w.end).await
}

pub async fn build(c: &Ctx<'_>, core: &dyn CoreApi) -> StoreResult<Vec<Group>> {
    let now = Window {
        start: c.range.start(),
        end: c.range.moment(),
    };
    let prev = c
        .range
        .prev_window()
        .map(|(start, end)| Window { start, end });
    let from = prev.map_or(now.start, |p| p.start.min(now.start));
    let (peak, by_node, outages, found) = tokio::try_join!(
        nodes::peaks(c),
        nodes::clients_by_node(c),
        nodes::outages(c, from, now.end),
        reach_blocks(c, now),
    )?;
    let (online, traffic, prev_traffic) = tokio::join!(
        core.nodes_online(),
        core.nodes_daily(c.range.dates.from, c.range.dates.to),
        async {
            match c.range.prev {
                Some(p) => Some(core.nodes_daily(p.from, p.to).await),
                None => None,
            }
        }
    );
    let names = roster(&online, &peak, &outages, now);
    let uptime = uptime_metric(&names, &outages, now, prev, &online);
    let downs = outages_metric(c, &outages, now, prev);
    let reach = reach_metric(c, &found, core.module_enabled(ModuleId::Reach), now);
    let traffic = traffic_metric(c, &traffic, &prev_traffic);
    let online_metric = nodes::online_metric(c, &online, &peak).await?;
    let clients = nodes::clients_metric(&by_node, &online, &peak);
    Ok(vec![
        Group::new(None, vec![uptime, downs, reach]),
        Group::new(Some("Нагрузка"), vec![traffic, online_metric, clients]),
    ])
}
