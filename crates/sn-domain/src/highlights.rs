use crate::faq::Phrase;
use crate::image::{ImageKind, ImageRules};
use crate::landing::{clean_line, valid_tag};
use crate::miniapp;
use serde::{Deserialize, Serialize};

pub const ITEMS_MAX: usize = 10;
pub const BANNERS_MAX: usize = 10;
pub const TITLE_MAX: usize = 24;
pub const BUTTON_MAX: usize = 30;
pub const SECONDS_MIN: u8 = 3;
pub const SECONDS_MAX: u8 = 30;
pub const SECONDS: u8 = 7;
pub const STORED_IMAGES_MAX: usize = 2 * ITEMS_MAX * (BANNERS_MAX + 1) + 40;
pub const KINDS: &[ImageKind] = &[ImageKind::Png, ImageKind::Jpeg, ImageKind::Webp];

pub const COVER_RULES: ImageRules = ImageRules {
    kinds: KINDS,
    max_bytes: 100 * 1024,
    min_side: 64,
    max_side: 1024,
    square: false,
};

pub const BANNER_RULES: ImageRules = ImageRules {
    kinds: KINDS,
    max_bytes: 500 * 1024,
    min_side: 200,
    max_side: 4096,
    square: false,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub items: usize,
    pub banners: usize,
    pub title: usize,
    pub button: usize,
    pub url: usize,
    pub seconds_min: u8,
    pub seconds_max: u8,
    pub cover_bytes: usize,
    pub banner_bytes: usize,
}

pub const LIMITS: Limits = Limits {
    items: ITEMS_MAX,
    banners: BANNERS_MAX,
    title: TITLE_MAX,
    button: BUTTON_MAX,
    url: miniapp::URL_MAX,
    seconds_min: SECONDS_MIN,
    seconds_max: SECONDS_MAX,
    cover_bytes: COVER_RULES.max_bytes,
    banner_bytes: BANNER_RULES.max_bytes,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct HighlightsError(pub String);

const fn yes() -> bool {
    true
}

const fn seconds() -> u8 {
    SECONDS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ImageKind>,
}

impl Picture {
    pub fn url(&self) -> String {
        image_path(&self.tag, self.kind.unwrap_or(ImageKind::Jpeg))
    }
}

pub fn image_path(tag: &str, kind: ImageKind) -> String {
    format!("/api/public/highlights/{tag}.{}", kind.extension())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub label: Phrase,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Banner {
    pub image: Picture,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_light: Option<Picture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<Button>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub title: Phrase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Picture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_light: Option<Picture>,
    #[serde(default = "yes")]
    pub miniapp: bool,
    #[serde(default = "yes")]
    pub cabinet: bool,
    #[serde(default = "seconds")]
    pub seconds: u8,
    #[serde(default)]
    pub banners: Vec<Banner>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlights {
    #[serde(default)]
    pub items: Vec<Highlight>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShownBanner {
    pub image: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_light: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<Button>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShownHighlight {
    pub title: Phrase,
    pub cover: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_light: Option<String>,
    pub miniapp: bool,
    pub cabinet: bool,
    pub seconds: u8,
    pub banners: Vec<ShownBanner>,
}

fn line(raw: &str, max: usize) -> Result<String, String> {
    let text = clean_line(raw);
    if text.chars().count() > max {
        return Err(format!("не длиннее {max} знаков"));
    }
    Ok(text)
}

fn phrase(raw: &Phrase, max: usize, place: &str) -> Result<Phrase, HighlightsError> {
    let ru = line(&raw.ru, max).map_err(|why| HighlightsError(format!("{place}: {why}")))?;
    let en = line(raw.en.as_deref().unwrap_or_default(), max)
        .map_err(|why| HighlightsError(format!("{place} на английском: {why}")))?;
    Ok(Phrase {
        ru,
        en: (!en.is_empty()).then_some(en),
    })
}

fn picture(raw: Picture, place: &str) -> Result<Picture, HighlightsError> {
    if valid_tag(&raw.tag) {
        Ok(raw)
    } else {
        Err(HighlightsError(format!(
            "{place}: картинка не найдена, загрузите её заново"
        )))
    }
}

impl Button {
    fn clean(self, place: &str) -> Result<Option<Button>, HighlightsError> {
        let label = phrase(&self.label, BUTTON_MAX, &format!("{place}, кнопка"))?;
        if label.ru.is_empty() {
            return if label.en.is_some() {
                Err(HighlightsError(format!(
                    "{place}, кнопка: напишите текст и на русском"
                )))
            } else {
                Ok(None)
            };
        }
        let to = miniapp::target(&self.to)
            .map_err(|why| HighlightsError(format!("{place}, кнопка: {why}")))?;
        Ok(Some(Button { label, to }))
    }
}

impl Highlight {
    fn clean(self, index: usize) -> Result<Highlight, HighlightsError> {
        let number = index + 1;
        let title = phrase(
            &self.title,
            TITLE_MAX,
            &format!("Подборка {number}, заголовок"),
        )?;
        let place = if title.ru.is_empty() {
            format!("Подборка {number}")
        } else {
            format!("Подборка «{}»", title.ru)
        };
        let fail = |why: String| Err(HighlightsError(format!("{place}: {why}")));
        if !(SECONDS_MIN..=SECONDS_MAX).contains(&self.seconds) {
            return fail(format!(
                "на баннер можно от {SECONDS_MIN} до {SECONDS_MAX} секунд"
            ));
        }
        if self.banners.len() > BANNERS_MAX {
            return fail(format!("баннеров не больше {BANNERS_MAX}"));
        }
        let cover = self
            .cover
            .map(|cover| picture(cover, &format!("{place}, обложка")))
            .transpose()?;
        let cover_light = self
            .cover_light
            .map(|cover| picture(cover, &format!("{place}, обложка для светлой темы")))
            .transpose()?;
        let banners = self
            .banners
            .into_iter()
            .enumerate()
            .map(|(at, banner)| {
                let place = format!("{place}, баннер {}", at + 1);
                Ok(Banner {
                    image: picture(banner.image, &place)?,
                    image_light: banner
                        .image_light
                        .map(|image| picture(image, &format!("{place}, светлая тема")))
                        .transpose()?,
                    button: match banner.button {
                        Some(button) => button.clean(&place)?,
                        None => None,
                    },
                })
            })
            .collect::<Result<Vec<_>, HighlightsError>>()?;
        if self.on {
            let missing = if title.ru.is_empty() {
                Some("напишите заголовок")
            } else if cover.is_none() {
                Some("загрузите обложку")
            } else if banners.is_empty() {
                Some("добавьте хотя бы один баннер")
            } else if !self.miniapp && !self.cabinet {
                Some("выберите, где показывать")
            } else {
                None
            };
            if let Some(why) = missing {
                return fail(format!("{why} или выключите её"));
            }
        }
        Ok(Highlight {
            title,
            cover,
            cover_light,
            banners,
            ..self
        })
    }

    fn shown(&self) -> Option<ShownHighlight> {
        let cover = self.cover.as_ref()?;
        let open = self.on
            && (self.miniapp || self.cabinet)
            && !self.title.ru.is_empty()
            && !self.banners.is_empty();
        open.then(|| ShownHighlight {
            title: self.title.clone(),
            cover: cover.url(),
            cover_light: self.cover_light.as_ref().map(Picture::url),
            miniapp: self.miniapp,
            cabinet: self.cabinet,
            seconds: self.seconds.clamp(SECONDS_MIN, SECONDS_MAX),
            banners: self
                .banners
                .iter()
                .map(|banner| ShownBanner {
                    image: banner.image.url(),
                    image_light: banner.image_light.as_ref().map(Picture::url),
                    button: banner.button.clone(),
                })
                .collect(),
        })
    }
}

impl Highlights {
    pub fn checked(self) -> Result<Highlights, HighlightsError> {
        if self.items.len() > ITEMS_MAX {
            return Err(HighlightsError(format!("Подборок не больше {ITEMS_MAX}")));
        }
        Ok(Highlights {
            items: self
                .items
                .into_iter()
                .enumerate()
                .map(|(index, item)| item.clean(index))
                .collect::<Result<_, _>>()?,
        })
    }

    pub fn pictures(&self) -> impl Iterator<Item = &Picture> {
        self.items.iter().flat_map(|item| {
            item.cover.iter().chain(item.cover_light.iter()).chain(
                item.banners.iter().flat_map(|banner| {
                    std::iter::once(&banner.image).chain(banner.image_light.iter())
                }),
            )
        })
    }

    pub fn hidden(&self) -> usize {
        self.items.iter().filter(|item| !item.on).count()
    }

    pub fn banners(&self) -> usize {
        self.items.iter().map(|item| item.banners.len()).sum()
    }

    pub fn shown(&self) -> Vec<ShownHighlight> {
        self.items.iter().filter_map(Highlight::shown).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const TAG: &str = "0123456789abcdef";

    fn parse(raw: Value) -> Result<Highlights, HighlightsError> {
        serde_json::from_value::<Highlights>(raw).unwrap().checked()
    }

    fn full() -> Value {
        json!({
            "on": true,
            "title": { "ru": " Скидки  недели " },
            "cover": { "tag": TAG, "kind": "png" },
            "banners": [{ "image": { "tag": TAG, "kind": "jpeg" } }]
        })
    }

    fn with(key: &str, value: Value) -> Value {
        let mut item = full();
        item[key] = value;
        json!({ "items": [item] })
    }

    fn message(raw: Value) -> String {
        parse(raw).unwrap_err().to_string()
    }

    #[test]
    fn без_подборок_показывать_нечего() {
        assert!(parse(json!({})).unwrap().shown().is_empty());
    }

    #[test]
    fn включённая_подборка_отдаётся_с_адресами_и_значениями_по_умолчанию() {
        let shown = parse(json!({ "items": [full()] })).unwrap().shown();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].title.ru, "Скидки недели");
        assert_eq!(shown[0].seconds, 7);
        assert!(shown[0].miniapp && shown[0].cabinet);
        assert_eq!(
            shown[0].cover,
            "/api/public/highlights/0123456789abcdef.png"
        );
        assert_eq!(
            shown[0].banners[0].image,
            "/api/public/highlights/0123456789abcdef.jpg"
        );
    }

    #[test]
    fn светлые_картинки_необязательны_и_учитываются_как_нужные() {
        const LIGHT: &str = "fedcba9876543210";
        const COVER: &str = "00112233445566ff";
        let plain = parse(json!({ "items": [full()] })).unwrap();
        let saved = serde_json::to_string(&plain).unwrap();
        let sent = serde_json::to_string(&plain.shown()).unwrap();
        assert!(!saved.contains("_light"), "{saved}");
        assert!(!sent.contains("_light"), "{sent}");

        let mut item = full();
        item["cover_light"] = json!({ "tag": COVER, "kind": "webp" });
        item["banners"][0]["image_light"] = json!({ "tag": LIGHT, "kind": "png" });
        let light = parse(json!({ "items": [item.clone()] })).unwrap();
        assert_eq!(
            light.pictures().map(|p| p.tag.as_str()).collect::<Vec<_>>(),
            [TAG, COVER, TAG, LIGHT]
        );
        let shown = light.shown();
        assert_eq!(
            shown[0].cover_light.as_deref(),
            Some("/api/public/highlights/00112233445566ff.webp")
        );
        assert_eq!(
            shown[0].banners[0].image_light.as_deref(),
            Some("/api/public/highlights/fedcba9876543210.png")
        );
        assert_eq!(shown[0].cover, plain.shown()[0].cover);

        let mut lost = item.clone();
        lost["cover_light"]["tag"] = json!("../x");
        assert!(message(json!({ "items": [lost] })).contains("обложка для светлой темы"));
        item["banners"][0]["image_light"]["tag"] = json!("../x");
        assert!(message(json!({ "items": [item] })).contains("баннер 1, светлая тема"));

        let mut only = full();
        only["cover"] = json!(null);
        only["cover_light"] = json!({ "tag": COVER });
        assert!(message(json!({ "items": [only] })).contains("загрузите обложку"));
    }

    #[test]
    fn включить_недоделанную_подборку_нельзя_а_сохранить_черновик_можно() {
        for (key, value, why) in [
            ("title", json!({ "ru": " " }), "напишите заголовок"),
            ("cover", json!(null), "загрузите обложку"),
            ("banners", json!([]), "добавьте хотя бы один баннер"),
        ] {
            let mut raw = with(key, value);
            assert!(message(raw.clone()).contains(why), "{key}");
            raw["items"][0]["on"] = json!(false);
            let draft = parse(raw).unwrap();
            assert_eq!(draft.hidden(), 1);
            assert!(draft.shown().is_empty());
        }
        let mut nowhere = with("cabinet", json!(false));
        assert_eq!(parse(nowhere.clone()).unwrap().shown().len(), 1);
        nowhere["items"][0]["miniapp"] = json!(false);
        assert!(message(nowhere).contains("где показывать"));
    }

    #[test]
    fn пределы_количества_времени_и_длины() {
        assert!(parse(json!({ "items": vec![full(); 10] })).is_ok());
        assert!(message(json!({ "items": vec![full(); 11] })).contains("не больше 10"));
        let banner = json!({ "image": { "tag": TAG } });
        assert!(parse(with("banners", json!(vec![banner.clone(); 10]))).is_ok());
        assert!(message(with("banners", json!(vec![banner; 11]))).contains("не больше 10"));
        for seconds in [3, 30] {
            assert!(parse(with("seconds", json!(seconds))).is_ok());
        }
        for seconds in [0, 2, 31] {
            assert!(message(with("seconds", json!(seconds))).contains("от 3 до 30"));
        }
        assert!(message(with("title", json!({ "ru": "я".repeat(25) }))).contains("24"));
        assert!(
            message(with("title", json!({ "ru": "Да", "en": "y".repeat(25) })))
                .contains("на английском")
        );
        assert!(message(with("cover", json!({ "tag": "../x" }))).contains("загрузите её заново"));
    }

    #[test]
    fn кнопка_по_желанию_и_ведёт_в_раздел_или_на_https() {
        let button = |label: &str, to: &str| {
            with(
                "banners",
                json!([{ "image": { "tag": TAG }, "button": { "label": { "ru": label }, "to": to } }]),
            )
        };
        let to = |raw: Value| {
            parse(raw).unwrap().items[0].banners[0]
                .button
                .clone()
                .map(|b| b.to)
        };
        assert_eq!(to(button("Тарифы", "plans")).as_deref(), Some("plans"));
        assert_eq!(
            to(button("Перенести", "carryover")).as_deref(),
            Some("carryover")
        );
        assert_eq!(
            to(button("Канал", "t.me/example")).as_deref(),
            Some("https://t.me/example")
        );
        assert_eq!(to(button("  ", "javascript:alert(1)")), None);
        assert!(message(button("Клик", "javascript:alert(1)")).contains("баннер 1, кнопка"));
        assert!(message(button("Клик", "")).contains("куда ведёт"));
        assert!(message(button(&"я".repeat(31), "plans")).contains("30"));
    }
}
