use super::bill_api::*;
use sn_domain::money::Currency;
use sn_domain::payment::providers;

pub struct Pally;

pub type PayPalych = BillApi<Pally>;

impl Brand for Pally {
    const ID: &'static str = providers::PAL24;
    const TITLE: &'static str = "PayPalych";
    const API: &'static str = "https://pal24.pro/api/v1";
    const CURRENCIES: &'static [Currency] = &[Currency::Rub];
    const TOKEN_HINT: &'static str = "Кабинет PayPalych (сейчас Pally, pal24.pro) → API-интеграция. Вставьте токен целиком, вместе с числом и чертой в начале, например 72|AbC…. Им же подписываются уведомления";
    const SHOP_HINT: &'static str = "Кабинет PayPalych → Магазины, например LXZv3R7Q8B. Без него уведомления об оплате не придут";
    const ITEMS_HINT: Option<&'static str> = None;

    fn refusal(_key: &str) -> Option<&'static str> {
        None
    }
}

#[cfg(test)]
mod tests;
