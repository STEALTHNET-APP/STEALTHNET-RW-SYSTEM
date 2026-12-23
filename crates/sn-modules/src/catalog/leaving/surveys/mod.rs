pub mod body;
pub mod client;
pub mod report;
mod routes;
pub mod store;

pub use body::{Body, Kind, Occasion, Question};
pub use routes::admin;
pub use store::Target;

use crate::catalog::{broadcast, db_now};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::sender::OutButton;
use chrono::Duration;
use sn_domain::bot_content::escape;
use sn_domain::client::Locale;
use sn_domain::ids::{ClientId, SubscriptionId, TicketId};
use sn_domain::jobs::JobPayload;
use sn_domain::module::ModuleId;
use sn_store::{Db, StoreResult};
use std::collections::{HashMap, HashSet};
use store::Opened;

pub const PRESS: &str = "sv";
pub const TASK: &str = "surveys";
pub const EVERY_SECS: u64 = 60;
pub const WORDS_MAX: usize = 1000;
const TICKET_MINUTES: i64 = 10;
const PORTION: i64 = 500;

pub mod verb {
    pub const LOOK: &str = "g";
    pub const PICK: &str = "a";
    pub const DONE: &str = "d";
    pub const SKIP: &str = "s";
    pub const LATER: &str = "n";
    pub const NEVER: &str = "x";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phrase {
    Over,
    Already,
    Declined,
    OptedOut,
    Later,
    Never,
    Skip,
    Done,
    Reply,
    Several,
    Write,
}

pub const fn phrase(phrase: Phrase, locale: Locale) -> &'static str {
    match (phrase, locale) {
        (Phrase::Over, Locale::Ru) => "Опрос закончен.",
        (Phrase::Over, Locale::En) => "The survey is over.",
        (Phrase::Already, Locale::Ru) => "Ваши ответы уже записаны, спасибо.",
        (Phrase::Already, Locale::En) => "We already have your answers, thank you.",
        (Phrase::Declined, Locale::Ru) => "Хорошо, этот опрос больше не пришлём.",
        (Phrase::Declined, Locale::En) => "All right, we will not send this survey again.",
        (Phrase::OptedOut, Locale::Ru) => "Больше не будем присылать опросы.",
        (Phrase::OptedOut, Locale::En) => "We will not send you surveys anymore.",
        (Phrase::Later, Locale::Ru) => "Не сейчас",
        (Phrase::Later, Locale::En) => "Not now",
        (Phrase::Never, Locale::Ru) => "Больше не присылать опросы",
        (Phrase::Never, Locale::En) => "Stop sending surveys",
        (Phrase::Skip, Locale::Ru) => "Пропустить",
        (Phrase::Skip, Locale::En) => "Skip",
        (Phrase::Done, Locale::Ru) => "Готово",
        (Phrase::Done, Locale::En) => "Done",
        (Phrase::Reply, Locale::Ru) => "Ответить",
        (Phrase::Reply, Locale::En) => "Answer",
        (Phrase::Several, Locale::Ru) => "Можно выбрать несколько.",
        (Phrase::Several, Locale::En) => "You can choose several.",
        (Phrase::Write, Locale::Ru) => "Напишите одним сообщением.",
        (Phrase::Write, Locale::En) => "Please write it in one message.",
    }
}

pub fn question_html(question: &Question, locale: Locale) -> String {
    let mut html = format!("<b>{}</b>", escape(question.text.of(locale)));
    let note = question.note.of(locale);
    if !note.is_empty() {
        html.push('\n');
        html.push_str(&escape(note));
    }
    let hint = match question.kind {
        Kind::Single => None,
        Kind::Multi => Some(Phrase::Several),
        Kind::Text => Some(Phrase::Write),
    };
    if let Some(hint) = hint {
        html.push('\n');
        html.push_str(phrase(hint, locale));
    }
    html
}

fn press(whose: &str, tail: &str) -> String {
    format!("{PRESS}:{whose}:{tail}")
}

pub fn rows(
    question: &Question,
    locale: Locale,
    whose: &str,
    first: bool,
    chosen: &[String],
) -> Vec<Vec<(String, String)>> {
    let key = &question.key;
    let options = question.options.iter().map(|option| {
        let title = option.title.of(locale);
        let text = if chosen.contains(&option.key) {
            format!("✓ {title}")
        } else {
            title.to_string()
        };
        let data = press(whose, &format!("{}:{key}:{}", verb::PICK, option.key));
        (text, data)
    });
    let mut rows: Vec<Vec<(String, String)>> = if question.row(locale) {
        vec![options.collect()]
    } else {
        options.map(|button| vec![button]).collect()
    };
    let mut push = |what: Phrase, tail: String| {
        rows.push(vec![(
            phrase(what, locale).to_string(),
            press(whose, &tail),
        )]);
    };
    if question.kind == Kind::Multi {
        push(Phrase::Done, format!("{}:{key}", verb::DONE));
    }
    if first {
        push(Phrase::Later, verb::LATER.into());
        push(Phrase::Never, verb::NEVER.into());
    } else if !question.required {
        push(Phrase::Skip, format!("{}:{key}", verb::SKIP));
    }
    rows
}

pub async fn letter_buttons(db: &mut impl Db, batch: i64) -> StoreResult<Vec<OutButton>> {
    let Some((body, locale)) = store::batch_body(db, batch).await? else {
        return Ok(Vec::new());
    };
    let Some(question) = body.questions.first() else {
        return Ok(Vec::new());
    };
    let whose = format!("b{batch}");
    let mut all = rows(question, locale, &whose, true, &[]);
    if question.kind == Kind::Text {
        all.insert(
            0,
            vec![(
                phrase(Phrase::Reply, locale).to_string(),
                press(&whose, verb::LOOK),
            )],
        );
    }
    Ok(all
        .into_iter()
        .flat_map(|row| {
            row.into_iter()
                .enumerate()
                .map(|(index, (text, data))| OutButton {
                    text,
                    url: None,
                    callback: Some(data),
                    section: None,
                    style: None,
                    emoji_id: None,
                    beside: index > 0,
                })
        })
        .collect())
}

fn job() -> JobPayload {
    JobPayload::ModuleTask {
        module: ModuleId::Leaving,
        task: TASK.to_string(),
        payload: serde_json::Value::Null,
    }
}

pub async fn after_ticket(
    db: &mut impl Db,
    client: ClientId,
    ticket: TicketId,
) -> StoreResult<bool> {
    store::note(
        db,
        client,
        Occasion::TicketClosed,
        &format!("t:{}", ticket.0),
        Duration::minutes(TICKET_MINUTES),
    )
    .await
}

pub async fn after_renewal_off(
    db: &mut impl Db,
    client: ClientId,
    subscription: SubscriptionId,
) -> StoreResult<bool> {
    let day = db_now(db).await?.date_naive();
    let case = format!("r:{}:{day}", subscription.0);
    now(db, client, Occasion::RenewalOff, &case).await
}

pub async fn after_leaving(
    db: &mut impl Db,
    client: ClientId,
    broadcast: i64,
) -> StoreResult<bool> {
    now(db, client, Occasion::Leaving, &format!("l:{broadcast}")).await
}

async fn now(
    db: &mut impl Db,
    client: ClientId,
    occasion: Occasion,
    case: &str,
) -> StoreResult<bool> {
    let noted = store::note(db, client, occasion, case, Duration::zero()).await?;
    if noted {
        db.jobs().enqueue(&job(), None).await?;
    }
    Ok(noted)
}

pub async fn open_due(
    db: &mut impl Db,
    client: Option<ClientId>,
) -> StoreResult<(Vec<Opened>, usize)> {
    let found = store::due(db, client, PORTION).await?;
    let total = found.len();
    let mut taken: HashSet<i64> = HashSet::new();
    let (opened, skipped): (Vec<Opened>, Vec<Opened>) = found
        .into_iter()
        .partition(|p| p.ok && taken.insert(p.client_id));
    if !skipped.is_empty() {
        let ids: Vec<i64> = skipped.iter().map(|p| p.id).collect();
        store::skip(db, &ids).await?;
    }
    if !opened.is_empty() {
        store::open(db, &opened).await?;
    }
    Ok((opened, total))
}

async fn send(
    ctx: &ModuleContext,
    db: &mut impl Db,
    opened: Vec<Opened>,
) -> Result<usize, ModuleError> {
    let at = db_now(db).await?;
    let day = at
        .with_timezone(&ctx.core.core_settings().remna_offset())
        .date_naive();
    let mut groups: HashMap<(i64, String), Vec<Opened>> = HashMap::new();
    for person in opened.into_iter().filter(|p| p.chat.is_some()) {
        groups
            .entry((person.survey_id, person.locale.clone()))
            .or_default()
            .push(person);
    }
    let mut queued = 0;
    for ((survey, locale), people) in groups {
        let locale = Locale::parse(&locale).unwrap_or_default();
        let view = store::get(db, survey).await?;
        let (Some(first), Some(question)) = (people.first(), view.body.questions.first()) else {
            continue;
        };
        let batch = store::batch(
            db,
            &store::BatchKey {
                survey,
                version: first.version,
                day,
                locale,
                since: first.since,
                text: &question_html(question, locale),
            },
        )
        .await?;
        let ids: Vec<i64> = people.iter().map(|p| p.id).collect();
        store::tie(db, batch, &ids).await?;
        let rows: Vec<(ClientId, i64)> = people
            .iter()
            .filter_map(|p| Some((ClientId(p.client_id), p.chat?)))
            .collect();
        if broadcast::queue_bot(db, batch, &rows).await? > 0 {
            broadcast::open_batch(db, batch, at).await?;
        }
        queued += rows.len();
    }
    Ok(queued)
}

pub async fn run(ctx: &ModuleContext) -> Result<usize, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Leaving) {
        return Ok(0);
    }
    let mut opened_total = 0;
    loop {
        let mut tx = ctx.store.begin().await?;
        if !store::try_hold(&mut tx).await? {
            return Ok(opened_total);
        }
        store::drop_stale(&mut tx).await?;
        store::expire(&mut tx).await?;
        store::note_purchases(&mut tx).await?;
        let (opened, seen) = open_due(&mut tx, None).await?;
        opened_total += opened.len();
        if ctx.core.module_enabled(ModuleId::Broadcast) {
            send(ctx, &mut tx, opened).await?;
        }
        tx.commit().await?;
        if (seen as i64) < PORTION {
            return Ok(opened_total);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Look,
    Pick {
        question: String,
        option: String,
    },
    Done {
        question: String,
    },
    Answer {
        question: String,
        options: Vec<String>,
        words: Option<String>,
    },
    Skip {
        question: String,
    },
    Later,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub invite: i64,
    pub number: usize,
    pub total: usize,
    pub question: Question,
    pub chosen: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Over,
    Already,
    Declined,
    OptedOut,
    Thanks(String),
    Ask(Box<Card>),
}

fn answer_of(
    question: &Question,
    options: Vec<String>,
    words: Option<String>,
) -> Option<(Vec<String>, Option<String>)> {
    match question.kind {
        Kind::Text => {
            let words: String = words?.trim().chars().take(WORDS_MAX).collect();
            (!words.is_empty()).then_some((Vec::new(), Some(words)))
        }
        Kind::Single | Kind::Multi => {
            let picked: Vec<String> = question
                .options
                .iter()
                .filter(|o| options.contains(&o.key))
                .map(|o| o.key.clone())
                .collect();
            let fits = match question.kind {
                Kind::Single => picked.len() == 1,
                _ => !picked.is_empty(),
            };
            fits.then_some((picked, None))
        }
    }
}

pub async fn act(
    ctx: &ModuleContext,
    client: ClientId,
    target: Target,
    step: Step,
) -> Result<Said, ModuleError> {
    if !ctx.core.module_enabled(ModuleId::Leaving) {
        return Ok(Said::Over);
    }
    let mut tx = ctx.store.begin().await?;
    let locale = broadcast::client_locale(&mut tx, client).await?;
    if step == Step::Never {
        store::opt_out(&mut tx, client).await?;
        tx.commit().await?;
        return Ok(Said::OptedOut);
    }
    let mut found = store::invite(&mut tx, client, target).await?;
    if let Target::Survey(survey) = target
        && found
            .as_ref()
            .is_none_or(|i| i.state == "expired" || (i.state == "open" && !i.fresh))
        && store::come(&mut tx, client, survey).await?
    {
        found = store::invite(&mut tx, client, target).await?;
    }
    let Some(invite) = found.filter(|invite| invite.live) else {
        return Ok(Said::Over);
    };
    match invite.state.as_str() {
        "done" => return Ok(Said::Already),
        "open" | "declined" if invite.fresh => {}
        _ => return Ok(Said::Over),
    }
    store::shown(&mut tx, invite.id).await?;
    if step == Step::Later {
        store::finish(&mut tx, invite.id, "declined").await?;
        tx.commit().await?;
        return Ok(Said::Declined);
    }
    if invite.state == "declined" {
        store::finish(&mut tx, invite.id, "open").await?;
    }
    let mut given: HashSet<String> = store::answered(&mut tx, invite.id)
        .await?
        .into_iter()
        .collect();
    let mut chosen = invite.draft.clone();
    let current = invite
        .body
        .questions
        .iter()
        .find(|q| !given.contains(&q.key));
    if let Some(question) = current {
        let answer = match step {
            Step::Pick {
                question: key,
                option,
            } if key == question.key => {
                if question.kind == Kind::Multi {
                    if question.options.iter().any(|o| o.key == option) {
                        if let Some(at) = chosen.iter().position(|c| *c == option) {
                            chosen.remove(at);
                        } else {
                            chosen.push(option);
                        }
                        store::set_draft(&mut tx, invite.id, &chosen).await?;
                    }
                    None
                } else {
                    answer_of(question, vec![option], None)
                }
            }
            Step::Done { question: key } if key == question.key => {
                answer_of(question, chosen.clone(), None)
            }
            Step::Answer {
                question: key,
                options,
                words,
            } if key == question.key => answer_of(question, options, words),
            Step::Skip { question: key } if key == question.key && !question.required => {
                Some((Vec::new(), None))
            }
            _ => None,
        };
        if let Some((options, words)) = answer {
            store::answer(
                &mut tx,
                invite.id,
                &question.key,
                &options,
                words.as_deref(),
            )
            .await?;
            given.insert(question.key.clone());
            chosen.clear();
        }
    }
    let next = invite
        .body
        .questions
        .iter()
        .enumerate()
        .find(|(_, q)| !given.contains(&q.key));
    let said = match next {
        Some((index, question)) => Said::Ask(Box::new(Card {
            invite: invite.id,
            number: index + 1,
            total: invite.body.questions.len(),
            question: question.clone(),
            chosen,
        })),
        None => {
            store::finish(&mut tx, invite.id, "done").await?;
            Said::Thanks(invite.body.thanks.of(locale).to_string())
        }
    };
    tx.commit().await?;
    Ok(said)
}
