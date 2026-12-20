use crate::BotError;
use crate::handler::{Picture, Screen, Turn, callback, live, main_menu, trial_available};
use crate::telegram::{Button, Keyboard};
use crate::ui;
use sn_domain::bot_screens::{self as screens, Press, Rendered, Target, Values};
use sn_domain::client::Client;
use sn_domain::lang;
use sn_services::Services;
use sn_services::bot_screens::{Published, base_facts};

pub fn support_bound(services: &Services) -> bool {
    services
        .screens_live()
        .is_some_and(|p| p.support().is_some())
}

pub fn for_help(services: &Services, data: &str) -> bool {
    match screens::parse(data) {
        Some(Press::Support) => true,
        Some(Press::Open { screen, .. }) => services
            .screens_live()
            .is_some_and(|p| p.help.contains(&screen)),
        Some(Press::Direct(_) | Press::Broken) | None => false,
    }
}

pub async fn support_command(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    turn.session.awaiting = None;
    let published = turn.services().screens_live();
    match published {
        Some(published) if published.support().is_some() => {
            let root = published.support().unwrap_or_default().to_string();
            open(turn, client, &published, &root, &[]).await
        }
        _ => main_menu(turn.ctx, client).await,
    }
}

pub async fn press(turn: &mut Turn<'_>, client: &Client, data: &str) -> Result<Screen, BotError> {
    let published = turn.services().screens_live();
    match (screens::parse(data), published) {
        (Some(Press::Direct(target)), Some(published)) => match published.resolve(&target) {
            Some(screen) => open(turn, client, &published, &screen.id, &[]).await,
            None => Ok(stale(turn)),
        },
        (Some(Press::Support), Some(published)) if published.support().is_some() => {
            let root = published.support().unwrap_or_default().to_string();
            open(turn, client, &published, &root, &[]).await
        }
        (Some(Press::Support), _) => callback(turn, client, "sup").await,
        (Some(Press::Open { rev, screen, back }), Some(published))
            if rev == published.rev && published.schema.screen(&screen).is_some() =>
        {
            open(turn, client, &published, &screen, &back).await
        }
        _ => Ok(stale(turn)),
    }
}

fn stale(turn: &Turn<'_>) -> Screen {
    let content = turn.content();
    Screen::new(ui::text(&content, "screens.stale", &[])).with_menu()
}

async fn open(
    turn: &mut Turn<'_>,
    client: &Client,
    published: &Published,
    id: &str,
    back: &[String],
) -> Result<Screen, BotError> {
    let Some(screen) = published.schema.screen(id) else {
        return Ok(stale(turn));
    };
    let services = turn.services().clone();
    let locale = lang::current();
    let content = services.bot_content_in(locale);
    let needs = screens::needs(screen);
    let mut facts = base_facts(&services, content.locale());
    let mut values = Values {
        telegram_id: turn.user.id,
        username: turn.user.username.clone(),
        active: None,
        visible: None,
        unavailable: ui::text(&content, "screens.unavailable", &[]),
    };
    if needs.counts || needs.subscriptions {
        match services.subscriptions().list_for_client(client.id).await {
            Ok(views) => {
                let now = services.now();
                let list = live(views);
                let active = list
                    .iter()
                    .filter(|s| screens::counts_as_active(s, client.is_blocked(), now))
                    .count();
                values.visible = Some(list.len());
                values.active = Some(active);
                facts.subscribed = Some(!list.is_empty());
                facts.active = Some(active > 0);
                if needs.trial {
                    let trial = services.settings().trial.clone();
                    let hidden = !list.is_empty() && !trial.after_subscription();
                    facts.trial = if hidden || !trial.is_offered() {
                        Some(false)
                    } else {
                        match trial_available(&services, client).await {
                            Ok(left) => Some(left),
                            Err(err) => {
                                tracing::debug!(error = %err, "не узнали, доступен ли пробный период");
                                None
                            }
                        }
                    };
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "подписки клиента не прочитаны для своего экрана");
            }
        }
    }
    let rendered = screens::render(
        &published.schema,
        published.rev,
        screen,
        back,
        content.locale(),
        &facts,
        &values,
    );
    Ok(shown(rendered))
}

fn shown(rendered: Rendered) -> Screen {
    let rows: Vec<Vec<Button>> = rendered
        .rows
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|b| {
                    let button = match b.target {
                        Target::Callback(data) => Button::callback(b.text, data),
                        Target::Url(url) => Button::url(b.text, url),
                    };
                    button.look(b.emoji_id, b.style.map(|s| s.as_str()))
                })
                .collect()
        })
        .collect();
    let mut screen = Screen::new(rendered.text).keyboard(Keyboard::new().rows(rows));
    screen.picture = match rendered.image {
        Some(slot) => Picture::Slot(slot),
        None => Picture::Off,
    };
    screen
}
