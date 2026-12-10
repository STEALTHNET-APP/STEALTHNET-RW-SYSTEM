use super::Settings;
use super::judge::{self, Details, Found, Kind};
use super::round::{self, Memory};
use super::store::{self, SharedDevice, Subscriber};
use crate::context::{ModuleContext, RemnaDevice};
use crate::error::ModuleError;
use crate::ip_networks::{self, NetworkKind};
use chrono::{DateTime, Duration, Utc};
use sha2::{Digest, Sha256};
use sn_domain::ids::SubscriptionId;
use sn_domain::module::ModuleId;
use sn_store::{ClientIp, Db};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::{IpAddr, Ipv6Addr};

const USERS_BATCH: usize = 10_000;
const GROUPS_BATCH: usize = 100;
const OWNERS_MAX: usize = 20;
const HWID_MIN: usize = 10;
const HWID_SHOWN: usize = 12;
const TOGETHER_HOURS: i64 = 24;
const LAN: u128 = u64::MAX as u128;

type DeviceKey = [u8; 16];
type DeviceName = (Option<String>, Option<String>);

fn device_key(hwid: &str) -> Option<DeviceKey> {
    let first = hwid.chars().next()?;
    if hwid.chars().count() < HWID_MIN || hwid.chars().all(|c| c == first) {
        return None;
    }
    Sha256::digest(hwid.as_bytes())[..16].try_into().ok()
}

fn short(hwid: &str) -> String {
    let chars: Vec<char> = hwid.chars().collect();
    if chars.len() <= HWID_SHOWN {
        return hwid.to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}…{tail}")
}

fn place(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from(u128::from(ip) & !LAN)),
    }
}

fn range(place: IpAddr) -> (IpAddr, IpAddr) {
    match place {
        IpAddr::V4(_) => (place, place),
        IpAddr::V6(ip) => (place, IpAddr::V6(Ipv6Addr::from(u128::from(ip) | LAN))),
    }
}

struct Listed {
    key: DeviceKey,
    user: i64,
    hwid: String,
    name: u32,
    asked: Option<(IpAddr, DateTime<Utc>)>,
}

#[derive(Default)]
struct Devices {
    listed: Vec<Listed>,
    names: Vec<DeviceName>,
    known: HashMap<DeviceName, u32>,
    askers: Vec<(IpAddr, i64)>,
}

struct Member {
    subscription: i64,
    client: i64,
    name: DeviceName,
    asked: Option<(IpAddr, DateTime<Utc>)>,
}

struct Group {
    key: DeviceKey,
    hwid: String,
    members: Vec<Member>,
}

impl Devices {
    fn add(&mut self, device: RemnaDevice, since: DateTime<Utc>) {
        let asked = device
            .ip
            .filter(|_| device.last_seen >= since)
            .map(|ip| (ip_networks::plain(ip), device.last_seen));
        if let Some((ip, _)) = asked {
            self.askers.push((place(ip), device.user));
        }
        let hwid = device.hwid.trim();
        let Some(key) = device_key(hwid) else {
            return;
        };
        let name = (device.platform, device.model);
        let name = match self.known.get(&name) {
            Some(index) => *index,
            None => {
                let index = u32::try_from(self.names.len()).unwrap_or(u32::MAX);
                self.names.push(name.clone());
                self.known.insert(name, index);
                index
            }
        };
        self.listed.push(Listed {
            key,
            user: device.user,
            hwid: short(hwid),
            name,
            asked,
        });
    }

    fn name(&self, index: u32) -> DeviceName {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.names.get(index).cloned())
            .unwrap_or_default()
    }

    fn keep_shared(&mut self) {
        self.known.clear();
        self.listed.sort_unstable_by_key(|d| (d.key, d.user));
        self.listed.dedup_by_key(|d| (d.key, d.user));
        let shared: HashSet<DeviceKey> = self
            .listed
            .chunk_by(|a, b| a.key == b.key)
            .filter(|group| (2..=OWNERS_MAX).contains(&group.len()))
            .filter_map(|group| Some(group.first()?.key))
            .collect();
        self.listed.retain(|d| shared.contains(&d.key));
        self.listed.shrink_to_fit();
        let wanted: HashSet<IpAddr> = self
            .listed
            .iter()
            .filter_map(|d| d.asked.map(|(ip, _)| place(ip)))
            .collect();
        self.askers.retain(|(ip, _)| wanted.contains(ip));
        self.askers.sort_unstable();
        self.askers.dedup();
    }

    fn users(&self) -> Vec<i64> {
        let mut users: Vec<i64> = self.listed.iter().map(|d| d.user).collect();
        users.sort_unstable();
        users.dedup();
        users
    }

    fn askers(&self) -> HashMap<IpAddr, usize> {
        self.askers
            .chunk_by(|a, b| a.0 == b.0)
            .filter_map(|at| Some((at.first()?.0, at.len())))
            .collect()
    }

    fn groups(&self, subscribers: &HashMap<i64, Subscriber>) -> Vec<Group> {
        self.listed
            .chunk_by(|a, b| a.key == b.key)
            .filter_map(|group| {
                let first = group.first()?;
                let members: Vec<Member> = group
                    .iter()
                    .filter_map(|device| {
                        let subscriber = subscribers.get(&device.user)?;
                        Some(Member {
                            subscription: subscriber.id,
                            client: subscriber.client_id,
                            name: self.name(device.name),
                            asked: device.asked,
                        })
                    })
                    .collect();
                let clients: BTreeSet<i64> = members.iter().map(|m| m.client).collect();
                (clients.len() > 1).then(|| Group {
                    key: first.key,
                    hwid: first.hwid.clone(),
                    members,
                })
            })
            .collect()
    }
}

struct Stay {
    place: IpAddr,
    ip: IpAddr,
    member: usize,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    asked: bool,
}

struct Meeting {
    place: IpAddr,
    ip: IpAddr,
    members: BTreeSet<usize>,
    seen: usize,
    asked: usize,
}

struct Facts<'a> {
    settings: &'a Settings,
    own: &'a HashSet<IpAddr>,
    askers: &'a HashMap<IpAddr, usize>,
    since: DateTime<Utc>,
}

fn stays(group: &Group, history: &HashMap<i64, Vec<ClientIp>>, facts: &Facts<'_>) -> Vec<Stay> {
    let mut out = Vec::new();
    for (member, owner) in group.members.iter().enumerate() {
        let asked = owner.asked.map(|(ip, at)| (ip, at, at, true));
        let seen = history
            .get(&owner.subscription)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|seen| (seen.ip, seen.first_seen_at, seen.last_seen_at, false));
        out.extend(
            asked
                .into_iter()
                .chain(seen)
                .filter_map(|(ip, from, to, asked)| {
                    let ip = round::client_ip(ip, facts.own, facts.settings)?;
                    Some(Stay {
                        place: place(ip),
                        ip,
                        member,
                        from,
                        to,
                        asked,
                    })
                }),
        );
    }
    out.sort_unstable_by_key(|stay| (stay.place, stay.from, stay.to, stay.member));
    out
}

fn together(at: &[Stay]) -> Vec<&[Stay]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut until: Option<DateTime<Utc>> = None;
    for (index, stay) in at.iter().enumerate() {
        if until.is_some_and(|until| stay.from - until > Duration::hours(TOGETHER_HOURS)) {
            out.push(&at[start..index]);
            start = index;
        }
        until = until.max(Some(stay.to));
    }
    out.push(&at[start..]);
    out
}

fn meetings(group: &Group, stays: &[Stay]) -> Vec<Meeting> {
    let clients = |stays: &mut dyn Iterator<Item = &Stay>| -> usize {
        stays
            .filter_map(|stay| group.members.get(stay.member))
            .map(|member| member.client)
            .collect::<BTreeSet<i64>>()
            .len()
    };
    let mut out = Vec::new();
    for at in stays.chunk_by(|a, b| a.place == b.place) {
        let seen = clients(&mut at.iter().filter(|stay| !stay.asked));
        let asked = at
            .iter()
            .filter(|stay| stay.asked)
            .map(|stay| stay.member)
            .collect::<BTreeSet<usize>>()
            .len();
        for run in together(at) {
            let Some(first) = run.first() else { continue };
            if clients(&mut run.iter()) > 1 {
                out.push(Meeting {
                    place: first.place,
                    ip: first.ip,
                    members: run.iter().map(|stay| stay.member).collect(),
                    seen,
                    asked,
                });
            }
        }
    }
    out
}

fn teams<'a>(size: usize, meetings: impl Iterator<Item = &'a Meeting>) -> Vec<Vec<usize>> {
    let mut team: Vec<usize> = (0..size).collect();
    for meeting in meetings {
        let joined: BTreeSet<usize> = meeting
            .members
            .iter()
            .filter_map(|member| team.get(*member).copied())
            .collect();
        let Some(first) = joined.first().copied() else {
            continue;
        };
        for own in team.iter_mut().filter(|own| joined.contains(own)) {
            *own = first;
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (member, own) in team.into_iter().enumerate() {
        out.entry(own).or_default().push(member);
    }
    out.into_values().filter(|team| team.len() > 1).collect()
}

struct Homes<'a> {
    ips: HashSet<IpAddr>,
    crowds: HashMap<IpAddr, usize>,
    askers: &'a HashMap<IpAddr, usize>,
}

impl Homes<'_> {
    fn has(&self, meeting: &Meeting) -> bool {
        let strangers = |all: &HashMap<IpAddr, usize>, known: usize| {
            all.get(&meeting.place)
                .copied()
                .unwrap_or(0)
                .saturating_sub(known)
        };
        let strangers =
            strangers(&self.crowds, meeting.seen).max(strangers(self.askers, meeting.asked));
        self.ips.contains(&meeting.ip) && strangers + 1 < judge::SHARED_CLIENTS as usize
    }
}

async fn homes<'a>(
    ctx: &ModuleContext,
    met: &[Vec<Meeting>],
    facts: &Facts<'a>,
) -> Result<Homes<'a>, ModuleError> {
    let ips: BTreeSet<IpAddr> = met.iter().flatten().map(|m| m.ip).collect();
    let ips: Vec<IpAddr> = ips.into_iter().collect();
    let networks = ctx.core.ip_networks(&ips).await?;
    let ips: HashSet<IpAddr> = ips
        .into_iter()
        .zip(networks)
        .filter(|(_, network)| network.kind == NetworkKind::Home)
        .map(|(ip, _)| ip)
        .collect();
    let places: BTreeSet<IpAddr> = met
        .iter()
        .flatten()
        .filter(|meeting| ips.contains(&meeting.ip))
        .map(|meeting| meeting.place)
        .collect();
    let ranges: Vec<(IpAddr, IpAddr)> = places.iter().copied().map(range).collect();
    let mut conn = ctx.store.conn().await?;
    let crowds = conn
        .client_ips()
        .clients_between(&ranges, facts.since)
        .await?;
    Ok(Homes {
        ips,
        crowds: places
            .into_iter()
            .zip(crowds.into_iter().map(|clients| clients as usize))
            .collect(),
        askers: facts.askers,
    })
}

async fn addresses(
    ctx: &ModuleContext,
    groups: &[Group],
    since: DateTime<Utc>,
) -> Result<HashMap<i64, Vec<ClientIp>>, ModuleError> {
    let ids: BTreeSet<SubscriptionId> = groups
        .iter()
        .flat_map(|group| &group.members)
        .map(|member| SubscriptionId(member.subscription))
        .collect();
    let ids: Vec<SubscriptionId> = ids.into_iter().collect();
    let mut conn = ctx.store.conn().await?;
    let mut out: HashMap<i64, Vec<ClientIp>> = HashMap::new();
    for seen in conn.client_ips().by_subscriptions(&ids, since).await? {
        out.entry(seen.subscription_id.0).or_default().push(seen);
    }
    Ok(out)
}

async fn confirmed(
    ctx: &ModuleContext,
    groups: &[Group],
    facts: &Facts<'_>,
) -> Result<Vec<SharedDevice>, ModuleError> {
    let met: Vec<Vec<Meeting>> = {
        let history = addresses(ctx, groups, facts.since).await?;
        groups
            .iter()
            .map(|group| meetings(group, &stays(group, &history, facts)))
            .collect()
    };
    if met.iter().all(Vec::is_empty) {
        return Ok(Vec::new());
    }
    let homes = homes(ctx, &met, facts).await?;
    let mut out = Vec::new();
    for (group, met) in groups.iter().zip(&met) {
        let met = met.iter().filter(|meeting| homes.has(meeting));
        for team in teams(group.members.len(), met) {
            let members: Vec<&Member> = team
                .into_iter()
                .filter_map(|member| group.members.get(member))
                .collect();
            let first = members.iter().map(|m| m.subscription).min().unwrap_or(0);
            let device = format!("{}:{first}", hex::encode(group.key));
            out.extend(members.into_iter().map(|member| SharedDevice {
                device: device.clone(),
                hwid: group.hwid.clone(),
                subscription_id: member.subscription,
                client_id: member.client,
                platform: member.name.0.clone(),
                model: member.name.1.clone(),
            }));
        }
    }
    Ok(out)
}

async fn listed(ctx: &ModuleContext, since: DateTime<Utc>) -> Result<Devices, ModuleError> {
    let mut out = Devices::default();
    let mut from = 0;
    loop {
        let page = ctx.core.remna_devices(from).await?;
        for device in page.found {
            out.add(device, since);
        }
        match page.next {
            Some(next) if next > from => from = next,
            _ => break,
        }
    }
    out.keep_shared();
    Ok(out)
}

fn findings(
    shared: &[SharedDevice],
    active: &HashSet<i64>,
    now: DateTime<Utc>,
) -> Vec<(i64, Found)> {
    let mut owners: HashMap<&str, BTreeSet<i64>> = HashMap::new();
    for device in shared {
        owners
            .entry(device.device.as_str())
            .or_default()
            .insert(device.client_id);
    }
    let mut best: BTreeMap<i64, (u32, Option<String>)> = BTreeMap::new();
    for device in shared {
        if !active.contains(&device.subscription_id) {
            continue;
        }
        let others = owners
            .get(device.device.as_str())
            .map_or(0, |clients| clients.len().saturating_sub(1));
        let others = u32::try_from(others).unwrap_or(u32::MAX);
        let name = device.model.clone().or_else(|| device.platform.clone());
        best.entry(device.subscription_id)
            .and_modify(|kept| {
                if others > kept.0 {
                    *kept = (others, name.clone());
                }
            })
            .or_insert((others, name));
    }
    best.into_iter()
        .map(|(id, (clients, model))| {
            (
                id,
                Found {
                    kind: Kind::Device,
                    since: now,
                    details: Details {
                        clients: Some(clients),
                        model,
                        ..Details::default()
                    },
                },
            )
        })
        .collect()
}

async fn subscribers(
    ctx: &ModuleContext,
    users: &[i64],
) -> Result<HashMap<i64, Subscriber>, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let mut out = HashMap::with_capacity(users.len());
    for part in users.chunks(USERS_BATCH) {
        for subscriber in store::subscribers(&mut conn, part).await? {
            out.insert(subscriber.user, subscriber);
        }
    }
    Ok(out)
}

pub async fn check(ctx: &ModuleContext, memory: &Memory) -> Result<bool, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Antishare) || !ctx.core.ip_book().await?.ready {
        return Ok(false);
    }
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Antishare));
    {
        let mut conn = ctx.store.conn().await?;
        if !store::claim_devices(&mut conn, ctx.core.now()).await? {
            return Ok(false);
        }
    }
    let since = ctx.core.now() - settings.keep;
    let devices = match listed(ctx, since).await {
        Ok(devices) => devices,
        Err(err) => {
            let mut conn = ctx.store.conn().await?;
            store::devices_checked(&mut conn, Some(&round::core_text(err))).await?;
            return Ok(true);
        }
    };
    let now = ctx.core.now();
    let own = memory.own(ctx, now).await;
    let subscribers = subscribers(ctx, &devices.users()).await?;
    let groups = devices.groups(&subscribers);
    let askers = devices.askers();
    drop(devices);
    let facts = Facts {
        settings: &settings,
        own: &own,
        askers: &askers,
        since,
    };
    let mut shared = Vec::new();
    for part in groups.chunks(GROUPS_BATCH) {
        shared.extend(confirmed(ctx, part, &facts).await?);
    }

    let mut tx = ctx.store.begin().await?;
    let skipped = store::skipped_clients(&mut tx).await?;
    let quiet = store::quiet(&mut tx, now).await?;
    let active: HashSet<i64> = subscribers
        .values()
        .filter(|s| s.active && !skipped.contains(&s.client_id) && !quiet.contains(&s.id))
        .map(|s| s.id)
        .collect();
    let found = findings(&shared, &active, now);
    store::replace_devices(&mut tx, &shared).await?;
    store::record_episodes(
        &mut tx,
        &found,
        now,
        Duration::hours(judge::DEVICE_MERGE_HOURS),
    )
    .await?;
    let mut ids: BTreeSet<i64> = found.iter().map(|(id, _)| *id).collect();
    ids.extend(store::device_cases(&mut tx).await?);
    let ids: Vec<i64> = ids.into_iter().collect();
    let refresh = round::refresh(&mut tx, &settings, now).await?;
    store::refresh_cases(&mut tx, &ids, &refresh).await?;
    store::devices_checked(&mut tx, None).await?;
    tx.commit().await?;
    Ok(true)
}
