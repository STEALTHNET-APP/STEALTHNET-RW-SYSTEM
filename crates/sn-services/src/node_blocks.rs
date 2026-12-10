use crate::Actor;
use crate::domain_sources::{ALIASES_ENV, SITE_ENV, WWW_ENV, env_text};
use crate::error::{ServiceError, ServiceResult};
use crate::node_plugins::{KERNEL_MIN, NODE_MIN, execute, older, unsupported, working};
use crate::services::Services;
use crate::subscriptions::device_title;
use chrono::{DateTime, Duration, Utc};
use futures_util::future::join_all;
use sn_domain::ids::{ClientId, RemnaUserId, SubscriptionId};
use sn_domain::settings::keys;
use sn_modules::ip_networks::plain;
use sn_modules::{
    AddressOrder, BlockNode, ClientDevice, DeviceHolder, NodesReply, OwnAddress, OwnPlace,
    PluginTrouble,
};
use sn_remnawave::Host;
use sn_remnawave::models::{HwidDevice, IpToBlock, PluginExecutorRequest, PluginNode};
use sn_store::Db;
use std::collections::HashSet;
use std::net::IpAddr;
use uuid::Uuid;

const LOOKUP: std::time::Duration = std::time::Duration::from_secs(3);
const SUBSCRIPTIONS_MAX: i64 = 10;
const RESERVED: [&str; 7] = [
    "test",
    "example",
    "invalid",
    "localhost",
    "local",
    "example.com",
    "example.org",
];

pub async fn supported(services: &Services) -> ServiceResult<bool> {
    match services.remna()?.node_plugins().await {
        Ok(_) => Ok(true),
        Err(err) if unsupported(&err) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn trouble(node: &PluginNode) -> Option<(PluginTrouble, String)> {
    let version = node.versions.as_ref().and_then(|v| v.node.as_deref());
    if let Some(version) = version.filter(|v| older(v, NODE_MIN)) {
        return Some((PluginTrouble::OldNode, version.to_string()));
    }
    let release = node.system.as_ref().map(|system| &system.info.release);
    release
        .filter(|release| older(release, KERNEL_MIN))
        .map(|release| (PluginTrouble::OldKernel, release.clone()))
}

pub fn block_node(node: PluginNode, now: DateTime<Utc>) -> BlockNode {
    let (trouble, version) = match trouble(&node) {
        Some((trouble, version)) => (Some(trouble), Some(version)),
        None => (None, None),
    };
    let changed = node.last_status_change.map(|at| at.timestamp_millis());
    let epoch = format!(
        "{}|{}",
        changed.map(|at| at.to_string()).unwrap_or_default(),
        node.active_plugin_uuid
            .map(|plugin| plugin.to_string())
            .unwrap_or_default()
    );
    let uptime = node.xray_uptime;
    let started_at = (uptime.is_finite() && uptime >= 1.0)
        .then(|| now.checked_sub_signed(Duration::try_seconds(uptime as i64)?))
        .flatten();
    BlockNode {
        uuid: node.uuid,
        name: node.name,
        connected: node.is_connected,
        trouble,
        version,
        epoch,
        started_at,
    }
}

pub async fn block_nodes(services: &Services) -> ServiceResult<Vec<BlockNode>> {
    let now = services.now();
    let nodes = services.remna()?.plugin_nodes().await?;
    Ok(working(nodes)
        .into_iter()
        .map(|node| block_node(node, now))
        .collect())
}

pub async fn block_addresses(
    services: &Services,
    nodes: Vec<Uuid>,
    orders: Vec<AddressOrder>,
) -> ServiceResult<NodesReply> {
    if nodes.is_empty() || orders.is_empty() {
        return Ok(NodesReply::Sent);
    }
    let ips = orders
        .into_iter()
        .map(|order| IpToBlock {
            ip: order.address,
            timeout: order.seconds,
        })
        .collect();
    execute(services, &PluginExecutorRequest::block(ips, nodes)).await
}

pub async fn unblock_addresses_on(
    services: &Services,
    nodes: Vec<Uuid>,
    addresses: Vec<String>,
) -> ServiceResult<NodesReply> {
    if nodes.is_empty() || addresses.is_empty() {
        return Ok(NodesReply::Sent);
    }
    execute(services, &PluginExecutorRequest::unblock(addresses, nodes)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Spot {
    host: String,
    place: OwnPlace,
    name: String,
}

fn host_of(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next()?.trim();
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    if rest.parse::<IpAddr>().is_ok() {
        return Some(rest.to_ascii_lowercase());
    }
    let bare = match rest.strip_prefix('[') {
        Some(inner) => inner.split(']').next()?,
        None => rest.split(':').next()?,
    };
    let host = bare.trim().trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn spots(raw: &str, place: OwnPlace, name: &str) -> Vec<Spot> {
    raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter_map(host_of)
        .map(|host| Spot {
            host,
            place,
            name: name.trim().to_string(),
        })
        .collect()
}

fn remna_spots(nodes: &[PluginNode], hosts: &[Host]) -> Vec<Spot> {
    let mut out = Vec::new();
    for node in nodes {
        out.extend(spots(&node.address, OwnPlace::Node, &node.name));
        for ip in &node.ips {
            out.extend(spots(ip, OwnPlace::Node, &node.name));
        }
    }
    for host in hosts {
        out.extend(spots(&host.address, OwnPlace::Host, &host.remark));
    }
    out
}

fn resolvable(host: &str) -> bool {
    let reserved = RESERVED.iter().any(|name| {
        host == *name
            || host
                .strip_suffix(name)
                .is_some_and(|head| head.ends_with('.'))
    });
    host.contains('.') && !host.contains('*') && !reserved
}

async fn lookup(host: &str) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![plain(ip)];
    }
    if !resolvable(host) {
        return Vec::new();
    }
    match tokio::time::timeout(LOOKUP, tokio::net::lookup_host((host, 443))).await {
        Ok(Ok(found)) => found.map(|addr| plain(addr.ip())).collect(),
        _ => Vec::new(),
    }
}

async fn remna_url(services: &Services) -> ServiceResult<Option<String>> {
    let saved = {
        let mut conn = services.store().conn().await?;
        conn.settings().get_as::<String>(keys::REMNA_URL).await?
    };
    Ok(saved
        .filter(|url| !url.trim().is_empty())
        .or_else(|| services.env().remna.as_ref().map(|remna| remna.url.clone())))
}

pub async fn own_places(services: &Services) -> ServiceResult<Vec<OwnAddress>> {
    let remna = services.remna()?;
    let (nodes, hosts, config) =
        tokio::join!(remna.plugin_nodes(), remna.hosts(), remna.configuration());
    let mut all = remna_spots(&nodes?, &hosts?);
    let settings = services.settings();
    let panel = [
        settings.public_url.clone(),
        env_text(SITE_ENV),
        env_text(WWW_ENV),
        env_text(ALIASES_ENV),
    ];
    for raw in panel.into_iter().flatten() {
        all.extend(spots(&raw, OwnPlace::Panel, ""));
    }
    let subscription = match config {
        Ok(config) => Some(config.misc.sub_public_domain),
        Err(err) => {
            tracing::warn!(error = %err, "блокировки: Remnawave не назвала адрес подписки");
            None
        }
    };
    let links = [settings.shared_remna.link_domain.clone(), subscription];
    for raw in links.into_iter().flatten() {
        all.extend(spots(&raw, OwnPlace::Subscription, ""));
    }
    if let Some(url) = remna_url(services).await? {
        all.extend(spots(&url, OwnPlace::Remnawave, ""));
    }
    let mut seen = HashSet::new();
    all.retain(|spot| seen.insert(spot.host.clone()));
    let found = join_all(all.iter().map(|spot| lookup(&spot.host))).await;
    Ok(all
        .into_iter()
        .zip(found)
        .flat_map(|(spot, ips)| {
            ips.into_iter().map(move |ip| OwnAddress {
                ip,
                place: spot.place,
                name: spot.name.clone(),
            })
        })
        .collect())
}

fn system_title(device: &HwidDevice) -> Option<String> {
    let name = device
        .platform
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())?;
    let version = device
        .os_version
        .as_deref()
        .map(|version| version.trim().trim_end_matches(".0"))
        .filter(|version| !version.is_empty());
    Some(match version {
        Some(version) => format!("{name} {version}"),
        None => name.to_string(),
    })
}

pub fn full_title(device: &HwidDevice) -> String {
    let title = device_title(device);
    match system_title(device) {
        Some(system) if system.to_lowercase().starts_with(&title.to_lowercase()) => system,
        Some(system) => format!("{title} · {system}"),
        None => title,
    }
}

pub async fn device_holders(services: &Services, hwid: &str) -> ServiceResult<Vec<DeviceHolder>> {
    let found = services.remna()?.devices_by_hwid(hwid).await?;
    Ok(found
        .iter()
        .map(|device| DeviceHolder {
            remna_user: device.user_id,
            title: full_title(device),
            at: device.created_at,
        })
        .collect())
}

pub async fn device_list(
    services: &Services,
    client: ClientId,
) -> ServiceResult<Vec<ClientDevice>> {
    let links: Vec<(i64, i64)> = {
        let mut conn = services.store().conn().await?;
        sqlx::query_as(
            "SELECT id, remna_user_id FROM subscriptions WHERE client_id = $1 \
               AND remna_user_id IS NOT NULL AND ended_at IS NULL ORDER BY id DESC LIMIT $2",
        )
        .bind(client.0)
        .bind(SUBSCRIPTIONS_MAX)
        .fetch_all(conn.conn())
        .await?
    };
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let remna = services.remna()?;
    let mut out = Vec::new();
    for (subscription, user) in links {
        let devices = match remna.user_devices(RemnaUserId(user)).await {
            Ok(found) => found.devices,
            Err(err) if err.is_not_found() => continue,
            Err(err) => return Err(err.into()),
        };
        out.extend(devices.iter().map(|device| ClientDevice {
            subscription_id: SubscriptionId(subscription),
            hwid: device.hwid.clone(),
            title: full_title(device),
            added_at: device.created_at,
        }));
    }
    Ok(out)
}

pub async fn unlink_device(
    services: &Services,
    subscription: SubscriptionId,
    hwid: &str,
) -> ServiceResult<bool> {
    let done = services
        .subscriptions()
        .disconnect_device(subscription, hwid, Actor::System)
        .await;
    match done {
        Ok(()) => Ok(true),
        Err(
            ServiceError::NotFound(_)
            | ServiceError::Rejected {
                code: "subscription.ended",
                ..
            },
        ) => Ok(false),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use sn_remnawave::models::NodeVersions;

    fn at(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, hour, 0, 0).unwrap()
    }

    fn node() -> PluginNode {
        PluginNode {
            uuid: Uuid::from_u128(1),
            name: "NL-1".into(),
            address: "nl.example.com".into(),
            ips: vec!["192.0.2.7".into()],
            is_connected: true,
            is_disabled: false,
            last_status_change: Some(at(8)),
            xray_uptime: 3_600.0,
            view_position: 1,
            active_plugin_uuid: None,
            versions: None,
            system: None,
            config_profile: None,
        }
    }

    #[test]
    fn адрес_достаётся_из_ссылки_и_имени() {
        for (raw, host) in [
            ("https://panel.example.com/admin?x=1", "panel.example.com"),
            ("https://user@Panel.Example.com:8443", "panel.example.com"),
            ("panel.example.com.", "panel.example.com"),
            ("sub.example.com/api/sub", "sub.example.com"),
            ("192.0.2.7:443", "192.0.2.7"),
            ("192.0.2.7", "192.0.2.7"),
            ("[2001:db8::7]:443", "2001:db8::7"),
            ("2001:db8::7", "2001:db8::7"),
            ("http://[2001:db8::7]/", "2001:db8::7"),
        ] {
            assert_eq!(host_of(raw).as_deref(), Some(host), "{raw}");
        }
        for empty in ["", "   ", "https://", ":443"] {
            assert_eq!(host_of(empty), None, "{empty}");
        }
        let many = spots(
            "a.example.com, 192.0.2.7;b.example.com",
            OwnPlace::Panel,
            " ",
        );
        let hosts: Vec<&str> = many.iter().map(|spot| spot.host.as_str()).collect();
        assert_eq!(hosts, ["a.example.com", "192.0.2.7", "b.example.com"]);
        assert_eq!(many[0].name, "");
    }

    #[test]
    fn имена_для_примеров_в_сеть_не_ходят() {
        for skipped in [
            "panel.example.com",
            "example.org",
            "server.test",
            "localhost",
            "nas.local",
            "*.site.ru",
            "app",
        ] {
            assert!(!resolvable(skipped), "{skipped}");
        }
        for asked in ["site.ru", "nl.myexample.com", "a.b.net"] {
            assert!(resolvable(asked), "{asked}");
        }
    }

    #[test]
    fn перемены_на_ноде_заметны() {
        let first = block_node(node(), at(12));
        assert_eq!(first.started_at, Some(at(11)));
        assert!(first.ready());
        let mut moved = node();
        moved.last_status_change = Some(at(9));
        assert_ne!(block_node(moved, at(12)).epoch, first.epoch);
        let mut plugged = node();
        plugged.active_plugin_uuid = Some(Uuid::from_u128(7));
        assert_ne!(block_node(plugged, at(12)).epoch, first.epoch);
        for odd in [0.0, -5.0, f64::NAN, f64::INFINITY, 1e300] {
            let mut strange = node();
            strange.xray_uptime = odd;
            assert_eq!(block_node(strange, at(12)).started_at, None, "{odd}");
        }
        let mut old = node();
        old.versions = Some(NodeVersions {
            xray: None,
            node: Some("2.6.9".into()),
        });
        let old = block_node(old, at(12));
        assert_eq!(old.trouble, Some(PluginTrouble::OldNode));
        assert_eq!(old.version.as_deref(), Some("2.6.9"));
        assert!(!old.ready());
        let mut off = node();
        off.is_connected = false;
        assert!(!block_node(off, at(12)).ready());
    }

    #[test]
    fn устройство_называется_по_модели_и_системе() {
        let device = |model: Option<&str>, platform: Option<&str>, version: Option<&str>| {
            let mut device = sn_remnawave::fake::sample_device(RemnaUserId(1), "hw", at(9));
            device.device_model = model.map(str::to_string);
            device.platform = platform.map(str::to_string);
            device.os_version = version.map(str::to_string);
            full_title(&device)
        };
        assert_eq!(
            device(Some("iPhone 15 Pro"), Some("iOS"), Some("27.0")),
            "iPhone 15 Pro · iOS 27"
        );
        assert_eq!(device(Some("Pixel 9"), None, None), "Pixel 9");
        assert_eq!(device(None, Some("iOS"), Some("27.1")), "iPhone · iOS 27.1");
        assert_eq!(
            device(Some("Windows"), Some("Windows"), Some("11")),
            "Windows 11"
        );
        assert!(!device(None, None, None).is_empty());
    }
}
