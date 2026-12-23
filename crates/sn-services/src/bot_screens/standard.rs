use super::Variant;
use crate::bot_layout::Install;
use crate::services::Services;
use serde::Serialize;
use sn_domain::bot_layout::{MENU, MenuFacts, SUBSCRIPTION};
use sn_domain::bot_screens::{DEVICES_KEY, Facts, Hide, Opens, Standard, standard_keys};
use sn_domain::client::Locale;
use std::collections::BTreeMap;

const CONNECT_KEY: &str = "menu.btn.connect";

#[derive(Debug, Clone, Serialize)]
pub struct StandardOption {
    pub key: &'static str,
    pub text: String,
    pub text_en: String,
    pub when: &'static str,
    pub off: Option<String>,
}

fn off_note(install: &Install, key: &str) -> Option<String> {
    match key {
        CONNECT_KEY if install.connect => None,
        CONNECT_KEY => {
            Some("Выключено «Подключение прямо в боте» на экране «Подключение»".to_string())
        }
        _ => install.off(key),
    }
}

fn when(key: &str) -> &'static str {
    match key {
        CONNECT_KEY => "Если включено «Подключение прямо в боте»",
        DEVICES_KEY => {
            "Клиентам с подпиской, связанной с Remnawave. Если таких подписок несколько, бот спросит, какую открыть"
        }
        _ => MENU
            .iter()
            .chain(SUBSCRIPTION.iter())
            .find(|slot| slot.key == key)
            .map_or("", |slot| slot.when),
    }
}

pub(super) fn off(install: &Install) -> BTreeMap<&'static str, String> {
    standard_keys()
        .filter_map(|key| off_note(install, key).map(|why| (key, why)))
        .collect()
}

pub(super) fn options(services: &Services, install: &Install) -> Vec<StandardOption> {
    let caption = |locale: Locale, key: &str| {
        services
            .bot_content_in(locale)
            .content
            .caption(key, &[])
            .text
    };
    standard_keys()
        .map(|key| StandardOption {
            key,
            text: caption(Locale::Ru, key),
            text_en: caption(Locale::En, key),
            when: when(key),
            off: off_note(install, key),
        })
        .collect()
}

fn hide(key: &str) -> Hide {
    match key {
        "menu.btn.subscription" | "menu.btn.extend" => Hide::NoSubscription,
        "menu.btn.buy" => Hide::HasSubscription,
        "menu.btn.trial" => Hide::NoTrial,
        "menu.btn.promo" | "menu.btn.options" | "menu.btn.gifts" | "menu.btn.referral" => {
            Hide::ModuleOff
        }
        "menu.btn.documents" => Hide::NoDocuments,
        DEVICES_KEY => Hide::NoDevices,
        _ => Hide::StandardOff,
    }
}

fn opens(install: &Install, menu: &MenuFacts, devices: bool, key: &str) -> Result<Opens, Hide> {
    let shown = match key {
        DEVICES_KEY => devices,
        CONNECT_KEY => install.connect,
        _ => menu.shows(key),
    };
    if !shown {
        return Err(hide(key));
    }
    if let Some(url) = install.app_url(key) {
        return Ok(Opens::App(url));
    }
    match key {
        "menu.btn.app" | "menu.btn.roulette" => Err(Hide::StandardOff),
        "menu.btn.support" => Ok(install.support.clone().map_or(Opens::Chat, Opens::Link)),
        _ => Ok(Opens::Chat),
    }
}

pub fn standard_facts(
    services: &Services,
    locale: Locale,
    install: &Install,
    menu: &MenuFacts,
    devices: bool,
) -> BTreeMap<&'static str, Standard> {
    let content = services.bot_content_in(locale);
    standard_keys()
        .map(|key| {
            let standard = Standard {
                caption: content.content.caption(key, &[]).text,
                opens: opens(install, menu, devices, key),
            };
            (key, standard)
        })
        .collect()
}

pub(super) fn preview(
    services: &Services,
    locale: Locale,
    install: &Install,
    variant: Variant,
    facts: &Facts,
) -> BTreeMap<&'static str, Standard> {
    let mut install = install.clone();
    if variant == Variant::ModulesOff {
        install.promo = false;
        install.options = false;
        install.gifts = false;
        install.referral = false;
        install.contest_open = false;
        install.roulette_ready = false;
        install.mail = false;
    }
    let subscribed = facts.subscribed.unwrap_or(false);
    let menu = install.menu(subscribed, facts.trial.unwrap_or(false), false);
    standard_facts(services, locale, &install, &menu, subscribed)
}
