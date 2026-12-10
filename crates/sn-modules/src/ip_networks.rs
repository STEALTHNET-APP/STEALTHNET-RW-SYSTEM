use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    #[default]
    Unknown,
    Home,
    Mobile,
    Hosting,
    Cdn,
    Private,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize)]
pub struct IpNetwork {
    pub asn: Option<u32>,
    pub name: Option<String>,
    pub country: Option<String>,
    pub kind: NetworkKind,
}

impl IpNetwork {
    pub fn without_book(ip: IpAddr) -> Self {
        IpNetwork {
            kind: if private(ip) {
                NetworkKind::Private
            } else {
                NetworkKind::Unknown
            },
            ..IpNetwork::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct IpBookState {
    pub ready: bool,
    pub loaded_at: Option<DateTime<Utc>>,
    pub published_at: Option<DateTime<Utc>>,
    pub ranges: u32,
    pub networks: u32,
    pub problem: Option<String>,
}

pub fn plain(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
}

fn private_v6(ip: Ipv6Addr) -> bool {
    let [first, second, ..] = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || first & 0xfe00 == 0xfc00
        || first & 0xffc0 == 0xfe80
        || first == 0x2002
        || (first == 0x2001 && second == 0)
}

pub fn private(ip: IpAddr) -> bool {
    match plain(ip) {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => private_v6(v6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(raw: &str) -> IpAddr {
        raw.parse().unwrap()
    }

    #[test]
    fn служебные_адреса_отличаются_от_обычных() {
        for raw in [
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "100.127.255.255",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "ff02::1",
            "2002:c000:201::1",
            "2001:0:1::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(private(ip(raw)), "{raw}");
            assert_eq!(
                IpNetwork::without_book(ip(raw)).kind,
                NetworkKind::Private,
                "{raw}"
            );
        }
        for raw in [
            "192.0.2.1",
            "198.51.100.7",
            "203.0.113.9",
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "2001:db8::1",
            "::ffff:192.0.2.1",
        ] {
            assert!(!private(ip(raw)), "{raw}");
            assert_eq!(
                IpNetwork::without_book(ip(raw)),
                IpNetwork::default(),
                "{raw}"
            );
        }
    }

    #[test]
    fn адрес_ipv4_внутри_ipv6_читается_как_ipv4() {
        assert_eq!(plain(ip("::ffff:192.0.2.1")), ip("192.0.2.1"));
        assert_eq!(plain(ip("2001:db8::1")), ip("2001:db8::1"));
        assert_eq!(plain(ip("192.0.2.1")), ip("192.0.2.1"));
    }
}
