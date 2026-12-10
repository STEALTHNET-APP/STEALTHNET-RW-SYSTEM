const TOKEN_PREFIX: &str = "sna_";
const TOKEN_LONGEST: usize = 100;
const PANEL_LONGEST: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub panel: String,
    pub token: String,
}

pub fn fields(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
}

fn panel_ok(panel: &str) -> bool {
    panel.len() <= PANEL_LONGEST
        && panel
            .strip_prefix("https://")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '['))
        && panel
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '\'' | '`' | '@' | '#'))
}

fn token_ok(token: &str) -> bool {
    token.len() <= TOKEN_LONGEST
        && token.strip_prefix(TOKEN_PREFIX).is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut panel = "";
        let mut token = "";
        for (key, value) in fields(text) {
            match key {
                "panel" => panel = value,
                "token" => token = value,
                _ => {}
            }
        }
        if panel.is_empty() || token.is_empty() {
            return Err("в настройках нет адреса панели или токена, установите агент заново");
        }
        let panel = panel.trim_end_matches('/');
        if !panel_ok(panel) {
            return Err("адрес панели в настройках должен начинаться с https://");
        }
        if !token_ok(token) {
            return Err("токен в настройках не похож на токен агента, установите агент заново");
        }
        Ok(Config {
            panel: panel.to_string(),
            token: token.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn настройки_читаются_и_незнакомое_пропускается() {
        let config = Config::parse(
            "panel=https://panel.example.com/\nновое=что-то\n\ntoken=sna_abc-DEF_123\n",
        )
        .unwrap();
        assert_eq!(config.panel, "https://panel.example.com");
        assert_eq!(config.token, "sna_abc-DEF_123");
    }

    #[test]
    fn только_https_и_только_свой_токен() {
        for text in [
            "",
            "panel=https://panel.example.com",
            "token=sna_abc",
            "panel=http://panel.example.com\ntoken=sna_abc",
            "panel=https://\ntoken=sna_abc",
            "panel=https://user@panel.example.com\ntoken=sna_abc",
            "panel=https://panel.example.com/\"\ntoken=sna_abc",
            "panel=https://panel.example.com\ntoken=abc",
            "panel=https://panel.example.com\ntoken=sna_",
            "panel=https://panel.example.com\ntoken=sna_a b",
            "panel=https://panel.example.com\ntoken=sna_a\"b",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
    }
}
