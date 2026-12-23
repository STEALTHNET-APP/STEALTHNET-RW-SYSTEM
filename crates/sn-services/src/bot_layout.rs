use crate::Actor;
use crate::bot_connect::ConnectView;
use crate::bot_content::CONTENT_KEY;
use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sn_domain::bot_connect::BotConnect;
use sn_domain::bot_content::{self as catalog, ButtonStyle, Content, Value};
use sn_domain::bot_layout::{
    self as layout, AppSection, Audience, LINK_URL_MAX, LINKS_MAX, LinkButton, MenuFacts, MenuMode,
    ROW_MAX, Rows, Screen, SubscriptionFacts,
};
use sn_domain::client::Locale;
use sn_domain::format;
use sn_domain::ids::AdminId;
use sn_domain::module::ModuleId;
use sn_domain::money::Money;
use sn_modules::catalog::{contests, referral, roulette};
use sn_store::Db;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Install {
    pub miniapp: Option<String>,
    pub web: bool,
    pub trial: bool,
    pub trial_after: bool,
    pub trial_beside: bool,
    pub balance: bool,
    pub promo: bool,
    pub options: bool,
    pub gifts: bool,
    pub referral: bool,
    pub contests: bool,
    pub contest_open: bool,
    pub roulette: bool,
    pub roulette_ready: bool,
    pub documents: bool,
    pub mail_on: bool,
    pub mail: bool,
    pub site_login: bool,
    pub site: bool,
    pub english: bool,
    pub reissue: bool,
    pub multi: bool,
    pub support: Option<String>,
    pub support_app: bool,
    pub support_screen: bool,
    pub friends_screen: bool,
    pub module_buttons: Vec<crate::ext_modules::bot::ModuleButton>,
    pub connect: bool,
    pub connect_menu: bool,
    pub other_device: bool,
    pub locations: bool,
    pub payouts: bool,
    pub payout_min: Option<Money>,
}

pub fn site_url(services: &Services) -> Option<String> {
    let settings = services.settings();
    let base = settings.public_url.as_deref()?.trim().trim_end_matches('/');
    (base.starts_with("https://") || base.starts_with("http://")).then(|| base.to_string())
}

pub fn link_button(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("tg://")
}

pub fn miniapp_off(services: &Services) -> Option<&'static str> {
    let settings = services.settings();
    if !settings.client_access.miniapp {
        Some("Мини-приложение выключено")
    } else if settings.miniapp_url().is_none() {
        Some("У адреса сервиса нет https, а Telegram открывает мини-приложение только по https")
    } else {
        None
    }
}

pub fn email_offered(services: &Services) -> bool {
    services.settings().client_access.site_login
        && services.mail().links_email()
        && site_url(services).is_some()
}

impl Install {
    pub fn app_links(services: &Services) -> Install {
        let settings = services.settings();
        let modules = services.modules();
        Install {
            miniapp: settings.miniapp_url(),
            web: services.bot_content().content.menu_mode() == MenuMode::Web,
            balance: services.payments().balance_enabled(),
            promo: modules.is_enabled(ModuleId::Promo),
            options: modules.is_enabled(ModuleId::Options),
            gifts: modules.is_enabled(ModuleId::Gifts),
            referral: modules.is_enabled(ModuleId::Referral),
            mail: services.mail().links_email(),
            site_login: settings.client_access.site_login,
            site: site_url(services).is_some(),
            support: settings
                .support_link()
                .filter(|u| link_button(u) && !settings.support_tickets())
                .map(str::to_string),
            support_app: settings.support_tickets(),
            support_screen: services
                .screens_live()
                .is_some_and(|p| p.support().is_some()),
            friends_screen: !settings.miniapp.friends_in_profile(),
            ..Install::default()
        }
    }

    pub async fn load(services: &Services) -> Install {
        let settings = services.settings();
        let modules = services.modules();
        let ctx = services.module_context();
        let links = Install::app_links(services);
        let contests_on = modules.is_enabled(ModuleId::Contests);
        let roulette_on = modules.is_enabled(ModuleId::Roulette);
        let contest_open = contests_on && contests::has_running(&ctx).await.unwrap_or(false);
        let module_buttons = services
            .ext_modules()
            .bot_buttons()
            .await
            .unwrap_or_default();
        let roulette_ready =
            roulette_on && links.miniapp.is_some() && roulette::ready(&ctx).await.unwrap_or(false);
        Install {
            trial: settings.trial.is_offered(),
            trial_after: settings.trial.after_subscription(),
            trial_beside: settings
                .trial
                .beside_subscription(settings.multi_subscriptions),
            contests: contests_on,
            contest_open,
            roulette: roulette_on,
            roulette_ready,
            documents: !services.bot_content().documents.is_empty(),
            mail_on: modules.is_enabled(ModuleId::Mail),
            english: settings.languages.several(),
            reissue: settings.client_access.self_reissue,
            multi: settings.multi_subscriptions,
            module_buttons,
            connect: services.bot_connect().active().is_some(),
            connect_menu: services.bot_connect().in_menu(),
            other_device: services.bot_connect().other_device(),
            ..links
        }
    }

    pub fn app_section(&self, key: &str) -> Option<AppSection> {
        match key {
            "menu.btn.balance" if !self.balance => Some(layout::APP_PROFILE),
            "menu.btn.referral" if self.friends_screen => Some(layout::APP_FRIENDS),
            "menu.btn.support" if self.support.is_some() || !self.support_app => None,
            _ => layout::app_section(key),
        }
    }

    fn web_note(&self, key: &str) -> Option<String> {
        if self.app_section(key).is_some() {
            return None;
        }
        match key {
            "menu.btn.contests" => {
                Some("Конкурсы проходят в боте: в мини-приложении их нет".to_string())
            }
            "menu.btn.documents" => {
                Some("Документы открываются в боте: в мини-приложении их нет".to_string())
            }
            "menu.btn.connect" => Some("Подключение открывается прямо в боте".to_string()),
            _ => None,
        }
    }

    pub fn app_url(&self, key: &str) -> Option<String> {
        let app = self.miniapp.as_deref()?;
        if !self.web && !matches!(key, "menu.btn.app" | "menu.btn.roulette") {
            return None;
        }
        self.app_section(key)
            .map(|section| format!("{app}{}", section.path))
    }

    pub fn section_url(&self, key: &str) -> Option<String> {
        let on = match key {
            "menu.btn.promo" => self.promo,
            "menu.btn.options" => self.options,
            "menu.btn.gifts" => self.gifts,
            "menu.btn.referral" => self.referral,
            "menu.btn.email" => self.email(),
            _ => true,
        };
        if on { self.app_url(key) } else { None }
    }

    pub fn email(&self) -> bool {
        self.mail && self.site_login && self.site
    }

    pub fn menu(&self, subscribed: bool, trial_left: bool, money: bool) -> MenuFacts {
        MenuFacts {
            miniapp: self.miniapp.is_some(),
            connect: self.connect_menu,
            subscribed,
            trial: self.trial && trial_left,
            trial_again: self.trial_after,
            balance: self.balance || money,
            promo: self.promo,
            options: self.options,
            gifts: self.gifts,
            referral: self.referral,
            contests: self.contest_open,
            roulette: self.roulette_ready,
            modules: !self.module_buttons.is_empty(),
            documents: self.documents,
            email: self.email(),
            language: self.english,
        }
    }

    pub fn subscription(&self, link: bool, remna: bool) -> SubscriptionFacts {
        SubscriptionFacts {
            link,
            other_device: self.other_device,
            remna,
            locations: self.locations,
            reissue: self.reissue,
            renewal: false,
            many: self.multi,
        }
    }

    pub(crate) fn off(&self, key: &str) -> Option<String> {
        let module = |on: bool, id: ModuleId| {
            (!on).then(|| format!("Модуль «{}» выключен", id.info().title))
        };
        match key {
            "menu.btn.app" => self.miniapp.is_none().then(|| {
                "Мини-приложение выключено в «Кабинет и мини-приложение» или у адреса сервиса нет https".to_string()
            }),
            "menu.btn.connect" => (!self.connect_menu).then(|| {
                "Выключена «Кнопка в главном меню» на экране «Подключение»".to_string()
            }),
            "menu.btn.trial" => (!self.trial).then(|| "Пробный период выключен в «Тарифы»".to_string()),
            "menu.btn.balance" => (!self.balance).then(|| {
                "Пополнение баланса выключено в «Оплата»: кнопку видят только клиенты с деньгами на балансе".to_string()
            }),
            "menu.btn.promo" => module(self.promo, ModuleId::Promo),
            "menu.btn.options" => module(self.options, ModuleId::Options),
            "menu.btn.gifts" => module(self.gifts, ModuleId::Gifts),
            "menu.btn.referral" => module(self.referral, ModuleId::Referral),
            "menu.btn.contests" => module(self.contests, ModuleId::Contests)
                .or_else(|| (!self.contest_open).then(|| "Сейчас нет открытого конкурса".to_string())),
            "menu.btn.roulette" => module(self.roulette, ModuleId::Roulette)
                .or_else(|| {
                    self.miniapp.is_none().then(|| {
                        "Рулетка открывается в мини-приложении, а оно выключено".to_string()
                    })
                })
                .or_else(|| (!self.roulette_ready).then(|| "Рулетка ещё не настроена".to_string())),
            "menu.btn.modules" => self.module_buttons.is_empty().then(|| {
                "Нет включённого внешнего модуля со своей кнопкой в боте".to_string()
            }),
            "menu.btn.documents" => (!self.documents).then(|| "Документы не добавлены в «Документы»".to_string()),
            "menu.btn.email" => (!self.mail)
                .then(|| {
                    module(self.mail_on, ModuleId::Mail).unwrap_or_else(|| {
                        "Письма не отправляются, а «Привязывать почту без кода» в «Почта и уведомления» выключено".to_string()
                    })
                })
                .or_else(|| {
                    (!self.site_login).then(|| {
                        "Выключено «Пускать в кабинет на сайте» в «Кабинет и мини-приложение»".to_string()
                    })
                })
                .or_else(|| (!self.site).then(|| "Не задан адрес сервиса".to_string())),
            "menu.btn.language" => (!self.english).then(|| "Английский выключен в «Языки»".to_string()),
            "sub.btn.other_device" => (!self.other_device).then(|| {
                "Выключена «Кнопка „Подключить другое устройство“» на экране «Подключение»".to_string()
            }),
            "sub.btn.reissue" => (!self.reissue).then(|| {
                "Выключено «Выпускать новую ссылку подписки» в «Кабинет и мини-приложение»".to_string()
            }),
            "sub.btn.locations" => (!self.locations).then(|| {
                "Ни у одного тарифа не заполнен текст «Локации» в «Тарифы»".to_string()
            }),
            "sub.btn.renewal_off" => Some(
                "Видна, только когда подписку продлевает платёжная система, например Lava.top"
                    .to_string(),
            ),
            "ref.btn.withdraw" => module(self.referral, ModuleId::Referral).or_else(|| {
                (!self.payouts).then(|| "Вывод выключен в настройках модуля «Рефералы»".to_string())
            }),
            "ref.btn.cancel_withdrawal" | "ref.btn.transfer" | "ref.btn.share" | "ref.btn.buy" => {
                module(self.referral, ModuleId::Referral)
            }
            "sub.btn.all" => (!self.multi).then(|| {
                "Выключено «Несколько подписок у клиента» в «Тарифы». Кнопку увидят только клиенты, у которых две подписки уже есть".to_string()
            }),
            _ => None,
        }
    }

    fn kind(&self, key: &str) -> Kind {
        match key {
            "menu.btn.app" | "menu.btn.roulette" => Kind::WebApp,
            "menu.btn.support" if self.support.is_some() => Kind::Link,
            "sub.btn.connect" if self.connect => Kind::Callback,
            "sub.btn.connect"
            | "connect.btn.auto"
            | "connect.btn.ios"
            | "connect.btn.android"
            | "connect.btn.page"
            | "ref.btn.share" => Kind::Link,
            "sub.btn.copy_link" | "connect.btn.copy" => Kind::Copy,
            _ => Kind::Callback,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientState {
    New,
    Active,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Callback,
    Link,
    WebApp,
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlotView {
    pub key: &'static str,
    pub label: &'static str,
    pub text: String,
    pub text_en: String,
    pub audience: Audience,
    pub show: Audience,
    pub when: &'static str,
    pub off: Option<String>,
    pub hidden: bool,
    pub hideable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub twin: Option<&'static str>,
    pub style: Option<ButtonStyle>,
    pub emoji: bool,
    pub kind: Kind,
    pub web: Option<&'static str>,
    pub web_note: Option<String>,
    pub shown: Vec<ClientState>,
}

impl SlotView {
    pub fn visible(&self, state: ClientState) -> bool {
        self.shown.contains(&state) && !self.hidden && self.show.admits(state != ClientState::New)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScreenView {
    pub key: Screen,
    pub title: &'static str,
    pub rows: Rows,
    pub standard: Rows,
    pub custom: bool,
    pub packed: Option<usize>,
    pub states: Vec<ClientState>,
    pub slots: Vec<SlotView>,
    pub links: Vec<LinkButton>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LayoutView {
    pub module_buttons: Vec<crate::ext_modules::bot::ModuleButton>,
    pub module_labels: BTreeMap<String, sn_domain::connect::Text>,
    pub screens: Vec<ScreenView>,
    pub menu_mode: MenuMode,
    pub web_off: Option<&'static str>,
    pub row_max: usize,
    pub links_max: usize,
    pub link_text_max: usize,
    pub link_url_max: usize,
    pub english: bool,
    pub balance: bool,
    pub brand: String,
    pub texts: BTreeMap<&'static str, String>,
    pub texts_en: BTreeMap<&'static str, String>,
    pub connect: ConnectView,
    pub buy: BuyView,
    pub trial_always_choose: bool,
    pub commands: CommandsView,
    pub referral: ReferralView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuyView {
    pub ask: bool,
    pub off: Option<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CommandsView {
    pub on: bool,
    pub off: Option<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReferralView {
    pub withdraw_always: bool,
    pub off: Option<&'static str>,
    pub gift: Option<String>,
    pub skip_promo: bool,
    pub levels: [u8; referral::LEVELS],
    pub minimum: Option<String>,
    pub minimum_en: Option<String>,
    pub site: bool,
    pub first: Option<FirstView>,
    pub friend: Option<String>,
    pub friend_en: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FirstView {
    pub percent: u8,
    pub payments: String,
    pub payments_en: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LayoutUpdate {
    #[serde(default)]
    pub module_labels: BTreeMap<String, sn_domain::connect::Text>,
    #[serde(default)]
    pub layouts: BTreeMap<String, Option<Rows>>,
    #[serde(default)]
    pub hidden: BTreeMap<String, bool>,
    #[serde(default)]
    pub menu_mode: Option<MenuMode>,
    #[serde(default)]
    pub links: Option<Vec<LinkButton>>,
    #[serde(default)]
    pub show: BTreeMap<String, Audience>,
    #[serde(default)]
    pub connect: Option<BotConnect>,
    #[serde(default)]
    pub buy_ask: Option<bool>,
    #[serde(default)]
    pub trial_always_choose: Option<bool>,
    #[serde(default)]
    pub commands: Option<bool>,
    #[serde(default)]
    pub withdraw_always: Option<bool>,
}

const PREVIEW_TEXTS: [&str; 38] = [
    "menu.title",
    "menu.greeting",
    "menu.no_subscription",
    "menu.single",
    "menu.single_until",
    "menu.single_ended",
    "menu.single_traffic",
    "menu.single_traffic_unlimited",
    "menu.single_devices",
    "menu.balance",
    "status.active",
    "status.expired",
    "sub.title",
    "sub.until",
    "sub.ended",
    "sub.traffic",
    "sub.devices",
    "sub.autorenew_on",
    "sub.autorenew_off",
    "sub.link",
    "connect.title",
    "connect.manual",
    "ref.screen",
    "ref.title",
    "ref.percent",
    "ref.first",
    "ref.next",
    "ref.friend",
    "ref.friend_discount",
    "ref.level2",
    "ref.level3",
    "ref.link",
    "ref.invited",
    "ref.earned",
    "ref.balance",
    "ref.gift",
    "ref.gift_promo",
    "ref.gifts",
];

const SAMPLE_REQUEST: &str = "12";

fn invalid(message: impl Into<String>) -> ServiceError {
    ServiceError::rejected("bot_layout.invalid", message)
}

fn shown_in(screen: Screen, install: &Install, key: &str) -> Vec<ClientState> {
    match screen {
        Screen::Menu => [ClientState::New, ClientState::Active, ClientState::Ended]
            .into_iter()
            .filter(|state| {
                let trial_left = match state {
                    ClientState::New => true,
                    ClientState::Ended => install.trial_after,
                    ClientState::Active => install.trial_beside,
                };
                install
                    .menu(*state != ClientState::New, trial_left, false)
                    .shows(key)
            })
            .collect(),
        Screen::Subscription if key == "sub.btn.other_device" => Some(ClientState::Active)
            .into_iter()
            .filter(|_| install.other_device)
            .collect(),
        Screen::Subscription => [ClientState::Active, ClientState::Ended]
            .into_iter()
            .filter(|_| install.subscription(true, true).shows(key))
            .collect(),
        Screen::Referral if install.off(key).is_some() => Vec::new(),
        Screen::Connect | Screen::Referral => vec![ClientState::Active],
    }
}

fn states_of(screen: Screen) -> Vec<ClientState> {
    match screen {
        Screen::Menu => vec![ClientState::New, ClientState::Active, ClientState::Ended],
        Screen::Subscription => vec![ClientState::Active, ClientState::Ended],
        Screen::Connect | Screen::Referral => vec![ClientState::Active],
    }
}

fn slot_label(content: &Content, install: &Install, key: &str) -> String {
    let entry = (install.connect && key == "sub.btn.connect")
        .then(|| content.connect_entry())
        .flatten();
    let least = install
        .payout_min
        .map(|min| format::money_in(min, content.locale()))
        .unwrap_or_default();
    match entry {
        Some(entry) => entry.text,
        None => content.label(
            key,
            &[
                ("app", Value::Text("{app}")),
                ("id", Value::Text(SAMPLE_REQUEST)),
                ("min_withdrawal", Value::Text(&least)),
            ],
        ),
    }
}

fn screen_view(
    screen: Screen,
    content: &Content,
    plain: &Content,
    plain_en: &Content,
    install: &Install,
) -> ScreenView {
    let config = content.config();
    let custom = config.layouts.get(screen.as_str());
    let own = layout::link_keys(config.all_links(), screen);
    let standard = layout::standard_with(screen, content.menu_columns(), &own);
    ScreenView {
        key: screen,
        title: screen.title(),
        rows: match custom {
            Some(rows) => layout::normalize(screen, rows, &own),
            None => standard.clone(),
        },
        custom: custom.is_some(),
        packed: (custom.is_none() && screen == Screen::Menu).then(|| content.menu_columns()),
        standard,
        states: states_of(screen),
        links: content.links(screen).cloned().collect(),
        slots: screen
            .slots()
            .iter()
            .map(|slot| {
                let own = config.buttons.get(slot.key);
                let entry = catalog::entry(slot.key);
                let label = |language: &Content| {
                    if slot.key == "menu.btn.modules" && !install.module_buttons.is_empty() {
                        install
                            .module_buttons
                            .iter()
                            .map(|b| language.module_label(&b.module, &b.button))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    } else {
                        slot_label(language, install, slot.key)
                    }
                };
                SlotView {
                    key: slot.key,
                    label: entry.map(|e| e.label).unwrap_or(slot.key),
                    text: label(plain),
                    text_en: label(plain_en),
                    audience: slot.audience,
                    show: content.audience(screen, slot.key),
                    when: slot.when,
                    off: install.off(slot.key),
                    hidden: config.hides(slot.key),
                    hideable: entry.is_some_and(|e| e.can_hide()),
                    twin: catalog::twin(slot.key),
                    style: own.and_then(|o| o.style),
                    emoji: own.is_some_and(|o| o.emoji_id.is_some()),
                    kind: install.kind(slot.key),
                    web: install.app_section(slot.key).map(|s| s.title),
                    web_note: install.web_note(slot.key),
                    shown: shown_in(screen, install, slot.key),
                }
            })
            .collect(),
    }
}

pub struct BotLayoutOps<'a> {
    services: &'a Services,
}

impl<'a> BotLayoutOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        BotLayoutOps { services }
    }

    pub async fn view(&self) -> ServiceResult<LayoutView> {
        let terms = referral::conditions(&self.services.module_context()).await?;
        let locations = {
            let mut conn = self.services.store().conn().await?;
            conn.settings()
                .tariff_texts()
                .await?
                .values()
                .any(|texts| !texts.locations.is_empty())
        };
        let install = Install {
            locations,
            payouts: terms.withdrawals,
            payout_min: Some(terms.minimum.unwrap_or(Money::new(0, terms.currency))),
            ..Install::load(self.services).await
        };
        let runtime = self.services.bot_content();
        let content = &runtime.content;
        let plain = Content::new(content.config().unhidden());
        let plain_en = plain.clone().in_locale(Locale::En);
        let english = content.clone().in_locale(Locale::En);
        Ok(LayoutView {
            module_buttons: install.module_buttons.clone(),
            module_labels: content.config().module_labels.clone(),
            screens: Screen::ALL
                .into_iter()
                .map(|screen| screen_view(screen, content, &plain, &plain_en, &install))
                .collect(),
            menu_mode: content.menu_mode(),
            web_off: miniapp_off(self.services),
            row_max: ROW_MAX,
            links_max: LINKS_MAX,
            link_text_max: catalog::BUTTON_MAX,
            link_url_max: LINK_URL_MAX,
            english: install.english,
            balance: install.balance,
            brand: self.services.settings().brand_name.clone(),
            texts: PREVIEW_TEXTS
                .into_iter()
                .map(|key| (key, content.template(key).to_string()))
                .collect(),
            texts_en: PREVIEW_TEXTS
                .into_iter()
                .map(|key| (key, english.template(key).to_string()))
                .collect(),
            connect: self.services.bot_connect().view(),
            trial_always_choose: content.trial_always_choose(),
            buy: BuyView {
                ask: content.buy_ask(),
                off: (!install.multi).then_some(
                    "Сейчас у клиента может быть только одна подписка, поэтому бот не спрашивает",
                ),
            },
            commands: CommandsView {
                on: content.commands(),
                off: (!install.referral).then_some(
                    "Модуль «Рефералы» выключен: /referral в меню Telegram не появится и откроет главное меню",
                ),
            },
            referral: ReferralView {
                withdraw_always: content.withdraw_always(),
                off: if !install.referral {
                    Some("Модуль «Рефералы» выключен, клиенты этот экран не видят")
                } else if terms.gift.is_some() {
                    Some(
                        "Сейчас за друга даётся подарок, поэтому вывод виден, только когда на балансе есть деньги",
                    )
                } else if !install.payouts {
                    Some("Вывод выключен в настройках модуля «Рефералы»")
                } else {
                    None
                },
                skip_promo: terms.gift.as_ref().is_some_and(|gift| gift.skip_promo),
                gift: terms.gift.map(|gift| gift.label()),
                levels: terms.levels,
                minimum: terms.minimum.map(|min| format::money_in(min, Locale::Ru)),
                minimum_en: terms.minimum.map(|min| format::money_in(min, Locale::En)),
                site: install.site,
                first: terms.first.map(|first| FirstView {
                    percent: first.percent,
                    payments: first.label_in(Locale::Ru),
                    payments_en: first.label_in(Locale::En),
                }),
                friend: terms.friend.map(|friend| friend.label_in(Locale::Ru)),
                friend_en: terms.friend.map(|friend| friend.label_in(Locale::En)),
            },
        })
    }

    pub async fn update(&self, update: &LayoutUpdate, admin: AdminId) -> ServiceResult<LayoutView> {
        let current = self.services.bot_content().content.config().clone();
        let mut next = current.clone();
        let mut added = Vec::new();
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        if !update.module_labels.is_empty() {
            let buttons = self.services.ext_modules().bot_buttons().await?;
            let clean = |label: &str| {
                catalog::clean_label("menu.btn.modules", label)
                    .map(Option::unwrap_or_default)
                    .map_err(|p| invalid(p.message))
            };
            for (id, labels) in &update.module_labels {
                if !buttons.iter().any(|b| &b.module == id) {
                    return Err(invalid("Кнопка модуля недоступна. Обновите страницу"));
                }
                let labels = sn_domain::connect::Text {
                    ru: clean(&labels.ru)?,
                    en: clean(&labels.en)?,
                };
                if labels.is_empty() {
                    next.module_labels.remove(id);
                } else {
                    next.module_labels.insert(id.clone(), labels);
                }
            }
        }
        if let Some(links) = &update.links {
            let links = layout::clean_links(links).map_err(invalid)?;
            let choices = self.services.bot_screens().choices();
            for link in &links {
                let previous = current.all_links().find(|old| old.key == link.key);
                if let Some(target) = &link.open_screen
                    && !choices.iter().any(|(key, _)| key == target)
                    && previous.is_none_or(|old| {
                        old.open_screen != link.open_screen || (old.hidden && !link.hidden)
                    })
                {
                    return Err(invalid(
                        "Экран недоступен. Опубликуйте его или выберите другой",
                    ));
                }
                match previous {
                    None => added.push(link.text.clone()),
                    Some(old) if old != link => changed.push(link.text.clone()),
                    Some(_) => {}
                }
            }
            for old in current.all_links() {
                if !links.iter().any(|link| link.key == old.key) {
                    removed.push(old.text.clone());
                }
            }
            next.set_links(links);
        }
        let mut screens = Vec::new();
        let mut reset = Vec::new();
        let mut touched = Vec::new();
        for (raw, rows) in &update.layouts {
            let screen = Screen::parse(raw)
                .ok_or_else(|| invalid(format!("Экрана {raw} нет в раскладке бота")))?;
            touched.push(screen);
            match rows {
                None => {
                    if next.layouts.remove(screen.as_str()).is_some() {
                        reset.push(screen.as_str());
                    }
                }
                Some(rows) => {
                    let own = layout::link_keys(next.all_links(), screen);
                    let clean = layout::clean(screen, rows, &own)
                        .map_err(|p| invalid(p.message(screen)))?;
                    if next.layouts.get(screen.as_str()) != Some(&clean) {
                        screens.push(screen.as_str());
                    }
                    next.layouts.insert(screen.as_str().to_string(), clean);
                }
            }
        }
        if !next.all_links().eq(current.all_links()) {
            for screen in Screen::ALL {
                if touched.contains(&screen) {
                    continue;
                }
                let own = layout::link_keys(next.all_links(), screen);
                let fresh = next
                    .layouts
                    .get(screen.as_str())
                    .map(|saved| layout::normalize(screen, saved, &own));
                if let Some(fresh) = fresh {
                    next.layouts.insert(screen.as_str().to_string(), fresh);
                }
            }
        }
        let mut hidden = Vec::new();
        let mut shown = Vec::new();
        for (key, hide) in &update.hidden {
            let hideable = Screen::ALL.iter().any(|s| s.slot(key).is_some())
                && catalog::entry(key).is_some_and(|e| e.can_hide());
            if !hideable {
                return Err(invalid(format!("Кнопку {key} нельзя скрыть")));
            }
            if next.hides(key) != *hide {
                if *hide {
                    hidden.push(key.as_str());
                } else {
                    shown.push(key.as_str());
                }
            }
            next.set_hidden(key, *hide);
        }
        let mut show: BTreeMap<Audience, Vec<&str>> = BTreeMap::new();
        for (key, audience) in &update.show {
            if Screen::Menu.slot(key).is_none() || !Screen::Menu.audience_choice(key) {
                return Err(invalid(format!(
                    "Для кнопки {key} нельзя выбрать, кому её показывать"
                )));
            }
            let was = next.show.get(key).copied().unwrap_or_default();
            if audience.is_all() {
                next.show.remove(key);
            } else {
                next.show.insert(key.clone(), *audience);
            }
            if was != *audience {
                show.entry(*audience).or_default().push(key.as_str());
            }
        }
        catalog::check_hidden(&current, &next).map_err(|p| invalid(p.message))?;
        let mut mode = None;
        if let Some(wanted) = update.menu_mode
            && wanted != next.menu_mode
        {
            if wanted == MenuMode::Web
                && let Some(off) = miniapp_off(self.services)
            {
                return Err(invalid(format!(
                    "Веб-режим недоступен. {off}. Проверьте «Кабинет и мини-приложение»"
                )));
            }
            next.menu_mode = wanted;
            mode = Some(wanted);
        }
        if let Some(wanted) = &update.connect {
            let connect = wanted
                .clean(&self.services.connect_apps().current())
                .map_err(invalid)?;
            if connect.on
                && !current.connect.on
                && let Some(off) = self.services.bot_connect().off()
            {
                return Err(invalid(format!(
                    "Подключение в боте не включить. {off}. Адрес меняется в «Настройки → Общие → Адрес сервиса»"
                )));
            }
            if connect.other_device
                && !current.connect.other_device
                && let Some(off) = self.services.bot_connect().off()
            {
                return Err(invalid(format!(
                    "Кнопку «Подключить другое устройство» не включить. {off}. Адрес меняется в «Настройки → Общие → Адрес сервиса»"
                )));
            }
            next.connect = connect;
        }
        if let Some(on) = update.trial_always_choose {
            next.trial_always_choose = on;
        }
        if let Some(ask) = update.buy_ask {
            next.buy_ask = ask;
        }
        if let Some(on) = update.commands {
            next.commands = on;
        }
        if let Some(always) = update.withdraw_always {
            next.withdraw_always = always;
        }
        if next == current {
            return self.view().await;
        }
        let mut details = json!({
            "screens": screens,
            "reset": reset,
            "hidden": hidden,
            "shown": shown,
        });
        if next.module_labels != current.module_labels {
            details["module_labels"] = json!(update.module_labels.keys().collect::<Vec<_>>());
        }
        if let Some(mode) = mode {
            details["menu_mode"] = json!(mode);
        }
        if next.connect.on != current.connect.on {
            details["bot_connect"] = json!(next.connect.on);
        }
        if next.connect.menu != current.connect.menu {
            details["bot_connect_menu"] = json!(next.connect.menu);
        }
        if next.connect.other_device != current.connect.other_device {
            details["bot_connect_other_device"] = json!(next.connect.other_device);
        }
        if next.connect.apps != current.connect.apps {
            details["bot_connect_apps"] = json!(next.connect.apps);
        }
        if next.trial_always_choose != current.trial_always_choose {
            details["bot_trial_always_choose"] = json!(next.trial_always_choose);
        }
        if next.buy_ask != current.buy_ask {
            details["bot_buy_ask"] = json!(next.buy_ask);
        }
        if next.commands != current.commands {
            details["bot_commands"] = json!(next.commands);
        }
        if next.withdraw_always != current.withdraw_always {
            details["bot_withdraw_always"] = json!(next.withdraw_always);
        }
        for (audience, keys) in &show {
            let field = match audience {
                Audience::All => "show_all",
                Audience::Subscribed => "show_subscribed",
                Audience::Unsubscribed => "show_unsubscribed",
            };
            details[field] = json!(keys);
        }
        for (field, texts) in [
            ("links_added", &added),
            ("links_changed", &changed),
            ("links_removed", &removed),
        ] {
            if !texts.is_empty() {
                details[field] = json!(texts);
            }
        }
        let mut tx = self.services.store().begin().await?;
        tx.settings()
            .set_as(CONTENT_KEY, &next, Some(admin))
            .await?;
        tx.audit()
            .record(&Actor::Admin(admin).audit("settings.bot_layout", "settings", None, details))
            .await?;
        tx.commit().await?;
        self.services.reload().await?;
        self.services.notify_settings_changed().await?;
        self.view().await
    }
}

#[cfg(test)]
mod tests;
