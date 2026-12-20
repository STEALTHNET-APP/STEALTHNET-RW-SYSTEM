use crate::handler::{all_ids, base_names, held_ids, numbered_name, subscription_number};
use crate::telegram::Keyboard;
use crate::text;
use crate::ui::{self, Text};
use sn_domain::bot_content::{TEXT_MAX, markup_plain, visible_len};
use sn_domain::format::NBSP;
use sn_domain::lang;
use sn_domain::subscription::Subscription;
use sn_services::Services;
use sn_services::bot_content::BotContent;

fn icon(name: &str) -> &str {
    let name = name.trim_start();
    let end = name
        .find(|c: char| {
            !matches!(c,
                '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '∞' | '\u{fe0f}' | '\u{200d}'
            )
        })
        .unwrap_or(name.len());
    &name[..end]
}

fn usage(used: &str, limit: &str) -> String {
    let used = match (used.rsplit_once(NBSP), limit.rsplit_once(NBSP)) {
        (Some((amount, unit)), Some((_, other))) if unit == other => amount,
        _ => used,
    };
    format!(" | {used}/{limit}")
}

pub(crate) async fn picker(
    services: &Services,
    c: &BotContent,
    many: &[Subscription],
    open: &str,
    message: Option<&mut String>,
) -> Keyboard {
    let dated = if message.is_some() {
        "sub.btn.item"
    } else {
        "sub.btn.item_open"
    };
    let summary =
        message.filter(|_| open == "sub" && !c.content.template("sub.list_item").trim().is_empty());
    buttons(
        services,
        c,
        many,
        open,
        (dated, "sub.btn.item_open"),
        summary,
    )
    .await
}

pub(crate) async fn renewal(
    services: &Services,
    c: &BotContent,
    many: &[Subscription],
    open: &str,
) -> Keyboard {
    buttons(
        services,
        c,
        many,
        open,
        ("buy.btn.extend_item", "buy.btn.extend_item_open"),
        None,
    )
    .await
}

async fn buttons(
    services: &Services,
    c: &BotContent,
    many: &[Subscription],
    open: &str,
    (dated_key, open_key): (&str, &str),
    mut summary: Option<&mut String>,
) -> Keyboard {
    let offset = services.settings().remna_offset();
    let now = services.now();
    let bases = base_names(services, many).await;
    let held = all_ids(many, &held_ids(services, many).await);
    let mut keyboard = Keyboard::new();
    let mut room = summary
        .as_ref()
        .map_or(0, |s| TEXT_MAX.saturating_sub(visible_len(s)));
    for (sub, plan) in many.iter().zip(bases) {
        let number = subscription_number(&held, sub.id);
        let index = number.to_string();
        let name = numbered_name(&plan, number, held.len());
        let expiry = sub.mirror.expire_at;
        let date = expiry
            .map(|at| text::day_month(at, offset))
            .unwrap_or_default();
        let full = expiry
            .map(|at| at.with_timezone(&offset).format("%d.%m.%Y").to_string())
            .unwrap_or_default();
        let left = expiry.map(|at| text::days_left(at, now));
        let days = left.map(|n| n.to_string()).unwrap_or_default();
        let key = if expiry.is_some_and(|at| at <= now) {
            "status.expired"
        } else {
            text::status_key(sub, now)
        };
        let active = matches!(key, "status.active" | "status.trial");
        let status = markup_plain(&ui::text(c, key, &[]));
        let emoji = if active { "✅" } else { "❌" };
        let remaining = if let Some(n) = left.filter(|_| active) {
            match c.content.locale() {
                sn_domain::client::Locale::Ru => format!("{days} дн."),
                sn_domain::client::Locale::En => text::days(n),
            }
        } else {
            status.clone()
        };
        let validity = if active && expiry.is_some() {
            format!("{remaining} {} {full}", lang::pick("до", "until"))
        } else {
            format!("{emoji} {status}")
        };
        let used_bytes = sub.mirror.traffic_used_bytes.unwrap_or(0);
        let limit_bytes = sub.mirror.traffic_limit_bytes.filter(|l| *l > 0);
        let used = text::traffic(used_bytes);
        let limit = limit_bytes.map(text::traffic).unwrap_or_default();
        let available = limit_bytes
            .map(|l| text::traffic(l.saturating_sub(used_bytes)))
            .unwrap_or_default();
        let traffic = if active && limit_bytes.is_some() {
            usage(&used, &limit)
        } else {
            String::new()
        };
        let vars = [
            ("tariff", Text(&name)),
            ("plan", Text(&plan)),
            ("icon", Text(icon(&plan))),
            ("sub_index", Text(&index)),
            ("status", Text(&status)),
            ("status_emoji", Text(emoji)),
            ("mark", Text(if active { "🟢" } else { "🔴" })),
            ("date", Text(&date)),
            ("date_full", Text(&full)),
            ("days_left", Text(&days)),
            ("remaining", Text(&remaining)),
            ("validity", Text(&validity)),
            ("used", Text(&used)),
            ("limit", Text(&limit)),
            ("available", Text(&available)),
            ("usage", Text(&traffic)),
        ];
        if let Some(body) = summary.as_deref_mut() {
            let row = ui::text(c, "sub.list_item", &vars);
            let size = visible_len(&row) + 1;
            if size > room {
                if room >= 2 {
                    body.push_str("\n…");
                }
                summary = None;
            } else if !row.trim().is_empty() {
                body.push('\n');
                body.push_str(&row);
                room -= size;
            }
        }
        let key = if expiry.is_some() {
            dated_key
        } else {
            open_key
        };
        keyboard = keyboard.push(ui::button(c, key, &vars, format!("{open}:{}", sub.id)));
    }
    keyboard
}
