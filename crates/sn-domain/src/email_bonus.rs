const GMAIL: &str = "gmail.com";
const YANDEX: &str = "yandex.ru";
const GMAIL_DOMAINS: [&str; 2] = ["gmail.com", "googlemail.com"];
const YANDEX_DOMAINS: [&str; 6] = [
    "yandex.ru",
    "ya.ru",
    "yandex.com",
    "yandex.by",
    "yandex.kz",
    "yandex.ua",
];

pub fn address_key(email: &str) -> String {
    let email = email.trim().to_lowercase();
    let Some((local, domain)) = email.rsplit_once('@') else {
        return email;
    };
    let domain = domain.trim_end_matches('.');
    let local = match local.split_once('+') {
        Some((head, _)) if !head.is_empty() => head,
        _ => local,
    };
    let (local, domain) = if GMAIL_DOMAINS.contains(&domain) {
        (local.replace('.', ""), GMAIL)
    } else if YANDEX_DOMAINS.contains(&domain) {
        (local.replace('.', "-"), YANDEX)
    } else {
        (local.to_string(), domain)
    };
    format!("{local}@{domain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn регистр_и_метка_после_плюса_не_делают_адрес_новым() {
        assert_eq!(address_key(" Ivan+Shop@Mail.RU "), "ivan@mail.ru");
        assert_eq!(address_key("ivan@mail.ru"), "ivan@mail.ru");
    }

    #[test]
    fn точки_в_gmail_и_googlemail_один_ящик() {
        let key = address_key("alex@gmail.com");
        assert_eq!(address_key("A.l.e.x@gmail.com"), key);
        assert_eq!(address_key("alex+promo@googlemail.com"), key);
        assert_eq!(address_key("a.lex@gmail.com."), key);
    }

    #[test]
    fn домены_яндекса_один_ящик_а_точка_равна_дефису() {
        let key = address_key("ivan-petrov@yandex.ru");
        for raw in [
            "ivan.petrov@ya.ru",
            "Ivan.Petrov@yandex.com",
            "ivan-petrov+bonus@yandex.by",
            "ivan.petrov@yandex.kz",
            "ivan-petrov@yandex.ua",
        ] {
            assert_eq!(address_key(raw), key, "{raw}");
        }
    }

    #[test]
    fn у_остальных_почт_точки_значимы() {
        assert_ne!(
            address_key("ivan.petrov@mail.ru"),
            address_key("ivanpetrov@mail.ru")
        );
        assert_ne!(address_key("alex@gmail.com"), address_key("alex@mail.ru"));
    }

    #[test]
    fn пустая_часть_до_плюса_остаётся_как_есть() {
        assert_eq!(address_key("+tag@mail.ru"), "+tag@mail.ru");
        assert_eq!(address_key("без собаки"), "без собаки");
    }
}
