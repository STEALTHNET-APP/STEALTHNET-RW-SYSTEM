use super::measure::{Metrics, Sum, Verdict, judge};
use crate::ip_networks::NetworkKind;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

pub const COLUMNS_MOST: usize = 9;
pub const OTHER_ASN: i64 = 0;
const OTHER: &str = "other";
const RELAY: &str = "relay";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub asn: i64,
    pub name: Option<String>,
    pub kind: NetworkKind,
}

#[derive(Debug, Clone, Copy, PartialEq, sqlx::FromRow)]
pub struct Slice {
    pub server_id: i64,
    pub asn: i64,
    pub fresh: bool,
    pub days: i64,
    #[sqlx(flatten)]
    pub sum: Sum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatorKind {
    Mobile,
    Home,
    Relay,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operator {
    pub key: String,
    pub name: String,
    pub kind: OperatorKind,
    pub merged: usize,
    #[serde(skip)]
    pub networks: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cell {
    pub people: i64,
    pub now: Metrics,
    pub usual: Option<Metrics>,
    pub worse: Vec<Verdict>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Pair {
    now: Sum,
    usual: Sum,
    days: i64,
}

impl Pair {
    fn add(&mut self, slice: &Slice) {
        if slice.fresh {
            self.now.add(&slice.sum);
        } else {
            self.usual.add(&slice.sum);
            self.days = self.days.max(slice.days);
        }
    }

    fn cell(&self) -> Option<Cell> {
        if !self.now.shown() {
            return None;
        }
        let now = Metrics::of(&self.now);
        let usual = self
            .usual
            .usual(self.days)
            .then(|| Metrics::of(&self.usual));
        Some(Cell {
            people: self.now.people,
            now,
            worse: usual
                .as_ref()
                .map(|usual| judge(&now, usual))
                .unwrap_or_default(),
            usual,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub operators: Vec<Operator>,
    pub cells: HashMap<i64, Vec<Option<Cell>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Group {
    Named(String),
    Relay,
    Other,
}

fn group(network: Option<&Network>) -> Group {
    match network {
        Some(Network {
            kind: NetworkKind::Hosting | NetworkKind::Cdn,
            ..
        }) => Group::Relay,
        Some(Network {
            name: Some(name), ..
        }) if !name.is_empty() => Group::Named(name.clone()),
        _ => Group::Other,
    }
}

fn pairs(slices: &[Slice], place: &HashMap<i64, Group>) -> BTreeMap<Group, BTreeMap<i64, Pair>> {
    let mut out: BTreeMap<Group, BTreeMap<i64, Pair>> = BTreeMap::new();
    for slice in slices {
        let group = place.get(&slice.asn).cloned().unwrap_or(Group::Other);
        out.entry(group)
            .or_default()
            .entry(slice.server_id)
            .or_default()
            .add(slice);
    }
    out
}

fn weight(servers: &BTreeMap<i64, Pair>) -> i64 {
    servers
        .values()
        .map(|pair| pair.now.active + pair.usual.active)
        .sum()
}

pub fn members(key: &str, networks: &HashMap<i64, Network>) -> Option<Vec<i64>> {
    let wanted = if key == RELAY {
        Group::Relay
    } else {
        let asn: i64 = key.parse().ok()?;
        group(networks.get(&asn))
    };
    (wanted != Group::Other).then(|| {
        let mut list: Vec<i64> = networks
            .values()
            .filter(|network| group(Some(network)) == wanted)
            .map(|network| network.asn)
            .collect();
        list.sort_unstable();
        list
    })
}

pub fn table(slices: &[Slice], networks: &HashMap<i64, Network>) -> Table {
    let mut place: HashMap<i64, Group> = slices
        .iter()
        .map(|slice| (slice.asn, group(networks.get(&slice.asn))))
        .collect();
    let found = pairs(slices, &place);
    let mut ranked: Vec<(&Group, i64)> = found
        .iter()
        .filter(|(group, servers)| {
            matches!(group, Group::Named(_)) && servers.values().any(|pair| pair.cell().is_some())
        })
        .map(|(group, servers)| (group, weight(servers)))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let columns: Vec<Group> = ranked
        .into_iter()
        .take(COLUMNS_MOST)
        .map(|(group, _)| group.clone())
        .collect();
    let chosen: HashSet<&Group> = columns.iter().collect();
    let mut merged: HashSet<Group> = HashSet::new();
    for group in place.values_mut() {
        if matches!(group, Group::Named(_)) && !chosen.contains(group) {
            merged.insert(std::mem::replace(group, Group::Other));
        }
    }
    let found = pairs(slices, &place);

    let mut out = Table::default();
    let servers: HashSet<i64> = slices.iter().map(|slice| slice.server_id).collect();
    for id in &servers {
        out.cells.insert(*id, Vec::new());
    }
    for group in columns.into_iter().chain([Group::Relay, Group::Other]) {
        let Some(of) = found.get(&group) else {
            continue;
        };
        if !of.values().any(|pair| pair.cell().is_some()) {
            continue;
        }
        let mut members: Vec<(i64, i64)> = place
            .iter()
            .filter(|(_, g)| **g == group)
            .map(|(asn, _)| {
                let active = slices
                    .iter()
                    .filter(|slice| slice.asn == *asn)
                    .map(|slice| slice.sum.active)
                    .sum();
                (*asn, active)
            })
            .collect();
        members.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let main = members.first().and_then(|(asn, _)| networks.get(asn));
        let mut list: Vec<i64> = members.iter().map(|(asn, _)| *asn).collect();
        list.sort_unstable();
        out.operators.push(match &group {
            Group::Named(name) => Operator {
                key: list.first().map(i64::to_string).unwrap_or_default(),
                name: name.clone(),
                kind: match main.map(|network| network.kind) {
                    Some(NetworkKind::Mobile) => OperatorKind::Mobile,
                    _ => OperatorKind::Home,
                },
                merged: 0,
                networks: list,
            },
            Group::Relay => Operator {
                key: RELAY.to_string(),
                name: "Мосты и CDN".to_string(),
                kind: OperatorKind::Relay,
                merged: 0,
                networks: list,
            },
            Group::Other => Operator {
                key: OTHER.to_string(),
                name: "Остальные".to_string(),
                kind: OperatorKind::Other,
                merged: merged.len(),
                networks: list,
            },
        });
        for (id, cells) in &mut out.cells {
            cells.push(of.get(id).and_then(Pair::cell));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::measure::{Level, Reason};
    use super::*;

    fn sum(active: i64, mbit: f64) -> Sum {
        let speed = ((mbit * 125_000.0).ln() * 1000.0).round() as i64;
        Sum {
            people: 20,
            active,
            sent: active * 100,
            lost: active / 2,
            speeds: active,
            speed: speed * active,
            delays: active,
            delay: 11_000 * active,
            passed: active,
            stuck: 0,
        }
    }

    fn slice(server_id: i64, asn: i64, fresh: bool, active: i64, mbit: f64) -> Slice {
        Slice {
            server_id,
            asn,
            fresh,
            days: if fresh { 1 } else { 5 },
            sum: sum(active, mbit),
        }
    }

    fn net(asn: i64, name: &str, kind: NetworkKind) -> (i64, Network) {
        (
            asn,
            Network {
                asn,
                name: Some(name.to_string()),
                kind,
            },
        )
    }

    fn names(table: &Table) -> Vec<&str> {
        table.operators.iter().map(|o| o.name.as_str()).collect()
    }

    #[test]
    fn сети_одного_оператора_складываются() {
        let networks = HashMap::from([
            net(64_500, "Первый", NetworkKind::Mobile),
            net(64_501, "Первый", NetworkKind::Home),
            net(64_502, "Второй", NetworkKind::Home),
        ]);
        let table = table(
            &[
                slice(1, 64_500, true, 400, 20.0),
                slice(1, 64_501, true, 100, 20.0),
                slice(1, 64_502, true, 90, 50.0),
                slice(2, 64_502, true, 90, 70.0),
            ],
            &networks,
        );
        assert_eq!(names(&table), ["Первый", "Второй"]);
        assert_eq!(table.operators[0].networks, [64_500, 64_501]);
        assert_eq!(table.operators[0].key, "64500");
        assert_eq!(table.operators[0].kind, OperatorKind::Mobile);
        assert_eq!(table.operators[1].kind, OperatorKind::Home);
        assert_eq!(table.cells[&1][0].as_ref().unwrap().people, 40);
        assert_eq!(table.cells[&2][0], None);
        assert!(table.cells[&2][1].as_ref().unwrap().now.speed.unwrap() > 69.0);
    }

    #[test]
    fn сети_оператора_находятся_по_ключу_столбца() {
        let networks = HashMap::from([
            net(64_500, "Первый", NetworkKind::Mobile),
            net(64_501, "Первый", NetworkKind::Home),
            net(64_502, "Второй", NetworkKind::Home),
            net(64_600, "Первый", NetworkKind::Hosting),
            net(64_601, "Сеть доставки", NetworkKind::Cdn),
        ]);
        assert_eq!(members("64501", &networks), Some(vec![64_500, 64_501]));
        assert_eq!(members("64502", &networks), Some(vec![64_502]));
        assert_eq!(members(RELAY, &networks), Some(vec![64_600, 64_601]));
        for unknown in [OTHER, "", "64999", "нет", "-1"] {
            assert_eq!(members(unknown, &networks), None, "{unknown}");
        }
    }

    #[test]
    fn хуже_обычного_видно_только_с_историей() {
        let networks = HashMap::from([net(64_500, "Первый", NetworkKind::Mobile)]);
        let now = slice(1, 64_500, true, 400, 3.0);
        let without = table(&[now], &networks);
        let cell = without.cells[&1][0].as_ref().unwrap();
        assert_eq!(cell.usual, None);
        assert_eq!(cell.worse, []);

        let short = Slice {
            days: 1,
            ..slice(1, 64_500, false, 4000, 24.0)
        };
        assert_eq!(
            table(&[now, short], &networks).cells[&1][0]
                .as_ref()
                .unwrap()
                .usual,
            None
        );

        let with = table(&[now, slice(1, 64_500, false, 4000, 24.0)], &networks);
        let cell = with.cells[&1][0].as_ref().unwrap();
        assert_eq!(
            cell.worse,
            [Verdict {
                level: Level::Bad,
                reason: Reason::Speed
            }]
        );
        assert!((cell.usual.unwrap().speed.unwrap() - 24.0).abs() < 0.1);
    }

    #[test]
    fn мало_данных_не_показывается_и_не_занимает_столбец() {
        let networks = HashMap::from([
            net(64_500, "Первый", NetworkKind::Mobile),
            net(64_501, "Малый", NetworkKind::Home),
        ]);
        let found = table(
            &[
                slice(1, 64_500, true, 400, 20.0),
                slice(1, 64_501, true, 20, 20.0),
                slice(2, 64_500, true, 5, 20.0),
                slice(2, 64_501, true, 20, 20.0),
            ],
            &networks,
        );
        assert_eq!(names(&found), ["Первый"]);
        assert_eq!(found.cells[&2], vec![None]);
        assert_eq!(table(&[], &networks), Table::default());
    }

    #[test]
    fn лишние_и_неизвестные_в_остальных_а_хостинги_отдельно() {
        let mut networks: HashMap<i64, Network> = (0..20)
            .map(|n| net(64_500 + n, &format!("Оператор {n:02}"), NetworkKind::Home))
            .collect();
        networks.extend([
            net(64_600, "Хостер", NetworkKind::Hosting),
            net(64_601, "Сеть доставки", NetworkKind::Cdn),
        ]);
        let mut slices: Vec<Slice> = (0..20)
            .map(|n| slice(1, 64_500 + n, true, 500 - n * 10, 20.0))
            .collect();
        slices.extend([
            slice(1, 64_600, true, 100, 20.0),
            slice(1, 64_601, true, 100, 20.0),
            slice(1, OTHER_ASN, true, 100, 20.0),
            slice(1, 64_999, true, 100, 20.0),
        ]);
        let table = table(&slices, &networks);
        assert_eq!(table.operators.len(), COLUMNS_MOST + 2);
        assert_eq!(table.operators[0].name, "Оператор 00");
        let relay = &table.operators[COLUMNS_MOST];
        assert_eq!(relay.kind, OperatorKind::Relay);
        assert_eq!(relay.networks, [64_600, 64_601]);
        let other = &table.operators[COLUMNS_MOST + 1];
        assert_eq!((other.kind, other.merged), (OperatorKind::Other, 11));
        assert_eq!(other.networks.len(), 13);
        assert!(table.cells[&1].iter().all(Option::is_some));
    }
}
