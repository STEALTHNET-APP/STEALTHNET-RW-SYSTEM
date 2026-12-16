use super::store::{DomainNotice, NoticeKind};
use super::*;
use crate::context::{
    BalanceChange, CoreApi, DomainOrigin, DomainSighting, DomainSightings, Notification,
};
use chrono::{Datelike, TimeZone};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};
use sn_domain::ids::{AdminId, ClientId, SubscriptionId};
use sn_domain::jobs::JobPayload;
use sn_domain::money::{Currency, Money};
use sn_store::Db;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CA: &str = include_str!("testdata/ca.pem");
const INTER: &str = include_str!("testdata/inter.pem");
const FRESH: &str = include_str!("testdata/fresh.pem");
const RENEWED: &str = include_str!("testdata/renewed.pem");
const ENDING: &str = include_str!("testdata/ending.pem");
const OLD: &str = include_str!("testdata/old.pem");
const CHAINED: &str = include_str!("testdata/chained.pem");
const SELFIE: &str = include_str!("testdata/selfie.pem");
const KEY: &str = include_str!("testdata/leaf.key");
const WHOIS_RU: &str = "% TCI Whois Service.\r\n\r\ndomain:        EXAMPLE.RU\r\nregistrar:     TEST-RU\r\npaid-till:     2027-03-15T21:00:00Z\r\nsource:        TCI\r\n";

fn der(pem: &str) -> CertificateDer<'static> {
    CertificateDer::from_pem_slice(pem.as_bytes()).unwrap()
}

fn day(year: i32, month: u32, date: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, date, 9, 0, 0).unwrap()
}

struct TlsStub {
    port: u16,
    hits: Arc<AtomicUsize>,
    chain: Arc<Mutex<Vec<CertificateDer<'static>>>>,
}

async fn tls_stub(chain: Vec<CertificateDer<'static>>) -> TlsStub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let served = Arc::new(Mutex::new(chain));
    let (counter, current) = (hits.clone(), served.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            let chain = current.lock().unwrap().clone();
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    chain,
                    PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap(),
                )
                .unwrap();
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
            tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(tcp).await {
                    let _ = tls.shutdown().await;
                }
            });
        }
    });
    TlsStub {
        port,
        hits,
        chain: served,
    }
}

async fn closed_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

struct WhoisStub {
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
}

async fn whois_stub(answer: &'static str) -> WhoisStub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut line = Vec::new();
                let mut byte = [0u8; 1];
                while !line.ends_with(b"\r\n") && line.len() < 300 {
                    if tcp.read(&mut byte).await.unwrap_or(0) == 0 {
                        break;
                    }
                    line.push(byte[0]);
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&line).trim().to_string());
                let _ = tcp.write_all(answer.as_bytes()).await;
                let _ = tcp.shutdown().await;
            });
        }
    });
    WhoisStub { port, asked }
}

async fn rdap_stub(expires: &str) -> MockServer {
    let server = MockServer::start().await;
    let base = format!("{}/rdap/", server.uri());
    Mock::given(method("GET"))
        .and(path("/dns.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "version": "1.0",
            "services": [[["com", "net"], [base]]]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/rdap/domain/example.com"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "objectClassName": "domain",
            "ldhName": "EXAMPLE.COM",
            "events": [
                {"eventAction": "registration", "eventDate": "2001-01-01T00:00:00Z"},
                {"eventAction": "expiration", "eventDate": expires}
            ],
            "entities": [{
                "roles": ["registrar"],
                "vcardArray": ["vcard", [["version", {}, "text", "4.0"], ["fn", {}, "text", "Test Registrar LLC"]]]
            }]
        })))
        .mount(&server)
        .await;
    server
}

fn probe(rdap: &MockServer, whois_port: u16) -> Probe {
    Probe {
        bootstrap: format!("{}/dns.json", rdap.uri()),
        whois: ("127.0.0.1".to_string(), whois_port),
        local: true,
        roots: vec![der(CA)],
        limit: Duration::from_secs(3),
    }
}

fn local(name: &str, port: u16) -> DomainSighting {
    DomainSighting {
        origin: DomainOrigin::Host,
        detail: Some(format!("хост {name}")),
        name: name.to_string(),
        address: Some("127.0.0.1".to_string()),
        port,
        tls: true,
    }
}

struct DomainsCore {
    enabled: AtomicBool,
    now: Mutex<DateTime<Utc>>,
    sightings: Mutex<Vec<DomainSighting>>,
    config: Mutex<ModuleConfig>,
    probe: Probe,
    asked: AtomicUsize,
}

impl DomainsCore {
    fn new(probe: Probe, now: DateTime<Utc>, sightings: Vec<DomainSighting>) -> Arc<Self> {
        Arc::new(DomainsCore {
            enabled: AtomicBool::new(true),
            now: Mutex::new(now),
            sightings: Mutex::new(sightings),
            config: Mutex::new(ModuleConfig::default()),
            probe,
            asked: AtomicUsize::new(0),
        })
    }

    fn set_now(&self, now: DateTime<Utc>) {
        *self.now.lock().unwrap() = now;
    }
}

#[async_trait]
impl CoreApi for DomainsCore {
    async fn change_balance(&self, _change: BalanceChange) -> Result<Money, ModuleError> {
        Err(ModuleError::NotImplemented("change_balance"))
    }

    async fn add_days(
        &self,
        _id: SubscriptionId,
        _days: u32,
        _reason: &str,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("add_days"))
    }

    async fn notify(
        &self,
        _client_id: ClientId,
        _notification: Notification,
    ) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("notify"))
    }

    async fn enqueue(&self, _job: JobPayload) -> Result<(), ModuleError> {
        Err(ModuleError::NotImplemented("enqueue"))
    }

    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }

    fn module_enabled(&self, module: ModuleId) -> bool {
        module == ModuleId::Domains && self.enabled.load(Ordering::SeqCst)
    }

    fn module_config(&self, module: ModuleId) -> ModuleConfig {
        if module == ModuleId::Domains {
            self.config.lock().unwrap().clone()
        } else {
            ModuleConfig::default()
        }
    }

    async fn domain_sightings(&self) -> Result<DomainSightings, ModuleError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(DomainSightings {
            found: self.sightings.lock().unwrap().clone(),
            problems: Vec::new(),
        })
    }

    fn domain_probe(&self) -> Probe {
        self.probe.clone()
    }
}

fn context(store: &sn_store::Store, core: &Arc<DomainsCore>) -> ModuleContext {
    ModuleContext {
        store: store.clone(),
        core: core.clone(),
        currency: Currency::Rub,
    }
}

async fn notices(store: &sn_store::Store, send: bool, now: DateTime<Utc>) -> Vec<DomainNotice> {
    let mut tx = store.begin().await.unwrap();
    let found = take_notices(&mut tx, send, now).await.unwrap();
    tx.commit().await.unwrap();
    found
}

async fn rows(store: &sn_store::Store) -> Vec<TargetRow> {
    let mut conn = store.conn().await.unwrap();
    store::targets(&mut conn).await.unwrap()
}

fn row<'a>(rows: &'a [TargetRow], name: &str, port: u16) -> &'a TargetRow {
    rows.iter()
        .find(|r| r.name == name && r.port == i32::from(port))
        .unwrap_or_else(|| panic!("нет строки {name}:{port}"))
}

#[test]
fn сертификат_читается_сроки_издатель_и_имена() {
    let facts = cert::facts(der(FRESH).as_ref()).unwrap();
    assert_eq!(
        facts.not_before,
        Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()
    );
    assert_eq!(
        facts.not_after,
        Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap()
    );
    assert_eq!(facts.issuer, "Stand Test Root");
    assert_eq!(facts.names, ["fresh.example.com", "www.fresh.example.com"]);
    assert!(!facts.self_signed);
    let own = cert::facts(der(SELFIE).as_ref()).unwrap();
    assert!(own.self_signed);
    assert_eq!(own.issuer, "selfie.example.com");
    assert_eq!(cert::facts(b"not a certificate"), None);
}

#[test]
fn цепочка_и_имя_проверяются_как_у_клиента() {
    let roots = Arc::new(cert::roots(&[der(CA)]));
    let now = day(2026, 12, 9);
    let trust = |chain: &[&str], name: &str| {
        let chain: Vec<CertificateDer<'static>> = chain.iter().map(|p| der(p)).collect();
        cert::trust(&chain, name, now, roots.clone())
    };
    assert_eq!(trust(&[FRESH], "fresh.example.com"), cert::Trust::Valid);
    assert_eq!(trust(&[FRESH], "www.fresh.example.com"), cert::Trust::Valid);
    assert_eq!(trust(&[FRESH], "other.example.com"), cert::Trust::WrongName);
    assert_eq!(trust(&[OLD], "old.example.com"), cert::Trust::Expired);
    assert_eq!(
        trust(&[SELFIE], "selfie.example.com"),
        cert::Trust::SelfSigned
    );
    assert!(matches!(
        trust(&[CHAINED], "chained.example.com"),
        cert::Trust::Untrusted(text) if text.contains("цепочка неполная")
    ));
    assert_eq!(
        trust(&[CHAINED, INTER], "chained.example.com"),
        cert::Trust::Valid
    );
    let public = Arc::new(cert::roots(&[]));
    assert!(matches!(
        cert::trust(&[der(FRESH)], "fresh.example.com", now, public),
        cert::Trust::Untrusted(_)
    ));
}

#[test]
fn пороги_и_решение_о_сообщении() {
    let thresholds = Thresholds::default();
    let now = day(2026, 12, 9);
    let year = Some(chrono::Duration::days(365));
    assert_eq!(
        thresholds.state(now + chrono::Duration::days(20), now, year),
        State::Ok
    );
    assert_eq!(
        thresholds.state(now + chrono::Duration::days(14), now, year),
        State::Soon
    );
    assert_eq!(
        thresholds.state(now + chrono::Duration::days(3), now, year),
        State::Urgent
    );
    assert_eq!(thresholds.state(now, now, year), State::Expired);
    let week = Some(chrono::Duration::days(6));
    assert_eq!(
        thresholds.state(now + chrono::Duration::days(2), now, week),
        State::Ok
    );
    assert_eq!(
        thresholds.state(now + chrono::Duration::hours(30), now, week),
        State::Urgent
    );
    assert_eq!(judge::decide(State::Soon, 0), (Some(Notice::Worse), 1));
    assert_eq!(judge::decide(State::Soon, 1), (None, 1));
    assert_eq!(judge::decide(State::Urgent, 1), (Some(Notice::Worse), 2));
    assert_eq!(judge::decide(State::Ok, 2), (Some(Notice::Fixed), 0));
    assert_eq!(judge::decide(State::Ok, 0), (None, 0));
    assert_eq!(judge::decide(State::Failed, 2), (None, 2));
    assert_eq!(judge::decide(State::Soon, 3), (None, 1));
}

#[test]
fn имена_доменов_и_кандидаты_регистрации() {
    assert_eq!(
        names::domain(" Panel.Example.COM. ").as_deref(),
        Some("panel.example.com")
    );
    assert_eq!(
        names::domain("пример.рф").as_deref(),
        Some("xn--e1afmkfd.xn--p1ai")
    );
    for bad in [
        "10.0.0.1",
        "localhost",
        "node.local",
        "a..b",
        "-x.com",
        "x.com/path",
        "user@x.com",
        "",
    ] {
        assert_eq!(names::domain(bad), None, "{bad}");
    }
    assert_eq!(
        names::endpoint("https://Shop.Example.com:8443/path"),
        Some(("shop.example.com".to_string(), 8443))
    );
    assert_eq!(
        names::endpoint("example.com"),
        Some(("example.com".to_string(), 443))
    );
    assert_eq!(names::endpoint("example.com:0"), None);
    assert_eq!(
        names::candidates("a.b.example.com"),
        ["example.com", "b.example.com"]
    );
    assert_eq!(names::candidates("shop.example.co.uk"), ["example.co.uk"]);
    assert_eq!(names::candidates("example.ru"), ["example.ru"]);
    assert_eq!(names::shown("xn--e1afmkfd.xn--p1ai"), "пример.рф");
    assert!(names::covers("example.com", "a.example.com"));
    assert!(names::covers("example.com", "example.com"));
    assert!(!names::covers("example.com", "badexample.com"));
}

#[test]
fn ответы_rdap_и_whois_разбираются() {
    let raw = serde_json::json!({
        "events": [
            {"eventAction": "expiration", "eventDate": "2027-05-01T10:00:00Z"},
            {"eventAction": "last changed", "eventDate": "2026-05-01T10:00:00Z"}
        ],
        "entities": [{"roles": ["registrar"], "vcardArray": ["vcard", [["fn", {}, "text", "Reg Inc"]]]}]
    });
    assert_eq!(
        rdap::parse(raw.to_string().as_bytes()),
        Some(Lookup::Found {
            expires_at: Some(Utc.with_ymd_and_hms(2027, 5, 1, 10, 0, 0).unwrap()),
            registrar: Some("Reg Inc".into()),
        })
    );
    assert_eq!(
        rdap::parse(b"{}"),
        Some(Lookup::Found {
            expires_at: None,
            registrar: None
        })
    );
    assert_eq!(
        whois::parse(WHOIS_RU),
        Lookup::Found {
            expires_at: Some(Utc.with_ymd_and_hms(2027, 3, 15, 21, 0, 0).unwrap()),
            registrar: Some("TEST-RU".into()),
        }
    );
    assert_eq!(
        whois::parse("No entries found for the selected source(s).\n"),
        Lookup::Missing
    );
    assert!(matches!(whois::parse("garbage"), Lookup::Failed(_)));
}

#[test]
fn настройки_порогов_проверяются() {
    let module = DomainsModule;
    let config = |pairs: &[(&str, &str)]| {
        ModuleConfig(
            pairs
                .iter()
                .map(|(k, v)| {
                    (
                        (*k).to_string(),
                        serde_json::Value::String((*v).to_string()),
                    )
                })
                .collect(),
        )
    };
    assert!(module.validate_config(&config(&[])).is_ok());
    assert!(
        module
            .validate_config(&config(&[("soon", "30"), ("urgent", "7")]))
            .is_ok()
    );
    assert!(
        module
            .validate_config(&config(&[("soon", "5"), ("urgent", "5")]))
            .is_err()
    );
    assert!(module.validate_config(&config(&[("soon", "200")])).is_err());
    assert!(module.validate_config(&config(&[("urgent", "0")])).is_err());
    let settings = Settings::from_config(&config(&[("soon", "30"), ("urgent", "7")]));
    assert_eq!(
        settings.thresholds,
        Thresholds {
            soon: 30,
            urgent: 7
        }
    );
    assert_eq!(
        Settings::from_config(&ModuleConfig::default()).thresholds,
        Thresholds::default()
    );
    assert!(!ModuleId::Domains.info().enabled_by_default);
}

#[tokio::test]
async fn состояния_сертификатов_на_своём_tls_сервере() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let fresh = tls_stub(vec![der(FRESH)]).await;
    let ending = tls_stub(vec![der(ENDING)]).await;
    let old = tls_stub(vec![der(OLD)]).await;
    let selfie = tls_stub(vec![der(SELFIE)]).await;
    let short = tls_stub(vec![der(CHAINED)]).await;
    let full = tls_stub(vec![der(CHAINED), der(INTER)]).await;
    let closed = closed_port().await;
    let rdap = rdap_stub("2026-12-19T00:00:00Z").await;
    let whois = whois_stub(WHOIS_RU).await;
    let now = day(2026, 12, 9);
    let core = DomainsCore::new(
        probe(&rdap, whois.port),
        now,
        vec![
            local("fresh.example.com", fresh.port),
            local("wrong.example.com", fresh.port),
            local("ending.example.com", ending.port),
            local("old.example.com", old.port),
            local("selfie.example.com", selfie.port),
            local("chained.example.com", short.port),
            local("chained.example.com", full.port),
            local("closed.example.com", closed),
        ],
    );
    let ctx = context(&db.store, &core);
    assert!(round(&ctx, &core.probe).await.unwrap());
    let rows = rows(&db.store).await;
    assert_eq!(rows.len(), 8);
    let fresh_row = row(&rows, "fresh.example.com", fresh.port);
    assert_eq!(fresh_row.state(), State::Ok);
    assert_eq!(fresh_row.issuer.as_deref(), Some("Stand Test Root"));
    assert_eq!(
        fresh_row.not_after,
        Some(Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap())
    );
    assert_eq!(
        fresh_row.names.0,
        ["fresh.example.com", "www.fresh.example.com"]
    );
    let wrong = row(&rows, "wrong.example.com", fresh.port);
    assert_eq!(wrong.state(), State::Invalid);
    assert!(
        wrong
            .problem
            .as_deref()
            .unwrap()
            .contains("fresh.example.com")
    );
    assert_eq!(
        row(&rows, "ending.example.com", ending.port).state(),
        State::Soon
    );
    assert_eq!(
        row(&rows, "old.example.com", old.port).state(),
        State::Expired
    );
    let own = row(&rows, "selfie.example.com", selfie.port);
    assert_eq!(own.state(), State::Invalid);
    assert!(own.problem.as_deref().unwrap().contains("самоподписанный"));
    let half = row(&rows, "chained.example.com", short.port);
    assert_eq!(half.state(), State::Invalid);
    assert!(
        half.problem
            .as_deref()
            .unwrap()
            .contains("цепочка неполная")
    );
    assert_eq!(
        row(&rows, "chained.example.com", full.port).state(),
        State::Ok
    );
    let shut = row(&rows, "closed.example.com", closed);
    assert_eq!(shut.state(), State::Failed);
    assert_eq!(
        shut.problem.as_deref(),
        Some(format!("порт {closed} закрыт").as_str())
    );
    let registrations = {
        let mut conn = db.store.conn().await.unwrap();
        store::registrations(&mut conn).await.unwrap()
    };
    assert_eq!(registrations.len(), 1);
    assert_eq!(registrations[0].domain, "example.com");
    assert_eq!(State::parse(&registrations[0].state), State::Soon);
    assert_eq!(
        registrations[0].registrar.as_deref(),
        Some("Test Registrar LLC")
    );
    assert_eq!(registrations[0].source.as_deref(), Some("rdap"));
    assert!(whois.asked.lock().unwrap().is_empty());
    let sent = notices(&db.store, true, now).await;
    let mut seen: Vec<(NoticeKind, String, State)> = sent
        .iter()
        .map(|n| (n.kind.clone(), n.name.clone(), n.state))
        .collect();
    seen.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then(format!("{:?}", a.0).cmp(&format!("{:?}", b.0)))
    });
    assert_eq!(
        seen,
        vec![
            (
                NoticeKind::Certificate,
                "chained.example.com".into(),
                State::Invalid
            ),
            (
                NoticeKind::Certificate,
                "ending.example.com".into(),
                State::Soon
            ),
            (NoticeKind::Registration, "example.com".into(), State::Soon),
            (
                NoticeKind::Certificate,
                "old.example.com".into(),
                State::Expired
            ),
            (
                NoticeKind::Certificate,
                "selfie.example.com".into(),
                State::Invalid
            ),
            (
                NoticeKind::Certificate,
                "wrong.example.com".into(),
                State::Invalid
            ),
        ]
    );
    assert!(sent.iter().all(|n| n.notice == Notice::Worse));
    assert_eq!(sent[0].state, State::Expired);
    let chained = sent
        .iter()
        .find(|n| n.name == "chained.example.com")
        .unwrap();
    assert_eq!(chained.target, Some(format!("127.0.0.1:{}", short.port)));
    assert_eq!(
        chained.sources[0].detail.as_deref(),
        Some("хост chained.example.com")
    );
    assert!(notices(&db.store, true, now).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn тревога_по_домену_не_чаще_порога() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let server = tls_stub(vec![der(FRESH)]).await;
    let rdap = rdap_stub("2028-06-01T00:00:00Z").await;
    let whois = whois_stub(WHOIS_RU).await;
    let start = day(2026, 12, 15);
    let core = DomainsCore::new(
        probe(&rdap, whois.port),
        start,
        vec![local("fresh.example.com", server.port)],
    );
    let ctx = context(&db.store, &core);
    let mut log: Vec<(u32, u32, Notice, State)> = Vec::new();
    let mut rounds = 0;
    for offset in 0..22 {
        let mut now = start + chrono::Duration::days(offset);
        if now.date_naive() == day(2027, 1, 2).date_naive() {
            *server.chain.lock().unwrap() = vec![der(RENEWED)];
        }
        core.set_now(now);
        if round(&ctx, &core.probe).await.unwrap() {
            rounds += 1;
        }
        for minutes in [1, 30] {
            core.set_now(now + chrono::Duration::minutes(minutes));
            assert!(!round(&ctx, &core.probe).await.unwrap());
        }
        if now.date_naive() == day(2026, 12, 20).date_naive() {
            now += chrono::Duration::hours(5);
            core.set_now(now);
            {
                let mut conn = db.store.conn().await.unwrap();
                store::request(&mut conn, now).await.unwrap();
            }
            assert!(round(&ctx, &core.probe).await.unwrap());
            rounds += 1;
            assert!(!round(&ctx, &core.probe).await.unwrap());
        }
        for notice in notices(&db.store, true, now).await {
            log.push((now.month(), now.day(), notice.notice, notice.state));
        }
    }
    assert_eq!(
        log,
        vec![
            (12, 18, Notice::Worse, State::Soon),
            (12, 29, Notice::Worse, State::Urgent),
            (1, 1, Notice::Worse, State::Expired),
            (1, 2, Notice::Fixed, State::Ok),
        ]
    );
    assert!(rounds >= 21, "{rounds}");
    assert_eq!(core.asked.load(Ordering::SeqCst), rounds);
    assert_eq!(server.hits.load(Ordering::SeqCst), rounds);
    let rows = rows(&db.store).await;
    assert_eq!(
        rows[0].not_after,
        Some(Utc.with_ymd_and_hms(2027, 12, 20, 0, 0, 0).unwrap())
    );
    assert_eq!(rows[0].alerted, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn выключенный_модуль_не_ходит_наружу() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let server = tls_stub(vec![der(FRESH)]).await;
    let rdap = rdap_stub("2028-06-01T00:00:00Z").await;
    let whois = whois_stub(WHOIS_RU).await;
    let now = day(2026, 12, 9);
    let core = DomainsCore::new(
        probe(&rdap, whois.port),
        now,
        vec![
            local("fresh.example.com", server.port),
            DomainSighting {
                origin: DomainOrigin::Panel,
                detail: None,
                name: "panel.example.ru".into(),
                address: None,
                port: 443,
                tls: false,
            },
        ],
    );
    core.enabled.store(false, Ordering::SeqCst);
    let ctx = context(&db.store, &core);
    DomainsModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    assert!(!round(&ctx, &core.probe).await.unwrap());
    {
        let mut conn = db.store.conn().await.unwrap();
        store::request(&mut conn, now).await.unwrap();
    }
    DomainsModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    assert!(whois.asked.lock().unwrap().is_empty());
    assert!(rdap.received_requests().await.unwrap().is_empty());
    assert_eq!(core.asked.load(Ordering::SeqCst), 0);
    assert!(rows(&db.store).await.is_empty());
    {
        let mut conn = db.store.conn().await.unwrap();
        assert_eq!(store::round(&mut conn).await.unwrap().checked_at, None);
    }
    let registry = crate::registry::ModuleRegistry::new(crate::catalog::all()).unwrap();
    assert!(!registry.is_enabled(ModuleId::Domains));

    core.enabled.store(true, Ordering::SeqCst);
    DomainsModule.run_task(&ctx, CHECK_TASK).await.unwrap();
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(*whois.asked.lock().unwrap(), ["example.ru"]);
    assert!(!rdap.received_requests().await.unwrap().is_empty());
    let registrations = {
        let mut conn = db.store.conn().await.unwrap();
        store::registrations(&mut conn).await.unwrap()
    };
    let ru = registrations
        .iter()
        .find(|r| r.domain == "example.ru")
        .unwrap();
    assert_eq!(ru.source.as_deref(), Some("whois"));
    assert_eq!(ru.registrar.as_deref(), Some("TEST-RU"));
    assert_eq!(
        ru.expires_at,
        Some(Utc.with_ymd_and_hms(2027, 3, 15, 21, 0, 0).unwrap())
    );
    assert_eq!(State::parse(&ru.state), State::Ok);
    db.cleanup().await;
}

#[tokio::test]
async fn внутренние_адреса_не_проверяются_без_разрешения() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let server = tls_stub(vec![der(FRESH)]).await;
    let rdap = rdap_stub("2028-06-01T00:00:00Z").await;
    let whois = whois_stub(WHOIS_RU).await;
    let mut live = probe(&rdap, whois.port);
    live.local = false;
    let core = DomainsCore::new(
        live.clone(),
        day(2026, 12, 9),
        vec![local("fresh.example.com", server.port)],
    );
    let ctx = context(&db.store, &core);
    assert!(round(&ctx, &live).await.unwrap());
    let rows = rows(&db.store).await;
    assert_eq!(rows[0].state(), State::Skipped);
    assert!(
        rows[0]
            .problem
            .as_deref()
            .unwrap()
            .contains("внутреннюю сеть")
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    assert!(rdap.received_requests().await.unwrap().is_empty());
    db.cleanup().await;
}

fn principal(admin_id: AdminId, permissions: Vec<Permission>, key: Option<i64>) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role: AdminRole::Owner,
        permissions,
        session_id: 1,
        api_key: key,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

async fn boss(store: &sn_store::Store) -> AdminPrincipal {
    let mut conn = store.conn().await.unwrap();
    let id = conn
        .admins()
        .create(&sn_store::NewAdmin {
            email: "owner@example.com".into(),
            password_hash: "x".into(),
            role: AdminRole::Owner,
            must_change_password: false,
        })
        .await
        .unwrap()
        .id;
    principal(id, Vec::new(), None)
}

async fn call(
    router: &axum::Router,
    uri: &str,
    body: Option<serde_json::Value>,
    who: &AdminPrincipal,
) -> (axum::http::StatusCode, serde_json::Value) {
    use tower::ServiceExt;
    let request = match body {
        Some(body) => axum::http::Request::post(uri)
            .header("content-type", "application/json")
            .extension(who.clone())
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
        None => axum::http::Request::get(uri)
            .extension(who.clone())
            .body(axum::body::Body::empty())
            .unwrap(),
    };
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn оператор_добавляет_скрывает_и_возвращает_домены() {
    use axum::http::StatusCode;
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let rdap = rdap_stub("2028-06-01T00:00:00Z").await;
    let core = DomainsCore::new(probe(&rdap, 9), day(2026, 12, 9), Vec::new());
    let ctx = context(&db.store, &core);
    let boss = boss(&db.store).await;
    let owner_id = boss.admin_id;
    let stranger = principal(owner_id, vec![Permission::Marketing], Some(1));
    let router = routes::admin(ctx.clone());
    let (status, _) = call(&router, "/status", None, &stranger).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &router,
        "/domains",
        Some(serde_json::json!({"address": "shop.example.com"})),
        &stranger,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for bad in ["10.0.0.1", "localhost", "panel.local", "x.com:70000"] {
        let (status, _) = call(
            &router,
            "/domains",
            Some(serde_json::json!({"address": bad})),
            &boss,
        )
        .await;
        assert!(status.is_client_error(), "{bad}: {status}");
    }
    let (status, view) = call(
        &router,
        "/domains",
        Some(serde_json::json!({"address": "https://Shop.Example.com:8443/path"})),
        &boss,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["targets"][0]["name"], "shop.example.com");
    assert_eq!(view["targets"][0]["port"], 8443);
    assert_eq!(view["targets"][0]["manual"], true);
    assert_eq!(view["round"]["waiting"], true);
    assert_eq!(view["soon"], 14);
    let (status, view) = call(
        &router,
        "/hidden",
        Some(serde_json::json!({"name": "shop.example.com"})),
        &boss,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["targets"].as_array().unwrap().len(), 0);
    assert_eq!(view["hidden"][0]["name"], "shop.example.com");
    let (status, view) = call(
        &router,
        "/hidden/remove",
        Some(serde_json::json!({"name": "shop.example.com"})),
        &boss,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["targets"].as_array().unwrap().len(), 1);
    let (status, view) = call(
        &router,
        "/domains/remove",
        Some(serde_json::json!({"name": "shop.example.com", "port": 8443})),
        &boss,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["targets"].as_array().unwrap().len(), 0);
    let (status, view) = call(&router, "/check", Some(serde_json::json!({})), &boss).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["waiting"], true);
    let actions: Vec<String> = {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query_scalar("SELECT action FROM audit_log ORDER BY id")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(
        actions,
        [
            routes::ADDED_AUDIT,
            routes::HIDDEN_AUDIT,
            routes::SHOWN_AUDIT,
            routes::REMOVED_AUDIT
        ]
    );
    assert!(rdap.received_requests().await.unwrap().is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn скрытый_домен_прячет_все_адреса_и_регистрацию() {
    use axum::http::StatusCode;
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let server = tls_stub(vec![der(FRESH)]).await;
    let rdap = rdap_stub("2028-06-01T00:00:00Z").await;
    let whois = whois_stub(WHOIS_RU).await;
    let now = day(2026, 12, 9);
    let core = DomainsCore::new(
        probe(&rdap, whois.port),
        now,
        vec![
            local("fresh.example.com", server.port),
            DomainSighting {
                origin: DomainOrigin::Host,
                detail: Some("NL-1".into()),
                name: "vm12.hoster.example.net".into(),
                address: None,
                port: 443,
                tls: false,
            },
        ],
    );
    let ctx = context(&db.store, &core);
    assert!(round(&ctx, &core.probe).await.unwrap());
    let asked = |requests: &[wiremock::Request], domain: &str| {
        requests
            .iter()
            .filter(|r| r.url.path() == format!("/rdap/domain/{domain}"))
            .count()
    };
    let first = rdap.received_requests().await.unwrap();
    assert_eq!(asked(&first, "example.net"), 1);
    let boss = boss(&db.store).await;
    let router = routes::admin(ctx.clone());
    let (_, view) = call(&router, "/status", None, &boss).await;
    let domains: Vec<&str> = view["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["domain"].as_str().unwrap())
        .collect();
    assert_eq!(domains, ["example.com", "example.net"]);
    assert_eq!(view["targets"].as_array().unwrap().len(), 2);

    let (status, view) = call(
        &router,
        "/hidden",
        Some(serde_json::json!({"name": "example.net"})),
        &boss,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<&str> = view["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["fresh.example.com"]);
    assert_eq!(view["registrations"].as_array().unwrap().len(), 1);
    assert_eq!(view["hidden"][0]["name"], "example.net");

    let (status, view) = call(
        &router,
        "/domains",
        Some(serde_json::json!({"address": "shop.example.net"})),
        &boss,
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    assert!(
        view.to_string()
            .contains("Домен example.net скрыт вместе со всеми поддоменами"),
        "{view}"
    );
    let (status, view) = call(
        &router,
        "/domains",
        Some(serde_json::json!({"address": "example.net"})),
        &boss,
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    assert!(
        view.to_string()
            .contains("Домен example.net скрыт. Сначала"),
        "{view}"
    );

    core.set_now(now + chrono::Duration::days(1));
    assert!(round(&ctx, &core.probe).await.unwrap());
    let second = rdap.received_requests().await.unwrap();
    assert_eq!(asked(&second, "example.net"), 1);
    assert!(asked(&second, "example.com") >= 2);
    assert_eq!(rows(&db.store).await.len(), 1);

    let (status, view) = call(
        &router,
        "/hidden/remove",
        Some(serde_json::json!({"name": "example.net"})),
        &boss,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["targets"].as_array().unwrap().len(), 2);
    assert_eq!(view["hidden"].as_array().unwrap().len(), 0);
    db.cleanup().await;
}
