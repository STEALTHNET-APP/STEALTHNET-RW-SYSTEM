use crate::services::Services;
use sn_domain::settings::keys;
use sn_modules::catalog::domains::names;
use sn_modules::{DomainOrigin, DomainSighting, DomainSightings};
use sn_remnawave::{Host, Inbound};
use sn_store::Db;
use std::collections::BTreeSet;
use std::net::IpAddr;

const UDP_KINDS: [&str; 4] = ["hysteria", "hysteria2", "tuic", "wireguard"];
const UDP_NETWORKS: [&str; 3] = ["kcp", "mkcp", "quic"];
pub(crate) const SITE_ENV: &str = "SN_SITE";
pub(crate) const WWW_ENV: &str = "SN_SITE_WWW";
pub(crate) const ALIASES_ENV: &str = "SN_SITE_ALIASES";
const ALIASES_MAX: usize = 50;

#[derive(Debug, Clone, Default)]
pub struct Inputs<'a> {
    pub public_url: Option<&'a str>,
    pub site: Option<&'a str>,
    pub www: Option<&'a str>,
    pub aliases: Option<&'a str>,
    pub link_domain: Option<&'a str>,
    pub remna_url: Option<&'a str>,
    pub sub_domain: Option<&'a str>,
    pub hosts: &'a [Host],
    pub inbounds: &'a [Inbound],
}

pub fn web(raw: &str) -> Option<(String, u16, bool)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (scheme, rest) = raw.split_once("://").unwrap_or(("https", raw));
    let tls = scheme.eq_ignore_ascii_case("https");
    if !tls && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?.trim();
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, port.parse::<u16>().ok().filter(|p| *p > 0)?),
        None => (host, if tls { 443 } else { 80 }),
    };
    Some((names::domain(name)?, port, tls))
}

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

fn security(host: &Host, inbound: Option<&Inbound>) -> String {
    let layer = host
        .security_layer
        .as_deref()
        .unwrap_or("DEFAULT")
        .trim()
        .to_ascii_uppercase();
    match layer.as_str() {
        "TLS" => "tls".into(),
        "NONE" => "none".into(),
        _ => inbound
            .and_then(|i| i.security.as_deref())
            .unwrap_or("none")
            .trim()
            .to_ascii_lowercase(),
    }
}

fn clean_address(raw: &str) -> Option<String> {
    let bare = raw.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if bare.is_empty() {
        return None;
    }
    if bare.parse::<IpAddr>().is_ok() {
        return Some(bare);
    }
    names::domain(&bare)
}

fn port(raw: i64) -> Option<u16> {
    u16::try_from(raw).ok().filter(|p| *p > 0)
}

fn push(
    out: &mut Vec<DomainSighting>,
    origin: DomainOrigin,
    detail: Option<&str>,
    found: (String, u16, bool),
) {
    let (name, port, tls) = found;
    out.push(DomainSighting {
        origin,
        detail: detail.map(str::to_string),
        name,
        address: None,
        port,
        tls,
    });
}

fn registrable(name: &str) -> Option<String> {
    names::candidates(name).into_iter().next()
}

fn host_name(host: &Host) -> Option<String> {
    clean_address(&host.address).filter(|a| a.parse::<IpAddr>().is_err())
}

fn own_domains(out: &[DomainSighting], hosts: &[Host], inbounds: &[Inbound]) -> BTreeSet<String> {
    let mut own: BTreeSet<String> = out.iter().filter_map(|s| registrable(&s.name)).collect();
    for host in hosts.iter().filter(|h| !h.is_disabled) {
        own.extend(host_name(host).as_deref().and_then(registrable));
        let inbound = inbounds
            .iter()
            .find(|i| Some(i.uuid) == host.inbound.config_profile_inbound_uuid);
        if security(host, inbound) == "tls" {
            own.extend(
                host.sni
                    .as_deref()
                    .and_then(names::domain)
                    .as_deref()
                    .and_then(registrable),
            );
        }
    }
    own
}

fn host_sightings(
    out: &mut Vec<DomainSighting>,
    hosts: &[Host],
    inbounds: &[Inbound],
    own: &BTreeSet<String>,
) {
    for host in hosts.iter().filter(|h| !h.is_disabled) {
        let inbound = inbounds
            .iter()
            .find(|i| Some(i.uuid) == host.inbound.config_profile_inbound_uuid);
        let security = security(host, inbound);
        let over_tcp = inbound.is_none_or(tcp);
        let Some(port) = port(host.port).or_else(|| inbound.and_then(|i| i.port).and_then(port))
        else {
            continue;
        };
        let address = clean_address(&host.address);
        let address_name = host_name(host);
        let sni = host.sni.as_deref().and_then(names::domain).filter(|sni| {
            security != "reality" || registrable(sni).is_some_and(|d| own.contains(&d))
        });
        let detail = Some(host.remark.trim())
            .filter(|r| !r.is_empty())
            .map(str::to_string);
        let checked = match security.as_str() {
            "tls" => sni.clone().or_else(|| address_name.clone()),
            "reality" => sni.clone(),
            _ => None,
        };
        let mut named: Vec<String> = Vec::new();
        if over_tcp && let Some(name) = checked {
            out.push(DomainSighting {
                origin: DomainOrigin::Host,
                detail: detail.clone(),
                address: address.clone().filter(|a| *a != name),
                name: name.clone(),
                port,
                tls: true,
            });
            named.push(name);
        }
        for name in [address_name, sni].into_iter().flatten() {
            if named.contains(&name) {
                continue;
            }
            out.push(DomainSighting {
                origin: DomainOrigin::Host,
                detail: detail.clone(),
                address: None,
                name: name.clone(),
                port,
                tls: false,
            });
            named.push(name);
        }
    }
}

pub fn sightings(input: &Inputs<'_>) -> Vec<DomainSighting> {
    let mut out = Vec::new();
    if let Some(found) = input.public_url.and_then(web) {
        push(&mut out, DomainOrigin::Panel, None, found);
    }
    if let Some((name, _, _)) = input.site.and_then(web)
        && !out.iter().any(|s| s.name == name)
    {
        push(&mut out, DomainOrigin::Panel, None, (name, 443, true));
    }
    let aliases = input
        .www
        .into_iter()
        .chain(input.aliases.into_iter().flat_map(str::split_whitespace))
        .take(ALIASES_MAX);
    for alias in aliases {
        if let Some((name, _, _)) = web(alias) {
            push(&mut out, DomainOrigin::Alias, None, (name, 443, true));
        }
    }
    if let Some(found) = input.link_domain.and_then(web) {
        push(
            &mut out,
            DomainOrigin::Subscription,
            Some("ссылки подписки"),
            found,
        );
    }
    if let Some(found) = input.sub_domain.and_then(web) {
        push(
            &mut out,
            DomainOrigin::Subscription,
            Some("подписка Remnawave"),
            found,
        );
    }
    if let Some(found) = input.remna_url.and_then(web) {
        push(&mut out, DomainOrigin::Remnawave, None, found);
    }
    let own = own_domains(&out, input.hosts, input.inbounds);
    host_sightings(&mut out, input.hosts, input.inbounds, &own);
    out
}

pub(crate) fn env_text(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub async fn collect(services: &Services) -> DomainSightings {
    let settings = services.settings();
    let mut problems = Vec::new();
    let remna_url = match services.store().conn().await {
        Ok(mut conn) => conn
            .settings()
            .get_as::<String>(keys::REMNA_URL)
            .await
            .ok()
            .flatten()
            .filter(|u| !u.trim().is_empty()),
        Err(err) => {
            problems.push(format!("база недоступна: {err}"));
            None
        }
    }
    .or_else(|| services.env().remna.as_ref().map(|r| r.url.clone()));
    let mut sub_domain = None;
    let mut hosts = Vec::new();
    let mut inbounds = Vec::new();
    if let Ok(remna) = services.remna() {
        match remna.configuration().await {
            Ok(config) => sub_domain = Some(config.misc.sub_public_domain),
            Err(err) => problems.push(format!("Remnawave не отдал настройки: {err}")),
        }
        match remna.hosts().await {
            Ok(found) => hosts = found,
            Err(err) => problems.push(format!("Remnawave не отдал хосты: {err}")),
        }
        match remna.config_profiles().await {
            Ok(profiles) => {
                inbounds = profiles
                    .config_profiles
                    .into_iter()
                    .flat_map(|p| p.inbounds)
                    .collect();
            }
            Err(err) => problems.push(format!("Remnawave не отдал профили: {err}")),
        }
    }
    let site = env_text(SITE_ENV);
    let www = env_text(WWW_ENV);
    let aliases = env_text(ALIASES_ENV);
    let found = sightings(&Inputs {
        public_url: settings.public_url.as_deref(),
        site: site.as_deref(),
        www: www.as_deref(),
        aliases: aliases.as_deref(),
        link_domain: settings.shared_remna.link_domain.as_deref(),
        remna_url: remna_url.as_deref(),
        sub_domain: sub_domain.as_deref(),
        hosts: &hosts,
        inbounds: &inbounds,
    });
    DomainSightings { found, problems }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_remnawave::HostInbound;
    use uuid::Uuid;

    fn inbound(uuid: Uuid, kind: &str, security: &str, port: i64) -> Inbound {
        Inbound {
            uuid,
            profile_uuid: None,
            tag: kind.to_string(),
            kind: kind.to_string(),
            network: Some("tcp".into()),
            security: Some(security.to_string()),
            port: Some(port),
        }
    }

    fn host(remark: &str, address: &str, port: i64, sni: Option<&str>, inbound: Uuid) -> Host {
        Host {
            uuid: Uuid::new_v4(),
            remark: remark.into(),
            address: address.into(),
            port,
            sni: sni.map(str::to_string),
            inbound: HostInbound {
                config_profile_uuid: None,
                config_profile_inbound_uuid: Some(inbound),
            },
            ..Host::default()
        }
    }

    fn found(list: &[DomainSighting]) -> Vec<(DomainOrigin, String, Option<String>, u16, bool)> {
        list.iter()
            .map(|s| (s.origin, s.name.clone(), s.address.clone(), s.port, s.tls))
            .collect()
    }

    #[test]
    fn адреса_панели_ссылок_и_remnawave_становятся_доменами() {
        let list = sightings(&Inputs {
            public_url: Some("https://Panel.Example.com/"),
            site: Some("panel.example.com"),
            www: Some("www.example.com"),
            aliases: Some("old-example.com  bad_name example.online"),
            link_domain: Some("sub2.example.com:8443/p"),
            remna_url: Some("http://remnawave:3000"),
            sub_domain: Some("sub.example.com/api/sub"),
            ..Inputs::default()
        });
        assert_eq!(
            found(&list),
            vec![
                (
                    DomainOrigin::Panel,
                    "panel.example.com".into(),
                    None,
                    443,
                    true
                ),
                (
                    DomainOrigin::Alias,
                    "www.example.com".into(),
                    None,
                    443,
                    true
                ),
                (
                    DomainOrigin::Alias,
                    "old-example.com".into(),
                    None,
                    443,
                    true
                ),
                (
                    DomainOrigin::Alias,
                    "example.online".into(),
                    None,
                    443,
                    true
                ),
                (
                    DomainOrigin::Subscription,
                    "sub2.example.com".into(),
                    None,
                    8443,
                    true
                ),
                (
                    DomainOrigin::Subscription,
                    "sub.example.com".into(),
                    None,
                    443,
                    true
                ),
            ]
        );
    }

    #[test]
    fn домен_из_установки_подхватывается_без_адреса_панели() {
        let list = sightings(&Inputs {
            site: Some("example.com"),
            ..Inputs::default()
        });
        assert_eq!(
            found(&list),
            vec![(DomainOrigin::Panel, "example.com".into(), None, 443, true)]
        );
    }

    #[test]
    fn внешний_адрес_remnawave_по_http_проверяется_только_регистрацией() {
        let list = sightings(&Inputs {
            remna_url: Some("http://remna.example.net:3000"),
            ..Inputs::default()
        });
        assert_eq!(
            found(&list),
            vec![(
                DomainOrigin::Remnawave,
                "remna.example.net".into(),
                None,
                3000,
                false
            )]
        );
    }

    #[test]
    fn хосты_дают_имя_sni_адрес_и_порт() {
        let tls = Uuid::new_v4();
        let reality = Uuid::new_v4();
        let plain = Uuid::new_v4();
        let udp = Uuid::new_v4();
        let mut hysteria = inbound(udp, "hysteria2", "tls", 8443);
        hysteria.network = None;
        let inbounds = vec![
            inbound(tls, "vless", "tls", 443),
            inbound(reality, "vless", "reality", 443),
            inbound(plain, "vless", "none", 80),
            hysteria,
        ];
        let mut disabled = host("Off", "off.example.com", 443, None, tls);
        disabled.is_disabled = true;
        let mut forced = host("Forced", "cdn.example.org", 0, None, plain);
        forced.security_layer = Some("TLS".into());
        let hosts = vec![
            host("DE-1", "de1.example.com", 443, None, tls),
            host("FI-1", "203.0.113.7", 443, Some("www.example.com"), reality),
            host("NL-1", "nl1.example.com", 0, None, plain),
            host("UDP", "udp.example.com", 8443, None, udp),
            disabled,
            forced,
            host("IP only", "198.51.100.1", 443, None, plain),
        ];
        let list = sightings(&Inputs {
            hosts: &hosts,
            inbounds: &inbounds,
            ..Inputs::default()
        });
        assert_eq!(
            found(&list),
            vec![
                (
                    DomainOrigin::Host,
                    "de1.example.com".into(),
                    None,
                    443,
                    true
                ),
                (
                    DomainOrigin::Host,
                    "www.example.com".into(),
                    Some("203.0.113.7".into()),
                    443,
                    true
                ),
                (
                    DomainOrigin::Host,
                    "nl1.example.com".into(),
                    None,
                    80,
                    false
                ),
                (
                    DomainOrigin::Host,
                    "udp.example.com".into(),
                    None,
                    8443,
                    false
                ),
                (DomainOrigin::Host, "cdn.example.org".into(), None, 80, true),
            ]
        );
        assert_eq!(list[0].detail.as_deref(), Some("DE-1"));
    }

    #[test]
    fn чужой_sni_reality_не_проверяется_а_свой_проверяется() {
        let reality = Uuid::new_v4();
        let inbounds = vec![inbound(reality, "vless", "reality", 443)];
        let hosts = vec![
            host(
                "SE-1",
                "se1.example.com",
                443,
                Some("www.example.net"),
                reality,
            ),
            host(
                "SE-2",
                "se2.example.com",
                443,
                Some("steal.example.com"),
                reality,
            ),
            host(
                "SE-3",
                "198.51.100.9",
                443,
                Some("www.example.org"),
                reality,
            ),
        ];
        let list = sightings(&Inputs {
            hosts: &hosts,
            inbounds: &inbounds,
            ..Inputs::default()
        });
        assert_eq!(
            found(&list),
            vec![
                (
                    DomainOrigin::Host,
                    "se1.example.com".into(),
                    None,
                    443,
                    false
                ),
                (
                    DomainOrigin::Host,
                    "steal.example.com".into(),
                    Some("se2.example.com".into()),
                    443,
                    true
                ),
                (
                    DomainOrigin::Host,
                    "se2.example.com".into(),
                    None,
                    443,
                    false
                ),
            ]
        );
        let list = sightings(&Inputs {
            public_url: Some("https://panel.example.org"),
            hosts: &hosts[2..],
            inbounds: &inbounds,
            ..Inputs::default()
        });
        assert_eq!(
            found(&list),
            vec![
                (
                    DomainOrigin::Panel,
                    "panel.example.org".into(),
                    None,
                    443,
                    true
                ),
                (
                    DomainOrigin::Host,
                    "www.example.org".into(),
                    Some("198.51.100.9".into()),
                    443,
                    true
                ),
            ]
        );
    }

    #[test]
    fn внутренние_и_кривые_адреса_не_попадают() {
        let list = sightings(&Inputs {
            public_url: Some("https://127.0.0.1:8080"),
            www: Some("localhost"),
            aliases: Some("panel.local intranet.lan"),
            link_domain: Some("ftp://files.example.com"),
            ..Inputs::default()
        });
        assert!(list.is_empty(), "{list:?}");
    }
}
