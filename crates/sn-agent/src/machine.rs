use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const FILESYSTEMS: [&str; 9] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "f2fs", "jfs", "bcachefs",
];
const NAME_LONGEST: usize = 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cpu {
    pub busy: u64,
    pub steal: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Link {
    pub rx: u64,
    pub tx: u64,
    pub packets: u64,
    pub lost: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Volume {
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Trouble {
    pub cookies: u64,
    pub queue: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counters {
    pub cpu: Option<Cpu>,
    pub links: BTreeMap<String, Link>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub cores: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Level {
    pub uptime: Option<u64>,
    pub memory: Option<Volume>,
    pub disk: Option<Volume>,
    pub tcp: Option<u64>,
    pub conntrack: Option<u64>,
    pub conntrack_max: Option<u64>,
}

pub fn cpu(stat: &str) -> Option<Cpu> {
    let line = stat.lines().find(|line| line.starts_with("cpu "))?;
    let values: Vec<u64> = line
        .split_ascii_whitespace()
        .skip(1)
        .map(|v| v.parse().unwrap_or(0))
        .collect();
    if values.len() < 4 {
        return None;
    }
    let at = |i: usize| values.get(i).copied().unwrap_or(0);
    let busy = at(0) + at(1) + at(2) + at(5) + at(6);
    let steal = at(7);
    Some(Cpu {
        busy,
        steal,
        total: busy + steal + at(3) + at(4),
    })
}

pub fn cores(stat: &str) -> Option<u64> {
    let count = stat
        .lines()
        .filter(|line| {
            line.strip_prefix("cpu")
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        })
        .count();
    (count > 0).then_some(count as u64)
}

pub fn memory(meminfo: &str) -> Option<Volume> {
    let field = |name: &str| {
        meminfo.lines().find_map(|line| {
            line.strip_prefix(name)?
                .strip_prefix(':')?
                .split_ascii_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    };
    let total = field("MemTotal")?;
    let free = field("MemAvailable").or_else(|| {
        Some(field("MemFree")? + field("Buffers").unwrap_or(0) + field("Cached").unwrap_or(0))
    })?;
    Some(Volume {
        used: total.saturating_sub(free) * 1024,
        total: total * 1024,
    })
}

pub fn links(dev: &str) -> BTreeMap<String, Link> {
    dev.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let n: Vec<u64> = rest
                .split_ascii_whitespace()
                .map(|v| v.parse().ok())
                .collect::<Option<_>>()?;
            if n.len() < 16 {
                return None;
            }
            Some((
                name.trim().to_string(),
                Link {
                    rx: n[0],
                    packets: n[1],
                    lost: n[3] + n[4],
                    tx: n[8],
                },
            ))
        })
        .collect()
}

pub fn counter(text: &str, section: &str, field: &str) -> Option<u64> {
    let mut lines = text.lines();
    while let (Some(head), Some(row)) = (lines.next(), lines.next()) {
        let Some(names) = head
            .strip_prefix(section)
            .and_then(|rest| rest.strip_prefix(':'))
        else {
            continue;
        };
        let index = names.split_ascii_whitespace().position(|n| n == field)?;
        return row.split_ascii_whitespace().nth(index + 1)?.parse().ok();
    }
    None
}

pub fn backlog(softnet: &str) -> u64 {
    softnet
        .lines()
        .filter_map(|line| line.split_ascii_whitespace().nth(1))
        .filter_map(|hex| u64::from_str_radix(hex, 16).ok())
        .sum()
}

pub fn default_link(route: &str, route6: &str) -> Option<String> {
    route
        .lines()
        .skip(1)
        .find_map(|line| {
            let n: Vec<&str> = line.split_ascii_whitespace().collect();
            (n.len() >= 8 && n[1] == "00000000" && n[7] == "00000000").then(|| n[0].to_string())
        })
        .or_else(|| {
            route6.lines().find_map(|line| {
                let n: Vec<&str> = line.split_ascii_whitespace().collect();
                (n.len() >= 10 && n[0].bytes().all(|b| b == b'0') && n[1] == "00" && n[9] != "lo")
                    .then(|| n[9].to_string())
            })
        })
}

pub fn os_name(release: &str) -> Option<String> {
    let field = |name: &str| {
        release
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(|value| value.trim().trim_matches(['"', '\'']).to_string())
            .filter(|value| !value.is_empty())
    };
    let name = match (field("NAME"), field("VERSION_ID")) {
        (Some(name), Some(version)) => format!("{name} {version}"),
        (Some(name), None) => name,
        _ => field("PRETTY_NAME")?,
    };
    Some(short(&name))
}

fn short(text: &str) -> String {
    text.trim().chars().take(NAME_LONGEST).collect()
}

fn unescaped(path: &str) -> String {
    path.replace("\\040", " ").replace("\\011", "\t")
}

pub fn volumes(mounts: &str) -> Vec<String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = vec!["/".to_string()];
    for line in mounts.lines() {
        let mut fields = line.split_ascii_whitespace();
        let (Some(device), Some(path), Some(kind)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if !FILESYSTEMS.contains(&kind) || seen.contains(&device) {
            continue;
        }
        seen.push(device);
        if path != "/" && path != "/boot" && !path.starts_with("/boot/") {
            out.push(unescaped(path));
        }
    }
    out
}

fn volume(path: &str) -> Option<Volume> {
    let stat = rustix::fs::statvfs(path).ok()?;
    let used = stat.f_blocks.saturating_sub(stat.f_bfree);
    let total = used + stat.f_bavail;
    (total > 0).then(|| Volume {
        used: used * stat.f_frsize,
        total: total * stat.f_frsize,
    })
}

fn fuller(a: Volume, b: Volume) -> Volume {
    let share = |v: Volume| v.used as f64 / v.total.max(1) as f64;
    if share(b) > share(a) { b } else { a }
}

#[derive(Debug, Clone)]
pub struct Machine {
    root: PathBuf,
}

impl Default for Machine {
    fn default() -> Self {
        Machine::at("/")
    }
}

impl Machine {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Machine { root: root.into() }
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap_or_default()
    }

    fn number(&self, path: &str) -> Option<u64> {
        self.text(path).trim().parse().ok()
    }

    fn real(&self, name: &str) -> bool {
        let dir: &Path = &self.root.join("sys/class/net").join(name);
        dir.join("device").exists() && !dir.join("master/device").exists()
    }

    fn chosen(&self, links: &BTreeMap<String, Link>) -> Vec<String> {
        let real: Vec<String> = links.keys().filter(|n| self.real(n)).cloned().collect();
        if !real.is_empty() {
            return real;
        }
        match default_link(
            &self.text("proc/net/route"),
            &self.text("proc/net/ipv6_route"),
        ) {
            Some(name) if links.contains_key(&name) => vec![name],
            _ => links.keys().filter(|n| *n != "lo").cloned().collect(),
        }
    }

    pub fn counters(&self) -> Counters {
        let mut links = links(&self.text("proc/net/dev"));
        let chosen = self.chosen(&links);
        links.retain(|name, _| chosen.contains(name));
        Counters {
            cpu: cpu(&self.text("proc/stat")),
            links,
        }
    }

    pub fn trouble(&self) -> Trouble {
        let netstat = self.text("proc/net/netstat");
        let tcp = |field: &str| counter(&netstat, "TcpExt", field).unwrap_or(0);
        Trouble {
            cookies: tcp("SyncookiesSent"),
            queue: tcp("ListenDrops") + backlog(&self.text("proc/net/softnet_stat")),
        }
    }

    pub fn about(&self) -> About {
        let kernel = short(&self.text("proc/sys/kernel/osrelease"));
        About {
            os: os_name(&self.text("etc/os-release")),
            kernel: (!kernel.is_empty()).then_some(kernel),
            cores: cores(&self.text("proc/stat")),
        }
    }

    pub fn level(&self) -> Level {
        Level {
            uptime: self
                .text("proc/uptime")
                .split('.')
                .next()
                .and_then(|v| v.trim().parse().ok()),
            memory: memory(&self.text("proc/meminfo")),
            disk: volumes(&self.text("proc/self/mounts"))
                .iter()
                .filter_map(|path| volume(path))
                .reduce(fuller),
            tcp: counter(&self.text("proc/net/snmp"), "Tcp", "CurrEstab"),
            conntrack: self.number("proc/sys/net/netfilter/nf_conntrack_count"),
            conntrack_max: self
                .number("proc/sys/net/netfilter/nf_conntrack_max")
                .filter(|n| *n > 0),
        }
    }
}

#[cfg(test)]
mod tests;
