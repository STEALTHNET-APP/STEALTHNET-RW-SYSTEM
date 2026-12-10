use crate::error::{StoreError, StoreResult};
use chrono::{DateTime, Duration, Utc};
use futures_util::TryStreamExt;
use futures_util::stream::BoxStream;
use sn_domain::ids::{ClientId, SubscriptionId};
use sqlx::PgConnection;
use std::collections::HashMap;
use std::net::IpAddr;
use uuid::Uuid;

pub const KEEP_DAYS_DEFAULT: i64 = 14;
pub const KEEP_DAYS_MAX: i64 = 30;

const BATCH: usize = 5_000;
const REFRESH_MINUTES: i64 = 60;
const COLUMNS: &str =
    "i.subscription_id, s.client_id, host(i.ip) AS ip, i.nodes, i.first_seen_at, i.last_seen_at";

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SeenIp {
    pub subscription_id: SubscriptionId,
    pub ip: IpAddr,
    pub node: Uuid,
    pub at: DateTime<Utc>,
}

impl std::fmt::Debug for SeenIp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeenIp")
            .field("subscription_id", &self.subscription_id)
            .field("node", &self.node)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClientIp {
    pub subscription_id: SubscriptionId,
    pub client_id: ClientId,
    pub ip: IpAddr,
    pub nodes: Vec<Uuid>,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

impl std::fmt::Debug for ClientIp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientIp")
            .field("subscription_id", &self.subscription_id)
            .field("client_id", &self.client_id)
            .field("nodes", &self.nodes)
            .field("first_seen_at", &self.first_seen_at)
            .field("last_seen_at", &self.last_seen_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClientSeen {
    pub client_id: ClientId,
    pub ip: IpAddr,
    pub last_seen_at: DateTime<Utc>,
}

impl std::fmt::Debug for ClientSeen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientSeen")
            .field("client_id", &self.client_id)
            .field("last_seen_at", &self.last_seen_at)
            .finish_non_exhaustive()
    }
}

type SeenRow = (i64, String, DateTime<Utc>);

pub struct SeenReader<'c> {
    rows: BoxStream<'c, Result<SeenRow, sqlx::Error>>,
}

impl SeenReader<'_> {
    pub async fn next(&mut self, most: usize) -> StoreResult<Vec<ClientSeen>> {
        let mut out = Vec::new();
        while out.len() < most
            && let Some((client, ip, last_seen_at)) = self.rows.try_next().await?
        {
            out.push(ClientSeen {
                client_id: ClientId(client),
                ip: address(&ip)?,
                last_seen_at,
            });
        }
        Ok(out)
    }
}

#[derive(sqlx::FromRow)]
struct ClientIpRow {
    subscription_id: i64,
    client_id: i64,
    ip: String,
    nodes: Vec<Uuid>,
    first_seen_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
}

impl ClientIpRow {
    fn shown(self, since: DateTime<Utc>) -> StoreResult<ClientIp> {
        Ok(ClientIp {
            subscription_id: SubscriptionId(self.subscription_id),
            client_id: ClientId(self.client_id),
            ip: address(&self.ip)?,
            nodes: self.nodes,
            first_seen_at: self.first_seen_at.max(since),
            last_seen_at: self.last_seen_at,
        })
    }
}

fn address(raw: &str) -> StoreResult<IpAddr> {
    raw.parse()
        .map_err(|_| StoreError::Decode("client_ips.ip: адрес не читается".into()))
}

pub struct ClientIpsRepo<'c> {
    conn: &'c mut PgConnection,
}

impl<'c> ClientIpsRepo<'c> {
    pub fn new(conn: &'c mut PgConnection) -> Self {
        ClientIpsRepo { conn }
    }

    pub async fn record(&mut self, seen: &[SeenIp], since: DateTime<Utc>) -> StoreResult<u64> {
        let mut written = 0;
        for part in seen.chunks(BATCH) {
            let subscriptions: Vec<i64> = part.iter().map(|s| s.subscription_id.0).collect();
            let ips: Vec<String> = part.iter().map(|s| s.ip.to_string()).collect();
            let nodes: Vec<Uuid> = part.iter().map(|s| s.node).collect();
            let times: Vec<DateTime<Utc>> = part.iter().map(|s| s.at).collect();
            let rows: i64 = sqlx::query_scalar(
                "WITH seen AS ( \
                     SELECT x.subscription_id, x.ip::inet AS ip, array_agg(DISTINCT x.node) AS nodes, \
                            min(x.at) AS first_at, max(x.at) AS last_at \
                     FROM unnest($1::bigint[], $2::text[], $3::uuid[], $4::timestamptz[]) \
                         AS x (subscription_id, ip, node, at) \
                     GROUP BY 1, 2), \
                 refreshed AS ( \
                     UPDATE client_ips c SET \
                         first_seen_at = GREATEST(c.first_seen_at, $5), \
                         last_seen_at = GREATEST(c.last_seen_at, n.last_at), \
                         nodes = CASE WHEN c.nodes @> n.nodes THEN c.nodes ELSE ( \
                             SELECT array_agg(DISTINCT u ORDER BY u) FROM unnest(c.nodes || n.nodes) u) END \
                     FROM seen n \
                     WHERE c.subscription_id = n.subscription_id AND c.ip = n.ip \
                       AND (c.last_seen_at <= n.last_at - $6 OR NOT c.nodes @> n.nodes) \
                     RETURNING 1), \
                 added AS ( \
                     INSERT INTO client_ips (subscription_id, ip, nodes, first_seen_at, last_seen_at) \
                     SELECT n.subscription_id, n.ip, n.nodes, n.first_at, n.last_at FROM seen n \
                     JOIN subscriptions s ON s.id = n.subscription_id \
                     JOIN clients k ON k.id = s.client_id AND k.deleted_at IS NULL \
                     WHERE NOT EXISTS (SELECT 1 FROM client_ips c \
                         WHERE c.subscription_id = n.subscription_id AND c.ip = n.ip) \
                     ON CONFLICT (subscription_id, ip) DO NOTHING \
                     RETURNING 1) \
                 SELECT (SELECT count(*) FROM refreshed) + (SELECT count(*) FROM added)",
            )
            .bind(&subscriptions)
            .bind(&ips)
            .bind(&nodes)
            .bind(&times)
            .bind(since)
            .bind(Duration::minutes(REFRESH_MINUTES))
            .fetch_one(&mut *self.conn)
            .await?;
            written += rows.max(0) as u64;
        }
        Ok(written)
    }

    pub async fn by_subscription(
        &mut self,
        id: SubscriptionId,
        since: DateTime<Utc>,
    ) -> StoreResult<Vec<ClientIp>> {
        let rows: Vec<ClientIpRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM client_ips i JOIN subscriptions s ON s.id = i.subscription_id \
             WHERE i.subscription_id = $1 AND i.last_seen_at >= $2 \
             ORDER BY i.last_seen_at DESC, i.ip"
        ))
        .bind(id.0)
        .bind(since)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter().map(|row| row.shown(since)).collect()
    }

    pub async fn by_subscriptions(
        &mut self,
        ids: &[SubscriptionId],
        since: DateTime<Utc>,
    ) -> StoreResult<Vec<ClientIp>> {
        let ids: Vec<i64> = ids.iter().map(|id| id.0).collect();
        let rows: Vec<ClientIpRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM client_ips i JOIN subscriptions s ON s.id = i.subscription_id \
             WHERE i.subscription_id = ANY($1) AND i.last_seen_at >= $2"
        ))
        .bind(&ids)
        .bind(since)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter().map(|row| row.shown(since)).collect()
    }

    pub async fn by_client(
        &mut self,
        id: ClientId,
        since: DateTime<Utc>,
    ) -> StoreResult<Vec<ClientIp>> {
        let rows: Vec<ClientIpRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM subscriptions s JOIN client_ips i ON i.subscription_id = s.id \
             WHERE s.client_id = $1 AND i.last_seen_at >= $2 \
             ORDER BY i.last_seen_at DESC, i.subscription_id, i.ip"
        ))
        .bind(id.0)
        .bind(since)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter().map(|row| row.shown(since)).collect()
    }

    pub async fn by_network(
        &mut self,
        ip: IpAddr,
        prefix: u8,
        since: DateTime<Utc>,
        limit: i64,
    ) -> StoreResult<Vec<ClientIp>> {
        let rows: Vec<ClientIpRow> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM client_ips i JOIN subscriptions s ON s.id = i.subscription_id \
             WHERE i.ip <<= set_masklen($1::inet, $2)::cidr AND i.last_seen_at >= $3 \
             ORDER BY i.last_seen_at DESC, i.subscription_id, i.ip LIMIT $4"
        ))
        .bind(ip.to_string())
        .bind(i32::from(prefix))
        .bind(since)
        .bind(limit)
        .fetch_all(&mut *self.conn)
        .await?;
        rows.into_iter().map(|row| row.shown(since)).collect()
    }

    pub async fn clients_on(
        &mut self,
        ips: &[IpAddr],
        since: DateTime<Utc>,
    ) -> StoreResult<HashMap<IpAddr, u32>> {
        let mut out = HashMap::new();
        for part in ips.chunks(BATCH) {
            let wanted: Vec<String> = part.iter().map(IpAddr::to_string).collect();
            let rows: Vec<(String, i64)> = sqlx::query_as(
                "SELECT host(i.ip), count(DISTINCT s.client_id) FROM client_ips i \
                 JOIN subscriptions s ON s.id = i.subscription_id \
                 WHERE i.ip = ANY($1::text[]::inet[]) AND i.last_seen_at >= $2 GROUP BY i.ip",
            )
            .bind(&wanted)
            .bind(since)
            .fetch_all(&mut *self.conn)
            .await?;
            for (ip, clients) in rows {
                out.insert(address(&ip)?, u32::try_from(clients).unwrap_or(u32::MAX));
            }
        }
        Ok(out)
    }

    pub async fn clients_between(
        &mut self,
        ranges: &[(IpAddr, IpAddr)],
        since: DateTime<Utc>,
    ) -> StoreResult<Vec<u32>> {
        let mut out = Vec::with_capacity(ranges.len());
        for part in ranges.chunks(BATCH) {
            let from: Vec<String> = part.iter().map(|(from, _)| from.to_string()).collect();
            let to: Vec<String> = part.iter().map(|(_, to)| to.to_string()).collect();
            let clients: Vec<i64> = sqlx::query_scalar(
                "SELECT count(DISTINCT s.client_id) \
                 FROM unnest($1::text[]::inet[], $2::text[]::inet[]) WITH ORDINALITY AS x (low, high, n) \
                 LEFT JOIN client_ips i ON i.ip BETWEEN x.low AND x.high AND i.last_seen_at >= $3 \
                 LEFT JOIN subscriptions s ON s.id = i.subscription_id \
                 GROUP BY x.n ORDER BY x.n",
            )
            .bind(&from)
            .bind(&to)
            .bind(since)
            .fetch_all(&mut *self.conn)
            .await?;
            out.extend(
                clients
                    .into_iter()
                    .map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
            );
        }
        Ok(out)
    }

    pub fn since(self, since: DateTime<Utc>) -> SeenReader<'c> {
        SeenReader {
            rows: sqlx::query_as::<_, SeenRow>(
                "SELECT s.client_id, host(i.ip), i.last_seen_at FROM client_ips i \
                 JOIN subscriptions s ON s.id = i.subscription_id WHERE i.last_seen_at >= $1",
            )
            .bind(since)
            .fetch(self.conn),
        }
    }

    pub async fn prune(&mut self, before: DateTime<Utc>, limit: i64) -> StoreResult<u64> {
        Ok(sqlx::query(
            "DELETE FROM client_ips WHERE ctid = ANY(ARRAY( \
                 SELECT ctid FROM client_ips WHERE last_seen_at < $1 LIMIT $2))",
        )
        .bind(before)
        .bind(limit)
        .execute(&mut *self.conn)
        .await?
        .rows_affected())
    }
}
