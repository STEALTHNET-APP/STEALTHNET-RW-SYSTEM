use crate::machine::{Counters, Cpu, Link, Trouble};

const TICK_SHORTEST: f64 = 0.2;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rates {
    pub seconds: f64,
    pub cpu: Option<f64>,
    pub cpu_peak: Option<f64>,
    pub steal: Option<f64>,
    pub rx: f64,
    pub tx: f64,
    pub rx_peak: f64,
    pub tx_peak: f64,
    pub packets: f64,
    pub packets_peak: f64,
    pub lost: f64,
    pub cookies: f64,
    pub queue: f64,
}

#[derive(Debug, Clone, Default)]
struct Sum {
    seconds: f64,
    cpu: Cpu,
    cpu_peak: f64,
    link: Link,
    rx_peak: f64,
    tx_peak: f64,
    packets_peak: f64,
}

#[derive(Debug, Clone)]
pub struct Meter {
    last: Counters,
    trouble: Trouble,
    sum: Sum,
}

fn share(part: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| part as f64 * 100.0 / total as f64)
}

fn cpu_growth(before: Option<Cpu>, after: Option<Cpu>) -> Cpu {
    match (before, after) {
        (Some(a), Some(b)) => Cpu {
            busy: b.busy.saturating_sub(a.busy),
            steal: b.steal.saturating_sub(a.steal),
            total: b.total.saturating_sub(a.total),
        },
        _ => Cpu::default(),
    }
}

fn link_growth(before: &Counters, after: &Counters) -> Link {
    let mut sum = Link::default();
    for (name, b) in &after.links {
        let Some(a) = before.links.get(name) else {
            continue;
        };
        sum.rx += b.rx.saturating_sub(a.rx);
        sum.tx += b.tx.saturating_sub(a.tx);
        sum.packets += b.packets.saturating_sub(a.packets);
        sum.lost += b.lost.saturating_sub(a.lost);
    }
    sum
}

impl Meter {
    pub fn new(counters: Counters, trouble: Trouble) -> Self {
        Meter {
            last: counters,
            trouble,
            sum: Sum::default(),
        }
    }

    pub fn tick(&mut self, counters: Counters, seconds: f64) {
        if seconds < TICK_SHORTEST {
            return;
        }
        let cpu = cpu_growth(self.last.cpu, counters.cpu);
        let link = link_growth(&self.last, &counters);
        self.last = counters;
        let sum = &mut self.sum;
        sum.seconds += seconds;
        sum.cpu.busy += cpu.busy;
        sum.cpu.steal += cpu.steal;
        sum.cpu.total += cpu.total;
        sum.link.rx += link.rx;
        sum.link.tx += link.tx;
        sum.link.packets += link.packets;
        sum.link.lost += link.lost;
        sum.cpu_peak = sum.cpu_peak.max(share(cpu.busy, cpu.total).unwrap_or(0.0));
        sum.rx_peak = sum.rx_peak.max(link.rx as f64 / seconds);
        sum.tx_peak = sum.tx_peak.max(link.tx as f64 / seconds);
        sum.packets_peak = sum.packets_peak.max(link.packets as f64 / seconds);
    }

    pub fn take(&mut self, trouble: Trouble) -> Option<Rates> {
        let sum = std::mem::take(&mut self.sum);
        let before = std::mem::replace(&mut self.trouble, trouble);
        if sum.seconds <= 0.0 {
            return None;
        }
        let rate = |n: u64| n as f64 / sum.seconds;
        let cpu = share(sum.cpu.busy, sum.cpu.total);
        Some(Rates {
            seconds: sum.seconds,
            cpu,
            cpu_peak: cpu.map(|_| sum.cpu_peak),
            steal: share(sum.cpu.steal, sum.cpu.total),
            rx: rate(sum.link.rx),
            tx: rate(sum.link.tx),
            rx_peak: sum.rx_peak,
            tx_peak: sum.tx_peak,
            packets: rate(sum.link.packets),
            packets_peak: sum.packets_peak,
            lost: rate(sum.link.lost),
            cookies: rate(trouble.cookies.saturating_sub(before.cookies)),
            queue: rate(trouble.queue.saturating_sub(before.queue)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn counters(busy: u64, steal: u64, total: u64, links: &[(&str, u64, u64, u64)]) -> Counters {
        Counters {
            cpu: Some(Cpu { busy, steal, total }),
            links: links
                .iter()
                .map(|(name, rx, tx, packets)| {
                    (
                        name.to_string(),
                        Link {
                            rx: *rx,
                            tx: *tx,
                            packets: *packets,
                            lost: packets / 100,
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn среднее_за_окно_и_пик_за_секунду() {
        let mut meter = Meter::new(
            counters(0, 0, 0, &[("eth0", 0, 0, 0)]),
            Trouble {
                cookies: 5,
                queue: 1,
            },
        );
        meter.tick(counters(10, 0, 100, &[("eth0", 100, 10, 100)]), 1.0);
        meter.tick(counters(90, 10, 200, &[("eth0", 1000, 30, 400)]), 1.0);
        let rates = meter
            .take(Trouble {
                cookies: 25,
                queue: 3,
            })
            .unwrap();
        assert_eq!(rates.seconds, 2.0);
        assert_eq!(rates.cpu, Some(45.0));
        assert_eq!(rates.cpu_peak, Some(80.0));
        assert_eq!(rates.steal, Some(5.0));
        assert_eq!(rates.rx, 500.0);
        assert_eq!(rates.rx_peak, 900.0);
        assert_eq!(rates.tx, 15.0);
        assert_eq!(rates.packets, 200.0);
        assert_eq!(rates.packets_peak, 300.0);
        assert_eq!(rates.lost, 2.0);
        assert_eq!(rates.cookies, 10.0);
        assert_eq!(rates.queue, 1.0);
    }

    #[test]
    fn каждое_окно_начинается_с_нуля() {
        let mut meter = Meter::new(counters(0, 0, 0, &[("eth0", 0, 0, 0)]), Trouble::default());
        meter.tick(counters(50, 0, 100, &[("eth0", 900, 0, 0)]), 1.0);
        assert_eq!(meter.take(Trouble::default()).unwrap().rx_peak, 900.0);
        assert!(meter.take(Trouble::default()).is_none());
        meter.tick(counters(60, 0, 200, &[("eth0", 910, 0, 0)]), 1.0);
        let rates = meter.take(Trouble::default()).unwrap();
        assert_eq!(rates.rx_peak, 10.0);
        assert_eq!(rates.cpu, Some(10.0));
    }

    #[test]
    fn новая_карта_и_сброс_счётчика_не_дают_ложного_всплеска() {
        let mut meter = Meter::new(
            counters(0, 0, 0, &[("eth0", 5_000_000, 0, 0)]),
            Trouble {
                cookies: 900,
                queue: 900,
            },
        );
        meter.tick(
            counters(0, 0, 0, &[("eth0", 10, 0, 0), ("eth1", 7_000_000, 0, 0)]),
            1.0,
        );
        meter.tick(
            counters(0, 0, 0, &[("eth0", 20, 0, 0), ("eth1", 7_000_005, 0, 0)]),
            1.0,
        );
        let rates = meter.take(Trouble::default()).unwrap();
        assert_eq!(rates.rx_peak, 15.0);
        assert_eq!(rates.cpu, None);
        assert_eq!(rates.cpu_peak, None);
        assert_eq!(rates.cookies, 0.0);
        assert_eq!(rates.queue, 0.0);
    }

    #[test]
    fn слишком_короткий_шаг_не_считается() {
        let mut meter = Meter::new(counters(0, 0, 0, &[("eth0", 0, 0, 0)]), Trouble::default());
        meter.tick(counters(0, 0, 0, &[("eth0", 100, 0, 0)]), 0.001);
        assert!(meter.take(Trouble::default()).is_none());
    }
}
