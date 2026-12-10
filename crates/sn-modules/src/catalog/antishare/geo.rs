use super::{Settings, Subnet};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::ip_networks::{IpNetwork, NetworkKind};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::ClientId;
use sn_store::{ClientSeen, Db};
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

const BATCH: usize = 20_000;
const TIDY: usize = 500_000;
const FRESH_SECONDS: i64 = 60;
const REST_TIMES: i32 = 100;
pub const OPERATORS_MOST: usize = 300;
pub const COUNTRY_OPERATORS: usize = 10;
pub const HOSTS_MOST: usize = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Day,
    #[default]
    Week,
    All,
}

impl Period {
    fn of(age: Duration) -> Period {
        if age <= Duration::days(1) {
            Period::Day
        } else if age <= Duration::days(7) {
            Period::Week
        } else {
            Period::All
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Count {
    day: u32,
    week: u32,
    all: u32,
}

impl Count {
    fn add(&mut self, freshest: Period) {
        self.add_until(freshest, None);
    }

    fn add_until(&mut self, freshest: Period, end: Option<Period>) {
        for (period, clients) in [
            (Period::Day, &mut self.day),
            (Period::Week, &mut self.week),
            (Period::All, &mut self.all),
        ] {
            if freshest <= period && end.is_none_or(|end| period < end) {
                *clients += 1;
            }
        }
    }

    fn of(&self, period: Period) -> u32 {
        match period {
            Period::Day => self.day,
            Period::Week => self.week,
            Period::All => self.all,
        }
    }
}

struct Group<K> {
    ids: HashMap<K, usize>,
    counts: Vec<Count>,
}

impl<K> Default for Group<K> {
    fn default() -> Self {
        Group {
            ids: HashMap::new(),
            counts: Vec::new(),
        }
    }
}

impl<K: Eq + Hash> Group<K> {
    fn id(&mut self, key: K) -> usize {
        let next = self.counts.len();
        let id = *self.ids.entry(key).or_insert(next);
        if id == next {
            self.counts.push(Count::default());
        }
        id
    }

    fn add(&mut self, id: usize, freshest: Period) {
        if let Some(count) = self.counts.get_mut(id) {
            count.add(freshest);
        }
    }

    fn of(&self, period: Period) -> impl Iterator<Item = (&K, usize, u32)> {
        self.ids.iter().filter_map(move |(key, id)| {
            let clients = self.counts.get(*id)?.of(period);
            (clients > 0).then_some((key, *id, clients))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Client,
    Hosted,
    Lost,
    Host(usize),
    Country(usize),
    Operator(usize),
    Mobile(usize),
    Home(usize),
}

type Name = (String, Option<String>);

#[derive(Default)]
pub struct Tally {
    clients: Count,
    hosted: Count,
    lost: Count,
    hosts: Group<String>,
    countries: Group<String>,
    operators: Group<Name>,
    mobile: HashMap<usize, Count>,
    home: HashMap<usize, Count>,
}

impl Tally {
    fn marks(&mut self, network: IpNetwork) -> Vec<Mark> {
        let IpNetwork {
            asn,
            name,
            country,
            kind,
        } = network;
        let name = name.or_else(|| asn.map(|asn| format!("AS{asn}")));
        match kind {
            NetworkKind::Private => Vec::new(),
            NetworkKind::Hosting | NetworkKind::Cdn => {
                let mut marks = vec![Mark::Client, Mark::Hosted];
                marks.extend(name.map(|name| Mark::Host(self.hosts.id(name))));
                marks
            }
            NetworkKind::Home | NetworkKind::Mobile | NetworkKind::Unknown => {
                let mut marks = vec![Mark::Client];
                marks.push(match &country {
                    Some(code) => Mark::Country(self.countries.id(code.clone())),
                    None => Mark::Lost,
                });
                if let Some(name) = name {
                    let id = self.operators.id((name, country));
                    marks.push(Mark::Operator(id));
                    match kind {
                        NetworkKind::Mobile => marks.push(Mark::Mobile(id)),
                        NetworkKind::Home => marks.push(Mark::Home(id)),
                        _ => {}
                    }
                }
                marks
            }
        }
    }

    fn add(&mut self, mark: Mark, freshest: Period, country: Option<Period>) {
        match mark {
            Mark::Client => self.clients.add(freshest),
            Mark::Hosted => self.hosted.add(freshest),
            Mark::Lost => self.lost.add_until(freshest, country),
            Mark::Host(id) => self.hosts.add(id, freshest),
            Mark::Country(id) => self.countries.add(id, freshest),
            Mark::Operator(id) => self.operators.add(id, freshest),
            Mark::Mobile(id) => self.mobile.entry(id).or_default().add(freshest),
            Mark::Home(id) => self.home.entry(id).or_default().add(freshest),
        }
    }

    fn kind(&self, id: usize, period: Period) -> NetworkKind {
        let of = |group: &HashMap<usize, Count>| group.get(&id).map_or(0, |count| count.of(period));
        match (of(&self.mobile), of(&self.home)) {
            (0, 0) => NetworkKind::Unknown,
            (mobile, home) if mobile >= home => NetworkKind::Mobile,
            _ => NetworkKind::Home,
        }
    }

    pub fn shown(&self, period: Period) -> Geography {
        let mut countries: Vec<Country> = self
            .countries
            .of(period)
            .map(|(code, _, clients)| Country {
                code: code.clone(),
                clients,
            })
            .collect();
        countries.sort_by(|a, b| (b.clients, a.code.as_str()).cmp(&(a.clients, b.code.as_str())));
        let mut operators: Vec<Operator> = self
            .operators
            .of(period)
            .map(|((name, country), id, clients)| Operator {
                name: name.clone(),
                country: country.clone(),
                kind: self.kind(id, period),
                clients,
            })
            .collect();
        operators.sort_by(|a, b| {
            (b.clients, &a.name, &a.country).cmp(&(a.clients, &b.name, &b.country))
        });
        let mut hosts: Vec<Host> = self
            .hosts
            .of(period)
            .map(|(name, _, clients)| Host {
                name: name.clone(),
                clients,
            })
            .collect();
        hosts.sort_by(|a, b| (b.clients, a.name.as_str()).cmp(&(a.clients, b.name.as_str())));
        hosts.truncate(HOSTS_MOST);
        Geography {
            clients: self.clients.of(period),
            hosted: self.hosted.of(period),
            lost: self.lost.of(period),
            countries,
            operators: largest(operators),
            hosts,
        }
    }
}

fn largest(operators: Vec<Operator>) -> Vec<Operator> {
    let mut taken: HashMap<Option<String>, usize> = HashMap::new();
    operators
        .into_iter()
        .enumerate()
        .filter(|(place, operator)| {
            let same = taken.entry(operator.country.clone()).or_default();
            *same += 1;
            *place < OPERATORS_MOST || *same <= COUNTRY_OPERATORS
        })
        .map(|(_, operator)| operator)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Country {
    pub code: String,
    pub clients: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operator {
    pub name: String,
    pub country: Option<String>,
    pub kind: NetworkKind,
    pub clients: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Host {
    pub name: String,
    pub clients: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Geography {
    pub clients: u32,
    pub hosted: u32,
    pub lost: u32,
    pub countries: Vec<Country>,
    pub operators: Vec<Operator>,
    pub hosts: Vec<Host>,
}

#[derive(Default)]
pub struct Draft {
    networks: HashMap<IpNetwork, usize>,
    seen: Vec<(ClientId, usize, Period)>,
    tidied: usize,
}

impl Draft {
    pub fn read(
        &mut self,
        seen: &[ClientSeen],
        networks: impl IntoIterator<Item = (IpAddr, IpNetwork)>,
        now: DateTime<Utc>,
    ) {
        let ids: HashMap<IpAddr, usize> = networks
            .into_iter()
            .map(|(ip, network)| {
                let next = self.networks.len();
                (ip, *self.networks.entry(network).or_insert(next))
            })
            .collect();
        self.seen.extend(seen.iter().filter_map(|seen| {
            let network = *ids.get(&seen.ip)?;
            let period = Period::of(now - seen.last_seen_at);
            Some((seen.client_id, network, period))
        }));
        if self.seen.len() >= self.tidied * 2 + TIDY {
            self.tidy();
        }
    }

    fn tidy(&mut self) {
        self.seen.sort_unstable();
        self.seen
            .dedup_by_key(|(client, network, _)| (*client, *network));
        self.tidied = self.seen.len();
    }

    pub fn tally(mut self) -> Tally {
        self.tidy();
        let mut tally = Tally::default();
        let mut marks: Vec<Vec<Mark>> = vec![Vec::new(); self.networks.len()];
        for (network, id) in self.networks {
            if let Some(place) = marks.get_mut(id) {
                *place = tally.marks(network);
            }
        }
        for client in self.seen.chunk_by(|a, b| a.0 == b.0) {
            let mut freshest: BTreeMap<Mark, Period> = BTreeMap::new();
            for (_, network, period) in client {
                for mark in marks.get(*network).into_iter().flatten() {
                    freshest
                        .entry(*mark)
                        .and_modify(|kept| *kept = (*kept).min(*period))
                        .or_insert(*period);
                }
            }
            let country = freshest
                .iter()
                .filter(|(mark, _)| matches!(mark, Mark::Country(_)))
                .map(|(_, period)| *period)
                .min();
            for (mark, period) in freshest {
                tally.add(mark, period, country);
            }
        }
        tally
    }
}

async fn count(
    ctx: &ModuleContext,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<Tally, ModuleError> {
    let mut draft = Draft::default();
    let mut conn = ctx.store.conn().await?;
    let mut history = conn.client_ips().since(now - settings.keep);
    loop {
        let seen = history.next(BATCH).await?;
        if seen.is_empty() {
            break;
        }
        let mut ips: Vec<IpAddr> = seen
            .iter()
            .map(|seen| seen.ip)
            .filter(|ip| !settings.own.iter().any(|net| net.contains(*ip)))
            .collect();
        ips.sort_unstable();
        ips.dedup();
        let networks = ctx.core.ip_networks(&ips).await?;
        draft.read(&seen, ips.into_iter().zip(networks), now);
    }
    tokio::task::spawn_blocking(move || draft.tally())
        .await
        .map_err(|err| ModuleError::Core(err.to_string()))
}

struct Kept {
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    keep: Duration,
    own: Vec<Subnet>,
    book: Option<DateTime<Utc>>,
    tally: Arc<Tally>,
}

#[derive(Default)]
pub struct Shelf {
    kept: Mutex<Option<Kept>>,
}

impl Shelf {
    pub async fn tally(
        &self,
        ctx: &ModuleContext,
        settings: &Settings,
        book: Option<DateTime<Utc>>,
    ) -> Result<Arc<Tally>, ModuleError> {
        let mut kept = self.kept.lock().await;
        let now = ctx.core.now();
        if let Some(kept) = kept.as_ref()
            && (kept.from..kept.until).contains(&now)
            && (kept.keep, &kept.own, kept.book) == (settings.keep, &settings.own, book)
        {
            return Ok(kept.tally.clone());
        }
        let started = Instant::now();
        let tally = Arc::new(count(ctx, settings, now).await?);
        let took = Duration::from_std(started.elapsed()).unwrap_or_default();
        *kept = Some(Kept {
            from: now,
            until: now + (took * REST_TIMES).max(Duration::seconds(FRESH_SECONDS)),
            keep: settings.keep,
            own: settings.own.clone(),
            book,
            tally: tally.clone(),
        });
        Ok(tally)
    }
}
