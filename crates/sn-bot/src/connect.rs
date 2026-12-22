use crate::BotError;
use crate::account::{self, not_found};
use crate::buy;
use crate::handler::{Screen, Turn, live, subscription_names};
use crate::telegram::{Button, Keyboard};
use crate::text;
use crate::ui::{self, Text};
use sn_domain::bot_connect::{self, Auto, Download, PHONES, Plan};
use sn_domain::bot_content::{Content, Section};
use sn_domain::bot_layout::{Screen as LayoutScreen, stack};
use sn_domain::client::Client;
use sn_domain::connect::{LINK_MAX, Platform};
use sn_domain::ids::SubscriptionId;
use sn_domain::lang;
use sn_services::bot_content::BotContent;
use sn_services::device_links::LinkSource;
use sn_services::{Actor, Services};
use sn_store::Db;

pub const OPEN: &str = "con";
pub const OTHERS: &str = "cono";
pub const MENU: &str = "conm";
pub const DEVICE: &str = "cond";
pub const DEVICE_OFF: &str = "condx";
const OTHERS_MAX: usize = 90;

struct Target {
    base: String,
    url: String,
    key: Option<String>,
    name: Option<String>,
}

pub fn entry(services: &Services, c: &BotContent, id: i64, url: &str) -> Option<Button> {
    if services.bot_connect().active().is_none() {
        return ui::link(c, "sub.btn.connect", &[], url);
    }
    let label = c.content.connect_entry()?;
    let button = Button::callback(label.text.clone(), format!("{OPEN}:{id}"));
    Some(ui::look(button, label))
}

#[derive(Default)]
pub(crate) struct Ready {
    pub button: Option<Button>,
    pub url: Option<String>,
}

pub(crate) async fn ready(
    services: &Services,
    c: &Content,
    client: &Client,
    params: &serde_json::Value,
    url_in_text: bool,
    app: Option<&str>,
) -> Ready {
    let Some(id) = params["subscription_id"].as_i64() else {
        return Ready::default();
    };
    if client.is_blocked() {
        return Ready::default();
    }
    let label = c.button("notify.btn.connect", &[]);
    let internal = services.bot_connect().active().is_some();
    let url = if url_in_text || (label.is_some() && !internal && app.is_none()) {
        match services
            .subscriptions()
            .view(SubscriptionId(id), Actor::Client(client.id), true)
            .await
        {
            Ok(view) if view.subscription.client_id == client.id => view
                .subscription_url
                .filter(|url| url.starts_with("https://") || url.starts_with("http://")),
            Ok(_) => None,
            Err(err) => {
                tracing::warn!(
                    subscription = id,
                    error = %err,
                    "ссылка подписки не получена, сообщение уйдёт без неё"
                );
                None
            }
        }
    } else {
        None
    };
    let button = label.and_then(|label| {
        let button = if let Some(app) = app {
            Button::web_app(label.text.clone(), format!("{app}/connect"))
        } else if internal {
            Button::callback(label.text.clone(), format!("{OPEN}:{id}"))
        } else {
            Button::url(label.text.clone(), url.clone()?)
        };
        Some(ui::look(button, label))
    });
    Ready { button, url }
}

async fn target(turn: &mut Turn<'_>, client: &Client, id: i64) -> Result<Option<Target>, BotError> {
    let services = turn.services().clone();
    let Some(base) = services.bot_connect().active() else {
        return Ok(None);
    };
    let sid = SubscriptionId(id);
    let view = match services
        .subscriptions()
        .view(sid, Actor::Client(client.id), true)
        .await
    {
        Ok(view) => view,
        Err(err) => {
            if !not_found(&err) {
                tracing::warn!(error = %err, "экран подключения не собран, показана подписка");
            }
            return Ok(None);
        }
    };
    let Some(url) = view.subscription_url.filter(|url| url.starts_with("http")) else {
        return Ok(None);
    };
    let mine = {
        let mut conn = services.store().conn().await?;
        conn.subscriptions().by_client(client.id).await?
    };
    let live: Vec<_> = mine.into_iter().filter(|s| s.ended_at.is_none()).collect();
    let name = if live.len() > 1 {
        let names = subscription_names(&services, &live).await;
        live.iter()
            .zip(names)
            .find(|(sub, _)| sub.id == sid)
            .map(|(_, name)| name)
    } else {
        None
    };
    Ok(Some(Target {
        base,
        key: view
            .subscription
            .remna
            .and_then(|link| link.short_uuid)
            .filter(|key| bot_connect::valid_key(key)),
        url,
        name,
    }))
}

fn auto_button(
    services: &Services,
    c: &BotContent,
    target: &Target,
    auto: &Auto<'_>,
) -> Option<Button> {
    let url = if auto.launches() {
        let key = target.key.as_deref()?;
        let place = bot_connect::launch_fragment(key, &auto.app.id, auto.platform);
        format!("{}/open-app#{place}", target.base)
    } else {
        let brand = services.settings().brand_name.clone();
        services
            .connect_apps()
            .fill_link(auto.link, &target.url, &brand)
    };
    if url.len() > LINK_MAX {
        return None;
    }
    ui::link(c, "connect.btn.auto", &[("app", Text(&auto.app.name))], url)
}

fn download_button(c: &BotContent, download: &Download<'_>) -> Option<Button> {
    let key = match download.platform {
        Platform::Ios => "connect.btn.ios",
        Platform::Android => "connect.btn.android",
        _ => "connect.btn.device",
    };
    ui::link(
        c,
        key,
        &[
            ("app", Text(&download.name(c.content.locale()))),
            ("platform", Text(download.platform.title())),
        ],
        download.button.url.clone(),
    )
}

pub async fn pick(turn: &mut Turn<'_>, client: &Client) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    let all = live(services.subscriptions().list_for_client(client.id).await?);
    if account::trial_preparing(&services, client, &all).await? {
        return account::subscriptions(turn, client).await;
    }
    let now = services.now();
    let usable: Vec<_> = all
        .into_iter()
        .filter(|subscription| text::usable(subscription, now))
        .collect();
    match usable.as_slice() {
        [] => buy::start(turn, client, "").await,
        [only] => screen(turn, client, only.id.0).await,
        many => {
            let content = services.bot_content_in(lang::current());
            Ok(account::choose(&services, &content, many, OPEN).await)
        }
    }
}

pub async fn screen(turn: &mut Turn<'_>, client: &Client, id: i64) -> Result<Screen, BotError> {
    let Some(target) = target(turn, client, id).await? else {
        return account::subscription(turn, client, id).await;
    };
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let apps = services.connect_apps().current();
    let plan = Plan::new(&apps, &c.content.config().connect);
    let mut present: Vec<(&str, Button)> = Vec::new();
    let mut add = |key: &'static str, button: Option<Button>| {
        present.extend(button.map(|button| (key, button)));
    };
    for auto in plan.autos(&PHONES) {
        add(
            "connect.btn.auto",
            auto_button(&services, c, &target, &auto),
        );
    }
    add(
        "connect.btn.copy",
        ui::copy(c, "connect.btn.copy", &target.url),
    );
    for download in plan.downloads(Platform::Ios) {
        add("connect.btn.ios", download_button(c, &download));
    }
    for download in plan.downloads(Platform::Android) {
        add("connect.btn.android", download_button(c, &download));
    }
    if plan.has_others() {
        add(
            "connect.btn.other",
            ui::button(c, "connect.btn.other", &[], format!("{OTHERS}:{id}")),
        );
    }
    add(
        "connect.btn.page",
        ui::link(c, "connect.btn.page", &[], target.url.clone()),
    );
    add("common.btn.menu", ui::menu(c));
    let auto = present.iter().any(|(key, _)| *key == "connect.btn.auto");
    present.extend(ui::links(c, LayoutScreen::Connect));
    let mut body = ui::text(
        c,
        if auto {
            "connect.title"
        } else {
            "connect.manual"
        },
        &[],
    );
    if let Some(name) = &target.name {
        let line = ui::text(c, "connect.name", &[("name", Text(name))]);
        if !line.is_empty() {
            body = format!("{body}\n{line}");
        }
    }
    Ok(Screen::new(body)
        .keyboard(Keyboard::new().rows(stack(&c.content.layout(LayoutScreen::Connect), present)))
        .section(Section::Connect))
}

pub async fn others(turn: &mut Turn<'_>, client: &Client, id: i64) -> Result<Screen, BotError> {
    let Some(target) = target(turn, client, id).await? else {
        return account::subscription(turn, client, id).await;
    };
    let services = turn.services().clone();
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let apps = services.connect_apps().current();
    let plan = Plan::new(&apps, &c.content.config().connect);
    let rows: Vec<Vec<Button>> = plan
        .autos(&bot_connect::OTHERS)
        .iter()
        .filter_map(|auto| auto_button(&services, c, &target, auto))
        .chain(bot_connect::OTHERS.iter().flat_map(|platform| {
            plan.downloads(*platform)
                .into_iter()
                .filter_map(|download| download_button(c, &download))
        }))
        .take(OTHERS_MAX)
        .map(|button| vec![button])
        .collect();
    if rows.is_empty() {
        return screen(turn, client, id).await;
    }
    Ok(Screen::new(ui::text(c, "connect.other", &[]))
        .keyboard(
            Keyboard::new()
                .rows(rows)
                .push(ui::back(c, format!("{OPEN}:{id}")))
                .push(ui::menu(c)),
        )
        .section(Section::Connect))
}

pub async fn device(turn: &mut Turn<'_>, client: &Client, id: i64) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    if !services.bot_connect().other_device() {
        return account::subscription(turn, client, id).await;
    }
    let sid = SubscriptionId(id);
    let view = match services
        .subscriptions()
        .view(sid, Actor::Client(client.id), true)
        .await
    {
        Ok(view) if text::usable(&view.subscription, services.now()) => view,
        Ok(_) => return account::subscription(turn, client, id).await,
        Err(err) => return Ok(Screen::notice(text::user_error(&err))),
    };
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let back = Keyboard::new().pair(ui::back(c, format!("sub:{id}")), ui::menu(c));
    let mirror = &view.subscription.mirror;
    if let (Some(count), Some(limit)) = (
        mirror.devices_count,
        mirror.hwid_limit.filter(|limit| *limit > 0),
    ) && count >= limit
    {
        let devices = ui::button(c, "sub.btn.devices", &[], format!("dev:{id}"));
        return Ok(Screen::new(ui::text(
            c,
            "other.full",
            &[
                ("count", Text(&count.to_string())),
                ("limit", Text(&limit.to_string())),
            ],
        ))
        .keyboard(
            Keyboard::new()
                .push(devices)
                .pair(ui::back(c, format!("sub:{id}")), ui::menu(c)),
        )
        .section(Section::Connect));
    }
    let link = match services
        .device_links()
        .issue_own(sid, client.id, LinkSource::Bot)
        .await
    {
        Ok(link) => link,
        Err(err) => return Ok(Screen::notice(text::user_error(&err)).keyboard(back)),
    };
    let Some(url) = link.url else {
        return account::subscription(turn, client, id).await;
    };
    let until = sn_services::renewal_rules::moment(
        link.expires_at,
        services.settings().remna_offset(),
        lang::current(),
    );
    let mut screen = Screen::new(ui::text(
        c,
        "other.title",
        &[("url", Text(&url)), ("date", Text(&until))],
    ))
    .keyboard(
        Keyboard::new()
            .push(ui::copy(c, "other.btn.copy", &url))
            .push(ui::button(
                c,
                "other.btn.revoke",
                &[],
                format!("{DEVICE_OFF}:{id}"),
            ))
            .pair(ui::back(c, format!("sub:{id}")), ui::menu(c)),
    )
    .section(Section::Connect);
    screen.photo = crate::qr::png(&url);
    Ok(screen)
}

pub async fn device_off(turn: &mut Turn<'_>, client: &Client, id: i64) -> Result<Screen, BotError> {
    let services = turn.services().clone();
    if let Err(err) = services
        .device_links()
        .revoke_own(SubscriptionId(id), client.id)
        .await
    {
        return Ok(Screen::notice(text::user_error(&err)));
    }
    let content = services.bot_content_in(lang::current());
    let c = &*content;
    let again = services
        .bot_connect()
        .other_device()
        .then(|| ui::button(c, "other.btn.new", &[], format!("{DEVICE}:{id}")))
        .flatten();
    Ok(Screen::new(ui::text(c, "other.revoked", &[]))
        .keyboard(
            Keyboard::new()
                .push(again)
                .pair(ui::back(c, format!("sub:{id}")), ui::menu(c)),
        )
        .section(Section::Connect))
}
