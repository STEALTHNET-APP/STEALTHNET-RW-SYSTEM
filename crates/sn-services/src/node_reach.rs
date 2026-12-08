use crate::infra::{HostNodeView, host_nodes};
use chrono::NaiveDate;
use sn_modules::{NodeDaily, ReachNode, ReachTarget};
use sn_remnawave::{Host, Inbound, NodeDetails, NodesUsage};
use std::net::IpAddr;
use uuid::Uuid;

const UDP_KINDS: [&str; 4] = ["hysteria", "hysteria2", "tuic", "wireguard"];
const UDP_NETWORKS: [&str; 3] = ["kcp", "mkcp", "quic"];

fn tcp(inbound: &Inbound) -> bool {
    let kind = inbound.kind.trim().to_ascii_lowercase();
    let network = inbound
        .network
        .as_deref()
        .unwrap_or("tcp")
        .trim()
        .to_ascii_lowercase();
    !UDP_KINDS.contains(&kind.as_str()) && !UDP_NETWORKS.contains(&network.as_str())
}

fn clean(address: &str) -> String {
    address.trim().trim_matches(['[', ']']).to_ascii_lowercase()
}

fn same(a: &str, b: &str) -> bool {
    let a = clean(a);
    !a.is_empty() && a == clean(b)
}

fn domain(address: &str) -> bool {
    let host = clean(address);
    host.parse::<IpAddr>().is_err() && host.contains('.')
}

fn tls_name(host: &Host, security: &str) -> Option<String> {
    host.sni
        .as_deref()
        .map(str::trim)
        .filter(|sni| !sni.is_empty())
        .map(str::to_string)
        .or_else(|| (security == "tls" && domain(&host.address)).then(|| clean(&host.address)))
}

fn port(raw: i64) -> Option<u16> {
    u16::try_from(raw).ok().filter(|p| *p > 0)
}

pub fn reach_nodes(details: &[NodeDetails], hosts: &[Host]) -> Vec<ReachNode> {
    let views: Vec<HostNodeView> = details.iter().map(HostNodeView::from).collect();
    let owners: Vec<(&Host, Vec<Uuid>)> = hosts
        .iter()
        .filter(|host| !host.is_disabled)
        .map(|host| (host, host_nodes(host, &views)))
        .collect();
    details
        .iter()
        .map(|detail| {
            let node = &detail.node;
            let inbounds: &[Inbound] = detail
                .config_profile
                .as_ref()
                .map(|p| p.active_inbounds.as_slice())
                .unwrap_or_default();
            let mut targets: Vec<ReachTarget> = Vec::new();
            for (host, nodes) in &owners {
                if !nodes.contains(&node.uuid) {
                    continue;
                }
                let Some(inbound) = inbounds
                    .iter()
                    .find(|i| Some(i.uuid) == host.inbound.config_profile_inbound_uuid)
                else {
                    continue;
                };
                if !tcp(inbound) {
                    continue;
                }
                let listen = inbound.port.and_then(port);
                let Some(port) = (if same(&host.address, &node.address) {
                    port(host.port).or(listen)
                } else {
                    listen
                }) else {
                    continue;
                };
                let security = inbound
                    .security
                    .as_deref()
                    .unwrap_or("none")
                    .trim()
                    .to_ascii_lowercase();
                let sni = if matches!(security.as_str(), "tls" | "reality") {
                    tls_name(host, &security)
                } else {
                    None
                };
                let target = ReachTarget { port, sni };
                if !targets.contains(&target) {
                    targets.push(target);
                }
            }
            targets.sort_by(|a, b| (a.port, &a.sni).cmp(&(b.port, &b.sni)));
            ReachNode {
                uuid: node.uuid,
                name: node.name.clone(),
                address: node.address.trim().to_string(),
                serving: node.is_connected && !node.is_disabled,
                targets,
            }
        })
        .collect()
}

pub fn nodes_daily(usage: NodesUsage) -> Vec<NodeDaily> {
    let days: Vec<Option<NaiveDate>> = usage
        .categories
        .iter()
        .map(|day| NaiveDate::parse_from_str(day.get(..10).unwrap_or(day), "%Y-%m-%d").ok())
        .collect();
    usage
        .series
        .into_iter()
        .map(|series| NodeDaily {
            uuid: series.uuid,
            name: series.name,
            days: days
                .iter()
                .zip(&series.data)
                .filter_map(|(day, bytes)| Some(((*day)?, bytes.max(0.0).round() as i64)))
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_remnawave::fake::sample_node;
    use sn_remnawave::{HostInbound, NodeConfigProfile, NodeUsageSeries};

    const PROFILE: Uuid = Uuid::from_u128(10);
    const REALITY: Uuid = Uuid::from_u128(11);
    const XHTTP: Uuid = Uuid::from_u128(12);
    const KCP: Uuid = Uuid::from_u128(13);
    const HYSTERIA: Uuid = Uuid::from_u128(14);
    const TLS: Uuid = Uuid::from_u128(15);
    const SPARE: Uuid = Uuid::from_u128(16);
    const DE: Uuid = Uuid::from_u128(21);
    const NL: Uuid = Uuid::from_u128(22);

    fn inbound(uuid: Uuid, kind: &str, network: &str, security: &str, port: i64) -> Inbound {
        Inbound {
            uuid,
            profile_uuid: Some(PROFILE),
            tag: format!("{kind}-{network}"),
            kind: kind.into(),
            network: Some(network.into()),
            security: Some(security.into()),
            port: Some(port),
        }
    }

    fn node(uuid: Uuid, name: &str, address: &str, inbounds: Vec<Inbound>) -> NodeDetails {
        let mut node = sample_node(uuid, name, "DE");
        node.address = address.into();
        node.is_connected = true;
        node.is_disabled = false;
        let mut details = NodeDetails::from(node);
        details.config_profile = Some(NodeConfigProfile {
            active_config_profile_uuid: Some(PROFILE),
            active_inbounds: inbounds,
        });
        details
    }

    fn host(n: u128, inbound: Uuid, address: &str, port: i64, sni: Option<&str>) -> Host {
        Host {
            uuid: Uuid::from_u128(n),
            view_position: n as i64,
            remark: format!("host {n}"),
            address: address.into(),
            port,
            sni: sni.map(str::to_string),
            inbound: HostInbound {
                config_profile_uuid: Some(PROFILE),
                config_profile_inbound_uuid: Some(inbound),
            },
            ..Host::default()
        }
    }

    #[test]
    fn цели_проверки_берутся_из_входящих_tcp_с_хостами() {
        let details = vec![
            node(
                DE,
                "DE-1",
                "203.0.113.41",
                vec![
                    inbound(REALITY, "vless", "tcp", "reality", 443),
                    inbound(XHTTP, "vless", "xhttp", "none", 8443),
                    inbound(KCP, "vless", "kcp", "none", 9000),
                    inbound(HYSTERIA, "hysteria", "hysteria", "tls", 9443),
                    inbound(TLS, "trojan", "ws", "tls", 2053),
                    inbound(SPARE, "vless", "tcp", "none", 7000),
                ],
            ),
            node(
                NL,
                "NL-1",
                "nl.example.test",
                vec![inbound(REALITY, "vless", "tcp", "reality", 443)],
            ),
        ];
        let mut off = host(7, TLS, "de.example.test", 2053, None);
        off.is_disabled = true;
        let mut bound = host(8, REALITY, "nl.example.test", 443, Some("www.example.org"));
        bound.nodes = vec![NL];
        let hosts = vec![
            host(1, REALITY, " 203.0.113.41 ", 443, Some("www.example.com")),
            host(2, XHTTP, "203.0.113.41", 8444, None),
            host(3, KCP, "203.0.113.41", 9000, None),
            host(4, HYSTERIA, "203.0.113.41", 9443, Some("h.example.test")),
            host(5, TLS, "de.example.test", 2053, None),
            off,
            bound,
        ];
        let reach = reach_nodes(&details, &hosts);
        assert_eq!(reach.len(), 2);
        assert_eq!(reach[0].name, "DE-1");
        assert!(reach[0].serving);
        assert_eq!(
            reach[0].targets,
            vec![
                ReachTarget {
                    port: 443,
                    sni: Some("www.example.com".into()),
                },
                ReachTarget {
                    port: 2053,
                    sni: Some("de.example.test".into()),
                },
                ReachTarget {
                    port: 8444,
                    sni: None,
                },
            ]
        );
        assert_eq!(
            reach[1].targets,
            vec![ReachTarget {
                port: 443,
                sni: Some("www.example.org".into()),
            }]
        );
    }

    #[test]
    fn нода_не_в_сети_и_без_хостов() {
        let mut details = node(
            DE,
            "DE-1",
            "203.0.113.41",
            vec![inbound(REALITY, "vless", "tcp", "reality", 443)],
        );
        details.node.is_connected = false;
        let reach = reach_nodes(&[details], &[]);
        assert!(!reach[0].serving);
        assert!(reach[0].targets.is_empty());
    }

    #[test]
    fn трафик_по_дням_из_рядов_remnawave() {
        let usage = NodesUsage {
            categories: vec![
                "2026-12-01".into(),
                "2026-12-02T00:00:00Z".into(),
                "?".into(),
            ],
            series: vec![NodeUsageSeries {
                uuid: DE,
                name: "DE-1".into(),
                country_code: "DE".into(),
                total: 30.0,
                data: vec![10.4, -1.0, 20.0],
            }],
            ..NodesUsage::default()
        };
        let daily = nodes_daily(usage);
        assert_eq!(daily.len(), 1);
        assert_eq!(
            daily[0].days,
            vec![
                (NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 10),
                (NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(), 0),
            ]
        );
    }
}
