use crate::BotError;
use crate::account;
use crate::handler::{
    Picture, Screen, Turn, callback, has_balance, live, main_menu, menu_data, trial_available,
    trials_left,
};
use crate::session::Origin;
use crate::telegram::{Button, Keyboard};
use crate::ui;
use sn_domain::bot_content::Section;
use sn_domain::bot_screens::{self as screens, Press, Rendered, Standard, Target, Values};
use sn_domain::client::{Client, Locale};
use sn_domain::lang;
use sn_domain::subscription::Subscription;
use sn_services::Services;
use sn_services::bot_layout::Install;
use sn_services::bot_screens::{Published, base_facts, standard_facts};
use std::collections::BTreeMap;

const DEVICES: &str = "dev";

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
        Some(Press::Standard { key, .. }) => key == screens::SUPPORT_KEY,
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
        (Some(Press::Standard { rev, key, trail }), published) => {
            let back = published
                .filter(|p| p.rev == rev)
                .and_then(|p| back_to(&p, &trail));
            standard(turn, client, data, key, back).await
        }
        _ => Ok(stale(turn)),
    }
}

fn back_to(published: &Published, trail: &[String]) -> Option<String> {
    let (screen, before) = trail.split_last()?;
    published.schema.screen(screen)?;
    Some(screens::open_data(published.rev, screen, before))
}

async fn standard(
    turn: &mut Turn<'_>,
    client: &Client,
    pressed: &str,
    key: &str,
    back: Option<String>,
) -> Result<Screen, BotError> {
    let origin = |root: String, list: Option<String>| {
        back.map(|back| Origin {
            root,
            back,
            list,
            message: turn.target.message_id,
        })
    };
    if key != screens::DEVICES_KEY {
        let Some(data) = menu_data(key) else {
            return main_menu(turn.ctx, client).await;
        };
        turn.session.origin = origin(data.clone(), None);
        return callback(turn, client, &data).await;
    }
    let services = turn.services().clone();
    let list: Vec<Subscription> = live(services.subscriptions().list_for_client(client.id).await?)
        .into_iter()
        .filter(|s| s.remna.is_some())
        .collect();
    match list.as_slice() {
        [] => main_menu(turn.ctx, client).await,
        [only] => {
            turn.session.origin = origin(DEVICES.into(), None);
            callback(turn, client, &format!("{DEVICES}:{}", only.id)).await
        }
        many => {
            turn.session.origin = origin(DEVICES.into(), Some(pressed.to_string()));
            turn.session.awaiting = None;
            turn.data = Some(DEVICES.into());
            let content = services.bot_content_in(lang::current());
            Ok(account::choose(&services, &content, many, DEVICES).await)
        }
    }
}

fn origin_alive(turn: &Turn<'_>, origin: &Origin) -> bool {
    let Some(published) = turn.services().screens_live() else {
        return false;
    };
    matches!(
        screens::parse(&origin.back),
        Some(Press::Open { rev, screen, .. })
            if rev == published.rev && published.schema.screen(&screen).is_some()
    )
}

pub fn returning(turn: &mut Turn<'_>, screen: Screen, typed: bool) -> Screen {
    let Some(origin) = turn.session.origin.take() else {
        return screen;
    };
    let same = turn.data.is_some()
        && turn.target.message_id.is_some()
        && turn.target.message_id == origin.message;
    if !(typed || same) || screen.section == Some(Section::Menu) || !origin_alive(turn, &origin) {
        return screen;
    }
    let content = turn.services().bot_content_in(lang::current());
    let data = turn.data.as_deref().filter(|_| !typed).unwrap_or_default();
    let back = ui::back(&content, origin.back.clone());
    let screen = with_return(screen, &origin, data, back, &|| {
        (ui::menu(&content), ui::cancel(&content, "m"))
    });
    turn.session.origin = Some(origin);
    screen
}

fn with_return(
    mut screen: Screen,
    origin: &Origin,
    data: &str,
    back: Option<Button>,
    labels: &dyn Fn() -> (Option<Button>, Option<Button>),
) -> Screen {
    let Some(back) = back else {
        return screen;
    };
    let (menu, cancel) = labels();
    let named = |button: &Button, like: &Option<Button>| {
        like.as_ref().is_some_and(|like| like.text == button.text)
    };
    let nested = origin.root == DEVICES && data.starts_with("dev:");
    let at_root = data == origin.root || nested;
    let up = match &origin.list {
        Some(list) if nested => Button {
            callback_data: Some(list.clone()),
            ..back.clone()
        },
        _ => back.clone(),
    };
    let mut found = false;
    let mut home = screen.menu;
    for button in screen.keyboard.inline_keyboard.iter_mut().flatten() {
        let Some(target) = button.callback_data.as_deref() else {
            continue;
        };
        let backward = button.text == back.text;
        let cancelling = named(button, &cancel);
        if target == "m" && !backward && !cancelling {
            home = true;
        } else if target == "m" {
            *button = back.clone();
            found = true;
        } else if at_root && backward {
            *button = up.clone();
            found = true;
        } else if backward || cancelling || (!at_root && target == origin.root) {
            found = true;
        }
    }
    let rows = &mut screen.keyboard.inline_keyboard;
    if found {
        if !home
            && let (Some(menu), Some(row)) = (menu, rows.last_mut())
            && row.len() == 1
            && row[0].callback_data == back.callback_data
        {
            row.push(menu);
        }
        return screen;
    }
    if screen.menu {
        screen.menu = false;
        screen.keyboard = screen.keyboard.pair(Some(up), menu);
        return screen;
    }
    match rows.last_mut() {
        Some(row) if row.len() == 1 && row[0].callback_data.as_deref() == Some("m") => {
            row.insert(0, up);
        }
        _ if home || at_root => rows.push(vec![up]),
        _ => {}
    }
    screen
}

async fn standard_buttons(
    services: &Services,
    client: &Client,
    locale: Locale,
    list: &[Subscription],
) -> Result<BTreeMap<&'static str, Standard>, BotError> {
    let install = Install::load(services).await;
    let subscribed = !list.is_empty();
    let (trial_left, _) = trials_left(services, client, subscribed).await?;
    let money = !install.balance && has_balance(services, client).await?;
    let menu = install.menu(subscribed, trial_left, money);
    let devices = list.iter().any(|s| s.remna.is_some());
    Ok(standard_facts(services, locale, &install, &menu, devices))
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
                if needs.standard {
                    match standard_buttons(&services, client, content.locale(), &list).await {
                        Ok(all) => facts.standard = Some(all),
                        Err(err) => {
                            tracing::warn!(error = %err, "штатные кнопки своего экрана не проверены");
                        }
                    }
                }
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
                        Target::WebApp(url) => Button::web_app(b.text, url),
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
