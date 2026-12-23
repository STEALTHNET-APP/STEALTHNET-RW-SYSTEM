use super::{cut, escape};

const WALLET: &str = "Кошелёк: ";
const DETAILS: &str = "Реквизиты: ";
const SHOWN_MAX: usize = 300;
const ADDRESS_MIN: usize = 20;
const IBAN_MAX: usize = 34;
const NUMBER_DIGITS: std::ops::RangeInclusive<usize> = 10..=20;
const WALLET_WORDS: [&str; 8] = [
    "usdt",
    "usdc",
    "trc20",
    "erc20",
    "crypto",
    "wallet",
    "крипт",
    "кошел",
];

#[derive(Debug, Clone, Copy)]
pub(super) struct Payout<'a> {
    pub method: &'a str,
    pub title: &'a str,
    pub details: &'a str,
    pub bank: Option<&'a str>,
    pub recipient: Option<&'a str>,
}

pub(super) fn line(payout: Payout<'_>) -> String {
    let raw = payout
        .details
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !raw.chars().any(char::is_alphanumeric) {
        return format!("{DETAILS}не указаны");
    }
    let (before, value, after) = target(&raw);
    let label = if wallet_method(payout.method, payout.title) || wallet_address(value) {
        WALLET
    } else {
        DETAILS
    };
    if raw.chars().count() > SHOWN_MAX {
        return format!(
            "{label}{} Полностью — в панели.",
            escape(&cut(&raw, SHOWN_MAX))
        );
    }
    let mut out = format!(
        "{label}{}<code>{}</code>{}",
        escape(before),
        escape(value),
        escape(after)
    );
    for extra in [payout.bank, payout.recipient].into_iter().flatten() {
        let extra = cut(extra, SHOWN_MAX);
        if !extra.is_empty() {
            out.push_str(", ");
            out.push_str(&escape(&extra));
        }
    }
    out
}

pub(crate) fn without_details(html: &str) -> String {
    html.lines()
        .filter(|line| !line.starts_with(WALLET) && !line.starts_with(DETAILS))
        .collect::<Vec<_>>()
        .join("\n")
}

fn wallet_method(method: &str, title: &str) -> bool {
    let names = format!("{method} {title}").to_lowercase();
    WALLET_WORDS.iter().any(|word| names.contains(word))
}

fn target(raw: &str) -> (&str, &str, &str) {
    let addresses: Vec<_> = words(raw)
        .filter(|(from, to)| address(&raw[*from..*to]))
        .collect();
    let found = if addresses.is_empty() {
        words(raw)
            .filter(|(from, to)| email(&raw[*from..*to]))
            .chain(numbers(raw))
            .collect()
    } else {
        addresses
    };
    match found[..] {
        [(from, to)] if !broken(&raw[..from]) && !broken(&raw[to..]) => {
            (&raw[..from], &raw[from..to], &raw[to..])
        }
        _ => ("", raw, ""),
    }
}

fn separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '|')
}

fn words(raw: &str) -> impl Iterator<Item = (usize, usize)> {
    raw.split(separator)
        .filter(|word| !word.is_empty())
        .map(move |word| {
            let from = word.as_ptr() as usize - raw.as_ptr() as usize;
            (from, from + word.len())
        })
}

fn address(word: &str) -> bool {
    word.len() >= ADDRESS_MIN
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && word.bytes().any(|b| b.is_ascii_digit())
        && word.bytes().any(|b| b.is_ascii_alphabetic())
}

fn email(word: &str) -> bool {
    word.split_once('@')
        .is_some_and(|(name, host)| !name.is_empty() && host.contains('.') && !host.contains('@'))
}

fn wallet_address(value: &str) -> bool {
    let bytes = value.as_bytes();
    let iban = value.len() <= IBAN_MAX
        && bytes.iter().take(2).all(u8::is_ascii_uppercase)
        && bytes.iter().skip(2).take(2).all(u8::is_ascii_digit)
        && !bytes.iter().any(u8::is_ascii_lowercase);
    address(value) && !iban
}

fn broken(rest: &str) -> bool {
    words(rest).any(|(from, to)| {
        let word = &rest[from..to];
        word.len() >= 8
            && word.bytes().all(|b| b.is_ascii_alphanumeric())
            && word.bytes().any(|b| b.is_ascii_digit())
            && word.bytes().any(|b| b.is_ascii_alphabetic())
    })
}

fn numbers(raw: &str) -> impl Iterator<Item = (usize, usize)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < raw.len() {
            let from = at + raw[at..].find(|c: char| c == '+' || c.is_ascii_digit())?;
            let run = raw[from + 1..]
                .find(|c: char| !c.is_ascii_digit() && !matches!(c, ' ' | '-' | '(' | ')'))
                .map_or(raw.len(), |n| from + 1 + n);
            at = run;
            let to = from + raw[from..run].trim_end_matches([' ', '-', '(', ')']).len();
            if number(&raw[..from], &raw[from..to], &raw[to..]) {
                return Some((from, to));
            }
        }
        None
    })
}

fn number(before: &str, value: &str, after: &str) -> bool {
    let digits = value.bytes().filter(u8::is_ascii_digit).count();
    let pairs = value.matches('(').count() == value.matches(')').count();
    let word = before.trim_end();
    let left = word.is_empty()
        || word.ends_with([',', ';', '(', '|', ':'])
        || (word.len() < before.len()
            && (value.starts_with('+')
                || word.ends_with(|c: char| c.is_alphabetic() && !c.is_ascii())));
    let near = after.split([',', ';', '(', '|']).next().unwrap_or_default();
    let right = near.is_empty()
        || (near.starts_with([' ', ')']) && !near.contains(|c: char| c.is_ascii_digit()));
    NUMBER_DIGITS.contains(&digits) && pairs && left && right
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRON: &str = "TJRyWwFs9wTFGZg3JbrVriFbNfCug5tDeC";
    const TON: &str = "EQTestTestTestTestTestTestTestTest-Test_Test0001";
    const EVM: &str = "0x00000000000000000000000000000000000000aB";

    fn shown(method: &str, title: &str, details: &str) -> String {
        line(Payout {
            method,
            title,
            details,
            bank: None,
            recipient: None,
        })
    }

    #[test]
    fn копируется_только_нужное_значение() {
        for (method, title, details, wanted) in [
            (
                "usdt_trc20",
                "USDT (TRC20)",
                TRON.to_string(),
                format!("Кошелёк: <code>{TRON}</code>"),
            ),
            (
                "ton",
                "TON",
                format!("{TON}, memo 1234567890"),
                format!("Кошелёк: <code>{TON}</code>, memo 1234567890"),
            ),
            (
                "other",
                "Другой",
                format!("Сеть ERC20:\n {EVM}"),
                format!("Кошелёк: Сеть ERC20: <code>{EVM}</code>"),
            ),
            (
                "other",
                "Другой",
                format!("{EVM} (ERC20)"),
                format!("Кошелёк: <code>{EVM}</code> (ERC20)"),
            ),
            (
                "card",
                "Банковская карта",
                "4111111111111111".into(),
                "Реквизиты: <code>4111111111111111</code>".into(),
            ),
            (
                "sbp",
                "СБП",
                "+7 900 123-45-67, Т-Банк".into(),
                "Реквизиты: <code>+7 900 123-45-67</code>, Т-Банк".into(),
            ),
            (
                "sbp",
                "СБП",
                "Bank +7 (900) 123-45-67 (Иван)".into(),
                "Реквизиты: Bank <code>+7 (900) 123-45-67</code> (Иван)".into(),
            ),
            (
                "account",
                "Счёт",
                "40817810000000000001, БИК 044525000".into(),
                "Реквизиты: <code>40817810000000000001</code>, БИК 044525000".into(),
            ),
            (
                "paypal",
                "PayPal",
                "me@example.com, Иван".into(),
                "Реквизиты: <code>me@example.com</code>, Иван".into(),
            ),
            (
                "sepa",
                "SEPA",
                "DE89370400440532013000, Иван".into(),
                "Реквизиты: <code>DE89370400440532013000</code>, Иван".into(),
            ),
        ] {
            assert_eq!(shown(method, title, &details), wanted);
        }
    }

    #[test]
    fn неоднозначные_реквизиты_копируются_целиком() {
        for details in [
            "DE89 3704 0044 0532 0130 00",
            "GB29 NWBK 6016 1331 9268 19",
            "TJRyWwFs9wTFGZg3JbrVr iFbNfCug5tDeC",
            "+7 900 123-45-67, 4111 1111 1111 1111",
            "me@example.com, +7 900 123-45-67",
            "https://example.com/pay/4111111111111111",
            "bitcoincash:qtest0000000000000000000000000000000000000",
            "vitalik.eth",
            "@user_name",
            "12345",
            "7 (900",
        ] {
            assert_eq!(
                shown("other", "Другой", details),
                format!("Реквизиты: <code>{details}</code>")
            );
        }
    }

    #[test]
    fn разметка_клиента_экранируется() {
        assert_eq!(
            shown("other", "Другой", "</code><a href=\"x\">я</a> & 1"),
            "Реквизиты: <code>&lt;/code&gt;&lt;a href=\"x\"&gt;я&lt;/a&gt; &amp; 1</code>"
        );
        assert_eq!(
            shown("sbp", "СБП", "+7 900 123-45-67, <b>Банк</b>"),
            "Реквизиты: <code>+7 900 123-45-67</code>, &lt;b&gt;Банк&lt;/b&gt;"
        );
    }

    #[test]
    fn банк_и_получатель_стоят_рядом_обычным_текстом() {
        assert_eq!(
            line(Payout {
                method: "card",
                title: "Банковская карта",
                details: "4111111111111111",
                bank: Some("Банк <Пример>"),
                recipient: Some("Иван Петров"),
            }),
            "Реквизиты: <code>4111111111111111</code>, Банк &lt;Пример&gt;, Иван Петров"
        );
    }

    #[test]
    fn пустые_и_слишком_длинные_реквизиты_не_копируются() {
        for details in ["", "  \n ", "\u{a0}", "—"] {
            assert_eq!(shown("card", "Карта", details), "Реквизиты: не указаны");
        }
        let whole = "а".repeat(SHOWN_MAX);
        assert_eq!(
            shown("other", "Другой", &whole),
            format!("Реквизиты: <code>{whole}</code>")
        );
        let long = shown("other", "Другой", &"я<".repeat(2500));
        assert!(!long.contains("<code>"), "{long}");
        assert_eq!(
            long,
            format!(
                "Реквизиты: {}… Полностью — в панели.",
                "я&lt;".repeat(SHOWN_MAX / 2)
            )
        );
    }

    #[test]
    fn без_реквизитов_остаётся_прежний_текст() {
        let before = "<b>Заявка на вывод №7</b>\nКлиент: Алексей\nСумма: $10.00, USDT (TRC20)";
        for details in [TRON, "", "+7 900 123-45-67, Т-Банк", &"1".repeat(900)] {
            for (method, title) in [("usdt_trc20", "USDT (TRC20)"), ("sbp", "СБП")] {
                let full = format!("{before}\n{}", shown(method, title, details));
                assert_eq!(without_details(&full), before);
            }
        }
    }
}
