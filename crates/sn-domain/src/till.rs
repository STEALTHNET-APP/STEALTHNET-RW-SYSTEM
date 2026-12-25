use crate::access::ClientChannel;
use crate::order::OrderChannel;
use crate::payment::{Payment, ProviderId};
use serde::{Deserialize, Serialize};
use std::fmt;

const DIGITS_MAX: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Till(i32);

impl Till {
    pub const FIRST: Till = Till(1);
    pub const SECOND: Till = Till(2);

    pub const fn new(number: i32) -> Option<Self> {
        if number > 0 { Some(Till(number)) } else { None }
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty()
            || text.len() > DIGITS_MAX
            || text.starts_with('0')
            || !text.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        text.parse().ok().and_then(Till::new)
    }

    pub const fn number(self) -> i32 {
        self.0
    }

    pub const fn is_first(self) -> bool {
        self.0 == Till::FIRST.0
    }

    pub const fn next(self) -> Self {
        Till(self.0.saturating_add(1))
    }
}

impl Till {
    pub fn named(self, title: &str) -> String {
        match self.0 {
            1 => title.to_string(),
            2 => format!("{title}, вторая касса"),
            number => format!("{title}, касса №{number}"),
        }
    }
}

impl Default for Till {
    fn default() -> Self {
        Till::FIRST
    }
}

impl fmt::Display for Till {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shop<'a> {
    pub provider: &'a str,
    pub till: Till,
}

impl<'a> Shop<'a> {
    pub const fn new(provider: &'a str, till: Till) -> Self {
        Shop { provider, till }
    }

    pub const fn first(provider: &'a str) -> Self {
        Shop::new(provider, Till::FIRST)
    }

    pub fn key(self) -> String {
        if self.till.is_first() {
            self.provider.to_string()
        } else {
            format!("{}.{}", self.provider, self.till)
        }
    }

    pub fn parse_key(key: &'a str) -> Self {
        match key.rsplit_once('.') {
            Some((provider, number)) => match Till::parse(number) {
                Some(till) if !provider.is_empty() => Shop::new(provider, till),
                _ => Shop::first(key),
            },
            None => Shop::first(key),
        }
    }

    pub fn hook_path(self) -> String {
        if self.till.is_first() {
            format!("/api/webhooks/pay/{}", self.provider)
        } else {
            format!("/api/webhooks/pay/{}/{}", self.provider, self.till)
        }
    }

    pub fn event_key(self, event: &str) -> String {
        if self.till.is_first() {
            event.to_string()
        } else {
            format!("till-{}:{event}", self.till)
        }
    }

    pub fn owns(self, payment: &Payment) -> bool {
        payment.provider.as_str() == self.provider && payment.till == self.till
    }
}

impl<'a> From<&'a str> for Shop<'a> {
    fn from(provider: &'a str) -> Self {
        Shop::first(provider)
    }
}

impl<'a> From<&'a ProviderId> for Shop<'a> {
    fn from(provider: &'a ProviderId) -> Self {
        Shop::first(provider.as_str())
    }
}

impl<'a> From<&'a Payment> for Shop<'a> {
    fn from(payment: &'a Payment) -> Self {
        Shop::new(payment.provider.as_str(), payment.till)
    }
}

impl OrderChannel {
    pub const fn client(self) -> Option<ClientChannel> {
        match self {
            OrderChannel::Bot => Some(ClientChannel::Bot),
            OrderChannel::Miniapp => Some(ClientChannel::Miniapp),
            OrderChannel::Cabinet => Some(ClientChannel::Cabinet),
            OrderChannel::Admin | OrderChannel::Autorenew => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn номер_кассы_читается_только_из_короткого_числа() {
        assert_eq!(Till::parse("1"), Some(Till::FIRST));
        assert_eq!(Till::parse("2"), Some(Till::SECOND));
        for text in ["", "0", "02", "-2", "2a", "12345", "٢", "check"] {
            assert_eq!(Till::parse(text), None, "{text}");
        }
        assert_eq!(Till::new(0), None);
        assert_eq!(Till::SECOND.next().number(), 3);
    }

    #[test]
    fn ключ_и_адрес_первой_кассы_прежние() {
        let first = Shop::first("yookassa");
        assert_eq!(first.key(), "yookassa");
        assert_eq!(first.hook_path(), "/api/webhooks/pay/yookassa");
        assert_eq!(first.event_key("paid:1"), "paid:1");
        let second = Shop::new("yookassa", Till::SECOND);
        assert_eq!(second.key(), "yookassa.2");
        assert_eq!(second.hook_path(), "/api/webhooks/pay/yookassa/2");
        assert_eq!(second.event_key("paid:1"), "till-2:paid:1");
        assert_eq!(Shop::parse_key("yookassa"), first);
        assert_eq!(Shop::parse_key("yookassa.2"), second);
        assert_eq!(Shop::parse_key("custom.name"), Shop::first("custom.name"));
    }
}
