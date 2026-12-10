use super::kinds;
use sn_modules::ip_networks::{plain, private};
use sn_modules::{IpNetwork, NetworkKind};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::net::IpAddr;

const TEXT_LIMIT: u64 = 512 * 1024 * 1024;
const LINE_LIMIT: usize = 4096;
const RANGES_LIMIT: usize = 4_000_000;
const BAD_SHARE: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BookError {
    #[error("файл базы сетей не читается")]
    Broken,
    #[error("файл базы сетей слишком большой")]
    TooBig,
    #[error("файл базы сетей в незнакомом формате")]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range<T> {
    start: T,
    end: T,
    network: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Network {
    asn: u32,
    country: [u8; 2],
    kind: NetworkKind,
    name: Box<str>,
}

#[derive(Debug, Clone, Default)]
pub struct Book {
    v4: Vec<Range<u32>>,
    v6: Vec<Range<u64>>,
    networks: Vec<Network>,
}

struct Line<'a> {
    start: IpAddr,
    end: IpAddr,
    asn: u32,
    country: [u8; 2],
    name: &'a str,
}

fn country(raw: &str) -> [u8; 2] {
    match raw.trim().as_bytes() {
        [a, b] if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => {
            let code = [a.to_ascii_uppercase(), b.to_ascii_uppercase()];
            if matches!(&code, b"ZZ" | b"XX" | b"AP" | b"EU") {
                [0; 2]
            } else {
                code
            }
        }
        _ => [0; 2],
    }
}

fn line(raw: &str) -> Option<Line<'_>> {
    let mut parts = raw.trim_end_matches(['\r', '\n']).split('\t');
    let (start, end, asn, code) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let asn = asn.parse().ok()?;
    Some(Line {
        start: start.parse().ok()?,
        end: end.parse().ok()?,
        asn,
        country: if kinds::worldwide(asn) {
            [0; 2]
        } else {
            country(code)
        },
        name: parts.next().unwrap_or_default().trim(),
    })
}

fn high(ip: std::net::Ipv6Addr) -> u64 {
    (u128::from(ip) >> 64) as u64
}

trait Edge: Copy + Ord {
    fn next(self) -> Option<Self>;
}

impl Edge for u32 {
    fn next(self) -> Option<Self> {
        self.checked_add(1)
    }
}

impl Edge for u64 {
    fn next(self) -> Option<Self> {
        self.checked_add(1)
    }
}

fn push<T: Edge>(ranges: &mut Vec<Range<T>>, range: Range<T>) {
    if let Some(last) = ranges.last_mut()
        && last.network == range.network
        && range.start >= last.start
        && last.end.next().is_none_or(|edge| range.start <= edge)
    {
        last.end = last.end.max(range.end);
        return;
    }
    ranges.push(range);
}

fn tidy<T: Edge>(mut ranges: Vec<Range<T>>) -> Vec<Range<T>> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut out: Vec<Range<T>> = Vec::with_capacity(ranges.len());
    for mut range in ranges {
        if let Some(last) = out.last() {
            if range.end <= last.end {
                continue;
            }
            if range.start <= last.end {
                match last.end.next() {
                    Some(edge) => range.start = edge,
                    None => continue,
                }
            }
        }
        push(&mut out, range);
    }
    out.shrink_to_fit();
    out
}

fn find<T: Edge>(ranges: &[Range<T>], point: T) -> Option<u32> {
    let after = ranges.partition_point(|range| range.start <= point);
    let range = ranges.get(after.checked_sub(1)?)?;
    (point <= range.end).then_some(range.network)
}

impl Book {
    pub fn read(packed: &[u8]) -> Result<Book, BookError> {
        Book::parse(flate2::read::MultiGzDecoder::new(packed))
    }

    pub fn parse(text: impl Read) -> Result<Book, BookError> {
        let mut text = BufReader::with_capacity(64 * 1024, text.take(TEXT_LIMIT + 1));
        let mut book = Book::default();
        let mut known: HashMap<(u32, [u8; 2]), u32> = HashMap::new();
        let mut buffer: Vec<u8> = Vec::with_capacity(256);
        let (mut total, mut bad, mut read) = (0usize, 0usize, 0u64);
        loop {
            buffer.clear();
            let size = text
                .by_ref()
                .take(LINE_LIMIT as u64)
                .read_until(b'\n', &mut buffer)
                .map_err(|_| BookError::Broken)?;
            if size == 0 {
                break;
            }
            read += size as u64;
            if read > TEXT_LIMIT {
                return Err(BookError::TooBig);
            }
            total += 1;
            let raw = String::from_utf8_lossy(&buffer);
            let Some(found) = line(&raw) else {
                bad += 1;
                continue;
            };
            if found.asn == 0 {
                continue;
            }
            if book.ranges() >= RANGES_LIMIT {
                return Err(BookError::TooBig);
            }
            let network = match known.get(&(found.asn, found.country)) {
                Some(index) => *index,
                None => {
                    let index =
                        u32::try_from(book.networks.len()).map_err(|_| BookError::TooBig)?;
                    known.insert((found.asn, found.country), index);
                    book.networks.push(Network {
                        asn: found.asn,
                        country: found.country,
                        kind: kinds::kind(found.asn, found.name),
                        name: kinds::title(found.name).into(),
                    });
                    index
                }
            };
            match (found.start, found.end) {
                (IpAddr::V4(start), IpAddr::V4(end)) if start <= end => push(
                    &mut book.v4,
                    Range {
                        start: u32::from(start),
                        end: u32::from(end),
                        network,
                    },
                ),
                (IpAddr::V6(start), IpAddr::V6(end)) if start <= end => push(
                    &mut book.v6,
                    Range {
                        start: high(start),
                        end: high(end),
                        network,
                    },
                ),
                _ => bad += 1,
            }
        }
        if total == 0 || bad * BAD_SHARE > total {
            return Err(BookError::Unknown);
        }
        book.v4 = tidy(book.v4);
        book.v6 = tidy(book.v6);
        book.networks.shrink_to_fit();
        Ok(book)
    }

    pub fn ranges(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    pub fn networks(&self) -> usize {
        self.networks.len()
    }

    pub fn network(&self, ip: IpAddr) -> IpNetwork {
        let ip = plain(ip);
        if private(ip) {
            return IpNetwork::without_book(ip);
        }
        let index = match ip {
            IpAddr::V4(v4) => find(&self.v4, u32::from(v4)),
            IpAddr::V6(v6) => find(&self.v6, high(v6)),
        };
        let Some(network) = index.and_then(|i| self.networks.get(i as usize)) else {
            return IpNetwork::without_book(ip);
        };
        IpNetwork {
            asn: Some(network.asn),
            name: (!network.name.is_empty()).then(|| network.name.to_string()),
            country: std::str::from_utf8(&network.country)
                .ok()
                .filter(|code| !code.starts_with('\0'))
                .map(str::to_string),
            kind: network.kind,
        }
    }

    pub fn bytes(&self) -> usize {
        self.v4.capacity() * size_of::<Range<u32>>()
            + self.v6.capacity() * size_of::<Range<u64>>()
            + self.networks.capacity() * size_of::<Network>()
            + self.networks.iter().map(|n| n.name.len()).sum::<usize>()
    }
}
