use axum::http::{HeaderValue, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use sn_domain::bot_content::escape;
use sn_domain::client::Locale;
use sn_services::app_api::{PaidFor, PaymentReturn, ReturnStatus};

const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; \
                      form-action 'none'; frame-ancestors 'none'";

fn words(status: ReturnStatus, locale: Locale) -> (&'static str, &'static str) {
    match (status, locale) {
        (ReturnStatus::Success, Locale::Ru) => (
            "Оплата принята",
            "Вернитесь в приложение: доступ уже продлевается.",
        ),
        (ReturnStatus::Success, Locale::En) => (
            "Payment received",
            "Go back to the app: your access is being extended.",
        ),
        (ReturnStatus::Pending, Locale::Ru) => (
            "Платёж обрабатывается",
            "Вернитесь в приложение: доступ продлится, как только придёт подтверждение оплаты.",
        ),
        (ReturnStatus::Pending, Locale::En) => (
            "Payment is being processed",
            "Go back to the app: your access will be extended once the payment is confirmed.",
        ),
        (ReturnStatus::Failed, Locale::Ru) => (
            "Оплата не прошла",
            "Вернитесь в приложение и повторите оплату или выберите другой способ.",
        ),
        (ReturnStatus::Failed, Locale::En) => (
            "Payment failed",
            "Go back to the app and try again or choose another payment method.",
        ),
    }
}

fn page_words(status: ReturnStatus, locale: Locale) -> (&'static str, &'static str) {
    match (status, locale) {
        (ReturnStatus::Success, Locale::Ru) => (
            "Оплата принята",
            "Подписка уже продлевается. Откройте свою страницу подписки: там появится новый срок.",
        ),
        (ReturnStatus::Success, Locale::En) => (
            "Payment received",
            "Your subscription is being renewed. Open your subscription page to see the new date.",
        ),
        (ReturnStatus::Pending, Locale::Ru) => (
            "Платёж обрабатывается",
            "Откройте свою страницу подписки: срок обновится, как только придёт подтверждение оплаты.",
        ),
        (ReturnStatus::Pending, Locale::En) => (
            "Payment is being processed",
            "Open your subscription page: the date will change once the payment is confirmed.",
        ),
        (ReturnStatus::Failed, Locale::Ru) => (
            "Оплата не прошла",
            "Откройте свою страницу подписки и повторите оплату или выберите другой способ.",
        ),
        (ReturnStatus::Failed, Locale::En) => (
            "Payment failed",
            "Open your subscription page and try again or choose another payment method.",
        ),
    }
}

fn topup_text(status: ReturnStatus, locale: Locale) -> Option<&'static str> {
    match (status, locale) {
        (ReturnStatus::Success, Locale::Ru) => {
            Some("Деньги зачисляются на баланс. Он виден в боте и личном кабинете.")
        }
        (ReturnStatus::Success, Locale::En) => {
            Some("The money is being added to the balance. See it in the bot or your account.")
        }
        (ReturnStatus::Pending, Locale::Ru) => {
            Some("Деньги появятся на балансе, как только придёт подтверждение оплаты.")
        }
        (ReturnStatus::Pending, Locale::En) => {
            Some("The money will be added to the balance once the payment is confirmed.")
        }
        (ReturnStatus::Failed, _) => None,
    }
}

fn items_text(status: ReturnStatus, locale: Locale) -> Option<&'static str> {
    match (status, locale) {
        (ReturnStatus::Success, Locale::Ru) => {
            Some("Покупка уже добавляется к подписке. Откройте свою страницу подписки.")
        }
        (ReturnStatus::Success, Locale::En) => {
            Some("Your purchase is being added to the subscription. Open your subscription page.")
        }
        (ReturnStatus::Pending, Locale::Ru) => {
            Some("Покупка добавится к подписке, как только придёт подтверждение оплаты.")
        }
        (ReturnStatus::Pending, Locale::En) => {
            Some("Your purchase will be added to the subscription once the payment is confirmed.")
        }
        (ReturnStatus::Failed, _) => None,
    }
}

fn after_page(back: &PaymentReturn) -> (&'static str, &'static str) {
    let (title, renewal) = page_words(back.status, back.locale);
    let own = match back.paid_for {
        PaidFor::Plan => None,
        PaidFor::TopUp => topup_text(back.status, back.locale),
        PaidFor::Items => items_text(back.status, back.locale),
    };
    (title, own.unwrap_or(renewal))
}

pub fn page(brand: &str, back: &PaymentReturn) -> String {
    let label = match back.locale {
        Locale::Ru => "Вернуться в приложение",
        Locale::En => "Back to the app",
    };
    let button = back
        .link
        .as_deref()
        .map(|link| format!("<a href=\"{}\">{label}</a>", escape(link)))
        .unwrap_or_default();
    html(brand, back.locale, words(back.status, back.locale), &button)
}

fn html(brand: &str, locale: Locale, (title, text): (&str, &str), button: &str) -> String {
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex, nofollow\"><title>{title} — {brand}</title><style>\
         :root{{color-scheme:light dark;--bg:#f2f4f7;--card:#ffffff;--ink:#151a22;--muted:#626b78;--line:#e5e8ed;--btn:#151a22;--btn-ink:#ffffff}}\
         @media (prefers-color-scheme:dark){{:root{{--bg:#0f1013;--card:#17191d;--ink:#edeef0;--muted:#8c929c;--line:#262a30;--btn:#edeef0;--btn-ink:#0f1013}}}}\
         *{{box-sizing:border-box}}\
         body{{margin:0;min-height:100vh;display:grid;place-items:center;padding:24px 16px;background:var(--bg);color:var(--ink);\
         font:16px/1.5 -apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif}}\
         main{{width:100%;max-width:440px;padding:28px 24px;border:1px solid var(--line);border-radius:16px;background:var(--card)}}\
         .brand{{margin:0 0 18px;font-weight:800;letter-spacing:-0.01em}}\
         h1{{margin:0 0 8px;font-size:22px;line-height:1.3}}\
         p{{margin:0;color:var(--muted)}}\
         .brand{{color:var(--ink)}}\
         a{{display:block;margin-top:20px;padding:12px 20px;border-radius:10px;background:var(--btn);color:var(--btn-ink);font-weight:700;text-align:center;text-decoration:none}}\
         </style></head><body><main><p class=\"brand\">{brand}</p><h1>{title}</h1><p>{text}</p>{button}</main></body></html>",
        lang = locale.as_str(),
        brand = escape(brand),
    )
}

pub fn response(brand: &str, back: &PaymentReturn) -> Response {
    sealed(Html(page(brand, back)))
}

pub fn from_page(brand: &str, back: &PaymentReturn) -> Response {
    match &back.link {
        Some(link) => sealed(Redirect::to(link)),
        None => sealed(Html(html(brand, back.locale, after_page(back), ""))),
    }
}

fn sealed(answer: impl IntoResponse) -> Response {
    let mut response = answer.into_response();
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    crate::web::robots_header(headers, crate::web::UNSEARCHABLE);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn back(status: ReturnStatus, link: Option<&str>, locale: Locale) -> PaymentReturn {
        PaymentReturn {
            paid_for: PaidFor::Plan,
            status,
            link: link.map(str::to_string),
            locale,
        }
    }

    #[test]
    fn страница_после_оплаты_говорит_что_с_платежом() {
        for (status, title) in [
            (ReturnStatus::Success, "Оплата принята"),
            (ReturnStatus::Pending, "Платёж обрабатывается"),
            (ReturnStatus::Failed, "Оплата не прошла"),
        ] {
            let html = page("Мой VPN", &back(status, None, Locale::Ru));
            assert!(html.contains(&format!("<h1>{title}</h1>")), "{html}");
            assert!(html.contains("<html lang=\"ru\">"));
            assert!(html.contains("Мой VPN"));
            assert!(!html.contains("<a "));
            assert!(!html.contains("<script"));
        }
        let english = page("VPN", &back(ReturnStatus::Success, None, Locale::En));
        assert!(english.contains("<h1>Payment received</h1>"));
        assert!(english.contains("<html lang=\"en\">"));
    }

    #[test]
    fn после_пополнения_и_покупки_опций_страница_не_говорит_о_продлении() {
        for locale in [Locale::Ru, Locale::En] {
            for status in [ReturnStatus::Success, ReturnStatus::Pending] {
                let plan = after_page(&back(status, None, locale));
                assert_eq!(plan, page_words(status, locale));
                for paid_for in [PaidFor::TopUp, PaidFor::Items] {
                    let other = after_page(&PaymentReturn {
                        paid_for,
                        ..back(status, None, locale)
                    });
                    assert_eq!(other.0, plan.0);
                    assert_ne!(other.1, plan.1);
                    assert!(!other.1.contains("срок") && !other.1.contains("renew"));
                }
            }
        }
    }

    #[test]
    fn ссылка_и_название_не_ломают_страницу() {
        let html = page(
            "<b>VPN</b> \"1\"",
            &back(
                ReturnStatus::Success,
                Some("myapp://payment?status=success&order_id=1\"><script>"),
                Locale::Ru,
            ),
        );
        assert!(!html.contains("<script>"));
        assert!(!html.contains("<b>VPN"));
        assert!(html.contains(
            "href=\"myapp://payment?status=success&amp;order_id=1&quot;&gt;&lt;script&gt;\""
        ));
        assert!(html.contains("Вернуться в приложение"));
    }
}
