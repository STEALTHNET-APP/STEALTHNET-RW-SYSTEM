use reqwest::Url;
use sn_domain::ids::RemnaUserId;
use std::net::IpAddr;

const PANEL_PAGES: [&str; 3] = ["dashboard", "auth", "api"];
const LOCAL_ZONES: [&str; 11] = [
    "localhost",
    "local",
    "localdomain",
    "lan",
    "home",
    "internal",
    "intranet",
    "private",
    "corp",
    "docker",
    "arpa",
];

pub fn base(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str().filter(|host| !host.is_empty())?;
    let mut out = format!("{}://{host}", parsed.scheme());
    if let Some(port) = parsed.port() {
        out.push_str(&format!(":{port}"));
    }
    for part in parsed
        .path_segments()
        .into_iter()
        .flatten()
        .take_while(|part| !PANEL_PAGES.contains(part))
        .filter(|part| !part.is_empty())
    {
        out.push('/');
        out.push_str(part);
    }
    Some(out)
}

pub fn panel(browser: Option<&str>, requests: Option<&str>) -> Option<String> {
    browser
        .and_then(base)
        .or_else(|| requests.and_then(base).filter(|url| !internal(url)))
}

pub fn user(panel: &str, id: RemnaUserId) -> String {
    format!("{panel}/dashboard/open/user/{}", id.0)
}

fn internal(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return true;
    };
    let host = parsed.host_str().unwrap_or_default();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return private(ip);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    match name.rsplit_once('.') {
        Some((_, zone)) => LOCAL_ZONES.contains(&zone),
        None => true,
    }
}

fn private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn внутренний_адрес_в_браузере_не_открывается_а_внешний_открывается() {
        for url in [
            "http://remnawave:3000",
            "http://localhost:3000",
            "http://panel.localhost",
            "http://host.docker.internal:3000",
            "http://remnawave.local",
            "http://127.0.0.1:3000",
            "http://10.0.0.5:3000",
            "http://172.18.0.3:3000",
            "http://192.168.1.10",
            "http://100.64.1.2",
            "http://169.254.1.1",
            "http://0.0.0.0:3000",
            "http://[::1]:3000",
            "http://[fd12:3456::1]:3000",
            "http://[fe80::1]",
            "http://[::ffff:10.0.0.5]:3000",
            "не адрес",
            "ftp://panel.example.com",
            "",
        ] {
            assert_eq!(panel(None, Some(url)), None, "{url}");
        }
        for (url, shown) in [
            ("https://panel.example.com", "https://panel.example.com"),
            ("https://panel.example.com/", "https://panel.example.com"),
            ("http://203.0.113.7:3000", "http://203.0.113.7:3000"),
            ("http://[2001:db8::1]:3000", "http://[2001:db8::1]:3000"),
            ("https://example.com/remna/", "https://example.com/remna"),
        ] {
            assert_eq!(panel(None, Some(url)).as_deref(), Some(shown), "{url}");
        }
        assert_eq!(panel(None, None), None);
    }

    #[test]
    fn адрес_для_браузера_главнее_и_может_быть_любым() {
        assert_eq!(
            panel(
                Some("https://panel.example.com"),
                Some("http://remnawave:3000")
            )
            .as_deref(),
            Some("https://panel.example.com")
        );
        assert_eq!(
            panel(
                Some("http://10.8.0.1:3000"),
                Some("https://panel.example.com")
            )
            .as_deref(),
            Some("http://10.8.0.1:3000")
        );
    }

    #[test]
    fn секрет_и_страница_из_адреса_в_ссылку_не_попадают() {
        for url in [
            "https://panel.example.com/?caddy=hush",
            "https://panel.example.com/auth/login?secret=hush#hush",
            "https://admin:hush@panel.example.com/dashboard/home",
            " https://panel.example.com/api ",
        ] {
            let panel = base(url).unwrap();
            assert_eq!(panel, "https://panel.example.com", "{url}");
            assert_eq!(
                user(&panel, RemnaUserId(42)),
                "https://panel.example.com/dashboard/open/user/42"
            );
        }
    }
}
