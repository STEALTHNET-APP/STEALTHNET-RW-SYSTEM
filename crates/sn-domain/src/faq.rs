use crate::bot_content::{escape, normalize_static_markup, visible_len};
use crate::client::Locale;
use crate::landing::clean_line;
use serde::{Deserialize, Serialize};

pub const ITEMS_MAX: usize = 50;
pub const QUESTION_MAX: usize = 200;
pub const ANSWER_MAX: usize = 2_000;
pub const ANSWER_MARKUP_MAX: usize = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub items: usize,
    pub question: usize,
    pub answer: usize,
}

pub const LIMITS: Limits = Limits {
    items: ITEMS_MAX,
    question: QUESTION_MAX,
    answer: ANSWER_MAX,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct FaqError(pub String);

const fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phrase {
    #[serde(default)]
    pub ru: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub en: Option<String>,
}

impl Phrase {
    fn each(
        self,
        place: &str,
        empty: &str,
        clean: fn(&str) -> Result<String, String>,
    ) -> Result<Phrase, FaqError> {
        let ru = clean(&self.ru).map_err(|reason| FaqError(format!("{place}: {reason}")))?;
        if ru.is_empty() {
            return Err(FaqError(format!("{place}: {empty}")));
        }
        let en = match self.en.as_deref().map(clean) {
            None => None,
            Some(Ok(text)) => (!text.is_empty()).then_some(text),
            Some(Err(reason)) => {
                return Err(FaqError(format!("{place} на английском: {reason}")));
            }
        };
        Ok(Phrase { ru, en })
    }

    pub fn say(&self, locale: Locale) -> &str {
        match locale {
            Locale::Ru => &self.ru,
            Locale::En => self.en.as_deref().unwrap_or(&self.ru),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    #[serde(default = "yes")]
    pub on: bool,
    #[serde(default)]
    pub question: Phrase,
    #[serde(default)]
    pub answer: Phrase,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Faq {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub items: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShownQuestion {
    pub question: String,
    pub answer: String,
}

fn clean_question(raw: &str) -> Result<String, String> {
    let text = clean_line(raw);
    if text.chars().count() > QUESTION_MAX {
        return Err(format!("не длиннее {QUESTION_MAX} знаков"));
    }
    Ok(text)
}

fn clean_answer(raw: &str) -> Result<String, String> {
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    let html = normalize_static_markup(text.trim()).map_err(|problem| problem.message())?;
    let length = visible_len(&html);
    if length > ANSWER_MAX {
        return Err(format!("не длиннее {ANSWER_MAX} знаков, сейчас {length}"));
    }
    if html.chars().count() > ANSWER_MARKUP_MAX {
        return Err(format!(
            "слишком много оформления: вместе с разметкой текст длиннее {ANSWER_MARKUP_MAX} знаков"
        ));
    }
    if visible_text(&html).trim().is_empty() {
        return Ok(String::new());
    }
    Ok(html)
}

fn visible_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut inside = false;
    for ch in html.chars() {
        match ch {
            '<' => inside = true,
            '>' if inside => inside = false,
            other if !inside => out.push(other),
            _ => {}
        }
    }
    out
}

impl Question {
    fn clean(self, index: usize) -> Result<Question, FaqError> {
        let number = index + 1;
        Ok(Question {
            on: self.on,
            question: self.question.each(
                &format!("Вопрос {number}"),
                "напишите сам вопрос",
                clean_question,
            )?,
            answer: self.answer.each(
                &format!("Вопрос {number}, ответ"),
                "напишите ответ",
                clean_answer,
            )?,
        })
    }

    pub fn from_plain(ru: (&str, &str), en: (&str, &str)) -> Question {
        let phrase = |ru: String, en: String| Phrase {
            en: (en != ru && !en.is_empty()).then_some(en),
            ru,
        };
        Question {
            on: true,
            question: phrase(ru.0.to_string(), en.0.to_string()),
            answer: phrase(escape(ru.1), escape(en.1)),
        }
    }
}

impl Faq {
    pub fn checked(self) -> Result<Faq, FaqError> {
        if self.items.len() > ITEMS_MAX {
            return Err(FaqError(format!("Вопросов не больше {ITEMS_MAX}")));
        }
        Ok(Faq {
            on: self.on,
            items: self
                .items
                .into_iter()
                .enumerate()
                .map(|(index, item)| item.clean(index))
                .collect::<Result<_, _>>()?,
        })
    }

    pub fn visible(&self) -> bool {
        self.on && self.items.iter().any(|item| item.on)
    }

    pub fn hidden(&self) -> usize {
        self.items.iter().filter(|item| !item.on).count()
    }

    pub fn shown(&self, locale: Locale) -> Vec<ShownQuestion> {
        if !self.on {
            return Vec::new();
        }
        self.items
            .iter()
            .filter(|item| item.on)
            .map(|item| ShownQuestion {
                question: item.question.say(locale).to_string(),
                answer: item.answer.say(locale).to_string(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn parse(raw: Value) -> Result<Faq, FaqError> {
        serde_json::from_value::<Faq>(raw).unwrap().checked()
    }

    fn message(raw: Value) -> String {
        parse(raw).unwrap_err().to_string()
    }

    fn one(answer: &str) -> Value {
        json!({ "on": true, "items": [{ "question": { "ru": "Вопрос" }, "answer": { "ru": answer } }] })
    }

    #[test]
    fn по_умолчанию_раздел_выключен_и_пуст() {
        let faq: Faq = serde_json::from_value(json!({})).unwrap();
        assert_eq!(faq, Faq::default());
        assert!(!faq.on && !faq.visible());
        assert!(faq.shown(Locale::Ru).is_empty());
    }

    #[test]
    fn порядок_сохраняется_а_скрытые_клиенту_не_отдаются() {
        let faq = parse(json!({ "on": true, "items": [
            { "question": { "ru": " Как   подключить? " }, "answer": { "ru": "Нажмите кнопку\r\nи готово " } },
            { "on": false, "question": { "ru": "Черновик" }, "answer": { "ru": "Пока нет" } },
            { "question": { "ru": "Где ключ?" }, "answer": { "ru": "В профиле" } }
        ] }))
        .unwrap();
        assert!(faq.visible());
        assert_eq!(faq.hidden(), 1);
        let shown = faq.shown(Locale::Ru);
        assert_eq!(
            shown
                .iter()
                .map(|item| item.question.as_str())
                .collect::<Vec<_>>(),
            ["Как подключить?", "Где ключ?"]
        );
        assert_eq!(shown[0].answer, "Нажмите кнопку\nи готово");
        let stored: Faq = serde_json::from_value(serde_json::to_value(&faq).unwrap()).unwrap();
        assert_eq!(stored, faq);
    }

    #[test]
    fn выключенный_раздел_и_раздел_из_скрытых_вопросов_не_видны() {
        let mut faq = parse(one("Ответ")).unwrap();
        faq.on = false;
        assert!(!faq.visible() && faq.shown(Locale::Ru).is_empty());
        faq.on = true;
        faq.items[0].on = false;
        assert!(!faq.visible() && faq.shown(Locale::Ru).is_empty());
        assert!(
            !Faq {
                on: true,
                items: Vec::new()
            }
            .visible()
        );
    }

    #[test]
    fn перевод_берётся_по_языку_а_без_него_остаётся_русский() {
        let faq = parse(json!({ "on": true, "items": [
            { "question": { "ru": "Цена?", "en": "Price?" }, "answer": { "ru": "Сто", "en": "<b>Hundred</b>" } },
            { "question": { "ru": "Срок?", "en": "  " }, "answer": { "ru": "Месяц", "en": "" } }
        ] }))
        .unwrap();
        assert_eq!(faq.items[1].question.en, None);
        assert_eq!(faq.items[1].answer.en, None);
        let shown = faq.shown(Locale::En);
        assert_eq!(shown[0].question, "Price?");
        assert_eq!(shown[0].answer, "<b>Hundred</b>");
        assert_eq!(shown[1].question, "Срок?");
        assert_eq!(shown[1].answer, "Месяц");
        assert_eq!(faq.shown(Locale::Ru)[0].question, "Цена?");
    }

    #[test]
    fn опасный_html_становится_текстом_или_не_принимается() {
        let answer = |raw: &str| parse(one(raw)).map(|faq| faq.items[0].answer.ru.clone());
        assert_eq!(
            answer("<b>Да</b>, <a href=\"https://example.com/a\">тут</a>").unwrap(),
            "<b>Да</b>, <a href=\"https://example.com/a\">тут</a>"
        );
        for raw in [
            "<script>alert(1)</script>",
            "<img src=x onerror=alert(1)>",
            "<iframe src=\"https://example.com\"></iframe>",
            "<b onclick=\"alert(1)\">текст</b>",
            "<a href=\"javascript:alert(1)\">ссылка</a>",
        ] {
            if let Ok(html) = answer(raw) {
                for bad in [
                    "<script",
                    "<img",
                    "<iframe",
                    "<b onclick",
                    "href=\"javascript",
                ] {
                    assert!(!html.contains(bad), "{raw} -> {html}");
                }
            }
        }
        let html = parse(json!({ "items": [{
            "question": { "ru": "<img src=x>" }, "answer": { "ru": "Ответ" }
        }] }))
        .unwrap();
        assert_eq!(html.items[0].question.ru, "<img src=x>");
    }

    #[test]
    fn ошибки_называют_вопрос() {
        assert_eq!(
            message(json!({ "items": [
                { "question": { "ru": "Есть" }, "answer": { "ru": "Да" } },
                { "question": { "ru": " " }, "answer": { "ru": "Да" } }
            ] })),
            "Вопрос 2: напишите сам вопрос"
        );
        assert_eq!(message(one("  ")), "Вопрос 1, ответ: напишите ответ");
        assert_eq!(message(one("<b> </b>")), "Вопрос 1, ответ: напишите ответ");
        assert!(message(one("<b>Да")).starts_with("Вопрос 1, ответ: "));
        assert_eq!(
            message(json!({ "items": [{
                "question": { "ru": "ж".repeat(QUESTION_MAX + 1) }, "answer": { "ru": "Да" }
            }] })),
            "Вопрос 1: не длиннее 200 знаков"
        );
        assert_eq!(
            message(json!({ "items": [{
                "question": { "ru": "Есть" },
                "answer": { "ru": "Да", "en": "a".repeat(ANSWER_MAX + 1) }
            }] })),
            "Вопрос 1, ответ на английском: не длиннее 2000 знаков, сейчас 2001"
        );
        let many: Vec<Value> = (0..=ITEMS_MAX)
            .map(|n| json!({ "question": { "ru": format!("Вопрос {n}") }, "answer": { "ru": "Да" } }))
            .collect();
        assert_eq!(message(json!({ "items": many })), "Вопросов не больше 50");
    }

    #[test]
    fn текст_лендинга_копируется_как_текст() {
        let item =
            Question::from_plain(("Цена < 100?", "Да & нет\nсовсем"), ("Price?", "Yes & no"));
        assert_eq!(item.question.ru, "Цена < 100?");
        assert_eq!(item.answer.ru, "Да &amp; нет\nсовсем");
        assert_eq!(item.question.en.as_deref(), Some("Price?"));
        let same = Question::from_plain(("Вопрос", "Ответ"), ("Вопрос", "Ответ"));
        assert_eq!((same.question.en, same.answer.en), (None, None));
        let faq = Faq {
            on: false,
            items: vec![item.clone()],
        };
        assert_eq!(faq.checked().unwrap().items, [item]);
    }
}
