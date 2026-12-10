use chrono::{
    DateTime, Datelike, Days, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub span: Span,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    Today,
    Yesterday,
    Week,
    Month,
}

fn number(raw: &str, digits: std::ops::RangeInclusive<usize>) -> Option<u32> {
    let plain = digits.contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| raw.parse().ok()).flatten()
}

fn moment(raw: &str) -> Option<NaiveDateTime> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    let [day, month, year, hour, minute] = parts[..] else {
        return None;
    };
    NaiveDate::from_ymd_opt(
        i32::try_from(number(year, 4..=4)?).ok()?,
        number(month, 1..=2)?,
        number(day, 1..=2)?,
    )?
    .and_hms_opt(number(hour, 1..=2)?, number(minute, 1..=2)?, 0)
}

pub fn parse(text: &str) -> Option<Request> {
    let parts: Vec<&str> = text.trim().split('|').collect();
    let [from, to, source] = parts[..] else {
        return None;
    };
    let span = Span {
        from: moment(from)?,
        to: moment(to)?,
    };
    let source = source.trim();
    let clean = !source.is_empty()
        && source.chars().count() <= super::SOURCE_MAX
        && !source.chars().any(char::is_control);
    (clean && span.from <= span.to).then(|| Request {
        span,
        source: source.to_string(),
    })
}

fn moment_in(at: NaiveDateTime, offset: FixedOffset) -> DateTime<Utc> {
    (at - Duration::seconds(i64::from(offset.local_minus_utc()))).and_utc()
}

impl Span {
    pub fn days(from: NaiveDate, to: NaiveDate) -> Span {
        Span {
            from: from.and_time(NaiveTime::MIN),
            to: to.and_time(NaiveTime::from_hms_opt(23, 59, 0).unwrap_or_default()),
        }
    }

    pub fn bounds(&self, offset: FixedOffset) -> (DateTime<Utc>, DateTime<Utc>) {
        (
            moment_in(self.from, offset),
            moment_in(self.to, offset) + Duration::minutes(1),
        )
    }

    pub fn text(&self) -> String {
        let show = |at: NaiveDateTime| at.format("%d.%m.%Y %H:%M").to_string();
        format!("{} – {}", show(self.from), show(self.to))
    }

    pub fn request(&self, source: &str) -> String {
        let show = |at: NaiveDateTime| at.format("%d:%m:%Y:%H:%M").to_string();
        format!("{}|{}|{source}", show(self.from), show(self.to))
    }
}

impl Quick {
    pub const ALL: [Quick; 4] = [Quick::Today, Quick::Yesterday, Quick::Week, Quick::Month];

    pub const fn code(self) -> &'static str {
        match self {
            Quick::Today => "today",
            Quick::Yesterday => "yesterday",
            Quick::Week => "week",
            Quick::Month => "month",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Quick::Today => "Сегодня",
            Quick::Yesterday => "Вчера",
            Quick::Week => "7 дней",
            Quick::Month => "Этот месяц",
        }
    }

    pub fn parse(code: &str) -> Option<Quick> {
        Quick::ALL.into_iter().find(|quick| quick.code() == code)
    }

    pub fn span(self, today: NaiveDate) -> Span {
        let back = |days| today.checked_sub_days(Days::new(days)).unwrap_or(today);
        match self {
            Quick::Today => Span::days(today, today),
            Quick::Yesterday => Span::days(back(1), back(1)),
            Quick::Week => Span::days(back(6), today),
            Quick::Month => Span::days(today.with_day(1).unwrap_or(today), today),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn верный_запрос_разбирается() {
        let want = Request {
            span: Span {
                from: NaiveDate::from_ymd_opt(2026, 12, 1)
                    .unwrap()
                    .and_hms_opt(0, 5, 0)
                    .unwrap(),
                to: NaiveDate::from_ymd_opt(2026, 12, 9)
                    .unwrap()
                    .and_hms_opt(23, 59, 0)
                    .unwrap(),
            },
            source: "north_blog".into(),
        };
        for text in [
            "01:12:2026:00:05|09:12:2026:23:59|north_blog",
            "  01:12:2026:00:05 | 09:12:2026:23:59 |  north_blog  ",
            "1:12:2026:0:5|9:12:2026:23:59|north_blog",
            "\n01:12:2026:00:05|09:12:2026:23:59|north_blog\n",
        ] {
            assert_eq!(parse(text), Some(want.clone()), "{text:?}");
        }
        assert_eq!(
            parse("01:12:2026:00:05|09:12:2026:23:59|North_Blog")
                .unwrap()
                .source,
            "North_Blog"
        );
        let minute = parse("01:12:2026:10:00|01:12:2026:10:00|tg_city").unwrap();
        assert_eq!(minute.span.from, minute.span.to);
    }

    #[test]
    fn неверный_запрос_не_разбирается() {
        for text in [
            "",
            "привет",
            "01:12:2026:00:00|09:12:2026:23:59",
            "01:12:2026:00:00|09:12:2026:23:59|",
            "01:12:2026:00:00|09:12:2026:23:59|   ",
            "01:12:2026:00:00|09:12:2026:23:59|north_blog|tg_city",
            "01:12:2026:00:00|09:12:2026:23:59|north_blog|",
            "09:12:2026:23:59|01:12:2026:00:00|north_blog",
            "31:02:2026:00:00|09:12:2026:23:59|north_blog",
            "01:13:2026:00:00|09:12:2026:23:59|north_blog",
            "01:12:2026:24:00|09:12:2026:23:59|north_blog",
            "01:12:2026:00:60|09:12:2026:23:59|north_blog",
            "01:12:26:00:00|09:12:2026:23:59|north_blog",
            "01:12:2026|09:12:2026|north_blog",
            "01:12:2026:00:00:00|09:12:2026:23:59:00|north_blog",
            "01.12.2026 00:00|09.12.2026 23:59|north_blog",
            "+1:12:2026:00:00|09:12:2026:23:59|north_blog",
            "01:12:2026:00: 5|09:12:2026:23:59|north_blog",
            "٠١:12:2026:00:00|09:12:2026:23:59|north_blog",
            "01:12:2026:00:00|09:12:2026:23:59|north\u{7}blog",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        let long = "x".repeat(super::super::SOURCE_MAX + 1);
        assert_eq!(
            parse(&format!("01:12:2026:00:00|09:12:2026:23:59|{long}")),
            None
        );
    }

    #[test]
    fn границы_включительно_и_в_поясе_панели() {
        let span = parse("01:12:2026:00:00|01:12:2026:00:00|x").unwrap().span;
        let moscow = FixedOffset::east_opt(3 * 3600).unwrap();
        let (start, end) = span.bounds(moscow);
        assert_eq!(start.to_rfc3339(), "2026-11-30T21:00:00+00:00");
        assert_eq!(end.to_rfc3339(), "2026-11-30T21:01:00+00:00");
        let west = FixedOffset::west_opt(5 * 3600 + 1800).unwrap();
        assert_eq!(
            span.bounds(west).0.to_rfc3339(),
            "2026-12-01T05:30:00+00:00"
        );
    }

    #[test]
    fn готовые_периоды_и_пример() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let text = |quick: Quick| quick.span(today).text();
        assert_eq!(text(Quick::Today), "10.12.2026 00:00 – 10.12.2026 23:59");
        assert_eq!(
            text(Quick::Yesterday),
            "09.12.2026 00:00 – 09.12.2026 23:59"
        );
        assert_eq!(text(Quick::Week), "04.12.2026 00:00 – 10.12.2026 23:59");
        assert_eq!(text(Quick::Month), "01.12.2026 00:00 – 10.12.2026 23:59");
        for quick in Quick::ALL {
            assert_eq!(Quick::parse(quick.code()), Some(quick));
            let span = quick.span(today);
            assert_eq!(
                parse(&span.request("tg_city")),
                Some(Request {
                    span,
                    source: "tg_city".into()
                })
            );
        }
        assert_eq!(Quick::parse("year"), None);
    }
}
