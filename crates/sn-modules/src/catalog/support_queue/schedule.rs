use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, TimeZone, Utc, Weekday};

const DAY_MINUTES: u32 = 24 * 60;
const SEARCH_DAYS: u32 = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Days {
    Weekdays,
    MonSat,
    All,
}

impl Days {
    pub const fn has(self, day: Weekday) -> bool {
        match self {
            Days::All => true,
            Days::MonSat => !matches!(day, Weekday::Sun),
            Days::Weekdays => !matches!(day, Weekday::Sat | Weekday::Sun),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkHours {
    pub from: u32,
    pub to: u32,
    pub days: Days,
}

impl WorkHours {
    pub const fn length(&self) -> u32 {
        if self.to > self.from {
            self.to - self.from
        } else {
            DAY_MINUTES - self.from + self.to
        }
    }

    fn window(
        &self,
        day: NaiveDate,
        offset: FixedOffset,
    ) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        if !self.days.has(day.weekday()) {
            return None;
        }
        let midnight = offset
            .from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
            .single()?
            .with_timezone(&Utc);
        let start = midnight + Duration::minutes(i64::from(self.from));
        Some((start, start + Duration::minutes(i64::from(self.length()))))
    }
}

pub fn due(
    since: DateTime<Utc>,
    sla_minutes: i64,
    work: Option<&WorkHours>,
    offset: FixedOffset,
) -> DateTime<Utc> {
    let plain = since + Duration::minutes(sla_minutes);
    let Some(work) = work else {
        return plain;
    };
    let mut left = Duration::minutes(sla_minutes);
    let Some(mut day) = since.with_timezone(&offset).date_naive().pred_opt() else {
        return plain;
    };
    for _ in 0..SEARCH_DAYS {
        if let Some((start, end)) = work.window(day, offset) {
            let from = start.max(since);
            if end > from {
                let span = end - from;
                if span >= left {
                    return from + left;
                }
                left -= span;
            }
        }
        let Some(next) = day.succ_opt() else {
            return plain;
        };
        day = next;
    }
    plain
}

pub fn is_late(due: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    due <= now
}
