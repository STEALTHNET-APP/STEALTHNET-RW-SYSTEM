use crate::BotError;
use crate::handler::{BotCtx, Screen, Turn, support_link, user_locale};
use crate::telegram::{BotUser, Keyboard, strip_tags};
use crate::text::money_exact;
use crate::ui::{self, Text};
use sn_domain::access::ClientChannel;
use sn_domain::bot_content::Section;
use sn_domain::client::{Client, IdentityKind};
use sn_domain::money::Money;
use sn_services::bot_content::BotContent;
use sn_services::channel::{Freshness, Gate};
use sn_services::channel_bonus::Claim;
use sn_store::Db;

pub const CHECK: &str = "chan:check";
pub const BONUS: &str = "chan:bonus";

pub fn screen(ctx: &BotCtx, content: &BotContent, gate: &Gate, bonus: Option<Money>) -> Screen {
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
    let text = match bonus {
        Some(bonus) => ui::text(
            content,
            "channel.gate_bonus",
            &[
                ("channel", Text(&gate.name)),
                ("bonus", Text(&money_exact(bonus))),
            ],
        ),
        None => ui::text(content, "channel.gate", &[("channel", Text(&gate.name))]),
    };
    Screen::new(text)
        .keyboard(keyboard)
        .section(Section::Channel)
}

pub fn suggestion(content: &BotContent, gate: &Gate, bonus: Option<Money>) -> Screen {
    let subscribe = ui::link(content, "channel.btn.subscribe", &[], gate.url.clone());
    let Some(bonus) = bonus else {
        return Screen::new(ui::text(
            content,
            "channel.suggest",
            &[("channel", Text(&gate.name))],
        ))
        .keyboard(Keyboard::new().push(subscribe))
        .section(Section::Channel);
    };
    let amount = money_exact(bonus);
    Screen::new(ui::text(
        content,
        "channel.suggest_bonus",
        &[("channel", Text(&gate.name)), ("bonus", Text(&amount))],
    ))
    .keyboard(Keyboard::new().push(subscribe).push(ui::button(
        content,
        "channel.btn.bonus",
        &[("bonus", Text(&amount))],
        BONUS,
    )))
    .section(Section::Channel)
}

pub fn done(content: &BotContent, name: &str, bonus: Money) -> Screen {
    Screen::new(ui::text(
        content,
        "channel.bonus_done",
        &[
            ("channel", Text(name)),
            ("bonus", Text(&money_exact(bonus))),
        ],
    ))
    .keyboard(Keyboard::new().push(ui::button(content, "notify.btn.balance", &[], "bal")))
    .section(Section::Channel)
}

async fn pending(turn: &Turn<'_>, client: &Client) -> Option<Money> {
    match turn
        .services()
        .channel_bonus()
        .pending(client.id, turn.user.id)
        .await
    {
        Ok(bonus) => bonus,
        Err(err) => {
            tracing::warn!(error = %err, "бонус за подписку на канал не проверен");
            None
        }
    }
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
    let bonus = pending(turn, client).await;
    Ok(Some(screen(turn.ctx, &turn.content(), &gate, bonus)))
}

pub async fn reminder(turn: &Turn<'_>, client: &Client) -> Option<Screen> {
    match turn.services().channel().reminder(turn.user.id).await {
        Ok(Some(gate)) => {
            let bonus = pending(turn, client).await;
            Some(suggestion(&turn.content(), &gate, bonus))
        }
        Ok(None) => None,
        Err(err) => {
            tracing::warn!(error = %err, "напоминание о канале не проверено");
            None
        }
    }
}

pub async fn welcome(turn: &Turn<'_>, client: &Client) -> Option<Screen> {
    match turn
        .services()
        .channel_bonus()
        .welcome(client.id, turn.user.id, ClientChannel::Bot)
        .await
    {
        Ok(Some(bonus)) => {
            let name = turn.services().settings().bot_channel.name();
            Some(done(&turn.content(), &name, bonus))
        }
        Ok(None) => None,
        Err(err) => {
            tracing::warn!(error = %err, "бонус за подписку на канал не начислен");
            None
        }
    }
}

pub async fn claimed(turn: &Turn<'_>, client: &Client) -> Result<Option<Screen>, BotError> {
    let amount = turn.services().channel_bonus().received(client.id).await?;
    let name = turn.services().settings().bot_channel.name();
    Ok(amount.map(|bonus| done(&turn.content(), &name, bonus)))
}

pub async fn bonus_alert(ctx: &BotCtx, user: &BotUser) -> Result<Option<String>, BotError> {
    let services = &ctx.services;
    let client = {
        let mut conn = services.store().conn().await?;
        conn.clients()
            .find_by_identity(IdentityKind::Telegram, &user.id.to_string())
            .await?
    };
    let Some(client) = client else {
        return Ok(None);
    };
    let bonus = services.channel_bonus();
    let claim = match bonus.claim(client.id, user.id, ClientChannel::Bot).await {
        Ok(claim) => claim,
        Err(err) => {
            tracing::warn!(error = %err, "бонус за подписку на канал не начислен");
            Claim::Unknown
        }
    };
    let content = services.bot_content_in(user_locale(services, user).await?);
    let text = match claim {
        Claim::Granted { .. } => return Ok(None),
        Claim::Outside => {
            let amount = bonus
                .current()
                .map(|(amount, _)| money_exact(amount))
                .unwrap_or_default();
            ui::text(
                &content,
                "channel.bonus_not_yet",
                &[("bonus", Text(&amount))],
            )
        }
        Claim::Unknown => ui::text(&content, "channel.bonus_unknown", &[]),
        Claim::Received => ui::text(&content, "channel.bonus_taken", &[]),
        Claim::Unavailable => ui::text(&content, "channel.bonus_off", &[]),
    };
    Ok(Some(strip_tags(&text)))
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
