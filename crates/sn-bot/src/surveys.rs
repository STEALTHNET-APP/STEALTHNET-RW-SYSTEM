use crate::BotError;
use crate::handler::{Screen, Turn, id_arg};
use crate::session::Awaiting;
use crate::telegram::{Button, Keyboard};
use crate::text::escape;
use sn_domain::client::Client;
use sn_domain::lang;
use sn_modules::catalog::leaving::surveys::{
    self, Kind, Phrase, Said, Step, Target, phrase, question_html, rows, verb,
};

fn target(raw: &str) -> Option<Target> {
    let (kind, id) = raw.split_at_checked(1)?;
    let id = id_arg(id)?;
    match kind {
        "b" => Some(Target::Batch(id)),
        "i" => Some(Target::Invite(id)),
        "s" => Some(Target::Survey(id)),
        _ => None,
    }
}

fn step(raw: &str) -> Option<Step> {
    let mut parts = raw.splitn(3, ':');
    let what = parts.next()?;
    let question = parts.next().map(str::to_string);
    let option = parts.next().map(str::to_string);
    Some(match what {
        verb::LOOK => Step::Look,
        verb::PICK => Step::Pick {
            question: question?,
            option: option?,
        },
        verb::DONE => Step::Done {
            question: question?,
        },
        verb::SKIP => Step::Skip {
            question: question?,
        },
        verb::LATER => Step::Later,
        verb::NEVER => Step::Never,
        _ => return None,
    })
}

pub async fn pressed(turn: &mut Turn<'_>, client: &Client, rest: &str) -> Result<Screen, BotError> {
    let parsed = rest
        .split_once(':')
        .and_then(|(whose, tail)| Some((target(whose)?, step(tail)?)));
    let Some((target, step)) = parsed else {
        return Ok(said(Phrase::Over));
    };
    turn.session.survey = None;
    let ctx = turn.services().module_context();
    let said = surveys::act(&ctx, client.id, target, step).await?;
    Ok(screen(turn, said))
}

pub async fn entered(turn: &mut Turn<'_>, client: &Client, text: &str) -> Result<Screen, BotError> {
    let Some((invite, question)) = turn.session.survey.take() else {
        return Ok(said(Phrase::Over));
    };
    let ctx = turn.services().module_context();
    let step = Step::Answer {
        question,
        options: Vec::new(),
        words: Some(text.to_string()),
    };
    let said = surveys::act(&ctx, client.id, Target::Invite(invite), step).await?;
    Ok(screen(turn, said))
}

fn said(what: Phrase) -> Screen {
    Screen::notice(phrase(what, lang::current()))
}

fn screen(turn: &mut Turn<'_>, answer: Said) -> Screen {
    let card = match answer {
        Said::Over => return said(Phrase::Over),
        Said::Already => return said(Phrase::Already),
        Said::Declined => return said(Phrase::Declined),
        Said::OptedOut => return said(Phrase::OptedOut),
        Said::Thanks(text) => return Screen::notice(escape(&text)),
        Said::Ask(card) => card,
    };
    let locale = lang::current();
    if card.question.kind == Kind::Text {
        turn.session.wait_for(Awaiting::SurveyWords);
        turn.session.survey = Some((card.invite, card.question.key.clone()));
    }
    let buttons = rows(
        &card.question,
        locale,
        &format!("i{}", card.invite),
        card.number == 1,
        &card.chosen,
    );
    let keyboard = Keyboard::new().rows(
        buttons
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|(text, data)| Button::callback(text, data))
                    .collect()
            })
            .collect(),
    );
    Screen::new(question_html(&card.question, locale)).keyboard(keyboard)
}
