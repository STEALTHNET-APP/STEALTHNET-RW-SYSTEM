use crate::DomainError;
use crate::client::Locale;
use crate::ids::TariffId;
use crate::promotion::{PERCENT_MAX, PERCENT_MIN, PromotionTerms, TARIFFS_MAX};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const REASON_MAX: usize = 300;

pub const fn title(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Личная скидка",
        Locale::En => "Personal discount",
    }
}

pub const fn invitation_title(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Скидка по приглашению",
        Locale::En => "Invitation discount",
    }
}

pub fn shown_title(name: &str, locale: Locale) -> &'static str {
    let invitation = [Locale::Ru, Locale::En]
        .into_iter()
        .any(|known| name == invitation_title(known));
    if invitation {
        invitation_title(locale)
    } else {
        title(locale)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDiscount {
    pub id: i64,
    pub percent: u8,
    pub once: bool,
    #[serde(default)]
    pub payments: Option<u32>,
    #[serde(default)]
    pub invitation: bool,
    pub tariff_ids: Vec<TariffId>,
    pub ends_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDiscountDraft {
    pub percent: u8,
    pub once: bool,
    #[serde(default)]
    pub payments: Option<u32>,
    pub tariff_ids: Vec<TariffId>,
    pub ends_at: Option<DateTime<Utc>>,
    pub reason: Option<String>,
}

impl ClientDiscount {
    pub fn covers(&self, tariff_id: TariffId) -> bool {
        self.tariff_ids.is_empty() || self.tariff_ids.contains(&tariff_id)
    }

    pub fn live_at(&self, now: DateTime<Utc>) -> bool {
        self.ends_at.is_none_or(|end| now < end)
    }

    pub fn limit(&self) -> Option<u32> {
        if self.once { Some(1) } else { self.payments }
    }

    pub fn terms(&self) -> PromotionTerms {
        let name = if self.invitation {
            invitation_title(Locale::Ru)
        } else {
            title(Locale::Ru)
        };
        PromotionTerms {
            id: self.id,
            name: name.into(),
            percent: self.percent,
            ends_at: self.ends_at,
            personal: true,
            invitation: self.invitation,
        }
    }
}

impl ClientDiscountDraft {
    pub fn checked(mut self, now: DateTime<Utc>) -> Result<ClientDiscountDraft, DomainError> {
        if !(PERCENT_MIN..=PERCENT_MAX).contains(&self.percent) {
            return Err(DomainError::invalid(
                "percent",
                format!("скидка — от {PERCENT_MIN} до {PERCENT_MAX} %"),
            ));
        }
        let mut ids = Vec::with_capacity(self.tariff_ids.len());
        for id in &self.tariff_ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        if ids.len() > TARIFFS_MAX {
            return Err(DomainError::invalid(
                "tariff_ids",
                "слишком много тарифов в одной скидке",
            ));
        }
        self.tariff_ids = ids;
        if self.ends_at.is_some_and(|end| end <= now) {
            return Err(DomainError::invalid("ends_at", "срок скидки уже прошёл"));
        }
        self.reason = self
            .reason
            .map(|reason| reason.trim().to_string())
            .filter(|reason| !reason.is_empty());
        if self
            .reason
            .as_ref()
            .is_some_and(|reason| reason.chars().count() > REASON_MAX)
        {
            return Err(DomainError::invalid(
                "reason",
                format!("причина — не длиннее {REASON_MAX} знаков"),
            ));
        }
        Ok(self)
    }
}

pub fn best_for(
    discounts: &[ClientDiscount],
    tariff_id: TariffId,
    now: DateTime<Utc>,
) -> Option<PromotionTerms> {
    discounts
        .iter()
        .filter(|d| d.live_at(now) && d.covers(tariff_id))
        .min_by_key(|d| {
            (
                std::cmp::Reverse(d.percent),
                d.limit().is_some(),
                d.ends_at.is_none(),
                d.ends_at,
                d.id,
            )
        })
        .map(ClientDiscount::terms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap()
    }

    fn discount(id: i64, percent: u8, once: bool) -> ClientDiscount {
        ClientDiscount {
            id,
            percent,
            once,
            ..ClientDiscount::default()
        }
    }

    fn draft() -> ClientDiscountDraft {
        ClientDiscountDraft {
            percent: 20,
            once: true,
            payments: None,
            tariff_ids: Vec::new(),
            ends_at: None,
            reason: Some("  давно с нами ".into()),
        }
    }

    #[test]
    fn скидка_действует_на_свои_тарифы_и_до_своего_срока() {
        let all = discount(1, 20, false);
        assert!(all.covers(TariffId(1)) && all.covers(TariffId(9)));
        assert!(all.live_at(at(31, 0)));
        let narrow = ClientDiscount {
            tariff_ids: vec![TariffId(2)],
            ends_at: Some(at(20, 12)),
            ..discount(2, 30, true)
        };
        assert!(!narrow.covers(TariffId(1)) && narrow.covers(TariffId(2)));
        assert!(narrow.live_at(at(20, 11)) && !narrow.live_at(at(20, 12)));
        let list = [all, narrow];
        assert_eq!(best_for(&list, TariffId(1), at(19, 0)).unwrap().id, 1);
        assert_eq!(best_for(&list, TariffId(2), at(19, 0)).unwrap().id, 2);
        assert_eq!(best_for(&list, TariffId(2), at(21, 0)).unwrap().id, 1);
    }

    #[test]
    fn из_равных_скидок_разовая_бережётся_а_срочная_идёт_первой() {
        let now = at(16, 0);
        let once = discount(1, 20, true);
        let always = discount(2, 20, false);
        let until = ClientDiscount {
            ends_at: Some(at(20, 0)),
            ..discount(3, 20, false)
        };
        let pick = |list: &[ClientDiscount]| best_for(list, TariffId(1), now).unwrap().id;
        assert_eq!(pick(&[once.clone(), always.clone()]), 2);
        assert_eq!(pick(&[once.clone(), always.clone(), until.clone()]), 3);
        assert_eq!(pick(&[discount(4, 30, true), always, until]), 4);
        assert!(best_for(&[], TariffId(1), now).is_none());
        let terms = best_for(&[once], TariffId(1), now).unwrap();
        assert_eq!(
            (terms.name.as_str(), terms.percent, terms.personal),
            ("Личная скидка", 20, true)
        );
    }

    #[test]
    fn скидка_по_приглашению_называется_своим_именем_и_считает_оплаты() {
        let invited = ClientDiscount {
            payments: Some(3),
            invitation: true,
            ..discount(5, 10, false)
        };
        assert_eq!(invited.limit(), Some(3));
        assert_eq!(discount(1, 10, true).limit(), Some(1));
        assert_eq!(discount(1, 10, false).limit(), None);
        let terms = invited.terms();
        assert_eq!(terms.name, "Скидка по приглашению");
        assert!(terms.personal && terms.invitation);
        for name in ["Скидка по приглашению", "Invitation discount"] {
            assert_eq!(shown_title(name, Locale::En), "Invitation discount");
            assert_eq!(shown_title(name, Locale::Ru), "Скидка по приглашению");
        }
        assert_eq!(
            shown_title("Личная скидка", Locale::En),
            "Personal discount"
        );
        let always = discount(9, 10, false);
        let picked = best_for(&[invited, always], TariffId(1), at(16, 0));
        assert_eq!(picked.unwrap().id, 9);
    }

    #[test]
    fn проверка_полей_скидки() {
        let now = at(16, 0);
        let checked = ClientDiscountDraft {
            tariff_ids: vec![TariffId(2), TariffId(1), TariffId(2)],
            ..draft()
        }
        .checked(now)
        .unwrap();
        assert_eq!(checked.tariff_ids, vec![TariffId(2), TariffId(1)]);
        assert_eq!(checked.reason.as_deref(), Some("давно с нами"));
        let blank = ClientDiscountDraft {
            reason: Some("   ".into()),
            ..draft()
        };
        assert_eq!(blank.checked(now).unwrap().reason, None);
        for (broken, field) in [
            (
                ClientDiscountDraft {
                    percent: 0,
                    ..draft()
                },
                "percent",
            ),
            (
                ClientDiscountDraft {
                    percent: 91,
                    ..draft()
                },
                "percent",
            ),
            (
                ClientDiscountDraft {
                    ends_at: Some(now),
                    ..draft()
                },
                "ends_at",
            ),
            (
                ClientDiscountDraft {
                    tariff_ids: (0..=TARIFFS_MAX as i64).map(TariffId).collect(),
                    ..draft()
                },
                "tariff_ids",
            ),
            (
                ClientDiscountDraft {
                    reason: Some("я".repeat(REASON_MAX + 1)),
                    ..draft()
                },
                "reason",
            ),
        ] {
            match broken.checked(now) {
                Err(DomainError::InvalidValue { field: got, .. }) => assert_eq!(got, field),
                other => panic!("{field}: {other:?}"),
            }
        }
    }
}
