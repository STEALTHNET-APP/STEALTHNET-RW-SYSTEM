use crate::Actor;
use crate::bot_webhook::https_base;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::Serialize;
use sn_domain::bot_connect::{self, BotConnect, PHONES, PICKS_MAX, Picks};
use sn_domain::client::Locale;
use sn_domain::connect::{AppIcon, LinkButton, Platform, Text, app_scheme};
use sn_store::{Db, StoreError};
use std::collections::BTreeMap;

pub const EXPIRED: &str = "connect_link.expired";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectChoice {
    pub id: String,
    pub name: String,
    pub auto: bool,
    pub stores: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectPlatform {
    pub platform: Platform,
    pub title: &'static str,
    pub phone: bool,
    pub apps: Vec<ConnectChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectView {
    pub on: bool,
    pub menu: bool,
    pub other_device: bool,
    pub off: Option<&'static str>,
    pub platforms: Vec<ConnectPlatform>,
    pub picks: Option<Picks>,
    pub picks_max: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageApp {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub link: Option<String>,
    pub opens: bool,
    pub install: Vec<LinkButton>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectPage {
    pub locale: Locale,
    pub subscription_url: String,
    pub apps: BTreeMap<Platform, Vec<PageApp>>,
}

fn expired() -> ServiceError {
    ServiceError::rejected(
        EXPIRED,
        "Ссылка устарела. Получите новую в боте или в кабинете",
    )
}

pub struct BotConnectOps<'a> {
    services: &'a Services,
}

impl<'a> BotConnectOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        BotConnectOps { services }
    }

    fn base(&self) -> Option<String> {
        https_base(self.services.settings().public_url.as_deref())
    }

    pub fn settings(&self) -> BotConnect {
        self.services.bot_content().content.config().connect.clone()
    }

    pub fn off(&self) -> Option<&'static str> {
        if self.base().is_some() {
            return None;
        }
        Some(match self.services.settings().public_url.as_deref() {
            Some(url) if !url.trim().is_empty() => {
                "У адреса сервиса нет https, а кнопки подключения открываются только по https"
            }
            _ => "Не задан адрес сервиса: кнопкам подключения некуда вести",
        })
    }

    pub fn active(&self) -> Option<String> {
        if !self.services.bot_content().content.config().connect.on {
            return None;
        }
        self.base()
    }

    pub fn in_menu(&self) -> bool {
        self.settings().menu && self.active().is_some()
    }

    pub fn other_device(&self) -> bool {
        self.settings().other_device && self.base().is_some()
    }

    pub fn view(&self) -> ConnectView {
        let settings = self.settings();
        let apps = self.services.connect_apps().current();
        ConnectView {
            on: settings.on,
            menu: settings.menu,
            other_device: settings.other_device,
            off: self.off(),
            platforms: Platform::ALL
                .into_iter()
                .map(|platform| ConnectPlatform {
                    platform,
                    title: platform.title(),
                    phone: PHONES.contains(&platform),
                    apps: apps
                        .on(platform)
                        .iter()
                        .filter(|app| app.enabled)
                        .map(|app| ConnectChoice {
                            id: app.id.clone(),
                            name: app.name.clone(),
                            auto: app.add_link().is_some(),
                            stores: app
                                .install_buttons()
                                .iter()
                                .map(|button| button.label.clone())
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
            picks: settings.apps,
            picks_max: PICKS_MAX,
        }
    }

    pub async fn open(&self, raw: &str) -> ServiceResult<ConnectPage> {
        let key = bot_connect::key_of(raw).ok_or_else(expired)?;
        let (found, client) = {
            let mut conn = self.services.store().conn().await?;
            let found = conn
                .subscriptions()
                .by_short_uuid(key)
                .await?
                .ok_or_else(expired)?;
            let client = conn.clients().get(found.client_id).await?;
            (found, client)
        };
        if client.is_blocked() {
            return Err(expired());
        }
        let view = match self
            .services
            .subscriptions()
            .view(found.id, Actor::Client(client.id), true)
            .await
        {
            Ok(view) => view,
            Err(ServiceError::NotFound(_) | ServiceError::Store(StoreError::NotFound(_))) => {
                return Err(expired());
            }
            Err(err) => return Err(err),
        };
        let current = view
            .subscription
            .remna
            .as_ref()
            .and_then(|link| link.short_uuid.as_deref())
            == Some(key);
        let url = view
            .subscription_url
            .filter(|url| current && url.starts_with("http") && url.contains(key))
            .ok_or_else(expired)?;
        let brand = self.services.settings().brand_name.clone();
        let ops = self.services.connect_apps();
        let apps = ops
            .current()
            .shown()
            .0
            .into_iter()
            .map(|(platform, list)| {
                let list = list
                    .into_iter()
                    .map(|app| PageApp {
                        icon: app.icon.as_ref().map(AppIcon::path),
                        link: app.add_link().map(|link| ops.fill_link(link, &url, &brand)),
                        opens: app
                            .add_link()
                            .is_some_and(|link| app_scheme(link).is_some()),
                        install: app.install_buttons().to_vec(),
                        id: app.id,
                        name: app.name,
                    })
                    .collect();
                (platform, list)
            })
            .collect();
        Ok(ConnectPage {
            locale: client.locale,
            subscription_url: url,
            apps,
        })
    }
}
