use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const TEXT_MAX: usize = 60;
const BYTES_MAX: f64 = 1e16;
const COUNT_MAX: f64 = 1e12;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub arch: Option<String>,
    pub cores: Option<i64>,
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub system: System,
    pub cpu: Option<f32>,
    pub cpu_peak: Option<f32>,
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
    pub packets_peak: Option<i64>,
    pub lost: Option<f32>,
    pub cookies: Option<f32>,
    pub queue: Option<f32>,
    pub tcp: Option<i64>,
    pub conntrack: Option<i64>,
    pub conntrack_max: Option<i64>,
    pub uptime: Option<i64>,
}

fn number(map: &Map<String, Value>, key: &str, most: f64) -> Option<f64> {
    map.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(0.0, most))
}

fn text(map: &Map<String, Value>, key: &str) -> Option<String> {
    let clean: String = map
        .get(key)?
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(TEXT_MAX)
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

impl Report {
    pub fn parse(body: &[u8]) -> Option<Self> {
        let map: Map<String, Value> = serde_json::from_slice(body).ok()?;
        let percent = |key| number(&map, key, 100.0).map(|n| n as f32);
        let rate = |key| number(&map, key, COUNT_MAX).map(|n| n as f32);
        let bytes = |key| number(&map, key, BYTES_MAX).map(|n| n as i64);
        let whole = |key| number(&map, key, COUNT_MAX).map(|n| n as i64);
        Some(Report {
            system: System {
                os: text(&map, "os"),
                kernel: text(&map, "kernel"),
                arch: text(&map, "arch"),
                cores: whole("cores"),
                agent: text(&map, "agent"),
            },
            cpu: percent("cpu"),
            cpu_peak: percent("cpu_peak"),
            steal: percent("steal"),
            mem_used: bytes("mem_used"),
            mem_total: bytes("mem_total"),
            disk_used: bytes("disk_used"),
            disk_total: bytes("disk_total"),
            rx: bytes("rx"),
            tx: bytes("tx"),
            rx_peak: bytes("rx_peak"),
            tx_peak: bytes("tx_peak"),
            packets: whole("packets"),
            packets_peak: whole("packets_peak"),
            lost: rate("lost"),
            cookies: rate("cookies"),
            queue: rate("queue"),
            tcp: whole("tcp"),
            conntrack: whole("conntrack"),
            conntrack_max: whole("conntrack_max"),
            uptime: whole("uptime"),
        })
    }
}
