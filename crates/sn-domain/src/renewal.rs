use crate::DomainError;
use crate::plan::Lapse;
use crate::traffic::{TrafficPolicy, TrafficReset, unused_extra};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

pub const LATE_ALLOWANCE_MINUTES: i64 = 60;
pub const MAX_PAUSE_DAYS: u32 = 3_650;
pub const HIDDEN_RENEWAL_DAYS: i64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewalTraffic {
    #[default]
    Grow,
    Transfer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficAfterEnd {
    #[default]
    Keep,
    Burn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RenewalRules {
    pub traffic: RenewalTraffic,
    pub after_end: TrafficAfterEnd,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_days: Option<u32>,
    #[serde(skip_serializing_if = "is_off")]
    pub from_other: bool,
    #[serde(skip_serializing_if = "is_off")]
    pub when_hidden: bool,
}

fn is_off(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counter {
    pub limit: u64,
    pub used: u64,
    pub burned: u64,
    pub kept: u64,
}

impl Counter {
    pub fn new(limit: u64, used: u64, extra: u64, carries: bool) -> Self {
        let unused = unused_extra(limit, used, extra);
        let kept = if carries { unused } else { 0 };
        Counter {
            limit,
            used,
            burned: unused - kept,
            kept,
        }
    }
}

impl RenewalRules {
    pub fn is_default(&self) -> bool {
        *self == RenewalRules::default()
    }

    pub fn sold(self) -> Self {
        RenewalRules {
            when_hidden: false,
            ..self
        }
    }

    pub fn burns(&self, traffic: &TrafficPolicy) -> bool {
        self.after_end == TrafficAfterEnd::Burn
            && traffic.is_limited()
            && traffic.reset == TrafficReset::NoReset
    }

    pub fn takes_other(&self, traffic: &TrafficPolicy) -> bool {
        self.from_other
            && self.traffic == RenewalTraffic::Transfer
            && traffic.is_limited()
            && traffic.reset == TrafficReset::NoReset
    }

    pub fn renewed(&self, tariff: u64, counter: Counter, late: bool) -> Option<(u64, bool)> {
        if late && self.after_end == TrafficAfterEnd::Burn {
            return tariff.checked_add(counter.kept).map(|limit| (limit, true));
        }
        match self.traffic {
            RenewalTraffic::Transfer => counter
                .limit
                .saturating_sub(counter.used)
                .saturating_sub(counter.burned)
                .checked_add(tariff)
                .map(|limit| (limit, true)),
            RenewalTraffic::Grow => counter
                .limit
                .saturating_sub(counter.burned)
                .checked_add(tariff)
                .map(|limit| (limit, false)),
        }
    }

    pub fn validate(&self, shortest: Option<u32>) -> Result<(), DomainError> {
        let Some(days) = self.min_days else {
            return Ok(());
        };
        if days == 0 || days > MAX_PAUSE_DAYS {
            return Err(DomainError::invalid(
                "renewal",
                "от 1 до 3650 дней или пусто",
            ));
        }
        if let Some(shortest) = shortest.filter(|shortest| days >= *shortest) {
            return Err(DomainError::invalid(
                "renewal",
                format!(
                    "должно быть меньше самого короткого срока тарифа ({}), иначе клиент не успеет продлить подписку",
                    crate::format::days(shortest)
                ),
            ));
        }
        Ok(())
    }
}

pub fn hidden_renewal_open(expire_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    expire_at.is_none_or(|at| now - at <= Duration::days(HIDDEN_RENEWAL_DAYS))
}

pub fn burn_deadline(expire_at: DateTime<Utc>, lapse: Option<Lapse>) -> DateTime<Utc> {
    lapse.map_or(expire_at, |lapse| lapse.until.max(expire_at))
        + Duration::minutes(LATE_ALLOWANCE_MINUTES)
}

pub fn paid_late(
    expire_at: DateTime<Utc>,
    lapse: Option<Lapse>,
    paid_at: DateTime<Utc>,
    charged_at: Option<DateTime<Utc>>,
) -> bool {
    charged_at.map_or(paid_at, |at| at.min(paid_at)) > burn_deadline(expire_at, lapse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traffic::GIB;
    use chrono::TimeZone;

    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, day, hour, minute, 0)
            .unwrap()
    }

    fn counter(limit: u64, used: u64) -> Counter {
        Counter {
            limit: limit * GIB,
            used: used * GIB,
            burned: 0,
            kept: 0,
        }
    }

    #[test]
    fn без_настроек_лимит_растёт_и_счётчик_не_трогается() {
        let rules = RenewalRules::default();
        assert!(rules.is_default());
        for late in [false, true] {
            assert_eq!(
                rules.renewed(100 * GIB, counter(100, 40), late),
                Some((200 * GIB, false))
            );
        }
    }

    #[test]
    fn остаток_переносится_со_сбросом() {
        let rules = RenewalRules {
            traffic: RenewalTraffic::Transfer,
            ..Default::default()
        };
        for late in [false, true] {
            assert_eq!(
                rules.renewed(100 * GIB, counter(100, 40), late),
                Some((160 * GIB, true))
            );
        }
        assert_eq!(
            rules.renewed(100 * GIB, counter(100, 130), false),
            Some((100 * GIB, true))
        );
    }

    #[test]
    fn после_конца_остаток_сгорает_кроме_докупленного() {
        for traffic in [RenewalTraffic::Grow, RenewalTraffic::Transfer] {
            let rules = RenewalRules {
                traffic,
                after_end: TrafficAfterEnd::Burn,
                ..Default::default()
            };
            let mut packs = counter(150, 40);
            packs.kept = 50 * GIB;
            assert_eq!(
                rules.renewed(100 * GIB, packs, true),
                Some((150 * GIB, true))
            );
        }
    }

    #[test]
    fn опоздание_считается_от_настоящего_конца() {
        let end = at(10, 12, 0);
        assert!(!paid_late(end, None, at(10, 12, 59), None));
        assert!(!paid_late(end, None, at(10, 13, 0), None));
        assert!(paid_late(end, None, at(10, 14, 0), None));
        assert!(!paid_late(end, None, at(10, 14, 0), Some(at(10, 12, 30))));
        let lapse = Lapse {
            ended_at: end,
            until: at(13, 12, 0),
        };
        assert!(!paid_late(lapse.until, Some(lapse), at(12, 12, 0), None));
        assert!(paid_late(lapse.until, Some(lapse), at(13, 14, 0), None));
    }

    #[test]
    fn пауза_короче_самого_короткого_срока() {
        let pause = |days| RenewalRules {
            min_days: Some(days),
            ..Default::default()
        };
        assert!(pause(10).validate(Some(30)).is_ok());
        assert!(pause(10).validate(None).is_ok());
        assert!(pause(30).validate(Some(30)).is_err());
        assert!(pause(0).validate(None).is_err());
        assert!(pause(4000).validate(None).is_err());
        assert!(RenewalRules::default().validate(Some(1)).is_ok());
    }

    #[test]
    fn с_другого_тарифа_переносит_только_включённый_перенос() {
        let limited = |reset| TrafficPolicy {
            limit_bytes: Some(90 * GIB),
            reset,
        };
        let on = RenewalRules {
            traffic: RenewalTraffic::Transfer,
            from_other: true,
            ..Default::default()
        };
        assert!(on.takes_other(&limited(TrafficReset::NoReset)));
        assert!(!on.takes_other(&limited(TrafficReset::Month)));
        assert!(!on.takes_other(&limited(TrafficReset::OnPayment)));
        assert!(!on.takes_other(&TrafficPolicy::UNLIMITED));
        for off in [
            RenewalRules {
                from_other: false,
                ..on
            },
            RenewalRules {
                traffic: RenewalTraffic::Grow,
                ..on
            },
        ] {
            assert!(!off.takes_other(&limited(TrafficReset::NoReset)));
        }
        assert_eq!(
            serde_json::to_value(RenewalRules {
                from_other: false,
                ..on
            })
            .unwrap()
            .get("from_other"),
            None
        );
    }

    #[test]
    fn старые_записи_читаются_без_настроек() {
        assert!(
            serde_json::from_str::<RenewalRules>("{}")
                .unwrap()
                .is_default()
        );
        let old = serde_json::json!({"traffic": "transfer", "after_end": "burn"});
        let read: RenewalRules = serde_json::from_value(old.clone()).unwrap();
        assert!(!read.when_hidden);
        assert_eq!(serde_json::to_value(read).unwrap(), old);
    }

    #[test]
    fn скрытый_тариф_продлевается_девяносто_дней_после_конца() {
        let end = at(1, 12, 0);
        assert!(hidden_renewal_open(None, end));
        assert!(hidden_renewal_open(Some(end), end - Duration::days(30)));
        assert!(hidden_renewal_open(Some(end), end + Duration::days(90)));
        assert!(!hidden_renewal_open(
            Some(end),
            end + Duration::days(90) + Duration::seconds(1)
        ));
    }
}
