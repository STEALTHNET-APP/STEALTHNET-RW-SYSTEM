use crate::subscription::Subscription;
use chrono::{DateTime, Duration, Utc};

pub const FREE_TAG: &str = "FREE";
const SAME_MOMENT: Duration = Duration::minutes(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreePeriod {
    pub started_at: DateTime<Utc>,
    pub refresh_at: DateTime<Utc>,
}

impl FreePeriod {
    fn starting(at: DateTime<Utc>, length: Duration) -> Self {
        FreePeriod {
            started_at: at,
            refresh_at: at + length,
        }
    }

    fn at(self, length: Duration, now: DateTime<Utc>) -> Self {
        if self.refresh_at > now {
            return self;
        }
        let passed = (now - self.refresh_at).num_seconds() / length.num_seconds();
        let passed = i32::try_from(passed).unwrap_or(i32::MAX);
        FreePeriod::starting(self.refresh_at + length * passed, length)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreeHistory {
    pub entered_at: DateTime<Utc>,
    pub period: Option<FreePeriod>,
    pub premium_ended_at: Option<DateTime<Utc>>,
}

impl FreeHistory {
    pub fn period_at(&self, days: u32, now: DateTime<Utc>) -> FreePeriod {
        let length = Duration::days(i64::from(days.max(1)));
        let ended = self.premium_ended_at.filter(|at| *at <= now);
        let first = match (self.period, ended) {
            (Some(period), Some(ended)) if ended > period.started_at + SAME_MOMENT => {
                FreePeriod::starting(ended, length)
            }
            (Some(period), _) => period,
            (None, Some(ended)) if ended >= self.entered_at => FreePeriod::starting(ended, length),
            (None, _) => FreePeriod::starting(now, length),
        };
        first.at(length, now)
    }
}

pub fn premium_ended_at<'s>(
    subscriptions: impl IntoIterator<Item = &'s Subscription>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    subscriptions
        .into_iter()
        .filter(|s| s.remna.is_some())
        .filter_map(|s| {
            let expired = s.mirror.expire_at?;
            Some(s.ended_at.map_or(expired, |ended| ended.min(expired)))
        })
        .filter(|at| *at <= now)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ClientId, RemnaUserId, SubscriptionId};
    use crate::subscription::{AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind};
    use chrono::TimeZone;
    use uuid::Uuid;

    fn day(day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap()
            + Duration::days(i64::from(day) - 1)
            + Duration::hours(i64::from(hour))
    }

    fn history(
        entered_at: DateTime<Utc>,
        period: Option<(DateTime<Utc>, DateTime<Utc>)>,
        premium_ended_at: Option<DateTime<Utc>>,
    ) -> FreeHistory {
        FreeHistory {
            entered_at,
            period: period.map(|(started_at, refresh_at)| FreePeriod {
                started_at,
                refresh_at,
            }),
            premium_ended_at,
        }
    }

    fn held(expire_at: Option<DateTime<Utc>>, ended_at: Option<DateTime<Utc>>) -> Subscription {
        Subscription {
            id: SubscriptionId(1),
            public_id: Uuid::nil(),
            client_id: ClientId(1),
            tariff_id: None,
            kind: SubscriptionKind::Paid,
            remna: Some(RemnaLink {
                user_id: RemnaUserId(7),
                username: "ivan".into(),
                short_uuid: Some("abcdef".into()),
            }),
            extra_devices: 0,
            period_started_at: None,
            period_days: None,
            autorenew: AutoRenewState::default(),
            mirror: RemnaMirror {
                expire_at,
                ..RemnaMirror::default()
            },
            created_at: day(1, 0),
            ended_at,
            device_limit: None,
            device_price: None,
            client_name: None,
            archived_at: None,
            deleted_by_client_at: None,
        }
    }

    #[test]
    fn после_подарка_период_считается_от_его_конца() {
        let gift = history(day(1, 9), None, Some(day(6, 9)));
        let first = gift.period_at(30, day(6, 12));
        assert_eq!(first.started_at, day(6, 9));
        assert_eq!(first.refresh_at, day(36, 9));
        let late = gift.period_at(30, day(70, 0));
        assert_eq!(late.started_at, day(66, 9));
        assert_eq!(late.refresh_at, day(96, 9));
    }

    #[test]
    fn без_недавнего_premium_период_начинается_сейчас() {
        let now = day(10, 8);
        for ended in [None, Some(day(2, 0))] {
            let period = history(now, None, ended).period_at(30, now);
            assert_eq!(period.started_at, now);
            assert_eq!(period.refresh_at, day(40, 8));
        }
    }

    #[test]
    fn период_не_сдвигается_до_даты_обновления() {
        let period = Some((day(5, 7), day(35, 7)));
        let kept = history(day(1, 0), period, Some(day(5, 7)));
        for now in [day(5, 8), day(20, 0), day(35, 6)] {
            assert_eq!(kept.period_at(30, now).refresh_at, day(35, 7), "{now}");
        }
        assert_eq!(
            kept.period_at(7, day(20, 0)).refresh_at,
            day(35, 7),
            "новая длина действует со следующего периода"
        );
        let next = kept.period_at(30, day(35, 7));
        assert_eq!(next.started_at, day(35, 7));
        assert_eq!(next.refresh_at, day(65, 7));
        let shorter = kept.period_at(7, day(35, 7));
        assert_eq!(shorter.refresh_at, day(42, 7));
    }

    #[test]
    fn пропущенные_периоды_не_копятся() {
        let period = Some((day(1, 10), day(31, 10)));
        let late = history(day(1, 0), period, None).period_at(30, day(125, 0));
        assert_eq!(late.started_at, day(121, 10));
        assert_eq!(late.refresh_at, day(151, 10));
    }

    #[test]
    fn платный_период_начинает_отсчёт_заново() {
        let period = Some((day(5, 7), day(35, 7)));
        let after = history(day(1, 0), period, Some(day(20, 3))).period_at(30, day(21, 0));
        assert_eq!(after.started_at, day(20, 3));
        assert_eq!(after.refresh_at, day(50, 3));
        let drift = Some(day(5, 7) + Duration::seconds(30));
        assert_eq!(
            history(day(1, 0), period, drift)
                .period_at(30, day(21, 0))
                .started_at,
            day(5, 7)
        );
        let ahead = history(day(1, 0), period, Some(day(90, 0))).period_at(30, day(21, 0));
        assert_eq!(ahead.started_at, day(5, 7));
    }

    #[test]
    fn конец_premium_берётся_по_последней_подписке() {
        let now = day(20, 0);
        let expired = held(Some(day(10, 0)), None);
        let closed_early = held(Some(day(30, 0)), Some(day(12, 0)));
        let closed_late = held(Some(day(8, 0)), Some(day(18, 0)));
        let ahead = held(Some(day(40, 0)), None);
        let never = Subscription {
            remna: None,
            ..held(Some(day(15, 0)), None)
        };
        assert_eq!(
            premium_ended_at([&expired, &closed_early, &closed_late, &ahead, &never], now),
            Some(day(12, 0))
        );
        assert_eq!(premium_ended_at([&ahead, &never], now), None);
        assert_eq!(premium_ended_at([&held(None, None)], now), None);
    }
}
