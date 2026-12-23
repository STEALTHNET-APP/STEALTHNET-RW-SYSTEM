use crate::catalog::broadcast::BUTTON_TEXT_MAX;
use crate::catalog::leaving::form::{Texts, is_key};
use crate::error::ModuleError;
use serde::{Deserialize, Serialize};
use sn_domain::client::Locale;
use std::collections::{HashMap, HashSet};

pub const QUESTIONS_MAX: usize = 5;
pub const OPTIONS_MIN: usize = 2;
pub const OPTIONS_MAX: usize = 8;
pub const QUESTION_MAX: usize = 300;
pub const NOTE_MAX: usize = 300;
pub const THANKS_MAX: usize = 500;
pub const TITLE_MAX: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Single,
    Multi,
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub key: String,
    pub title: Texts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub key: String,
    pub kind: Kind,
    pub text: Texts,
    #[serde(default)]
    pub note: Texts,
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    pub questions: Vec<Question>,
    pub thanks: Texts,
}

fn invalid(message: impl Into<String>) -> ModuleError {
    ModuleError::Invalid(message.into())
}

fn line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn paragraph(raw: &str) -> String {
    raw.lines()
        .map(line)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn fits(text: String, whose: &str, required: bool, max: usize) -> Result<String, ModuleError> {
    if text.is_empty() && required {
        return Err(invalid(format!("{whose}: напишите текст")));
    }
    if text.chars().count() > max {
        return Err(invalid(format!("{whose}: текст длиннее {max} знаков")));
    }
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(invalid(format!("{whose}: уберите служебные символы")));
    }
    Ok(text)
}

fn texts(raw: &Texts, whose: &str, required: bool, max: usize) -> Result<Texts, ModuleError> {
    Ok(Texts {
        ru: fits(paragraph(&raw.ru), whose, required, max)?,
        en: fits(
            paragraph(&raw.en),
            &format!("{whose} на английском"),
            false,
            max,
        )?,
    })
}

pub fn clean_title(raw: &str) -> Result<String, ModuleError> {
    fits(line(raw), "Название", true, TITLE_MAX)
}

impl Question {
    fn check(self, number: usize) -> Result<Self, ModuleError> {
        let whose = format!("Вопрос {number}");
        let options = match self.kind {
            Kind::Text => Vec::new(),
            Kind::Single | Kind::Multi => {
                if !(OPTIONS_MIN..=OPTIONS_MAX).contains(&self.options.len()) {
                    return Err(invalid(format!(
                        "{whose}: вариантов ответа от {OPTIONS_MIN} до {OPTIONS_MAX}"
                    )));
                }
                self.options
                    .into_iter()
                    .enumerate()
                    .map(|(index, choice)| {
                        let whose = format!("{whose}, вариант {}", index + 1);
                        let title = Texts {
                            ru: line(&choice.title.ru),
                            en: line(&choice.title.en),
                        };
                        Ok(Choice {
                            key: choice.key,
                            title: texts(&title, &whose, true, BUTTON_TEXT_MAX)?,
                        })
                    })
                    .collect::<Result<Vec<_>, ModuleError>>()?
            }
        };
        let keys: HashSet<&str> = options.iter().map(|o| o.key.as_str()).collect();
        if keys.len() != options.len() || !options.iter().all(|o| is_key(&o.key)) {
            return Err(invalid(format!("{whose}: обновите страницу")));
        }
        let titles: HashSet<String> = options.iter().map(|o| o.title.ru.to_lowercase()).collect();
        if titles.len() != options.len() {
            return Err(invalid(format!("{whose}: варианты ответа повторяются")));
        }
        Ok(Question {
            text: texts(&self.text, &whose, true, QUESTION_MAX)?,
            note: texts(&self.note, &format!("{whose}, пояснение"), false, NOTE_MAX)?,
            key: self.key,
            kind: self.kind,
            required: self.required,
            options,
        })
    }

    pub fn row(&self, locale: Locale) -> bool {
        self.kind == Kind::Single
            && self
                .options
                .iter()
                .all(|o| o.title.of(locale).chars().count() <= 3)
    }
}

impl Body {
    pub fn check(self, earlier: &[Body]) -> Result<Self, ModuleError> {
        if self.questions.is_empty() || self.questions.len() > QUESTIONS_MAX {
            return Err(invalid(format!("Вопросов от 1 до {QUESTIONS_MAX}")));
        }
        let keys: HashSet<&str> = self.questions.iter().map(|q| q.key.as_str()).collect();
        if keys.len() != self.questions.len() || !self.questions.iter().all(|q| is_key(&q.key)) {
            return Err(invalid("Вопросы: обновите страницу"));
        }
        let kinds: HashMap<&str, Kind> = earlier
            .iter()
            .flat_map(|body| &body.questions)
            .map(|q| (q.key.as_str(), q.kind))
            .collect();
        let questions = self
            .questions
            .into_iter()
            .enumerate()
            .map(|(index, question)| {
                if kinds
                    .get(question.key.as_str())
                    .is_some_and(|kind| *kind != question.kind)
                {
                    return Err(invalid(format!(
                        "Вопрос {}: вид ответа уже не изменить. Уберите вопрос и добавьте новый",
                        index + 1
                    )));
                }
                question.check(index + 1)
            })
            .collect::<Result<Vec<_>, ModuleError>>()?;
        Ok(Body {
            questions,
            thanks: texts(&self.thanks, "Спасибо", true, THANKS_MAX)?,
        })
    }

    pub fn find(&self, key: &str) -> Option<&Question> {
        self.questions.iter().find(|q| q.key == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Occasion {
    Manual,
    RenewalOff,
    TicketClosed,
    FirstPurchase,
    Leaving,
}

impl Occasion {
    pub const fn as_str(self) -> &'static str {
        match self {
            Occasion::Manual => "manual",
            Occasion::RenewalOff => "renewal_off",
            Occasion::TicketClosed => "ticket_closed",
            Occasion::FirstPurchase => "first_purchase",
            Occasion::Leaving => "leaving",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Occasion::Manual,
            Occasion::RenewalOff,
            Occasion::TicketClosed,
            Occasion::FirstPurchase,
            Occasion::Leaving,
        ]
        .into_iter()
        .find(|o| o.as_str() == value)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Template {
    pub key: &'static str,
    pub title: &'static str,
    pub occasion: Occasion,
    pub days: i32,
    pub body: Body,
}

fn both(ru: &str, en: &str) -> Texts {
    Texts {
        ru: ru.into(),
        en: en.into(),
    }
}

fn choice(key: &str, ru: &str, en: &str) -> Choice {
    Choice {
        key: key.into(),
        title: both(ru, en),
    }
}

fn score(key: &str, text: Texts) -> Question {
    Question {
        key: key.into(),
        kind: Kind::Single,
        text,
        note: both("1 — плохо, 5 — отлично", "1 is bad, 5 is excellent"),
        options: (1..=5)
            .map(|n| choice(&format!("s{n}"), &n.to_string(), &n.to_string()))
            .collect(),
        required: true,
    }
}

fn words(key: &str, text: Texts) -> Question {
    Question {
        key: key.into(),
        kind: Kind::Text,
        text,
        note: Texts::default(),
        options: Vec::new(),
        required: false,
    }
}

pub fn thanks() -> Texts {
    both("Спасибо, ответы записаны.", "Thank you for your answers.")
}

pub fn templates() -> Vec<Template> {
    vec![
        Template {
            key: "month",
            title: "Первый месяц",
            occasion: Occasion::FirstPurchase,
            days: 30,
            body: Body {
                questions: vec![
                    score(
                        "service",
                        both(
                            "Как вам сервис за первый месяц?",
                            "How was your first month with us?",
                        ),
                    ),
                    Question {
                        key: "likes".into(),
                        kind: Kind::Multi,
                        text: both("Что вам нравится?", "What do you like?"),
                        note: Texts::default(),
                        options: vec![
                            choice("speed", "Скорость", "Speed"),
                            choice("places", "Выбор стран", "Choice of countries"),
                            choice("setup", "Простота подключения", "Easy setup"),
                            choice("price", "Цена", "Price"),
                        ],
                        required: false,
                    },
                    words(
                        "improve",
                        both("Что стоит улучшить?", "What should we improve?"),
                    ),
                ],
                thanks: thanks(),
            },
        },
        Template {
            key: "support",
            title: "Оценка поддержки",
            occasion: Occasion::TicketClosed,
            days: 30,
            body: Body {
                questions: vec![
                    score(
                        "support",
                        both(
                            "Как вам ответ поддержки?",
                            "How was our support team's answer?",
                        ),
                    ),
                    words(
                        "improve",
                        both(
                            "Что можно было сделать лучше?",
                            "What could we have done better?",
                        ),
                    ),
                ],
                thanks: thanks(),
            },
        },
        Template {
            key: "score",
            title: "Оценка сервиса",
            occasion: Occasion::Manual,
            days: 30,
            body: Body {
                questions: vec![score(
                    "service",
                    both("Оцените наш сервис", "Rate our service"),
                )],
                thanks: thanks(),
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Body {
        templates().remove(0).body
    }

    fn message(result: Result<Body, ModuleError>) -> String {
        match result {
            Err(ModuleError::Invalid(message)) => message,
            other => panic!("ждали отказ, получили {other:?}"),
        }
    }

    #[test]
    fn заготовки_проходят_проверку_без_правок() {
        for template in templates() {
            assert_eq!(template.body.clone().check(&[]).unwrap(), template.body);
            assert_eq!(clean_title(template.title).unwrap(), template.title);
        }
    }

    #[test]
    fn вид_ответа_у_старого_вопроса_не_меняется() {
        let earlier = sample();
        let mut body = sample();
        body.questions[1].kind = Kind::Single;
        assert!(message(body.clone().check(std::slice::from_ref(&earlier))).contains("Вопрос 2"));
        body.questions[1].key = "other".into();
        body.check(&[earlier]).unwrap();
    }

    #[test]
    fn лишнее_и_пустое_не_сохраняется() {
        let mut body = sample();
        body.questions[0].options.truncate(1);
        assert!(message(body.check(&[])).contains("от 2 до 8"));
        let mut body = sample();
        body.questions[0].options[1].title.ru = " 1 ".into();
        assert!(message(body.check(&[])).contains("повторяются"));
        let mut body = sample();
        body.questions[2].text.ru = " \n ".into();
        assert!(message(body.check(&[])).contains("напишите текст"));
        let mut body = sample();
        body.questions.clear();
        assert!(message(body.check(&[])).contains("от 1 до 5"));
        let mut body = sample();
        body.questions[2].key = body.questions[0].key.clone();
        assert!(message(body.check(&[])).contains("обновите страницу"));
    }

    #[test]
    fn короткие_варианты_встают_в_один_ряд() {
        let body = sample();
        assert!(body.questions[0].row(Locale::Ru));
        assert!(!body.questions[1].row(Locale::Ru));
        assert!(!body.questions[2].row(Locale::Ru));
    }
}
