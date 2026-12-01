use crate::ids::ClientId;
use crate::subscription::{
    NameSource, REMNA_USERNAME_MAX, REMNA_USERNAME_MIN, name_part, remna_name, remna_name_base,
};
use serde::{Deserialize, Serialize};

pub const TEMPLATE_MAX: usize = 64;
pub const TEMPLATE_TEXT_MAX: usize = REMNA_USERNAME_MAX - 12;

const ALLOWED_CHARS: &str = "в имени Remnawave только латиница, цифры, «_» и «-»";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NameVar {
    TelegramId,
    TelegramUsername,
    ClientId,
}

impl NameVar {
    pub const ALL: [NameVar; 3] = [
        NameVar::TelegramId,
        NameVar::TelegramUsername,
        NameVar::ClientId,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            NameVar::TelegramId => "telegram_id",
            NameVar::TelegramUsername => "telegram_username",
            NameVar::ClientId => "client_id",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|var| var.name() == raw)
    }

    fn value(self, source: &NameSource<'_>) -> Option<String> {
        match self {
            NameVar::TelegramId => source
                .telegram_id
                .filter(|id| *id > 0)
                .map(|id| id.to_string()),
            NameVar::TelegramUsername => source
                .telegram_username
                .map(name_part)
                .filter(|nick| !nick.is_empty()),
            NameVar::ClientId => Some(source.client_id.0.to_string()),
        }
    }
}

fn allowed_vars() -> String {
    NameVar::ALL
        .iter()
        .map(|var| format!("{{{}}}", var.name()))
        .collect::<Vec<_>>()
        .join(", ")
}

enum Piece<'a> {
    Text(&'a str),
    Var(NameVar),
}

fn pieces(template: &str) -> Result<Vec<Piece<'_>>, String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        if at > 0 {
            out.push(Piece::Text(&rest[..at]));
        }
        if rest[at..].starts_with('}') {
            return Err("Лишняя скобка «}»".into());
        }
        let after = &rest[at + 1..];
        let name = after
            .find('}')
            .map(|end| &after[..end])
            .filter(|name| !name.contains('{'))
            .ok_or("Скобка «{» не закрыта")?;
        let var = NameVar::parse(name)
            .ok_or_else(|| format!("Подстановки {{{name}}} нет, можно: {}", allowed_vars()))?;
        out.push(Piece::Var(var));
        rest = &after[name.len() + 1..];
    }
    if !rest.is_empty() {
        out.push(Piece::Text(rest));
    }
    Ok(out)
}

fn check_text(text: &str) -> Result<(), String> {
    match text
        .chars()
        .find(|ch| !(ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-'))
    {
        None => Ok(()),
        Some(ch) if ch.is_whitespace() => Err(format!("Пробелы нельзя: {ALLOWED_CHARS}")),
        Some(ch) => Err(format!("Символ «{ch}» нельзя: {ALLOWED_CHARS}")),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct UsernameTemplate(String);

impl TryFrom<String> for UsernameTemplate {
    type Error = String;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

impl From<UsernameTemplate> for String {
    fn from(template: UsernameTemplate) -> Self {
        template.0
    }
}

impl UsernameTemplate {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(Self::default());
        }
        if raw.chars().count() > TEMPLATE_MAX {
            return Err(format!("Шаблон длиннее {TEMPLATE_MAX} символов"));
        }
        let pieces = pieces(raw)?;
        let mut text = 0;
        let mut vars = 0;
        for piece in &pieces {
            match piece {
                Piece::Text(part) => {
                    check_text(part)?;
                    text += part.len();
                }
                Piece::Var(_) => vars += 1,
            }
        }
        if vars == 0 {
            return Err(format!(
                "Добавьте подстановку, можно: {}. Без неё у всех клиентов будет одно имя",
                allowed_vars()
            ));
        }
        if text > TEMPLATE_TEXT_MAX {
            return Err(format!(
                "Без подстановок шаблон длиннее {TEMPLATE_TEXT_MAX} символов: имя в Remnawave не длиннее {REMNA_USERNAME_MAX}, остальное место нужно под значения"
            ));
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn render(&self, source: &NameSource<'_>) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut raw = String::new();
        for piece in pieces(&self.0).ok()? {
            match piece {
                Piece::Text(text) => raw.push_str(text),
                Piece::Var(var) => raw.push_str(&var.value(source)?),
            }
        }
        let name = name_part(&raw);
        (name.len() >= REMNA_USERNAME_MIN).then_some(name)
    }

    pub fn name_base(&self, source: &NameSource<'_>) -> String {
        self.render(source)
            .unwrap_or_else(|| remna_name_base(source))
    }

    pub fn examples(&self) -> Vec<NameExample> {
        ExampleClient::ALL
            .into_iter()
            .map(|client| {
                let source = client.source();
                let custom = self.render(&source);
                let fallback = !self.is_empty() && custom.is_none();
                let base = custom.unwrap_or_else(|| remna_name_base(&source));
                NameExample {
                    client,
                    telegram_id: source.telegram_id,
                    telegram_username: source.telegram_username.map(str::to_string),
                    email: source.email.map(str::to_string),
                    client_id: source.client_id.0,
                    name: remna_name(&base, 1),
                    second: remna_name(&base, 2),
                    fallback,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExampleClient {
    Nick,
    NoNick,
    Email,
}

impl ExampleClient {
    pub const ALL: [ExampleClient; 3] = [
        ExampleClient::Nick,
        ExampleClient::NoNick,
        ExampleClient::Email,
    ];

    fn source(self) -> NameSource<'static> {
        match self {
            ExampleClient::Nick => NameSource {
                telegram_username: Some("ivan_petrov"),
                email: None,
                telegram_id: Some(5_093_118_422),
                client_id: ClientId(1024),
            },
            ExampleClient::NoNick => NameSource {
                telegram_username: None,
                email: None,
                telegram_id: Some(5_093_118_423),
                client_id: ClientId(1025),
            },
            ExampleClient::Email => NameSource {
                telegram_username: None,
                email: Some("anna.k@mail.ru"),
                telegram_id: None,
                client_id: ClientId(1026),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NameExample {
    pub client: ExampleClient,
    pub telegram_id: Option<i64>,
    pub telegram_username: Option<String>,
    pub email: Option<String>,
    pub client_id: i64,
    pub name: String,
    pub second: String,
    pub fallback: bool,
}

#[cfg(test)]
mod tests;
