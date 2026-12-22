use super::bill_api::*;
use sn_domain::money::Currency;
use sn_domain::payment::providers;

pub struct CardlinkBrand;

pub type Cardlink = BillApi<CardlinkBrand>;

impl Brand for CardlinkBrand {
    const ID: &'static str = providers::CARDLINK;
    const TITLE: &'static str = "Cardlink";
    const API: &'static str = "https://cardlink.link/api/v1";
    const CURRENCIES: &'static [Currency] = &[Currency::Rub, Currency::Usd];
    const TOKEN_HINT: &'static str = "Кабинет Cardlink (cardlink.link) → API-интеграция. Вставьте токен целиком, вместе с числом и чертой в начале, например 72|AbC…. Им же подписываются уведомления";
    const SHOP_HINT: &'static str = "ID магазина из кабинета Cardlink, например LXZv3R7Q8B. Без него уведомления об оплате не придут";
    const ITEMS_HINT: Option<&'static str> = Some(
        "Необязательно. Заполните, если Cardlink просит передавать состав заказа: код категории подскажет её поддержка. Тогда в каждом счёте уйдут название, цена и количество. Пусто — состав заказа не передаётся",
    );

    fn refusal(key: &str) -> Option<&'static str> {
        match key {
            "This action is unauthorized" => Some(
                "Cardlink не разрешает возврат: аккаунт мерчанта не верифицирован или возвраты через API не подключены, напишите в поддержку Cardlink",
            ),
            "rate-not-found" => Some("у Cardlink нет курса для валюты счёта"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
