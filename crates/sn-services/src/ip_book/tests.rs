use super::{Book, BookError, Source};
use crate::{EnvFallbacks, FixedClock, ServiceDeps, Services};
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_modules::{CoreApi, IpNetwork, ModuleRegistry, NetworkKind};
use sn_payments::ProviderRegistry;
use sn_store::Db;
use sn_store::testing::{TestDb, test_store};
use std::io::Write;
use std::net::IpAddr;
use std::sync::Arc;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TABLE: &str = "192.0.2.0\t192.0.2.127\t64500\tRU\tHOME-AS PJSC Rostelecom\n\
192.0.2.128\t192.0.2.255\t64500\tRU\tHOME-AS PJSC Rostelecom\n\
192.0.3.0\t192.0.3.255\t0\tNone\tNot routed\n\
198.51.100.0\t198.51.100.255\t64501\tDE\tHOSTER-AS Example Hosting GmbH\n\
203.0.113.0\t203.0.113.255\t64502\tEU\tMOBILE-AS Example Mobile Ltd\n\
2001:db8::\t2001:db8:ffff:ffff:ffff:ffff:ffff:ffff\t64500\tRU\tHOME-AS PJSC Rostelecom\n\
2001:db9::\t2001:db9:ffff:ffff:ffff:ffff:ffff:ffff\t64503\tkz\tKZ-AS JSC Kazakhtelecom\n";

fn start() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
}

fn ip(raw: &str) -> IpAddr {
    raw.parse().unwrap()
}

fn packed(text: &str) -> Vec<u8> {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    out.write_all(text.as_bytes()).unwrap();
    out.finish().unwrap()
}

fn services(db: &TestDb, clock: Arc<FixedClock>, url: &str) -> Services {
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::catalog_only()),
        secrets: None,
        clock,
        env: EnvFallbacks::default(),
    });
    services.set_ip_book_source(Source {
        url: format!("{url}/ip.tsv.gz"),
        min_ranges: 3,
    });
    services
}

async fn serve(server: &MockServer, response: ResponseTemplate) {
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/ip.tsv.gz"))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn asked(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

fn table() -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("etag", "\"one\"")
        .insert_header("last-modified", "Sun, 01 Nov 2026 09:38:50 GMT")
        .set_body_bytes(packed(TABLE))
}

async fn one(services: &Services, raw: &str) -> IpNetwork {
    services
        .ip_book()
        .networks(&[ip(raw)])
        .await
        .unwrap()
        .remove(0)
}

#[test]
fn сеть_находится_по_адресу() {
    let book = Book::parse(TABLE.as_bytes()).unwrap();
    assert_eq!(book.ranges(), 5);
    assert_eq!(book.networks(), 4);
    for raw in ["192.0.2.0", "192.0.2.200", "::ffff:192.0.2.255"] {
        assert_eq!(
            book.network(ip(raw)),
            IpNetwork {
                asn: Some(64500),
                name: Some("Ростелеком".into()),
                country: Some("RU".into()),
                kind: NetworkKind::Home,
            },
            "{raw}"
        );
    }
    assert_eq!(book.network(ip("2001:db8:1::1")).asn, Some(64500));
    let kazakh = book.network(ip("2001:db9::1"));
    assert_eq!(kazakh.country.as_deref(), Some("KZ"));
    assert_eq!(book.network(ip("198.51.100.20")).kind, NetworkKind::Hosting);
    let mobile = book.network(ip("203.0.113.1"));
    assert_eq!((mobile.kind, mobile.country), (NetworkKind::Mobile, None));
    for raw in ["192.0.3.1", "192.0.1.255", "8.8.8.8", "2001:dba::1", "::2"] {
        assert_eq!(book.network(ip(raw)), IpNetwork::default(), "{raw}");
    }
    assert_eq!(book.network(ip("192.168.0.1")).kind, NetworkKind::Private);
    assert_eq!(
        Book::default().network(ip("192.0.2.1")),
        IpNetwork::default()
    );
}

#[test]
fn у_магистральных_сетей_страна_не_указывается() {
    let book = Book::parse(
        "192.0.2.0\t192.0.2.255\t3356\tUS\tLEVEL3 - Level 3 Parent, LLC\n\
         198.51.100.0\t198.51.100.255\t14593\tUS\tSPACEX-STARLINK - Space Exploration Technologies\n"
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(book.network(ip("192.0.2.1")).country, None);
    let starlink = book.network(ip("198.51.100.1"));
    assert_eq!(
        (starlink.country, starlink.kind),
        (None, NetworkKind::Mobile)
    );
}

#[test]
fn перекрытия_и_беспорядок_в_файле_не_мешают_поиску() {
    let book = Book::parse(
        "198.51.100.0\t198.51.100.255\t2\tDE\tB\n\
         192.0.2.0\t192.0.2.200\t1\tRU\tA\n\
         192.0.2.100\t192.0.2.255\t3\tFR\tC\n\
         192.0.2.10\t192.0.2.20\t4\tIT\tD\n"
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(book.network(ip("192.0.2.15")).asn, Some(1));
    assert_eq!(book.network(ip("192.0.2.200")).asn, Some(1));
    assert_eq!(book.network(ip("192.0.2.201")).asn, Some(3));
    assert_eq!(book.network(ip("198.51.100.5")).asn, Some(2));
}

#[test]
fn непонятный_файл_отклоняется() {
    assert_eq!(Book::parse("".as_bytes()).unwrap_err(), BookError::Unknown);
    assert_eq!(
        Book::parse("<html>доступ закрыт</html>\n".as_bytes()).unwrap_err(),
        BookError::Unknown
    );
    assert_eq!(Book::read(b"not a gzip").unwrap_err(), BookError::Broken);
    let mut cut = packed(&TABLE.repeat(50));
    cut.truncate(cut.len() / 2);
    assert_eq!(Book::read(&cut).unwrap_err(), BookError::Broken);
}

#[tokio::test]
async fn без_базы_панель_работает_и_наружу_сама_не_ходит() {
    let Some(db) = test_store().await else { return };
    let server = MockServer::start().await;
    serve(&server, table()).await;
    let services = services(&db, Arc::new(FixedClock::new(start())), &server.uri());
    assert_eq!(one(&services, "192.0.2.1").await, IpNetwork::default());
    assert_eq!(one(&services, "10.0.0.1").await.kind, NetworkKind::Private);
    assert!(services.ip_book().networks(&[]).await.unwrap().is_empty());
    let state = services.ip_book().state().await.unwrap();
    assert!(!state.ready);
    assert_eq!(state.problem, None);
    assert_eq!(asked(&server).await, 0);
}

#[tokio::test]
async fn база_загружается_раз_в_неделю_и_видна_всем_копиям_панели() {
    let Some(db) = test_store().await else { return };
    let server = MockServer::start().await;
    serve(&server, table()).await;
    let clock = Arc::new(FixedClock::new(start()));
    let services = services(&db, clock.clone(), &server.uri());
    let state = CoreApi::refresh_ip_book(&services).await.unwrap();
    assert!(state.ready);
    assert_eq!((state.ranges, state.networks), (5, 4));
    assert_eq!(state.loaded_at, Some(start()));
    assert_eq!(
        state.published_at,
        Some(Utc.with_ymd_and_hms(2026, 11, 1, 9, 38, 50).unwrap())
    );
    let found = CoreApi::ip_networks(&services, &[ip("203.0.113.1"), ip("192.0.2.1")])
        .await
        .unwrap();
    assert_eq!(found[0].kind, NetworkKind::Mobile);
    assert_eq!(found[1].name.as_deref(), Some("Ростелеком"));

    clock.set(start() + Duration::days(6));
    services.ip_book().refresh().await.unwrap();
    assert_eq!(asked(&server).await, 1);

    let other = self::services(&db, clock.clone(), "http://127.0.0.1:9");
    assert_eq!(one(&other, "192.0.2.1").await.asn, Some(64500));

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/ip.tsv.gz"))
        .and(header("if-none-match", "\"one\""))
        .respond_with(ResponseTemplate::new(304))
        .mount(&server)
        .await;
    clock.set(start() + Duration::days(7));
    let state = services.ip_book().refresh().await.unwrap();
    assert_eq!(state.loaded_at, Some(start()));
    assert_eq!(state.problem, None);
    assert_eq!(asked(&server).await, 1);
    services.ip_book().refresh().await.unwrap();
    assert_eq!(asked(&server).await, 1);
    let agent = server.received_requests().await.unwrap()[0]
        .headers
        .get("user-agent")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(agent.starts_with("stealthnet/"), "{agent}");
}

#[tokio::test]
async fn сбой_загрузки_оставляет_прежнюю_базу() {
    let Some(db) = test_store().await else { return };
    let server = MockServer::start().await;
    let clock = Arc::new(FixedClock::new(start()));
    let services = services(&db, clock.clone(), &server.uri());

    serve(&server, ResponseTemplate::new(503)).await;
    let state = services.ip_book().refresh().await.unwrap();
    assert!(!state.ready);
    assert_eq!(
        state.problem.as_deref(),
        Some("сервер базы сетей ответил 503")
    );
    services.ip_book().refresh().await.unwrap();
    assert_eq!(asked(&server).await, 1);

    serve(&server, table()).await;
    clock.set(start() + Duration::hours(1));
    let state = services.ip_book().refresh().await.unwrap();
    assert!(state.ready);
    assert_eq!(state.problem, None);

    let mut due = start() + Duration::hours(1) + Duration::days(7);
    for (body, problem) in [
        (
            packed("192.0.2.0\t192.0.2.255\t1\tRU\tA\n"),
            "в файле базы сетей слишком мало записей",
        ),
        (b"<html></html>".to_vec(), "файл базы сетей не читается"),
        (
            packed("<html></html>"),
            "файл базы сетей в незнакомом формате",
        ),
    ] {
        serve(&server, ResponseTemplate::new(200).set_body_bytes(body)).await;
        clock.set(due);
        let state = services.ip_book().refresh().await.unwrap();
        assert!(state.ready);
        assert_eq!(state.problem.as_deref(), Some(problem));
        assert_eq!(one(&services, "192.0.2.1").await.asn, Some(64500));
        due += Duration::hours(6);
    }

    let restarted = self::services(&db, clock, "http://127.0.0.1:9");
    assert_eq!(one(&restarted, "192.0.2.1").await.asn, Some(64500));
}

#[tokio::test]
async fn испорченная_запись_в_базе_не_ломает_панель() {
    let Some(db) = test_store().await else { return };
    let clock = Arc::new(FixedClock::new(start()));
    let services = services(&db, clock, "http://127.0.0.1:9");
    let mut conn = db.store.conn().await.unwrap();
    conn.ip_book()
        .save(&sn_store::NewIpBook {
            data: b"junk",
            source: "x",
            etag: None,
            published_at: None,
            loaded_at: start(),
            ranges: 1,
            networks: 1,
            next_check_at: start(),
        })
        .await
        .unwrap();
    drop(conn);
    assert_eq!(one(&services, "192.0.2.1").await, IpNetwork::default());
}

#[test]
fn книга_на_полмиллиона_сетей_занимает_немного_памяти() {
    let mut text = String::with_capacity(40 * 1024 * 1024);
    for i in 0..500_000u32 {
        let start = std::net::Ipv4Addr::from(0x0100_0000 + i * 256);
        let end = std::net::Ipv4Addr::from(0x0100_0000 + i * 256 + 255);
        text.push_str(&format!(
            "{start}\t{end}\t{}\tRU\tNET-{}-AS Example Provider Network {} Ltd\n",
            1 + i % 87_000,
            i % 87_000,
            i % 87_000
        ));
    }
    for i in 0..100_000u128 {
        let start = std::net::Ipv6Addr::from((0x2a00_u128 << 112) + (i << 80));
        let end = std::net::Ipv6Addr::from((0x2a00_u128 << 112) + (i << 80) + (1 << 80) - 1);
        text.push_str(&format!(
            "{start}\t{end}\t{}\tRU\tNET-{}-AS Example Provider Network {} Ltd\n",
            1 + i % 87_000,
            i % 87_000,
            i % 87_000
        ));
    }
    let book = Book::parse(text.as_bytes()).unwrap();
    assert_eq!(book.ranges(), 600_000);
    let megabytes = book.bytes() / (1024 * 1024);
    assert!(megabytes <= 24, "{megabytes} МБ");
    assert_eq!(book.network(ip("1.0.0.1")).asn, Some(1));
    assert_eq!(book.network(ip("2a00::1")).asn, Some(1));
}
