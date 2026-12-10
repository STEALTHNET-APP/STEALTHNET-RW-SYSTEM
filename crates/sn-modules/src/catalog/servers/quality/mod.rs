pub mod measure;
pub mod operators;
pub mod routes;
pub mod store;

use crate::catalog::config_flag;
use crate::context::{ModuleContext, ReachNode};
use crate::error::ModuleError;
use crate::ip_networks::NetworkKind;
use crate::module::ModuleConfig;
use chrono::{DateTime, Duration, DurationRound, Timelike, Utc};
use measure::{Batch, Sum};
use operators::{Network, OTHER_ASN};
use serde::Deserialize;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, PoisonError};
use store::Window;
use uuid::Uuid;

pub const FLAG: &str = "quality";
pub const PORTS_MOST: usize = 16;
const NETWORKS_MOST: usize = 40;
const AIM_MINUTES: i64 = 5;
const USUAL_DAYS: i64 = 13;

pub fn on(config: &ModuleConfig) -> bool {
    config_flag(config, FLAG).unwrap_or(false)
}

pub fn field() -> SettingField {
    SettingField::flag(
        FLAG,
        "Качество связи",
        "Показывать, с\u{a0}какой скоростью и\u{a0}потерями клиенты каждого оператора связи работают с\u{a0}вашими серверами. Агент смотрит открытые подключения к\u{a0}портам VPN и\u{a0}отправляет только подсети клиентов, без последних цифр адреса. Панель хранит не\u{a0}подсети, а\u{a0}операторов, две недели. Упомяните это в\u{a0}своей политике конфиденциальности.",
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    #[default]
    Hours,
    Day,
    Week,
}

fn hour_of(now: DateTime<Utc>) -> DateTime<Utc> {
    now.duration_trunc(Duration::hours(1)).unwrap_or(now)
}

impl Span {
    pub fn window(self, now: DateTime<Utc>) -> Window {
        let hour = hour_of(now);
        let (back, usual_days) = match self {
            Span::Hours => (2, USUAL_DAYS),
            Span::Day => (23, USUAL_DAYS),
            Span::Week => (7 * 24 - 1, 7),
        };
        let from = hour - Duration::hours(back);
        Window {
            from,
            usual_from: from - Duration::days(usual_days),
            hours: (self == Span::Hours).then(|| {
                (0..=back)
                    .map(|n| (from + Duration::hours(n)).hour() as i32)
                    .collect()
            }),
        }
    }

    pub fn slots(self) -> usize {
        match self {
            Span::Hours | Span::Day => 24,
            Span::Week => 7 * 24,
        }
    }

    pub fn chart_from(self, now: DateTime<Utc>) -> DateTime<Utc> {
        let back = i64::try_from(self.slots()).unwrap_or(1) - 1;
        hour_of(now) - Duration::hours(back)
    }
}

fn gathered(batch: &Batch, found: Vec<crate::IpNetwork>) -> (Vec<(i64, Sum)>, Vec<Network>) {
    if found.iter().all(|network| network.asn.is_none()) {
        return Default::default();
    }
    let mut sums: BTreeMap<i64, Sum> = BTreeMap::new();
    let mut networks: BTreeMap<i64, Network> = BTreeMap::new();
    for (row, network) in batch.rows.iter().zip(found) {
        if network.kind == NetworkKind::Private {
            continue;
        }
        let asn = network.asn.map_or(OTHER_ASN, i64::from);
        sums.entry(asn).or_default().add(&row.sum);
        if asn != OTHER_ASN {
            networks.entry(asn).or_insert(Network {
                asn,
                name: network.name,
                kind: network.kind,
            });
        }
    }
    let mut ranked: Vec<(i64, i64)> = sums
        .iter()
        .filter(|(asn, _)| **asn != OTHER_ASN)
        .map(|(asn, sum)| (sum.people, *asn))
        .collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    for (_, asn) in ranked.into_iter().skip(NETWORKS_MOST) {
        networks.remove(&asn);
        if let Some(sum) = sums.remove(&asn) {
            sums.entry(OTHER_ASN).or_default().add(&sum);
        }
    }
    (sums.into_iter().collect(), networks.into_values().collect())
}

pub async fn accept(ctx: &ModuleContext, server: i64, batch: &Batch) -> Result<(), ModuleError> {
    let ips: Vec<_> = batch.rows.iter().map(|row| row.net).collect();
    let found = if ips.is_empty() {
        Vec::new()
    } else {
        ctx.core.ip_networks(&ips).await?
    };
    let (sums, networks) = gathered(batch, found);
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    store::name(&mut tx, &networks).await?;
    store::keep(&mut tx, server, now, &sums).await?;
    store::saw(&mut tx, server, batch.failed, now).await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Default)]
pub struct Aim(Mutex<Option<DateTime<Utc>>>);

impl Aim {
    fn due(&self, on: bool, now: DateTime<Utc>) -> bool {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !on {
            *slot = None;
            return false;
        }
        if slot.is_some_and(|at| now >= at && now - at < Duration::minutes(AIM_MINUTES)) {
            return false;
        }
        *slot = Some(now);
        true
    }
}

fn ports(node: ReachNode) -> (Uuid, Vec<u16>) {
    let mut ports: Vec<u16> = node.targets.iter().map(|target| target.port).collect();
    ports.sort_unstable();
    ports.dedup();
    ports.truncate(PORTS_MOST);
    (node.uuid, ports)
}

pub async fn aim(ctx: &ModuleContext, aim: &Aim) -> Result<(), ModuleError> {
    let now = ctx.core.now();
    if !aim.due(on(&ctx.core.module_config(ModuleId::Servers)), now) {
        return Ok(());
    }
    match ctx.core.reach_nodes().await {
        Ok(nodes) => {
            let found: HashMap<Uuid, Vec<u16>> = nodes.into_iter().map(ports).collect();
            let mut tx = ctx.store.begin().await?;
            store::set_nodes(&mut tx, &found).await?;
            tx.commit().await?;
        }
        Err(err) => tracing::warn!(error = %err, "порты нод для замеров связи не прочитались"),
    }
    if let Err(err) = ctx.core.refresh_ip_book().await {
        tracing::warn!(error = %err, "справочник сетей не обновился");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IpNetwork;
    use chrono::TimeZone;
    use measure::Row;

    fn row(net: &str, people: i64) -> Row {
        Row {
            net: net.parse().unwrap(),
            sum: Sum {
                people,
                active: people * 10,
                ..Sum::default()
            },
        }
    }

    fn network(asn: u32, kind: NetworkKind) -> IpNetwork {
        IpNetwork {
            asn: Some(asn),
            name: Some(format!("Сеть {asn}")),
            country: Some("RU".into()),
            kind,
        }
    }

    #[test]
    fn окна_сравнения() {
        let now = Utc.with_ymd_and_hms(2026, 12, 10, 1, 40, 0).unwrap();
        let at = |day, hour| Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap();
        let hours = Span::Hours.window(now);
        assert_eq!(hours.from, at(9, 23));
        assert_eq!(hours.hours, Some(vec![23, 0, 1]));
        assert_eq!(hours.usual_from, at(9, 23) - Duration::days(13));
        let day = Span::Day.window(now);
        assert_eq!((day.from, day.hours), (at(9, 2), None));
        let week = Span::Week.window(now);
        assert_eq!(week.from, at(3, 2));
        assert_eq!(week.usual_from, at(3, 2) - Duration::days(7));
        assert_eq!(Span::Hours.chart_from(now), at(9, 2));
        assert_eq!(Span::Week.chart_from(now), at(3, 2));
        for span in [Span::Hours, Span::Day, Span::Week] {
            let oldest = now - span.window(now).usual_from;
            assert!(oldest <= Duration::days(store::KEEP_DAYS + 1), "{span:?}");
        }
    }

    #[test]
    fn сети_складываются_по_оператору_а_лишние_в_прочие() {
        let rows: Vec<Row> = (0..60u8)
            .map(|n| row(&format!("203.0.{n}.0"), i64::from(60 - n)))
            .chain([row("198.51.100.0", 7), row("192.0.2.0", 3)])
            .collect();
        let mut found: Vec<IpNetwork> = (0..60u32)
            .map(|n| network(64_500 + n, NetworkKind::Home))
            .collect();
        found.push(network(64_500, NetworkKind::Home));
        found.push(IpNetwork::default());
        let batch = Batch {
            failed: false,
            rows,
        };
        let (sums, networks) = gathered(&batch, found);
        assert_eq!(networks.len(), NETWORKS_MOST);
        assert_eq!(sums.len(), NETWORKS_MOST + 1);
        let of = |asn| sums.iter().find(|(a, _)| *a == asn).unwrap().1.people;
        assert_eq!(of(64_500), 67);
        assert_eq!(of(OTHER_ASN), (1..=20).sum::<i64>() + 3);
        let people: i64 = sums.iter().map(|(_, sum)| sum.people).sum();
        assert_eq!(people, batch.rows.iter().map(|r| r.sum.people).sum::<i64>());
    }

    #[test]
    fn без_справочника_ничего_не_копится() {
        let batch = Batch {
            failed: false,
            rows: vec![row("203.0.113.0", 5)],
        };
        let (sums, networks) = gathered(&batch, vec![IpNetwork::default()]);
        assert!(sums.is_empty() && networks.is_empty());
        let (sums, _) = gathered(
            &batch,
            vec![IpNetwork {
                kind: NetworkKind::Private,
                ..network(64_500, NetworkKind::Private)
            }],
        );
        assert!(sums.is_empty());
    }

    #[test]
    fn порты_нод_перечитываются_раз_в_пять_минут() {
        let aim = Aim::default();
        let now = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
        let later = |minutes| now + Duration::minutes(minutes);
        assert!(!aim.due(false, now));
        assert!(aim.due(true, now));
        assert!(!aim.due(true, later(4)));
        assert!(aim.due(true, later(5)));
        assert!(!aim.due(false, later(6)));
        assert!(aim.due(true, later(7)));
    }
}
