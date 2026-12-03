use crate::BotError;
use crate::handler::{BotCtx, Screen, Turn, support_link, user_locale};
use crate::telegram::{BotUser, Keyboard, strip_tags};
use crate::ui::{self, Text};
use sn_domain::bot_content::Section;
use sn_domain::client::{Client, IdentityKind};
use sn_services::bot_content::BotContent;
use sn_services::channel::{Freshness, Gate};
use sn_store::Db;

pub const CHECK: &str = "chan:check";

pub fn screen(ctx: &BotCtx, content: &BotContent, gate: &Gate) -> Screen {
    let settings = ctx.services.settings();
    let link = support_link(&settings);
    let support = match link {
        Some(url) if !settings.support_tickets() => {
            ui::link(content, "channel.btn.support", &[], url)
        }
        _ => ui::button(content, "channel.btn.support", &[], "sup"),
    };
    let keyboard = Keyboard::new()
        .push(ui::link(
            content,
            "channel.btn.subscribe",
            &[],
            gate.url.clone(),
        ))
        .push(ui::button(content, "channel.btn.check", &[], CHECK))
        .push(support);
    Screen::new(ui::text(
        content,
        "channel.gate",
        &[("channel", Text(&gate.name))],
    ))
    .keyboard(keyboard)
    .section(Section::Channel)
}

pub fn suggestion(content: &BotContent, gate: &Gate) -> Screen {
    Screen::new(ui::text(
        content,
        "channel.suggest",
        &[("channel", Text(&gate.name))],
    ))
    .keyboard(Keyboard::new().push(ui::link(
        content,
        "channel.btn.subscribe",
        &[],
        gate.url.clone(),
    )))
    .section(Section::Channel)
}

pub async fn gate(turn: &mut Turn<'_>, client: &Client) -> Result<Option<Screen>, BotError> {
    let found = turn
        .services()
        .channel()
        .gate(client.id, turn.user.id, Freshness::Cached)
        .await;
    let gate = match found {
        Ok(Some(gate)) => gate,
        Ok(None) => return Ok(None),
        Err(err) => {
            tracing::warn!(error = %err, "подписка на канал не проверена, клиент пропущен");
            return Ok(None);
        }
    };
    turn.session.awaiting = None;
    Ok(Some(screen(turn.ctx, &turn.content(), &gate)))
}

pub async fn reminder(turn: &Turn<'_>) -> Option<Screen> {
    match turn.services().channel().reminder(turn.user.id).await {
        Ok(Some(gate)) => Some(suggestion(&turn.content(), &gate)),
        Ok(None) => None,
        Err(err) => {
            tracing::warn!(error = %err, "напоминание о канале не проверено");
            None
        }
    }
}

pub async fn not_yet(ctx: &BotCtx, user: &BotUser) -> Result<Option<String>, BotError> {
    let services = &ctx.services;
    if !services.settings().bot_channel.required() {
        return Ok(None);
    }
    let client = {
        let mut conn = services.store().conn().await?;
        conn.clients()
            .find_by_identity(IdentityKind::Telegram, &user.id.to_string())
            .await?
    };
    let Some(client) = client else {
        return Ok(None);
    };
    let outside = match services
        .channel()
        .gate(client.id, user.id, Freshness::Fresh)
        .await
    {
        Ok(gate) => gate.is_some(),
        Err(err) => {
            tracing::warn!(error = %err, "подписка на канал не проверена, клиент пропущен");
            false
        }
    };
    if !outside {
        return Ok(None);
    }
    let content = services.bot_content_in(user_locale(services, user).await?);
    Ok(Some(strip_tags(&ui::text(
        &content,
        "channel.not_yet",
        &[],
    ))))
}
