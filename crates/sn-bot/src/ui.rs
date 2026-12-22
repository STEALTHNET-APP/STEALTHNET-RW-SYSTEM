use crate::telegram::{Button, Keyboard, WebApp};
use sn_domain::bot_layout::Screen as LayoutScreen;
use sn_modules::catalog::{gifts, options, promo, referral};
use sn_services::bot_content::BotContent;
use sn_services::bot_layout::Install;

use sn_domain::bot_content::ButtonText;
pub use sn_domain::bot_content::Value;
pub use sn_domain::bot_content::Value::{Html, Text};
use std::collections::HashSet;

pub type Vars<'a, 'b> = &'a [(&'a str, Value<'b>)];

pub fn text(content: &BotContent, key: &str, vars: Vars<'_, '_>) -> String {
    content.content.text(key, vars)
}

pub fn label(content: &BotContent, key: &str, vars: Vars<'_, '_>) -> String {
    content.content.label(key, vars)
}

pub fn button(
    content: &BotContent,
    key: &str,
    vars: Vars<'_, '_>,
    data: impl Into<String>,
) -> Option<Button> {
    let label = content.content.button(key, vars)?;
    Some(Button::callback(label.text, data).look(label.emoji_id, label.style.map(|s| s.as_str())))
}

pub fn link(
    content: &BotContent,
    key: &str,
    vars: Vars<'_, '_>,
    url: impl Into<String>,
) -> Option<Button> {
    let label = content.content.button(key, vars)?;
    Some(Button::url(label.text, url).look(label.emoji_id, label.style.map(|s| s.as_str())))
}

pub fn look(button: Button, label: ButtonText) -> Button {
    button.look(label.emoji_id, label.style.map(|s| s.as_str()))
}

pub fn copy(content: &BotContent, key: &str, value: &str) -> Option<Button> {
    if value.is_empty() || value.chars().count() > crate::telegram::COPY_TEXT_MAX {
        return None;
    }
    let label = content.content.button(key, &[])?;
    Some(Button::copy(label.text, value).look(label.emoji_id, label.style.map(|s| s.as_str())))
}

pub fn web_app(content: &BotContent, key: &str, url: impl Into<String>) -> Option<Button> {
    let label = content.content.button(key, &[])?;
    Some(Button::web_app(label.text, url).look(label.emoji_id, label.style.map(|s| s.as_str())))
}

pub fn links(content: &BotContent, screen: LayoutScreen) -> Vec<(&str, Button)> {
    links_with_screens(content, screen, None)
}

pub fn links_with_screens<'a>(
    content: &'a BotContent,
    screen: LayoutScreen,
    live: Option<&sn_services::bot_screens::Published>,
) -> Vec<(&'a str, Button)> {
    let locale = content.content.locale();
    content
        .content
        .links(screen)
        .filter(|link| !link.hidden)
        .filter_map(|link| {
            let button = match &link.open_screen {
                Some(target) => {
                    live?.resolve(target)?;
                    Button::callback(link.label(locale), target.as_str())
                }
                None => Button::url(link.label(locale), &link.url),
            };
            Some((
                link.key.as_str(),
                button.look(None, link.style.map(|s| s.as_str())),
            ))
        })
        .collect()
}

pub fn menu(content: &BotContent) -> Option<Button> {
    button(content, "common.btn.menu", &[], "m")
}

pub fn back(content: &BotContent, data: impl Into<String>) -> Option<Button> {
    button(content, "common.btn.back", &[], data)
}

pub fn cancel(content: &BotContent, data: impl Into<String>) -> Option<Button> {
    button(content, "common.btn.cancel", &[], data)
}

pub fn section_key(data: &str) -> Option<&'static str> {
    Some(match data {
        "subs" => "menu.btn.subscription",
        "bal" => "menu.btn.balance",
        "buy" | crate::buy::RENEW => "menu.btn.extend",
        "sup" => "menu.btn.support",
        "gl" => "menu.btn.gifts",
        crate::email::CALLBACK => "menu.btn.email",
        _ => match data.strip_prefix("x:")? {
            promo::BOT_ENTRY => "menu.btn.promo",
            options::BOT_ENTRY => "menu.btn.options",
            gifts::BOT_ENTRY => "menu.btn.gifts",
            referral::BOT_ENTRY => "menu.btn.referral",
            _ => return None,
        },
    })
}

pub fn in_app(links: &Install, keyboard: Keyboard) -> Keyboard {
    Keyboard {
        inline_keyboard: keyboard
            .inline_keyboard
            .into_iter()
            .map(|row| row.into_iter().map(|b| opened_in_app(links, b)).collect())
            .collect(),
    }
}

fn opened_in_app(links: &Install, button: Button) -> Button {
    let url = button
        .callback_data
        .as_deref()
        .and_then(section_key)
        .and_then(|key| links.section_url(key));
    at(button, url)
}

fn at(button: Button, url: Option<String>) -> Button {
    match url {
        Some(url) => Button {
            callback_data: None,
            web_app: Some(WebApp { url }),
            ..button
        },
        None => button,
    }
}

pub fn app_only(links: &Install) -> Option<&str> {
    links.miniapp.as_deref().filter(|_| links.web)
}

fn notice_path(links: &Install, data: &str) -> Option<String> {
    if data == "m" {
        return Some(String::new());
    }
    match data.split_once(':')? {
        ("sup", id) if id.parse::<u64>().is_ok_and(|id| id > 0) => links
            .app_section("menu.btn.support")
            .map(|section| format!("{}/{id}", section.path)),
        ("opt", rest) if links.options && rest.ends_with(":t") => links
            .app_section("menu.btn.options")
            .map(|section| format!("{}?kind=traffic", section.path)),
        _ => None,
    }
}

pub fn notice_in_app(links: &Install, keyboard: Keyboard) -> Keyboard {
    let Some(app) = app_only(links) else {
        return keyboard;
    };
    let mut seen = HashSet::new();
    keyboard
        .inline_keyboard
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|button| {
                    let path = button
                        .callback_data
                        .as_deref()
                        .and_then(|data| notice_path(links, data));
                    at(button, path.map(|path| format!("{app}{path}")))
                })
                .filter(|button| {
                    button
                        .web_app
                        .as_ref()
                        .is_none_or(|opened| seen.insert(opened.url.clone()))
                })
                .collect()
        })
        .fold(Keyboard::new(), Keyboard::row)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines(Vec<String>);

impl Lines {
    pub fn new() -> Self {
        Lines(Vec::new())
    }

    pub fn add(&mut self, line: String) {
        if !line.is_empty() {
            self.0.push(line);
        }
    }

    pub fn blank(&mut self) {
        self.0.push(String::new());
    }

    pub fn text(self) -> String {
        self.0.join("\n")
    }
}
