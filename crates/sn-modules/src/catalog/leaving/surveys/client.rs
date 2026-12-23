use super::{Card, Kind, Said, Step, Target, WORDS_MAX, act, open_due, store};
use crate::catalog::broadcast::client_locale;
use crate::catalog::web::{Customer, WebError};
use crate::context::ModuleContext;
use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sn_domain::client::Locale;
use sn_domain::ids::ClientId;

pub fn routes(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/survey", get(state))
        .route("/survey/shown", post(shown))
        .route("/survey/answer", post(answer))
        .route("/survey/later", post(later))
        .route("/survey/never", post(never))
        .with_state(ctx)
}

#[derive(Serialize)]
struct OptionView {
    key: String,
    title: String,
}

#[derive(Serialize)]
struct CardView {
    invite: i64,
    number: usize,
    total: usize,
    question: String,
    kind: Kind,
    text: String,
    note: String,
    options: Vec<OptionView>,
    row: bool,
    required: bool,
    words_max: usize,
}

impl CardView {
    fn new(card: Card, locale: Locale) -> Self {
        let question = card.question;
        CardView {
            invite: card.invite,
            number: card.number,
            total: card.total,
            kind: question.kind,
            text: question.text.of(locale).to_string(),
            note: question.note.of(locale).to_string(),
            row: question.row(locale),
            required: question.required,
            words_max: WORDS_MAX,
            options: question
                .options
                .iter()
                .map(|o| OptionView {
                    key: o.key.clone(),
                    title: o.title.of(locale).to_string(),
                })
                .collect(),
            question: question.key,
        }
    }
}

#[derive(Serialize, Default)]
struct SurveyView {
    card: Option<CardView>,
    thanks: Option<String>,
    already: bool,
}

async fn view(
    ctx: &ModuleContext,
    client: ClientId,
    said: Said,
) -> Result<Json<SurveyView>, WebError> {
    let mut out = SurveyView::default();
    match said {
        Said::Ask(card) => {
            let mut conn = ctx.store.conn().await?;
            let locale = client_locale(&mut conn, client).await?;
            out.card = Some(CardView::new(*card, locale));
        }
        Said::Thanks(text) => out.thanks = Some(text),
        Said::Already => out.already = true,
        Said::Over | Said::Declined | Said::OptedOut => {}
    }
    Ok(Json(out))
}

#[derive(Deserialize, Default)]
struct StateQuery {
    survey: Option<i64>,
}

async fn state(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Query(query): Query<StateQuery>,
) -> Result<Json<SurveyView>, WebError> {
    if customer.require_full().is_err() {
        return Ok(Json(SurveyView::default()));
    }
    let client = customer.0.client_id;
    if let Some(survey) = query.survey {
        let said = act(&ctx, client, Target::Survey(survey), Step::Look).await?;
        return view(&ctx, client, said).await;
    }
    let mut tx = ctx.store.begin().await?;
    if store::has_due(&mut tx, client).await? && store::try_hold(&mut tx).await? {
        open_due(&mut tx, Some(client)).await?;
    }
    let pending = store::pending(&mut tx, client).await?;
    let card = match pending {
        Some(invite) => store::invite(&mut tx, client, Target::Invite(invite)).await?,
        None => None,
    };
    let Some(invite) = card else {
        tx.commit().await?;
        return Ok(Json(SurveyView::default()));
    };
    let given = store::answered(&mut tx, invite.id).await?;
    tx.commit().await?;
    let total = invite.body.questions.len();
    let next = invite
        .body
        .questions
        .into_iter()
        .enumerate()
        .find(|(_, q)| !given.contains(&q.key));
    match next {
        Some((index, question)) => {
            let card = Card {
                invite: invite.id,
                number: index + 1,
                total,
                question,
                chosen: Vec::new(),
            };
            view(&ctx, client, Said::Ask(Box::new(card))).await
        }
        None => Ok(Json(SurveyView::default())),
    }
}

#[derive(Deserialize)]
struct InviteBody {
    invite: i64,
}

async fn shown(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<InviteBody>,
) -> Result<Json<SurveyView>, WebError> {
    customer.require_full()?;
    let client = customer.0.client_id;
    let mut tx = ctx.store.begin().await?;
    if let Some(invite) = store::invite(&mut tx, client, Target::Invite(body.invite)).await?
        && invite.state == "open"
    {
        store::shown(&mut tx, invite.id).await?;
    }
    tx.commit().await?;
    Ok(Json(SurveyView::default()))
}

#[derive(Deserialize)]
struct AnswerBody {
    invite: i64,
    question: String,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    words: Option<String>,
    #[serde(default)]
    skip: bool,
}

async fn answer(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<AnswerBody>,
) -> Result<Json<SurveyView>, WebError> {
    customer.require_full()?;
    let client = customer.0.client_id;
    let step = if body.skip {
        Step::Skip {
            question: body.question,
        }
    } else {
        Step::Answer {
            question: body.question,
            options: body.options,
            words: body.words,
        }
    };
    let said = act(&ctx, client, Target::Invite(body.invite), step).await?;
    view(&ctx, client, said).await
}

async fn later(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<InviteBody>,
) -> Result<Json<SurveyView>, WebError> {
    customer.require_full()?;
    let client = customer.0.client_id;
    let said = act(&ctx, client, Target::Invite(body.invite), Step::Later).await?;
    view(&ctx, client, said).await
}

async fn never(
    State(ctx): State<ModuleContext>,
    customer: Customer,
) -> Result<Json<SurveyView>, WebError> {
    customer.require_full()?;
    let client = customer.0.client_id;
    let said = act(&ctx, client, Target::Invite(0), Step::Never).await?;
    view(&ctx, client, said).await
}
