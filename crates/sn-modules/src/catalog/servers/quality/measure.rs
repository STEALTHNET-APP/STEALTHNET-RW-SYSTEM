use serde::Serialize;
use serde_json::Value;
use std::net::IpAddr;

pub const ROWS_MOST: usize = 4000;
const FIELDS: usize = 11;
const PEOPLE_MOST: f64 = 1e6;
const COUNT_MOST: f64 = 1e12;
const SCALE: f64 = 1000.0;
const FASTEST_BYTES: f64 = 1.25e10;
const SLOWEST_MICROS: f64 = 6e7;
const MEGABIT_BYTES: f64 = 125_000.0;

const SHOWN_PEOPLE: i64 = 3;
const SHOWN_ACTIVE: i64 = 30;
const SPEEDS_LEAST: i64 = 10;
const DELAYS_LEAST: i64 = 30;
const SENT_LEAST: i64 = 5_000;
const OPENED_LEAST: i64 = 20;
const USUAL_ACTIVE: i64 = 100;
const USUAL_DAYS: i64 = 2;

const STUCK_LEAST: f64 = 10.0;
const STUCK_TIMES: f64 = 3.0;
const STUCK_MORE: f64 = 5.0;
const SLOW_WARN: f64 = 0.5;
const SLOW_BAD: f64 = 0.25;
const LOSS_WARN: f64 = 5.0;
const LOSS_BAD: f64 = 15.0;
const LOSS_TIMES: f64 = 3.0;
const DELAY_TIMES: f64 = 2.0;
const DELAY_MORE: f64 = 100.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, sqlx::FromRow)]
pub struct Sum {
    pub people: i64,
    pub active: i64,
    pub sent: i64,
    pub lost: i64,
    pub speeds: i64,
    pub speed: i64,
    pub delays: i64,
    pub delay: i64,
    pub passed: i64,
    pub stuck: i64,
}

impl Sum {
    pub fn add(&mut self, other: &Sum) {
        self.people += other.people;
        self.active += other.active;
        self.sent += other.sent;
        self.lost += other.lost;
        self.speeds += other.speeds;
        self.speed += other.speed;
        self.delays += other.delays;
        self.delay += other.delay;
        self.passed += other.passed;
        self.stuck += other.stuck;
    }

    pub fn shown(&self) -> bool {
        let opened = self.passed + self.stuck;
        self.people >= SHOWN_PEOPLE && (self.active >= SHOWN_ACTIVE || opened >= SHOWN_ACTIVE)
    }

    pub fn usual(&self, days: i64) -> bool {
        days >= USUAL_DAYS && self.active >= USUAL_ACTIVE
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub net: IpAddr,
    pub sum: Sum,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    pub failed: bool,
    pub rows: Vec<Row>,
}

fn whole(value: &Value, most: f64) -> Option<i64> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(0.0, most) as i64)
}

fn logs(value: &Value, times: i64, most: f64) -> Option<i64> {
    let each = (most.ln() * SCALE).ceil();
    whole(value, times as f64 * each)
}

fn row(value: &Value) -> Option<Row> {
    let list = value.as_array().filter(|list| list.len() >= FIELDS)?;
    let count = |index: usize| whole(&list[index], COUNT_MOST);
    let (speeds, delays) = (count(5)?, count(7)?);
    let sent = count(3)?;
    Some(Row {
        net: list[0].as_str()?.parse().ok()?,
        sum: Sum {
            people: whole(&list[1], PEOPLE_MOST)?,
            active: count(2)?,
            sent,
            lost: count(4)?.min(sent),
            speeds,
            speed: logs(&list[6], speeds, FASTEST_BYTES)?,
            delays,
            delay: logs(&list[8], delays, SLOWEST_MICROS)?,
            passed: count(9)?,
            stuck: count(10)?,
        },
    })
}

impl Batch {
    pub fn parse(body: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(body).ok()?;
        let list = value.get("rows")?.as_array()?;
        Some(Batch {
            failed: value
                .get("failed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            rows: list.iter().take(ROWS_MOST).filter_map(row).collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Metrics {
    pub speed: Option<f64>,
    pub stuck: Option<f64>,
    pub loss: Option<f64>,
    pub delay: Option<f64>,
}

fn share(part: i64, whole: i64) -> f64 {
    part as f64 * 100.0 / whole as f64
}

fn middle(sum: i64, count: i64) -> f64 {
    (sum as f64 / count as f64 / SCALE).exp()
}

fn rounded(value: f64) -> f64 {
    let digits = if value < 10.0 { 100.0 } else { 10.0 };
    (value * digits).round() / digits
}

impl Metrics {
    pub fn of(sum: &Sum) -> Self {
        let opened = sum.passed + sum.stuck;
        Metrics {
            speed: (sum.speeds >= SPEEDS_LEAST)
                .then(|| rounded(middle(sum.speed, sum.speeds) / MEGABIT_BYTES)),
            stuck: (opened >= OPENED_LEAST).then(|| rounded(share(sum.stuck, opened))),
            loss: (sum.sent >= SENT_LEAST).then(|| rounded(share(sum.lost, sum.sent))),
            delay: (sum.delays >= DELAYS_LEAST)
                .then(|| rounded(middle(sum.delay, sum.delays) / SCALE)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Bad,
    Warn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Stuck,
    Speed,
    Loss,
    Delay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Verdict {
    pub level: Level,
    pub reason: Reason,
}

pub fn judge(now: &Metrics, usual: &Metrics) -> Vec<Verdict> {
    let mut found = Vec::new();
    let mut add = |level, reason| found.push(Verdict { level, reason });
    if let (Some(now), Some(usual)) = (now.stuck, usual.stuck)
        && now >= STUCK_LEAST
        && now >= usual * STUCK_TIMES + STUCK_MORE
    {
        add(Level::Bad, Reason::Stuck);
    }
    if let (Some(now), Some(usual)) = (now.speed, usual.speed) {
        if now <= usual * SLOW_BAD {
            add(Level::Bad, Reason::Speed);
        } else if now <= usual * SLOW_WARN {
            add(Level::Warn, Reason::Speed);
        }
    }
    if let (Some(now), Some(usual)) = (now.loss, usual.loss)
        && now >= usual * LOSS_TIMES
    {
        if now >= LOSS_BAD {
            add(Level::Bad, Reason::Loss);
        } else if now >= LOSS_WARN {
            add(Level::Warn, Reason::Loss);
        }
    }
    if let (Some(now), Some(usual)) = (now.delay, usual.delay)
        && now >= usual * DELAY_TIMES
        && now - usual >= DELAY_MORE
    {
        add(Level::Warn, Reason::Delay);
    }
    found.sort_unstable();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn metrics(speed: f64, stuck: f64, loss: f64, delay: f64) -> Metrics {
        Metrics {
            speed: Some(speed),
            stuck: Some(stuck),
            loss: Some(loss),
            delay: Some(delay),
        }
    }

    fn logs_of(value: f64, times: i64) -> i64 {
        (value.ln() * SCALE).round() as i64 * times
    }

    #[test]
    fn строка_замера_разбирается_и_обрезается() {
        let batch = Batch::parse(
            json!({
                "agent": "1.1.0", "failed": false, "новое": 1,
                "rows": [
                    ["203.0.113.0", 2, 30, 1000, 12, 4, 60_000, 30, 324_000, 5, 1],
                    ["2001:db8:1::", 1, 1, 10, 900, 1, 9e15, 1, -5, 0, 0, "новое поле"],
                    ["не адрес", 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
                    ["203.0.113.0", "много", 1, 1, 1, 1, 1, 1, 1, 1, 1],
                    ["203.0.113.0", 1, 1],
                    {"net": "203.0.113.0"},
                    null
                ]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        assert!(!batch.failed);
        assert_eq!(batch.rows.len(), 2);
        assert_eq!(
            batch.rows[0],
            Row {
                net: "203.0.113.0".parse().unwrap(),
                sum: Sum {
                    people: 2,
                    active: 30,
                    sent: 1000,
                    lost: 12,
                    speeds: 4,
                    speed: 60_000,
                    delays: 30,
                    delay: 324_000,
                    passed: 5,
                    stuck: 1,
                },
            }
        );
        let odd = batch.rows[1].sum;
        assert_eq!(odd.lost, 10);
        assert_eq!(odd.delay, 0);
        assert!(odd.speed < 30_000, "{}", odd.speed);

        for body in ["", "[]", "{}", "{\"rows\":1}", "null", "{\"rows\":["] {
            assert_eq!(Batch::parse(body.as_bytes()), None, "{body}");
        }
        let failed = Batch::parse(b"{\"failed\":true,\"rows\":[]}").unwrap();
        assert!(failed.failed && failed.rows.is_empty());
        let many = format!(
            "{{\"rows\":[{}]}}",
            vec!["[\"203.0.113.0\",1,1,1,1,1,1,1,1,1,1]"; ROWS_MOST + 50].join(",")
        );
        assert_eq!(Batch::parse(many.as_bytes()).unwrap().rows.len(), ROWS_MOST);
    }

    #[test]
    fn показатели_понятными_единицами() {
        let sum = Sum {
            people: 5,
            active: 100,
            sent: 10_000,
            lost: 60,
            speeds: 50,
            speed: logs_of(3_000_000.0, 50),
            delays: 100,
            delay: logs_of(66_000.0, 100),
            passed: 59,
            stuck: 41,
        };
        assert_eq!(
            Metrics::of(&sum),
            Metrics {
                speed: Some(24.0),
                stuck: Some(41.0),
                loss: Some(0.6),
                delay: Some(66.0),
            }
        );
        assert_eq!(Metrics::of(&Sum::default()), Metrics::default());
        assert!(sum.shown());
        assert!(!Sum { people: 2, ..sum }.shown());
        assert!(sum.usual(2));
        assert!(!sum.usual(1));
    }

    #[test]
    fn цвет_только_когда_заметно_хуже_обычного() {
        let usual = metrics(24.0, 0.4, 0.6, 66.0);
        for now in [
            usual,
            metrics(13.0, 4.0, 1.5, 140.0),
            metrics(60.0, 0.0, 0.1, 20.0),
            metrics(24.0, 9.9, 0.6, 66.0),
            metrics(24.0, 0.4, 4.9, 66.0),
            metrics(24.0, 0.4, 0.6, 160.0),
            Metrics::default(),
        ] {
            assert_eq!(judge(&now, &usual), [], "{now:?}");
        }
        let bad = |reason| Verdict {
            level: Level::Bad,
            reason,
        };
        let warn = |reason| Verdict {
            level: Level::Warn,
            reason,
        };
        for (now, expected) in [
            (metrics(24.0, 41.0, 0.6, 66.0), vec![bad(Reason::Stuck)]),
            (metrics(5.0, 0.4, 0.6, 66.0), vec![bad(Reason::Speed)]),
            (metrics(12.0, 0.4, 0.6, 66.0), vec![warn(Reason::Speed)]),
            (metrics(24.0, 0.4, 6.0, 66.0), vec![warn(Reason::Loss)]),
            (metrics(24.0, 0.4, 18.0, 66.0), vec![bad(Reason::Loss)]),
            (metrics(24.0, 0.4, 0.6, 200.0), vec![warn(Reason::Delay)]),
            (
                metrics(12.0, 0.4, 18.0, 400.0),
                vec![bad(Reason::Loss), warn(Reason::Speed), warn(Reason::Delay)],
            ),
            (
                metrics(3.1, 41.0, 18.0, 70.0),
                vec![bad(Reason::Stuck), bad(Reason::Speed), bad(Reason::Loss)],
            ),
        ] {
            assert_eq!(judge(&now, &usual), expected, "{now:?}");
        }
    }

    #[test]
    fn вечно_плохой_канал_не_красится() {
        let usual = metrics(2.0, 20.0, 12.0, 400.0);
        assert_eq!(judge(&metrics(1.9, 35.0, 20.0, 600.0), &usual), []);
    }

    #[test]
    fn без_обычного_цвета_нет() {
        assert_eq!(
            judge(&metrics(0.1, 90.0, 90.0, 9000.0), &Metrics::default()),
            []
        );
    }
}
