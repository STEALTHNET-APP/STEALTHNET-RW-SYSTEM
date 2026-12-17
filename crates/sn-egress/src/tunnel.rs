use crate::address::{Proxy, Scheme};
use base64::Engine;
use serde::Serialize;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{DigitallySignedStruct, SignatureScheme};

pub const REACH_TIMEOUT: Duration = Duration::from_secs(10);
const HEADERS_MAX: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Proxy,
    Resolve,
    Connect,
    Tls,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub stage: Stage,
    pub text: String,
}

impl Refusal {
    fn new(stage: Stage, text: impl Into<String>) -> Self {
        Refusal {
            stage,
            text: text.into(),
        }
    }

    pub fn blames_target(&self) -> bool {
        self.stage != Stage::Proxy
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

pub trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}

pub type Tunnel = Box<dyn Duplex>;

pub fn tunnel_scheme(scheme: Scheme) -> bool {
    matches!(scheme, Scheme::Socks5 | Scheme::Socks5h | Scheme::Http)
}

#[derive(Clone, Copy)]
struct Budget {
    deadline: Instant,
    secs: u64,
}

impl Budget {
    fn new(limit: Duration) -> Self {
        Budget {
            deadline: Instant::now() + limit,
            secs: limit.as_secs().max(1),
        }
    }

    fn left(self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

async fn within<T>(
    budget: Budget,
    late: Refusal,
    step: impl Future<Output = Result<T, Refusal>>,
) -> Result<T, Refusal> {
    tokio::time::timeout(budget.left(), step)
        .await
        .unwrap_or(Err(late))
}

pub async fn reach(
    proxy: Option<&Proxy>,
    host: &str,
    port: u16,
    sni: Option<&str>,
    limit: Duration,
) -> Result<Duration, Refusal> {
    let started = Instant::now();
    let budget = Budget::new(limit);
    let stream = match proxy {
        None => direct(host, port, budget).await?,
        Some(proxy) => {
            let mut stream = open(proxy, budget).await?;
            negotiate(&mut stream, proxy, host, port, budget).await?;
            stream
        }
    };
    if let Some(sni) = sni {
        handshake(stream, sni, budget).await?;
    }
    Ok(started.elapsed())
}

pub async fn alive(proxy: &Proxy, limit: Duration) -> Result<(), Refusal> {
    let budget = Budget::new(limit);
    let mut stream = open(proxy, budget).await?;
    let late = Refusal::new(Stage::Proxy, "прокси не ответил вовремя");
    match proxy.server().scheme() {
        Scheme::Http => within(budget, late, hello_http(&mut stream, proxy)).await,
        _ => within(budget, late, greet_socks(&mut stream, proxy)).await,
    }
}

pub fn proxy_tls() -> Result<Arc<rustls::ClientConfig>, rustls::Error> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

pub async fn dial(
    proxy: &Proxy,
    target: SocketAddr,
    limit: Duration,
    tls: &Arc<rustls::ClientConfig>,
) -> Result<Tunnel, Refusal> {
    let budget = Budget::new(limit);
    let stream = connect(proxy, budget).await?;
    let mut tunnel: Tunnel = match proxy.server().scheme() {
        Scheme::Https => Box::new(secure(stream, proxy, tls, budget).await?),
        _ => Box::new(stream),
    };
    let host = target.ip().to_string();
    negotiate(&mut tunnel, proxy, &host, target.port(), budget).await?;
    Ok(tunnel)
}

async fn secure(
    stream: TcpStream,
    proxy: &Proxy,
    tls: &Arc<rustls::ClientConfig>,
    budget: Budget,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, Refusal> {
    let name = ServerName::try_from(proxy.server().host().to_string())
        .map_err(|_| Refusal::new(Stage::Proxy, "имя прокси не годится для TLS"))?;
    let connector = TlsConnector::from(tls.clone());
    match tokio::time::timeout(budget.left(), connector.connect(name, stream)).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(_)) => Err(Refusal::new(
            Stage::Proxy,
            "защищённое соединение с прокси не установилось: проверьте его сертификат",
        )),
        Err(_) => Err(Refusal::new(Stage::Proxy, "прокси не ответил вовремя")),
    }
}

async fn resolve(host: &str, port: u16, budget: Budget) -> Result<Vec<SocketAddr>, Refusal> {
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let missing = || Refusal::new(Stage::Resolve, format!("адрес {host} не находится"));
    let found = tokio::time::timeout(budget.left(), tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| Refusal::new(Stage::Resolve, format!("адрес {host} не нашёлся вовремя")))?
        .map_err(|_| missing())?
        .collect::<Vec<_>>();
    if found.is_empty() {
        return Err(missing());
    }
    Ok(found)
}

async fn direct(host: &str, port: u16, budget: Budget) -> Result<TcpStream, Refusal> {
    let mut last = Refusal::new(Stage::Connect, format!("порт {port} не отвечает"));
    for address in resolve(host, port, budget).await? {
        match tokio::time::timeout(budget.left(), TcpStream::connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
                last = Refusal::new(Stage::Connect, format!("порт {port} закрыт"));
            }
            Ok(Err(_)) => {}
            Err(_) => {
                return Err(Refusal::new(
                    Stage::Connect,
                    format!("порт {port} не ответил за {} с", budget.secs),
                ));
            }
        }
    }
    Err(last)
}

fn not_tunnel() -> Refusal {
    Refusal::new(
        Stage::Proxy,
        "для проверки подойдёт прокси socks5, socks5h или http",
    )
}

async fn open(proxy: &Proxy, budget: Budget) -> Result<TcpStream, Refusal> {
    if !tunnel_scheme(proxy.server().scheme()) {
        return Err(not_tunnel());
    }
    connect(proxy, budget).await
}

async fn connect(proxy: &Proxy, budget: Budget) -> Result<TcpStream, Refusal> {
    let server = proxy.server();
    let host = server.host().trim_matches(['[', ']']);
    tokio::time::timeout(budget.left(), TcpStream::connect((host, server.port())))
        .await
        .map_err(|_| Refusal::new(Stage::Proxy, "прокси не ответил вовремя"))?
        .map_err(|_| Refusal::new(Stage::Proxy, "прокси не отвечает"))
}

async fn negotiate<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    proxy: &Proxy,
    host: &str,
    port: u16,
    budget: Budget,
) -> Result<(), Refusal> {
    let late = Refusal::new(
        Stage::Connect,
        format!("через прокси порт {port} не ответил за {} с", budget.secs),
    );
    match proxy.server().scheme() {
        Scheme::Http | Scheme::Https => {
            within(budget, late, connect_http(stream, proxy, host, port)).await
        }
        Scheme::Socks5 | Scheme::Socks5h => {
            within(
                budget,
                Refusal::new(Stage::Proxy, "прокси не ответил вовремя"),
                greet_socks(stream, proxy),
            )
            .await?;
            within(
                budget,
                late,
                request_socks(stream, proxy, host, port, budget),
            )
            .await
        }
    }
}

fn broken(_: std::io::Error) -> Refusal {
    Refusal::new(Stage::Proxy, "прокси оборвал соединение")
}

async fn greet_socks<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    proxy: &Proxy,
) -> Result<(), Refusal> {
    let login = proxy
        .username()
        .map(|user| (user, proxy.password().unwrap_or("")));
    let methods: &[u8] = if login.is_some() {
        &[0x00, 0x02]
    } else {
        &[0x00]
    };
    let mut hello = vec![0x05, methods.len() as u8];
    hello.extend_from_slice(methods);
    stream.write_all(&hello).await.map_err(broken)?;
    let mut chosen = [0u8; 2];
    stream.read_exact(&mut chosen).await.map_err(broken)?;
    if chosen[0] != 0x05 {
        return Err(Refusal::new(Stage::Proxy, "это не прокси socks5"));
    }
    match (chosen[1], login) {
        (0x00, _) => Ok(()),
        (0x02, Some((user, password))) => {
            let mut auth = vec![0x01, user.len() as u8];
            auth.extend_from_slice(user.as_bytes());
            auth.push(password.len() as u8);
            auth.extend_from_slice(password.as_bytes());
            stream.write_all(&auth).await.map_err(broken)?;
            let mut status = [0u8; 2];
            stream.read_exact(&mut status).await.map_err(broken)?;
            if status[1] == 0x00 {
                Ok(())
            } else {
                Err(Refusal::new(
                    Stage::Proxy,
                    "прокси не принял логин или пароль",
                ))
            }
        }
        (0x02, None) => Err(Refusal::new(Stage::Proxy, "прокси просит логин и пароль")),
        _ => Err(Refusal::new(Stage::Proxy, "прокси не принял способ входа")),
    }
}

fn push_ip(request: &mut Vec<u8>, ip: IpAddr) {
    match ip {
        IpAddr::V4(ip) => {
            request.push(0x01);
            request.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            request.push(0x04);
            request.extend_from_slice(&ip.octets());
        }
    }
}

async fn request_socks<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    proxy: &Proxy,
    host: &str,
    port: u16,
    budget: Budget,
) -> Result<(), Refusal> {
    let mut request = vec![0x05, 0x01, 0x00];
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => push_ip(&mut request, ip),
        Err(_) if proxy.server().scheme() == Scheme::Socks5h => {
            if host.len() > 255 {
                return Err(Refusal::new(Stage::Resolve, "слишком длинный адрес"));
            }
            request.push(0x03);
            request.push(host.len() as u8);
            request.extend_from_slice(host.as_bytes());
        }
        Err(_) => push_ip(&mut request, resolve(host, port, budget).await?[0].ip()),
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await.map_err(broken)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await.map_err(broken)?;
    let rest = match head[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await.map_err(broken)?;
            usize::from(len[0]) + 2
        }
        _ => 0,
    };
    let mut tail = vec![0u8; rest];
    stream.read_exact(&mut tail).await.map_err(broken)?;
    match head[1] {
        0x00 => Ok(()),
        0x02 => Err(Refusal::new(
            Stage::Proxy,
            "прокси не пускает к этому адресу",
        )),
        0x07 | 0x08 => Err(Refusal::new(
            Stage::Proxy,
            "прокси не умеет такие подключения",
        )),
        0x04 => Err(Refusal::new(
            Stage::Connect,
            format!("через прокси адрес {host} недоступен"),
        )),
        0x05 => Err(Refusal::new(
            Stage::Connect,
            format!("через прокси порт {port} закрыт"),
        )),
        _ => Err(Refusal::new(
            Stage::Connect,
            format!("через прокси порт {port} недоступен"),
        )),
    }
}

async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> Result<String, Refusal> {
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= HEADERS_MAX {
            return Err(Refusal::new(Stage::Proxy, "прокси ответил непонятно"));
        }
        if stream.read(&mut byte).await.map_err(broken)? == 0 {
            return Err(Refusal::new(Stage::Proxy, "прокси оборвал соединение"));
        }
        head.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

fn status_of(head: &str) -> Option<u16> {
    let mut words = head.split_whitespace();
    if !words.next()?.starts_with("HTTP/") {
        return None;
    }
    words.next()?.parse().ok()
}

async fn hello_http<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    proxy: &Proxy,
) -> Result<(), Refusal> {
    let host = proxy.server().host();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let request = format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.map_err(broken)?;
    let mut first = [0u8; 5];
    stream.read_exact(&mut first).await.map_err(broken)?;
    if &first == b"HTTP/" {
        Ok(())
    } else {
        Err(Refusal::new(Stage::Proxy, "это не HTTP-прокси"))
    }
}

async fn connect_http<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    proxy: &Proxy,
    host: &str,
    port: u16,
) -> Result<(), Refusal> {
    let authority = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(user) = proxy.username() {
        let token = base64::engine::general_purpose::STANDARD
            .encode(format!("{user}:{}", proxy.password().unwrap_or("")));
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.map_err(broken)?;
    stream.flush().await.map_err(broken)?;
    match status_of(&read_head(stream).await?) {
        Some(200..=299) => Ok(()),
        Some(407) => Err(Refusal::new(
            Stage::Proxy,
            "прокси не принял логин или пароль",
        )),
        Some(502..=504) => Err(Refusal::new(
            Stage::Connect,
            format!("через прокси порт {port} недоступен"),
        )),
        Some(other) => Err(Refusal::new(
            Stage::Proxy,
            format!("прокси отказал: HTTP {other}"),
        )),
        None => Err(Refusal::new(Stage::Proxy, "прокси ответил непонятно")),
    }
}

#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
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
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn tls_config() -> Result<rustls::ClientConfig, Refusal> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(
        rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|_| Refusal::new(Stage::Tls, "TLS недоступен"))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
            .with_no_client_auth(),
    )
}

async fn handshake(stream: TcpStream, sni: &str, budget: Budget) -> Result<(), Refusal> {
    let name = ServerName::try_from(sni.to_string())
        .map_err(|_| Refusal::new(Stage::Tls, format!("имя {sni} не годится для TLS")))?;
    let connector = TlsConnector::from(Arc::new(tls_config()?));
    match tokio::time::timeout(budget.left(), connector.connect(name, stream)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(_)) => Err(Refusal::new(
            Stage::Tls,
            format!("TLS с именем {sni} оборвался"),
        )),
        Err(_) => Err(Refusal::new(
            Stage::Tls,
            format!("TLS с именем {sni} не ответил за {} с", budget.secs),
        )),
    }
}
