use crate::BotError;
use crate::handler::{Screen, Turn, support_buttons};
use crate::session::Awaiting;
use crate::telegram::{Button, Keyboard};
use crate::ui;
use sn_domain::client::Client;
use sn_domain::lang;
use sn_modules::catalog::leaving::{self, Said, Then};

pub async fn pressed(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    let Some((broadcast, key)) = rest
        .split_once(':')
        .and_then(|(id, key)| Some((crate::handler::id_arg(id)?, key)))
    else {
        return Ok(over());
    };
    let ctx = turn.services().module_context();
    let said = leaving::press(&ctx, client.id, broadcast, key).await?;
    if matches!(
        said,
        Said::Reply {
            then: Then::Words,
            ..
        }
    ) {
        turn.session.wait_for(Awaiting::LeavingWords);
        turn.session.leaving = Some(broadcast);
    }
    Ok(screen(turn, said, broadcast))
}

pub async fn skipped(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    finish(turn, client, crate::handler::id_arg(rest), None).await
}

pub async fn entered(turn: &mut Turn<'_>, client: &Client, text: &str) -> Result<Screen, BotError> {
    let broadcast = turn.session.leaving;
    finish(turn, client, broadcast, Some(text)).await
}

async fn finish(
    turn: &mut Turn<'_>,
    client: &Client,
    broadcast: Option<i64>,
    text: Option<&str>,
) -> Result<Screen, BotError> {
    turn.session.leaving = None;
    let Some(broadcast) = broadcast else {
        return Ok(over());
    };
    let ctx = turn.services().module_context();
    let said = leaving::words(&ctx, client.id, broadcast, text).await?;
    Ok(screen(turn, said, broadcast))
}

fn over() -> Screen {
    Screen::notice(leaving::over(lang::current()))
}

fn screen(turn: &Turn<'_>, said: Said, broadcast: i64) -> Screen {
    let content = turn.content();
    let c = &*content;
    match said {
        Said::Over => over(),
        Said::Thanks(html) => Screen::notice(html),
        Said::Reply {
            html,
            then,
            subscription,
        } => {
            let keyboard = match then {
                Then::Thanks => return Screen::notice(html),
                Then::Renew => Keyboard::new().push(ui::button(
                    c,
                    "menu.btn.extend",
                    &[],
                    format!("buy:{}", subscription.0),
                )),
                Then::Support => support_buttons(turn.ctx),
                Then::Words => {
                    return Screen::new(html).keyboard(Keyboard::new().push(Some(
                        Button::callback(
                            leaving::skip(lang::current()),
                            format!("{}:{broadcast}", leaving::SKIP),
                        ),
                    )));
                }
            };
            Screen::new(html).keyboard(keyboard).with_menu()
        }
    }
}
