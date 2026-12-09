use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use std::sync::Arc;
use tokio_rustls::rustls;
use tokio_rustls::rustls::client::WebPkiServerVerifier;
use tokio_rustls::rustls::client::danger::ServerCertVerifier;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{CertificateError, RootCertStore};

const OID_CN: &[u8] = &[0x55, 0x04, 0x03];
const OID_O: &[u8] = &[0x55, 0x04, 0x0a];
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];
const NAMES_MAX: usize = 50;
const TEXT_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub not_before: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
    pub issuer: String,
    pub names: Vec<String>,
    pub self_signed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    Valid,
    Expired,
    NotYet,
    WrongName,
    SelfSigned,
    Untrusted(String),
}

struct Der<'a> {
    rest: &'a [u8],
}

impl<'a> Der<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Der { rest: bytes }
    }

    fn next(&mut self) -> Option<(u8, &'a [u8])> {
        let (&tag, rest) = self.rest.split_first()?;
        let (&first, rest) = rest.split_first()?;
        let (len, rest) = if first < 0x80 {
            (usize::from(first), rest)
        } else {
            let count = usize::from(first & 0x7f);
            if count == 0 || count > 4 || rest.len() < count {
                return None;
            }
            let len = rest[..count]
                .iter()
                .fold(0usize, |acc, b| (acc << 8) | usize::from(*b));
            (len, &rest[count..])
        };
        if rest.len() < len {
            return None;
        }
        let (value, rest) = rest.split_at(len);
        self.rest = rest;
        Some((tag, value))
    }

    fn expect(&mut self, tag: u8) -> Option<&'a [u8]> {
        match self.next()? {
            (found, value) if found == tag => Some(value),
            _ => None,
        }
    }
}

fn digits(raw: &[u8]) -> Option<u32> {
    if raw.is_empty() || !raw.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(raw).ok()?.parse().ok()
}

fn time(tag: u8, raw: &[u8]) -> Option<DateTime<Utc>> {
    let (year, rest) = match tag {
        0x17 if raw.len() == 13 => {
            let short = digits(&raw[..2])?;
            (
                if short >= 50 {
                    1900 + short
                } else {
                    2000 + short
                },
                &raw[2..],
            )
        }
        0x18 if raw.len() == 15 => (digits(&raw[..4])?, &raw[4..]),
        _ => return None,
    };
    if rest.last() != Some(&b'Z') {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(
        i32::try_from(year).ok()?,
        digits(&rest[0..2])?,
        digits(&rest[2..4])?,
    )?;
    let clock = NaiveTime::from_hms_opt(
        digits(&rest[4..6])?,
        digits(&rest[6..8])?,
        digits(&rest[8..10])?,
    )?;
    Some(Utc.from_utc_datetime(&NaiveDateTime::new(date, clock)))
}

fn text(tag: u8, raw: &[u8]) -> Option<String> {
    let value = match tag {
        0x0c | 0x13 | 0x16 => String::from_utf8_lossy(raw).into_owned(),
        0x14 => raw.iter().map(|b| char::from(*b)).collect(),
        0x1e => {
            let units: Vec<u16> = raw
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };
    let value: String = value
        .chars()
        .filter(|c| !c.is_control())
        .take(TEXT_MAX)
        .collect();
    let value = value.trim().to_string();
    (!value.is_empty()).then_some(value)
}

fn attribute(name: &[u8], oid: &[u8]) -> Option<String> {
    let mut rdns = Der::new(name);
    let mut found = None;
    while let Some((tag, set)) = rdns.next() {
        if tag != 0x31 {
            continue;
        }
        let mut items = Der::new(set);
        while let Some(pair) = items.expect(0x30) {
            let mut pair = Der::new(pair);
            if pair.expect(0x06) == Some(oid)
                && let Some((tag, raw)) = pair.next()
                && let Some(value) = text(tag, raw)
            {
                found = Some(value);
            }
        }
    }
    found
}

fn issuer_label(name: &[u8]) -> String {
    let org = attribute(name, OID_O);
    let common = attribute(name, OID_CN);
    match (org, common) {
        (Some(org), Some(common)) if common.starts_with(&org) => common,
        (Some(org), Some(common)) => format!("{org} {common}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => String::new(),
    }
}

fn alt_names(extensions: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let Some(list) = Der::new(extensions).expect(0x30) else {
        return names;
    };
    let mut list = Der::new(list);
    while let Some(extension) = list.expect(0x30) {
        let mut extension = Der::new(extension);
        if extension.expect(0x06) != Some(OID_SAN) {
            continue;
        }
        let mut value = extension.next();
        if matches!(value, Some((0x01, _))) {
            value = extension.next();
        }
        let Some((0x04, octets)) = value else {
            continue;
        };
        let Some(general) = Der::new(octets).expect(0x30) else {
            continue;
        };
        let mut general = Der::new(general);
        while let Some((tag, raw)) = general.next() {
            if tag == 0x82
                && names.len() < NAMES_MAX
                && let Ok(name) = std::str::from_utf8(raw)
            {
                names.push(name.trim().to_ascii_lowercase());
            }
        }
    }
    names
}

pub fn facts(der: &[u8]) -> Option<Facts> {
    let certificate = Der::new(der).expect(0x30)?;
    let tbs = Der::new(certificate).expect(0x30)?;
    let mut tbs = Der::new(tbs);
    let mut item = tbs.next()?;
    if item.0 == 0xa0 {
        item = tbs.next()?;
    }
    if item.0 != 0x02 {
        return None;
    }
    tbs.expect(0x30)?;
    let issuer = tbs.expect(0x30)?;
    let mut validity = Der::new(tbs.expect(0x30)?);
    let (tag, raw) = validity.next()?;
    let not_before = time(tag, raw)?;
    let (tag, raw) = validity.next()?;
    let not_after = time(tag, raw)?;
    let subject = tbs.expect(0x30)?;
    tbs.expect(0x30)?;
    let mut names = Vec::new();
    while let Some((tag, value)) = tbs.next() {
        if tag == 0xa3 {
            names = alt_names(value);
        }
    }
    if names.is_empty()
        && let Some(common) = attribute(subject, OID_CN)
    {
        names.push(common.to_ascii_lowercase());
    }
    Some(Facts {
        not_before,
        not_after,
        issuer: issuer_label(issuer),
        names,
        self_signed: issuer == subject,
    })
}

pub fn roots(extra: &[CertificateDer<'static>]) -> RootCertStore {
    let mut store = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for cert in extra {
        if let Err(err) = store.add(cert.clone()) {
            tracing::warn!(error = %err, "доверенный сертификат для проверки доменов не принят");
        }
    }
    store
}

pub fn trust(
    chain: &[CertificateDer<'static>],
    name: &str,
    now: DateTime<Utc>,
    roots: Arc<RootCertStore>,
) -> Trust {
    let Some((leaf, rest)) = chain.split_first() else {
        return Trust::Untrusted("сервер не прислал сертификат".into());
    };
    let Ok(server) = ServerName::try_from(name.to_string()) else {
        return Trust::Untrusted(format!("имя {name} не годится для TLS"));
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = match WebPkiServerVerifier::builder_with_provider(roots, provider).build() {
        Ok(verifier) => verifier,
        Err(err) => return Trust::Untrusted(format!("проверка цепочки недоступна: {err}")),
    };
    let seconds = u64::try_from(now.timestamp()).unwrap_or_default();
    let at = UnixTime::since_unix_epoch(std::time::Duration::from_secs(seconds));
    match verifier.verify_server_cert(leaf, rest, &server, &[], at) {
        Ok(_) => Trust::Valid,
        Err(rustls::Error::InvalidCertificate(problem)) => match problem {
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => Trust::Expired,
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                Trust::NotYet
            }
            CertificateError::NotValidForName
            | CertificateError::NotValidForNameContext { .. } => Trust::WrongName,
            CertificateError::UnknownIssuer
                if facts(leaf.as_ref()).is_some_and(|f| f.self_signed) =>
            {
                Trust::SelfSigned
            }
            CertificateError::UnknownIssuer => Trust::Untrusted(
                "цепочка неполная или издатель неизвестен: не хватает промежуточного сертификата или он выпущен не публичным центром".into(),
            ),
            CertificateError::BadSignature => {
                Trust::Untrusted("подпись в цепочке не сходится".into())
            }
            CertificateError::BadEncoding => {
                Trust::Untrusted("сертификат не читается".into())
            }
            CertificateError::InvalidPurpose | CertificateError::InvalidPurposeContext { .. } => {
                Trust::Untrusted("сертификат выпущен не для сайтов".into())
            }
            other => Trust::Untrusted(format!("сертификат не прошёл проверку: {other:?}")),
        },
        Err(other) => Trust::Untrusted(format!("сертификат не прошёл проверку: {other}")),
    }
}
