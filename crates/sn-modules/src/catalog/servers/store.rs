use super::judge::{Finding, Kind, Point, Sign, Usual};
use super::report::{Report, System};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::{Map, Value};
use sn_store::{Db, StoreResult};
use sqlx::types::Json;
use std::collections::HashMap;
use uuid::Uuid;

pub const SERVERS_MAX: i64 = 200;
pub const KEEP_HOURS: i64 = 48;
pub const LINE_SLOTS: usize = 96;
pub const LINE_STEP: i64 = 15 * 60;
pub const DAY_SLOTS: usize = 288;
pub const DAY_STEP: i64 = 5 * 60;
const NOTICE_HOURS: i64 = 6;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct ServerRow {
    pub id: i64,
    pub name: String,
    pub node: Option<Uuid>,
    pub node_name: Option<String>,
    pub muted: bool,
    pub limits: Json<Map<String, Value>>,
    pub system: Json<System>,
    pub code_until: Option<DateTime<Utc>>,
    pub enrolled_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

const SERVER_COLUMNS: &str = "id, name, node, node_name, muted, limits, system, \
     CASE WHEN code_hash IS NULL THEN NULL ELSE code_until END AS code_until, enrolled_at, revoked_at";

#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow)]
pub struct Reading {
    #[serde(skip)]
    pub server_id: i64,
    pub at: DateTime<Utc>,
    pub cpu: Option<f32>,
    pub steal: Option<f32>,
    pub mem_used: Option<i64>,
    pub mem_total: Option<i64>,
    pub disk_used: Option<i64>,
    pub disk_total: Option<i64>,
    pub rx: Option<i64>,
    pub tx: Option<i64>,
    pub rx_peak: Option<i64>,
    pub tx_peak: Option<i64>,
    pub packets: Option<i64>,
    pub lost: Option<f32>,
    pub tcp: Option<i64>,
    pub conntrack: Option<i64>,
    pub conntrack_max: Option<i64>,
    pub uptime: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct IncidentRow {
    id: i64,
    server_id: i64,
    kind: String,
    since: DateTime<Utc>,
    seen_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    value: Option<f64>,
    usual: Option<f64>,
    signs: Vec<String>,
}

const INCIDENT_COLUMNS: &str = "id, server_id, kind, since, seen_at, ended_at, value, usual, signs";

#[derive(Debug, Clone, PartialEq)]
pub struct Incident {
    pub id: i64,
    pub server_id: i64,
    pub kind: Kind,
    pub since: DateTime<Utc>,
    pub seen_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub value: Option<f64>,
    pub usual: Option<f64>,
    pub signs: Vec<Sign>,
}

impl IncidentRow {
    fn read(self) -> Option<Incident> {
        Some(Incident {
            id: self.id,
            server_id: self.server_id,
            kind: Kind::parse(&self.kind)?,
            since: self.since,
            seen_at: self.seen_at,
            ended_at: self.ended_at,
            value: self.value,
            usual: self.usual,
            signs: self.signs.iter().filter_map(|s| Sign::parse(s)).collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Opened,
    Closed,
}

impl Notice {
    const fn as_str(self) -> &'static str {
        match self {
            Notice::Opened => "opened",
            Notice::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerNotice {
    pub notice: Notice,
    pub server_id: i64,
    pub name: String,
    pub node: bool,
    pub kind: Kind,
    pub since: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub value: Option<f64>,
    pub usual: Option<f64>,
    pub signs: Vec<Sign>,
}

pub async fn all(db: &mut impl Db) -> StoreResult<Vec<ServerRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {SERVER_COLUMNS} FROM agent_servers ORDER BY id"
    ))
    .fetch_all(db.conn())
    .await?)
}

pub async fn one(db: &mut impl Db, id: i64) -> StoreResult<Option<ServerRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {SERVER_COLUMNS} FROM agent_servers WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn count(db: &mut impl Db) -> StoreResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM agent_servers")
        .fetch_one(db.conn())
        .await?)
}

pub async fn node_taken(db: &mut impl Db, node: Uuid, except: i64) -> StoreResult<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT name FROM agent_servers WHERE node = $1 AND id <> $2")
            .bind(node)
            .bind(except)
            .fetch_optional(db.conn())
            .await?,
    )
}

#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub name: &'a str,
    pub node: Option<Uuid>,
    pub node_name: Option<&'a str>,
}

pub async fn add(db: &mut impl Db, place: Place<'_>, now: DateTime<Utc>) -> StoreResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO agent_servers (name, node, node_name, added_at) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(place.name)
    .bind(place.node)
    .bind(place.node_name)
    .bind(now)
    .fetch_one(db.conn())
    .await?)
}

pub async fn rename(db: &mut impl Db, id: i64, place: Place<'_>) -> StoreResult<()> {
    sqlx::query("UPDATE agent_servers SET name = $2, node = $3, node_name = $4 WHERE id = $1")
        .bind(id)
        .bind(place.name)
        .bind(place.node)
        .bind(place.node_name)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn mute(db: &mut impl Db, id: i64, muted: bool) -> StoreResult<()> {
    sqlx::query("UPDATE agent_servers SET muted = $2 WHERE id = $1")
        .bind(id)
        .bind(muted)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn limit(db: &mut impl Db, id: i64, limits: &Map<String, Value>) -> StoreResult<()> {
    sqlx::query("UPDATE agent_servers SET limits = $2 WHERE id = $1")
        .bind(id)
        .bind(Json(limits))
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn offer(
    db: &mut impl Db,
    id: i64,
    code_hash: &[u8],
    until: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query("UPDATE agent_servers SET code_hash = $2, code_until = $3 WHERE id = $1")
        .bind(id)
        .bind(code_hash)
        .bind(until)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn revoke(db: &mut impl Db, id: i64, now: DateTime<Utc>) -> StoreResult<()> {
    sqlx::query(
        "UPDATE agent_servers SET token_hash = NULL, code_hash = NULL, code_until = NULL, revoked_at = $2 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(now)
    .execute(db.conn())
    .await?;
    sqlx::query("DELETE FROM agent_incidents WHERE server_id = $1 AND ended_at IS NULL")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn remove(db: &mut impl Db, id: i64) -> StoreResult<()> {
    sqlx::query("DELETE FROM agent_servers WHERE id = $1")
        .bind(id)
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn enroll(
    db: &mut impl Db,
    code_hash: &[u8],
    token_hash: &[u8],
    now: DateTime<Utc>,
) -> StoreResult<Option<(i64, String)>> {
    Ok(sqlx::query_as(
        "UPDATE agent_servers SET token_hash = $2, enrolled_at = $3, revoked_at = NULL, \
                code_hash = NULL, code_until = NULL \
         WHERE code_hash = $1 AND code_until > $3 RETURNING id, name",
    )
    .bind(code_hash)
    .bind(token_hash)
    .bind(now)
    .fetch_optional(db.conn())
    .await?)
}

pub async fn by_token(db: &mut impl Db, token_hash: &[u8]) -> StoreResult<Option<(i64, System)>> {
    let row: Option<(i64, Json<System>)> =
        sqlx::query_as("SELECT id, system FROM agent_servers WHERE token_hash = $1")
            .bind(token_hash)
            .fetch_optional(db.conn())
            .await?;
    Ok(row.map(|(id, system)| (id, system.0)))
}

pub async fn describe(db: &mut impl Db, id: i64, system: &System) -> StoreResult<()> {
    sqlx::query("UPDATE agent_servers SET system = $2 WHERE id = $1")
        .bind(id)
        .bind(Json(system))
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn keep(
    db: &mut impl Db,
    id: i64,
    at: DateTime<Utc>,
    report: &Report,
) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO agent_samples (server_id, at, cpu, cpu_peak, steal, mem_used, mem_total, \
                disk_used, disk_total, rx, tx, rx_peak, tx_peak, packets, packets_peak, \
                lost, cookies, queue, tcp, conntrack, conntrack_max, uptime) \
         VALUES ($1, date_trunc('second', $2::timestamptz), $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, \
                $13, $14, $15, $16, $17, $18, $19, $20, $21, $22) \
         ON CONFLICT (server_id, at) DO NOTHING",
    )
    .bind(id)
    .bind(at)
    .bind(report.cpu)
    .bind(report.cpu_peak)
    .bind(report.steal)
    .bind(report.mem_used)
    .bind(report.mem_total)
    .bind(report.disk_used)
    .bind(report.disk_total)
    .bind(report.rx)
    .bind(report.tx)
    .bind(report.rx_peak)
    .bind(report.tx_peak)
    .bind(report.packets)
    .bind(report.packets_peak)
    .bind(report.lost)
    .bind(report.cookies)
    .bind(report.queue)
    .bind(report.tcp)
    .bind(report.conntrack)
    .bind(report.conntrack_max)
    .bind(report.uptime)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn latest(db: &mut impl Db) -> StoreResult<HashMap<i64, Reading>> {
    let rows: Vec<Reading> = sqlx::query_as(
        "SELECT s.server_id, s.at, s.cpu, s.steal, s.mem_used, s.mem_total, s.disk_used, \
                s.disk_total, s.rx, s.tx, s.rx_peak, s.tx_peak, s.packets, s.lost, s.tcp, \
                s.conntrack, s.conntrack_max, s.uptime \
         FROM agent_servers v CROSS JOIN LATERAL ( \
             SELECT * FROM agent_samples WHERE server_id = v.id ORDER BY at DESC LIMIT 1) s",
    )
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().map(|r| (r.server_id, r)).collect())
}

pub async fn lines(
    db: &mut impl Db,
    from: DateTime<Utc>,
) -> StoreResult<HashMap<i64, Vec<Option<i64>>>> {
    let rows: Vec<(i64, i32, i64)> = sqlx::query_as(
        "SELECT server_id, floor(extract(epoch FROM at - $1) / $2)::int AS slot, \
                round(avg(rx + tx))::bigint \
         FROM agent_samples WHERE at >= $1 AND rx IS NOT NULL AND tx IS NOT NULL GROUP BY 1, 2",
    )
    .bind(from)
    .bind(LINE_STEP)
    .fetch_all(db.conn())
    .await?;
    let mut out: HashMap<i64, Vec<Option<i64>>> = HashMap::new();
    for (id, slot, value) in rows {
        let line = out.entry(id).or_insert_with(|| vec![None; LINE_SLOTS]);
        if let Some(cell) = usize::try_from(slot).ok().and_then(|i| line.get_mut(i)) {
            *cell = Some(value);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DaySlot {
    pub slot: i32,
    pub cpu: Option<f64>,
    pub cpu_peak: Option<f64>,
    pub steal: Option<f64>,
    pub memory: Option<f64>,
    pub rx: Option<f64>,
    pub tx: Option<f64>,
    pub rx_peak: Option<i64>,
    pub packets: Option<f64>,
}

pub async fn day(db: &mut impl Db, id: i64, from: DateTime<Utc>) -> StoreResult<Vec<DaySlot>> {
    Ok(sqlx::query_as(
        "SELECT floor(extract(epoch FROM at - $2) / $3)::int AS slot, \
                avg(cpu)::float8 AS cpu, max(cpu_peak)::float8 AS cpu_peak, avg(steal)::float8 AS steal, \
                avg(mem_used::float8 * 100 / NULLIF(mem_total, 0)) AS memory, \
                avg(rx)::float8 AS rx, avg(tx)::float8 AS tx, max(rx_peak) AS rx_peak, \
                avg(packets)::float8 AS packets \
         FROM agent_samples WHERE server_id = $1 AND at >= $2 GROUP BY 1 ORDER BY 1",
    )
    .bind(id)
    .bind(from)
    .bind(DAY_STEP)
    .fetch_all(db.conn())
    .await?)
}

pub async fn open(db: &mut impl Db) -> StoreResult<Vec<Incident>> {
    let rows: Vec<IncidentRow> = sqlx::query_as(&format!(
        "SELECT {INCIDENT_COLUMNS} FROM agent_incidents WHERE ended_at IS NULL ORDER BY id"
    ))
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().filter_map(IncidentRow::read).collect())
}

pub async fn since(db: &mut impl Db, id: i64, from: DateTime<Utc>) -> StoreResult<Vec<Incident>> {
    let rows: Vec<IncidentRow> = sqlx::query_as(&format!(
        "SELECT {INCIDENT_COLUMNS} FROM agent_incidents \
         WHERE server_id = $1 AND kind IN ('lost', 'attack') AND (ended_at IS NULL OR ended_at >= $2) \
         ORDER BY since"
    ))
    .bind(id)
    .bind(from)
    .fetch_all(db.conn())
    .await?;
    Ok(rows.into_iter().filter_map(IncidentRow::read).collect())
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct PointRow {
    server_id: i64,
    at: DateTime<Utc>,
    cpu: Option<f64>,
    steal: Option<f64>,
    memory: Option<f64>,
    disk: Option<f64>,
    rx: f64,
    packets: f64,
    lost: f64,
    cookies: f64,
    queue: f64,
    conntrack: Option<f64>,
}

pub async fn points(
    db: &mut impl Db,
    from: DateTime<Utc>,
) -> StoreResult<HashMap<i64, Vec<Point>>> {
    let rows: Vec<PointRow> = sqlx::query_as(
        "SELECT server_id, at, cpu::float8, steal::float8, \
                mem_used::float8 * 100 / NULLIF(mem_total, 0) AS memory, \
                disk_used::float8 * 100 / NULLIF(disk_total, 0) AS disk, \
                COALESCE(rx, 0)::float8 AS rx, COALESCE(packets, 0)::float8 AS packets, \
                COALESCE(lost, 0)::float8 AS lost, COALESCE(cookies, 0)::float8 AS cookies, \
                COALESCE(queue, 0)::float8 AS queue, \
                conntrack::float8 * 100 / NULLIF(conntrack_max, 0) AS conntrack \
         FROM agent_samples WHERE at >= $1 ORDER BY server_id, at DESC",
    )
    .bind(from)
    .fetch_all(db.conn())
    .await?;
    let mut out: HashMap<i64, Vec<Point>> = HashMap::new();
    for row in rows {
        out.entry(row.server_id).or_default().push(Point {
            at: row.at,
            cpu: row.cpu,
            steal: row.steal,
            memory: row.memory,
            disk: row.disk,
            rx: row.rx,
            packets: row.packets,
            lost: row.lost,
            cookies: row.cookies,
            queue: row.queue,
            conntrack: row.conntrack,
        });
    }
    Ok(out)
}

pub async fn usual(
    db: &mut impl Db,
    id: i64,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    least: i64,
) -> StoreResult<Option<Usual>> {
    let (known, packets, rx): (i64, Option<f64>, Option<f64>) = sqlx::query_as(
        "SELECT count(*), \
                percentile_cont(0.95) WITHIN GROUP (ORDER BY s.packets), \
                percentile_cont(0.95) WITHIN GROUP (ORDER BY s.rx) \
         FROM agent_samples s \
         WHERE s.server_id = $1 AND s.at >= $2 AND s.at < $3 \
           AND s.packets IS NOT NULL AND s.rx IS NOT NULL \
           AND NOT EXISTS (SELECT 1 FROM agent_incidents i \
                WHERE i.server_id = s.server_id AND i.kind = 'attack' \
                  AND s.at BETWEEN i.since AND i.seen_at)",
    )
    .bind(id)
    .bind(from)
    .bind(until)
    .fetch_one(db.conn())
    .await?;
    Ok(match (packets, rx) {
        (Some(packets), Some(rx)) if known >= least => Some(Usual { packets, rx }),
        _ => None,
    })
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Watched {
    pub id: i64,
    pub limits: Json<Map<String, Value>>,
    pub last_at: Option<DateTime<Utc>>,
}

pub async fn watched(db: &mut impl Db) -> StoreResult<Vec<Watched>> {
    Ok(sqlx::query_as(
        "SELECT v.id, v.limits, \
                (SELECT max(s.at) FROM agent_samples s WHERE s.server_id = v.id) AS last_at \
         FROM agent_servers v WHERE v.token_hash IS NOT NULL ORDER BY v.id FOR NO KEY UPDATE OF v",
    )
    .fetch_all(db.conn())
    .await?)
}

fn signs(finding: &Finding) -> Vec<&'static str> {
    finding.signs.iter().map(|s| s.as_str()).collect()
}

pub async fn begin(db: &mut impl Db, id: i64, kind: Kind, finding: &Finding) -> StoreResult<()> {
    sqlx::query(
        "INSERT INTO agent_incidents (server_id, kind, since, seen_at, value, usual, signs, notice) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (server_id, kind) WHERE ended_at IS NULL DO NOTHING",
    )
    .bind(id)
    .bind(kind.as_str())
    .bind(finding.since)
    .bind(finding.seen_at)
    .bind(finding.value)
    .bind(finding.usual)
    .bind(signs(finding))
    .bind(Notice::Opened.as_str())
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn hold(db: &mut impl Db, incident: i64, finding: &Finding) -> StoreResult<()> {
    sqlx::query(
        "UPDATE agent_incidents SET seen_at = $2, value = $3, usual = COALESCE($4, usual), \
                signs = CASE WHEN cardinality($5::text[]) > 0 THEN $5 ELSE signs END \
         WHERE id = $1",
    )
    .bind(incident)
    .bind(finding.seen_at)
    .bind(finding.value)
    .bind(finding.usual)
    .bind(signs(finding))
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn end(
    db: &mut impl Db,
    incident: i64,
    at: DateTime<Utc>,
    tell: bool,
) -> StoreResult<()> {
    sqlx::query("UPDATE agent_incidents SET ended_at = $2, notice = $3 WHERE id = $1")
        .bind(incident)
        .bind(at)
        .bind(tell.then_some(Notice::Closed.as_str()))
        .execute(db.conn())
        .await?;
    Ok(())
}

pub async fn forget(db: &mut impl Db, now: DateTime<Utc>) -> StoreResult<()> {
    let before = now - Duration::hours(KEEP_HOURS);
    sqlx::query(
        "DELETE FROM agent_samples s WHERE s.at < $1 \
           AND EXISTS (SELECT 1 FROM agent_samples n WHERE n.server_id = s.server_id AND n.at > s.at)",
    )
    .bind(before)
    .execute(db.conn())
    .await?;
    sqlx::query("DELETE FROM agent_incidents WHERE ended_at < $1")
        .bind(before)
        .execute(db.conn())
        .await?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct NoticeRow {
    id: i64,
    notice: String,
    told: bool,
    server_id: i64,
    name: String,
    node: bool,
    muted: bool,
    kind: String,
    since: DateTime<Utc>,
    seen_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    value: Option<f64>,
    usual: Option<f64>,
    signs: Vec<String>,
}

pub async fn take_notices(
    db: &mut impl Db,
    send: bool,
    now: DateTime<Utc>,
) -> StoreResult<Vec<ServerNotice>> {
    let rows: Vec<NoticeRow> = sqlx::query_as(
        "SELECT i.id, i.notice, i.told, i.server_id, v.name, v.node IS NOT NULL AS node, v.muted, \
                i.kind, i.since, i.seen_at, i.ended_at, i.value, i.usual, i.signs \
         FROM agent_incidents i JOIN agent_servers v ON v.id = i.server_id \
         WHERE i.notice IS NOT NULL ORDER BY i.id FOR UPDATE OF i SKIP LOCKED",
    )
    .fetch_all(db.conn())
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let closed = row.notice == Notice::Closed.as_str();
        let moment = row.ended_at.unwrap_or(row.seen_at);
        let tell = send
            && !row.muted
            && now - moment < Duration::hours(NOTICE_HOURS)
            && (!closed || row.told);
        sqlx::query("UPDATE agent_incidents SET notice = NULL, told = told OR $2 WHERE id = $1")
            .bind(row.id)
            .bind(tell)
            .execute(db.conn())
            .await?;
        let Some(kind) = Kind::parse(&row.kind).filter(|_| tell) else {
            continue;
        };
        out.push(ServerNotice {
            notice: if closed {
                Notice::Closed
            } else {
                Notice::Opened
            },
            server_id: row.server_id,
            name: row.name,
            node: row.node,
            kind,
            since: row.since,
            ended_at: row.ended_at,
            value: row.value,
            usual: row.usual,
            signs: row.signs.iter().filter_map(|s| Sign::parse(s)).collect(),
        });
    }
    Ok(out)
}
