use crate::client::Locale;
use crate::error::DomainError;
use crate::tariff::{DESCRIPTION_MARKUP_MAX, DESCRIPTION_MAX, clean_rich};
use serde::{Deserialize, Serialize};

pub const LOCATIONS_MAX: usize = 3_500;
pub const LOCATIONS_MARKUP_MAX: usize = 14_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Bot,
    Site,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TariffText {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ru: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub en: String,
}

impl TariffText {
    pub fn is_empty(&self) -> bool {
        self.ru.trim().is_empty() && self.en.trim().is_empty()
    }

    pub fn shown(&self, locale: Locale) -> Option<&str> {
        let own = match locale {
            Locale::Ru => None,
            Locale::En => Some(self.en.trim()),
        };
        own.into_iter()
            .chain([self.ru.trim()])
            .find(|text| !text.is_empty())
    }

    fn clean(&self, what: &str, max: usize, markup_max: usize) -> Result<Self, DomainError> {
        let clean = |raw: &str| {
            if raw.contains('\0') {
                return Err(DomainError::invalid("texts", "недопустимый символ"));
            }
            Ok(clean_rich(what, raw, max, markup_max)?.unwrap_or_default())
        };
        Ok(TariffText {
            ru: clean(&self.ru)?,
            en: clean(&self.en)?,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TariffTexts {
    #[serde(skip_serializing_if = "TariffText::is_empty")]
    pub bot: TariffText,
    #[serde(skip_serializing_if = "TariffText::is_empty")]
    pub site: TariffText,
    #[serde(skip_serializing_if = "TariffText::is_empty")]
    pub locations: TariffText,
}

impl TariffTexts {
    pub fn is_empty(&self) -> bool {
        self.bot.is_empty() && self.site.is_empty() && self.locations.is_empty()
    }

    pub fn description(&self, place: Place, locale: Locale) -> Option<&str> {
        match place {
            Place::Bot => self.bot.shown(locale),
            Place::Site => self.site.shown(locale),
        }
    }

    pub fn clean(&self) -> Result<Self, (&'static str, DomainError)> {
        let part = |label, text: &TariffText, max, markup_max| {
            text.clean("текст", max, markup_max)
                .map_err(|err| (label, err))
        };
        Ok(TariffTexts {
            bot: part(
                "Описание для бота",
                &self.bot,
                DESCRIPTION_MAX,
                DESCRIPTION_MARKUP_MAX,
            )?,
            site: part(
                "Описание для сайта",
                &self.site,
                DESCRIPTION_MAX,
                DESCRIPTION_MARKUP_MAX,
            )?,
            locations: part(
                "Текст «Локации»",
                &self.locations,
                LOCATIONS_MAX,
                LOCATIONS_MARKUP_MAX,
            )?,
        })
    }

    pub fn changed(&self, other: &TariffTexts) -> Vec<&'static str> {
        [
            ("bot", self.bot != other.bot),
            ("site", self.site != other.site),
            ("locations", self.locations != other.locations),
        ]
        .into_iter()
        .filter_map(|(key, changed)| changed.then_some(key))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(ru: &str, en: &str) -> TariffText {
        TariffText {
            ru: ru.into(),
            en: en.into(),
        }
    }

    #[test]
    fn пустой_текст_не_заменяет_описание() {
        let texts = TariffTexts {
            bot: text("  ", ""),
            ..TariffTexts::default()
        };
        assert!(texts.is_empty());
        for locale in [Locale::Ru, Locale::En] {
            assert_eq!(texts.description(Place::Bot, locale), None);
            assert_eq!(texts.description(Place::Site, locale), None);
        }
    }

    #[test]
    fn перевод_берётся_по_языку_а_без_него_русский() {
        let both = text("Для бота", "For the bot");
        assert_eq!(both.shown(Locale::Ru), Some("Для бота"));
        assert_eq!(both.shown(Locale::En), Some("For the bot"));
        assert_eq!(text("Для бота", "").shown(Locale::En), Some("Для бота"));
        let english = text("", "For the bot");
        assert!(!english.is_empty());
        assert_eq!(english.shown(Locale::Ru), None);
        assert_eq!(english.shown(Locale::En), Some("For the bot"));
    }

    #[test]
    fn места_не_смешиваются() {
        let texts = TariffTexts {
            bot: text("Бот", ""),
            locations: text("Города", ""),
            ..TariffTexts::default()
        };
        assert_eq!(texts.description(Place::Bot, Locale::Ru), Some("Бот"));
        assert_eq!(texts.description(Place::Site, Locale::Ru), None);
        assert_eq!(texts.changed(&TariffTexts::default()), ["bot", "locations"]);
    }

    #[test]
    fn тексты_чистятся_как_описание_и_хранятся_без_пустого() {
        let raw = TariffTexts {
            site: text(" <B>Коротко</B>\r\nи ясно ", " "),
            locations: text(&"я".repeat(LOCATIONS_MAX), ""),
            ..TariffTexts::default()
        };
        let clean = raw.clean().unwrap();
        assert_eq!(clean.site, text("<b>Коротко</b>\nи ясно", ""));
        let mut stored = serde_json::to_value(&clean).unwrap();
        stored.as_object_mut().unwrap().remove("locations");
        assert_eq!(
            stored,
            serde_json::json!({ "site": { "ru": "<b>Коротко</b>\nи ясно" } })
        );
        assert_eq!(
            serde_json::from_value::<TariffTexts>(serde_json::to_value(&clean).unwrap()).unwrap(),
            clean
        );
    }

    #[test]
    fn лишняя_длина_и_битая_разметка_отклоняются_с_названием_поля() {
        let long = TariffTexts {
            locations: text(&"я".repeat(LOCATIONS_MAX + 1), ""),
            ..TariffTexts::default()
        };
        assert_eq!(long.clean().unwrap_err().0, "Текст «Локации»");
        let broken = TariffTexts {
            bot: text("", "<b>bold"),
            ..TariffTexts::default()
        };
        assert_eq!(broken.clean().unwrap_err().0, "Описание для бота");
        let zero = TariffTexts {
            site: text("а\0", ""),
            ..TariffTexts::default()
        };
        assert_eq!(zero.clean().unwrap_err().0, "Описание для сайта");
    }
}
