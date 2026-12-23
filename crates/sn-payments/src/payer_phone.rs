use std::fmt;

const NATIONAL: usize = 10;
const INPUT_MAX: usize = 64;
const HIDDEN: &str = "PayerPhone(•••)";

#[derive(Clone, PartialEq, Eq)]
pub struct PayerPhone(String);

impl PayerPhone {
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.len() > INPUT_MAX {
            return None;
        }
        let (international, rest) = match raw.strip_prefix('+') {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let mut digits = String::with_capacity(NATIONAL + 1);
        for c in rest.chars() {
            match c {
                '0'..='9' => digits.push(c),
                '(' | ')' | '.' | '-' | '\u{2010}'..='\u{2014}' => {}
                c if c.is_whitespace() => {}
                _ => return None,
            }
        }
        let national = match digits.len() {
            11 if digits.starts_with('7') => digits.get(1..)?,
            11 if digits.starts_with('8') && !international => digits.get(1..)?,
            NATIONAL if !international => digits.as_str(),
            _ => return None,
        };
        national
            .starts_with('9')
            .then(|| PayerPhone(format!("+7{national}")))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_in(&self, text: &[u8]) -> bool {
        let digits: Vec<u8> = text
            .iter()
            .copied()
            .filter(|b| b.is_ascii_digit())
            .collect();
        let national = self.0.trim_start_matches("+7").as_bytes();
        digits.windows(NATIONAL).any(|window| window == national)
    }
}

impl fmt::Debug for PayerPhone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(HIDDEN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn номер_приводится_к_одному_виду() {
        for raw in [
            "+79991234567",
            "79991234567",
            "89991234567",
            "9991234567",
            " +7 (999) 123-45-67 ",
            "8 999 123 45 67",
            "+7\u{a0}999\u{a0}123\u{2011}45\u{2011}67",
            "999.123.45.67",
        ] {
            assert_eq!(
                PayerPhone::parse(raw).as_ref().map(PayerPhone::expose),
                Some("+79991234567"),
                "{raw}"
            );
        }
    }

    #[test]
    fn чужие_и_недописанные_номера_не_принимаются() {
        for raw in [
            "",
            "+7",
            "+7999123456",
            "+799912345678",
            "+89991234567",
            "+9991234567",
            "+74951234567",
            "+77011234567",
            "+375291234567",
            "+12025550123",
            "79991234567 доб. 1",
            "++79991234567",
            "7+9991234567",
            "anna@example.com",
            "٧٩٩٩١٢٣٤٥٦٧",
        ] {
            assert_eq!(PayerPhone::parse(raw), None, "{raw}");
        }
        assert_eq!(PayerPhone::parse(&"9".repeat(500)), None);
    }

    #[test]
    fn номер_не_попадает_в_отладочный_вывод() {
        let phone = PayerPhone::parse("+79991234567").unwrap();
        assert_eq!(format!("{phone:?}"), HIDDEN);
        assert_eq!(format!("{:?}", Some(phone)), format!("Some({HIDDEN})"));
    }

    #[test]
    fn номер_находится_в_чужом_тексте_в_любой_записи() {
        let phone = PayerPhone::parse("+79991234567").unwrap();
        for text in [
            "phone +79991234567 is wrong",
            "8 (999) 123-45-67",
            r#"{"message":"\u002b79991234567"}"#,
        ] {
            assert!(phone.is_in(text.as_bytes()), "{text}");
        }
        assert!(!phone.is_in(b"phone is wrong, request 123456"));
    }
}
