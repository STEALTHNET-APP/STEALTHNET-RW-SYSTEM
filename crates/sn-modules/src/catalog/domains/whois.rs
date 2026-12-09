use super::rdap::Lookup;
use super::tls::resolve;
use chrono::{DateTime, Utc};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const SERVER: &str = "whois.tcinet.ru";
pub const PORT: u16 = 43;
pub const ZONES: [&str; 3] = ["ru", "su", "xn--p1ai"];
const ANSWER_MAX: usize = 64 * 1024;
const REGISTRAR_MAX: usize = 120;

pub fn serves(zone: &str) -> bool {
    ZONES.contains(&zone)
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case(key)
            .then(|| value.trim())
            .filter(|v| !v.is_empty())
    })
}

pub fn parse(text: &str) -> Lookup {
    let lower = text.to_ascii_lowercase();
    if lower.contains("no entries found") {
        return Lookup::Missing;
    }
    if lower.contains("exceeded") && lower.contains("rate") {
        return Lookup::Failed("WHOIS ограничил частоту запросов".into());
    }
    let expires_at = field(text, "paid-till")
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|at| at.with_timezone(&Utc));
    let registrar = field(text, "registrar").map(|raw| raw.chars().take(REGISTRAR_MAX).collect());
    match (expires_at, field(text, "domain")) {
        (None, None) => Lookup::Failed("WHOIS не сообщил срок оплаты".into()),
        _ => Lookup::Found {
            expires_at,
            registrar,
        },
    }
}

pub async fn lookup(server: &str, port: u16, domain: &str, local: bool, limit: Duration) -> Lookup {
    let addrs = match resolve(server, port, local, limit).await {
        Ok(addrs) => addrs,
        Err(problem) => return Lookup::Failed(format!("WHOIS недоступен: {}", problem.text())),
    };
    let Some(addr) = addrs.first() else {
        return Lookup::Failed("WHOIS недоступен".into());
    };
    let talk = async {
        let mut stream = TcpStream::connect(addr).await.ok()?;
        stream
            .write_all(format!("{domain}\r\n").as_bytes())
            .await
            .ok()?;
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).await.ok()?;
            if read == 0 {
                break;
            }
            if raw.len() + read > ANSWER_MAX {
                break;
            }
            raw.extend_from_slice(&chunk[..read]);
        }
        Some(raw)
    };
    match tokio::time::timeout(limit, talk).await {
        Err(_) => Lookup::Failed(format!("WHOIS не ответил за {} с", limit.as_secs())),
        Ok(None) => Lookup::Failed("нет связи с WHOIS".into()),
        Ok(Some(raw)) => parse(&String::from_utf8_lossy(&raw)),
    }
}
