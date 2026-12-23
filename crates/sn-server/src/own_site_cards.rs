use crate::own_site::etag_of;
use crate::state::AppState;
use crate::static_landing::{devices_text, money, month_text, term_name, traffic_text};
use axum::body::Bytes;
use serde::Serialize;
use sn_domain::client::Locale;
use sn_domain::site_template::{Card, fill_cards};
use sn_domain::tariff::PeriodOffer;
use sn_domain::traffic::TrafficPolicy;
use sn_services::checkout::PublicOffer;
use sn_services::own_site::{SiteFile, SiteFiles};
use std::sync::Arc;

const GUEST_BUY: &str = "/buy";
const CABINET_PAY: &str = "/cabinet/pay";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TariffCards {
    pub id: i64,
    pub name: String,
    pub cards: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shelf {
    pub every: bool,
    pub usual: Vec<Card>,
    pub tariffs: Vec<TariffCards>,
}

fn card(offer: &PublicOffer, period: &PeriodOffer, pay: &str, lang: Locale) -> Card {
    let tariff = &offer.tariff;
    let traffic = TrafficPolicy {
        limit_bytes: period.traffic_limit_bytes.or(tariff.traffic.limit_bytes),
        ..tariff.traffic
    };
    let mut card = Card::from([
        ("name", tariff.name.clone()),
        ("term", term_name(period, lang)),
        ("price", money(period.price, lang)),
        ("devices", devices_text(tariff.devices.included, lang)),
        ("traffic", traffic_text(&traffic, lang)),
        (
            "link",
            format!("{pay}?tariff={}&period={}", tariff.id, period.period_id),
        ),
    ]);
    let promotion = period.promotion.as_ref();
    if let Some(promotion) = promotion {
        card.insert("old", money(promotion.full_price, lang));
    }
    if period.months > 1 {
        card.insert("month", month_text(period.per_month, lang));
    }
    if let Some(percent) = promotion
        .map(|promotion| promotion.percent)
        .or(period.savings_percent)
    {
        card.insert("discount", format!("−{percent}%"));
    }
    if let Some(text) = tariff
        .description
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        card.insert("text", text.to_string());
    }
    card
}

pub fn shelf(offers: &[PublicOffer], guest: bool, lang: Locale) -> Shelf {
    let pay = if guest { GUEST_BUY } else { CABINET_PAY };
    let tariffs: Vec<TariffCards> = offers
        .iter()
        .filter(|offer| !offer.periods.is_empty())
        .map(|offer| TariffCards {
            id: offer.tariff.id.0,
            name: offer.tariff.name.clone(),
            cards: offer
                .periods
                .iter()
                .map(|period| card(offer, period, pay, lang))
                .collect(),
        })
        .collect();
    let every = tariffs.len() > 1 && tariffs.iter().all(|tariff| tariff.cards.len() == 1);
    let shown = if every { tariffs.len() } else { 1 };
    Shelf {
        every,
        usual: tariffs
            .iter()
            .take(shown)
            .flat_map(|tariff| tariff.cards.clone())
            .collect(),
        tariffs,
    }
}

impl Shelf {
    fn cards(&self, picked: Option<i64>) -> Vec<Card> {
        match picked {
            None => self.usual.clone(),
            Some(id) => self
                .tariffs
                .iter()
                .find(|tariff| tariff.id == id)
                .map(|tariff| tariff.cards.clone())
                .unwrap_or_default(),
        }
    }
}

pub async fn shelf_of(state: &AppState, files: &SiteFiles) -> Shelf {
    let lang = files
        .template
        .as_ref()
        .and_then(|template| template.language.as_deref())
        .map_or(state.services.settings().languages.default, |lang| {
            if lang.starts_with("en") {
                Locale::En
            } else {
                Locale::Ru
            }
        });
    let offers = state.static_landing.offers(state, lang).await;
    shelf(&offers, state.services.guest_buy().open(), lang)
}

pub async fn with_cards(state: &AppState, files: &SiteFiles, file: Arc<SiteFile>) -> Arc<SiteFile> {
    if !file.cards {
        return file;
    }
    let Ok(source) = std::str::from_utf8(&file.bytes) else {
        return file;
    };
    let shelf = shelf_of(state, files).await;
    let Some(page) = fill_cards(source, |id| {
        shelf.cards(files.look.tariffs.get(id).copied())
    }) else {
        return file;
    };
    Arc::new(SiteFile {
        content_type: file.content_type.clone(),
        etag: etag_of(page.as_bytes()),
        bytes: Bytes::from(page),
        draft: None,
        cards: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_domain::ids::{CategoryId, PeriodId, TariffId};
    use sn_domain::money::{Currency, Money};
    use sn_domain::tariff::{Category, DevicePolicy, OfferPromotion};
    use sn_services::checkout::PublicTariff;

    const NBSP: char = '\u{a0}';

    fn period(id: i64, months: u32, price: i64) -> PeriodOffer {
        PeriodOffer {
            traffic_limit_bytes: None,
            period_id: PeriodId(id),
            days: months * 30,
            months,
            price: Money::new(price, Currency::Rub),
            per_month: Money::new(price / i64::from(months), Currency::Rub),
            savings_percent: None,
            stars: None,
            stars_per_month: None,
            stars_savings_percent: None,
            promotion: None,
        }
    }

    fn offer(id: i64, name: &str, periods: Vec<PeriodOffer>) -> PublicOffer {
        PublicOffer {
            category: Category {
                id: CategoryId(1),
                name: "Основные".into(),
                sort: 0,
                visible: true,
                subscription_limit: None,
            },
            tariff: PublicTariff {
                id: TariffId(id),
                category_id: CategoryId(1),
                name: name.into(),
                description: Some("  ".into()),
                devices: DevicePolicy {
                    included: 3,
                    extra: None,
                },
                traffic: TrafficPolicy::UNLIMITED,
            },
            periods,
            countries: Vec::new(),
        }
    }

    #[test]
    fn карточка_со_скидкой_показывает_прежнюю_цену_и_ведёт_к_оплате() {
        let mut cheap = period(5, 3, 60_000);
        cheap.savings_percent = Some(10);
        cheap.promotion = Some(OfferPromotion {
            id: 1,
            name: "Зима".into(),
            percent: 20,
            ends_at: None,
            full_price: Money::new(75_000, Currency::Rub),
            full_stars: None,
            until: String::new(),
            personal: false,
        });
        let offers = [offer(2, "Стандарт", vec![period(4, 1, 25_000), cheap])];
        let cards = shelf(&offers, true, Locale::Ru).usual;
        assert_eq!(cards.len(), 2);
        for part in ["old", "month", "discount", "text"] {
            assert!(!cards[0].contains_key(part), "{part}");
        }
        assert_eq!(cards[1]["price"], format!("600{NBSP}₽"));
        assert_eq!(cards[1]["old"], format!("750{NBSP}₽"));
        assert_eq!(cards[1]["discount"], "−20%");
        assert_eq!(cards[1]["link"], "/buy?tariff=2&period=5");
        let cards = shelf(&offers, false, Locale::Ru).usual;
        assert_eq!(cards[1]["link"], "/cabinet/pay?tariff=2&period=5");
    }

    #[test]
    fn тарифы_с_одним_сроком_показываются_все_сразу() {
        let single = [
            offer(1, "Малый", vec![period(1, 1, 10_000)]),
            offer(2, "Большой", vec![period(2, 1, 20_000)]),
        ];
        let shown = shelf(&single, false, Locale::Ru);
        assert!(shown.every);
        assert_eq!(shown.cards(None).len(), 2);
        assert_eq!(shown.cards(Some(2))[0]["name"], "Большой");
        assert!(shown.cards(Some(3)).is_empty());
        let mixed = [
            offer(1, "Пустой", Vec::new()),
            offer(2, "Стандарт", vec![period(2, 1, 1), period(3, 3, 2)]),
            offer(3, "Малый", vec![period(4, 1, 1)]),
        ];
        let shown = shelf(&mixed, false, Locale::Ru);
        assert!(!shown.every);
        assert_eq!(shown.usual.len(), 2);
        assert_eq!(shown.tariffs.len(), 2);
    }
}
