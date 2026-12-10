use crate::VERSION;
use crate::sockets::{self, Seen};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

pub const LOOK_EVERY: Duration = Duration::from_secs(60);
pub const SEND_EVERY: Duration = Duration::from_secs(300);
const HEAVY_BYTES: u64 = 256 * 1024;
const STUCK_FROM: u64 = 12 * 1024;
const STUCK_TO: u64 = 24 * 1024;
const STUCK_SILENT_MS: u32 = 10_000;
const STUCK_RETRIES: u8 = 2;
const CONNECTIONS_MOST: usize = 100_000;
const NETWORKS_MOST: usize = 4_000;
pub const BODY_LONGEST: usize = 90_000;
const ROW_SPARE: usize = 3;
const SCALE: f64 = 1000.0;

#[derive(Debug, Clone, Copy, Default)]
struct Known {
    acked: u64,
    sent: u32,
    lost: u32,
    round: u32,
    passed: bool,
    stuck: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Sum {
    active: u32,
    sent: u64,
    lost: u64,
    speeds: u32,
    speed: i64,
    delays: u32,
    delay: i64,
    passed: u32,
    stuck: u32,
}

#[derive(Debug, Default)]
pub struct Quality {
    ports: Vec<u16>,
    primed: bool,
    failed: bool,
    round: u32,
    known: HashMap<u64, Known>,
    sums: BTreeMap<IpAddr, Sum>,
    people: HashSet<IpAddr>,
    look_at: Option<Instant>,
    send_at: Option<Instant>,
}

pub fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            IpAddr::V4(Ipv4Addr::new(a, b, c, 0))
        }
        IpAddr::V6(ip) => {
            let [a, b, c, ..] = ip.segments();
            IpAddr::V6(Ipv6Addr::new(a, b, c, 0, 0, 0, 0, 0))
        }
    }
}

pub fn outside(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            (0x2000..0x4000).contains(&first)
        }
    }
}

fn logarithm(value: f64) -> i64 {
    (value.max(1.0).ln() * SCALE).round() as i64
}

impl Quality {
    pub fn on(&self) -> bool {
        !self.ports.is_empty()
    }

    pub fn ports(&self) -> &[u16] {
        &self.ports
    }

    pub fn watch(&mut self, ports: &[u16], now: Instant) -> bool {
        if self.ports == ports {
            return false;
        }
        *self = Quality {
            ports: ports.to_vec(),
            look_at: Some(now),
            send_at: Some(now + SEND_EVERY),
            ..Quality::default()
        };
        true
    }

    pub fn look(&mut self, now: Instant) -> Option<io::Result<()>> {
        if !self.on() || self.look_at.is_some_and(|at| now < at) {
            return None;
        }
        self.look_at = Some(now + LOOK_EVERY);
        Some(self.look_now())
    }

    pub fn look_now(&mut self) -> io::Result<()> {
        let ports = self.ports.clone();
        self.begin();
        let looked = sockets::look(&ports, |seen| self.record(&seen));
        self.failed = looked.is_err();
        if looked.is_ok() {
            self.end();
        }
        looked
    }

    pub fn begin(&mut self) {
        self.round = self.round.saturating_add(1);
    }

    pub fn end(&mut self) {
        let round = self.round;
        self.known.retain(|_, known| known.round == round);
        self.primed = true;
    }

    pub fn record(&mut self, seen: &Seen) {
        if !self.ports.contains(&seen.port) || !outside(seen.remote) {
            return;
        }
        let info = seen.info;
        let before = self.known.get(&seen.id).copied();
        if before.is_none() && self.known.len() >= CONNECTIONS_MOST {
            return;
        }
        let base = match before {
            Some(known) => known,
            None if !self.primed => Known {
                acked: info.acked,
                sent: info.sent,
                lost: info.lost,
                ..Known::default()
            },
            None => Known::default(),
        };
        let silent = info.unacked > 0
            && info.silent_ms >= STUCK_SILENT_MS
            && info.retries >= STUCK_RETRIES
            && (STUCK_FROM..=STUCK_TO).contains(&info.acked);
        let passes = info.acked > STUCK_TO;
        self.known.insert(
            seen.id,
            Known {
                acked: info.acked,
                sent: info.sent,
                lost: info.lost,
                round: self.round,
                passed: base.passed || passes,
                stuck: base.stuck || silent,
            },
        );
        if !self.primed {
            return;
        }

        let acked = info.acked.saturating_sub(base.acked);
        let passed = passes && !base.passed;
        let stuck = silent && !base.stuck;
        let active = seen.open && acked > 0;
        if !active && !passed && !stuck {
            return;
        }
        let net = network(seen.remote);
        if !self.sums.contains_key(&net) && self.sums.len() >= NETWORKS_MOST {
            return;
        }
        self.people.insert(seen.remote);
        let sum = self.sums.entry(net).or_default();
        sum.passed += u32::from(passed);
        sum.stuck += u32::from(stuck);
        if !active {
            return;
        }
        sum.active += 1;
        sum.sent += u64::from(info.sent.saturating_sub(base.sent));
        sum.lost += u64::from(info.lost.saturating_sub(base.lost));
        if info.rtt_us > 0 {
            sum.delays += 1;
            sum.delay += logarithm(f64::from(info.rtt_us));
        }
        if acked >= HEAVY_BYTES && !info.limited && info.rate > 0 {
            sum.speeds += 1;
            sum.speed += logarithm(info.rate as f64);
        }
    }

    pub fn ready(&mut self, now: Instant) -> Vec<String> {
        if !self.on() || self.send_at.is_some_and(|at| now < at) {
            return Vec::new();
        }
        self.send_at = Some(now + SEND_EVERY);
        self.take()
    }

    pub fn take(&mut self) -> Vec<String> {
        let sums = std::mem::take(&mut self.sums);
        let mut people: HashMap<IpAddr, u32> = HashMap::new();
        for ip in std::mem::take(&mut self.people) {
            *people.entry(network(ip)).or_default() += 1;
        }
        let mut parts: Vec<Vec<String>> = vec![Vec::new()];
        let mut length = 0;
        for (net, sum) in &sums {
            let row = row(*net, people.get(net).copied().unwrap_or(0), sum);
            let takes = row.len() + ROW_SPARE;
            if length + takes > BODY_LONGEST {
                parts.push(Vec::new());
                length = 0;
            }
            length += takes;
            if let Some(part) = parts.last_mut() {
                part.push(row);
            }
        }
        let failed = self.failed;
        parts
            .iter()
            .map(|rows| {
                format!(
                    "{{\"agent\":\"{VERSION}\",\"failed\":{failed},\"rows\":[{}]}}",
                    rows.join(",")
                )
            })
            .collect()
    }
}

fn row(net: IpAddr, people: u32, sum: &Sum) -> String {
    let Sum {
        active,
        sent,
        lost,
        speeds,
        speed,
        delays,
        delay,
        passed,
        stuck,
    } = sum;
    format!(
        "[\"{net}\",{people},{active},{sent},{lost},{speeds},{speed},{delays},{delay},{passed},{stuck}]"
    )
}

#[cfg(test)]
mod tests;
