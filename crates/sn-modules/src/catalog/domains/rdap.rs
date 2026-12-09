use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::time::Duration;

pub const BOOTSTRAP: &str = "https://data.iana.org/rdap/dns.json";
const BOOTSTRAP_MAX: usize = 2 * 1024 * 1024;
const ANSWER_MAX: usize = 1024 * 1024;
const REDIRECTS_MAX: usize = 3;
const REGISTRAR_MAX: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Found {
        expires_at: Option<DateTime<Utc>>,
        registrar: Option<String>,
    },
    Missing,
    NoService,
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct Bootstrap {
    services: Vec<(Vec<String>, String)>,
}

impl Bootstrap {
    pub fn base(&self, zone: &str) -> Option<&str> {
        let zone = zone.to_ascii_lowercase();
        self.services
            .iter()
            .find(|(zones, _)| zones.contains(&zone))
            .map(|(_, base)| base.as_str())
    }
}

#[derive(Deserialize)]
struct BootstrapFile {
    #[serde(default)]
    services: Vec<(Vec<String>, Vec<String>)>,
}

#[derive(Deserialize)]
struct Domain {
    #[serde(default)]
    events: Vec<Event>,
    #[serde(default)]
    entities: Vec<Entity>,
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "eventAction", default)]
    action: String,
    #[serde(rename = "eventDate", default)]
    date: Option<String>,
}

#[derive(Deserialize)]
struct Entity {
    #[serde(default)]
    roles: Vec<String>,
    #[serde(rename = "vcardArray", default)]
    vcard: Option<serde_json::Value>,
}

pub fn client(local: bool, limit: Duration) -> reqwest::Client {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= REDIRECTS_MAX
            || !(local || sn_egress::outward(attempt.url()))
        {
            attempt.stop()
        } else {
            attempt.follow()
        }
    });
    sn_egress::build(
        reqwest::Client::builder()
            .timeout(limit)
            .connect_timeout(limit)
            .redirect(policy)
            .user_agent(concat!("stealthnet/", env!("CARGO_PKG_VERSION"))),
        None,
    )
}

async fn body(mut response: reqwest::Response, cap: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| failure(&e, "ответ реестра оборвался"))?
    {
        if out.len() + chunk.len() > cap {
            return Err("ответ реестра слишком большой".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn failure(err: &reqwest::Error, fallback: &str) -> String {
    if err.is_timeout() {
        "реестр не ответил вовремя".into()
    } else if err.is_connect() {
        "нет связи с реестром".into()
    } else if err.is_redirect() {
        "реестр переадресовал запрос на недопустимый адрес".into()
    } else {
        fallback.into()
    }
}

fn allowed(url: &str, local: bool) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        if local {
            matches!(url.scheme(), "http" | "https")
        } else {
            sn_egress::outward(&url)
        }
    })
}

pub async fn bootstrap(
    http: &reqwest::Client,
    url: &str,
    local: bool,
) -> Result<Bootstrap, String> {
    if !allowed(url, local) {
        return Err("адрес справочника RDAP недопустим".into());
    }
    let response = http
        .get(url)
        .send()
        .await
        .map_err(|e| failure(&e, "справочник RDAP недоступен"))?;
    if !response.status().is_success() {
        return Err(format!(
            "справочник RDAP ответил {}",
            response.status().as_u16()
        ));
    }
    let raw = body(response, BOOTSTRAP_MAX).await?;
    let file: BootstrapFile =
        serde_json::from_slice(&raw).map_err(|_| "справочник RDAP не читается".to_string())?;
    let services = file
        .services
        .into_iter()
        .filter_map(|(zones, urls)| {
            let base = urls
                .into_iter()
                .find(|u| allowed(u, local) && (local || u.starts_with("https://")))?;
            let base = if base.ends_with('/') {
                base
            } else {
                format!("{base}/")
            };
            Some((
                zones.into_iter().map(|z| z.to_ascii_lowercase()).collect(),
                base,
            ))
        })
        .collect();
    Ok(Bootstrap { services })
}

fn registrar(entities: &[Entity]) -> Option<String> {
    let entity = entities
        .iter()
        .find(|e| e.roles.iter().any(|r| r.eq_ignore_ascii_case("registrar")))?;
    let cards = entity.vcard.as_ref()?.get(1)?.as_array()?;
    let name = cards.iter().find_map(|card| {
        let card = card.as_array()?;
        if card.first()?.as_str()? == "fn" {
            card.get(3)?.as_str()
        } else {
            None
        }
    })?;
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(REGISTRAR_MAX)
        .collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

pub fn parse(raw: &[u8]) -> Option<Lookup> {
    let domain: Domain = serde_json::from_slice(raw).ok()?;
    let expires_at = domain
        .events
        .iter()
        .filter(|e| e.action.eq_ignore_ascii_case("expiration"))
        .filter_map(|e| DateTime::parse_from_rfc3339(e.date.as_deref()?.trim()).ok())
        .map(|at| at.with_timezone(&Utc))
        .max();
    Some(Lookup::Found {
        expires_at,
        registrar: registrar(&domain.entities),
    })
}

pub async fn lookup(http: &reqwest::Client, base: &str, domain: &str, local: bool) -> Lookup {
    let url = format!("{base}domain/{domain}");
    if !allowed(&url, local) {
        return Lookup::Failed("адрес реестра недопустим".into());
    }
    let response = match http
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/rdap+json")
        .send()
        .await
    {
        Ok(response) => response,
        Err(err) => return Lookup::Failed(failure(&err, "реестр недоступен")),
    };
    match response.status().as_u16() {
        200 => {}
        404 => return Lookup::Missing,
        429 => return Lookup::Failed("реестр ограничил частоту запросов".into()),
        code => return Lookup::Failed(format!("реестр ответил {code}")),
    }
    match body(response, ANSWER_MAX).await {
        Err(problem) => Lookup::Failed(problem),
        Ok(raw) => {
            parse(&raw).unwrap_or_else(|| Lookup::Failed("ответ реестра не читается".into()))
        }
    }
}
