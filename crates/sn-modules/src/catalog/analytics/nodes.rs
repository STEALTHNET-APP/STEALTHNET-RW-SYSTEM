use super::labels;
use super::metric::{Column, Detail, Metric, Row, Unit, num};
use super::query::{Sql, local_day, rows};
use super::tab::Ctx;
use crate::context::NodeOnline;
use crate::error::ModuleError;
use chrono::{DateTime, Utc};
use sn_store::StoreResult;
use std::collections::HashMap;
use uuid::Uuid;

pub const UNREACHABLE: &str = "Remnawave не ответила";

const LOST: &str = "node.connection_lost";
const NODE_EVENTS: &str = "subject_kind = 'node' AND scope = 'node' AND event IN \
     ('node.connection_lost', 'node.connection_restored', 'node.disabled', 'node.deleted')";

pub type Peak = (Uuid, String, i64, f64);
pub type Online = Result<Vec<NodeOnline>, ModuleError>;

pub fn row(label: String, sub: Option<String>, cells: Vec<Option<f64>>) -> Row {
    Row {
        label,
        sub,
        cells,
        list: None,
        children: Vec::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outage {
    pub node: String,
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

impl Outage {
    pub fn within(&self, start: DateTime<Utc>, end: DateTime<Utc>) -> i64 {
        let from = self.started_at.max(start);
        let to = self.ended_at.unwrap_or(end).min(end);
        (to - from).num_seconds().max(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Down {
    pub node: String,
    pub name: String,
    pub seconds: i64,
    pub times: i64,
}

pub fn node_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

pub async fn peaks(c: &Ctx<'_>) -> StoreResult<Vec<Peak>> {
    let mut conn = c.store.conn().await?;
    Ok(sqlx::query_as(
        "SELECT node_uuid, max(name), max(online)::bigint, avg(online)::float8 FROM analytics_node_samples \
         WHERE at >= $1 AND at < $2 GROUP BY 1 ORDER BY 3 DESC",
    )
    .bind(c.range.start())
    .bind(c.range.end())
    .fetch_all(sn_store::Db::conn(&mut conn))
    .await?)
}

pub async fn clients_by_node(c: &Ctx<'_>) -> StoreResult<Vec<(Option<Uuid>, i64)>> {
    let mut sql = Sql::default();
    let now = sql.time(c.range.now);
    let f = c.filters.client(&mut sql, "s.client_id");
    let text = format!(
        "SELECT s.last_node_uuid, count(*)::bigint FROM subscriptions s \
         WHERE s.ended_at IS NULL AND (s.expire_at IS NULL OR s.expire_at > {now}) AND {f} GROUP BY 1 ORDER BY 2 DESC"
    );
    let mut conn = c.store.conn().await?;
    rows(&mut conn, &sql, &text).await
}

pub type NodeEvent = (Option<String>, Option<String>, String, DateTime<Utc>);

pub async fn outages(
    c: &Ctx<'_>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> StoreResult<Vec<Outage>> {
    let mut conn = c.store.conn().await?;
    let before_text = format!(
        "SELECT DISTINCT ON (subject_id) subject_id, payload #>> '{{data,name}}', event, occurred_at \
         FROM remna_events WHERE {NODE_EVENTS} AND occurred_at < $1 ORDER BY subject_id, occurred_at DESC"
    );
    let before: Vec<NodeEvent> = sqlx::query_as(&before_text)
        .bind(from)
        .fetch_all(sn_store::Db::conn(&mut conn))
        .await?;
    let inside = events_between(&mut conn, from, to).await?;
    drop(conn);
    let mut open: HashMap<String, (String, DateTime<Utc>)> = HashMap::new();
    for (id, name, event, at) in before {
        if event == LOST {
            let id = node_key(&id.unwrap_or_default());
            let name = name.unwrap_or_else(|| id.clone());
            open.insert(id, (name, at));
        }
    }
    let mut out = pair(open, inside);
    out.retain(|o| o.within(from, to) > 0);
    out.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(out)
}

pub async fn events_between(
    db: &mut impl sn_store::Db,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> StoreResult<Vec<NodeEvent>> {
    let text = format!(
        "SELECT subject_id, payload #>> '{{data,name}}', event, occurred_at FROM remna_events \
         WHERE {NODE_EVENTS} AND occurred_at >= $1 AND occurred_at < $2 ORDER BY occurred_at"
    );
    Ok(sqlx::query_as(&text)
        .bind(from)
        .bind(to)
        .fetch_all(db.conn())
        .await?)
}

pub fn pair(
    mut open: HashMap<String, (String, DateTime<Utc>)>,
    inside: Vec<NodeEvent>,
) -> Vec<Outage> {
    let mut out = Vec::new();
    for (id, name, event, at) in inside {
        let id = node_key(&id.unwrap_or_default());
        let name = name.unwrap_or_else(|| id.clone());
        if event == LOST {
            open.entry(id).or_insert((name, at));
        } else if let Some((name, since)) = open.remove(&id) {
            out.push(Outage {
                node: id,
                name,
                started_at: since,
                ended_at: Some(at),
            });
        }
    }
    out.extend(open.into_iter().map(|(node, (name, since))| Outage {
        node,
        name,
        started_at: since,
        ended_at: None,
    }));
    out
}

pub fn downtime(outages: &[Outage], start: DateTime<Utc>, end: DateTime<Utc>) -> Vec<Down> {
    let mut total: HashMap<&str, Down> = HashMap::new();
    for outage in outages {
        let seconds = outage.within(start, end);
        if seconds > 0 {
            let entry = total.entry(outage.node.as_str()).or_insert_with(|| Down {
                node: outage.node.clone(),
                name: outage.name.clone(),
                seconds: 0,
                times: 0,
            });
            entry.seconds += seconds;
            entry.times += 1;
        }
    }
    let mut out: Vec<Down> = total.into_values().collect();
    out.sort_by(|a, b| b.seconds.cmp(&a.seconds).then_with(|| a.name.cmp(&b.name)));
    out
}

pub fn down_metric(down: &[Down]) -> Metric {
    let total: f64 = down.iter().map(|d| num(d.seconds)).sum();
    Metric::new("downtime", "Простои нод", Unit::Seconds, Some(total))
        .note(format!("{} раз", down.iter().map(|d| d.times).sum::<i64>()))
        .detail(
            Detail::table(
                vec![
                    Column::new("Не отвечала", Unit::Seconds),
                    Column::new("Раз", Unit::Count),
                ],
                down.iter()
                    .map(|d| {
                        row(
                            d.name.clone(),
                            None,
                            vec![Some(num(d.seconds)), Some(num(d.times))],
                        )
                    })
                    .collect(),
            )
            .summed()
            .footnote(Some("По событиям Remnawave о потере связи с нодой".into())),
        )
}

fn names(online: &Online) -> HashMap<Uuid, String> {
    online
        .as_ref()
        .map(|o| o.iter().map(|n| (n.uuid, n.name.clone())).collect())
        .unwrap_or_default()
}

pub async fn online_metric(c: &Ctx<'_>, online: &Online, peak: &[Peak]) -> StoreResult<Metric> {
    let known = names(online);
    let online_now: Option<f64> = online
        .as_ref()
        .ok()
        .map(|o| o.iter().map(|n| num(n.online)).sum());
    let mut online_rows: Vec<Row> = Vec::new();
    if let Ok(list) = online {
        for n in list {
            let p = peak.iter().find(|p| p.0 == n.uuid);
            online_rows.push(row(
                n.name.clone(),
                (!n.connected).then(|| "не в сети".to_string()),
                vec![
                    Some(num(n.online)),
                    p.map(|p| num(p.2)),
                    p.map(|p| p.3.round()),
                ],
            ));
        }
    }
    for (uuid, name, max, avg) in peak {
        if !online_rows.iter().any(|r| &r.label == name) && !known.contains_key(uuid) {
            online_rows.push(row(
                name.clone(),
                Some("сейчас нет в Remnawave".into()),
                vec![None, Some(num(*max)), Some(avg.round())],
            ));
        }
    }
    let first_sample: Option<DateTime<Utc>> = {
        let mut conn = c.store.conn().await?;
        sqlx::query_scalar("SELECT min(at) FROM analytics_node_samples")
            .fetch_one(sn_store::Db::conn(&mut conn))
            .await?
    };
    Ok(
        Metric::new("online", "Онлайн сейчас", Unit::Count, online_now)
            .note_opt(if online.is_err() {
                Some(UNREACHABLE.to_string())
            } else {
                first_sample.map(|at| {
                    format!(
                        "пики — с {}",
                        labels::date_text(local_day(at, c.range.offset))
                    )
                })
            })
            .detail(
                Detail::table(
                    vec![
                        Column::new("Сейчас", Unit::Count),
                        Column::new("Пик за период", Unit::Count),
                        Column::new("В среднем", Unit::Count),
                    ],
                    online_rows,
                )
                .total(Row::total(vec![online_now, None, None]))
                .footnote(Some("Пики и среднее — по замерам раз в 10 минут".into())),
            ),
    )
}

pub fn clients_metric(by_node: &[(Option<Uuid>, i64)], online: &Online, peak: &[Peak]) -> Metric {
    let known = names(online);
    let node_rows: Vec<Row> = by_node
        .iter()
        .map(|(uuid, n)| {
            let label = match uuid {
                Some(u) => known
                    .get(u)
                    .cloned()
                    .or_else(|| peak.iter().find(|p| &p.0 == u).map(|p| p.1.clone()))
                    .unwrap_or_else(|| u.to_string()),
                None => "Ещё не подключались".into(),
            };
            row(label, None, vec![Some(num(*n))])
        })
        .collect();
    Metric::new(
        "node_clients",
        "Клиенты по нодам",
        Unit::Count,
        Some(by_node.iter().map(|r| num(r.1)).sum()),
    )
    .note("по последнему подключению")
    .detail(Detail::table(vec![Column::new("Подписок", Unit::Count)], node_rows).summed())
}
