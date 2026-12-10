use super::judge::{self, Episode, Kind, Mark};
use super::store::Seen;
use crate::ip_networks::{IpNetwork, NetworkKind};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sn_store::ClientIp;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use uuid::Uuid;

pub const LANES_MAX: usize = 12;
pub const ADDRESSES_MAX: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Bar {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub counted: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Lane {
    pub name: Option<String>,
    pub country: Option<String>,
    pub kind: NetworkKind,
    pub mark: Mark,
    pub counted: bool,
    pub ips: Vec<String>,
    pub bars: Vec<Bar>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Hot {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub kind: Kind,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Address {
    pub ips: Vec<String>,
    pub name: Option<String>,
    pub country: Option<String>,
    pub kind: NetworkKind,
    pub nodes: Vec<String>,
    pub first_at: DateTime<Utc>,
    pub last_at: DateTime<Utc>,
    pub now: bool,
    pub counted: bool,
    pub mark: Mark,
    pub clients: u32,
}

#[derive(Clone, Serialize)]
pub struct Evidence {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub lanes: Vec<Lane>,
    pub more_lanes: usize,
    pub hot: Vec<Hot>,
    pub addresses: Vec<Address>,
    pub more_addresses: usize,
}

pub struct Facts<'a> {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub gap: Duration,
    pub checked_at: Option<DateTime<Utc>>,
    pub seen: &'a [Seen],
    pub history: &'a [ClientIp],
    pub networks: &'a HashMap<IpAddr, IpNetwork>,
    pub clients: &'a HashMap<IpAddr, u32>,
    pub nodes: &'a HashMap<Uuid, String>,
    pub episodes: &'a [Episode],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Class {
    Home,
    Mobile,
    Shared,
    Hosting,
    Cdn,
}

impl Class {
    const fn mark(self) -> Mark {
        match self {
            Class::Home => Mark::Counted,
            Class::Mobile => Mark::Mobile,
            Class::Shared => Mark::Shared,
            Class::Hosting => Mark::Hosting,
            Class::Cdn => Mark::Cdn,
        }
    }
}

impl Facts<'_> {
    fn now(&self, at: DateTime<Utc>) -> bool {
        self.checked_at.is_some_and(|checked| at >= checked)
    }

    fn end(&self, at: DateTime<Utc>) -> DateTime<Utc> {
        if self.now(at) {
            self.to
        } else {
            at.clamp(self.from, self.to)
        }
    }
}

fn class(network: &IpNetwork, mark: Mark) -> Class {
    match mark {
        Mark::Shared => Class::Shared,
        Mark::Hosting => Class::Hosting,
        Mark::Cdn => Class::Cdn,
        Mark::Mobile => Class::Mobile,
        Mark::Counted if network.kind == NetworkKind::Mobile => Class::Mobile,
        Mark::Counted => Class::Home,
    }
}

fn block(ip: IpAddr, class: Class, kind: NetworkKind) -> (u8, u64) {
    if class != Class::Home {
        return (0, 0);
    }
    let (v4, v6) = match kind {
        NetworkKind::Unknown => (16, 32),
        _ => (20, 48),
    };
    match ip {
        IpAddr::V4(ip) => (4, u64::from(u32::from(ip) >> (32 - v4))),
        IpAddr::V6(ip) => (6, (u128::from(ip) >> (128 - v6)) as u64),
    }
}

type LaneKey = (Class, String, Option<String>, (u8, u64));

struct Draft {
    network: IpNetwork,
    ips: Vec<IpAddr>,
    bars: Vec<Bar>,
}

fn joined(mut bars: Vec<Bar>, gap: Duration) -> Vec<Bar> {
    bars.sort_by_key(|bar| (bar.counted, bar.from, bar.to));
    let mut out: Vec<Bar> = Vec::with_capacity(bars.len());
    for bar in bars {
        match out.last_mut() {
            Some(last) if last.counted == bar.counted && bar.from - last.to <= gap => {
                last.to = last.to.max(bar.to);
            }
            _ => out.push(bar),
        }
    }
    out.sort_by_key(|bar| (bar.from, bar.to));
    out
}

fn paired(mut drafts: BTreeMap<LaneKey, Draft>) -> Vec<(LaneKey, Draft)> {
    let sixes: Vec<LaneKey> = drafts.keys().filter(|key| key.3.0 == 6).cloned().collect();
    let mut taken: HashMap<(Class, String, Option<String>), usize> = HashMap::new();
    for key in sixes {
        let owner = (key.0, key.1.clone(), key.2.clone());
        let index = taken.entry(owner).or_default();
        let target = drafts
            .keys()
            .filter(|k| k.0 == key.0 && k.1 == key.1 && k.2 == key.2 && k.3.0 == 4)
            .nth(*index)
            .cloned();
        *index += 1;
        if let Some(target) = target
            && let Some(six) = drafts.remove(&key)
            && let Some(four) = drafts.get_mut(&target)
        {
            four.ips.extend(six.ips);
            four.bars.extend(six.bars);
        }
    }
    drafts.into_iter().collect()
}

fn lanes(facts: &Facts<'_>) -> (Vec<Lane>, usize) {
    let mut drafts: BTreeMap<LaneKey, Draft> = BTreeMap::new();
    for seen in facts.seen {
        let network = facts.networks.get(&seen.ip).cloned().unwrap_or_default();
        let class = class(&network, seen.mark);
        let (name, country) = judge::operator(&network);
        let key = (class, name, country, block(seen.ip, class, network.kind));
        let draft = drafts.entry(key).or_insert_with(|| Draft {
            network,
            ips: Vec::new(),
            bars: Vec::new(),
        });
        if !draft.ips.contains(&seen.ip) {
            draft.ips.push(seen.ip);
        }
        draft.bars.push(Bar {
            from: seen.started_at.max(facts.from),
            to: facts.end(seen.ended_at),
            counted: seen.mark == Mark::Counted,
        });
    }
    let mut out: Vec<Lane> = paired(drafts)
        .into_iter()
        .map(|(key, draft)| Lane {
            name: draft.network.name,
            country: draft.network.country,
            kind: draft.network.kind,
            mark: key.0.mark(),
            counted: draft.bars.iter().any(|bar| bar.counted),
            ips: draft.ips.iter().map(IpAddr::to_string).collect(),
            bars: joined(draft.bars, facts.gap),
        })
        .collect();
    let length = |lane: &Lane| -> i64 {
        lane.bars
            .iter()
            .map(|bar| (bar.to - bar.from).num_seconds().max(1))
            .sum()
    };
    out.sort_by_key(|lane| (!lane.counted, std::cmp::Reverse(length(lane))));
    let more = out.len().saturating_sub(LANES_MAX);
    out.truncate(LANES_MAX);
    (out, more)
}

fn hot(facts: &Facts<'_>) -> Vec<Hot> {
    let mut out: Vec<Hot> = facts
        .episodes
        .iter()
        .filter(|episode| episode.kind.lasts() && episode.ended_at >= facts.from)
        .map(|episode| Hot {
            from: episode.started_at.clamp(facts.from, facts.to),
            to: facts.end(episode.ended_at),
            kind: episode.kind,
        })
        .collect();
    out.sort_by_key(|hot| (hot.from, hot.to));
    out
}

fn mark_of(network: &IpNetwork, clients: u32) -> Mark {
    match network.kind {
        NetworkKind::Cdn | NetworkKind::Private => Mark::Cdn,
        NetworkKind::Hosting => Mark::Hosting,
        _ if clients >= judge::SHARED_CLIENTS => Mark::Shared,
        NetworkKind::Mobile => Mark::Mobile,
        NetworkKind::Home | NetworkKind::Unknown => Mark::Counted,
    }
}

struct Row {
    ip: IpAddr,
    network: IpNetwork,
    nodes: Vec<Uuid>,
    first_at: DateTime<Utc>,
    last_at: DateTime<Utc>,
    now: bool,
    mark: Mark,
    clients: u32,
}

fn rows(facts: &Facts<'_>) -> Vec<Row> {
    let mut out: BTreeMap<IpAddr, Row> = BTreeMap::new();
    for seen in facts.seen {
        let now = facts.now(seen.ended_at);
        match out.get_mut(&seen.ip) {
            Some(row) => {
                for node in &seen.nodes {
                    if !row.nodes.contains(node) {
                        row.nodes.push(*node);
                    }
                }
                row.clients = row.clients.max(seen.clients);
                if seen.ended_at > row.last_at {
                    row.first_at = seen.started_at;
                    row.last_at = seen.ended_at;
                    row.mark = seen.mark;
                    row.now = now;
                }
            }
            None => {
                out.insert(
                    seen.ip,
                    Row {
                        ip: seen.ip,
                        network: facts.networks.get(&seen.ip).cloned().unwrap_or_default(),
                        nodes: seen.nodes.clone(),
                        first_at: seen.started_at,
                        last_at: seen.ended_at,
                        now,
                        mark: seen.mark,
                        clients: seen.clients,
                    },
                );
            }
        }
    }
    for known in facts.history {
        if out.contains_key(&known.ip) || known.last_seen_at < facts.from {
            continue;
        }
        let network = facts.networks.get(&known.ip).cloned().unwrap_or_default();
        let clients = facts.clients.get(&known.ip).copied().unwrap_or(1);
        out.insert(
            known.ip,
            Row {
                ip: known.ip,
                mark: mark_of(&network, clients),
                network,
                nodes: known.nodes.clone(),
                first_at: known.first_seen_at.max(facts.from),
                last_at: known.last_seen_at,
                now: false,
                clients,
            },
        );
    }
    out.into_values().collect()
}

fn addresses(facts: &Facts<'_>) -> (Vec<Address>, usize) {
    let mut list = rows(facts);
    list.sort_by_key(|row| (!row.now, std::cmp::Reverse(row.last_at), row.ip));
    let names = |nodes: &[Uuid]| -> Vec<String> {
        let mut names: Vec<String> = nodes
            .iter()
            .filter_map(|node| facts.nodes.get(node).cloned())
            .collect();
        names.sort();
        names.dedup();
        names
    };
    let mut out: Vec<Address> = Vec::new();
    let mut moving: HashMap<(String, Option<String>), usize> = HashMap::new();
    for row in list {
        let nodes = names(&row.nodes);
        if row.mark == Mark::Mobile
            && let Some(at) = moving.get(&judge::operator(&row.network))
            && let Some(kept) = out.get_mut(*at)
        {
            kept.ips.push(row.ip.to_string());
            for node in nodes {
                if !kept.nodes.contains(&node) {
                    kept.nodes.push(node);
                }
            }
            kept.first_at = kept.first_at.min(row.first_at);
            kept.clients = kept.clients.max(row.clients);
            continue;
        }
        if row.mark == Mark::Mobile {
            moving.insert(judge::operator(&row.network), out.len());
        }
        out.push(Address {
            ips: vec![row.ip.to_string()],
            name: row.network.name,
            country: row.network.country,
            kind: row.network.kind,
            nodes,
            first_at: row.first_at,
            last_at: row.last_at,
            now: row.now,
            counted: row.mark == Mark::Counted,
            mark: row.mark,
            clients: row.clients,
        });
    }
    out.sort_by_key(|address| !address.counted);
    let more = out.len().saturating_sub(ADDRESSES_MAX);
    out.truncate(ADDRESSES_MAX);
    (out, more)
}

pub fn evidence(facts: &Facts<'_>) -> Evidence {
    let (lanes, more_lanes) = lanes(facts);
    let (addresses, more_addresses) = addresses(facts);
    Evidence {
        from: facts.from,
        to: facts.to,
        lanes,
        more_lanes,
        hot: hot(facts),
        addresses,
        more_addresses,
    }
}
