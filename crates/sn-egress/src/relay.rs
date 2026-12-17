use crate::address::{Proxy, clean_host, external, public_name};
use crate::tunnel::{Duplex, Stage, Tunnel, dial, proxy_tls};
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::rustls;

pub const TARGET_PORT: u16 = 443;
const HEAD_MAX: usize = 8 * 1024;
const PER_PEER: usize = 128;
const ADDRESSES_MAX: usize = 4;
const BUFFER: usize = 16 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub head: Duration,
    pub resolve: Duration,
    pub connect: Duration,
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            head: Duration::from_secs(10),
            resolve: Duration::from_secs(5),
            connect: Duration::from_secs(20),
            idle: Duration::from_secs(15 * 60),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Pass {
    pub id: String,
    pub proxy: Option<Arc<Proxy>>,
    pub closed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied {
    pub status: u16,
    pub reason: &'static str,
    pub text: String,
    pub proxy_fault: bool,
}

impl Denied {
    fn rule(status: u16, reason: &'static str, text: impl Into<String>) -> Self {
        Denied {
            status,
            reason,
            text: text.into(),
            proxy_fault: false,
        }
    }
}

pub trait Gate: Send + Sync + 'static {
    fn admit(&self, peer: IpAddr) -> impl Future<Output = Option<Pass>> + Send;

    fn opened(&self, id: &str);

    fn denied(&self, id: &str, denied: &Denied);

    fn resolve(&self, host: &str) -> impl Future<Output = std::io::Result<Vec<IpAddr>>> + Send {
        let host = host.to_string();
        async move {
            Ok(tokio::net::lookup_host((host.as_str(), TARGET_PORT))
                .await?
                .map(|address| address.ip())
                .collect())
        }
    }
}

#[derive(Clone, Default)]
struct Busy {
    peers: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

struct Place {
    busy: Busy,
    peer: IpAddr,
}

impl Busy {
    fn take(&self, peer: IpAddr) -> Option<Place> {
        let mut peers = self.peers.lock().unwrap_or_else(PoisonError::into_inner);
        let count = peers.entry(peer).or_default();
        if *count >= PER_PEER {
            return None;
        }
        *count += 1;
        Some(Place {
            busy: self.clone(),
            peer,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut peers = self
            .busy
            .peers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = peers.get_mut(&self.peer) {
            *count -= 1;
            if *count == 0 {
                peers.remove(&self.peer);
            }
        }
    }
}

pub struct Relay<G> {
    gate: Arc<G>,
    limits: Limits,
    tls: Arc<rustls::ClientConfig>,
}

impl<G> Clone for Relay<G> {
    fn clone(&self) -> Self {
        Relay {
            gate: self.gate.clone(),
            limits: self.limits,
            tls: self.tls.clone(),
        }
    }
}

impl<G: Gate> Relay<G> {
    pub fn new(gate: G) -> Result<Self, rustls::Error> {
        Ok(Relay {
            gate: Arc::new(gate),
            limits: Limits::default(),
            tls: proxy_tls()?,
        })
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_tls(mut self, tls: Arc<rustls::ClientConfig>) -> Self {
        self.tls = tls;
        self
    }

    pub async fn serve(self, listener: TcpListener, stop: impl Future<Output = ()>) {
        let busy = Busy::default();
        let mut open = JoinSet::new();
        tokio::pin!(stop);
        loop {
            tokio::select! {
                _ = &mut stop => return,
                Some(_) = open.join_next(), if !open.is_empty() => {}
                accepted = listener.accept() => match accepted {
                    Ok((stream, peer)) => {
                        let peer = peer.ip().to_canonical();
                        if let Some(place) = busy.take(peer) {
                            let relay = self.clone();
                            open.spawn(async move {
                                relay.handle(stream, peer).await;
                                drop(place);
                            });
                        }
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "ретранслятор модулей не принял соединение");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                },
            }
        }
    }

    async fn handle(&self, mut client: TcpStream, peer: IpAddr) {
        let Ok(Some(head)) = tokio::time::timeout(self.limits.head, read_head(&mut client)).await
        else {
            return;
        };
        let Some(pass) = self.gate.admit(peer).await else {
            let denied = Denied::rule(
                403,
                "Proxy is off for this module",
                "для этого модуля прокси панели выключен",
            );
            answer(&mut client, &denied).await;
            return;
        };
        let upstream = match self.reach(&pass, &head).await {
            Ok(upstream) => upstream,
            Err(denied) => {
                self.gate.denied(&pass.id, &denied);
                answer(&mut client, &denied).await;
                return;
            }
        };
        self.gate.opened(&pass.id);
        if client
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await
            .is_ok()
        {
            pump(client, upstream, self.limits.idle).await;
        }
    }

    async fn reach(&self, pass: &Pass, head: &str) -> Result<Tunnel, Denied> {
        let host = target(head)?;
        if pass.closed.contains(&host) {
            return Err(Denied::rule(
                403,
                "Panel address",
                format!("{host} — адрес самой панели, через прокси он закрыт"),
            ));
        }
        let Some(proxy) = &pass.proxy else {
            return Err(Denied::rule(
                503,
                "Panel proxy is not set",
                "прокси панели не задан или выключен",
            ));
        };
        let addresses = self.addresses(&host).await?;
        let deadline = Instant::now() + self.limits.connect;
        let mut last = None;
        for ip in addresses {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let address = SocketAddr::new(ip, TARGET_PORT);
            match dial(proxy, address, left, &self.tls).await {
                Ok(tunnel) => return Ok(tunnel),
                Err(refusal) => {
                    let proxy_fault = refusal.stage == Stage::Proxy;
                    last = Some(Denied {
                        status: 502,
                        reason: if proxy_fault {
                            "Panel proxy failed"
                        } else {
                            "Address is not reachable through the panel proxy"
                        },
                        text: if proxy_fault {
                            refusal.text
                        } else {
                            format!("{host}: {}", refusal.text)
                        },
                        proxy_fault,
                    });
                    if proxy_fault {
                        break;
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| {
            Denied::rule(502, "Timed out", format!("{host} не ответил вовремя"))
        }))
    }

    async fn addresses(&self, host: &str) -> Result<Vec<IpAddr>, Denied> {
        let inside = || {
            Denied::rule(
                403,
                "Internal address",
                format!("{host} — адрес внутренней сети, через прокси он закрыт"),
            )
        };
        if let Ok(ip) = host.parse::<IpAddr>() {
            return if external(ip) {
                Ok(vec![ip.to_canonical()])
            } else {
                Err(inside())
            };
        }
        if !public_name(host) {
            return Err(inside());
        }
        let missing = || {
            Denied::rule(
                502,
                "Name is not resolved",
                format!("сервер панели не нашёл адрес {host}"),
            )
        };
        let mut found = tokio::time::timeout(self.limits.resolve, self.gate.resolve(host))
            .await
            .map_err(|_| missing())?
            .map_err(|_| missing())?;
        if found.is_empty() {
            return Err(missing());
        }
        if !found.iter().all(|ip| external(*ip)) {
            return Err(inside());
        }
        found.sort_by_key(|ip| ip.is_ipv6());
        found.dedup();
        found.truncate(ADDRESSES_MAX);
        Ok(found)
    }
}

async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> Option<String> {
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= HEAD_MAX || stream.read(&mut byte).await.ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

fn target(head: &str) -> Result<String, Denied> {
    let unclear = || {
        Denied::rule(
            400,
            "Bad request",
            "модуль прислал запрос, который прокси не понимает",
        )
    };
    let mut words = head.lines().next().unwrap_or_default().split(' ');
    let (Some(method), Some(authority), Some(_)) = (words.next(), words.next(), words.next())
    else {
        return Err(unclear());
    };
    if method != "CONNECT" {
        return Err(Denied::rule(
            405,
            "Only HTTPS is allowed",
            "модуль прислал запрос без шифрования, а прокси пропускает только HTTPS",
        ));
    }
    let (host, port) = authority.rsplit_once(':').ok_or_else(unclear)?;
    let host = clean_host(host).map_err(|_| unclear())?;
    let port = port.parse::<u16>().map_err(|_| unclear())?;
    if port != TARGET_PORT {
        return Err(Denied::rule(
            403,
            "Only port 443 is allowed",
            format!("модуль открывал {host}, порт {port}, а прокси пропускает только порт 443"),
        ));
    }
    Ok(host)
}

async fn answer(client: &mut TcpStream, denied: &Denied) {
    let body = format!("{}\n", denied.text);
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        denied.status,
        denied.reason,
        body.len()
    );
    let _ = client.write_all(head.as_bytes()).await;
    let _ = client.write_all(body.as_bytes()).await;
    let _ = client.shutdown().await;
}

async fn one_way(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    last: &Mutex<Instant>,
) {
    let mut buffer = vec![0u8; BUFFER];
    loop {
        let read = match from.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        *last.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        if to.write_all(&buffer[..read]).await.is_err() || to.flush().await.is_err() {
            break;
        }
    }
    let _ = to.shutdown().await;
}

async fn pump(client: impl Duplex, upstream: impl Duplex, idle: Duration) {
    let last = Mutex::new(Instant::now());
    let (client_read, client_write) = tokio::io::split(client);
    let (upstream_read, upstream_write) = tokio::io::split(upstream);
    let both = async {
        tokio::join!(
            one_way(client_read, upstream_write, &last),
            one_way(upstream_read, client_write, &last),
        );
    };
    let quiet = async {
        loop {
            let until = *last.lock().unwrap_or_else(PoisonError::into_inner) + idle;
            if Instant::now() >= until {
                return;
            }
            tokio::time::sleep_until(until).await;
        }
    };
    tokio::select! {
        _ = both => {}
        _ = quiet => {}
    }
}
