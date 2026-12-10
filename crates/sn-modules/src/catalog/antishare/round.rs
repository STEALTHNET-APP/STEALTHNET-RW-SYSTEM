use super::Settings;
use super::judge::{self, Details, Found, Kind, Moment, Place, Presence, Watch};
use super::store::{self, Refresh, SeenNow, SharedDevice, Subscriber};
use super::{measure_store, measures};
use crate::catalog::limits;
use crate::context::{LiveIps, ModuleContext, RemnaDevice};
use crate::error::ModuleError;
use crate::ip_networks::{self, IpNetwork};
use chrono::{DateTime, Duration, FixedOffset, Offset, Utc};
use sha2::{Digest, Sha256};
use sn_domain::ids::SubscriptionId;
use sn_domain::module::ModuleId;
use sn_store::{Db, SeenIp, StoreResult};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use uuid::Uuid;

const FRESH_MINUTES: i64 = 3;
const SKEW_MINUTES: i64 = 15;
const SHARED_HOURS: i64 = 24;
const OWN_HOURS: i64 = 6;
const USERS_BATCH: usize = 10_000;
const PRUNE_BATCH: i64 = 10_000;
const PRUNE_ROUNDS: usize = 200;
const DEVICE_OWNERS_MAX: usize = 20;
const DEVICE_ID_MIN: usize = 10;

type OwnAddresses = Option<(DateTime<Utc>, HashSet<IpAddr>)>;

#[derive(Default)]
pub struct Memory {
    places: Mutex<HashMap<i64, Place>>,
    own: Mutex<OwnAddresses>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl Memory {
    async fn own(&self, ctx: &ModuleContext, now: DateTime<Utc>) -> HashSet<IpAddr> {
        let kept = locked(&self.own).clone();
        if let Some((at, addresses)) = &kept
            && (Duration::zero()..Duration::hours(OWN_HOURS)).contains(&(now - *at))
        {
            return addresses.clone();
        }
        match ctx.core.own_addresses().await {
            Ok(found) => {
                let addresses: HashSet<IpAddr> =
                    found.into_iter().map(ip_networks::plain).collect();
                *locked(&self.own) = Some((now, addresses.clone()));
                addresses
            }
            Err(err) => {
                tracing::warn!(error = %core_text(err), "адреса своих нод и хостов не получены");
                kept.map(|(_, addresses)| addresses).unwrap_or_default()
            }
        }
    }

    fn travel(
        &self,
        subscription: i64,
        countries: &BTreeSet<String>,
        limit: Option<u32>,
        now: DateTime<Utc>,
    ) -> Option<Found> {
        let mut places = locked(&self.places);
        let found = judge::travel(places.get(&subscription), countries, limit, now);
        if countries.len() == 1
            && let Some(country) = countries.first()
        {
            places.insert(
                subscription,
                Place {
                    country: country.clone(),
                    at: now,
                },
            );
        }
        found
    }

    fn forget(&self, now: DateTime<Utc>) {
        let keep = Duration::minutes(judge::TRAVEL_MINUTES);
        locked(&self.places).retain(|_, place| now - place.at <= keep);
    }
}

fn core_text(err: ModuleError) -> String {
    match err {
        ModuleError::Core(text) => text,
        other => other.to_string(),
    }
}

struct Reading {
    user: i64,
    ip: IpAddr,
    node: Uuid,
    at: DateTime<Utc>,
    fresh: bool,
}

fn readings(
    live: &LiveIps,
    own: &HashSet<IpAddr>,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Vec<Reading> {
    let mut newest: HashMap<Uuid, DateTime<Utc>> = HashMap::new();
    for found in &live.found {
        newest
            .entry(found.node)
            .and_modify(|at| *at = (*at).max(found.last_seen))
            .or_insert(found.last_seen);
    }
    live.found
        .iter()
        .filter_map(|found| {
            let ip = ip_networks::plain(found.ip);
            if ip_networks::private(ip)
                || own.contains(&ip)
                || settings.own.iter().any(|net| net.contains(ip))
            {
                return None;
            }
            let top = newest.get(&found.node).copied().unwrap_or(now);
            let base = if now - top <= Duration::minutes(SKEW_MINUTES) {
                top
            } else {
                now
            };
            let lag = (base - found.last_seen).max(Duration::zero());
            (lag < settings.keep).then(|| Reading {
                user: found.user,
                ip,
                node: found.node,
                at: now - lag,
                fresh: lag <= Duration::minutes(FRESH_MINUTES),
            })
        })
        .collect()
}

#[derive(Default)]
struct Known {
    skipped: HashSet<i64>,
    quiet: HashSet<i64>,
    suspects: HashSet<i64>,
    watches: HashMap<i64, Watch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Spot {
    subscription: i64,
    ip: IpAddr,
    node: Uuid,
}

struct Online {
    spots: Vec<Spot>,
    owners: HashMap<IpAddr, u32>,
    clients: usize,
}

fn online(readings: &[Reading], subscribers: &HashMap<i64, Subscriber>) -> Online {
    let mut spots: Vec<Spot> = Vec::with_capacity(readings.len());
    let mut owners: Vec<(IpAddr, i64)> = Vec::with_capacity(readings.len());
    let mut clients: Vec<i64> = Vec::with_capacity(subscribers.len());
    for reading in readings {
        let Some(subscriber) = subscribers.get(&reading.user) else {
            continue;
        };
        owners.push((reading.ip, subscriber.client_id));
        if reading.fresh {
            clients.push(subscriber.client_id);
            spots.push(Spot {
                subscription: subscriber.id,
                ip: reading.ip,
                node: reading.node,
            });
        }
    }
    clients.sort_unstable();
    clients.dedup();
    owners.sort_unstable();
    owners.dedup();
    spots.sort_unstable();
    spots.dedup();
    Online {
        spots,
        owners: owners
            .chunk_by(|a, b| a.0 == b.0)
            .filter_map(|group| {
                let (ip, _) = group.first()?;
                Some((*ip, u32::try_from(group.len()).unwrap_or(u32::MAX)))
            })
            .collect(),
        clients: clients.len(),
    }
}

impl Online {
    fn subscriptions(&self) -> impl Iterator<Item = (i64, &[Spot])> {
        self.spots
            .chunk_by(|a, b| a.subscription == b.subscription)
            .filter_map(|group| Some((group.first()?.subscription, group)))
    }

    fn addresses(&self) -> Vec<IpAddr> {
        let mut ips: Vec<IpAddr> = self.spots.iter().map(|spot| spot.ip).collect();
        ips.sort_unstable();
        ips.dedup();
        ips
    }
}

fn places(spots: &[Spot]) -> impl Iterator<Item = &[Spot]> {
    spots.chunk_by(|a, b| a.ip == b.ip)
}

#[derive(Default)]
struct Verdict {
    saved: Vec<(i64, Watch)>,
    dropped: Vec<i64>,
    found: Vec<(i64, Found)>,
    seen: Vec<SeenNow>,
}

struct Facts<'a> {
    online: &'a Online,
    subscribers: &'a HashMap<i64, Subscriber>,
    networks: &'a HashMap<IpAddr, IpNetwork>,
    crowds: &'a HashMap<IpAddr, u32>,
    silent: &'a BTreeSet<Uuid>,
    memory: &'a Memory,
}

fn verdict(facts: &Facts<'_>, mut known: Known, now: DateTime<Utc>, window: Duration) -> Verdict {
    let mut out = Verdict::default();
    for (id, spots) in facts.online.subscriptions() {
        let before = known.watches.remove(&id);
        let Some(subscriber) = facts.subscribers.get(&id) else {
            continue;
        };
        if !subscriber.active
            || known.skipped.contains(&subscriber.client_id)
            || known.quiet.contains(&id)
        {
            if before.is_some() {
                out.dropped.push(id);
            }
            continue;
        }
        let presences: Vec<Presence> = places(spots)
            .filter_map(|place| place.first())
            .map(|spot| Presence {
                ip: spot.ip,
                network: facts.networks.get(&spot.ip).cloned().unwrap_or_default(),
                clients: facts.crowds.get(&spot.ip).copied().unwrap_or(1),
            })
            .collect();
        let picture = judge::picture(&presences);
        let complete = before
            .as_ref()
            .is_none_or(|watch| watch.nodes.is_disjoint(facts.silent));
        let (mut watch, mut found) = judge::step(
            before.clone().unwrap_or_default(),
            &picture,
            subscriber.limit,
            Moment {
                now,
                complete,
                window,
            },
        );
        if complete {
            watch.nodes.clear();
        }
        watch.nodes.extend(spots.iter().map(|spot| spot.node));
        found.extend(
            facts
                .memory
                .travel(id, &picture.countries, subscriber.limit, now),
        );
        if !watch.is_empty() || !found.is_empty() || known.suspects.contains(&id) {
            let seen = presences.iter().zip(&picture.marks).zip(places(spots));
            out.seen.extend(seen.map(|((p, mark), place)| SeenNow {
                subscription_id: id,
                ip: p.ip,
                nodes: place.iter().map(|spot| spot.node).collect(),
                mark: *mark,
                clients: p.clients,
            }));
        }
        if watch.is_empty() {
            if before.is_some() {
                out.dropped.push(id);
            }
        } else if before.as_ref() != Some(&watch) {
            out.saved.push((id, watch));
        }
        out.found.extend(found.into_iter().map(|found| (id, found)));
    }
    out.dropped.extend(
        known
            .watches
            .into_iter()
            .filter(|(_, watch)| watch.nodes.is_disjoint(facts.silent))
            .map(|(id, _)| id),
    );
    out
}

pub async fn offset(db: &mut impl Db) -> StoreResult<FixedOffset> {
    let minutes = limits::store::offset_minutes(db).await?;
    Ok(FixedOffset::east_opt(minutes * 60).unwrap_or_else(|| Utc.fix()))
}

async fn crowds(
    ctx: &ModuleContext,
    online: &Online,
    known: &Known,
    now: DateTime<Utc>,
) -> Result<HashMap<IpAddr, u32>, ModuleError> {
    let mut out = online.owners.clone();
    let mut wanted: Vec<IpAddr> = online
        .subscriptions()
        .filter(|(id, spots)| {
            places(spots).nth(1).is_some()
                || known.watches.contains_key(id)
                || known.suspects.contains(id)
        })
        .flat_map(|(_, spots)| spots.iter().map(|spot| spot.ip))
        .filter(|ip| out.get(ip).copied().unwrap_or(0) < judge::SHARED_CLIENTS)
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return Ok(out);
    }
    let mut conn = ctx.store.conn().await?;
    let day = conn
        .client_ips()
        .clients_on(&wanted, now - Duration::hours(SHARED_HOURS))
        .await?;
    for (ip, clients) in day {
        let entry = out.entry(ip).or_default();
        *entry = (*entry).max(clients);
    }
    Ok(out)
}

pub async fn round(ctx: &ModuleContext, memory: &Memory) -> Result<bool, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Antishare) {
        return Ok(false);
    }
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Antishare));
    {
        let mut conn = ctx.store.conn().await?;
        if !store::claim(&mut conn, ctx.core.now(), settings.interval).await? {
            return Ok(false);
        }
    }
    let live = match ctx.core.live_ips().await {
        Ok(live) => live,
        Err(err) => {
            let mut conn = ctx.store.conn().await?;
            store::fail(&mut conn, &core_text(err)).await?;
            return Ok(true);
        }
    };
    if !ctx.core.module_enabled(ModuleId::Antishare) {
        return Ok(false);
    }
    let now = ctx.core.now();
    let own = memory.own(ctx, now).await;
    let readings = readings(&live, &own, &settings, now);
    let (nodes, problem) = (live.nodes, live.problem);
    let silent: BTreeSet<Uuid> = live.silent.into_iter().collect();
    drop(live.found);

    let mut users: Vec<i64> = readings.iter().map(|r| r.user).collect();
    users.sort_unstable();
    users.dedup();
    let mut by_user: HashMap<i64, Subscriber> = HashMap::with_capacity(users.len());
    let known = {
        let mut conn = ctx.store.conn().await?;
        for part in users.chunks(USERS_BATCH) {
            for subscriber in store::subscribers(&mut conn, part).await? {
                by_user.insert(subscriber.user, subscriber);
            }
        }
        let history: Vec<SeenIp> = readings
            .iter()
            .filter_map(|r| {
                by_user.get(&r.user).map(|s| SeenIp {
                    subscription_id: SubscriptionId(s.id),
                    ip: r.ip,
                    node: r.node,
                    at: r.at,
                })
            })
            .collect();
        conn.client_ips()
            .record(&history, now - settings.keep)
            .await?;
        Known {
            skipped: store::skipped_clients(&mut conn).await?,
            quiet: store::quiet(&mut conn, now).await?,
            suspects: store::suspects(&mut conn).await?,
            watches: store::watches(&mut conn, now - Duration::days(1)).await?,
        }
    };
    let online = online(&readings, &by_user);
    drop(readings);
    let subscribers: HashMap<i64, Subscriber> = by_user.into_values().map(|s| (s.id, s)).collect();
    let ips = online.addresses();
    let found = ctx.core.ip_networks(&ips).await?;
    let networks: HashMap<IpAddr, IpNetwork> = ips.into_iter().zip(found).collect();
    let crowds = crowds(ctx, &online, &known, now).await?;
    let verdict = verdict(
        &Facts {
            online: &online,
            subscribers: &subscribers,
            networks: &networks,
            crowds: &crowds,
            silent: &silent,
            memory,
        },
        known,
        now,
        settings.window(),
    );
    memory.forget(now);

    let mut tx = ctx.store.begin().await?;
    store::save_watches(&mut tx, &verdict.saved, now).await?;
    store::drop_watches(&mut tx, &verdict.dropped).await?;
    store::record_seen(&mut tx, &verdict.seen, now, settings.window()).await?;
    store::record_episodes(
        &mut tx,
        &verdict.found,
        now,
        Duration::minutes(judge::MERGE_MINUTES),
    )
    .await?;
    let mut ids: BTreeSet<i64> = verdict.found.iter().map(|(id, _)| *id).collect();
    ids.extend(store::unfinished(&mut tx).await?);
    let ids: Vec<i64> = ids.into_iter().collect();
    let refresh = refresh(&mut tx, &settings, now).await?;
    store::refresh_cases(&mut tx, &ids, &refresh).await?;
    store::finish(
        &mut tx,
        now,
        nodes,
        silent.len(),
        online.clients,
        problem.as_deref(),
    )
    .await?;
    tx.commit().await?;
    if let Err(err) = measures::apply(ctx, &settings, now).await {
        tracing::warn!(error = %err, "анти-шаринг: меры не применены");
    }
    Ok(true)
}

pub async fn refresh(
    db: &mut impl Db,
    settings: &Settings,
    now: DateTime<Utc>,
) -> StoreResult<Refresh> {
    Ok(Refresh {
        now,
        current_after: now - settings.window(),
        offset: offset(db).await?,
        threshold: settings.threshold,
    })
}

type DeviceKey = [u8; 16];
type DeviceName = (Option<String>, Option<String>);

fn device_key(hwid: &str) -> Option<DeviceKey> {
    let hwid = hwid.trim();
    let first = hwid.chars().next()?;
    if hwid.chars().count() < DEVICE_ID_MIN || hwid.chars().all(|c| c == first) {
        return None;
    }
    Sha256::digest(hwid.as_bytes())[..16].try_into().ok()
}

struct Listed {
    key: DeviceKey,
    user: i64,
    name: u32,
}

#[derive(Default)]
struct Devices {
    listed: Vec<Listed>,
    names: Vec<DeviceName>,
    known: HashMap<DeviceName, u32>,
}

impl Devices {
    fn add(&mut self, device: RemnaDevice) {
        let Some(key) = device_key(&device.hwid) else {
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
            name,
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
        self.listed = self
            .listed
            .chunk_by(|a, b| a.key == b.key)
            .filter(|group| (2..=DEVICE_OWNERS_MAX).contains(&group.len()))
            .flatten()
            .map(|d| Listed {
                key: d.key,
                user: d.user,
                name: d.name,
            })
            .collect();
    }

    fn users(&self) -> Vec<i64> {
        let mut users: Vec<i64> = self.listed.iter().map(|d| d.user).collect();
        users.sort_unstable();
        users.dedup();
        users
    }

    fn shared(&self, subscribers: &HashMap<i64, Subscriber>) -> Vec<SharedDevice> {
        let mut out = Vec::new();
        for group in self.listed.chunk_by(|a, b| a.key == b.key) {
            let owners: BTreeSet<i64> = group
                .iter()
                .filter_map(|device| subscribers.get(&device.user))
                .map(|s| s.client_id)
                .collect();
            if owners.len() < 2 {
                continue;
            }
            out.extend(group.iter().filter_map(|device| {
                let subscriber = subscribers.get(&device.user)?;
                let (platform, model) = self.name(device.name);
                Some(SharedDevice {
                    device: hex::encode(device.key),
                    subscription_id: subscriber.id,
                    client_id: subscriber.client_id,
                    platform,
                    model,
                })
            }));
        }
        out
    }
}

async fn listed(ctx: &ModuleContext) -> Result<Devices, ModuleError> {
    let mut out = Devices::default();
    let mut from = 0;
    loop {
        let page = ctx.core.remna_devices(from).await?;
        for device in page.found {
            out.add(device);
        }
        match page.next {
            Some(next) if next > from => from = next,
            _ => break,
        }
    }
    out.keep_shared();
    Ok(out)
}

fn device_findings(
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

pub async fn devices(ctx: &ModuleContext) -> Result<bool, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Antishare) {
        return Ok(false);
    }
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Antishare));
    {
        let mut conn = ctx.store.conn().await?;
        if !store::claim_devices(&mut conn, ctx.core.now()).await? {
            return Ok(false);
        }
    }
    let devices = match listed(ctx).await {
        Ok(devices) => devices,
        Err(err) => {
            let mut conn = ctx.store.conn().await?;
            store::devices_checked(&mut conn, Some(&core_text(err))).await?;
            return Ok(true);
        }
    };
    let now = ctx.core.now();
    let users = devices.users();
    let mut tx = ctx.store.begin().await?;
    let mut subscribers: HashMap<i64, Subscriber> = HashMap::new();
    for part in users.chunks(USERS_BATCH) {
        for subscriber in store::subscribers(&mut tx, part).await? {
            subscribers.insert(subscriber.user, subscriber);
        }
    }
    let shared = devices.shared(&subscribers);
    let skipped = store::skipped_clients(&mut tx).await?;
    let quiet = store::quiet(&mut tx, now).await?;
    let active: HashSet<i64> = subscribers
        .values()
        .filter(|s| s.active && !skipped.contains(&s.client_id) && !quiet.contains(&s.id))
        .map(|s| s.id)
        .collect();
    let found = device_findings(&shared, &active, now);
    store::replace_devices(&mut tx, &shared).await?;
    store::record_episodes(
        &mut tx,
        &found,
        now,
        Duration::hours(judge::DEVICE_MERGE_HOURS),
    )
    .await?;
    let ids: Vec<i64> = found.iter().map(|(id, _)| *id).collect();
    let refresh = refresh(&mut tx, &settings, now).await?;
    store::refresh_cases(&mut tx, &ids, &refresh).await?;
    store::devices_checked(&mut tx, None).await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn prune(ctx: &ModuleContext) -> Result<(), ModuleError> {
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Antishare));
    let now = ctx.core.now();
    {
        let mut conn = ctx.store.conn().await?;
        for _ in 0..PRUNE_ROUNDS {
            let removed = conn
                .client_ips()
                .prune(now - settings.keep, PRUNE_BATCH)
                .await?;
            if removed < PRUNE_BATCH as u64 {
                break;
            }
        }
    }
    let mut tx = ctx.store.begin().await?;
    store::prune(&mut tx, now, settings.keep).await?;
    measure_store::prune(&mut tx, now).await?;
    if ctx.core.module_enabled(ModuleId::Antishare) {
        let ids = store::all_cases(&mut tx).await?;
        let refresh = refresh(&mut tx, &settings, now).await?;
        store::refresh_cases(&mut tx, &ids, &refresh).await?;
    }
    tx.commit().await?;
    Ok(())
}
