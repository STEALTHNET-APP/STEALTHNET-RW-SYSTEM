use crate::infra::{HostNodeView, host_nodes};
use sn_remnawave::{
    Host, InternalSquad, Node, NodeDetails, NodeState, RemnaError, RemnaResult, RemnawaveApi,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const TTL: Duration = Duration::from_secs(60);

type NodeMark = (Uuid, bool, String);
type Known = HashMap<Uuid, (Option<Instant>, Vec<String>)>;

#[derive(Default)]
pub struct SquadCountries {
    known: Mutex<Known>,
    loading: tokio::sync::Mutex<()>,
    epoch: AtomicU64,
    nodes_seen: Mutex<Option<Vec<NodeMark>>>,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn country(code: &str) -> Option<String> {
    let code = code.trim().to_uppercase();
    (!code.is_empty() && code != "XX").then_some(code)
}

fn shown_in(host: &Host, squad: &InternalSquad) -> bool {
    host.inbound
        .config_profile_inbound_uuid
        .is_some_and(|inbound| squad.inbounds.iter().any(|i| i.uuid == inbound))
        && host.shown_to(squad.uuid)
}

pub fn working(
    squads: &[InternalSquad],
    hosts: &[Host],
    nodes: &[HostNodeView],
) -> HashMap<Uuid, Vec<String>> {
    squads
        .iter()
        .map(|squad| {
            let carrying: Vec<Uuid> = hosts
                .iter()
                .filter(|host| shown_in(host, squad))
                .flat_map(|host| host_nodes(host, nodes))
                .collect();
            let mut codes: Vec<String> = Vec::new();
            for node in nodes {
                if node.state == NodeState::Disabled || !carrying.contains(&node.uuid) {
                    continue;
                }
                if let Some(code) = country(&node.country_code)
                    && !codes.contains(&code)
                {
                    codes.push(code);
                }
            }
            (squad.uuid, codes)
        })
        .collect()
}

pub fn union(squads: &[Uuid], map: &HashMap<Uuid, Vec<String>>) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for squad in squads {
        for code in map.get(squad).into_iter().flatten() {
            if !codes.contains(code) {
                codes.push(code.clone());
            }
        }
    }
    codes
}

async fn nodes_of(remna: &dyn RemnawaveApi) -> RemnaResult<Vec<NodeDetails>> {
    match remna.nodes_detailed().await {
        Err(err @ (RemnaError::Decode(_) | RemnaError::Unsupported(_))) => {
            tracing::warn!(error = %err, "подробности нод для стран не получены, беру краткий список");
            Ok(remna
                .nodes()
                .await?
                .into_iter()
                .map(NodeDetails::from)
                .collect())
        }
        other => other,
    }
}

async fn load(remna: &dyn RemnawaveApi) -> RemnaResult<HashMap<Uuid, Vec<String>>> {
    let (squads, hosts, mut nodes) =
        tokio::try_join!(remna.internal_squads(), remna.hosts(), nodes_of(remna))?;
    nodes.sort_by_key(|node| node.view_position);
    let nodes: Vec<HostNodeView> = nodes.iter().map(HostNodeView::from).collect();
    Ok(working(&squads.internal_squads, &hosts, &nodes))
}

fn pick(
    squads: &[Uuid],
    codes: impl Fn(&Uuid) -> Option<Vec<String>>,
) -> HashMap<Uuid, Vec<String>> {
    squads
        .iter()
        .map(|squad| (*squad, codes(squad).unwrap_or_default()))
        .collect()
}

impl SquadCountries {
    pub async fn of(
        &self,
        remna: &dyn RemnawaveApi,
        squads: &[Uuid],
        now: Instant,
    ) -> HashMap<Uuid, Vec<String>> {
        if let Some(found) = self.fresh(squads, now) {
            return found;
        }
        let _turn = self.loading.lock().await;
        if let Some(found) = self.fresh(squads, now) {
            return found;
        }
        let epoch = self.epoch();
        match load(remna).await {
            Ok(mut all) => {
                for squad in squads {
                    all.entry(*squad).or_default();
                }
                if self.epoch() == epoch {
                    let mut known = guard(&self.known);
                    let same = known.len() == all.len()
                        && all.iter().all(|(squad, codes)| {
                            known.get(squad).is_some_and(|(_, seen)| seen == codes)
                        });
                    *known = all
                        .iter()
                        .map(|(squad, codes)| (*squad, (Some(now), codes.clone())))
                        .collect();
                    if !same {
                        self.epoch.fetch_add(1, Ordering::SeqCst);
                    }
                }
                pick(squads, |squad| all.get(squad).cloned())
            }
            Err(err) => {
                tracing::warn!(error = %err, "страны сквадов не получены");
                let known = guard(&self.known);
                pick(squads, |squad| {
                    known.get(squad).map(|(_, codes)| codes.clone())
                })
            }
        }
    }

    fn fresh(&self, squads: &[Uuid], now: Instant) -> Option<HashMap<Uuid, Vec<String>>> {
        let known = guard(&self.known);
        squads
            .iter()
            .map(|squad| match known.get(squad) {
                Some((Some(at), codes)) if now.saturating_duration_since(*at) < TTL => {
                    Some((*squad, codes.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn forget(&self) {
        for (at, _) in guard(&self.known).values_mut() {
            *at = None;
        }
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    pub fn watch_nodes(&self, nodes: &[Node]) -> bool {
        let mut marks: Vec<NodeMark> = nodes
            .iter()
            .map(|node| {
                (
                    node.uuid,
                    node.is_disabled,
                    node.country_code.trim().to_uppercase(),
                )
            })
            .collect();
        marks.sort();
        let seen = guard(&self.nodes_seen).replace(marks.clone());
        let changed = seen.as_ref() != Some(&marks);
        if changed {
            self.forget();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_remnawave::fake::{FakeRemnawave, Fault, sample_node};
    use sn_remnawave::{HostInbound, HostSquadFilter, Inbound, NodeConfigProfile, SquadInfo};

    const MAIN: Uuid = Uuid::from_u128(0x5a);
    const TRIAL: Uuid = Uuid::from_u128(0x5b);
    const REALITY: Uuid = Uuid::from_u128(0x1b);
    const XHTTP: Uuid = Uuid::from_u128(0x1c);
    const NL: Uuid = Uuid::from_u128(0x21);
    const FI: Uuid = Uuid::from_u128(0x22);
    const DE: Uuid = Uuid::from_u128(0x23);
    const DE_2: Uuid = Uuid::from_u128(0x24);

    fn inbound(uuid: Uuid) -> Inbound {
        Inbound {
            uuid,
            profile_uuid: None,
            tag: "IN".into(),
            kind: "vless".into(),
            network: Some("tcp".into()),
            security: Some("reality".into()),
            port: Some(443),
        }
    }

    fn squad(uuid: Uuid, inbounds: &[Uuid]) -> InternalSquad {
        InternalSquad {
            uuid,
            name: "Squad".into(),
            view_position: 0,
            info: SquadInfo::default(),
            inbounds: inbounds.iter().copied().map(inbound).collect(),
        }
    }

    fn node(uuid: Uuid, country: &str, address: &str) -> NodeDetails {
        let mut node = sample_node(uuid, country, country);
        node.address = address.into();
        let mut detail = NodeDetails::from(node);
        detail.config_profile = Some(NodeConfigProfile {
            active_config_profile_uuid: None,
            active_inbounds: vec![inbound(REALITY)],
        });
        detail
    }

    fn host(n: u128, inbound: Uuid, address: &str) -> Host {
        Host {
            uuid: Uuid::from_u128(n),
            view_position: n as i64,
            remark: format!("Host {n}"),
            address: address.into(),
            port: 443,
            inbound: HostInbound {
                config_profile_uuid: None,
                config_profile_inbound_uuid: Some(inbound),
            },
            ..Host::default()
        }
    }

    struct World {
        squads: Vec<InternalSquad>,
        hosts: Vec<Host>,
        nodes: Vec<NodeDetails>,
    }

    impl World {
        fn europe() -> Self {
            World {
                squads: vec![squad(MAIN, &[REALITY]), squad(TRIAL, &[REALITY])],
                hosts: vec![
                    host(1, REALITY, "198.51.100.1"),
                    host(2, REALITY, "198.51.100.2"),
                    host(3, REALITY, "198.51.100.3"),
                    host(4, REALITY, "198.51.100.3"),
                    host(5, REALITY, "198.51.100.3"),
                ],
                nodes: vec![
                    node(NL, "NL", "198.51.100.1"),
                    node(FI, "fi", "198.51.100.2"),
                    node(DE, "DE", "198.51.100.3"),
                ],
            }
        }

        fn node_mut(&mut self, uuid: Uuid) -> &mut Node {
            &mut self
                .nodes
                .iter_mut()
                .find(|n| n.node.uuid == uuid)
                .unwrap()
                .node
        }

        fn countries(&self, squad: Uuid) -> Vec<String> {
            let views: Vec<HostNodeView> = self.nodes.iter().map(HostNodeView::from).collect();
            working(&self.squads, &self.hosts, &views)
                .remove(&squad)
                .unwrap_or_default()
        }

        fn fake(&self) -> FakeRemnawave {
            let remna = FakeRemnawave::new();
            remna.set_squads(self.squads.clone());
            remna.set_hosts(self.hosts.clone());
            remna.set_node_details(self.nodes.clone());
            remna
        }
    }

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| (*c).to_string()).collect()
    }

    #[test]
    fn выключенная_нода_убирает_страну() {
        let mut world = World::europe();
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
        world.node_mut(DE).is_disabled = true;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI"]));
        assert_eq!(world.countries(TRIAL), codes(&["NL", "FI"]));
    }

    #[test]
    fn нода_не_на_связи_страну_не_убирает() {
        let mut world = World::europe();
        let germany = world.node_mut(DE);
        germany.is_connected = false;
        germany.is_connecting = false;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
        world.node_mut(DE).is_connecting = true;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
    }

    #[test]
    fn выключенные_и_скрытые_хосты_убирают_страну() {
        let mut world = World::europe();
        for host in world.hosts.iter_mut().skip(2) {
            host.is_disabled = true;
        }
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI"]));
        world.hosts[2].is_disabled = false;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
        world.hosts[2].is_hidden = true;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI"]));
        world.hosts[2].is_hidden = false;
        world.hosts[2].internal_squads = Some(HostSquadFilter::exclude(vec![MAIN]));
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI"]));
        assert_eq!(world.countries(TRIAL), codes(&["NL", "FI", "DE"]));
        world.hosts[2].internal_squads = Some(HostSquadFilter::allow_only(vec![MAIN]));
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
        assert_eq!(world.countries(TRIAL), codes(&["NL", "FI"]));
    }

    #[test]
    fn хост_чужого_входа_страну_не_даёт() {
        let mut world = World::europe();
        for host in world.hosts.iter_mut().skip(2) {
            host.inbound.config_profile_inbound_uuid = Some(XHTTP);
        }
        world.squads.push(squad(Uuid::from_u128(0x5c), &[XHTTP]));
        for node in &mut world.nodes {
            if let Some(profile) = node.config_profile.as_mut() {
                profile.active_inbounds.push(inbound(XHTTP));
            }
        }
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI"]));
        assert_eq!(world.countries(Uuid::from_u128(0x5c)), codes(&["DE"]));
    }

    #[test]
    fn страна_с_одной_рабочей_нодой_из_двух_остаётся() {
        let mut world = World::europe();
        world.nodes.push(node(DE_2, "DE", "198.51.100.4"));
        world.hosts.push(host(6, REALITY, "198.51.100.4"));
        world.node_mut(DE).is_disabled = true;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
        world.hosts[5].is_disabled = true;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI"]));
        world.hosts[5].is_disabled = false;
        world.node_mut(DE).is_disabled = false;
        world.node_mut(DE_2).is_disabled = true;
        assert_eq!(world.countries(MAIN), codes(&["NL", "FI", "DE"]));
    }

    #[test]
    fn всё_выключено_стран_нет() {
        let mut world = World::europe();
        for uuid in [NL, FI, DE] {
            world.node_mut(uuid).is_disabled = true;
        }
        assert!(world.countries(MAIN).is_empty());
        let mut world = World::europe();
        for host in &mut world.hosts {
            host.is_disabled = true;
        }
        assert!(world.countries(MAIN).is_empty());
        assert!(world.countries(TRIAL).is_empty());
        let mut world = World::europe();
        world.hosts.clear();
        assert!(world.countries(MAIN).is_empty());
    }

    #[test]
    fn страна_без_кода_не_показывается() {
        let mut world = World::europe();
        world.node_mut(FI).country_code = "XX".into();
        world.node_mut(NL).country_code = " ".into();
        assert_eq!(world.countries(MAIN), codes(&["DE"]));
    }

    fn asked(remna: &FakeRemnawave) -> usize {
        remna.calls_of("hosts").len()
    }

    #[tokio::test]
    async fn страны_берутся_из_памяти_до_срока_или_сброса() {
        let mut world = World::europe();
        let remna = world.fake();
        let countries = SquadCountries::default();
        let start = Instant::now();
        let first = countries.of(&remna, &[MAIN], start).await;
        assert_eq!(first[&MAIN], codes(&["NL", "FI", "DE"]));
        assert_eq!(asked(&remna), 1);
        assert_eq!(remna.calls_of("internal_squads").len(), 1);
        assert_eq!(remna.calls_of("nodes_detailed").len(), 1);
        let trial = countries
            .of(&remna, &[TRIAL, MAIN], start + Duration::from_secs(1))
            .await;
        assert_eq!(trial[&TRIAL], codes(&["NL", "FI", "DE"]));
        assert_eq!(asked(&remna), 1);
        world.node_mut(DE).is_disabled = true;
        remna.set_node_details(world.nodes.clone());
        let cached = countries
            .of(&remna, &[MAIN], start + Duration::from_secs(30))
            .await;
        assert_eq!(cached[&MAIN], codes(&["NL", "FI", "DE"]));
        assert_eq!(asked(&remna), 1);
        let expired = countries.of(&remna, &[MAIN], start + TTL).await;
        assert_eq!(expired[&MAIN], codes(&["NL", "FI"]));
        assert_eq!(asked(&remna), 2);
        world.hosts[0].is_disabled = true;
        remna.set_hosts(world.hosts.clone());
        let epoch = countries.epoch();
        countries.forget();
        assert_eq!(countries.epoch(), epoch + 1);
        let after_forget = countries.of(&remna, &[MAIN], start + TTL).await;
        assert_eq!(after_forget[&MAIN], codes(&["FI"]));
        assert_eq!(asked(&remna), 3);
    }

    #[tokio::test]
    async fn неизвестный_сквад_тоже_запоминается() {
        let remna = World::europe().fake();
        let countries = SquadCountries::default();
        let now = Instant::now();
        let gone = Uuid::from_u128(0x404);
        assert!(countries.of(&remna, &[gone], now).await[&gone].is_empty());
        assert!(countries.of(&remna, &[gone], now).await[&gone].is_empty());
        assert_eq!(asked(&remna), 1);
        assert!(countries.of(&remna, &[], now + TTL).await.is_empty());
        assert_eq!(asked(&remna), 1);
    }

    #[tokio::test]
    async fn новый_список_меняет_эпоху_а_прежний_нет() {
        let mut world = World::europe();
        let remna = world.fake();
        let countries = SquadCountries::default();
        let start = Instant::now();
        countries.of(&remna, &[MAIN], start).await;
        let first = countries.epoch();
        countries.of(&remna, &[MAIN], start + TTL).await;
        assert_eq!(asked(&remna), 2);
        assert_eq!(countries.epoch(), first);
        world.hosts[0].is_disabled = true;
        remna.set_hosts(world.hosts.clone());
        let found = countries.of(&remna, &[MAIN], start + TTL * 2).await;
        assert_eq!(found[&MAIN], codes(&["FI", "DE"]));
        assert_eq!(countries.epoch(), first + 1);
        countries.forget();
        assert_eq!(countries.epoch(), first + 2);
        let again = countries.of(&remna, &[MAIN], start + TTL * 2).await;
        assert_eq!(again[&MAIN], codes(&["FI", "DE"]));
        assert_eq!(asked(&remna), 4);
        assert_eq!(countries.epoch(), first + 2);
    }

    #[tokio::test]
    async fn при_сбое_remnawave_остаётся_прежний_список() {
        let mut world = World::europe();
        let remna = world.fake();
        let countries = SquadCountries::default();
        let now = Instant::now();
        remna.fail_next(Fault::Unavailable);
        let failed = countries.of(&remna, &[MAIN], now).await;
        assert!(failed[&MAIN].is_empty());
        let retried = countries.of(&remna, &[MAIN], now).await;
        assert_eq!(retried[&MAIN], codes(&["NL", "FI", "DE"]));
        world.node_mut(DE).is_disabled = true;
        remna.set_node_details(world.nodes.clone());
        remna.fail_on("hosts", Fault::Unavailable);
        let stale = countries.of(&remna, &[MAIN], now + TTL).await;
        assert_eq!(stale[&MAIN], codes(&["NL", "FI", "DE"]));
        let fresh = countries.of(&remna, &[MAIN], now + TTL).await;
        assert_eq!(fresh[&MAIN], codes(&["NL", "FI"]));
        assert_eq!(union(&[MAIN, MAIN], &fresh), codes(&["NL", "FI"]));
        countries.forget();
        remna.fail_next(Fault::Unavailable);
        let forgotten = countries.of(&remna, &[MAIN], now + TTL).await;
        assert_eq!(forgotten[&MAIN], codes(&["NL", "FI"]));
    }

    #[tokio::test]
    async fn без_подробностей_нод_страны_по_адресам() {
        let remna = World::europe().fake();
        remna.fail_on("nodes_detailed", Fault::Decode);
        let countries = SquadCountries::default();
        let found = countries.of(&remna, &[MAIN], Instant::now()).await;
        assert_eq!(found[&MAIN], codes(&["NL", "FI", "DE"]));
        assert_eq!(remna.calls_of("nodes").len(), 1);
    }

    #[tokio::test]
    async fn смена_нод_в_опросе_сбрасывает_память() {
        let mut world = World::europe();
        let remna = world.fake();
        let countries = SquadCountries::default();
        let now = Instant::now();
        let brief =
            |world: &World| -> Vec<Node> { world.nodes.iter().map(|n| n.node.clone()).collect() };
        assert!(countries.watch_nodes(&brief(&world)));
        countries.of(&remna, &[MAIN], now).await;
        let mut offline = world.nodes.clone();
        offline[2].node.is_connected = false;
        let offline: Vec<Node> = offline.into_iter().map(|n| n.node).collect();
        assert!(!countries.watch_nodes(&offline));
        assert!(!countries.watch_nodes(&brief(&world)));
        countries.of(&remna, &[MAIN], now).await;
        assert_eq!(asked(&remna), 1);
        world.node_mut(DE).is_disabled = true;
        remna.set_node_details(world.nodes.clone());
        let epoch = countries.epoch();
        assert!(countries.watch_nodes(&brief(&world)));
        assert_eq!(countries.epoch(), epoch + 1);
        let found = countries.of(&remna, &[MAIN], now).await;
        assert_eq!(found[&MAIN], codes(&["NL", "FI"]));
        assert_eq!(asked(&remna), 2);
        world.node_mut(FI).country_code = "SE".into();
        assert!(countries.watch_nodes(&brief(&world)));
        world.nodes.pop();
        assert!(countries.watch_nodes(&brief(&world)));
        assert!(!countries.watch_nodes(&brief(&world)));
    }
}
