use super::*;

fn steps(code: &[u8]) -> Vec<(usize, u8, usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < code.len() {
        let yes = usize::from(code[at + 1]);
        let no = usize::from(u16_at(code, at + 2).unwrap());
        out.push((at, code[at], yes, no));
        at += yes;
    }
    assert_eq!(at, code.len());
    out
}

fn accepts(code: &[u8], port: u16) -> bool {
    let mut at = 0;
    while at < code.len() {
        let yes = usize::from(code[at + 1]);
        let no = usize::from(u16_at(code, at + 2).unwrap());
        let wanted = || u16_at(code, at + 6).unwrap();
        let matched = match code[at] {
            OP_PORT_FROM => port >= wanted(),
            OP_PORT_TO => port <= wanted(),
            OP_JUMP => false,
            other => panic!("{other}"),
        };
        at += if matched { yes } else { no };
    }
    at == code.len()
}

#[test]
fn ядро_отдаёт_соединения_только_на_нужные_порты() {
    for ports in [
        vec![443],
        vec![443, 8443],
        (1..=16).map(|n| n * 100).collect(),
    ] {
        let code = filter(&ports);
        for port in [
            1, 22, 80, 99, 100, 101, 442, 443, 444, 1600, 2222, 8443, 65535,
        ] {
            assert_eq!(
                accepts(&code, port),
                ports.contains(&port),
                "{ports:?} {port}"
            );
        }
        let starts: Vec<usize> = steps(&code).iter().map(|s| s.0).collect();
        for (at, _, _, no) in steps(&code) {
            let target = at + no;
            assert!(
                starts.contains(&target) || target == code.len() || target == code.len() + 4,
                "{ports:?}: {at} -> {target}"
            );
            assert_eq!(no % 4, 0);
        }
    }
}

#[test]
fn запрос_только_на_чтение_соединений_tcp() {
    let bytes = request(V4, CLIENTS, &[443]);
    assert_eq!(u32_at(&bytes, 0).unwrap() as usize, bytes.len());
    assert_eq!(u16_at(&bytes, 4), Some(DIAG_BY_FAMILY));
    assert_eq!(u16_at(&bytes, 6), Some(0x301));
    assert_eq!(&bytes[16..20], &[V4, TCP, WITH_INFO, 0]);
    let states = u32_at(&bytes, 20).unwrap();
    assert_eq!(states & (1 << 10), 0);
    assert_eq!(states & (1 << 6), 0);
    assert_eq!(states & (1 << ESTABLISHED), 2);
    assert_eq!(
        u32_at(&request(V6, SERVICES, &[443]), 20),
        Some(1 << LISTENING)
    );
    assert_eq!(usize::from(u16_at(&bytes, 72).unwrap()), bytes.len() - 72);
    assert_eq!(u16_at(&bytes, 74), Some(ATTRIBUTE_FILTER));
}

struct Sample {
    remote: IpAddr,
    info: Vec<u8>,
}

fn tcp_info(info: Info) -> Vec<u8> {
    let mut out = vec![0u8; 168];
    out[0] = ESTABLISHED;
    out[2] = info.retries;
    out[7] = u8::from(info.limited);
    out[24..28].copy_from_slice(&info.unacked.to_ne_bytes());
    out[56..60].copy_from_slice(&info.silent_ms.to_ne_bytes());
    out[68..72].copy_from_slice(&info.rtt_us.to_ne_bytes());
    out[100..104].copy_from_slice(&info.lost.to_ne_bytes());
    out[120..128].copy_from_slice(&info.acked.to_ne_bytes());
    out[156..160].copy_from_slice(&info.sent.to_ne_bytes());
    out[160..168].copy_from_slice(&info.rate.to_ne_bytes());
    out
}

fn message(kind: u16, body: &[u8]) -> Vec<u8> {
    let len = HEADER + body.len();
    let mut out = Vec::new();
    out.extend((len as u32).to_ne_bytes());
    out.extend(kind.to_ne_bytes());
    out.extend([0u8; 10]);
    out.extend(body);
    out.resize(aligned(len), 0);
    out
}

fn connection(sample: &Sample, id: u64) -> Vec<u8> {
    let mut body = vec![0u8; MESSAGE];
    body[0] = if sample.remote.is_ipv4() { V4 } else { V6 };
    body[1] = ESTABLISHED;
    body[4..6].copy_from_slice(&443u16.to_be_bytes());
    body[6..8].copy_from_slice(&50_000u16.to_be_bytes());
    match sample.remote {
        IpAddr::V4(ip) => body[24..28].copy_from_slice(&ip.octets()),
        IpAddr::V6(ip) => body[24..40].copy_from_slice(&ip.octets()),
    }
    body[44..52].copy_from_slice(&id.to_ne_bytes());
    for (kind, data) in [(5u16, vec![0u8]), (ATTRIBUTE_INFO, sample.info.clone())] {
        let len = 4 + data.len();
        body.extend((len as u16).to_ne_bytes());
        body.extend(kind.to_ne_bytes());
        body.extend(data);
        body.resize(aligned(body.len()), 0);
    }
    message(DIAG_BY_FAMILY, &body)
}

fn all(bytes: &[u8]) -> io::Result<(Vec<Seen>, bool)> {
    let mut out = Vec::new();
    let finished = read(bytes, &mut |body| out.extend(client(body)))?;
    Ok((out, finished))
}

#[test]
fn ответ_ядра_разбирается() {
    let expected = Info {
        retries: 4,
        limited: true,
        unacked: 9,
        silent_ms: 12_000,
        rtt_us: 54_321,
        lost: 17,
        acked: 5_000_000_000,
        sent: 3_500_000,
        rate: 3_000_000,
    };
    let samples = [
        ("203.0.113.7", "203.0.113.7"),
        ("2001:db8:5::7", "2001:db8:5::7"),
        ("::ffff:198.51.100.9", "198.51.100.9"),
    ];
    let mut bytes = Vec::new();
    for (index, (remote, _)) in samples.iter().enumerate() {
        bytes.extend(connection(
            &Sample {
                remote: remote.parse().unwrap(),
                info: tcp_info(expected),
            },
            7_000_000_000 + index as u64,
        ));
    }
    let (seen, finished) = all(&bytes).unwrap();
    assert!(!finished);
    for (index, (_, remote)) in samples.iter().enumerate() {
        assert_eq!(
            seen[index],
            Seen {
                id: 7_000_000_000 + index as u64,
                port: 443,
                remote: remote.parse().unwrap(),
                open: true,
                info: expected,
            }
        );
    }
    bytes.extend(message(DONE, &0i32.to_ne_bytes()));
    assert!(all(&bytes).unwrap().1);
}

#[test]
fn отказ_и_мусор_не_роняют_агент() {
    let denied = all(&message(ERROR, &(-1i32).to_ne_bytes())).unwrap_err();
    assert_eq!(denied.raw_os_error(), Some(1));
    let broken = all(&message(DONE, &(-22i32).to_ne_bytes())).unwrap_err();
    assert_eq!(broken.raw_os_error(), Some(22));
    assert!(all(&message(ERROR, &0i32.to_ne_bytes())).unwrap().1);

    let sample = Sample {
        remote: "203.0.113.7".parse().unwrap(),
        info: tcp_info(Info::default()),
    };
    let whole = connection(&sample, 1);
    for cut in 0..whole.len() {
        let _ = all(&whole[..cut]);
    }
    assert!(all(&whole[..whole.len() - 8]).is_err());
    assert_eq!(
        all(&[0u8; 64]).map_err(|e| e.kind()),
        Err(io::ErrorKind::InvalidData)
    );

    let old_kernel = Sample {
        info: vec![0u8; 104],
        ..sample
    };
    assert!(all(&connection(&old_kernel, 1)).unwrap().0.is_empty());
}
