use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use chrono::{DateTime, Utc};
use sn_modules::{LiveIp, LiveIps, RemnaDevice, RemnaDevices};
use sn_remnawave::models::{DevicesQuery, NodeConnectionsStatus};
use sn_remnawave::{RemnaError, RemnawaveApi};
use std::collections::{BTreeSet, VecDeque};
use std::net::IpAddr;
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub const TOO_OLD: &str =
    "Эта Remnawave не умеет отдавать адреса клиентов. Обновите её до 3.4 или новее.";
pub const NO_DEVICES: &str =
    "Эта Remnawave не отдаёт список устройств, поэтому одинаковые устройства не ищем.";

const AT_ONCE: usize = 5;
const DEVICES_PAGE: u32 = 1_000;
const DEVICES_MAX: u32 = 500_000;
const NAME_TIME: Duration = Duration::from_secs(3);
const NAMES_MAX: usize = 500;
const NAMES_AT_ONCE: usize = 16;

#[derive(Debug, Clone, Copy)]
pub struct Pace {
    pub node: Duration,
    pub total: Duration,
    pub pause: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            node: Duration::from_secs(20),
            total: Duration::from_secs(45),
            pause: Duration::from_millis(500),
        }
    }
}

struct Asked {
    node: Uuid,
    job: String,
    at: Instant,
}

enum Trouble {
    Missing,
    Node,
    Panel,
}

fn trouble(err: &RemnaError) -> Trouble {
    match err {
        RemnaError::NotFound { .. } | RemnaError::Unsupported(_) => Trouble::Missing,
        RemnaError::BadRequest { .. } | RemnaError::Decode(_) => Trouble::Node,
        _ => Trouble::Panel,
    }
}

fn plain_text(err: RemnaError) -> String {
    match err {
        RemnaError::Decode(_) => "не удалось разобрать ответ Remnawave".to_string(),
        other => other.to_string(),
    }
}

fn collect(node: Uuid, status: NodeConnectionsStatus, out: &mut Vec<LiveIp>) {
    let users = status.result.map(|result| result.users).unwrap_or_default();
    for user in users {
        for seen in user.ips {
            let (Ok(ip), Ok(at)) = (
                seen.ip.trim().parse::<IpAddr>(),
                DateTime::parse_from_rfc3339(seen.last_seen.trim()),
            ) else {
                continue;
            };
            out.push(LiveIp {
                user: user.user_id.0,
                ip,
                node,
                last_seen: at.with_timezone(&Utc),
            });
        }
    }
}

struct Poll<'a> {
    remna: &'a dyn RemnawaveApi,
    pace: Pace,
    queue: VecDeque<Uuid>,
    asked: Vec<Asked>,
    found: Vec<LiveIp>,
    answered: usize,
    silent: Vec<Uuid>,
    missing: usize,
    broken: Option<RemnaError>,
}

impl Poll<'_> {
    fn failed(&mut self, node: Uuid, err: RemnaError) {
        self.silent.push(node);
        match trouble(&err) {
            Trouble::Missing => self.missing += 1,
            Trouble::Node => {}
            Trouble::Panel => self.broken = Some(err),
        }
    }

    async fn ask(&mut self) {
        while self.broken.is_none() && self.asked.len() < AT_ONCE {
            let Some(node) = self.queue.pop_front() else {
                return;
            };
            match self.remna.request_node_connections(node).await {
                Ok(job) => self.asked.push(Asked {
                    node,
                    job: job.job_id,
                    at: Instant::now(),
                }),
                Err(err) => self.failed(node, err),
            }
        }
    }

    async fn look(&mut self) -> bool {
        let mut moved = false;
        for asked in std::mem::take(&mut self.asked) {
            if self.broken.is_some() {
                self.silent.push(asked.node);
                continue;
            }
            match self.remna.node_connections(&asked.job).await {
                Ok(status) if status.is_failed => {
                    self.silent.push(asked.node);
                    moved = true;
                }
                Ok(status) if status.is_completed => {
                    collect(asked.node, status, &mut self.found);
                    self.answered += 1;
                    moved = true;
                }
                Ok(_) if asked.at.elapsed() >= self.pace.node => {
                    self.silent.push(asked.node);
                    moved = true;
                }
                Ok(_) => self.asked.push(asked),
                Err(err) => {
                    self.failed(asked.node, err);
                    moved = true;
                }
            }
        }
        moved
    }

    async fn run(&mut self) {
        let started = Instant::now();
        loop {
            self.ask().await;
            if self.asked.is_empty() && (self.queue.is_empty() || self.broken.is_some()) {
                break;
            }
            let moved = self.look().await;
            if self.broken.is_some() || started.elapsed() >= self.pace.total {
                break;
            }
            if !moved {
                tokio::time::sleep(self.pace.pause).await;
            }
        }
        self.silent
            .extend(self.asked.drain(..).map(|asked| asked.node));
        self.silent.extend(self.queue.drain(..));
    }
}

pub async fn poll(remna: &dyn RemnawaveApi, pace: Pace) -> Result<LiveIps, RemnaError> {
    let mut nodes: VecDeque<Uuid> = remna
        .nodes()
        .await?
        .into_iter()
        .filter(|node| node.is_connected && !node.is_disabled)
        .map(|node| node.uuid)
        .collect();
    let total = nodes.len();
    if total > 0 {
        nodes.rotate_left(rand::random::<usize>() % total);
    }
    let mut poll = Poll {
        remna,
        pace,
        queue: nodes,
        asked: Vec::new(),
        found: Vec::new(),
        answered: 0,
        silent: Vec::new(),
        missing: 0,
        broken: None,
    };
    poll.run().await;
    if poll.answered == 0
        && let Some(err) = poll.broken
    {
        return Err(err);
    }
    let problem = if poll.answered == 0 && poll.missing > 0 {
        Some(TOO_OLD.to_string())
    } else {
        poll.broken.map(plain_text)
    };
    Ok(LiveIps {
        nodes: total,
        silent: poll.silent,
        found: poll.found,
        problem,
    })
}

fn host_of(address: &str) -> &str {
    address.trim().trim_matches(['[', ']'])
}

fn made_up(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let last = host.rsplit('.').next().unwrap_or_default();
    !host.contains('.')
        || matches!(
            last,
            "example" | "test" | "invalid" | "localhost" | "local" | "internal"
        )
        || ["example.com", "example.net", "example.org"]
            .iter()
            .any(|known| host == *known || host.ends_with(&format!(".{known}")))
}

async fn resolve(host: String) -> Vec<IpAddr> {
    match tokio::time::timeout(NAME_TIME, tokio::net::lookup_host((host.as_str(), 0))).await {
        Ok(Ok(found)) => found.map(|at| at.ip()).collect(),
        _ => Vec::new(),
    }
}

async fn addresses(listed: impl Iterator<Item = String>) -> Vec<IpAddr> {
    let mut out: BTreeSet<IpAddr> = BTreeSet::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for address in listed {
        let host = host_of(&address);
        match host.parse::<IpAddr>() {
            Ok(ip) => {
                out.insert(ip);
            }
            Err(_) if host.is_empty() || made_up(host) => {}
            Err(_) => {
                names.insert(host.to_ascii_lowercase());
            }
        }
    }
    let names: Vec<String> = names.into_iter().take(NAMES_MAX).collect();
    for part in names.chunks(NAMES_AT_ONCE) {
        let mut set = tokio::task::JoinSet::new();
        for name in part {
            set.spawn(resolve(name.clone()));
        }
        while let Some(found) = set.join_next().await {
            out.extend(found.unwrap_or_default());
        }
    }
    out.into_iter().collect()
}

pub struct LiveIpOps<'a> {
    services: &'a Services,
}

impl LiveIpOps<'_> {
    pub async fn read(&self) -> ServiceResult<LiveIps> {
        let remna = self.services.remna()?;
        Ok(poll(remna.as_ref(), Pace::default()).await?)
    }

    pub async fn own_addresses(&self) -> ServiceResult<Vec<IpAddr>> {
        let remna = self.services.remna()?;
        let nodes = remna.nodes().await?;
        let hosts = remna.hosts().await?;
        Ok(addresses(
            nodes
                .into_iter()
                .map(|node| node.address)
                .chain(hosts.into_iter().map(|host| host.address)),
        )
        .await)
    }

    pub async fn devices(&self, from: u32) -> ServiceResult<RemnaDevices> {
        let remna = self.services.remna()?;
        let page = match remna
            .all_devices(DevicesQuery {
                start: from,
                size: DEVICES_PAGE,
            })
            .await
        {
            Ok(page) => page,
            Err(RemnaError::NotFound { .. } | RemnaError::Unsupported(_)) => {
                return Err(ServiceError::rejected("remna.devices", NO_DEVICES));
            }
            Err(err) => return Err(err.into()),
        };
        let count = u32::try_from(page.devices.len()).unwrap_or(u32::MAX);
        let next = from.saturating_add(count);
        let more = count > 0 && i64::from(next) < page.total && next < DEVICES_MAX;
        Ok(RemnaDevices {
            found: page
                .devices
                .into_iter()
                .map(|device| RemnaDevice {
                    user: device.user_id.0,
                    hwid: device.hwid,
                    platform: device.platform,
                    model: device.device_model,
                    ip: device.request_ip.and_then(|ip| ip.trim().parse().ok()),
                    last_seen: device.updated_at,
                })
                .collect(),
            next: more.then_some(next),
        })
    }
}

impl Services {
    pub fn live_ips(&self) -> LiveIpOps<'_> {
        LiveIpOps { services: self }
    }
}
