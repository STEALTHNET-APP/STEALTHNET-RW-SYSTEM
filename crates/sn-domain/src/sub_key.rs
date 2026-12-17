use crate::bot_connect::valid_key;

const SERVER_SCHEMES: [&str; 12] = [
    "vless",
    "vmess",
    "trojan",
    "ss",
    "ssr",
    "hysteria",
    "hysteria2",
    "hy2",
    "tuic",
    "wireguard",
    "wg",
    "anytls",
];
const KEY_MIN: usize = 6;
const SEGMENTS: usize = 3;
const DEPTH: usize = 3;
const RAW_MAX: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubKey {
    Short(Vec<String>),
    Server,
    Unknown,
}

fn decoded(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digit = |byte: Option<u8>| (byte? as char).to_digit(16);
        let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
        out.push(u8::try_from(high * 16 + low).ok()?);
    }
    String::from_utf8(out).ok()
}

fn token(raw: &str) -> Option<&str> {
    let mut words = raw.split_whitespace();
    let first = words.next()?;
    match words.next() {
        None => Some(first),
        Some(_) => raw.split_whitespace().find(|word| word.contains("://")),
    }
}

fn inner(link: &str) -> Option<String> {
    let nested = |text: &str| {
        let lower = text.to_ascii_lowercase();
        let at = ["https://", "http://"]
            .into_iter()
            .filter_map(|scheme| lower.rfind(scheme))
            .max()?;
        (at > 0).then(|| text[at..].to_string())
    };
    if let Some((_, query)) = link.split_once('?') {
        let address = query
            .split(['&', '#'])
            .find_map(|part| part.strip_prefix("url="))
            .and_then(decoded);
        if address.is_some() {
            return address;
        }
    }
    nested(link).or_else(|| nested(&decoded(link)?))
}

fn read(link: &str, depth: usize) -> SubKey {
    let Some((scheme, rest)) = link.split_once("://") else {
        return match valid_key(link) && link.len() >= KEY_MIN {
            true => SubKey::Short(vec![link.to_string()]),
            false => SubKey::Unknown,
        };
    };
    if SERVER_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
        return SubKey::Server;
    }
    if depth > 0
        && let Some(address) = inner(link)
    {
        return read(&address, depth - 1);
    }
    let address = rest.split(['?', '#']).next().unwrap_or_default();
    let path = address.split_once('/').map_or("", |(_, path)| path);
    let shorts: Vec<String> = path
        .rsplit('/')
        .filter(|part| part.len() >= KEY_MIN && valid_key(part))
        .take(SEGMENTS)
        .map(str::to_string)
        .collect();
    if shorts.is_empty() {
        SubKey::Unknown
    } else {
        SubKey::Short(shorts)
    }
}

impl SubKey {
    pub fn parse(raw: &str) -> SubKey {
        if raw.len() > RAW_MAX {
            return SubKey::Unknown;
        }
        token(raw).map_or(SubKey::Unknown, |link| read(link, DEPTH))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(keys: &[&str]) -> SubKey {
        SubKey::Short(keys.iter().map(|key| key.to_string()).collect())
    }

    #[test]
    fn ключ_достаётся_из_ссылки_и_токена() {
        for raw in [
            "AbC123xYz_-9",
            "  AbC123xYz_-9\n",
            "https://sub.example.com/AbC123xYz_-9",
            "https://sub.example.com/AbC123xYz_-9/",
            "https://sub.example.com/AbC123xYz_-9?client=happ#MyVPN",
            "HTTP://sub.example.com:8443/AbC123xYz_-9",
            "Ваш ключ: https://sub.example.com/AbC123xYz_-9",
            "happ://add/https://sub.example.com/AbC123xYz_-9",
            "v2raytun://import/https://sub.example.com/AbC123xYz_-9",
            "hiddify://import/https://sub.example.com/AbC123xYz_-9#MyVPN",
            "clash://install-config?url=https%3A%2F%2Fsub.example.com%2FAbC123xYz_-9&name=MyVPN",
            "happ://add/https%3A%2F%2Fsub.example.com%2FAbC123xYz_-9",
        ] {
            assert_eq!(SubKey::parse(raw), short(&["AbC123xYz_-9"]), "{raw}");
        }
    }

    #[test]
    fn в_длинном_пути_ключ_ищется_с_конца() {
        assert_eq!(
            SubKey::parse("https://example.com/api/subscription/AbC123xYz/clash-meta"),
            short(&["clash-meta", "AbC123xYz", "subscription"])
        );
        assert_eq!(
            SubKey::parse("https://example.com/sub/AbC123xYz/json"),
            short(&["AbC123xYz"])
        );
    }

    #[test]
    fn ключ_отдельного_сервера_отличается_от_ссылки_подписки() {
        for raw in [
            "vless://3f1c@node.example.com:443?security=reality#DE",
            "VMESS://eyJhZGQiOiJub2RlIn0=",
            "trojan://secret@node.example.com:443",
            "ss://YWVzOnBhc3M@node.example.com:8388",
            "hy2://secret@node.example.com:443",
        ] {
            assert_eq!(SubKey::parse(raw), SubKey::Server, "{raw}");
        }
    }

    #[test]
    fn посторонний_текст_ключом_не_считается() {
        for raw in [
            "",
            "   ",
            "привет",
            "мой ключ потерялся",
            "abc",
            "https://example.com",
            "https://example.com/",
            "https://example.com/%zz",
            "happ://crypt4/a+b/c=",
            "name@example.com",
            "../../etc/passwd",
        ] {
            assert_eq!(SubKey::parse(raw), SubKey::Unknown, "{raw}");
        }
        assert_eq!(SubKey::parse(&"a".repeat(200)), SubKey::Unknown);
        assert_eq!(SubKey::parse(&"a".repeat(RAW_MAX + 1)), SubKey::Unknown);
    }
}
