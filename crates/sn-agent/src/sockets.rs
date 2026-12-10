use std::collections::BTreeSet;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const HEADER: usize = 16;
const REQUEST: usize = 56;
const MESSAGE: usize = 72;
const DIAG_BY_FAMILY: u16 = 20;
const ERROR: u16 = 2;
const DONE: u16 = 3;
const REQUEST_DUMP: u16 = 0x301;
const V4: u8 = 2;
const V6: u8 = 10;
const TCP: u8 = 6;
const WITH_INFO: u8 = 2;
const ATTRIBUTE_INFO: u16 = 2;
const ATTRIBUTE_FILTER: u16 = 1;
const OP_JUMP: u8 = 1;
const OP_PORT_FROM: u8 = 2;
const OP_PORT_TO: u8 = 3;
const ESTABLISHED: u8 = 1;
const FIN_WAIT: u8 = 4;
const CLOSE_WAIT: u8 = 8;
const LAST_ACK: u8 = 9;
const LISTENING: u8 = 10;
const CLOSING: u8 = 11;
const CLIENTS: u32 =
    1 << ESTABLISHED | 1 << FIN_WAIT | 1 << CLOSE_WAIT | 1 << LAST_ACK | 1 << CLOSING;
const SERVICES: u32 = 1 << LISTENING;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Info {
    pub retries: u8,
    pub limited: bool,
    pub unacked: u32,
    pub silent_ms: u32,
    pub rtt_us: u32,
    pub lost: u32,
    pub acked: u64,
    pub sent: u32,
    pub rate: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub id: u64,
    pub port: u16,
    pub remote: IpAddr,
    pub open: bool,
    pub info: Info,
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    array(bytes, at).map(u16::from_ne_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_ne_bytes)
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    array(bytes, at).map(u64::from_ne_bytes)
}

const fn aligned(len: usize) -> usize {
    len.div_ceil(4) * 4
}

fn op(code: u8, yes: u8, no: u16) -> [u8; 4] {
    let [a, b] = no.to_ne_bytes();
    [code, yes, a, b]
}

pub fn filter(ports: &[u16]) -> Vec<u8> {
    const PORT: usize = 16;
    const JUMP: usize = 4;
    let total = (ports.len() * (PORT + JUMP)).saturating_sub(JUMP);
    let mut code = Vec::with_capacity(total);
    for (index, port) in ports.iter().enumerate() {
        code.extend(op(OP_PORT_FROM, 8, (PORT + JUMP) as u16));
        code.extend(op(0, 0, *port));
        code.extend(op(OP_PORT_TO, 8, (PORT + JUMP - 8) as u16));
        code.extend(op(0, 0, *port));
        if index + 1 < ports.len() {
            let rest = total - code.len();
            code.extend(op(OP_JUMP, JUMP as u8, rest as u16));
        }
    }
    code
}

pub fn request(family: u8, states: u32, ports: &[u16]) -> Vec<u8> {
    let code = filter(ports);
    let total = HEADER + REQUEST + 4 + code.len();
    let mut out = Vec::with_capacity(total);
    out.extend((total as u32).to_ne_bytes());
    out.extend(DIAG_BY_FAMILY.to_ne_bytes());
    out.extend(REQUEST_DUMP.to_ne_bytes());
    out.extend(1u32.to_ne_bytes());
    out.extend(0u32.to_ne_bytes());
    out.extend([family, TCP, WITH_INFO, 0]);
    out.extend(states.to_ne_bytes());
    out.resize(HEADER + REQUEST, 0);
    out.extend((4 + code.len() as u16).to_ne_bytes());
    out.extend(ATTRIBUTE_FILTER.to_ne_bytes());
    out.extend(code);
    out
}

pub fn info(bytes: &[u8]) -> Option<Info> {
    Some(Info {
        retries: *bytes.get(2)?,
        limited: bytes.get(7)? & 1 == 1,
        unacked: u32_at(bytes, 24)?,
        silent_ms: u32_at(bytes, 56)?,
        rtt_us: u32_at(bytes, 68)?,
        lost: u32_at(bytes, 100)?,
        acked: u64_at(bytes, 120)?,
        sent: u32_at(bytes, 156)?,
        rate: u64_at(bytes, 160)?,
    })
}

fn address(family: u8, bytes: &[u8]) -> Option<IpAddr> {
    match family {
        V4 => Some(IpAddr::V4(Ipv4Addr::from(array::<4>(bytes, 0)?))),
        V6 => Some(IpAddr::V6(Ipv6Addr::from(array::<16>(bytes, 0)?)).to_canonical()),
        _ => None,
    }
}

fn port(body: &[u8]) -> Option<u16> {
    array(body, 4).map(u16::from_be_bytes)
}

fn client(body: &[u8]) -> Option<Seen> {
    let family = *body.first()?;
    let state = *body.get(1)?;
    let mut found = None;
    let mut at = MESSAGE;
    while let (Some(len), Some(kind)) = (u16_at(body, at), u16_at(body, at + 2)) {
        let len = usize::from(len);
        if len < 4 {
            break;
        }
        if kind == ATTRIBUTE_INFO {
            found = info(body.get(at + 4..at + len)?);
        }
        at += aligned(len);
    }
    Some(Seen {
        id: u64_at(body, 44)?,
        port: port(body)?,
        remote: address(family, body.get(24..40)?)?,
        open: state == ESTABLISHED,
        info: found?,
    })
}

fn failure(body: &[u8]) -> io::Result<()> {
    match array(body, 0).map(i32::from_ne_bytes) {
        Some(code) if code < 0 => Err(io::Error::from_raw_os_error(code.saturating_neg())),
        _ => Ok(()),
    }
}

pub fn read(bytes: &[u8], each: &mut impl FnMut(&[u8])) -> io::Result<bool> {
    let mut rest = bytes;
    while let (Some(len), Some(kind)) = (u32_at(rest, 0), u16_at(rest, 4)) {
        let len = len as usize;
        let Some(body) = rest.get(HEADER..len) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        match kind {
            DIAG_BY_FAMILY => each(body),
            ERROR | DONE => {
                failure(body)?;
                return Ok(true);
            }
            _ => {}
        }
        rest = rest.get(aligned(len)..).unwrap_or_default();
    }
    Ok(false)
}

#[cfg(target_os = "linux")]
fn ask(request: &[u8], each: &mut impl FnMut(&[u8])) -> io::Result<()> {
    use rustix::net::sockopt::{Timeout, set_socket_timeout};
    use rustix::net::{
        AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, netlink, recv, send,
        socket_with,
    };
    use std::time::Duration;

    const BUFFER: usize = 64 * 1024;
    const PATIENCE: Duration = Duration::from_secs(5);

    let kernel = socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        Some(netlink::SOCK_DIAG),
    )?;
    set_socket_timeout(&kernel, Timeout::Recv, Some(PATIENCE))?;
    send(&kernel, request, SendFlags::empty())?;
    let mut buffer = vec![0u8; BUFFER];
    loop {
        let (len, _) = recv(&kernel, buffer.as_mut_slice(), RecvFlags::empty())?;
        if len == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if read(&buffer[..len], each)? {
            return Ok(());
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn ask(_request: &[u8], _each: &mut impl FnMut(&[u8])) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

fn listening(ports: &[u16]) -> io::Result<Vec<u16>> {
    let mut found = BTreeSet::new();
    for family in [V4, V6] {
        ask(&request(family, SERVICES, ports), &mut |body| {
            found.extend(port(body));
        })?;
    }
    Ok(ports
        .iter()
        .copied()
        .filter(|port| found.contains(port))
        .collect())
}

pub fn look(ports: &[u16], mut each: impl FnMut(Seen)) -> io::Result<()> {
    if ports.is_empty() {
        return Ok(());
    }
    let open = listening(ports)?;
    if open.is_empty() {
        return Ok(());
    }
    for family in [V4, V6] {
        ask(&request(family, CLIENTS, &open), &mut |body| {
            if let Some(seen) = client(body) {
                each(seen);
            }
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
