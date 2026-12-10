use crate::ip_networks::{IpNetwork, NetworkKind};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::format::plural_ru;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use uuid::Uuid;

pub const SHARED_CLIENTS: u32 = 5;
pub const HOLD_ROUNDS: usize = 3;
pub const HOLD_MINUTES: i64 = 9;
pub const SCORE_DAYS: i64 = 14;
pub const TRAVEL_MINUTES: i64 = 60;
pub const MERGE_MINUTES: i64 = 30;
pub const DEVICE_MERGE_HOURS: i64 = 24;
pub const REPEAT_DAYS: usize = 3;
pub const SUSPECT: i32 = 20;
pub const REPEATS: &str = "repeats";

#[derive(Clone, PartialEq, Eq)]
pub struct Presence {
    pub ip: IpAddr,
    pub network: IpNetwork,
    pub clients: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Counted,
    Mobile,
    Shared,
    Hosting,
    Cdn,
}

impl Mark {
    pub const fn as_str(self) -> &'static str {
        match self {
            Mark::Counted => "counted",
            Mark::Mobile => "mobile",
            Mark::Shared => "shared",
            Mark::Hosting => "hosting",
            Mark::Cdn => "cdn",
        }
    }

    pub fn parse(raw: &str) -> Mark {
        match raw {
            "mobile" => Mark::Mobile,
            "shared" => Mark::Shared,
            "hosting" => Mark::Hosting,
            "cdn" => Mark::Cdn,
            _ => Mark::Counted,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    pub places: u32,
    pub countries: BTreeSet<String>,
    pub hosting: bool,
    pub marks: Vec<Mark>,
}

#[derive(Default)]
struct Blocks {
    v4: BTreeSet<u32>,
    v6: BTreeSet<u64>,
}

impl Blocks {
    fn add(&mut self, ip: IpAddr, v4_bits: u32, v6_bits: u32) {
        match ip {
            IpAddr::V4(v4) => {
                self.v4.insert(u32::from(v4) >> (32 - v4_bits));
            }
            IpAddr::V6(v6) => {
                self.v6.insert((u128::from(v6) >> (128 - v6_bits)) as u64);
            }
        }
    }

    fn count(&self) -> u32 {
        u32::try_from(self.v4.len().max(self.v6.len())).unwrap_or(u32::MAX)
    }
}

pub type Operator = (String, Option<String>);

pub fn operator(network: &IpNetwork) -> Operator {
    let name = match (&network.name, network.asn) {
        (Some(name), _) => name.to_lowercase(),
        (None, Some(asn)) => format!("as{asn}"),
        (None, None) => String::new(),
    };
    (name, network.country.clone())
}

pub fn picture(presences: &[Presence]) -> Picture {
    let mut homes: BTreeMap<Operator, Blocks> = BTreeMap::new();
    let mut mobiles: BTreeMap<Operator, Blocks> = BTreeMap::new();
    let mut unknown = Blocks::default();
    let mut countries = BTreeSet::new();
    let mut hosting = false;
    let mut marks = Vec::with_capacity(presences.len());
    for presence in presences {
        let network = &presence.network;
        let mark = match network.kind {
            NetworkKind::Cdn | NetworkKind::Private => Mark::Cdn,
            NetworkKind::Hosting => {
                hosting = true;
                Mark::Hosting
            }
            _ if presence.clients >= SHARED_CLIENTS => Mark::Shared,
            NetworkKind::Home => {
                homes
                    .entry(operator(network))
                    .or_default()
                    .add(presence.ip, 20, 48);
                countries.extend(network.country.clone());
                Mark::Counted
            }
            NetworkKind::Mobile => {
                mobiles
                    .entry(operator(network))
                    .or_default()
                    .add(presence.ip, 24, 48);
                Mark::Mobile
            }
            NetworkKind::Unknown => {
                unknown.add(presence.ip, 16, 32);
                Mark::Counted
            }
        };
        marks.push(mark);
    }
    let home: u32 = homes.values().map(Blocks::count).sum();
    let mobile: u32 = mobiles.values().map(|b| b.count().div_ceil(3)).sum();
    let places = home
        .max(mobile)
        .max((home + mobile + unknown.count()).div_ceil(2));
    if places > home {
        for mark in &mut marks {
            if *mark == Mark::Mobile {
                *mark = Mark::Counted;
            }
        }
    }
    Picture {
        places,
        countries,
        hosting,
        marks,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Networks,
    Countries,
    Device,
    Travel,
    Hosting,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Networks,
        Kind::Countries,
        Kind::Device,
        Kind::Travel,
        Kind::Hosting,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::Networks => "networks",
            Kind::Countries => "countries",
            Kind::Device => "device",
            Kind::Travel => "travel",
            Kind::Hosting => "hosting",
        }
    }

    pub fn parse(raw: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }

    pub const fn lasts(self) -> bool {
        matches!(self, Kind::Networks | Kind::Countries)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Details {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub countries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clients: Option<u32>,
}

impl Details {
    fn excess(&self) -> u32 {
        self.places
            .unwrap_or(0)
            .saturating_sub(self.limit.unwrap_or(0))
    }

    pub fn stronger(self, kind: Kind, other: Details) -> Details {
        let take = match kind {
            Kind::Networks => other.excess() > self.excess(),
            Kind::Countries => {
                (other.over, other.countries.len()) > (self.over, self.countries.len())
            }
            Kind::Travel => other.minutes < self.minutes,
            Kind::Device | Kind::Hosting => true,
        };
        if take { other } else { self }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub since: DateTime<Utc>,
    pub details: Details,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Streak<T> {
    pub since: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    pub values: Vec<T>,
}

impl<T> Streak<T> {
    fn clear(&mut self) {
        self.since = None;
        self.last = None;
        self.values.clear();
    }

    fn stale(&self, now: DateTime<Utc>, window: Duration) -> bool {
        self.last.is_some_and(|last| now - last > window)
    }

    fn push(&mut self, value: T, now: DateTime<Utc>) -> DateTime<Utc> {
        let since = *self.since.get_or_insert(now);
        self.last = Some(now);
        self.values.push(value);
        if self.values.len() > HOLD_ROUNDS {
            self.values.remove(0);
        }
        since
    }

    fn held(&self, now: DateTime<Utc>) -> bool {
        self.values.len() >= HOLD_ROUNDS
            && self
                .since
                .is_some_and(|since| now - since >= Duration::minutes(HOLD_MINUTES))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    #[serde(default)]
    pub places: Streak<u32>,
    #[serde(default)]
    pub countries: Streak<BTreeSet<String>>,
    #[serde(default)]
    pub nodes: BTreeSet<Uuid>,
}

impl Watch {
    pub fn is_empty(&self) -> bool {
        self.places.values.is_empty() && self.countries.values.is_empty()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub now: DateTime<Utc>,
    pub complete: bool,
    pub window: Duration,
}

pub fn step(
    mut watch: Watch,
    picture: &Picture,
    limit: Option<u32>,
    at: Moment,
) -> (Watch, Vec<Found>) {
    if watch.places.stale(at.now, at.window) {
        watch.places.clear();
    }
    if watch.countries.stale(at.now, at.window) {
        watch.countries.clear();
    }
    let mut found = Vec::new();
    match limit {
        Some(limit) if picture.places > limit => {
            let since = watch.places.push(picture.places, at.now);
            let least = watch.places.values.iter().copied().min().unwrap_or(0);
            if watch.places.held(at.now) && least > limit {
                found.push(Found {
                    kind: Kind::Networks,
                    since,
                    details: Details {
                        places: Some(least),
                        limit: Some(limit),
                        ..Details::default()
                    },
                });
            }
        }
        Some(_) if !at.complete => {}
        _ => watch.places.clear(),
    }
    if picture.countries.len() >= 2 {
        let since = watch.countries.push(picture.countries.clone(), at.now);
        let mut sets = watch.countries.values.iter();
        let common = sets
            .next()
            .map(|first| sets.fold(first.clone(), |acc, set| &acc & set))
            .unwrap_or_default();
        if watch.countries.held(at.now) && common.len() >= 2 {
            found.push(Found {
                kind: Kind::Countries,
                since,
                details: Details {
                    countries: common.into_iter().collect(),
                    over: Some(limit.is_some_and(|limit| picture.places > limit)),
                    ..Details::default()
                },
            });
        }
    } else if at.complete {
        watch.countries.clear();
    }
    if picture.hosting
        && let Some(first) = found.first()
    {
        found.push(Found {
            kind: Kind::Hosting,
            since: first.since,
            details: Details::default(),
        });
    }
    (watch, found)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub country: String,
    pub at: DateTime<Utc>,
}

pub fn travel(
    before: Option<&Place>,
    countries: &BTreeSet<String>,
    limit: Option<u32>,
    now: DateTime<Utc>,
) -> Option<Found> {
    let before = before?;
    let spent = now - before.at;
    if countries.is_empty()
        || countries.contains(&before.country)
        || spent < Duration::zero()
        || spent > Duration::minutes(TRAVEL_MINUTES)
    {
        return None;
    }
    let there = countries.first()?;
    Some(Found {
        kind: Kind::Travel,
        since: now,
        details: Details {
            countries: vec![before.country.clone(), there.clone()],
            minutes: Some(spent.num_minutes().max(1)),
            limit,
            ..Details::default()
        },
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Episode {
    pub kind: Kind,
    pub details: Details,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
}

impl Episode {
    pub fn strong(&self) -> bool {
        match self.kind {
            Kind::Networks => true,
            Kind::Countries => self.details.over == Some(true),
            Kind::Device | Kind::Travel | Kind::Hosting => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub kind: String,
    pub points: i32,
    pub text: String,
    #[serde(default)]
    pub details: Details,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assessment {
    pub score: i32,
    pub reasons: Vec<Reason>,
    pub first_at: Option<DateTime<Utc>>,
    pub last_at: Option<DateTime<Utc>>,
    pub current_since: Option<DateTime<Utc>>,
    pub times: i32,
}

fn points(kind: Kind, details: &Details) -> i32 {
    match kind {
        Kind::Networks => match details.excess() {
            0 => 0,
            1 => 45,
            2 => 65,
            _ => 85,
        },
        Kind::Countries if details.over == Some(true) => 70,
        Kind::Countries => 25,
        Kind::Device => match details.clients.unwrap_or(0) {
            0 => 0,
            1 => 40,
            2 | 3 => 70,
            _ => 90,
        },
        Kind::Travel if details.limit == Some(1) => 40,
        Kind::Travel => 15,
        Kind::Hosting => 8,
    }
}

pub fn text(kind: Kind, details: &Details) -> String {
    match kind {
        Kind::Networks => {
            let places = details.places.unwrap_or(0);
            let word = plural_ru(u64::from(places), "сеть", "сети", "сетей");
            match details.limit.unwrap_or(0) {
                1 => format!("{places} {word} одновременно, а устройство в тарифе одно"),
                limit => format!("{places} {word} одновременно, а устройств в тарифе {limit}"),
            }
        }
        Kind::Countries => "Разные страны в одно время".to_string(),
        Kind::Device => {
            let clients = details.clients.unwrap_or(0);
            let word = plural_ru(u64::from(clients), "клиента", "клиентов", "клиентов");
            match details
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            {
                Some(model) => {
                    format!("Устройство {model} есть ещё у {clients} {word}: совпали HWID и IP")
                }
                None => {
                    format!("Одно из устройств есть ещё у {clients} {word}: совпали HWID и IP")
                }
            }
        }
        Kind::Travel => match details.minutes {
            Some(minutes) => format!("Другая страна через {minutes} мин"),
            None => "Другая страна слишком быстро".to_string(),
        },
        Kind::Hosting => "Бывает в сети через хостинг или другой VPN".to_string(),
    }
}

pub fn headline(reasons: &[Reason]) -> Option<&Reason> {
    reasons
        .iter()
        .find(|reason| reason.kind == Kind::Networks.as_str())
        .or_else(|| reasons.first())
}

fn ordinal(day: usize) -> String {
    const WORDS: [&str; 13] = [
        "третий",
        "четвёртый",
        "пятый",
        "шестой",
        "седьмой",
        "восьмой",
        "девятый",
        "десятый",
        "одиннадцатый",
        "двенадцатый",
        "тринадцатый",
        "четырнадцатый",
        "пятнадцатый",
    ];
    day.checked_sub(3)
        .and_then(|at| WORDS.get(at))
        .map_or_else(|| format!("{day}-й"), |word| (*word).to_string())
}

fn combined(points: impl Iterator<Item = i32>) -> i32 {
    const WHOLE: i64 = 100_000_000;
    let rest = points.fold(WHOLE, |rest, p| {
        rest * (100 - i64::from(p.clamp(0, 100))) / 100
    });
    i32::try_from((WHOLE - rest + WHOLE / 200) * 100 / WHOLE).unwrap_or(100)
}

pub fn assess(
    episodes: &[Episode],
    now: DateTime<Utc>,
    current_after: DateTime<Utc>,
    offset: FixedOffset,
) -> Assessment {
    let from = now - Duration::days(SCORE_DAYS);
    let mut best: BTreeMap<Kind, Details> = BTreeMap::new();
    let mut days = BTreeSet::new();
    let mut times: BTreeMap<Kind, i32> = BTreeMap::new();
    let mut out = Assessment::default();
    let earliest = |kept: Option<DateTime<Utc>>, at: DateTime<Utc>| {
        Some(kept.map_or(at, |kept: DateTime<Utc>| kept.min(at)))
    };
    for episode in episodes {
        out.first_at = earliest(out.first_at, episode.started_at);
        out.last_at = out.last_at.max(Some(episode.ended_at));
        if matches!(
            episode.kind,
            Kind::Networks | Kind::Countries | Kind::Travel
        ) {
            *times.entry(episode.kind).or_default() += 1;
        }
        if episode.kind.lasts() && episode.ended_at >= current_after {
            out.current_since = earliest(out.current_since, episode.started_at);
        }
        let fresh = if episode.kind == Kind::Device {
            now - Duration::hours(DEVICE_MERGE_HOURS)
        } else {
            from
        };
        if episode.ended_at < fresh {
            continue;
        }
        if episode.strong() {
            let mut day = episode
                .started_at
                .max(from)
                .with_timezone(&offset)
                .date_naive();
            let last = episode.ended_at.with_timezone(&offset).date_naive();
            while day <= last {
                days.insert(day);
                let Some(next) = day.succ_opt() else { break };
                day = next;
            }
        }
        best.entry(episode.kind)
            .and_modify(|details| {
                *details = details
                    .clone()
                    .stronger(episode.kind, episode.details.clone());
            })
            .or_insert_with(|| episode.details.clone());
    }
    let mut reasons: Vec<Reason> = best
        .iter()
        .map(|(kind, details)| Reason {
            kind: kind.as_str().to_string(),
            points: points(*kind, details),
            text: text(*kind, details),
            details: details.clone(),
        })
        .filter(|reason| reason.points > 0)
        .collect();
    if reasons
        .iter()
        .all(|reason| reason.kind == Kind::Hosting.as_str())
    {
        reasons.clear();
    }
    if days.len() >= REPEAT_DAYS && !reasons.is_empty() {
        reasons.push(Reason {
            kind: REPEATS.to_string(),
            points: 30,
            text: format!("Повторяется {} день", ordinal(days.len())),
            details: Details::default(),
        });
    }
    reasons.sort_by_key(|reason| std::cmp::Reverse(reason.points));
    out.score = combined(reasons.iter().map(|reason| reason.points));
    out.reasons = reasons;
    out.times = times.into_values().max().unwrap_or(0);
    out
}

pub fn best_score(
    episodes: &[Episode],
    from: DateTime<Utc>,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> i32 {
    best_score_when(episodes, |_| true, from, now, offset)
}

pub fn best_score_when(
    episodes: &[Episode],
    counted: impl Fn(&Episode) -> bool,
    from: DateTime<Utc>,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> i32 {
    let mut days: BTreeMap<NaiveDate, DateTime<Utc>> = BTreeMap::new();
    for episode in episodes.iter().filter(|e| e.ended_at >= from && counted(e)) {
        let at = episode.ended_at.min(now);
        days.entry(at.with_timezone(&offset).date_naive())
            .and_modify(|kept| *kept = (*kept).max(at))
            .or_insert(at);
    }
    days.into_values()
        .map(|at| {
            let known: Vec<Episode> = episodes
                .iter()
                .filter(|x| x.started_at <= at)
                .map(|x| Episode {
                    ended_at: x.ended_at.min(at),
                    ..x.clone()
                })
                .collect();
            assess(&known, at, at, offset).score
        })
        .max()
        .unwrap_or(0)
}
