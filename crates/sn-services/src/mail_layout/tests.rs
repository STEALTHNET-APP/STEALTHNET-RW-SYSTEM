use super::*;
use sn_domain::mail_layout::{ButtonColor, Corners};

#[test]
fn пример_рассылки_собирается_в_оформлении_с_отпиской() {
    let (subject, body, buttons) = broadcast_sample(Locale::Ru, "https://vpn.example.com");
    assert_eq!(subject, "Новые серверы в Нидерландах");
    assert_eq!(buttons[0].1, "https://vpn.example.com/cabinet/pay");
    let mut look = Look::plain("STEALTHNET", Some("https://vpn.example.com"));
    look.layout = MailLayout {
        button: ButtonColor::Custom,
        button_color: Some("#0f766e".into()),
        corners: Corners::Square,
        ..MailLayout::default()
    };
    let unsubscribe = unsubscribe_url(
        &MailSite::new("https://vpn.example.com", "STEALTHNET"),
        PREVIEW_TOKEN,
    );
    let page = Page {
        subject: &subject,
        body: &body,
        image: None,
        buttons: &buttons,
        unsubscribe: Some(&unsubscribe),
    };
    let html = look.html(Locale::Ru, &page);
    assert!(html.contains("bgcolor=\"#0f766e\""));
    assert!(html.contains(">Продлить подписку</a>"));
    assert!(html.contains("href=\"https://vpn.example.com\" class=\"sn-link\""));
    assert!(html.contains(
        "href=\"https://vpn.example.com/api/public/m/broadcast/unsubscribe/00000000-0000-0000-0000-000000000000\""
    ));
    let text = look.text(Locale::Ru, &page);
    assert!(text.contains("Подробности — на сайте (https://vpn.example.com)."));
    let (subject, _, buttons) = broadcast_sample(Locale::En, "https://vpn.example.com");
    assert_eq!(subject, "New servers in the Netherlands");
    assert_eq!(buttons[1].0, "Open account");
}
