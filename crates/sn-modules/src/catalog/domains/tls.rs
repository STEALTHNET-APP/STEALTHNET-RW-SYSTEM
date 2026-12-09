use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{DigitallySignedStruct, SignatureScheme};

pub const ADDRESSES_MAX: usize = 4;

#[derive(Debug)]
struct Recorder(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for Recorder {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (b & 0xc0) == 64)
                || (a == 198 && (b & 0xfe) == 18))
        }
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            let first = ip.segments()[0];
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || (first == 0x2001 && ip.segments()[1] == 0x0db8))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unresolved {
    Internal(String),
    Missing(String),
}

impl Unresolved {
    pub fn text(self) -> String {
        match self {
            Unresolved::Internal(text) | Unresolved::Missing(text) => text,
        }
    }
}

pub async fn resolve(
    address: &str,
    port: u16,
    local: bool,
    limit: Duration,
) -> Result<Vec<SocketAddr>, Unresolved> {
    let host = address.trim().trim_matches(['[', ']']).to_string();
    let missing = || Unresolved::Missing(format!("у имени {host} нет адреса в DNS"));
    let found: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => match tokio::time::timeout(limit, tokio::net::lookup_host((host.as_str(), port)))
            .await
        {
            Err(_) => {
                return Err(Unresolved::Missing(format!(
                    "DNS не ответил за {} с",
                    limit.as_secs()
                )));
            }
            Ok(Err(_)) => return Err(missing()),
            Ok(Ok(found)) => found.collect(),
        },
    };
    if found.is_empty() {
        return Err(missing());
    }
    let mut allowed: Vec<SocketAddr> = Vec::new();
    for addr in found {
        if (local || public(addr.ip())) && !allowed.contains(&addr) {
            allowed.push(addr);
        }
    }
    if allowed.is_empty() {
        return Err(Unresolved::Internal(
            "адрес ведёт во внутреннюю сеть, такие адреса модуль не проверяет".into(),
        ));
    }
    allowed.sort_by_key(|addr| addr.is_ipv6());
    allowed.truncate(ADDRESSES_MAX);
    Ok(allowed)
}

fn config() -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(
        rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|_| "TLS недоступен".to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Recorder(provider)))
            .with_no_client_auth(),
    )
}

pub async fn chain(
    addr: SocketAddr,
    name: &str,
    limit: Duration,
) -> Result<Vec<CertificateDer<'static>>, String> {
    let server = ServerName::try_from(name.to_string())
        .map_err(|_| format!("имя {name} не годится для TLS"))?;
    let secs = limit.as_secs();
    let stream = match tokio::time::timeout(limit, TcpStream::connect(addr)).await {
        Err(_) => return Err(format!("порт {} не ответил за {secs} с", addr.port())),
        Ok(Err(_)) => return Err(format!("порт {} закрыт", addr.port())),
        Ok(Ok(stream)) => stream,
    };
    let connector = TlsConnector::from(Arc::new(config()?));
    let tls = match tokio::time::timeout(limit, connector.connect(server, stream)).await {
        Err(_) => return Err(format!("TLS с именем {name} не ответил за {secs} с")),
        Ok(Err(_)) => return Err(format!("TLS с именем {name} оборвался")),
        Ok(Ok(tls)) => tls,
    };
    let chain = tls
        .get_ref()
        .1
        .peer_certificates()
        .map(|certs| certs.iter().map(|c| c.clone().into_owned()).collect())
        .unwrap_or_default();
    Ok(chain)
}
