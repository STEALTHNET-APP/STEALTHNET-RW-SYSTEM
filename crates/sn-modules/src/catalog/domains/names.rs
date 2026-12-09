use std::net::IpAddr;

pub const NAME_MAX: usize = 253;

const SECOND_LEVEL: [&str; 40] = [
    "co.uk", "org.uk", "me.uk", "ltd.uk", "plc.uk", "net.uk", "com.au", "net.au", "org.au",
    "co.nz", "net.nz", "org.nz", "co.jp", "ne.jp", "or.jp", "co.za", "com.br", "net.br", "com.cn",
    "net.cn", "org.cn", "com.tr", "com.ua", "net.ua", "org.ua", "in.ua", "kiev.ua", "pp.ua",
    "com.ru", "net.ru", "org.ru", "pp.ru", "msk.ru", "spb.ru", "com.kz", "co.il", "co.kr", "co.in",
    "com.sg", "com.hk",
];

fn valid(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= NAME_MAX
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_lowercase()))
}

pub fn domain(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_end_matches('.');
    if raw.is_empty()
        || raw.chars().count() > NAME_MAX
        || raw.contains(['/', ':', '@', '?', '#', ' ', '[', ']', '\\', '%'])
    {
        return None;
    }
    let url = reqwest::Url::parse(&format!("https://{raw}/")).ok()?;
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<IpAddr>().is_ok() || !valid(&host) || crate::catalog::reach::internal(&host) {
        return None;
    }
    Some(host)
}

pub fn endpoint(raw: &str) -> Option<(String, u16)> {
    let raw = raw.trim();
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next()?.trim();
    match rest.rsplit_once(':') {
        Some((name, port)) => {
            let port: u16 = port.trim().parse().ok().filter(|p| *p > 0)?;
            Some((domain(name)?, port))
        }
        None => Some((domain(rest)?, 443)),
    }
}

pub fn zone(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

pub fn candidates(name: &str) -> Vec<String> {
    let labels: Vec<&str> = name.split('.').collect();
    let tail = |n: usize| labels[labels.len() - n..].join(".");
    match labels.len() {
        0 | 1 => Vec::new(),
        2 => vec![tail(2)],
        _ if SECOND_LEVEL.contains(&tail(2).as_str()) => vec![tail(3)],
        _ => vec![tail(2), tail(3)],
    }
}

pub fn shown(name: &str) -> String {
    if !name.split('.').any(|label| label.starts_with("xn--")) {
        return name.to_string();
    }
    match idna::domain_to_unicode(name) {
        (unicode, Ok(())) => unicode,
        (_, Err(_)) => name.to_string(),
    }
}

pub fn covers(domain: &str, name: &str) -> bool {
    name == domain
        || name
            .strip_suffix(domain)
            .is_some_and(|head| head.ends_with('.'))
}
