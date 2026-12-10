use super::sender::{chunks, discord_body, letter, slack_body, webhook_data};
use super::*;
use chrono::TimeZone;

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 9, hour, minute, 0).unwrap()
}

fn msk() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).unwrap()
}

#[test]
fn телеграмный_html_превращается_в_разметку_discord() {
    let html = "<b>Нода DE-1</b> не отвечает\nКлиент: <a href=\"https://t.me/stand_1\">stand_1</a>, <i>тариф *Про*</i>\n<blockquote>@everyone [ссылка](x)</blockquote><code>a`b</code>";
    let text = discord(html);
    assert!(
        text.starts_with("**Нода DE\\-1** не отвечает")
            || text.starts_with("**Нода DE-1** не отвечает")
    );
    assert!(text.contains("[stand\\_1](https://t.me/stand_1)"));
    assert!(text.contains("*тариф \\*Про\\**"));
    assert!(text.contains("> \\@everyone \\[ссылка\\]\\(x\\)"));
    assert!(text.contains("`aʼb`"));
}

#[test]
fn телеграмный_html_превращается_в_разметку_slack() {
    let html = "<b>Новая оплата</b> 500 &lt;RUB&gt; &amp; бонус\n<a href=\"https://panel.test/admin/money?a=1|2\">Открыть</a> <a href=\"tg://user?id=5\">Имя</a>";
    let text = slack(html);
    assert!(text.starts_with("*Новая оплата* 500 &lt;RUB&gt; &amp; бонус"));
    assert!(text.contains("<https://panel.test/admin/money?a=1%7C2|Открыть>"));
    assert!(text.ends_with(" Имя"));
}

#[test]
fn в_письме_только_безопасная_разметка() {
    let html = "<b>Вход</b> <a href=\"javascript:alert(1)\">x</a> <a href=\"https://a.test/?q=1&amp;b=&quot;2&quot;\">ok</a>\nстрока <script>alert(1)</script> &lt;img&gt;";
    let out = email(html);
    assert!(
        out.starts_with(
            "<b>Вход</b> x <a href=\"https://a.test/?q=1&amp;b=&quot;2&quot;\">ok</a><br>"
        ),
        "{out}"
    );
    assert!(!out.contains("<script"));
    assert!(out.contains("&lt;img&gt;"));
    assert_eq!(
        plain("<b>Вход</b>\n\n\n<a href=\"https://a.test\">тут</a>"),
        "Вход\n\nтут (https://a.test)"
    );
    assert_eq!(
        first_line("\n<b>  Нода DE-1 не отвечает </b>\nещё"),
        "Нода DE-1 не отвечает"
    );
}

#[test]
fn тихие_часы_через_полночь_и_внутри_суток() {
    let night = Quiet { from: 23, to: 8 };
    assert!(night.holds(23) && night.holds(0) && night.holds(7));
    assert!(!night.holds(8) && !night.holds(22));
    let lunch = Quiet { from: 13, to: 14 };
    assert!(lunch.holds(13) && !lunch.holds(14) && !lunch.holds(12));
    assert!(night.active_at(at(20, 30), msk()));
    assert!(!night.active_at(at(19, 59), msk()));
    assert_eq!(
        night.ends_after(at(20, 30), msk()),
        at(5, 0) + Duration::days(1)
    );
    assert_eq!(night.ends_after(at(2, 0), msk()), at(5, 0));
    assert!(Quiet { from: 5, to: 5 }.checked().is_err());
    assert!(Quiet { from: 24, to: 5 }.checked().is_err());
}

#[test]
fn адреса_discord_и_slack_проверяются_по_виду() {
    for ok in [
        "https://discord.com/api/webhooks/1234567890/AbC-_x",
        "https://discordapp.com/api/v10/webhooks/1/x?thread_id=5",
        "https://canary.discord.com/api/webhooks/1/x",
    ] {
        assert!(check_url(ChannelType::Discord, ok, false).is_ok(), "{ok}");
    }
    for bad in [
        "http://discord.com/api/webhooks/1/x",
        "https://discord.com.evil.test/api/webhooks/1/x",
        "https://discord.com/api/webhooks/abc/x",
        "https://discord.com:8443/api/webhooks/1/x",
        "https://user:pass@discord.com/api/webhooks/1/x",
        "https://hooks.slack.com/services/T1/B2/c3",
        "http://127.0.0.1:19453/api/webhooks/1/x",
        "discord.com/api/webhooks/1/x",
    ] {
        assert!(
            check_url(ChannelType::Discord, bad, false).is_err(),
            "{bad}"
        );
    }
    assert!(
        check_url(
            ChannelType::Slack,
            "https://hooks.slack.com/services/T1/B2/c3",
            false
        )
        .is_ok()
    );
    assert!(
        check_url(
            ChannelType::Slack,
            "https://hooks.slack.com/workflows/T1/A2/c3",
            false
        )
        .is_err()
    );
    assert!(
        check_url(
            ChannelType::Slack,
            "https://slack.com/services/T1/B2/c3",
            false
        )
        .is_err()
    );
    assert!(
        check_url(
            ChannelType::Discord,
            "http://127.0.0.1:19453/api/webhooks/1/x",
            true
        )
        .is_ok()
    );
    assert!(
        check_url(
            ChannelType::Discord,
            "http://10.0.0.5/api/webhooks/1/x",
            true
        )
        .is_err()
    );
    assert_eq!(
        url_hint("https://discord.com/api/webhooks/1234567890/secretTOKEN9f3k"),
        "discord.com/api/webhooks/…9f3k"
    );
    assert_eq!(
        url_hint("https://hooks.slack.com/services/T1/B2/xxk2Lp"),
        "hooks.slack.com/services/…k2Lp"
    );
}

#[test]
fn критичные_виды_и_группы() {
    assert!(critical(AlertKind::Nodes) && critical(AlertKind::Security));
    assert!(!critical(AlertKind::Sales) && !critical(AlertKind::Backups));
    assert_eq!(group_of(AlertKind::Domains), "Инфраструктура");
    assert_eq!(group_of(AlertKind::ServerPayments), "Инфраструктура");
    assert_eq!(group_of(AlertKind::SupportLate), "Клиенты");
    assert_eq!(group_of(AlertKind::Automations), "Клиенты");
    assert_eq!(group_of(AlertKind::Antishare), "Клиенты");
    assert!(!critical(AlertKind::Antishare));
    assert_eq!(group_of(AlertKind::Reports), "Отчёты");
    assert!(!critical(AlertKind::Reports));
    let kinds = ordered(AlertKind::ALL.to_vec());
    assert_eq!(kinds.len(), AlertKind::ALL.len());
    assert_eq!(kinds[0].kind, AlertKind::Sales);
    let grouped: Vec<&KindChoice> = kinds.iter().filter(|k| k.group != OTHER_GROUP).collect();
    assert_eq!(grouped.last().unwrap().kind, AlertKind::Reports);
    assert!(
        kinds
            .iter()
            .skip(grouped.len())
            .all(|k| k.group == OTHER_GROUP)
    );
    let mut seen: Vec<&str> = kinds
        .iter()
        .map(|k| k.group)
        .filter(|g| *g != OTHER_GROUP)
        .collect();
    seen.dedup();
    assert_eq!(
        seen,
        vec![
            "Деньги",
            "Клиенты",
            "Инфраструктура",
            "Безопасность",
            "Отчёты"
        ]
    );
    let some = ordered(vec![
        AlertKind::Security,
        AlertKind::Nodes,
        AlertKind::Sales,
    ]);
    let order: Vec<AlertKind> = some.iter().map(|k| k.kind).collect();
    assert_eq!(
        order,
        vec![AlertKind::Sales, AlertKind::Nodes, AlertKind::Security]
    );
    assert!(
        kinds
            .iter()
            .any(|k| k.kind == AlertKind::Nodes && k.critical)
    );
}

fn item(n: usize, text: &str) -> Item {
    Item {
        kind: Some(if n.is_multiple_of(2) {
            AlertKind::Nodes
        } else {
            AlertKind::Sales
        }),
        title: format!("Вид {n}"),
        html: text.to_string(),
        link: Some(format!("https://panel.test/admin/x{n}")),
        at: at(10, 0),
    }
}

#[test]
fn пачки_для_каждого_вида_канала() {
    let items: Vec<Item> = (0..25).map(|n| item(n, "коротко")).collect();
    assert_eq!(
        chunks(ChannelType::Discord, &items),
        vec![0..10, 10..20, 20..25]
    );
    assert_eq!(
        chunks(ChannelType::Slack, &items),
        vec![0..10, 10..20, 20..25]
    );
    assert_eq!(chunks(ChannelType::Email, &items), vec![0..25]);
    assert_eq!(
        chunks(ChannelType::Webhook, &items[..3]),
        vec![0..1, 1..2, 2..3]
    );
    let long: Vec<Item> = (0..4).map(|n| item(n, &"а".repeat(3000))).collect();
    assert_eq!(
        chunks(ChannelType::Discord, &long),
        vec![0..1, 1..2, 2..3, 3..4]
    );
}

#[test]
fn отчёт_на_почту_уходит_отдельным_письмом() {
    let mut items: Vec<Item> = (0..5).map(|n| item(n, "коротко")).collect();
    items[2].kind = Some(AlertKind::Reports);
    assert_eq!(chunks(ChannelType::Email, &items), vec![0..2, 2..3, 3..5]);
    items[0].kind = Some(AlertKind::Reports);
    assert_eq!(
        chunks(ChannelType::Email, &items),
        vec![0..1, 1..2, 2..3, 3..5]
    );
    assert_eq!(chunks(ChannelType::Slack, &items), vec![0..5]);
}

#[test]
fn тела_сообщений_discord_slack_почты_и_вебхука() {
    let items = vec![
        item(0, "<b>Нода DE-1</b> не отвечает"),
        item(1, "Оплата 500 ₽"),
    ];
    let discord = discord_body(&items);
    assert_eq!(discord["embeds"].as_array().unwrap().len(), 2);
    assert_eq!(discord["embeds"][0]["url"], "https://panel.test/admin/x0");
    assert_ne!(discord["embeds"][0]["color"], discord["embeds"][1]["color"]);
    assert_eq!(discord["allowed_mentions"]["parse"], serde_json::json!([]));
    let slack = slack_body(&items);
    assert_eq!(slack["text"], "Уведомления панели: 2");
    assert_eq!(
        slack["blocks"][0]["text"]["text"],
        "*Вид 0*\n*Нода DE-1* не отвечает"
    );
    let one = letter("ops@example.com", "Дежурные", &items[..1]);
    assert_eq!(one.subject, "Нода DE-1 не отвечает");
    assert!(
        one.html
            .contains("<a href=\"https://panel.test/admin/x0\">Открыть в панели</a>")
    );
    assert!(one.text.contains("Канал «Дежурные»"));
    assert_eq!(
        letter("ops@example.com", "Дежурные", &items).subject,
        "Уведомления панели: 2"
    );
    let data = webhook_data(&items[0]);
    assert_eq!(data["kind"], "nodes");
    assert_eq!(data["critical"], true);
    assert_eq!(data["text"], "Нода DE-1 не отвечает");
}
