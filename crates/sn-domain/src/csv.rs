const FORMULA: [char; 4] = ['=', '+', '-', '@'];

pub fn cell(value: &str) -> String {
    let clean = value.replace(['\r', '\n'], " ");
    let clean = if clean.starts_with(FORMULA) {
        format!("'{clean}")
    } else {
        clean
    };
    if clean.contains([';', '"']) {
        format!("\"{}\"", clean.replace('"', "\"\""))
    } else {
        clean
    }
}

pub fn strict(value: &str) -> String {
    let clean: String = value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}'))
        .collect();
    let clean = clean.trim();
    let guarded = clean
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '＝' | '＋' | '－' | '＠'));
    if guarded {
        cell(&format!("'{clean}"))
    } else {
        cell(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn формула_не_выполнится_при_открытии_таблицы() {
        assert_eq!(cell("=1+1"), "'=1+1");
        assert_eq!(cell(" =1+1"), " =1+1");
        for value in [
            "=1+1",
            " =1+1",
            "\t=1+1",
            "\u{a0}=1+1",
            "\u{200b}=1+1",
            "\r\n=1+1",
        ] {
            assert_eq!(strict(value), "'=1+1", "{value:?}");
        }
        assert_eq!(strict("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(strict("＝1+1"), "'＝1+1");
        assert_eq!(
            strict("=HYPERLINK(\"a\";\"b\")"),
            "\"'=HYPERLINK(\"\"a\"\";\"\"b\"\")\""
        );
    }

    #[test]
    fn перенос_и_разделитель_не_ломают_строку() {
        assert_eq!(strict("Медленно;\nвечером"), "\"Медленно; вечером\"");
        assert_eq!(strict("Скорость, 5"), "Скорость, 5");
    }
}
