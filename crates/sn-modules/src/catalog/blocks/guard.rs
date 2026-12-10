use super::Settings;
use crate::catalog::web::address_network;
use crate::context::{OwnAddress, OwnPlace};
use crate::ip_networks::{plain, private};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Range {
    base: IpAddr,
    prefix: u8,
}

impl std::fmt::Debug for Range {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Range")
    }
}

const fn width(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

fn start(ip: IpAddr, prefix: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask))
        }
        IpAddr::V6(v6) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask))
        }
    }
}

impl Range {
    pub fn parse(raw: &str) -> Option<Range> {
        let (address, prefix) = match raw.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix.parse::<u8>().ok()?)),
            None => (raw.trim(), None),
        };
        let ip = plain(address.trim_matches(['[', ']']).parse().ok()?);
        let prefix = prefix.unwrap_or(width(ip));
        (prefix <= width(ip)).then(|| Range {
            base: start(ip, prefix),
            prefix,
        })
    }

    pub fn holds(&self, ip: IpAddr) -> bool {
        width(ip) == width(self.base) && start(ip, self.prefix) == self.base
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotAddress,
    Subnet,
    Private,
    Own(OwnPlace, String),
    Yours,
    Admin,
    Protected,
    Already,
}

impl Refusal {
    pub fn text(&self) -> String {
        let quoted = |name: &str| {
            if name.is_empty() {
                String::new()
            } else {
                format!(" «{name}»")
            }
        };
        match self {
            Refusal::NotAddress => "Впишите один IP-адрес, например 203.0.113.24".into(),
            Refusal::Subnet => "Панель блокирует только отдельные адреса. Подсеть можно закрыть в Remnawave плагином Ingress Filter".into(),
            Refusal::Private => "Это адрес частной или служебной сети: клиенты с него не подключаются".into(),
            Refusal::Own(OwnPlace::Node, name) => format!(
                "Это адрес вашей ноды{}: её блокировать нельзя",
                quoted(name)
            ),
            Refusal::Own(OwnPlace::Host, name) => format!(
                "Через этот адрес работает хост{}: его блокировать нельзя",
                quoted(name)
            ),
            Refusal::Own(OwnPlace::Panel, _) => {
                "Это адрес вашей панели: его блокировать нельзя".into()
            }
            Refusal::Own(OwnPlace::Subscription, _) => {
                "Это адрес страницы подписки: его блокировать нельзя".into()
            }
            Refusal::Own(OwnPlace::Remnawave, _) => {
                "Это адрес вашей Remnawave: ноды потеряют с ней связь".into()
            }
            Refusal::Yours => "Это ваш адрес: с него вы сейчас открыли панель".into(),
            Refusal::Admin => {
                "С этого адреса за последние 30 дней входил администратор панели".into()
            }
            Refusal::Protected => {
                "Адрес в списке «Не блокировать» в настройках модуля".into()
            }
            Refusal::Already => "Этот адрес уже заблокирован".into(),
        }
    }
}

pub fn parse(raw: &str) -> Result<IpAddr, Refusal> {
    let raw = raw.trim();
    let range = Range::parse(raw).ok_or(Refusal::NotAddress)?;
    if range.prefix != width(range.base) {
        return Err(Refusal::Subnet);
    }
    if private(range.base) {
        return Err(Refusal::Private);
    }
    Ok(range.base)
}

pub fn same_network(a: IpAddr, b: IpAddr) -> bool {
    address_network(a) == address_network(b)
}

pub fn refusal(
    ip: IpAddr,
    settings: &Settings,
    own: &[OwnAddress],
    yours: Option<IpAddr>,
) -> Option<Refusal> {
    if let Some(found) = own.iter().find(|own| plain(own.ip) == ip) {
        return Some(Refusal::Own(found.place, found.name.clone()));
    }
    if yours.is_some_and(|yours| same_network(yours, ip)) {
        return Some(Refusal::Yours);
    }
    if settings.protected.iter().any(|range| range.holds(ip)) {
        return Some(Refusal::Protected);
    }
    None
}
