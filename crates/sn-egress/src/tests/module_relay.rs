use super::*;
use crate::relay::{Denied, Gate, Limits, Pass, Relay};
use rustls::DigitallySignedStruct;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{ServerName, UnixTime};
use std::net::IpAddr;

#[derive(Debug)]
struct Renamed(Arc<WebPkiServerVerifier>);

impl ServerCertVerifier for Renamed {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        assert_eq!(*name, ServerName::try_from("localhost").unwrap());
        let known = ServerName::try_from("api.example.com").unwrap();
        self.0.verify_server_cert(cert, chain, &known, ocsp, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, cert, signed)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, cert, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

#[derive(Clone, Default)]
struct Book {
    log: Arc<Mutex<Vec<String>>>,
}

impl Book {
    fn lines(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

struct Panel {
    proxy: Option<Proxy>,
    known: bool,
    book: Book,
}

impl Gate for Panel {
    async fn admit(&self, peer: IpAddr) -> Option<Pass> {
        assert!(peer.is_loopback());
        self.known.then(|| Pass {
            id: "bot".into(),
            proxy: self.proxy.clone().map(Arc::new),
            closed: vec!["panel.example.com".into()],
        })
    }

    fn opened(&self, id: &str) {
        self.book.log.lock().unwrap().push(format!("{id} ok"));
    }

    fn denied(&self, id: &str, denied: &Denied) {
        self.book
            .log
            .lock()
            .unwrap()
            .push(format!("{id} {} {}", denied.proxy_fault, denied.text));
    }

    async fn resolve(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
        let list: &[&str] = match host {
            "api.example.com" => &["2606:4700::1111", "1.1.1.1"],
            "inside.example.com" => &["10.0.0.5"],
            "half.example.com" => &["1.1.1.1", "127.0.0.1"],
            "cloud.example.com" => &["169.254.169.254"],
            "docker.example.com" => &["::ffff:172.18.0.2"],
            "empty.example.com" => &[],
            _ => return Err(std::io::Error::other("нет такого имени")),
        };
        Ok(list.iter().map(|ip| ip.parse().unwrap()).collect())
    }
}

async fn start(proxy: Option<Proxy>, known: bool) -> (u16, Book) {
    start_with(proxy, known, Limits::default(), None).await
}

async fn start_with(
    proxy: Option<Proxy>,
    known: bool,
    limits: Limits,
    tls: Option<Arc<rustls::ClientConfig>>,
) -> (u16, Book) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let book = Book::default();
    let mut relay = Relay::new(Panel {
        proxy,
        known,
        book: book.clone(),
    })
    .unwrap()
    .with_limits(limits);
    if let Some(tls) = tls {
        relay = relay.with_tls(tls);
    }
    tokio::spawn(relay.serve(listener, std::future::pending()));
    (port, book)
}

async fn say(port: u16, request: &str) -> String {
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    tcp.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), tcp.read_to_end(&mut answer))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8(answer).unwrap()
}

async fn connect(port: u16, target: &str) -> String {
    say(
        port,
        &format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n"),
    )
    .await
}

fn through(port: u16) -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::https(format!("http://127.0.0.1:{port}")).unwrap())
        .add_root_certificate(reqwest::Certificate::from_pem(CA.as_bytes()).unwrap())
        .danger_accept_invalid_hostnames(true)
        .build()
        .unwrap()
}

#[tokio::test]
async fn запрос_модуля_доходит_через_любой_прокси_панели() {
    let up = upstream().await;
    for (kind, scheme) in [("socks", "socks5"), ("socks", "socks5h"), ("http", "http")] {
        let fake = serve(kind, Some((USER, SECRET)), Answer::Tunnel, up).await;
        let (port, book) = start(Some(fake.url(scheme, Some((USER, SECRET)))), true).await;
        let answer = through(port)
            .get("https://api.example.com/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(answer, "ok", "{scheme}");
        assert_eq!(
            fake.seen(),
            [Seen {
                target: "1.1.1.1:443".into(),
                credentials: Some((USER.into(), SECRET.into())),
            }],
            "{scheme}"
        );
        assert_eq!(book.lines(), ["bot ok"]);
    }
}

#[tokio::test]
async fn запрос_модуля_доходит_через_прокси_с_tls() {
    let up = upstream().await;
    let fake = serve("http", Some((USER, SECRET)), Answer::Tunnel, up).await;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from_pem_slice(CERT.as_bytes()).unwrap()],
            PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap(),
        )
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tls_port = listener.local_addr().unwrap().port();
    let plain = fake.port;
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(tcp).await {
                    let mut inner = TcpStream::connect(("127.0.0.1", plain)).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut tls, &mut inner).await;
                }
            });
        }
    });
    let proxy = || {
        Proxy::new(
            ProxyServer::parse(&format!("https://localhost:{tls_port}")).unwrap(),
            Some(USER),
            Some(SECRET),
        )
        .unwrap()
    };
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(CA.as_bytes()).unwrap())
        .unwrap();
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .unwrap();
    let trusted = Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Renamed(inner)))
            .with_no_client_auth(),
    );
    let (port, _) = start_with(Some(proxy()), true, Limits::default(), Some(trusted)).await;
    let answer = through(port)
        .get("https://api.example.com/")
        .send()
        .await
        .unwrap();
    assert_eq!(answer.text().await.unwrap(), "ok");
    let (port, book) = start(Some(proxy()), true).await;
    assert!(
        connect(port, "api.example.com:443")
            .await
            .starts_with("HTTP/1.1 502 ")
    );
    assert!(book.lines()[0].contains("проверьте его сертификат"));
}

#[tokio::test]
async fn во_внутреннюю_сеть_и_к_панели_модуль_не_попадает() {
    let up = upstream().await;
    let fake = serve("http", None, Answer::Tunnel, up).await;
    let (port, book) = start(Some(fake.url("http", None)), true).await;
    let targets = [
        "127.0.0.1:443",
        "[::1]:443",
        "[::ffff:127.0.0.1]:443",
        "10.1.2.3:443",
        "172.18.0.2:443",
        "192.168.1.1:443",
        "169.254.169.254:443",
        "100.64.0.1:443",
        "0.0.0.0:443",
        "[fd00:ec2::254]:443",
        "[fe80::1]:443",
        "[64:ff9b::a9fe:a9fe]:443",
        "[2002:7f00:1::]:443",
        "[::7f00:1]:443",
        "localhost:443",
        "postgres:443",
        "app:443",
        "stealthnet-panel:443",
        "metadata.google.internal:443",
        "panel.example.com:443",
        "PANEL.example.com.:443",
        "inside.example.com:443",
        "half.example.com:443",
        "cloud.example.com:443",
        "docker.example.com:443",
    ];
    for target in targets {
        let answer = connect(port, target).await;
        assert!(answer.starts_with("HTTP/1.1 403 "), "{target}: {answer}");
    }
    assert!(fake.seen().is_empty(), "{:?}", fake.seen());
    let lines = book.lines();
    assert_eq!(lines.len(), targets.len());
    assert!(lines.iter().all(|line| line.starts_with("bot false ")));
    assert!(
        lines[21].ends_with("inside.example.com — адрес внутренней сети, через прокси он закрыт")
    );
}

#[tokio::test]
async fn пропускается_только_https_на_порт_443() {
    let up = upstream().await;
    let fake = serve("http", None, Answer::Tunnel, up).await;
    let (port, book) = start(Some(fake.url("http", None)), true).await;
    for (request, status) in [
        ("CONNECT api.example.com:80 HTTP/1.1\r\n\r\n", 403),
        ("CONNECT api.example.com:22 HTTP/1.1\r\n\r\n", 403),
        ("CONNECT 1.1.1.1:8443 HTTP/1.1\r\n\r\n", 403),
        ("GET http://api.example.com/ HTTP/1.1\r\n\r\n", 405),
        ("CONNECT api.example.com HTTP/1.1\r\n\r\n", 400),
        (
            "CONNECT user:pass@api.example.com:443 HTTP/1.1\r\n\r\n",
            400,
        ),
        ("CONNECT api.example.com:99999 HTTP/1.1\r\n\r\n", 400),
        ("привет\r\n\r\n", 400),
    ] {
        let answer = say(port, request).await;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")),
            "{request}: {answer}"
        );
    }
    assert!(fake.seen().is_empty());
    assert_eq!(
        book.lines()[0],
        "bot false модуль открывал api.example.com, порт 80, а прокси пропускает только порт 443"
    );
}

#[tokio::test]
async fn отказ_прокси_назван_а_пароль_нигде_не_виден() {
    let up = upstream().await;
    for (kind, scheme) in [("socks", "socks5"), ("http", "http")] {
        let fake = serve(kind, Some((USER, SECRET)), Answer::Tunnel, up).await;
        let wrong = fake.url(scheme, Some((USER, "не тот пароль")));
        let (port, book) = start(Some(wrong), true).await;
        let answer = connect(port, "api.example.com:443").await;
        assert!(
            answer.starts_with("HTTP/1.1 502 Panel proxy failed\r\n"),
            "{answer}"
        );
        assert_eq!(book.lines(), ["bot true прокси не принял логин или пароль"]);
        for text in [&answer, &book.lines()[0]] {
            assert!(!text.contains(USER) && !text.contains("не тот пароль"));
            assert!(!text.contains("127.0.0.1"));
        }
        let refusing = serve(kind, None, Answer::Refuse, up).await;
        let (port, book) = start(Some(refusing.url(scheme, None)), true).await;
        assert!(
            connect(port, "api.example.com:443")
                .await
                .starts_with("HTTP/1.1 502 ")
        );
        assert!(
            book.lines()[0].contains("прокси"),
            "{scheme}: {:?}",
            book.lines()
        );
    }
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = gone.local_addr().unwrap().port();
    drop(gone);
    let proxy = Proxy::parse(&format!("socks5://127.0.0.1:{dead}")).unwrap();
    let (port, book) = start(Some(proxy), true).await;
    connect(port, "api.example.com:443").await;
    assert_eq!(book.lines(), ["bot true прокси не отвечает"]);
}

#[tokio::test]
async fn без_прокси_и_без_разрешения_соединений_нет() {
    let (port, book) = start(None, true).await;
    let answer = connect(port, "api.example.com:443").await;
    assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
    assert_eq!(
        book.lines(),
        ["bot false прокси панели не задан или выключен"]
    );
    let up = upstream().await;
    let fake = serve("http", None, Answer::Tunnel, up).await;
    let (port, book) = start(Some(fake.url("http", None)), false).await;
    let answer = connect(port, "api.example.com:443").await;
    assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
    assert!(book.lines().is_empty() && fake.seen().is_empty());
}

#[tokio::test]
async fn неизвестное_имя_и_молчаливые_соединения() {
    let up = upstream().await;
    let fake = serve("http", None, Answer::Tunnel, up).await;
    let limits = Limits {
        head: Duration::from_millis(200),
        idle: Duration::from_millis(300),
        ..Limits::default()
    };
    let (port, book) = start_with(Some(fake.url("http", None)), true, limits, None).await;
    for name in ["missing.example.com:443", "empty.example.com:443"] {
        assert!(connect(port, name).await.starts_with("HTTP/1.1 502 "));
    }
    assert_eq!(
        book.lines()[0],
        "bot false сервер панели не нашёл адрес missing.example.com"
    );
    assert_eq!(say(port, "CONNECT api.example.com").await, "");
    assert_eq!(
        connect(port, "api.example.com:443").await,
        "HTTP/1.1 200 Connection established\r\n\r\n"
    );
}
