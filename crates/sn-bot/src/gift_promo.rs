use crate::BotError;
use crate::handler::{Screen, Turn};
use crate::session::Awaiting;
use crate::telegram::{Button, Keyboard};
use crate::text;
use crate::ui::{self, Html, Lines, Text};
use sn_domain::bot_content::Section;
use sn_domain::client::Client;
use sn_domain::lang;
use sn_domain::module::ModuleId;
use sn_domain::pricing::{Quote, QuoteLineKind};
use sn_modules::catalog::gifts;
use sn_modules::catalog::promo::{self, PromoCode, PromoError, Purpose};
use sn_services::bot_content::BotContent;
use sn_services::checkout::ItemQuoteView;

pub const PAY: &str = "gyp";
pub const ASK: &str = "gpc";
pub const REMOVE: &str = "gpx";

pub fn saved(turn: &mut Turn<'_>, code: PromoCode) -> Screen {
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let own = code.scope.for_own();
    let mut lines = Lines::new();
    lines.add(ui::text(
        c,
        if own {
            "promo.saved_all"
        } else {
            "promo.saved_gift"
        },
        &[("code", Text(&code.shown_label()))],
    ));
    if let Some(until) = code.valid_until {
        let last = until - chrono::Duration::seconds(1);
        lines.add(ui::text(
            c,
            "promo.saved_until",
            &[(
                "date",
                Text(&text::date(last, services.settings().remna_offset())),
            )],
        ));
    }
    if code.others_only {
        lines.add(ui::text(c, "gift.others_only", &[]));
    }
    let mut keyboard = Keyboard::new();
    if services.modules().is_enabled(ModuleId::Gifts) {
        keyboard = keyboard.push(ui::button(
            c,
            "promo.btn.gift",
            &[],
            format!("x:{}", gifts::BOT_ENTRY),
        ));
    }
    if own {
        turn.session.promo = Some(code.code.clone());
        keyboard = keyboard.push(ui::button(c, "promo.btn.choose_tariff", &[], "buy"));
    }
    turn.session.gift_promo = Some(code.code);
    Screen::new(lines.text())
        .keyboard(keyboard.push(ui::menu(c)))
        .section(Section::Promo)
}

pub fn ask(turn: &mut Turn<'_>, pick: &str) -> Screen {
    turn.session.wait_for(Awaiting::PromoForGift);
    turn.session.gift_pick = Some(pick.to_string());
    let content = turn.content();
    Screen::new(ui::text(&content, "buy.ask_promo", &[]))
        .keyboard(Keyboard::new().push(ui::cancel(&content, format!("gp:{pick}"))))
        .section(Section::Gifts)
}

pub async fn entered(turn: &mut Turn<'_>, client: &Client, raw: &str) -> Result<Screen, BotError> {
    let Some(pick) = turn.session.gift_pick.take() else {
        return crate::gifts::tariffs(turn, client).await;
    };
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let Some(request) = crate::gifts::picked(&pick) else {
        return crate::gifts::tariffs(turn, client).await;
    };
    let checked = promo::check(
        &services.module_context(),
        client.id,
        raw,
        Purpose::Gift {
            tariff: request.tariff_id,
            currency: services.settings().currency,
        },
    )
    .await;
    match checked {
        Ok(code) => {
            turn.session.gift_promo = Some(code.code);
            crate::gifts::summary(turn, client, &pick).await
        }
        Err(PromoError::Rejected(rejection)) => Ok(Screen::new(rejection.message())
            .keyboard(
                Keyboard::new()
                    .push(ui::button(
                        c,
                        "buy.btn.promo_other",
                        &[],
                        format!("{ASK}:{pick}"),
                    ))
                    .push(ui::button(c, "buy.btn.no_promo", &[], format!("gp:{pick}"))),
            )
            .section(Section::Gifts)),
        Err(PromoError::Grant(refusal)) => Ok(Screen::notice(refusal.message)),
        Err(PromoError::Module(err)) => Ok(Screen::notice(text::user_error(&err.into()))),
    }
}

pub fn quote_text(c: &BotContent, quote: &Quote, traffic: &str, stars: &str) -> Option<String> {
    let label = quote.lines.first()?.shown_label();
    let cut = quote.lines.iter().find(|line| {
        matches!(
            line.kind,
            QuoteLineKind::Adjustment { .. } | QuoteLineKind::Promotion { .. }
        )
    })?;
    Some(ui::text(
        c,
        "gift.quote_promo",
        &[
            ("label", Text(&label)),
            ("traffic", Text(traffic)),
            ("full", Text(&text::money_exact(quote.subtotal))),
            ("discount", Text(&cut.shown_label())),
            ("amount", Text(&text::money_signed(cut.amount))),
            ("total", Text(&text::money_exact(quote.total))),
            ("stars", Html(stars)),
        ],
    ))
}

pub fn notes(c: &BotContent, view: &ItemQuoteView, lines: &mut Lines) {
    if view.others_only {
        lines.add(ui::text(c, "gift.others_only", &[]));
    }
    let Some(promotion) = &view.promotion else {
        return;
    };
    let key = if promotion.code_skipped {
        "buy.promo_beaten"
    } else {
        "buy.promotion_beaten"
    };
    lines.add(ui::text(c, key, &[("promotion", Text(&promotion.name))]));
}

pub async fn button(
    turn: &Turn<'_>,
    c: &BotContent,
    pick: &str,
) -> Result<Option<Button>, BotError> {
    let services = turn.services();
    if turn.session.gift_promo.is_some() {
        return Ok(ui::button(
            c,
            "buy.btn.promo_remove",
            &[],
            format!("{REMOVE}:{pick}"),
        ));
    }
    if !services.modules().is_enabled(ModuleId::Promo) {
        return Ok(None);
    }
    let mut conn = services.store().conn().await?;
    if !promo::gifts_accept_codes(&mut conn, services.now()).await? {
        return Ok(None);
    }
    Ok(ui::button(c, "buy.btn.promo", &[], format!("{ASK}:{pick}")))
}
