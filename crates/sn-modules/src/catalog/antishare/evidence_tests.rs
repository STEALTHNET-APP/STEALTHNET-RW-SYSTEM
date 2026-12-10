use super::evidence::*;
use super::judge::{Details, Episode, Kind, Mark};
use super::store::Seen;
use crate::ip_networks::{IpNetwork, NetworkKind};
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::ids::{ClientId, SubscriptionId};
use sn_store::ClientIp;
use std::collections::HashMap;
use std::net::IpAddr;
use uuid::Uuid;

fn at(minutes: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap() + Duration::minutes(minutes)
}

fn ip(raw: &str) -> IpAddr {
    raw.parse().unwrap()
}

fn node(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn seen(raw: &str, from: i64, to: i64, mark: Mark) -> Seen {
    Seen {
        ip: ip(raw),
        started_at: at(from),
        ended_at: at(to),
        nodes: vec![node(1)],
        mark,
        clients: 1,
    }
}

fn known(raw: &str, from: i64, to: i64) -> ClientIp {
    ClientIp {
        subscription_id: SubscriptionId(1),
        client_id: ClientId(1),
        ip: ip(raw),
        nodes: vec![node(2)],
        first_seen_at: at(from),
        last_seen_at: at(to),
    }
}

fn episode(kind: Kind, from: i64, to: i64) -> Episode {
    Episode {
        kind,
        details: Details::default(),
        started_at: at(from),
        ended_at: at(to),
    }
}

#[derive(Default)]
struct Case {
    seen: Vec<Seen>,
    history: Vec<ClientIp>,
    episodes: Vec<Episode>,
    networks: Vec<(&'static str, &'static str, NetworkKind)>,
    clients: Vec<(&'static str, u32)>,
    stale: bool,
    late: i64,
}

fn show(case: &Case) -> Evidence {
    let networks: HashMap<IpAddr, IpNetwork> = case
        .networks
        .iter()
        .map(|(raw, name, kind)| {
            (
                ip(raw),
                IpNetwork {
                    asn: None,
                    name: Some((*name).to_string()),
                    country: Some("RU".into()),
                    kind: *kind,
                },
            )
        })
        .collect();
    let clients: HashMap<IpAddr, u32> = case.clients.iter().map(|(raw, n)| (ip(raw), *n)).collect();
    let nodes = HashMap::from([
        (node(1), "Амстердам".to_string()),
        (node(2), "Варшава".to_string()),
    ]);
    evidence(&Facts {
        from: at(-24 * 60),
        to: at(case.late),
        gap: Duration::minutes(12),
        checked_at: (!case.stale).then(|| at(0)),
        seen: &case.seen,
        history: &case.history,
        networks: &networks,
        clients: &clients,
        nodes: &nodes,
        episodes: &case.episodes,
    })
}

const HOME: NetworkKind = NetworkKind::Home;

fn marks(shown: &Evidence) -> Vec<Mark> {
    shown.lanes.iter().map(|lane| lane.mark).collect()
}

#[test]
fn ipv6_и_ipv4_одного_оператора_на_одной_дорожке() {
    let shown = show(&Case {
        seen: vec![
            seen("192.0.2.10", -60, 0, Mark::Counted),
            seen("2001:db8:1::10", -50, 0, Mark::Counted),
            seen("198.51.100.10", -30, 0, Mark::Counted),
        ],
        networks: vec![
            ("192.0.2.10", "Ростелеком", HOME),
            ("2001:db8:1::10", "Ростелеком", HOME),
            ("198.51.100.10", "Дом.ру", HOME),
        ],
        ..Case::default()
    });
    let lanes: Vec<(&str, usize, usize)> = shown
        .lanes
        .iter()
        .map(|lane| {
            (
                lane.name.as_deref().unwrap(),
                lane.ips.len(),
                lane.bars.len(),
            )
        })
        .collect();
    assert_eq!(lanes, [("Ростелеком", 2, 1), ("Дом.ру", 1, 1)]);
    assert_eq!(shown.addresses.len(), 3);
}

#[test]
fn две_квартиры_одного_оператора_на_разных_дорожках() {
    let shown = show(&Case {
        seen: vec![
            seen("192.0.2.10", -60, 0, Mark::Counted),
            seen("203.0.113.10", -60, 0, Mark::Counted),
        ],
        networks: vec![
            ("192.0.2.10", "Ростелеком", HOME),
            ("203.0.113.10", "Ростелеком", HOME),
        ],
        ..Case::default()
    });
    assert_eq!(shown.lanes.len(), 2);
    assert!(shown.lanes.iter().all(|lane| lane.counted));
}

#[test]
fn телефон_на_ходу_одной_строкой_и_не_в_счёт() {
    let mobile = NetworkKind::Mobile;
    let shown = show(&Case {
        seen: vec![
            seen("198.51.100.1", -90, -60, Mark::Mobile),
            seen("198.51.100.77", -55, -30, Mark::Mobile),
            seen("203.0.113.5", -25, 0, Mark::Mobile),
            seen("192.0.2.10", -60, 0, Mark::Counted),
        ],
        networks: vec![
            ("198.51.100.1", "МТС", mobile),
            ("198.51.100.77", "МТС", mobile),
            ("203.0.113.5", "МТС", mobile),
            ("192.0.2.10", "Ростелеком", HOME),
        ],
        ..Case::default()
    });
    assert_eq!(shown.lanes.len(), 2);
    assert!(shown.lanes[0].counted && !shown.lanes[1].counted);
    assert_eq!(marks(&shown), [Mark::Counted, Mark::Mobile]);
    assert_eq!(shown.lanes[1].ips.len(), 3);
    assert_eq!(shown.lanes[1].bars.len(), 1);
    assert_eq!(shown.addresses.len(), 2);
    let phone = &shown.addresses[1];
    assert_eq!(phone.ips, ["203.0.113.5", "198.51.100.77", "198.51.100.1"]);
    assert_eq!((phone.counted, phone.now), (false, true));
    assert_eq!(phone.first_at, at(-90));
}

#[test]
fn общие_чужие_и_служебные_сети_внизу_и_не_в_счёт() {
    let shown = show(&Case {
        seen: vec![
            seen("203.0.113.130", -600, 0, Mark::Cdn),
            seen("203.0.113.70", -600, 0, Mark::Hosting),
            seen("198.51.100.5", -600, 0, Mark::Shared),
            seen("192.0.2.10", -20, 0, Mark::Counted),
        ],
        networks: vec![
            ("203.0.113.130", "Cloudflare", NetworkKind::Cdn),
            ("203.0.113.70", "Hetzner", NetworkKind::Hosting),
            ("198.51.100.5", "Гостиница", HOME),
            ("192.0.2.10", "Ростелеком", HOME),
        ],
        ..Case::default()
    });
    assert_eq!(shown.lanes[0].name.as_deref(), Some("Ростелеком"));
    assert_eq!(
        shown
            .lanes
            .iter()
            .map(|lane| lane.counted)
            .collect::<Vec<_>>(),
        [true, false, false, false]
    );
    let mut reasons = marks(&shown);
    reasons[1..].sort_unstable_by_key(|mark| mark.as_str());
    assert_eq!(
        reasons,
        [Mark::Counted, Mark::Cdn, Mark::Hosting, Mark::Shared]
    );
    assert_eq!(shown.addresses[0].ips, ["192.0.2.10"]);
    assert!(shown.addresses[1..].iter().all(|a| !a.counted));
}

#[test]
fn полосы_склеиваются_через_пропущенный_опрос_и_не_выходят_за_край() {
    let shown = show(&Case {
        seen: vec![
            seen("192.0.2.10", -2_000, -1_300, Mark::Counted),
            seen("192.0.2.10", -600, -500, Mark::Counted),
            seen("192.0.2.10", -490, -400, Mark::Counted),
            seen("192.0.2.10", -300, -200, Mark::Counted),
        ],
        episodes: vec![
            episode(Kind::Networks, -2_000, -1_400),
            episode(Kind::Networks, -1_500, -1_300),
            episode(Kind::Countries, -500, -420),
            episode(Kind::Networks, -600, -400),
            episode(Kind::Device, -600, -400),
            episode(Kind::Travel, -600, -600),
            episode(Kind::Hosting, -600, -400),
        ],
        networks: vec![("192.0.2.10", "Ростелеком", HOME)],
        ..Case::default()
    });
    let bars: Vec<(DateTime<Utc>, DateTime<Utc>)> = shown.lanes[0]
        .bars
        .iter()
        .map(|bar| (bar.from, bar.to))
        .collect();
    assert_eq!(
        bars,
        [
            (at(-1_440), at(-1_300)),
            (at(-600), at(-400)),
            (at(-300), at(-200)),
        ]
    );
    let hot: Vec<(DateTime<Utc>, DateTime<Utc>, Kind)> = shown
        .hot
        .iter()
        .map(|hot| (hot.from, hot.to, hot.kind))
        .collect();
    assert_eq!(
        hot,
        [
            (at(-1_440), at(-1_400), Kind::Networks),
            (at(-1_440), at(-1_300), Kind::Networks),
            (at(-600), at(-400), Kind::Networks),
            (at(-500), at(-420), Kind::Countries),
        ]
    );
}

#[test]
fn общий_мобильный_адрес_не_выдаётся_за_телефон() {
    let shown = show(&Case {
        seen: vec![
            seen("198.51.100.1", -90, -60, Mark::Shared),
            seen("203.0.113.5", -50, -30, Mark::Mobile),
            seen("203.0.113.5", -20, 0, Mark::Counted),
        ],
        networks: vec![
            ("198.51.100.1", "МТС", NetworkKind::Mobile),
            ("203.0.113.5", "МТС", NetworkKind::Mobile),
        ],
        ..Case::default()
    });
    assert_eq!(marks(&shown), [Mark::Mobile, Mark::Shared]);
    let counted: Vec<bool> = shown.lanes[0].bars.iter().map(|bar| bar.counted).collect();
    assert_eq!(counted, [false, true]);
}

#[test]
fn то_что_видно_в_последней_проверке_тянется_до_конца_шкалы() {
    let case = Case {
        seen: vec![
            seen("192.0.2.10", -60, 0, Mark::Counted),
            seen("198.51.100.10", -60, -5, Mark::Counted),
            seen("203.0.113.70", -60, 0, Mark::Hosting),
        ],
        episodes: vec![
            episode(Kind::Networks, -60, 0),
            episode(Kind::Countries, -60, -5),
        ],
        networks: vec![
            ("192.0.2.10", "Ростелеком", HOME),
            ("198.51.100.10", "Дом.ру", HOME),
            ("203.0.113.70", "Hetzner", NetworkKind::Hosting),
        ],
        late: 4,
        ..Case::default()
    };
    let ends = |shown: &Evidence| -> (Vec<DateTime<Utc>>, Vec<DateTime<Utc>>) {
        (
            shown.lanes.iter().map(|lane| lane.bars[0].to).collect(),
            shown.hot.iter().map(|hot| hot.to).collect(),
        )
    };
    let shown = show(&case);
    assert_eq!(
        ends(&shown),
        (vec![at(4), at(-5), at(4)], vec![at(-5), at(4)])
    );
    assert_eq!(shown.addresses[0].last_at, at(0));
    let stale = show(&Case {
        stale: true,
        ..case
    });
    assert_eq!(
        ends(&stale),
        (vec![at(0), at(-5), at(0)], vec![at(-5), at(0)])
    );
}

#[test]
fn адреса_из_истории_добавляются_к_найденным() {
    let case = Case {
        seen: vec![seen("192.0.2.10", -60, 0, Mark::Counted)],
        history: vec![
            known("192.0.2.10", -900, 0),
            known("198.51.100.10", -800, -700),
            known("198.51.100.20", -9_000, -8_000),
            known("203.0.113.5", -700, -600),
            known("203.0.113.9", -700, -500),
        ],
        networks: vec![
            ("192.0.2.10", "Ростелеком", HOME),
            ("198.51.100.10", "Дом.ру", HOME),
            ("203.0.113.5", "Кафе", HOME),
            ("203.0.113.9", "МТС", NetworkKind::Mobile),
        ],
        clients: vec![("203.0.113.5", 23)],
        ..Case::default()
    };
    let shown = show(&case);
    let rows: Vec<(&str, bool, bool, u32)> = shown
        .addresses
        .iter()
        .map(|a| (a.ips[0].as_str(), a.now, a.counted, a.clients))
        .collect();
    assert_eq!(
        rows,
        [
            ("192.0.2.10", true, true, 1),
            ("198.51.100.10", false, true, 1),
            ("203.0.113.9", false, false, 1),
            ("203.0.113.5", false, false, 23),
        ]
    );
    assert_eq!(shown.addresses[0].nodes, ["Амстердам"]);
    assert_eq!(shown.addresses[1].nodes, ["Варшава"]);
    assert_eq!(shown.addresses[3].mark, Mark::Shared);
    assert_eq!(shown.lanes.len(), 1);
    let stale = show(&Case {
        stale: true,
        ..case
    });
    assert!(stale.addresses.iter().all(|a| !a.now));
}

#[test]
fn большие_списки_обрезаются_с_числом_остатка() {
    let many: Vec<Seen> = (0..100)
        .map(|n| seen(&format!("192.0.{n}.1"), -100 - n, 0, Mark::Counted))
        .collect();
    let shown = show(&Case {
        seen: many,
        ..Case::default()
    });
    assert_eq!(shown.lanes.len() + shown.more_lanes, 1);
    assert_eq!(shown.addresses.len(), ADDRESSES_MAX);
    assert_eq!(shown.more_addresses, 40);

    let spread: Vec<Seen> = (0..20)
        .map(|n| seen(&format!("2001:db8:{n:x}::1"), -100 - n, 0, Mark::Counted))
        .collect();
    let networks = (0..20)
        .map(|n| {
            let raw: &'static str = Box::leak(format!("2001:db8:{n:x}::1").into_boxed_str());
            (raw, "Ростелеком", HOME)
        })
        .collect();
    let shown = show(&Case {
        seen: spread,
        networks,
        ..Case::default()
    });
    assert_eq!(shown.lanes.len(), LANES_MAX);
    assert_eq!(shown.more_lanes, 8);
    assert_eq!(shown.lanes[0].bars[0].from, at(-119));
}

#[test]
fn пустые_улики_не_ломают_страницу() {
    let shown = show(&Case::default());
    assert!(shown.lanes.is_empty() && shown.hot.is_empty() && shown.addresses.is_empty());
    assert_eq!((shown.more_lanes, shown.more_addresses), (0, 0));
}
