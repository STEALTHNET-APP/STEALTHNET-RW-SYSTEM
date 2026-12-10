use crate::VERSION;
use crate::json::Object;
use crate::machine::{About, Level};
use crate::meter::Rates;

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub about: About,
    pub level: Level,
    pub rates: Rates,
}

fn rounded(value: f64) -> Option<u64> {
    (value.is_finite() && value >= 0.0).then(|| value.round() as u64)
}

impl Report {
    pub fn json(&self) -> String {
        let Report {
            about,
            level,
            rates,
        } = self;
        Object::default()
            .text("agent", Some(VERSION))
            .text("os", about.os.as_deref())
            .text("kernel", about.kernel.as_deref())
            .text("arch", Some(std::env::consts::ARCH))
            .whole("cores", about.cores)
            .whole("uptime", level.uptime)
            .whole("seconds", rounded(rates.seconds))
            .number("cpu", rates.cpu)
            .number("cpu_peak", rates.cpu_peak)
            .number("steal", rates.steal)
            .whole("mem_used", level.memory.map(|v| v.used))
            .whole("mem_total", level.memory.map(|v| v.total))
            .whole("disk_used", level.disk.map(|v| v.used))
            .whole("disk_total", level.disk.map(|v| v.total))
            .whole("rx", rounded(rates.rx))
            .whole("tx", rounded(rates.tx))
            .whole("rx_peak", rounded(rates.rx_peak))
            .whole("tx_peak", rounded(rates.tx_peak))
            .whole("packets", rounded(rates.packets))
            .whole("packets_peak", rounded(rates.packets_peak))
            .number("lost", Some(rates.lost))
            .number("cookies", Some(rates.cookies))
            .number("queue", Some(rates.queue))
            .whole("tcp", level.tcp)
            .whole("conntrack", level.conntrack)
            .whole("conntrack_max", level.conntrack_max)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Volume;

    #[test]
    fn отчёт_без_имени_сервера_и_адресов() {
        let report = Report {
            about: About {
                os: Some("Debian GNU/Linux 12".into()),
                kernel: Some("6.1.0-28-amd64".into()),
                cores: Some(2),
            },
            level: Level {
                uptime: Some(60),
                memory: Some(Volume { used: 1, total: 2 }),
                disk: Some(Volume { used: 3, total: 4 }),
                tcp: Some(5),
                conntrack: None,
                conntrack_max: None,
            },
            rates: Rates {
                seconds: 59.6,
                cpu: Some(1.25),
                rx: 10.4,
                ..Rates::default()
            },
        };
        let arch = std::env::consts::ARCH;
        assert_eq!(
            report.json(),
            format!(
                "{{\"agent\":\"{VERSION}\",\"os\":\"Debian GNU/Linux 12\",\"kernel\":\"6.1.0-28-amd64\",\"arch\":\"{arch}\",\"cores\":2,\"uptime\":60,\"seconds\":60,\"cpu\":1.2,\"mem_used\":1,\"mem_total\":2,\"disk_used\":3,\"disk_total\":4,\"rx\":10,\"tx\":0,\"rx_peak\":0,\"tx_peak\":0,\"packets\":0,\"packets_peak\":0,\"lost\":0.0,\"cookies\":0.0,\"queue\":0.0,\"tcp\":5}}"
            )
        );
    }
}
