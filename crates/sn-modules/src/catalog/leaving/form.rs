use crate::catalog::broadcast::{BUTTON_TEXT_MAX, BroadcastError, clean_text};
use crate::error::ModuleError;
use serde::{Deserialize, Serialize};
use sn_domain::client::Locale;
use sn_store::{Db, StoreResult};
use std::collections::HashSet;

pub const FORM_KEY: &str = "leaving.form";
pub const DAYS_MAX: u16 = 30;
pub const OPTIONS_MIN: usize = 2;
pub const OPTIONS_MAX: usize = 6;
pub const REPLY_MAX: usize = 1000;
const KEY_MAX: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Texts {
    pub ru: String,
    #[serde(default)]
    pub en: String,
}

impl Texts {
    fn new(ru: &str, en: &str) -> Self {
        Texts {
            ru: ru.into(),
            en: en.into(),
        }
    }

    pub fn of(&self, locale: Locale) -> &str {
        match locale {
            Locale::En if !self.en.is_empty() => &self.en,
            _ => &self.ru,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    Thanks,
    Renew,
    Support,
    Words,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerOption {
    pub key: String,
    pub title: Texts,
    pub reply: Texts,
    pub then: Then,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Form {
    pub question: Texts,
    pub options: Vec<AnswerOption>,
    pub thanks: Texts,
    pub days: u16,
    #[serde(default)]
    pub trials: bool,
}

impl Default for Form {
    fn default() -> Self {
        let option = |key: &str, title: Texts, reply: Texts, then| AnswerOption {
            key: key.into(),
            title,
            reply,
            then,
        };
        Form {
            question: Texts::new(
                "Подписка закончилась. Подскажите, почему решили не продлевать?",
                "Your subscription has ended. Could you tell us why you decided not to renew?",
            ),
            options: vec![
                option(
                    "price",
                    Texts::new("Дорого", "Too expensive"),
                    Texts::new(
                        "Спасибо за ответ! Посмотрите тарифы на разный срок: возможно, подойдёт другой.",
                        "Thank you! Take a look at the other plans, one of them may suit you better.",
                    ),
                    Then::Renew,
                ),
                option(
                    "quality",
                    Texts::new("Плохо работает", "It works poorly"),
                    Texts::new(
                        "Спасибо за ответ! Напишите в поддержку, что не получилось, попробуем помочь.",
                        "Thank you! Tell our support team what went wrong and we will try to help.",
                    ),
                    Then::Support,
                ),
                option(
                    "later",
                    Texts::new("Пока не нужен", "I don't need it now"),
                    Texts::new(
                        "Спасибо за ответ! Продлить подписку можно в любой момент.",
                        "Thank you! You can renew at any time.",
                    ),
                    Then::Renew,
                ),
                option(
                    "other_service",
                    Texts::new("Перехожу в другой сервис", "Switching to another service"),
                    Texts::new(
                        "Спасибо за ответ! Будем рады, если вернётесь.",
                        "Thank you! We will be glad to see you back.",
                    ),
                    Then::Thanks,
                ),
                option(
                    "other",
                    Texts::new("Другое", "Something else"),
                    Texts::new(
                        "Напишите одним сообщением, что случилось.",
                        "Please describe it in one message.",
                    ),
                    Then::Words,
                ),
            ],
            thanks: Texts::new("Спасибо за ответ!", "Thank you for your answer!"),
            days: 1,
            trials: false,
        }
    }
}

pub fn is_key(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= KEY_MAX && key(raw).len() == raw.len()
}

pub fn key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
        .collect()
}

fn invalid(message: impl Into<String>) -> ModuleError {
    ModuleError::Invalid(message.into())
}

fn html(raw: &str, whose: &str, required: bool, max: Option<usize>) -> Result<String, ModuleError> {
    if raw.trim().is_empty() {
        return if required {
            Err(invalid(format!("{whose}: напишите текст")))
        } else {
            Ok(String::new())
        };
    }
    let html = clean_text(raw, false).map_err(|err| match err {
        BroadcastError::Rejected { message, .. } => invalid(format!("{whose}: {message}")),
        BroadcastError::Module(err) => err,
    })?;
    if let Some(max) = max
        && sn_domain::bot_content::visible_len(&html) > max
    {
        return Err(invalid(format!("{whose}: текст длиннее {max} знаков")));
    }
    Ok(html)
}

fn title(raw: &str, whose: &str, required: bool) -> Result<String, ModuleError> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() && required {
        return Err(invalid(format!("{whose}: напишите надпись")));
    }
    if text.chars().count() > BUTTON_TEXT_MAX {
        return Err(invalid(format!(
            "{whose}: надпись длиннее {BUTTON_TEXT_MAX} знаков"
        )));
    }
    Ok(text)
}

impl Form {
    pub fn check(self) -> Result<Self, ModuleError> {
        if self.days == 0 || self.days > DAYS_MAX {
            return Err(invalid(format!(
                "Когда спрашивать: число дней от 1 до {DAYS_MAX}"
            )));
        }
        if !(OPTIONS_MIN..=OPTIONS_MAX).contains(&self.options.len()) {
            return Err(invalid(format!(
                "Вариантов ответа от {OPTIONS_MIN} до {OPTIONS_MAX}"
            )));
        }
        let keys: HashSet<&str> = self.options.iter().map(|o| o.key.as_str()).collect();
        if keys.len() != self.options.len() || !self.options.iter().all(|o| is_key(&o.key)) {
            return Err(invalid("Варианты ответа: обновите страницу"));
        }
        let question = Texts {
            ru: html(&self.question.ru, "Вопрос", true, None)?,
            en: html(&self.question.en, "Вопрос на английском", false, None)?,
        };
        let options = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, option)| {
                let whose = format!("Вариант {}", index + 1);
                let english = format!("{whose} на английском");
                Ok(AnswerOption {
                    key: option.key,
                    title: Texts {
                        ru: title(&option.title.ru, &whose, true)?,
                        en: title(&option.title.en, &english, false)?,
                    },
                    reply: Texts {
                        ru: html(&option.reply.ru, &whose, true, Some(REPLY_MAX))?,
                        en: html(&option.reply.en, &english, false, Some(REPLY_MAX))?,
                    },
                    then: option.then,
                })
            })
            .collect::<Result<Vec<_>, ModuleError>>()?;
        let titles: HashSet<String> = options.iter().map(|o| o.title.ru.to_lowercase()).collect();
        if titles.len() != options.len() {
            return Err(invalid("Варианты ответа: надписи повторяются"));
        }
        Ok(Form {
            question,
            options,
            thanks: Texts {
                ru: html(&self.thanks.ru, "Спасибо", true, Some(REPLY_MAX))?,
                en: html(
                    &self.thanks.en,
                    "Спасибо на английском",
                    false,
                    Some(REPLY_MAX),
                )?,
            },
            days: self.days,
            trials: self.trials,
        })
    }

    pub fn shown(&self, locale: Locale) -> Shown {
        Shown {
            thanks: self.thanks.of(locale).to_string(),
            options: self
                .options
                .iter()
                .map(|o| ShownOption {
                    key: o.key.clone(),
                    button: o.title.of(locale).to_string(),
                    title: o.title.ru.clone(),
                    reply: o.reply.of(locale).to_string(),
                    then: o.then,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub thanks: String,
    pub options: Vec<ShownOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownOption {
    pub key: String,
    pub button: String,
    pub title: String,
    pub reply: String,
    pub then: Then,
}

pub async fn load(db: &mut impl Db) -> StoreResult<Form> {
    Ok(db
        .settings()
        .get(FORM_KEY)
        .await?
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default())
}
