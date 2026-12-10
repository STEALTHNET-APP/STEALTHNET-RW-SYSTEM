use crate::error::ServiceResult;
use crate::services::Services;
use sn_modules::{NodesReply, PluginNodeState, PluginTrouble, TorrentSighting};
use sn_remnawave::models::{
    NodePlugin, PluginExecutorRequest, PluginNode, TorrentReport, TorrentReportsQuery,
};
use sn_remnawave::webhook::{ParsedWebhook, RemnaEvent};
use sn_remnawave::{RemnaError, RemnawaveApi};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const NODE_MIN: &str = "2.7.0";
pub const XRAY_MIN: &str = "26.3.27";
pub const KERNEL_MIN: &str = "5.7";

pub fn unsupported(err: &RemnaError) -> bool {
    err.is_not_found() || matches!(err, RemnaError::Unsupported(_))
}

fn numbers(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map_while(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .take(3)
        .collect()
}

pub fn older(version: &str, minimum: &str) -> bool {
    let have = numbers(version);
    if have.is_empty() {
        return false;
    }
    let mut have = have.into_iter().chain(std::iter::repeat(0));
    for want in numbers(minimum) {
        let got = have.next().unwrap_or(0);
        if got != want {
            return got < want;
        }
    }
    false
}

fn trouble(
    node: &PluginNode,
    plugin: Option<&NodePlugin>,
) -> Option<(PluginTrouble, Option<String>)> {
    let Some(plugin) = plugin else {
        return Some((PluginTrouble::NoPlugin, None));
    };
    let Some(config) = plugin.plugin_config.as_ref() else {
        return Some((PluginTrouble::Unknown, None));
    };
    if !config.torrent_blocker.enabled {
        return Some((PluginTrouble::BlockerOff, None));
    }
    if !node.is_connected {
        return Some((PluginTrouble::Offline, None));
    }
    if let Some(versions) = node.versions.as_ref() {
        let checks = [
            (&versions.node, NODE_MIN, PluginTrouble::OldNode),
            (&versions.xray, XRAY_MIN, PluginTrouble::OldXray),
        ];
        for (version, minimum, trouble) in checks {
            if let Some(version) = version.as_deref().filter(|v| older(v, minimum)) {
                return Some((trouble, Some(version.to_string())));
            }
        }
    }
    if let Some(system) = node.system.as_ref()
        && older(&system.info.release, KERNEL_MIN)
    {
        return Some((PluginTrouble::OldKernel, Some(system.info.release.clone())));
    }
    let known: Vec<bool> = node
        .config_profile
        .as_ref()
        .map(|profile| {
            profile
                .active_inbounds
                .iter()
                .filter_map(|inbound| inbound.sniffing)
                .collect()
        })
        .unwrap_or_default();
    if !known.is_empty() && !known.contains(&true) {
        return Some((PluginTrouble::NoSniffing, None));
    }
    None
}

pub fn working(mut nodes: Vec<PluginNode>) -> Vec<PluginNode> {
    nodes.retain(|node| !node.is_disabled);
    nodes.sort_by(|a, b| {
        a.view_position
            .cmp(&b.view_position)
            .then_with(|| a.name.cmp(&b.name))
    });
    nodes
}

pub fn states(nodes: Vec<PluginNode>, plugins: &[NodePlugin]) -> Vec<PluginNodeState> {
    working(nodes)
        .into_iter()
        .map(|node| {
            let plugin = node
                .active_plugin_uuid
                .and_then(|uuid| plugins.iter().find(|p| p.uuid == uuid));
            let (trouble, version) = match trouble(&node, plugin) {
                Some((trouble, version)) => (Some(trouble), version),
                None => (None, None),
            };
            PluginNodeState {
                uuid: node.uuid,
                name: node.name,
                plugin: plugin.map(|p| p.name.clone()),
                trouble,
                version,
            }
        })
        .collect()
}

fn sighting(report: TorrentReport) -> TorrentSighting {
    let action = report.report.action_report;
    TorrentSighting {
        id: report.id,
        remna_user: report.user_id,
        node: report.node.uuid,
        node_name: report.node.name,
        address: action.ip,
        blocked: action.blocked,
        until: action.will_unblock_at.filter(|_| action.block_duration > 0),
        at: action.processed_at.unwrap_or(report.created_at),
    }
}

pub fn webhook_sighting(parsed: &ParsedWebhook) -> Option<TorrentSighting> {
    let RemnaEvent::TorrentBlocker(data) = &parsed.payload else {
        return None;
    };
    let action = &data.report.action_report;
    Some(TorrentSighting {
        id: 0,
        remna_user: data.user.id,
        node: data.node.uuid,
        node_name: data.node.name.clone(),
        address: action.ip.clone(),
        blocked: action.blocked,
        until: action.will_unblock_at.filter(|_| action.block_duration > 0),
        at: action.processed_at?,
    })
}

pub async fn torrent_sightings(
    services: &Services,
    start: u32,
    size: u32,
) -> ServiceResult<Option<Vec<TorrentSighting>>> {
    let remna = services.remna()?;
    let found = remna
        .torrent_blocker_reports(&TorrentReportsQuery {
            start: Some(start),
            size: Some(size),
        })
        .await;
    match found {
        Ok(reports) => Ok(Some(reports.records.into_iter().map(sighting).collect())),
        Err(err) if unsupported(&err) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn only_this_plugin(err: &RemnaError) -> bool {
    matches!(
        err,
        RemnaError::NotFound { .. } | RemnaError::BadRequest { .. } | RemnaError::Decode(_)
    )
}

async fn read_configs(remna: &dyn RemnawaveApi, plugins: &mut [NodePlugin], nodes: &[PluginNode]) {
    let assigned: BTreeSet<Uuid> = nodes
        .iter()
        .filter(|node| !node.is_disabled)
        .filter_map(|node| node.active_plugin_uuid)
        .collect();
    for plugin in plugins {
        if plugin.plugin_config.is_some() || !assigned.contains(&plugin.uuid) {
            continue;
        }
        match remna.node_plugin(plugin.uuid).await {
            Ok(found) => plugin.plugin_config = found.plugin_config,
            Err(err) => {
                tracing::warn!(plugin = %plugin.uuid, error = %err, "настройки плагина нод не прочитаны");
                if !only_this_plugin(&err) {
                    break;
                }
            }
        }
    }
}

pub async fn plugin_nodes(services: &Services) -> ServiceResult<Option<Vec<PluginNodeState>>> {
    let remna = services.remna()?;
    let mut plugins = match remna.node_plugins().await {
        Ok(plugins) => plugins.node_plugins,
        Err(err) if unsupported(&err) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let nodes = remna.plugin_nodes().await?;
    read_configs(remna.as_ref(), &mut plugins, &nodes).await;
    Ok(Some(states(nodes, &plugins)))
}

pub async fn unblock_addresses(
    services: &Services,
    addresses: Vec<String>,
) -> ServiceResult<NodesReply> {
    if addresses.is_empty() {
        return Ok(NodesReply::Sent);
    }
    execute(
        services,
        &PluginExecutorRequest::unblock_everywhere(addresses),
    )
    .await
}

pub async fn execute(
    services: &Services,
    request: &PluginExecutorRequest,
) -> ServiceResult<NodesReply> {
    let remna = services.remna()?;
    match remna.execute_node_plugin(request).await {
        Ok(()) => Ok(NodesReply::Sent),
        Err(err) if err.is_not_found() => match remna.node_plugins().await {
            Err(err) if unsupported(&err) => Ok(NodesReply::Unsupported),
            _ => Ok(NodesReply::NoNodes),
        },
        Err(RemnaError::Unsupported(_)) => Ok(NodesReply::Unsupported),
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_remnawave::fake::{FakeRemnawave, Fault};
    use sn_remnawave::models::{
        NodePluginConfig, NodeVersions, PluginInbound, PluginNodeOs, PluginNodeProfile,
        PluginNodeSystem, TorrentBlockerPlugin,
    };
    use sn_remnawave::{BreakerState, GuardedRemnawave};

    fn plugin(n: u128, on: Option<bool>) -> NodePlugin {
        NodePlugin {
            uuid: Uuid::from_u128(n),
            name: format!("Плагин {n}"),
            plugin_config: on.map(|enabled| NodePluginConfig {
                torrent_blocker: TorrentBlockerPlugin { enabled },
            }),
        }
    }

    fn unread(count: u128) -> Vec<NodePlugin> {
        (1..=count).map(|n| plugin(n, None)).collect()
    }

    fn one_node_each(count: u128) -> Vec<PluginNode> {
        (1..=count)
            .map(|n| node(&format!("Нода {n}"), n as i64, Some(n)))
            .collect()
    }

    fn troubles(nodes: Vec<PluginNode>, plugins: &[NodePlugin]) -> Vec<Option<PluginTrouble>> {
        states(nodes, plugins).iter().map(|s| s.trouble).collect()
    }

    fn versions(xray: &str, node: &str) -> Option<NodeVersions> {
        Some(NodeVersions {
            xray: Some(xray.into()),
            node: Some(node.into()),
        })
    }

    fn kernel(release: &str) -> Option<PluginNodeSystem> {
        Some(PluginNodeSystem {
            info: PluginNodeOs {
                release: release.into(),
            },
        })
    }

    fn node(name: &str, position: i64, plugin: Option<u128>) -> PluginNode {
        PluginNode {
            uuid: Uuid::from_u128(1_000 + position.unsigned_abs() as u128),
            name: name.into(),
            address: String::new(),
            ips: Vec::new(),
            is_connected: true,
            is_disabled: false,
            last_status_change: None,
            xray_uptime: 0.0,
            view_position: position,
            active_plugin_uuid: plugin.map(Uuid::from_u128),
            versions: versions("26.3.27", "3.4.1"),
            system: kernel("6.8.0-45-generic"),
            config_profile: Some(PluginNodeProfile {
                active_inbounds: vec![PluginInbound {
                    tag: "VLESS".into(),
                    kind: "vless".into(),
                    sniffing: Some(true),
                }],
            }),
        }
    }

    #[test]
    fn версии_сравниваются_по_числам() {
        assert!(older("2.6.9", NODE_MIN));
        assert!(!older("2.7.0", NODE_MIN));
        assert!(!older("v3.4.1", NODE_MIN));
        assert!(!older("26.10.1", XRAY_MIN));
        assert!(older("26.3.9", XRAY_MIN));
        assert!(older("5.4.0-200-generic", KERNEL_MIN));
        assert!(!older("5.10.0-28-amd64", KERNEL_MIN));
        assert!(!older("5.7", KERNEL_MIN));
        assert!(!older("", NODE_MIN));
        assert!(!older("dev", NODE_MIN));
    }

    #[test]
    fn у_каждой_ноды_видно_чего_не_хватает() {
        let plugins = [
            plugin(1, Some(true)),
            plugin(2, Some(false)),
            plugin(3, None),
        ];
        let off = PluginNode {
            is_disabled: true,
            ..node("Выключена", 9, None)
        };
        let offline = PluginNode {
            is_connected: false,
            versions: None,
            system: None,
            ..node("Не в сети", 4, Some(1))
        };
        let mut old_node = node("Старая нода", 5, Some(1));
        old_node.versions = versions("26.3.27", "2.6.1");
        let mut old_xray = node("Старый Xray", 6, Some(1));
        old_xray.versions = versions("25.12.8", "3.4.1");
        let mut old_kernel = node("Старое ядро", 7, Some(1));
        old_kernel.system = kernel("5.4.0-200-generic");
        let mut blind = node("Без sniffing", 8, Some(1));
        if let Some(profile) = blind.config_profile.as_mut() {
            profile.active_inbounds[0].sniffing = Some(false);
        }
        let found = states(
            vec![
                blind,
                off,
                node("Работает", 1, Some(1)),
                node("Без плагина", 2, None),
                node("Плагин удалён", 3, Some(77)),
                node("Блокировка выключена", 3, Some(2)),
                offline,
                old_node,
                old_xray,
                old_kernel,
                node("Не прочитался", 10, Some(3)),
            ],
            &plugins,
        );
        let short: Vec<(&str, Option<PluginTrouble>, Option<&str>)> = found
            .iter()
            .map(|s| (s.name.as_str(), s.trouble, s.version.as_deref()))
            .collect();
        assert_eq!(
            short,
            [
                ("Работает", None, None),
                ("Без плагина", Some(PluginTrouble::NoPlugin), None),
                (
                    "Блокировка выключена",
                    Some(PluginTrouble::BlockerOff),
                    None
                ),
                ("Плагин удалён", Some(PluginTrouble::NoPlugin), None),
                ("Не в сети", Some(PluginTrouble::Offline), None),
                ("Старая нода", Some(PluginTrouble::OldNode), Some("2.6.1")),
                ("Старый Xray", Some(PluginTrouble::OldXray), Some("25.12.8")),
                (
                    "Старое ядро",
                    Some(PluginTrouble::OldKernel),
                    Some("5.4.0-200-generic")
                ),
                ("Без sniffing", Some(PluginTrouble::NoSniffing), None),
                ("Не прочитался", Some(PluginTrouble::Unknown), None),
            ]
        );
        assert_eq!(found[0].plugin.as_deref(), Some("Плагин 1"));
        assert_eq!(found[2].plugin.as_deref(), Some("Плагин 2"));
        assert_eq!(found[3].plugin, None);
    }

    #[tokio::test]
    async fn настройки_читаются_один_раз_и_только_у_плагинов_включённых_нод() {
        let fake = FakeRemnawave::new();
        let nodes = vec![
            node("NL-1", 1, Some(1)),
            node("NL-2", 2, Some(1)),
            node("NL-3", 3, None),
            PluginNode {
                is_disabled: true,
                ..node("NL-4", 4, Some(2))
            },
        ];
        let on = (1..=3).map(|n| plugin(n, Some(true))).collect();
        fake.set_node_plugins(on, nodes.clone());
        let mut plugins = fake.node_plugins().await.unwrap().node_plugins;
        assert!(plugins.iter().all(|p| p.plugin_config.is_none()));
        read_configs(&fake, &mut plugins, &nodes).await;
        assert_eq!(
            fake.calls_of("node_plugin"),
            [serde_json::json!({ "uuid": Uuid::from_u128(1) })]
        );
        assert_eq!(
            troubles(nodes, &plugins),
            [None, None, Some(PluginTrouble::NoPlugin)]
        );
    }

    #[tokio::test]
    async fn если_настройки_есть_в_списке_второй_раз_их_не_спрашивают() {
        let fake = FakeRemnawave::new();
        let nodes = one_node_each(2);
        fake.set_node_plugins(
            vec![plugin(1, Some(true)), plugin(2, Some(false))],
            nodes.clone(),
        );
        fake.list_plugins_with_configs();
        let mut plugins = fake.node_plugins().await.unwrap().node_plugins;
        read_configs(&fake, &mut plugins, &nodes).await;
        assert!(fake.calls_of("node_plugin").is_empty());
        assert_eq!(
            troubles(nodes, &plugins),
            [None, Some(PluginTrouble::BlockerOff)]
        );
    }

    #[tokio::test]
    async fn непрочитанный_плагин_не_мешает_остальным() {
        let fake = FakeRemnawave::new();
        let nodes = one_node_each(5);
        fake.set_node_plugins(
            vec![
                plugin(1, Some(true)),
                plugin(2, None),
                plugin(4, Some(true)),
                plugin(5, Some(false)),
            ],
            nodes.clone(),
        );
        fake.fail_on("node_plugin", Fault::Decode);
        let mut plugins = unread(5);
        read_configs(&fake, &mut plugins, &nodes).await;
        assert_eq!(fake.calls_of("node_plugin").len(), 5);
        assert_eq!(
            troubles(nodes, &plugins),
            [
                Some(PluginTrouble::Unknown),
                Some(PluginTrouble::Unknown),
                Some(PluginTrouble::Unknown),
                None,
                Some(PluginTrouble::BlockerOff),
            ]
        );
    }

    #[tokio::test]
    async fn сбой_remnawave_останавливает_чтение_и_не_отключает_её_целиком() {
        for fault in [
            Fault::Timeout,
            Fault::Unavailable,
            Fault::ServerError,
            Fault::RateLimited,
            Fault::Unauthorized,
        ] {
            let guard = GuardedRemnawave::new(FakeRemnawave::new());
            for _ in 0..20 {
                guard.inner().fail_on("node_plugin", fault);
            }
            let nodes = one_node_each(6);
            let mut plugins = unread(6);
            read_configs(&guard, &mut plugins, &nodes).await;
            assert_eq!(guard.state(), BreakerState::Closed, "{fault:?}");
            let asked = guard.inner().calls_of("node_plugin");
            assert!(
                asked.iter().all(|call| call == &asked[0]),
                "{fault:?}: {asked:?}"
            );
            assert_eq!(
                troubles(nodes, &plugins),
                [Some(PluginTrouble::Unknown); 6],
                "{fault:?}"
            );
        }
    }
}
