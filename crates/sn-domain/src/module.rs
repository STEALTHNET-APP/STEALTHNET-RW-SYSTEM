use crate::DomainError;
use crate::access::Permission;
use crate::money::Currency;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    Promo,
    Gifts,
    Options,
    Broadcast,
    Referral,
    Promolinks,
    Utm,
    Contests,
    Roulette,
    Mail,
    Ai,
    Antibot,
    Limits,
    Analytics,
    Landing,
    Oauth,
    TicketFiles,
    Reach,
    Webhooks,
    Domains,
    SupportQueue,
    Automations,
    AlertChannels,
    ServerFinance,
    AppApi,
    Servers,
    Torrents,
    Antishare,
    Blocks,
    Leaving,
    StatsBot,
    Clerk,
    Carryover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleGroup {
    Sales,
    Marketing,
    Support,
    Protection,
    Accounting,
    Site,
}

impl ModuleGroup {
    pub const ALL: [ModuleGroup; 6] = [
        ModuleGroup::Sales,
        ModuleGroup::Marketing,
        ModuleGroup::Support,
        ModuleGroup::Protection,
        ModuleGroup::Accounting,
        ModuleGroup::Site,
    ];

    pub const fn title_ru(self) -> &'static str {
        match self {
            ModuleGroup::Sales => "Продажи",
            ModuleGroup::Marketing => "Маркетинг",
            ModuleGroup::Support => "Поддержка и связь",
            ModuleGroup::Protection => "Защита",
            ModuleGroup::Accounting => "Учёт",
            ModuleGroup::Site => "Сайт и вход",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MenuEntry {
    pub label: &'static str,
    pub icon: &'static str,
    pub order: u8,
    pub need: Permission,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub also: Option<Permission>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModuleInfo {
    pub id: ModuleId,
    pub title: &'static str,
    pub description: &'static str,
    pub where_used: &'static str,
    pub group: ModuleGroup,
    pub enabled_by_default: bool,
    pub menu: Option<MenuEntry>,
    pub only_currency: Option<Currency>,
    pub needs_api_key: bool,
}

const fn info(
    id: ModuleId,
    group: ModuleGroup,
    title: &'static str,
    description: &'static str,
    where_used: &'static str,
    enabled_by_default: bool,
) -> ModuleInfo {
    ModuleInfo {
        id,
        title,
        description,
        where_used,
        group,
        enabled_by_default,
        menu: None,
        only_currency: None,
        needs_api_key: false,
    }
}

const fn with_menu(
    mut module: ModuleInfo,
    label: &'static str,
    icon: &'static str,
    order: u8,
    need: Permission,
) -> ModuleInfo {
    module.menu = Some(MenuEntry {
        label,
        icon,
        order,
        need,
        also: None,
    });
    module
}

const fn or_with(mut module: ModuleInfo, also: Permission) -> ModuleInfo {
    module.menu = match module.menu {
        Some(mut entry) => {
            entry.also = Some(also);
            Some(entry)
        }
        None => None,
    };
    module
}

pub static CATALOG: [ModuleInfo; 33] = [
    with_menu(
        info(
            ModuleId::Promo,
            ModuleGroup::Sales,
            "Промокоды",
            "Скидки, бесплатные дни и лимиты использований",
            "Админка · бот · кабинет",
            true,
        ),
        "Промокоды",
        "percent",
        2,
        Permission::Promo,
    ),
    with_menu(
        info(
            ModuleId::Gifts,
            ModuleGroup::Sales,
            "Подарочные подписки",
            "Клиент покупает подписку другу и получает код",
            "Админка · бот · кабинет · мини-приложение",
            false,
        ),
        "Подарки",
        "gift",
        4,
        Permission::Gifts,
    ),
    info(
        ModuleId::Options,
        ModuleGroup::Sales,
        "Доп. опции",
        "Докупка устройств и трафика к подписке",
        "Тарифы · бот · кабинет · мини-приложение",
        true,
    ),
    with_menu(
        info(
            ModuleId::Broadcast,
            ModuleGroup::Marketing,
            "Рассылки",
            "Разовые и автоматические сообщения в бот и на почту",
            "Админка",
            true,
        ),
        "Рассылки",
        "send",
        1,
        Permission::Broadcast,
    ),
    with_menu(
        info(
            ModuleId::Referral,
            ModuleGroup::Marketing,
            "Рефералы",
            "Бонусы за приглашённых друзей и вывод денег",
            "Админка · бот · кабинет",
            true,
        ),
        "Рефералы",
        "share",
        3,
        Permission::Withdrawals,
    ),
    info(
        ModuleId::Promolinks,
        ModuleGroup::Marketing,
        "Промо-ссылки",
        "Бесплатная подписка по ссылке через бота: сквад, срок, трафик, лимит активаций",
        "Админка · бот",
        false,
    ),
    with_menu(
        info(
            ModuleId::Utm,
            ModuleGroup::Marketing,
            "UTM-метки",
            "Ссылки с метками для рекламы и цифры по ним: переходы, регистрации, оплаты",
            "Админка · бот · сайт · мини-приложение",
            true,
        ),
        "UTM-метки",
        "flag",
        7,
        Permission::Utm,
    ),
    with_menu(
        info(
            ModuleId::Contests,
            ModuleGroup::Marketing,
            "Конкурсы",
            "Розыгрыши среди клиентов с напоминаниями",
            "Админка · бот",
            false,
        ),
        "Конкурсы",
        "trophy",
        5,
        Permission::Contests,
    ),
    info(
        ModuleId::Roulette,
        ModuleGroup::Marketing,
        "Рулетка",
        "Призы за вращение в мини-приложении",
        "Мини-приложение",
        false,
    ),
    info(
        ModuleId::Mail,
        ModuleGroup::Support,
        "Почта",
        "Письма о продлении, чеки и вход по email",
        "Бот · кабинет",
        true,
    ),
    ModuleInfo {
        needs_api_key: true,
        ..info(
            ModuleId::Ai,
            ModuleGroup::Support,
            "ИИ-чат поддержки",
            "Отвечает клиентам в чате на сайте и в мини-приложении через выбранную нейросеть: Groq, Gemini, DeepSeek, OpenRouter, OpenAI, Claude или свой адрес. Сложное передаёт оператору",
            "Поддержка · кабинет · мини-приложение",
            false,
        )
    },
    info(
        ModuleId::Antibot,
        ModuleGroup::Protection,
        "Антибот",
        "Отсекает фейковые регистрации и накрутки",
        "Клиенты",
        true,
    ),
    info(
        ModuleId::Limits,
        ModuleGroup::Protection,
        "Лимиты трафика",
        "Предупреждает или блокирует тех, кто качает слишком много",
        "Клиенты · инфраструктура",
        false,
    ),
    or_with(
        with_menu(
            info(
                ModuleId::Analytics,
                ModuleGroup::Accounting,
                "Бизнес-аналитика",
                "Деньги, клиенты, удержание, платёжки, источники, тарифы, экономика, инфраструктура и поддержка",
                "Админка",
                false,
            ),
            "Аналитика",
            "chart",
            6,
            Permission::Money,
        ),
        Permission::Infrastructure,
    ),
    info(
        ModuleId::Landing,
        ModuleGroup::Site,
        "Лендинг",
        "Страница сервиса на своём домене",
        "Сайт",
        true,
    ),
    info(
        ModuleId::Oauth,
        ModuleGroup::Site,
        "Вход через Google, Apple и Яндекс",
        "Кнопки входа в кабинет",
        "Кабинет",
        false,
    ),
    info(
        ModuleId::TicketFiles,
        ModuleGroup::Support,
        "Файлы в обращениях",
        "Клиенты и поддержка прикладывают к сообщениям фото, PDF и текстовые файлы",
        "Поддержка · бот · кабинет · мини-приложение",
        true,
    ),
    info(
        ModuleId::Reach,
        ModuleGroup::Protection,
        "Проверка из РФ",
        "Проверяет через прокси в России, открываются ли ноды, и сообщает о блокировке и разблокировке",
        "Уведомления · аналитика",
        false,
    ),
    info(
        ModuleId::Webhooks,
        ModuleGroup::Support,
        "Вебхуки",
        "Отправляет события панели на ваши адреса: оплаты, новых клиентов, продления, обращения в поддержку",
        "Интеграции · CRM, n8n, свои скрипты",
        false,
    ),
    info(
        ModuleId::Domains,
        ModuleGroup::Protection,
        "Домены и сертификаты",
        "Раз в сутки проверяет TLS-сертификаты и сроки регистрации доменов панели, подписки и хостов Remnawave и заранее предупреждает об окончании",
        "Инфраструктура · уведомления",
        false,
    ),
    info(
        ModuleId::SupportQueue,
        ModuleGroup::Support,
        "Очередь и SLA",
        "Срок ответа клиенту и просрочка в списке обращений, «Взять себе» и «Перехватить», кто сейчас смотрит обращение, заготовки по «/» и продление на свой срок рядом с перепиской",
        "Поддержка · уведомления",
        false,
    ),
    with_menu(
        info(
            ModuleId::Automations,
            ModuleGroup::Protection,
            "Автоматизации",
            "Правила «событие → условия → действие»: уведомить администраторов, выключить подписку или перевести в сквад. Цепочки шагов, пробный прогон и журнал",
            "Админка · клиенты · уведомления",
            false,
        ),
        "Автоматизации",
        "zap",
        8,
        Permission::Modules,
    ),
    info(
        ModuleId::AlertChannels,
        ModuleGroup::Support,
        "Каналы уведомлений",
        "Присылает уведомления панели в группу менеджеров в Telegram, в Discord, Slack, на почту и на ваш вебхук, у каждого канала свой набор и тихие часы",
        "Уведомления · группа Telegram, Discord, Slack, почта, вебхук",
        false,
    ),
    info(
        ModuleId::ServerFinance,
        ModuleGroup::Accounting,
        "Финансы серверов",
        "Напоминания об оплате серверов, срок оплаты ноды, прочие расходы, балансы у хостеров по API и себестоимость нод",
        "Инфраструктура · аналитика · уведомления",
        false,
    ),
    info(
        ModuleId::AppApi,
        ModuleGroup::Site,
        "API для своего приложения",
        "Вход без регистрации по номеру устройства с пробным периодом, тарифы, оплата и личный кабинет для вашего мобильного приложения",
        "Мобильное приложение",
        false,
    ),
    info(
        ModuleId::Servers,
        ModuleGroup::Protection,
        "Мониторинг серверов",
        "Нагрузка, диск и сеть нод и других ваших серверов, предупреждения «не на связи» и «под атакой». Показатели присылает небольшой агент, он ставится одной командой",
        "Инфраструктура · уведомления",
        false,
    ),
    info(
        ModuleId::Torrents,
        ModuleGroup::Protection,
        "Торренты",
        "Показывает, у кого из клиентов ноды заметили торренты: отчёты плагина Torrent Blocker из Remnawave. По желанию пишет клиенту и выключает подписку на время",
        "Клиенты",
        false,
    ),
    info(
        ModuleId::Antishare,
        ModuleGroup::Protection,
        "Анти-шаринг",
        "Находит подписки, которыми пользуются посторонние: слишком много сетей сразу, разные страны, одно устройство у нескольких клиентов. По желанию предупреждает клиента, сбрасывает подключения и выключает подписку на время. Показывает, из каких стран подключаются клиенты. Собирает IP-адреса клиентов, упомяните это в политике конфиденциальности",
        "Клиенты",
        false,
    ),
    info(
        ModuleId::Blocks,
        ModuleGroup::Protection,
        "Блокировки",
        "Закрывает IP-адрес на нодах Remnawave: на час, на неделю или без срока. Ведёт список нежелательных устройств и сообщает, если такое появилось у клиента",
        "Клиенты",
        false,
    ),
    with_menu(
        info(
            ModuleId::Leaving,
            ModuleGroup::Marketing,
            "Опросы",
            "Спрашивает клиентов в боте, кабинете и мини-приложении: почему не продлили подписку, как им поддержка или первый месяц. Свои вопросы и варианты ответов, итоги по долям, выгрузка в таблицу",
            "Админка · бот · кабинет · аналитика",
            false,
        ),
        "Опросы",
        "clipboard-list",
        9,
        Permission::ClientsRead,
    ),
    with_menu(
        info(
            ModuleId::StatsBot,
            ModuleGroup::Marketing,
            "Бот статистики",
            "Рекламный партнёр пишет боту период и источник и получает файл Excel: сколько людей пришло по его меткам, попробовали, подключились и оплатили. Чужих источников не видит",
            "Админка · бот",
            false,
        ),
        "Бот статистики",
        "file",
        10,
        Permission::Utm,
    ),
    info(
        ModuleId::Clerk,
        ModuleGroup::Site,
        "Вход через Clerk",
        "Форма Clerk на странице входа в кабинет: почта с кодом, Google, Apple и другие способы, которые включены в Clerk",
        "Кабинет",
        false,
    ),
    with_menu(
        info(
            ModuleId::Carryover,
            ModuleGroup::Marketing,
            "Перенос подписки",
            "Клиент из другого сервиса присылает заявку со скриншотами оплаченной подписки, оператор одобряет и выдаёт оставшиеся дни",
            "Админка · кабинет · мини-приложение",
            false,
        ),
        "Перенос подписок",
        "refresh",
        11,
        Permission::Modules,
    ),
];

impl ModuleId {
    pub const ALL: [ModuleId; 33] = [
        ModuleId::Promo,
        ModuleId::Gifts,
        ModuleId::Options,
        ModuleId::Broadcast,
        ModuleId::Referral,
        ModuleId::Promolinks,
        ModuleId::Utm,
        ModuleId::Contests,
        ModuleId::Roulette,
        ModuleId::Mail,
        ModuleId::Ai,
        ModuleId::Antibot,
        ModuleId::Limits,
        ModuleId::Analytics,
        ModuleId::Landing,
        ModuleId::Oauth,
        ModuleId::TicketFiles,
        ModuleId::Reach,
        ModuleId::Webhooks,
        ModuleId::Domains,
        ModuleId::SupportQueue,
        ModuleId::Automations,
        ModuleId::AlertChannels,
        ModuleId::ServerFinance,
        ModuleId::AppApi,
        ModuleId::Servers,
        ModuleId::Torrents,
        ModuleId::Antishare,
        ModuleId::Blocks,
        ModuleId::Leaving,
        ModuleId::StatsBot,
        ModuleId::Clerk,
        ModuleId::Carryover,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ModuleId::Promo => "promo",
            ModuleId::Gifts => "gifts",
            ModuleId::Options => "options",
            ModuleId::Broadcast => "broadcast",
            ModuleId::Referral => "referral",
            ModuleId::Promolinks => "promolinks",
            ModuleId::Utm => "utm",
            ModuleId::Contests => "contests",
            ModuleId::Roulette => "roulette",
            ModuleId::Mail => "mail",
            ModuleId::Ai => "ai",
            ModuleId::Antibot => "antibot",
            ModuleId::Limits => "limits",
            ModuleId::Analytics => "analytics",
            ModuleId::Landing => "landing",
            ModuleId::Oauth => "oauth",
            ModuleId::TicketFiles => "ticket_files",
            ModuleId::Reach => "reach",
            ModuleId::Webhooks => "webhooks",
            ModuleId::Domains => "domains",
            ModuleId::SupportQueue => "support_queue",
            ModuleId::Automations => "automations",
            ModuleId::AlertChannels => "alert_channels",
            ModuleId::ServerFinance => "server_finance",
            ModuleId::AppApi => "app_api",
            ModuleId::Servers => "servers",
            ModuleId::Torrents => "torrents",
            ModuleId::Antishare => "antishare",
            ModuleId::Blocks => "blocks",
            ModuleId::Leaving => "leaving",
            ModuleId::StatsBot => "stats_bot",
            ModuleId::Clerk => "clerk",
            ModuleId::Carryover => "carryover",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        ModuleId::ALL
            .into_iter()
            .find(|m| m.as_str() == value)
            .ok_or_else(|| DomainError::unknown("module", value))
    }

    pub fn info(self) -> &'static ModuleInfo {
        &CATALOG[self as usize]
    }

    pub fn available_in(self, currency: Currency) -> bool {
        self.info()
            .only_currency
            .is_none_or(|only| only == currency)
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreFeature {
    ClientsAndSubscriptions,
    TariffsAndTrial,
    PaymentsAndAutorenew,
    Support,
    NodesAndSquads,
    BotCabinetMiniapp,
    SettingsAndAccess,
}

impl CoreFeature {
    pub const ALL: [CoreFeature; 7] = [
        CoreFeature::ClientsAndSubscriptions,
        CoreFeature::TariffsAndTrial,
        CoreFeature::PaymentsAndAutorenew,
        CoreFeature::Support,
        CoreFeature::NodesAndSquads,
        CoreFeature::BotCabinetMiniapp,
        CoreFeature::SettingsAndAccess,
    ];

    pub const fn title_ru(self) -> &'static str {
        match self {
            CoreFeature::ClientsAndSubscriptions => "Клиенты и подписки",
            CoreFeature::TariffsAndTrial => "Тарифы и пробный период",
            CoreFeature::PaymentsAndAutorenew => "Платежи и автопродление",
            CoreFeature::Support => "Поддержка",
            CoreFeature::NodesAndSquads => "Ноды и сквады Remnawave",
            CoreFeature::BotCabinetMiniapp => "Бот, кабинет и мини-приложение",
            CoreFeature::SettingsAndAccess => "Настройки и доступы",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn каталог_совпадает_с_перечнем() {
        for (i, id) in ModuleId::ALL.iter().enumerate() {
            assert_eq!(CATALOG[i].id, *id);
            assert_eq!(id.info().id, *id);
            assert_eq!(ModuleId::parse(id.as_str()).unwrap(), *id);
        }
    }

    #[test]
    fn умолчания_как_в_макете_модулей() {
        let on: Vec<&str> = CATALOG
            .iter()
            .filter(|m| m.enabled_by_default)
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            on,
            [
                "promo",
                "options",
                "broadcast",
                "referral",
                "utm",
                "mail",
                "antibot",
                "landing",
                "ticket_files"
            ]
        );
    }

    #[test]
    fn меню_модулей_в_нужном_порядке() {
        let mut menu: Vec<(u8, &str)> = CATALOG
            .iter()
            .filter_map(|m| m.menu.map(|e| (e.order, e.label)))
            .collect();
        menu.sort();
        let labels: Vec<&str> = menu.into_iter().map(|(_, l)| l).collect();
        assert_eq!(
            labels,
            [
                "Рассылки",
                "Промокоды",
                "Рефералы",
                "Подарки",
                "Конкурсы",
                "Аналитика",
                "UTM-метки",
                "Автоматизации",
                "Опросы",
                "Бот статистики",
                "Перенос подписок"
            ]
        );
    }
}
