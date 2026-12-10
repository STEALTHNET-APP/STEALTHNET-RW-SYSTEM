use super::*;
use crate::sockets::Info;

const KB: u64 = 1024;

fn seen(id: u64, remote: &str, info: Info) -> Seen {
    Seen {
        id,
        port: 443,
        remote: remote.parse().unwrap(),
        open: true,
        info,
    }
}

fn calm(acked: u64) -> Info {
    Info {
        acked,
        sent: u32::try_from(acked / 1000).unwrap(),
        rtt_us: 50_000,
        rate: 3_000_000,
        ..Info::default()
    }
}

fn stuck(acked: u64) -> Info {
    Info {
        unacked: 8,
        retries: 5,
        silent_ms: 25_000,
        ..calm(acked)
    }
}

fn watching(ports: &[u16]) -> Quality {
    let mut quality = Quality::default();
    quality.watch(ports, Instant::now());
    quality
}

fn minute(quality: &mut Quality, seen: &[Seen]) {
    quality.begin();
    for one in seen {
        quality.record(one);
    }
    quality.end();
}

fn rows(quality: &mut Quality) -> Vec<String> {
    quality
        .take()
        .iter()
        .flat_map(|body| {
            let inner = body.split_once("\"rows\":[").unwrap().1;
            inner
                .strip_suffix("]}")
                .unwrap()
                .split("],[")
                .map(|row| row.trim_matches(['[', ']']).to_string())
                .filter(|row| !row.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn fields(row: &str) -> Vec<i64> {
    row.split(',').skip(1).map(|n| n.parse().unwrap()).collect()
}

#[test]
fn первый_взгляд_только_запоминает() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[seen(1, "203.0.113.7", calm(900_000_000))]);
    assert!(rows(&mut quality).is_empty());
    minute(&mut quality, &[seen(1, "203.0.113.7", calm(901_000_000))]);
    assert_eq!(
        rows(&mut quality),
        vec!["\"203.0.113.0\",1,1,1000,0,1,14914,1,10820,0,0"]
    );
    minute(&mut quality, &[seen(1, "203.0.113.7", calm(901_000_000))]);
    assert!(rows(&mut quality).is_empty());
}

#[test]
fn полный_адрес_клиента_не_уходит() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    minute(
        &mut quality,
        &[
            seen(1, "203.0.113.77", calm(50 * KB)),
            seen(2, "203.0.113.78", calm(50 * KB)),
            seen(3, "203.0.113.78", calm(50 * KB)),
            seen(4, "2001:db8:1234:5678:9abc:def0:1111:2222", calm(50 * KB)),
            seen(5, "::ffff:198.51.100.99", calm(50 * KB)),
        ],
    );
    let bodies = quality.take().join("");
    for part in [
        "203.0.113.77",
        "203.0.113.78",
        "5678",
        "2222",
        "198.51.100.99",
    ] {
        assert!(!bodies.contains(part), "{bodies}");
    }
    assert!(bodies.contains("[\"203.0.113.0\",2,3,"), "{bodies}");
    assert!(bodies.contains("[\"2001:db8:1234::\",1,1,"), "{bodies}");
    assert!(bodies.contains("[\"198.51.100.0\",1,1,"), "{bodies}");
}

#[test]
fn внутренние_адреса_и_чужие_порты_не_считаются() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    let mut list: Vec<Seen> = [
        "127.0.0.1",
        "10.1.2.3",
        "172.17.0.1",
        "192.168.1.5",
        "100.64.9.9",
        "169.254.1.1",
        "0.0.0.0",
        "224.0.0.1",
        "::1",
        "fe80::1",
        "fd00::1",
        "::ffff:10.0.0.1",
    ]
    .iter()
    .enumerate()
    .map(|(index, ip)| seen(index as u64, ip, calm(50 * KB)))
    .collect();
    list.push(Seen {
        port: 22,
        ..seen(99, "203.0.113.7", calm(50 * KB))
    });
    minute(&mut quality, &list);
    assert!(rows(&mut quality).is_empty());
}

#[test]
fn замирание_считается_один_раз() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    for _ in 0..3 {
        minute(
            &mut quality,
            &[
                seen(1, "203.0.113.7", stuck(16 * KB)),
                seen(2, "203.0.113.8", calm(2000 * KB)),
            ],
        );
    }
    let found = rows(&mut quality);
    let numbers = fields(&found[0]);
    assert_eq!(numbers[8], 1, "{found:?}");
    assert_eq!(numbers[9], 1, "{found:?}");
}

#[test]
fn обычная_тишина_не_замирание() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    let quiet = |info: Info| Info {
        silent_ms: 50_000,
        ..info
    };
    minute(
        &mut quality,
        &[
            seen(1, "203.0.113.7", quiet(calm(16 * KB))),
            seen(2, "203.0.113.7", stuck(4 * KB)),
            seen(3, "203.0.113.7", stuck(200 * KB)),
            seen(
                4,
                "203.0.113.7",
                Info {
                    silent_ms: 900,
                    ..stuck(16 * KB)
                },
            ),
            seen(
                5,
                "203.0.113.7",
                Info {
                    retries: 0,
                    ..stuck(16 * KB)
                },
            ),
        ],
    );
    let numbers = fields(&rows(&mut quality)[0]);
    assert_eq!(numbers[9], 0);
    assert_eq!(numbers[8], 1);
}

#[test]
fn замершее_видно_и_после_закрытия_сервером() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    minute(
        &mut quality,
        &[Seen {
            open: false,
            ..seen(1, "203.0.113.7", stuck(16 * KB))
        }],
    );
    let numbers = fields(&rows(&mut quality)[0]);
    assert_eq!(numbers[1], 0);
    assert_eq!(numbers[9], 1);
}

#[test]
fn скорость_только_по_загруженным_соединениям() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    minute(
        &mut quality,
        &[
            seen(1, "203.0.113.7", calm(200 * KB)),
            seen(
                2,
                "203.0.113.7",
                Info {
                    limited: true,
                    ..calm(5000 * KB)
                },
            ),
            seen(3, "203.0.113.7", calm(5000 * KB)),
        ],
    );
    let numbers = fields(&rows(&mut quality)[0]);
    assert_eq!(numbers[1], 3);
    assert_eq!(numbers[4], 1);
    assert_eq!(numbers[6], 3);
}

#[test]
fn потери_считаются_по_приросту() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    let with = |sent: u32, lost: u32, acked: u64| Info {
        sent,
        lost,
        ..calm(acked)
    };
    minute(
        &mut quality,
        &[seen(1, "203.0.113.7", with(100, 3, 50 * KB))],
    );
    minute(
        &mut quality,
        &[seen(1, "203.0.113.7", with(400, 9, 90 * KB))],
    );
    let numbers = fields(&rows(&mut quality)[0]);
    assert_eq!((numbers[2], numbers[3]), (400, 9));
}

#[test]
fn новые_порты_начинают_замеры_заново() {
    let now = Instant::now();
    let mut quality = Quality::default();
    assert!(!quality.on());
    assert!(quality.watch(&[443], now));
    assert!(!quality.watch(&[443], now));
    minute(&mut quality, &[]);
    minute(&mut quality, &[seen(1, "203.0.113.7", calm(50 * KB))]);
    assert!(quality.ready(now).is_empty());
    assert!(quality.watch(&[443, 8443], now));
    assert!(rows(&mut quality).is_empty());
    minute(&mut quality, &[]);
    minute(&mut quality, &[seen(2, "203.0.113.7", calm(50 * KB))]);
    assert_eq!(quality.ready(now + SEND_EVERY).len(), 1);
    assert!(quality.ready(now + SEND_EVERY).is_empty());
    assert!(quality.watch(&[], now));
    assert!(!quality.on());
    assert!(quality.ready(now + SEND_EVERY * 9).is_empty());
}

#[test]
fn после_неудачного_взгляда_старые_соединения_не_дают_всплеска() {
    let mut quality = watching(&[443]);
    quality.begin();
    quality.begin();
    quality.record(&seen(1, "203.0.113.7", calm(900_000_000)));
    quality.end();
    assert!(rows(&mut quality).is_empty());
}

#[test]
fn без_клиентов_отчёт_пустой_но_приходит() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    assert_eq!(
        quality.take(),
        vec![format!(
            "{{\"agent\":\"{VERSION}\",\"failed\":false,\"rows\":[]}}"
        )]
    );
    quality.failed = true;
    assert!(quality.take()[0].contains("\"failed\":true"));
}

#[test]
fn большой_отчёт_делится_на_части() {
    let mut quality = watching(&[443]);
    minute(&mut quality, &[]);
    let list: Vec<Seen> = (0..5000u32)
        .map(|n| {
            let ip = Ipv4Addr::from(0x0b00_0000 + n * 256 + 9);
            Seen {
                remote: IpAddr::V4(ip),
                ..seen(u64::from(n), "203.0.113.7", calm(1_000_000 * KB))
            }
        })
        .collect();
    minute(&mut quality, &list);
    let bodies = quality.take();
    let rows: usize = bodies.iter().map(|body| body.matches("[\"").count()).sum();
    assert_eq!(rows, NETWORKS_MOST);
    assert!((2..=4).contains(&bodies.len()), "{}", bodies.len());
    for body in &bodies {
        let escaped = body.len() + body.matches('"').count();
        assert!(escaped < BODY_LONGEST + 100, "{escaped}");
    }

    let list: Vec<Seen> = (0..1200u32)
        .map(|n| Seen {
            remote: IpAddr::V4(Ipv4Addr::from(0x0b00_0000 + n * 256 + 9)),
            ..seen(u64::from(n), "203.0.113.7", calm(2_000_000 * KB))
        })
        .collect();
    minute(&mut quality, &list);
    assert_eq!(quality.take().len(), 1);
}
