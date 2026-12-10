use std::fmt::Write;

#[derive(Debug, Clone, Default)]
pub struct Object {
    body: String,
}

fn quoted(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Object {
    fn key(&mut self, key: &str) {
        if !self.body.is_empty() {
            self.body.push(',');
        }
        quoted(&mut self.body, key);
        self.body.push(':');
    }

    pub fn text(mut self, key: &str, value: Option<&str>) -> Self {
        if let Some(value) = value {
            self.key(key);
            quoted(&mut self.body, value);
        }
        self
    }

    pub fn whole(mut self, key: &str, value: Option<u64>) -> Self {
        if let Some(value) = value {
            self.key(key);
            let _ = write!(self.body, "{value}");
        }
        self
    }

    pub fn number(mut self, key: &str, value: Option<f64>) -> Self {
        if let Some(value) = value.filter(|v| v.is_finite()) {
            self.key(key);
            let _ = write!(self.body, "{:.1}", value);
        }
        self
    }

    pub fn finish(self) -> String {
        format!("{{{}}}", self.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn пустые_поля_не_пишутся() {
        let json = Object::default()
            .text("os", Some("Debian \"12\"\n\\"))
            .text("kernel", None)
            .whole("cores", Some(4))
            .number("cpu", Some(12.345))
            .number("steal", Some(f64::NAN))
            .finish();
        assert_eq!(
            json,
            "{\"os\":\"Debian \\\"12\\\"\\u000a\\\\\",\"cores\":4,\"cpu\":12.3}"
        );
        assert_eq!(Object::default().finish(), "{}");
    }
}
