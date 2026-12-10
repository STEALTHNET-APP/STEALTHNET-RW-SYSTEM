use super::geo::{
    COUNTRY_OPERATORS, Country, Draft, Geography, HOSTS_MOST, Host, OPERATORS_MOST, Operator,
    Period,
};
use crate::ip_networks::{IpNetwork, NetworkKind};
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::ids::ClientId;
use sn_store::ClientSeen;
use std::net::{IpAddr, Ipv6Addr};

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
}

fn network(name: &str, country: Option<&str>, kind: NetworkKind) -> IpNetwork {
    IpNetwork {
        asn: Some(64500),
        name: (!name.is_empty()).then(|| name.to_string()),
        country: country.map(str::to_string),
        kind,
    }
}

fn home(name: &str, country: &str) -> IpNetwork {
    network(name, Some(country), NetworkKind::Home)
}

fn mobile(name: &str, country: &str) -> IpNetwork {
    network(name, Some(country), NetworkKind::Mobile)
}

fn hosting(name: &str) -> IpNetwork {
    network(name, Some("DE"), NetworkKind::Hosting)
}

#[derive(Default)]
struct Scene {
    seen: Vec<ClientSeen>,
    networks: Vec<(IpAddr, IpNetwork)>,
}

impl Scene {
    fn on(&mut self, client: i64, network: IpNetwork, hours_ago: i64) {
        let number = u128::try_from(self.networks.len()).unwrap();
        let ip = IpAddr::V6(Ipv6Addr::from((0x2001_0db8_u128 << 96) + number));
        self.seen.push(ClientSeen {
            client_id: ClientId(client),
            ip,
            last_seen_at: now() - Duration::hours(hours_ago),
        });
        self.networks.push((ip, network));
    }

    fn shown(self, period: Period) -> Geography {
        let mut draft = Draft::default();
        for (seen, network) in self.seen.chunks(3).zip(self.networks.chunks(3)) {
            draft.read(seen, network.to_vec(), now());
        }
        draft.tally().shown(period)
    }
}

fn scene(all: &[(i64, IpNetwork)]) -> Scene {
    let mut scene = Scene::default();
    for (client, network) in all {
        scene.on(*client, network.clone(), 1);
    }
    scene
}

fn countries(found: &Geography) -> Vec<(&str, u32)> {
    found
        .countries
        .iter()
        .map(|Country { code, clients }| (code.as_str(), *clients))
        .collect()
}

fn operators(found: &Geography) -> Vec<(&str, u32)> {
    found
        .operators
        .iter()
        .map(|operator| (operator.name.as_str(), operator.clients))
        .collect()
}

#[test]
fn клиент_считается_один_раз_в_стране_и_у_оператора() {
    let found = scene(&[
        (1, home("Ростелеком", "RU")),
        (1, home("Ростелеком", "RU")),
        (1, mobile("МТС", "RU")),
        (2, mobile("МТС", "RU")),
        (2, home("Казахтелеком", "KZ")),
        (3, home("Дом.ру", "RU")),
    ])
    .shown(Period::Day);
    assert_eq!((found.clients, found.hosted, found.lost), (3, 0, 0));
    assert_eq!(countries(&found), [("RU", 3), ("KZ", 1)]);
    assert_eq!(
        operators(&found),
        [
            ("МТС", 2),
            ("Дом.ру", 1),
            ("Казахтелеком", 1),
            ("Ростелеком", 1)
        ]
    );
    assert!(found.hosts.is_empty());
}

#[test]
fn хостинги_и_чужие_vpn_в_страны_не_входят() {
    let found = scene(&[
        (1, hosting("Hetzner Online GmbH")),
        (1, home("Ростелеком", "RU")),
        (2, hosting("Hetzner Online GmbH")),
        (3, network("Cloudflare, Inc.", None, NetworkKind::Cdn)),
        (3, network("", None, NetworkKind::Private)),
        (4, network("", None, NetworkKind::Private)),
    ])
    .shown(Period::Week);
    assert_eq!((found.clients, found.hosted, found.lost), (3, 3, 0));
    assert_eq!(countries(&found), [("RU", 1)]);
    assert_eq!(operators(&found), [("Ростелеком", 1)]);
    assert_eq!(
        found.hosts,
        [
            Host {
                name: "Hetzner Online GmbH".into(),
                clients: 2
            },
            Host {
                name: "Cloudflare, Inc.".into(),
                clients: 1
            },
        ]
    );
}

#[test]
fn период_считается_по_последнему_подключению() {
    let scene = || {
        let mut scene = Scene::default();
        scene.on(1, home("Ростелеком", "RU"), 2);
        scene.on(1, mobile("МТС", "RU"), 30);
        scene.on(1, home("Казахтелеком", "KZ"), 24 * 10);
        scene.on(2, home("Дом.ру", "RU"), 24 * 5);
        scene.on(3, hosting("Selectel"), 24 * 12);
        scene.on(4, home("Ростелеком", "RU"), 24);
        scene.on(5, home("Ростелеком", "RU"), 24 * 7);
        scene
    };
    let day = scene().shown(Period::Day);
    assert_eq!((day.clients, day.hosted), (2, 0));
    assert_eq!(countries(&day), [("RU", 2)]);
    assert_eq!(operators(&day), [("Ростелеком", 2)]);
    let week = scene().shown(Period::Week);
    assert_eq!((week.clients, week.hosted), (4, 0));
    assert_eq!(countries(&week), [("RU", 4)]);
    assert_eq!(
        operators(&week),
        [("Ростелеком", 3), ("Дом.ру", 1), ("МТС", 1)]
    );
    let all = scene().shown(Period::All);
    assert_eq!((all.clients, all.hosted), (5, 1));
    assert_eq!(countries(&all), [("RU", 4), ("KZ", 1)]);
    assert_eq!(all.hosts.len(), 1);
}

#[test]
fn страна_которую_не_узнать_считается_отдельно() {
    let found = scene(&[
        (1, network("Arelion", None, NetworkKind::Home)),
        (2, IpNetwork::default()),
        (3, home("", "TR")),
        (3, IpNetwork::default()),
    ])
    .shown(Period::All);
    assert_eq!((found.clients, found.lost), (3, 2));
    assert_eq!(countries(&found), [("TR", 1)]);
    assert_eq!(
        found.operators,
        [
            Operator {
                name: "AS64500".into(),
                country: Some("TR".into()),
                kind: NetworkKind::Home,
                clients: 1
            },
            Operator {
                name: "Arelion".into(),
                country: None,
                kind: NetworkKind::Home,
                clients: 1
            },
        ]
    );
}

#[test]
fn без_страны_только_тот_у_кого_её_не_видно_ни_по_одному_адресу() {
    let lost = || network("Arelion", None, NetworkKind::Home);
    let scene = || {
        let mut scene = Scene::default();
        scene.on(1, lost(), 1);
        scene.on(1, home("Ростелеком", "RU"), 2);
        scene.on(2, lost(), 1);
        scene.on(2, home("Ростелеком", "RU"), 24 * 3);
        scene.on(3, lost(), 24 * 3);
        scene.on(3, home("Казахтелеком", "KZ"), 24 * 12);
        scene.on(4, lost(), 24 * 9);
        scene.on(4, hosting("Selectel"), 1);
        scene
    };
    assert_eq!(scene().shown(Period::Day).lost, 1);
    assert_eq!(scene().shown(Period::Week).lost, 1);
    assert_eq!(scene().shown(Period::All).lost, 1);
}

#[test]
fn вид_оператора_по_большинству_клиентов() {
    let kind = |networks: &[(i64, IpNetwork)]| scene(networks).shown(Period::Day).operators[0].kind;
    assert_eq!(
        kind(&[
            (1, mobile("МТС", "RU")),
            (2, mobile("МТС", "RU")),
            (3, home("МТС", "RU")),
        ]),
        NetworkKind::Mobile
    );
    assert_eq!(
        kind(&[
            (1, mobile("МТС", "RU")),
            (1, home("МТС", "RU")),
            (2, home("МТС", "RU")),
        ]),
        NetworkKind::Home
    );
    assert_eq!(
        kind(&[(1, network("МТС", Some("RU"), NetworkKind::Unknown))]),
        NetworkKind::Unknown
    );
}

#[test]
fn одинаковые_названия_в_разных_странах_не_смешиваются() {
    let found = scene(&[
        (1, home("Vodafone", "DE")),
        (2, home("Vodafone", "DE")),
        (2, home("Vodafone", "TR")),
    ])
    .shown(Period::Day);
    let shown: Vec<(Option<&str>, u32)> = found
        .operators
        .iter()
        .map(|operator| (operator.country.as_deref(), operator.clients))
        .collect();
    assert_eq!(shown, [(Some("DE"), 2), (Some("TR"), 1)]);
}

#[test]
fn длинные_списки_обрезаются_но_своя_страна_не_пропадает() {
    let mut scene = Scene::default();
    for number in 0..OPERATORS_MOST + 50 {
        let name = format!("Оператор {number:04}");
        scene.on(1, home(&name, "RU"), 1);
        scene.on(2, home(&name, "RU"), 1);
    }
    for number in 0..COUNTRY_OPERATORS + 5 {
        scene.on(3, home(&format!("Оператор {number:04}"), "TR"), 1);
    }
    for number in 0..HOSTS_MOST + 20 {
        scene.on(4, hosting(&format!("Хостинг {number:04}")), 1);
    }
    let found = scene.shown(Period::Day);
    let of = |code: &str| {
        found
            .operators
            .iter()
            .filter(|operator| operator.country.as_deref() == Some(code))
            .count()
    };
    assert_eq!((of("RU"), of("TR")), (OPERATORS_MOST, COUNTRY_OPERATORS));
    assert_eq!(found.hosts.len(), HOSTS_MOST);
    assert_eq!(countries(&found), [("RU", 2), ("TR", 1)]);
}
