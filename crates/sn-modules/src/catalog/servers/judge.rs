use super::limits::Limits;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

pub const WINDOW_MINUTES: i64 = 16;
pub const HISTORY_HOURS: i64 = 24;
pub const FRESH_MINUTES: i64 = 15;
pub const HISTORY_LEAST: i64 = 60;
const HOT_MINUTES: i64 = 10;
const HOT_SPAN_SECONDS: i64 = 9 * 60;
const HOT_LEAST: usize = 8;
const COOL_LEAST: usize = 5;
const STEADY_LEAST: usize = 3;
const PAIR_MINUTES: i64 = 4;
const QUIET_MINUTES: i64 = 10;
const COOKIES_SIGN: f64 = 10.0;
const COOKIES_FLOOD: f64 = 1000.0;
const QUEUE_SIGN: f64 = 10.0;
const LOST_SIGN: f64 = 50.0;
const LOST_SHARE: f64 = 0.01;
const CONNTRACK_SIGN: f64 = 90.0;
const PACKET_BYTES: f64 = 1250.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Lost,
    Attack,
    Cpu,
    Steal,
    Memory,
    Disk,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Lost,
        Kind::Attack,
        Kind::Cpu,
        Kind::Steal,
        Kind::Memory,
        Kind::Disk,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::Lost => "lost",
            Kind::Attack => "attack",
            Kind::Cpu => "cpu",
            Kind::Steal => "steal",
            Kind::Memory => "memory",
            Kind::Disk => "disk",
        }
    }

    pub fn parse(raw: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sign {
    Cookies,
    Queue,
    Drops,
    Conntrack,
}

impl Sign {
    pub const ALL: [Sign; 4] = [Sign::Cookies, Sign::Queue, Sign::Drops, Sign::Conntrack];

    pub const fn as_str(self) -> &'static str {
        match self {
            Sign::Cookies => "cookies",
            Sign::Queue => "queue",
            Sign::Drops => "drops",
            Sign::Conntrack => "conntrack",
        }
    }

    pub fn parse(raw: &str) -> Option<Sign> {
        Sign::ALL.into_iter().find(|sign| sign.as_str() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at: DateTime<Utc>,
    pub cpu: Option<f64>,
    pub steal: Option<f64>,
    pub memory: Option<f64>,
    pub disk: Option<f64>,
    pub rx: f64,
    pub packets: f64,
    pub lost: f64,
    pub cookies: f64,
    pub queue: f64,
    pub conntrack: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usual {
    pub packets: f64,
    pub rx: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub since: DateTime<Utc>,
    pub seen_at: DateTime<Utc>,
    pub value: Option<f64>,
    pub usual: Option<f64>,
    pub signs: Vec<Sign>,
}

impl Finding {
    fn plain(since: DateTime<Utc>, seen_at: DateTime<Utc>, value: Option<f64>) -> Self {
        Finding {
            since,
            seen_at,
            value,
            usual: None,
            signs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Calm,
    Open(Finding),
    Hold(Finding),
    Close,
}

pub fn signs(point: &Point) -> Vec<Sign> {
    let mut out = Vec::new();
    if point.cookies >= COOKIES_SIGN {
        out.push(Sign::Cookies);
    }
    if point.queue >= QUEUE_SIGN {
        out.push(Sign::Queue);
    }
    if point.lost >= LOST_SIGN && point.lost >= point.packets * LOST_SHARE {
        out.push(Sign::Drops);
    }
    if point.conntrack.is_some_and(|share| share >= CONNTRACK_SIGN) {
        out.push(Sign::Conntrack);
    }
    out
}

pub fn loud(point: &Point, limits: &Limits) -> bool {
    let floor = limits.packets as f64;
    limits.ratio > 0
        && limits.packets > 0
        && (point.packets >= floor
            || point.rx >= floor * PACKET_BYTES
            || point.cookies >= COOKIES_FLOOD)
}

fn spike(point: &Point, usual: Option<Usual>, limits: &Limits) -> bool {
    if !loud(point, limits) {
        return false;
    }
    if point.cookies >= COOKIES_FLOOD {
        return true;
    }
    let Some(usual) = usual else {
        return false;
    };
    let floor = limits.packets as f64;
    let ratio = limits.ratio as f64;
    (point.packets >= floor && point.packets >= usual.packets * ratio)
        || (point.rx >= floor * PACKET_BYTES && point.rx >= usual.rx * ratio)
}

pub fn attacked(point: &Point, usual: Option<Usual>, limits: &Limits) -> bool {
    spike(point, usual, limits) && !signs(point).is_empty()
}

pub fn attack(
    points: &[Point],
    usual: Option<Usual>,
    limits: &Limits,
    open: Option<(DateTime<Utc>, DateTime<Utc>)>,
) -> Verdict {
    let watching = limits.ratio > 0 && limits.packets > 0;
    let finding = |point: &Point, since: DateTime<Utc>| Finding {
        since,
        seen_at: point.at,
        value: Some(point.packets),
        usual: usual.map(|u| u.packets),
        signs: signs(point),
    };
    match (points.first(), open) {
        (_, Some(_)) if !watching => Verdict::Close,
        (Some(last), Some((since, _))) if attacked(last, usual, limits) => {
            Verdict::Hold(finding(last, since))
        }
        (Some(last), Some((_, seen_at)))
            if last.at - seen_at >= Duration::minutes(QUIET_MINUTES) =>
        {
            Verdict::Close
        }
        (Some(last), None) => match points.get(1) {
            Some(before)
                if last.at - before.at <= Duration::minutes(PAIR_MINUTES)
                    && attacked(last, usual, limits)
                    && attacked(before, usual, limits) =>
            {
                Verdict::Open(finding(last, before.at))
            }
            _ => Verdict::Calm,
        },
        _ => Verdict::Calm,
    }
}

pub fn load(
    points: &[Point],
    limit: i64,
    value: impl Fn(&Point) -> Option<f64>,
    open: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Verdict {
    if limit <= 0 {
        return match open {
            Some(_) => Verdict::Close,
            None => Verdict::Calm,
        };
    }
    let limit = limit as f64;
    let known: Vec<(DateTime<Utc>, f64)> = points
        .iter()
        .filter_map(|point| Some((point.at, value(point)?)))
        .collect();
    let Some((last_at, last)) = known.first().copied() else {
        return Verdict::Calm;
    };
    if let Some(since) = open {
        let cool = known
            .iter()
            .take(COOL_LEAST)
            .filter(|(at, v)| *at > since && *v < limit)
            .count();
        return if cool == COOL_LEAST {
            Verdict::Close
        } else {
            Verdict::Hold(Finding::plain(since, last_at, Some(last)))
        };
    }
    let edge = now - Duration::minutes(HOT_MINUTES) - Duration::seconds(30);
    let hot: Vec<&(DateTime<Utc>, f64)> = known.iter().filter(|(at, _)| *at >= edge).collect();
    let long = hot
        .last()
        .is_some_and(|(at, _)| last_at - *at >= Duration::seconds(HOT_SPAN_SECONDS - 60));
    if hot.len() >= HOT_LEAST && long && hot.iter().all(|(_, v)| *v >= limit) {
        let since = hot.last().map_or(last_at, |(at, _)| *at);
        Verdict::Open(Finding::plain(since, last_at, Some(last)))
    } else {
        Verdict::Calm
    }
}

pub fn disk(points: &[Point], limit: i64, open: Option<DateTime<Utc>>) -> Verdict {
    if limit <= 0 {
        return match open {
            Some(_) => Verdict::Close,
            None => Verdict::Calm,
        };
    }
    let limit = limit as f64;
    let known: Vec<(DateTime<Utc>, f64)> = points
        .iter()
        .filter_map(|point| Some((point.at, point.disk?)))
        .take(2)
        .collect();
    match (known.as_slice(), open) {
        ([(_, last), ..], Some(_)) if *last < limit - 1.0 => Verdict::Close,
        ([(at, last), ..], Some(since)) => Verdict::Hold(Finding::plain(since, *at, Some(*last))),
        ([(at, last), (since, before)], None) if *last >= limit && *before >= limit => {
            Verdict::Open(Finding::plain(*since, *at, Some(*last)))
        }
        _ => Verdict::Calm,
    }
}

pub fn lost(
    last_at: DateTime<Utc>,
    recent: usize,
    limit: i64,
    open: Option<DateTime<Utc>>,
    quiet: bool,
    now: DateTime<Utc>,
) -> Verdict {
    let gone = limit > 0 && now - last_at > Duration::minutes(limit);
    match (open, gone) {
        (Some(_), _) if limit <= 0 => Verdict::Close,
        (Some(since), true) => Verdict::Hold(Finding::plain(since, now, None)),
        (Some(since), false) if recent < STEADY_LEAST => {
            Verdict::Hold(Finding::plain(since, now, None))
        }
        (Some(_), false) => Verdict::Close,
        (None, true) if !quiet => Verdict::Open(Finding::plain(last_at, now, None)),
        _ => Verdict::Calm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(minute: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap() + Duration::minutes(minute)
    }

    fn point(minute: i64, packets: f64) -> Point {
        Point {
            at: at(minute),
            cpu: Some(10.0),
            steal: Some(0.0),
            memory: Some(50.0),
            disk: Some(40.0),
            rx: packets * 900.0,
            packets,
            lost: 0.0,
            cookies: 0.0,
            queue: 0.0,
            conntrack: Some(20.0),
        }
    }

    fn flood(minute: i64, packets: f64) -> Point {
        Point {
            cookies: 500.0,
            ..point(minute, packets)
        }
    }

    const USUAL: Option<Usual> = Some(Usual {
        packets: 40_000.0,
        rx: 36_000_000.0,
    });

    fn cpu(points: &[Point], open: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Verdict {
        load(points, 90, |p| p.cpu, open, now)
    }

    fn busy(minutes: std::ops::Range<i64>, value: f64) -> Vec<Point> {
        minutes
            .rev()
            .map(|m| Point {
                cpu: Some(value),
                ..point(m, 100.0)
            })
            .collect()
    }

    #[test]
    fn обычный_рост_нагрузки_не_атака() {
        let limits = Limits::default();
        for packets in [60_000.0, 110_000.0, 400_000.0, 2_000_000.0] {
            let calm = [point(1, packets), point(0, packets)];
            assert_eq!(attack(&calm, USUAL, &limits, None), Verdict::Calm);
        }
        let small = Point {
            cookies: 0.5,
            queue: 2.0,
            lost: 20.0,
            conntrack: Some(60.0),
            ..point(0, 400_000.0)
        };
        assert!(signs(&small).is_empty());
        assert!(!attacked(&small, USUAL, &limits));
        let evening = flood(0, 110_000.0);
        assert!(!signs(&evening).is_empty());
        assert!(!attacked(&evening, USUAL, &limits));
        let few = flood(0, 15_000.0);
        let quiet_server = Some(Usual {
            packets: 100.0,
            rx: 90_000.0,
        });
        assert!(!attacked(&few, quiet_server, &limits));
    }

    #[test]
    fn без_истории_сервера_атака_не_объявляется() {
        let limits = Limits::default();
        let points = [flood(1, 500_000.0), flood(0, 500_000.0)];
        assert_eq!(attack(&points, None, &limits, None), Verdict::Calm);
    }

    #[test]
    fn атака_подтверждается_двумя_замерами_подряд() {
        let limits = Limits::default();
        let one = [flood(1, 372_000.0), point(0, 41_000.0)];
        assert_eq!(attack(&one, USUAL, &limits, None), Verdict::Calm);
        let apart = [flood(9, 372_000.0), flood(0, 372_000.0)];
        assert_eq!(attack(&apart, USUAL, &limits, None), Verdict::Calm);
        let two = [flood(1, 372_000.0), flood(0, 300_000.0)];
        let Verdict::Open(finding) = attack(&two, USUAL, &limits, None) else {
            panic!("атака не замечена");
        };
        assert_eq!(finding.since, at(0));
        assert_eq!(finding.seen_at, at(1));
        assert_eq!(finding.value, Some(372_000.0));
        assert_eq!(finding.usual, Some(40_000.0));
        assert_eq!(finding.signs, vec![Sign::Cookies]);
    }

    #[test]
    fn каждый_признак_считается_отдельно() {
        let base = point(0, 372_000.0);
        let cases = [
            (
                Point {
                    cookies: 10.0,
                    ..base
                },
                Sign::Cookies,
            ),
            (
                Point {
                    queue: 10.0,
                    ..base
                },
                Sign::Queue,
            ),
            (
                Point {
                    lost: 4000.0,
                    ..base
                },
                Sign::Drops,
            ),
            (
                Point {
                    conntrack: Some(96.0),
                    ..base
                },
                Sign::Conntrack,
            ),
        ];
        for (point, sign) in cases {
            assert_eq!(signs(&point), vec![sign]);
            assert!(attacked(&point, USUAL, &Limits::default()));
        }
    }

    #[test]
    fn поток_поддельных_подключений_виден_и_при_малом_трафике() {
        let limits = Limits::default();
        let syn = |minute| Point {
            cookies: 3000.0,
            ..point(minute, 4000.0)
        };
        assert!(matches!(
            attack(&[syn(1), syn(0)], None, &limits, None),
            Verdict::Open(_)
        ));
    }

    #[test]
    fn атака_закрывается_после_десяти_минут_тишины() {
        let limits = Limits::default();
        let open = Some((at(0), at(5)));
        assert!(matches!(
            attack(&[flood(6, 300_000.0)], USUAL, &limits, open),
            Verdict::Hold(f) if f.since == at(0) && f.seen_at == at(6)
        ));
        assert_eq!(
            attack(&[point(14, 40_000.0)], USUAL, &limits, open),
            Verdict::Calm
        );
        assert_eq!(
            attack(&[point(15, 40_000.0)], USUAL, &limits, open),
            Verdict::Close
        );
        assert_eq!(attack(&[], USUAL, &limits, open), Verdict::Calm);
    }

    #[test]
    fn слежение_за_атаками_выключается_нулём() {
        for limits in [
            Limits {
                ratio: 0,
                ..Limits::default()
            },
            Limits {
                packets: 0,
                ..Limits::default()
            },
        ] {
            let points = [flood(1, 900_000.0), flood(0, 900_000.0)];
            assert_eq!(attack(&points, USUAL, &limits, None), Verdict::Calm);
            assert_eq!(
                attack(&points, USUAL, &limits, Some((at(0), at(1)))),
                Verdict::Close
            );
        }
    }

    #[test]
    fn перегрузка_только_если_десять_минут_подряд() {
        let now = at(10);
        assert_eq!(cpu(&busy(5..11, 99.0), None, now), Verdict::Calm);
        let Verdict::Open(finding) = cpu(&busy(0..11, 97.0), None, now) else {
            panic!("перегрузка не замечена");
        };
        assert_eq!(finding.since, at(0));
        assert_eq!(finding.value, Some(97.0));
        let mut dip = busy(0..11, 97.0);
        dip[4].cpu = Some(60.0);
        assert_eq!(cpu(&dip, None, now), Verdict::Calm);
        let mut gaps = busy(0..11, 97.0);
        gaps.retain(|p| p.at > at(6) || p.at < at(2));
        assert_eq!(cpu(&gaps, None, now), Verdict::Calm);
    }

    #[test]
    fn перегрузка_закрывается_после_пяти_спокойных_замеров() {
        let since = Some(at(0));
        let mut points = busy(16..20, 30.0);
        points.extend(busy(10..16, 97.0));
        assert!(matches!(cpu(&points, since, at(20)), Verdict::Hold(_)));
        let mut points = busy(16..21, 30.0);
        points.extend(busy(10..16, 97.0));
        assert_eq!(cpu(&points, since, at(21)), Verdict::Close);
        assert_eq!(load(&points, 0, |p| p.cpu, since, at(21)), Verdict::Close);
        assert_eq!(cpu(&[], since, at(21)), Verdict::Calm);
    }

    #[test]
    fn заполненный_диск_и_запас_при_закрытии() {
        let full = |minute, share| Point {
            disk: Some(share),
            ..point(minute, 0.0)
        };
        assert_eq!(
            disk(&[full(1, 93.0), full(0, 80.0)], 90, None),
            Verdict::Calm
        );
        assert!(matches!(
            disk(&[full(1, 93.0), full(0, 92.0)], 90, None),
            Verdict::Open(f) if f.value == Some(93.0)
        ));
        let open = Some(at(0));
        assert!(matches!(disk(&[full(5, 89.5)], 90, open), Verdict::Hold(_)));
        assert_eq!(disk(&[full(5, 88.0)], 90, open), Verdict::Close);
        assert_eq!(disk(&[full(5, 99.0)], 0, open), Verdict::Close);
        assert_eq!(disk(&[], 90, open), Verdict::Calm);
    }

    #[test]
    fn не_на_связи_без_дребезга() {
        let opened = lost(at(0), 0, 5, None, false, at(6));
        assert!(matches!(opened, Verdict::Open(f) if f.since == at(0)));
        assert_eq!(lost(at(0), 0, 5, None, false, at(5)), Verdict::Calm);
        assert_eq!(lost(at(0), 0, 5, None, true, at(60)), Verdict::Calm);
        assert_eq!(lost(at(0), 0, 0, None, false, at(600)), Verdict::Calm);
        let open = Some(at(0));
        assert!(matches!(
            lost(at(20), 1, 5, open, false, at(20)),
            Verdict::Hold(_)
        ));
        assert_eq!(lost(at(22), 3, 5, open, false, at(22)), Verdict::Close);
        assert_eq!(lost(at(0), 0, 0, open, false, at(22)), Verdict::Close);
    }

    #[test]
    fn названия_видов_и_признаков_разбираются_обратно() {
        for kind in Kind::ALL {
            assert_eq!(Kind::parse(kind.as_str()), Some(kind));
        }
        for sign in Sign::ALL {
            assert_eq!(Sign::parse(sign.as_str()), Some(sign));
        }
        assert_eq!(Kind::parse("прочее"), None);
        assert_eq!(Sign::parse("прочее"), None);
    }
}
