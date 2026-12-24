use crate::client::Locale;
use crate::recipient;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const TEXT_MAX: usize = 4096;
pub const CAPTION_MAX: usize = 1024;
pub const BUTTON_MAX: usize = 64;
pub const EMOJI_ID_MAX: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Menu,
    Subscription,
    Connect,
    Devices,
    Buy,
    Payment,
    Balance,
    Support,
    Promo,
    Referral,
    Options,
    Gifts,
    PromoLinks,
    Contests,
    Login,
    Documents,
    Channel,
    Notify,
    Common,
}

impl Section {
    pub const ALL: [Section; 19] = [
        Section::Menu,
        Section::Subscription,
        Section::Connect,
        Section::Devices,
        Section::Buy,
        Section::Payment,
        Section::Balance,
        Section::Support,
        Section::Promo,
        Section::Referral,
        Section::Options,
        Section::Gifts,
        Section::PromoLinks,
        Section::Contests,
        Section::Login,
        Section::Documents,
        Section::Channel,
        Section::Notify,
        Section::Common,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Menu => "Главное меню",
            Section::Subscription => "Подписка",
            Section::Connect => "Подключение",
            Section::Devices => "Устройства",
            Section::Buy => "Покупка",
            Section::Payment => "Счёт и оплата",
            Section::Balance => "Баланс",
            Section::Support => "Поддержка",
            Section::Promo => "Промокод",
            Section::Referral => "Пригласить друга",
            Section::Options => "Доп. устройства",
            Section::Gifts => "Подарки",
            Section::PromoLinks => "Промо-ссылки",
            Section::Contests => "Конкурсы",
            Section::Login => "Вход в кабинет",
            Section::Documents => "Документы",
            Section::Channel => "Подписка на канал",
            Section::Notify => "Уведомления",
            Section::Common => "Общие кнопки",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Section::Menu => "menu",
            Section::Subscription => "subscription",
            Section::Connect => "connect",
            Section::Devices => "devices",
            Section::Buy => "buy",
            Section::Payment => "payment",
            Section::Balance => "balance",
            Section::Support => "support",
            Section::Promo => "promo",
            Section::Referral => "referral",
            Section::Options => "options",
            Section::Gifts => "gifts",
            Section::PromoLinks => "promo_links",
            Section::Contests => "contests",
            Section::Login => "login",
            Section::Documents => "documents",
            Section::Channel => "channel",
            Section::Notify => "notify",
            Section::Common => "common",
        }
    }

    pub fn image(self) -> Option<ImageSlot> {
        match self {
            Section::Menu => Some(ImageSlot::Menu),
            Section::Subscription | Section::Connect | Section::Devices => {
                Some(ImageSlot::Subscription)
            }
            Section::Buy | Section::Payment => Some(ImageSlot::Buy),
            Section::Balance => Some(ImageSlot::Balance),
            Section::Support => Some(ImageSlot::Support),
            Section::Promo => Some(ImageSlot::Promo),
            Section::Referral => Some(ImageSlot::Referral),
            Section::Options => Some(ImageSlot::Options),
            Section::Gifts => Some(ImageSlot::Buy),
            Section::PromoLinks => Some(ImageSlot::Promo),
            Section::Contests
            | Section::Login
            | Section::Documents
            | Section::Channel
            | Section::Notify
            | Section::Common => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageSlot {
    Common,
    Menu,
    Subscription,
    Buy,
    Balance,
    Support,
    Promo,
    Referral,
    Options,
}

impl ImageSlot {
    pub const ALL: [ImageSlot; 9] = [
        ImageSlot::Common,
        ImageSlot::Menu,
        ImageSlot::Subscription,
        ImageSlot::Buy,
        ImageSlot::Balance,
        ImageSlot::Support,
        ImageSlot::Promo,
        ImageSlot::Referral,
        ImageSlot::Options,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ImageSlot::Common => "common",
            ImageSlot::Menu => "menu",
            ImageSlot::Subscription => "subscription",
            ImageSlot::Buy => "buy",
            ImageSlot::Balance => "balance",
            ImageSlot::Support => "support",
            ImageSlot::Promo => "promo",
            ImageSlot::Referral => "referral",
            ImageSlot::Options => "options",
        }
    }

    pub fn parse(raw: &str) -> Option<ImageSlot> {
        ImageSlot::ALL.into_iter().find(|s| s.as_str() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            ImageSlot::Common => "Общая картинка",
            ImageSlot::Menu => "Главное меню",
            ImageSlot::Subscription => "Подписка и устройства",
            ImageSlot::Buy => "Покупка и оплата",
            ImageSlot::Balance => "Баланс",
            ImageSlot::Support => "Поддержка",
            ImageSlot::Promo => "Промокод",
            ImageSlot::Referral => "Пригласить друга",
            ImageSlot::Options => "Доп. устройства",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    #[default]
    Common,
    Own,
    Off,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagesConfig {
    #[serde(default)]
    pub sections: BTreeMap<ImageSlot, ImageMode>,
}

impl ImagesConfig {
    pub fn mode(&self, slot: ImageSlot) -> ImageMode {
        self.sections.get(&slot).copied().unwrap_or_default()
    }

    pub fn resolve(
        &self,
        section: Section,
        has_image: impl Fn(ImageSlot) -> bool,
    ) -> Option<ImageSlot> {
        let slot = section.image()?;
        match self.mode(slot) {
            ImageMode::Off => None,
            ImageMode::Own if has_image(slot) => Some(slot),
            ImageMode::Own | ImageMode::Common => {
                has_image(ImageSlot::Common).then_some(ImageSlot::Common)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Text,
    Button,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Var {
    pub name: &'static str,
    pub hint: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub key: &'static str,
    pub section: Section,
    pub kind: EntryKind,
    pub label: &'static str,
    pub default: &'static str,
    pub vars: &'static [Var],
    pub optional: bool,
    pub extra: bool,
}

pub static COMMON: [Var; 2] = [
    Var {
        name: recipient::ID,
        hint: "номер клиента в Telegram",
    },
    Var {
        name: recipient::USER,
        hint: "ник в Telegram, без ника — имя",
    },
];

impl Entry {
    pub fn can_hide(&self) -> bool {
        self.optional || self.extra
    }

    pub fn all_vars(&self) -> impl Iterator<Item = &'static Var> + Clone + use<> {
        let own = self.vars;
        let common: &'static [Var] = match self.kind {
            EntryKind::Text => &COMMON,
            EntryKind::Button => &[],
        };
        own.iter().chain(
            common
                .iter()
                .filter(move |var| !own.iter().any(|taken| taken.name == var.name)),
        )
    }
}

const fn text(
    key: &'static str,
    section: Section,
    label: &'static str,
    default: &'static str,
    vars: &'static [Var],
) -> Entry {
    Entry {
        key,
        section,
        kind: EntryKind::Text,
        label,
        default,
        vars,
        optional: false,
        extra: false,
    }
}

const fn line(
    key: &'static str,
    section: Section,
    label: &'static str,
    default: &'static str,
    vars: &'static [Var],
) -> Entry {
    Entry {
        key,
        section,
        kind: EntryKind::Text,
        label,
        default,
        vars,
        optional: true,
        extra: false,
    }
}

const fn button(
    key: &'static str,
    section: Section,
    label: &'static str,
    default: &'static str,
    vars: &'static [Var],
) -> Entry {
    Entry {
        key,
        section,
        kind: EntryKind::Button,
        label,
        default,
        vars,
        optional: false,
        extra: false,
    }
}

const fn hideable_with(
    key: &'static str,
    section: Section,
    label: &'static str,
    default: &'static str,
    vars: &'static [Var],
) -> Entry {
    Entry {
        key,
        section,
        kind: EntryKind::Button,
        label,
        default,
        vars,
        optional: true,
        extra: false,
    }
}

const fn hideable(
    key: &'static str,
    section: Section,
    label: &'static str,
    default: &'static str,
) -> Entry {
    Entry {
        key,
        section,
        kind: EntryKind::Button,
        label,
        default,
        vars: &[],
        optional: true,
        extra: false,
    }
}

const fn extra(
    key: &'static str,
    section: Section,
    label: &'static str,
    default: &'static str,
) -> Entry {
    Entry {
        key,
        section,
        kind: EntryKind::Button,
        label,
        default,
        vars: &[],
        optional: false,
        extra: true,
    }
}

const BRAND: Var = Var {
    name: "brand",
    hint: "название сервиса",
};
const NAME: Var = Var {
    name: "name",
    hint: "имя клиента в Telegram",
};
const TARIFF: Var = Var {
    name: "tariff",
    hint: "название тарифа",
};
const SUB_LIST_VARS: &[Var] = &[
    SUB_INDEX,
    Var {
        name: "tariff",
        hint: "название с номером, как в меню",
    },
    Var {
        name: "plan",
        hint: "название тарифа без номера",
    },
    Var {
        name: "icon",
        hint: "эмодзи в начале названия тарифа",
    },
    STATUS,
    MARK,
    Var {
        name: "status_emoji",
        hint: "✅ для действующей подписки, ❌ для остальных",
    },
    Var {
        name: "days_left",
        hint: "остаток дней числом",
    },
    DATE,
    Var {
        name: "date_full",
        hint: "дата окончания в формате ДД.ММ.ГГГГ",
    },
    Var {
        name: "remaining",
        hint: "оставшиеся дни или статус, например «истекла»",
    },
    Var {
        name: "validity",
        hint: "оставшиеся дни и дата окончания либо ❌ и статус",
    },
    USED,
    LIMIT,
    Var {
        name: "available",
        hint: "оставшийся трафик",
    },
    Var {
        name: "usage",
        hint: "« | использовано/лимит» только для действующей подписки с лимитом",
    },
];

const SUB_INDEX: Var = Var {
    name: "sub_index",
    hint: "номер подписки, как в меню бота",
};
const LOCATIONS: Var = Var {
    name: "locations",
    hint: "текст «Локации» из тарифа подписки",
};
const STATUS: Var = Var {
    name: "status",
    hint: "состояние подписки словом",
};
const MARK: Var = Var {
    name: "mark",
    hint: "🟢 — подписка работает, 🔴 — нет",
};
const DATE: Var = Var {
    name: "date",
    hint: "дата",
};
const TRAFFIC_TOTAL: Var = Var {
    name: "total",
    hint: "весь трафик нового тарифа вместе с остатком",
};
const PACKAGE_TRAFFIC: Var = Var {
    name: "traffic",
    hint: "выбранный объём трафика с единицей измерения или «без лимита»",
};
const PAID_DEVICES: Var = Var {
    name: "devices",
    hint: "всего устройств по подписке или количество докупаемых устройств",
};
const PAY_TOTAL: Var = Var {
    name: "total",
    hint: "итог к оплате по выбранному способу, со скидками и доплатами",
};
const LEFTOVER: Var = Var {
    name: "traffic",
    hint: "неизрасходованный трафик",
};
const CURRENT: Var = Var {
    name: "current",
    hint: "тариф текущей подписки",
};
const DAYS: Var = Var {
    name: "days",
    hint: "число дней со словом",
};
const USED: Var = Var {
    name: "used",
    hint: "израсходовано трафика",
};
const LIMIT: Var = Var {
    name: "limit",
    hint: "лимит",
};
const RESET: Var = Var {
    name: "reset",
    hint: "когда обновится трафик",
};
const COUNT: Var = Var {
    name: "count",
    hint: "количество",
};
const LATER: Var = Var {
    name: "later",
    hint: "число устройств после этой даты",
};
const URL: Var = Var {
    name: "url",
    hint: "ссылка",
};
const ERROR: Var = Var {
    name: "error",
    hint: "текст ошибки",
};
const LEFT_TRAFFIC: Var = Var {
    name: "left",
    hint: "сколько осталось",
};
const QUOTAS: Var = Var {
    name: "quotas",
    hint: "квоты на серверы: сколько израсходовано и когда обновятся",
};
const CHECKED: Var = Var {
    name: "time",
    hint: "когда проверяли расход",
};
const TITLE: Var = Var {
    name: "title",
    hint: "название",
};
const CHANNEL: Var = Var {
    name: "channel",
    hint: "название канала",
};
const NUMBER: Var = Var {
    name: "n",
    hint: "порядковый номер",
};
const DETAILS: Var = Var {
    name: "details",
    hint: "система и приложение",
};
const AMOUNT: Var = Var {
    name: "amount",
    hint: "сумма",
};
const AUTOPAY_TERMS: Var = Var {
    name: "terms",
    hint: "сумма, период и как отключить",
};
const PAY_PROVIDER: Var = Var {
    name: "provider",
    hint: "платёжная система, например Lava.top",
};
const TOPUP_BONUS: Var = Var {
    name: "bonus",
    hint: "бонус за пополнение",
};
const TOTAL_BONUS: Var = Var {
    name: "total",
    hint: "сумма вместе с бонусом",
};
const EMAIL_BONUS: Var = Var {
    name: "bonus",
    hint: "бонус за привязку почты",
};
const CHANNEL_BONUS: Var = Var {
    name: "bonus",
    hint: "бонус за подписку на канал",
};
const TELEGRAM_BONUS: Var = Var {
    name: "bonus",
    hint: "бонус за привязку Telegram",
};
const PRICE: Var = Var {
    name: "price",
    hint: "цена",
};
const PER_MONTH: Var = Var {
    name: "per_month",
    hint: "цена в месяц",
};
const SAVINGS: Var = Var {
    name: "savings",
    hint: "выгода в процентах",
};
const CATEGORY: Var = Var {
    name: "category",
    hint: "название категории",
};
const INCLUDED: Var = Var {
    name: "included",
    hint: "устройств в тарифе",
};
const WAS: Var = Var {
    name: "was",
    hint: "сколько устройств сейчас",
};
const LABEL: Var = Var {
    name: "label",
    hint: "что оплачивается",
};
const TOTAL: Var = Var {
    name: "total",
    hint: "итого",
};
const GIFT_FULL: Var = Var {
    name: "full",
    hint: "цена без скидки",
};
const DISCOUNT_LINE: Var = Var {
    name: "discount",
    hint: "промокод или акция и размер скидки",
};
const DISCOUNT_SUM: Var = Var {
    name: "amount",
    hint: "сумма скидки со знаком минус",
};
const STARS: Var = Var {
    name: "stars",
    hint: "цена в звёздах",
};
const METHOD: Var = Var {
    name: "method",
    hint: "способ оплаты",
};
const HINT: Var = Var {
    name: "hint",
    hint: "пояснение к способу оплаты",
};
const MISSING: Var = Var {
    name: "missing",
    hint: "сколько не хватает",
};
const BALANCE: Var = Var {
    name: "balance",
    hint: "сумма на балансе",
};
const WHAT: Var = Var {
    name: "what",
    hint: "что оплачивается",
};
const EXAMPLE: Var = Var {
    name: "example",
    hint: "пример суммы",
};
const ID: Var = Var {
    name: "id",
    hint: "номер",
};
const MEGABYTES: Var = Var {
    name: "mb",
    hint: "предельный размер файла, МБ",
};
const CODE: Var = Var {
    name: "code",
    hint: "промокод",
};
const PERCENT: Var = Var {
    name: "percent",
    hint: "процент с оплат друга",
};
const LEVEL2_PERCENT: Var = Var {
    name: "percent",
    hint: "процент с оплат тех, кого пригласят друзья",
};
const LEVEL3_PERCENT: Var = Var {
    name: "percent",
    hint: "процент с оплат тех, кого пригласят друзья друзей",
};
const WITHDRAW_MIN: Var = Var {
    name: "min_withdrawal",
    hint: "наименьшая сумма вывода",
};
const FIRST_PERCENT: Var = Var {
    name: "first_percent",
    hint: "процент с первых оплат друга",
};
const FIRST_PAYMENTS: Var = Var {
    name: "first_payments",
    hint: "сколько первых оплат, например «первая оплата» или «первые 3 оплаты»",
};
const FRIEND_BONUS: Var = Var {
    name: "friend_bonus",
    hint: "бонус приглашённому, например «20% на баланс с первой оплаты»",
};
const FRIEND_DISCOUNT: Var = Var {
    name: "friend_discount",
    hint: "скидка приглашённому, например «10% на первые 3 оплаты подписки»",
};
const WELCOME_LEFT: Var = Var {
    name: "left",
    hint: "сколько оплат с бонусом осталось, со словом",
};
static REFERRAL_SCREEN: [Var; 21] = [
    Var {
        name: "percent1",
        hint: "процент с оплат тех, кто пришёл по ссылке",
    },
    FIRST_PERCENT,
    FIRST_PAYMENTS,
    FRIEND_BONUS,
    FRIEND_DISCOUNT,
    Var {
        name: "invited1",
        hint: "сколько человек пришло по ссылке",
    },
    Var {
        name: "buyers",
        hint: "сколько из них купили подписку",
    },
    Var {
        name: "income1",
        hint: "доход с их оплат",
    },
    Var {
        name: "percent2",
        hint: "процент второго уровня",
    },
    Var {
        name: "invited2",
        hint: "сколько человек на втором уровне",
    },
    Var {
        name: "income2",
        hint: "доход со второго уровня",
    },
    Var {
        name: "percent3",
        hint: "процент третьего уровня",
    },
    Var {
        name: "invited3",
        hint: "сколько человек на третьем уровне",
    },
    Var {
        name: "income3",
        hint: "доход с третьего уровня",
    },
    Var {
        name: "earned",
        hint: "заработано за всё время",
    },
    Var {
        name: "withdrawn",
        hint: "выведено",
    },
    Var {
        name: "transferred",
        hint: "переведено на основной баланс",
    },
    Var {
        name: "balance",
        hint: "сейчас на реферальном балансе",
    },
    WITHDRAW_MIN,
    Var {
        name: "bot_link",
        hint: "ссылка-приглашение в бота",
    },
    Var {
        name: "site_link",
        hint: "ссылка-приглашение на сайт",
    },
];
const REFERRAL_NAME: Var = Var {
    name: "referral",
    hint: "ник, почта или имя друга",
};
const REFERRAL_PAYMENT: Var = Var {
    name: "payment",
    hint: "сумма покупки друга",
};
const REFERRAL_PERCENT: Var = Var {
    name: "percent",
    hint: "процент вознаграждения",
};
const REFERRAL_LEVEL: Var = Var {
    name: "level",
    hint: "уровень реферала: 1, 2 или 3",
};
static REFERRAL_PAID: [Var; 5] = [
    AMOUNT,
    REFERRAL_NAME,
    REFERRAL_PAYMENT,
    REFERRAL_PERCENT,
    REFERRAL_LEVEL,
];
const FRIEND_GIFT: Var = Var {
    name: "gift",
    hint: "подарок из настроек рефералов, например «30 дней к подписке» или «„Премиум“ на 30 дней»",
};
const LINK: Var = Var {
    name: "link",
    hint: "ссылка-приглашение",
};
const BANK: Var = Var {
    name: "bank",
    hint: "банк, который указал клиент",
};
const RECIPIENT: Var = Var {
    name: "recipient",
    hint: "имя получателя, которое указал клиент",
};
const CARD_TAIL: Var = Var {
    name: "card",
    hint: "последние 4 цифры карты",
};
const MINIMUM: Var = Var {
    name: "minimum",
    hint: "минимальная сумма вывода",
};
const EXTRA: Var = Var {
    name: "extra",
    hint: "докуплено устройств",
};
const CAN_ADD: Var = Var {
    name: "can_add",
    hint: "сколько ещё можно добавить",
};
const STEPS: Var = Var {
    name: "steps",
    hint: "ступени скидки: от скольких устройств и сколько процентов",
};
const GB: Var = Var {
    name: "gb",
    hint: "гигабайт в пакете",
};
const NOTE: Var = Var {
    name: "note",
    hint: "что будет с неизрасходованным остатком",
};
const TERM: Var = Var {
    name: "term",
    hint: "срок словами",
};
const GIFT_CODE: Var = Var {
    name: "code",
    hint: "код подарка",
};
const GIFT_LINK: Var = Var {
    name: "link",
    hint: "ссылка для друга",
};
const WHO: Var = Var {
    name: "who",
    hint: "аккаунт Telegram",
};
const IP: Var = Var {
    name: "ip",
    hint: "адрес, откуда вход",
};
const AGENT: Var = Var {
    name: "agent",
    hint: "браузер",
};
const BODY: Var = Var {
    name: "body",
    hint: "текст ответа",
};
const COMMENT: Var = Var {
    name: "comment",
    hint: "причина",
};
const SERVICE: Var = Var {
    name: "service",
    hint: "сервис из заявки на перенос",
};
const OPERATOR_NOTE: Var = Var {
    name: "comment",
    hint: "сообщение оператора",
};
const WHEN: Var = Var {
    name: "when",
    hint: "«Сегодня» или «На этой неделе»",
};
const PER: Var = Var {
    name: "per",
    hint: "«в сутки» или «в неделю»",
};
const UNTIL: Var = Var {
    name: "until",
    hint: "когда снимется ограничение",
};
const PROMOTION: Var = Var {
    name: "promotion",
    hint: "название акции",
};
const PROMO_PERCENT: Var = Var {
    name: "percent",
    hint: "скидка по акции в процентах",
};
const MINE_PERCENT: Var = Var {
    name: "percent",
    hint: "скидка по промокоду в процентах",
};
const DISCOUNT_PERCENT: Var = Var {
    name: "percent",
    hint: "личная скидка в процентах",
};
const DISCOUNT_TARIFFS: Var = Var {
    name: "tariffs",
    hint: "тарифы, на которые действует скидка",
};
const SALE_NAME: Var = Var {
    name: "promotion",
    hint: "название акции или «Личная скидка»",
};
const SALE_PERCENT: Var = Var {
    name: "percent",
    hint: "скидка по акции или личная скидка в процентах",
};
const SALE_UNTIL: Var = Var {
    name: "ends",
    hint: "до какого числа действует скидка, например «до 30 ноября»; пусто, если срока нет",
};
const FULL_PRICE: Var = Var {
    name: "full_price",
    hint: "цена без скидки",
};
const FULL_PER_MONTH: Var = Var {
    name: "full_per_month",
    hint: "цена в месяц без скидки",
};
const PRIZE: Var = Var {
    name: "prize",
    hint: "приз",
};
const PROVIDER: Var = Var {
    name: "provider",
    hint: "Google, Apple или Яндекс",
};
const ACCOUNT: Var = Var {
    name: "account",
    hint: "почта аккаунта Google, Apple или Яндекс",
};
const SITE: Var = Var {
    name: "site",
    hint: "адрес сайта",
};
const MASKED: Var = Var {
    name: "account",
    hint: "почта аккаунта, часть букв скрыта",
};
const WINNERS: Var = Var {
    name: "winners",
    hint: "число победителей",
};
const PLACE: Var = Var {
    name: "place",
    hint: "место победителя",
};
const PLACES: Var = Var {
    name: "places",
    hint: "места, например «2–3 места»",
};
const CONDITION: Var = Var {
    name: "condition",
    hint: "условие участия",
};
const HASH: Var = Var {
    name: "hash",
    hint: "отпечаток жеребьёвки",
};
const RESULT: Var = Var {
    name: "result",
    hint: "как выдан приз",
};
const REFUNDED_STARS: Var = Var {
    name: "stars",
    hint: "сколько звёзд вернули",
};
const PURCHASE: Var = Var {
    name: "label",
    hint: "за что платили",
};
const EMAIL: Var = Var {
    name: "email",
    hint: "адрес почты",
};
const MINUTES: Var = Var {
    name: "minutes",
    hint: "сколько действует код",
};
const CABINET: Var = Var {
    name: "url",
    hint: "адрес кабинета на сайте",
};
const OTHER_LINK: Var = Var {
    name: "url",
    hint: "временная ссылка для другого устройства",
};
const CONNECT_APP: Var = Var {
    name: "app",
    hint: "название приложения, а если магазинов несколько — и магазин",
};
const CONNECT_PLATFORM: Var = Var {
    name: "platform",
    hint: "устройство, например Windows",
};
const CONNECT_NAME: Var = Var {
    name: "name",
    hint: "название подписки",
};
const VARIANT: Var = Var {
    name: "variant",
    hint: "название варианта пробного периода",
};

use Section::*;

pub static CATALOG: &[Entry] = &[
    text(
        "menu.title",
        Menu,
        "Заголовок",
        "<b>{brand}</b>",
        &[BRAND, NAME, BALANCE],
    ),
    line(
        "menu.greeting",
        Menu,
        "Приветствие под заголовком",
        "",
        &[BRAND, NAME, BALANCE],
    ),
    line(
        "menu.no_subscription",
        Menu,
        "Если подписки нет",
        "Подписки пока нет.",
        &[BRAND, NAME, BALANCE],
    ),
    line(
        "menu.welcome_bonus",
        Menu,
        "Бонус приглашённому, пока нет подписки",
        "Бонус за приглашение: {friend_bonus}.",
        &[FRIEND_BONUS, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.friend_discount",
        Menu,
        "Скидка по приглашению, пока действует",
        "Скидка по приглашению: {friend_discount}.",
        &[FRIEND_DISCOUNT, BRAND, NAME, BALANCE],
    ),
    text(
        "menu.single",
        Menu,
        "Одна подписка: тариф и состояние",
        "\n<b>{tariff}</b> · {status}",
        &[TARIFF, STATUS, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_until",
        Menu,
        "Одна подписка: срок",
        "До {date}, осталось {days}",
        &[DATE, DAYS, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_ended",
        Menu,
        "Одна подписка: срок закончился",
        "Закончилась {date}",
        &[DATE, BRAND, NAME, BALANCE],
    ),
    text(
        "menu.single_grace",
        Menu,
        "Одна подписка: идёт отсрочка",
        "Отсрочка: срок закончился {date}. Продлите подписку, дни отсрочки войдут в новый срок",
        &[DATE, BRAND, NAME, BALANCE],
    ),
    text(
        "menu.single_grace_limited",
        Menu,
        "Одна подписка: отсрочка, работают только Telegram и оплата",
        "Отсрочка: срок закончился {date}. Пока работают только Telegram и оплата. Продлите подписку, чтобы вернуть полный доступ, дни отсрочки войдут в новый срок",
        &[DATE, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_traffic",
        Menu,
        "Одна подписка: трафик с лимитом",
        "Трафик: {used} из {limit}",
        &[USED, LIMIT, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_traffic_unlimited",
        Menu,
        "Одна подписка: трафик без лимита",
        "Трафик: без лимита",
        &[BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_quota",
        Menu,
        "Одна подписка: квота на серверы",
        "{title}: {used} из {limit} на {time}, обновится {date}",
        &[TITLE, USED, LIMIT, CHECKED, DATE, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_quota_cut",
        Menu,
        "Одна подписка: квота на серверы израсходована",
        "{title}: израсходовано {used} из {limit}, серверы вернутся {date}",
        &[TITLE, USED, LIMIT, CHECKED, DATE, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_devices",
        Menu,
        "Одна подписка: устройства",
        "Устройства: {count} из {limit}",
        &[COUNT, LIMIT, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.single_devices_limit",
        Menu,
        "Одна подписка: лимит устройств",
        "Устройств можно подключить: {limit}",
        &[LIMIT, BRAND, NAME, BALANCE],
    ),
    line(
        "menu.balance",
        Menu,
        "Баланс, если оплата с баланса включена",
        "Баланс: {balance}",
        &[BALANCE, BRAND, NAME],
    ),
    line(
        "menu.email_reminder",
        Menu,
        "Напоминание привязать почту",
        "\nПривяжите почту в разделе «Вход по почте»: с ней можно войти на сайт, даже если Telegram недоступен.",
        &[BRAND, NAME, BALANCE],
    ),
    line(
        "menu.email_reminder_bonus",
        Menu,
        "Напоминание привязать почту, с бонусом",
        "\nПривяжите почту в разделе «Вход по почте» — начислим {bonus} на баланс. С почтой можно войти на сайт, даже если Telegram недоступен.",
        &[EMAIL_BONUS, BRAND, NAME, BALANCE],
    ),
    text(
        "menu.module_unavailable",
        Menu,
        "Если экран внешнего модуля не открылся",
        "Раздел сейчас недоступен. Попробуйте через минуту.",
        &[],
    ),
    text(
        "menu.subscription",
        Menu,
        "Строка подписки, если их несколько",
        "{mark} {n}. {tariff}: {status}, до {date}",
        &[MARK, NUMBER, TARIFF, STATUS, DATE, BRAND, NAME, BALANCE],
    ),
    text(
        "menu.subscription_open",
        Menu,
        "Строка подписки без даты, если их несколько",
        "{mark} {n}. {tariff}: {status}",
        &[MARK, NUMBER, TARIFF, STATUS, BRAND, NAME, BALANCE],
    ),
    hideable(
        "menu.btn.subscription",
        Menu,
        "Кнопка «Подписка»",
        "Подписка",
    ),
    hideable(
        "menu.btn.connect",
        Menu,
        "Кнопка подключения в главном меню",
        "Подключиться",
    ),
    hideable(
        "menu.btn.trial",
        Menu,
        "Кнопка пробного периода",
        "Попробовать бесплатно",
    ),
    button(
        "menu.btn.trial_named",
        Menu,
        "Кнопка пробного периода, если каждый вариант даётся отдельно и остался один",
        "Попробовать «{variant}»",
        &[VARIANT],
    ),
    hideable(
        "menu.btn.buy",
        Menu,
        "Кнопка покупки, если подписки нет",
        "Купить подписку",
    ),
    hideable(
        "menu.btn.extend",
        Menu,
        "Кнопка продления",
        "Продлить или сменить тариф",
    ),
    hideable(
        "menu.btn.app",
        Menu,
        "Кнопка мини-приложения",
        "Открыть приложение",
    ),
    hideable("menu.btn.balance", Menu, "Кнопка «Баланс»", "Баланс"),
    hideable("menu.btn.promo", Menu, "Кнопка промокода", "Промокод"),
    hideable(
        "menu.btn.referral",
        Menu,
        "Кнопка приглашения друзей",
        "Пригласить друга",
    ),
    hideable("menu.btn.options", Menu, "Кнопка докупки", "Докупить"),
    hideable("menu.btn.contests", Menu, "Кнопка конкурсов", "Конкурсы"),
    hideable(
        "menu.btn.roulette",
        Menu,
        "Кнопка рулетки в мини-приложении",
        "Рулетка",
    ),
    hideable(
        "menu.btn.modules",
        Menu,
        "Кнопки внешних модулей (подписи в настройках главного меню)",
        "Модуль",
    ),
    hideable(
        "menu.btn.gifts",
        Menu,
        "Кнопка подарков",
        "Подарить подписку",
    ),
    hideable(
        "menu.btn.documents",
        Menu,
        "Кнопка «Документы»",
        "Документы",
    ),
    hideable("menu.btn.support", Menu, "Кнопка «Поддержка»", "Поддержка"),
    hideable(
        "menu.btn.email",
        Menu,
        "Кнопка «Вход по почте», если настроена «Почта» и открыт вход на сайт",
        "Вход по почте",
    ),
    hideable(
        "menu.btn.language",
        Menu,
        "Кнопка выбора языка, если включён английский",
        "Язык",
    ),
    text("lang.choose", Menu, "Выбор языка", "Выберите язык:", &[]),
    text(
        "status.active",
        Subscription,
        "Состояние: активна",
        "активна",
        &[],
    ),
    text(
        "status.trial",
        Subscription,
        "Состояние: пробный период",
        "пробный период",
        &[],
    ),
    text(
        "status.limited",
        Subscription,
        "Состояние: трафик закончился",
        "трафик закончился",
        &[],
    ),
    text(
        "status.expired",
        Subscription,
        "Состояние: истекла",
        "истекла",
        &[],
    ),
    text(
        "status.disabled",
        Subscription,
        "Состояние: заблокирована",
        "заблокирована",
        &[],
    ),
    text(
        "status.pending",
        Subscription,
        "Состояние: оформляется",
        "оформляется",
        &[],
    ),
    text(
        "sub.none",
        Subscription,
        "Если подписки нет",
        "Подписки пока нет.",
        &[],
    ),
    text(
        "sub.choose",
        Subscription,
        "Выбор из нескольких подписок",
        "Выберите подписку:",
        &[],
    ),
    line(
        "sub.list_item",
        Subscription,
        "Мои подписки: строка над кнопками для каждой подписки",
        "",
        SUB_LIST_VARS,
    ),
    button(
        "sub.btn.item",
        Subscription,
        "Кнопка подписки в списке",
        "{tariff} · до {date}",
        SUB_LIST_VARS,
    ),
    button(
        "sub.btn.item_open",
        Subscription,
        "Кнопка подписки без даты",
        "{tariff}",
        SUB_LIST_VARS,
    ),
    text(
        "sub.not_found",
        Subscription,
        "Подписка не найдена",
        "Подписка не найдена.",
        &[],
    ),
    text(
        "sub.title",
        Subscription,
        "Заголовок подписки",
        "<b>{tariff}</b> · {status}",
        &[TARIFF, STATUS],
    ),
    line(
        "sub.until",
        Subscription,
        "Срок",
        "До {date}, осталось {days}",
        &[DATE, DAYS],
    ),
    line(
        "sub.ended",
        Subscription,
        "Срок закончился",
        "Закончилась {date}",
        &[DATE],
    ),
    text(
        "sub.grace",
        Subscription,
        "Идёт отсрочка",
        "Отсрочка: срок закончился {date}. Продлите подписку, дни отсрочки войдут в новый срок",
        &[DATE],
    ),
    text(
        "sub.grace_limited",
        Subscription,
        "Идёт отсрочка, работают только Telegram и оплата",
        "Отсрочка: срок закончился {date}. Пока работают только Telegram и оплата. Продлите подписку, чтобы вернуть полный доступ, дни отсрочки войдут в новый срок",
        &[DATE],
    ),
    line(
        "sub.traffic",
        Subscription,
        "Трафик с лимитом",
        "Трафик: {used} из {limit}{reset}",
        &[USED, LIMIT, RESET],
    ),
    text(
        "sub.traffic_reset_date",
        Subscription,
        "Когда обновится трафик",
        ", обновится {date}",
        &[DATE],
    ),
    text(
        "sub.traffic_reset_payment",
        Subscription,
        "Трафик обновится при продлении",
        ", обновится при продлении",
        &[],
    ),
    line(
        "sub.traffic_unlimited",
        Subscription,
        "Трафик без лимита",
        "Трафик: без лимита",
        &[],
    ),
    line(
        "sub.quota",
        Subscription,
        "Квота на серверы",
        "{title}: {used} из {limit} на {time}, обновится {date}",
        &[TITLE, USED, LIMIT, CHECKED, DATE],
    ),
    line(
        "sub.quota_cut",
        Subscription,
        "Квота на серверы израсходована",
        "{title}: израсходовано {used} из {limit}, серверы вернутся {date}",
        &[TITLE, USED, LIMIT, CHECKED, DATE],
    ),
    line(
        "sub.devices",
        Subscription,
        "Устройства",
        "Устройства: {count} из {limit}",
        &[COUNT, LIMIT],
    ),
    line(
        "sub.devices_limit",
        Subscription,
        "Лимит устройств",
        "Устройств можно подключить: {limit}",
        &[LIMIT],
    ),
    line(
        "sub.autorenew_on",
        Subscription,
        "Автопродление включено",
        "Автопродление: включено",
        &[],
    ),
    line(
        "sub.autorenew_off",
        Subscription,
        "Автопродление выключено",
        "Автопродление: выключено",
        &[],
    ),
    text(
        "sub.link",
        Subscription,
        "Ссылка подписки",
        "\nСсылка подписки:\n<code>{url}</code>",
        &[URL],
    ),
    text(
        "sub.link_error",
        Subscription,
        "Ссылку не получить",
        "\nСсылку сейчас не получить. {error}",
        &[ERROR],
    ),
    hideable(
        "sub.btn.connect",
        Subscription,
        "Кнопка страницы подключения",
        "Открыть страницу подключения",
    ),
    hideable(
        "sub.btn.copy_link",
        Subscription,
        "Кнопка «Скопировать ссылку»",
        "Скопировать ссылку",
    ),
    hideable(
        "sub.btn.other_device",
        Subscription,
        "Кнопка «Подключить другое устройство»",
        "Подключить другое устройство",
    ),
    hideable(
        "sub.btn.devices",
        Subscription,
        "Кнопка «Устройства»",
        "Устройства",
    ),
    hideable(
        "sub.btn.locations",
        Subscription,
        "Кнопка «Локации»",
        "Локации",
    ),
    text(
        "sub.locations",
        Subscription,
        "Экран «Локации»",
        "<b>Локации</b>\n\n{locations}",
        &[LOCATIONS, TARIFF],
    ),
    hideable(
        "sub.btn.reissue",
        Subscription,
        "Кнопка новой ссылки",
        "Выпустить новую ссылку",
    ),
    hideable(
        "sub.btn.extend",
        Subscription,
        "Кнопка «Продлить»",
        "Продлить",
    ),
    hideable(
        "sub.btn.all",
        Subscription,
        "Кнопка «Все подписки»",
        "Все подписки",
    ),
    button(
        "sub.btn.buy",
        Subscription,
        "Кнопка покупки",
        "Купить подписку",
        &[],
    ),
    text(
        "sub.reissue_confirm",
        Subscription,
        "Подтверждение новой ссылки",
        "Старая ссылка перестанет работать, а с ней все устройства. Нужные устройства подключите заново по новой ссылке.",
        &[],
    ),
    button(
        "sub.btn.reissue_yes",
        Subscription,
        "Кнопка подтверждения новой ссылки",
        "Выпустить новую ссылку",
        &[],
    ),
    text(
        "sub.renewal_on",
        Subscription,
        "Автопродление через платёжку",
        "Автопродление: {provider} спишет {amount} около {date}",
        &[PAY_PROVIDER, AMOUNT, DATE],
    ),
    text(
        "sub.renewal_past_due",
        Subscription,
        "Платёжка не смогла списать продление",
        "Автопродление: {provider} не смогла списать {amount}. Если не спишет до конца срока, автопродление отключится",
        &[PAY_PROVIDER, AMOUNT],
    ),
    text(
        "sub.renewal_cancelling",
        Subscription,
        "Автопродление через платёжку отключается",
        "Автопродление: отключаем в {provider}",
        &[PAY_PROVIDER],
    ),
    hideable(
        "sub.btn.renewal_off",
        Subscription,
        "Кнопка отключения автопродления через платёжку",
        "Отключить автопродление",
    ),
    text(
        "sub.renewal_confirm",
        Subscription,
        "Подтверждение отключения автопродления через платёжку",
        "Отключить автопродление через {provider}? Больше списаний не будет, подписка доработает до {date}.",
        &[PAY_PROVIDER, DATE],
    ),
    button(
        "sub.btn.renewal_off_yes",
        Subscription,
        "Кнопка подтверждения отключения автопродления",
        "Отключить",
        &[],
    ),
    text(
        "sub.renewal_done",
        Subscription,
        "Автопродление через платёжку отключено",
        "Автопродление через {provider} отключено. Подписка действует до {date}.",
        &[PAY_PROVIDER, DATE],
    ),
    text(
        "sub.renewal_pending",
        Subscription,
        "Автопродление через платёжку ещё отключается",
        "Отключаем автопродление в {provider}. Если сразу не получится, панель повторит сама.",
        &[PAY_PROVIDER],
    ),
    text(
        "sub.reissued",
        Subscription,
        "Новая ссылка выпущена",
        "Новая ссылка подписки:\n<code>{url}</code>\nДобавьте её в приложение заново.",
        &[URL],
    ),
    text(
        "sub.trial_started",
        Subscription,
        "Пробный период оформляется",
        "Пробный период оформляется. Через минуту подписка появится в разделе «Подписка».",
        &[],
    ),
    text(
        "sub.trial_preparing",
        Subscription,
        "Пробный период ещё не готов",
        "Подписка готовится: пробный период оформляется, обычно это занимает меньше минуты.",
        &[],
    ),
    button(
        "sub.btn.refresh",
        Subscription,
        "Кнопка «Обновить»",
        "Обновить",
        &[],
    ),
    text(
        "sub.trial_confirm",
        Subscription,
        "Проверка перед пробным периодом",
        "Чтобы получить пробный период, подтвердите, что вы не робот: нажмите кнопку ниже.",
        &[],
    ),
    button(
        "sub.btn.trial_confirm",
        Subscription,
        "Кнопка «Я не робот»",
        "Я не робот",
        &[],
    ),
    text(
        "sub.trial_choose",
        Subscription,
        "Выбор варианта пробного периода",
        "<b>Выберите пробный период</b>",
        &[],
    ),
    text(
        "sub.trial_variant_line",
        Subscription,
        "Вариант пробного периода в списке",
        "{variant} — {days}, устройств: {count}, трафик: {limit}",
        &[VARIANT, DAYS, COUNT, LIMIT],
    ),
    text(
        "sub.trial_variant_unlimited",
        Subscription,
        "Вариант пробного периода без лимита трафика",
        "{variant} — {days}, устройств: {count}, трафик без лимита",
        &[VARIANT, DAYS, COUNT],
    ),
    button(
        "sub.btn.trial_variant",
        Subscription,
        "Кнопка варианта пробного периода",
        "{variant} · {days}",
        &[VARIANT, DAYS],
    ),
    text(
        "sub.trial_verify",
        Subscription,
        "Проверка капчей перед пробным периодом",
        "Чтобы получить пробный период, пройдите проверку «Я не робот». Она откроется по кнопке ниже, пробный период включится сразу после неё.",
        &[],
    ),
    button(
        "sub.btn.trial_verify",
        Subscription,
        "Кнопка страницы проверки",
        "Пройти проверку",
        &[],
    ),
    text(
        "sub.trial_verify_off",
        Subscription,
        "Проверка не открывается",
        "Пробный период сейчас недоступен: страница проверки не открывается. Попробуйте позже или напишите в поддержку.",
        &[],
    ),
    text(
        "connect.title",
        Connect,
        "Экран «Подключение»",
        "<b>Подключение</b>\n\nЕсли приложение уже установлено, нажмите «Автоподключение».\n\nЕсли приложения ещё нет, сначала скачайте его на своё устройство, затем вернитесь сюда и нажмите «Автоподключение».",
        &[],
    ),
    text(
        "connect.manual",
        Connect,
        "Экран «Подключение» без автоподключения",
        "<b>Подключение</b>\n\nСкачайте приложение на своё устройство, затем скопируйте ключ и добавьте его в приложение.",
        &[],
    ),
    line(
        "connect.name",
        Connect,
        "Какая подписка, если их несколько",
        "\nПодписка: {name}",
        &[CONNECT_NAME],
    ),
    text(
        "connect.other",
        Connect,
        "Экран «Другие устройства»",
        "<b>Другие устройства</b>\n\nСкачайте приложение на нужное устройство. Потом откройте там этого бота и нажмите «Автоподключение» или добавьте ключ в приложение вручную.",
        &[],
    ),
    button(
        "connect.btn.open",
        Connect,
        "Кнопка на экране подписки, пока подключение в боте включено",
        "Подключиться",
        &[],
    ),
    hideable_with(
        "connect.btn.auto",
        Connect,
        "Кнопка автоподключения",
        "Автоподключение {app}",
        &[CONNECT_APP],
    ),
    hideable(
        "connect.btn.copy",
        Connect,
        "Кнопка «Скопировать ключ»",
        "Скопировать ключ",
    ),
    hideable_with(
        "connect.btn.ios",
        Connect,
        "Кнопка скачивания на iPhone",
        "Скачать на iPhone ({app})",
        &[CONNECT_APP],
    ),
    hideable_with(
        "connect.btn.android",
        Connect,
        "Кнопка скачивания на Android",
        "Скачать на Android ({app})",
        &[CONNECT_APP],
    ),
    hideable(
        "connect.btn.other",
        Connect,
        "Кнопка «Другие устройства»",
        "Другие устройства",
    ),
    button(
        "connect.btn.device",
        Connect,
        "Кнопка скачивания на другое устройство",
        "Скачать на {platform} ({app})",
        &[CONNECT_PLATFORM, CONNECT_APP],
    ),
    hideable(
        "connect.btn.page",
        Connect,
        "Кнопка страницы подключения в браузере",
        "Страница подключения",
    ),
    text(
        "other.title",
        Connect,
        "Сообщение для другого устройства",
        "<b>Подключить другое устройство</b>\n\nНаведите камеру другого устройства на QR-код или перешлите туда это сообщение. По ссылке откроется страница с приложением и инструкцией.\n\n{url}\n\nСсылка работает до {date}. Отправляйте её только своим.",
        &[OTHER_LINK, DATE],
    ),
    text(
        "other.full",
        Connect,
        "Другое устройство: мест нет",
        "Все места заняты: {count} из {limit}. Чтобы подключить новое устройство, отключите одно из старых.",
        &[COUNT, LIMIT],
    ),
    text(
        "other.revoked",
        Connect,
        "Ссылка для другого устройства отключена",
        "Ссылка отключена. Подключённые устройства продолжат работать.",
        &[],
    ),
    button(
        "other.btn.copy",
        Connect,
        "Кнопка копирования ссылки для другого устройства",
        "Скопировать ссылку",
        &[],
    ),
    button(
        "other.btn.revoke",
        Connect,
        "Кнопка отключения ссылки для другого устройства",
        "Отключить ссылку",
        &[],
    ),
    button(
        "other.btn.new",
        Connect,
        "Кнопка новой ссылки для другого устройства",
        "Получить новую ссылку",
        &[],
    ),
    text(
        "dev.empty",
        Devices,
        "Устройств нет",
        "Устройств пока нет: они появятся, когда вы добавите подписку в приложение.",
        &[],
    ),
    text("dev.title", Devices, "Заголовок", "<b>Устройства</b>", &[]),
    text(
        "dev.line",
        Devices,
        "Строка устройства",
        "{n}. {title} — {details}, добавлено {date}",
        &[NUMBER, TITLE, DETAILS, DATE],
    ),
    text(
        "dev.line_plain",
        Devices,
        "Строка устройства без подробностей",
        "{n}. {title}, добавлено {date}",
        &[NUMBER, TITLE, DATE],
    ),
    button(
        "dev.btn.disconnect",
        Devices,
        "Кнопка отключения устройства",
        "Отключить {title}",
        &[TITLE],
    ),
    text(
        "dev.confirm",
        Devices,
        "Подтверждение отключения",
        "Отключить {title}? Место освободится, но если подписка на нём осталась, при обновлении он займёт его снова. Чтобы закрыть доступ, выпустите новую ссылку.",
        &[TITLE],
    ),
    button(
        "dev.btn.disconnect_yes",
        Devices,
        "Кнопка подтверждения",
        "Отключить",
        &[],
    ),
    text(
        "dev.disconnected",
        Devices,
        "Устройство отключено",
        "{title} отключено.",
        &[TITLE],
    ),
    text(
        "dev.stale",
        Devices,
        "Список устарел",
        "Список устройств устарел. Откройте его заново.",
        &[],
    ),
    text(
        "buy.ask",
        Buy,
        "Первый шаг покупки: продлить или новая",
        "Продлить подписку или оформить новую?",
        &[],
    ),
    button(
        "buy.btn.renew",
        Buy,
        "Кнопка продления на первом шаге покупки",
        "Продлить",
        &[],
    ),
    extra(
        "buy.btn.balance",
        Buy,
        "Кнопка «Мой баланс» на первом шаге покупки",
        "Мой баланс",
    ),
    text(
        "buy.which",
        Buy,
        "Какую подписку продлить",
        "Какую подписку продлить?",
        &[],
    ),
    button(
        "buy.btn.extend_item",
        Buy,
        "Кнопка продления подписки из списка",
        "Продлить {tariff} · до {date}",
        SUB_LIST_VARS,
    ),
    button(
        "buy.btn.extend_item_open",
        Buy,
        "Кнопка продления без даты",
        "Продлить {tariff}",
        SUB_LIST_VARS,
    ),
    button(
        "buy.btn.new",
        Buy,
        "Кнопка новой подписки",
        "Новая подписка",
        &[],
    ),
    text(
        "buy.renew_title",
        Buy,
        "Заголовок продления",
        "<b>Продление: {tariff}</b>",
        &[TARIFF],
    ),
    line(
        "buy.renew_until",
        Buy,
        "До какого числа действует подписка на экране продления",
        "Действует до {date}",
        &[DATE],
    ),
    line(
        "buy.renew_ended",
        Buy,
        "Подписка на экране продления уже закончилась",
        "Закончилась {date}",
        &[DATE],
    ),
    text(
        "buy.renew_pause",
        Buy,
        "Продлить пока нельзя: перерыв между продлениями из настроек тарифа",
        "Эту подписку уже продлевали недавно. Продлить снова можно с {date}.",
        &[DATE],
    ),
    text(
        "buy.renew_hidden",
        Buy,
        "Продление по тарифу, снятому с продажи",
        "Тариф снят с продажи, но для вас продление открыто, пока вы не перейдёте на другой.",
        &[],
    ),
    text(
        "buy.leave_hidden",
        Buy,
        "Переход с тарифа, снятого с продажи",
        "<b>Тариф «{tariff}» снят с продажи: если перейти с него, вернуться не получится.</b>",
        &[TARIFF],
    ),
    button(
        "buy.btn.change_tariff",
        Buy,
        "Кнопка смены тарифа на экране продления",
        "Сменить тариф",
        &[],
    ),
    text(
        "buy.category_renew",
        Buy,
        "Подписка категории уже есть, оплата продлит её",
        "В категории «{category}» у вас уже есть подписка: оплата продлит её.",
        &[CATEGORY],
    ),
    text(
        "buy.category_choose",
        Buy,
        "Новую подписку категории оформить нельзя",
        "В категории «{category}» новую подписку оформить нельзя. Какую подписку продлить?",
        &[CATEGORY],
    ),
    text(
        "buy.empty",
        Buy,
        "Нет тарифов",
        "Сейчас нет тарифов в продаже.",
        &[],
    ),
    text(
        "buy.title",
        Buy,
        "Заголовок выбора тарифа",
        "<b>Выберите тариф</b>",
        &[],
    ),
    line(
        "buy.menu_line",
        Buy,
        "Вложенный выбор: категория в списке тарифов",
        "{category}",
        &[CATEGORY],
    ),
    line(
        "buy.menu_line_from",
        Buy,
        "Вложенный выбор: категория в списке с ценой",
        "{category} · от <b>{price}</b>",
        &[CATEGORY, PRICE],
    ),
    text(
        "buy.menu_title",
        Buy,
        "Вложенный выбор: текст над тарифами",
        "<b>{category}</b>\n\n{description}\n\n{options}",
        &[
            CATEGORY,
            Var {
                name: "description",
                hint: "описание категории для бота",
            },
            Var {
                name: "options",
                hint: "тарифы с пояснениями, по одному в строке",
            },
            Var {
                name: "days",
                hint: "срок, если у всех тарифов он один",
            },
        ],
    ),
    line(
        "buy.menu_option",
        Buy,
        "Вложенный выбор: строка с пояснением",
        "{tariff} — {option}",
        &[
            TARIFF,
            Var {
                name: "option",
                hint: "пояснение к тарифу",
            },
        ],
    ),
    button(
        "buy.btn.category",
        Buy,
        "Вложенный выбор: кнопка категории",
        "{category}",
        &[CATEGORY],
    ),
    button(
        "buy.btn.option",
        Buy,
        "Вложенный выбор: тариф с ценой",
        "{tariff} · {price}",
        &[TARIFF, PRICE],
    ),
    button(
        "buy.btn.option_from",
        Buy,
        "Вложенный выбор: тариф с ценой «от»",
        "{tariff} · от {price}",
        &[TARIFF, PRICE],
    ),
    line(
        "buy.category",
        Buy,
        "Категория тарифов",
        "\n<b>{category}</b>",
        &[CATEGORY],
    ),
    text(
        "buy.tariff_line",
        Buy,
        "Тариф в списке",
        "{tariff} — от {per_month} в месяц",
        &[TARIFF, PER_MONTH],
    ),
    text(
        "buy.tariff_line_plain",
        Buy,
        "Тариф в списке без цены",
        "{tariff}",
        &[TARIFF],
    ),
    text(
        "buy.tariff_line_promo",
        Buy,
        "Тариф в списке по акции",
        "{tariff} — от <s>{full_per_month}</s> <b>{per_month}</b> в месяц, −{percent}% · {promotion} {ends}",
        &[
            TARIFF,
            PER_MONTH,
            FULL_PER_MONTH,
            SALE_PERCENT,
            SALE_NAME,
            SALE_UNTIL,
        ],
    ),
    text(
        "buy.tariff_line_price",
        Buy,
        "Тариф с одним сроком в списке",
        "{tariff} — {price}",
        &[TARIFF, PRICE],
    ),
    text(
        "buy.tariff_line_price_monthly",
        Buy,
        "Тариф с одним сроком от двух месяцев в списке",
        "{tariff} — {price}, {per_month} в месяц",
        &[TARIFF, PRICE, PER_MONTH],
    ),
    text(
        "buy.tariff_line_price_promo",
        Buy,
        "Тариф с одним сроком в списке по акции",
        "{tariff} — <s>{full_price}</s> <b>{price}</b>, −{percent}% · {promotion} {ends}",
        &[
            TARIFF,
            PRICE,
            FULL_PRICE,
            SALE_PERCENT,
            SALE_NAME,
            SALE_UNTIL,
        ],
    ),
    button(
        "buy.btn.tariff",
        Buy,
        "Кнопка тарифа",
        "{tariff}",
        &[TARIFF],
    ),
    text(
        "buy.tariff_title",
        Buy,
        "Заголовок тарифа",
        "<b>{tariff}</b>",
        &[TARIFF],
    ),
    line(
        "buy.tariff_devices",
        Buy,
        "Устройств в тарифе",
        "Устройств в тарифе: {count}",
        &[COUNT],
    ),
    line(
        "buy.tariff_traffic",
        Buy,
        "Трафик тарифа",
        "Трафик: {limit}, {reset}",
        &[LIMIT, RESET],
    ),
    line(
        "buy.tariff_traffic_terms",
        Buy,
        "Трафик зависит от срока",
        "Трафик: зависит от срока, {reset}",
        &[RESET],
    ),
    line(
        "buy.tariff_unlimited",
        Buy,
        "Трафик без лимита",
        "Трафик: без лимита",
        &[],
    ),
    text(
        "buy.choose_period",
        Buy,
        "Выбор срока",
        "\nВыберите срок:",
        &[],
    ),
    line(
        "buy.period_price",
        Buy,
        "Срок и цена тарифа с одним сроком",
        "Срок: {days} — <b>{price}</b>",
        &[DAYS, PRICE],
    ),
    line(
        "buy.period_price_monthly",
        Buy,
        "Срок и цена тарифа с одним сроком от двух месяцев",
        "Срок: {days} — <b>{price}</b>, {per_month} в месяц",
        &[DAYS, PRICE, PER_MONTH],
    ),
    button(
        "buy.btn.period",
        Buy,
        "Кнопка срока",
        "{days} — {price}",
        &[DAYS, PRICE],
    ),
    button(
        "buy.btn.period_monthly",
        Buy,
        "Кнопка срока с ценой в месяц",
        "{days} — {price}, {per_month} в месяц",
        &[DAYS, PRICE, PER_MONTH],
    ),
    button(
        "buy.btn.period_savings",
        Buy,
        "Кнопка срока с выгодой",
        "{days} — {price}, {per_month} в месяц, выгоднее на {savings}%",
        &[DAYS, PRICE, PER_MONTH, SAVINGS],
    ),
    text(
        "buy.promotion",
        Buy,
        "Акция на тарифе",
        "\n<b>{promotion}</b> {ends}: −{percent}%",
        &[SALE_NAME, SALE_UNTIL, SALE_PERCENT],
    ),
    line(
        "buy.promotion_period",
        Buy,
        "Срок по акции",
        "{days} — <s>{full_price}</s> <b>{price}</b>",
        &[DAYS, PRICE, FULL_PRICE],
    ),
    button(
        "buy.btn.period_promo",
        Buy,
        "Кнопка срока по акции",
        "{days} — {price}, −{percent}%",
        &[DAYS, PRICE, SALE_PERCENT],
    ),
    text(
        "buy.extra_devices",
        Buy,
        "Предложение доп. устройств",
        "В тарифе {included}. Добавить ещё? Каждое — {price} в месяц.",
        &[INCLUDED, PRICE],
    ),
    text(
        "buy.extra_devices_free",
        Buy,
        "Предложение доп. устройств, когда без доплаты остаётся не столько, сколько в тарифе",
        "Без доплаты остаётся {count}. Добавить ещё? Каждое — {price} в месяц.",
        &[COUNT, PRICE],
    ),
    button(
        "buy.btn.no_extra",
        Buy,
        "Кнопка без доп. устройств",
        "Без доп. устройств",
        &[],
    ),
    button(
        "buy.btn.extra",
        Buy,
        "Кнопка числа доп. устройств",
        "+{count}",
        &[COUNT],
    ),
    text(
        "buy.device_discounts",
        Buy,
        "Скидка за доп. устройства",
        "Скидка за доп. устройства: {steps}.",
        &[STEPS],
    ),
    text(
        "buy.summary_title",
        Buy,
        "Заголовок оплаты",
        "<b>Оплата</b>",
        &[],
    ),
    text(
        "buy.summary_line",
        Buy,
        "Строка счёта",
        "{label} — {amount}",
        &[LABEL, AMOUNT],
    ),
    line(
        "buy.summary_devices",
        Buy,
        "Устройств после оплаты",
        "Устройств: {count}",
        &[COUNT],
    ),
    line(
        "buy.summary_devices_fewer",
        Buy,
        "Устройств после оплаты станет меньше, чем сейчас",
        "Устройств станет меньше: {count} вместо {was}",
        &[COUNT, WAS],
    ),
    text(
        "buy.summary_total",
        Buy,
        "Итого",
        "К оплате: <b>{total}</b>",
        &[TOTAL],
    ),
    text(
        "buy.summary_total_stars",
        Buy,
        "Итого со звёздами",
        "К оплате: <b>{total}</b> (или {stars})",
        &[TOTAL, STARS],
    ),
    text(
        "buy.summary_renewal",
        Buy,
        "Продление",
        "Продление: подписка будет действовать до {date}.",
        &[DATE],
    ),
    text(
        "buy.leftover_until",
        Buy,
        "Продление: остаток трафика скоро сгорит",
        "Оплатите до {date}, иначе остаток трафика {traffic} сгорит.",
        &[DATE, LEFTOVER],
    ),
    text(
        "buy.leftover_burned",
        Buy,
        "Продление: остаток трафика сгорел",
        "Подписка закончилась, поэтому остаток трафика {traffic} не перенесётся.",
        &[LEFTOVER],
    ),
    text(
        "buy.traffic_moved",
        Buy,
        "Переход на другой тариф: остаток трафика переносится",
        "Остаток трафика {traffic} перейдёт на новый тариф: всего будет {total}.",
        &[LEFTOVER, TRAFFIC_TOTAL],
    ),
    text(
        "buy.traffic_moved_until",
        Buy,
        "Переход на другой тариф: остаток переносится до указанного срока",
        "Остаток трафика {traffic} перейдёт на новый тариф, если оплатить до {date}: всего будет {total}.",
        &[LEFTOVER, TRAFFIC_TOTAL, DATE],
    ),
    text(
        "buy.summary_change",
        Buy,
        "Переход на тариф другой категории",
        "<b>Будет переход на тариф «{tariff}».</b> Текущая подписка ({current}) будет удалена, новая станет доступна сразу после оплаты и будет действовать до {date}. Оставшиеся дни не переносятся, ссылка подписки останется прежней.",
        &[TARIFF, CURRENT, DATE],
    ),
    text(
        "buy.summary_from_trial",
        Buy,
        "Оплата во время пробного периода",
        "Пробный период закончится сразу после оплаты, тариф «{tariff}» будет действовать до {date}.",
        &[TARIFF, DATE],
    ),
    text(
        "buy.summary_from_named_trial",
        Buy,
        "Оплата во время пробного периода, если каждый вариант даётся отдельно",
        "Пробный период «{variant}» закончится сразу после оплаты, тариф «{tariff}» будет действовать до {date}.",
        &[VARIANT, TARIFF, DATE],
    ),
    text(
        "buy.summary_new",
        Buy,
        "Новая подписка",
        "Подписка будет действовать до {date}.",
        &[DATE],
    ),
    button(
        "buy.btn.method",
        Buy,
        "Кнопка способа оплаты",
        "{method} — {amount}",
        &[METHOD, AMOUNT],
    ),
    button(
        "buy.btn.autopay_off",
        Buy,
        "Галочка автопродления, не отмечена",
        "☐ Автопродление по СБП",
        &[],
    ),
    button(
        "buy.btn.autopay_on",
        Buy,
        "Галочка автопродления, отмечена",
        "✅ Автопродление по СБП",
        &[],
    ),
    button(
        "buy.btn.method_autopay",
        Buy,
        "Кнопка оплаты с автопродлением",
        "{method} с автопродлением — {amount}",
        &[METHOD, AMOUNT],
    ),
    line(
        "buy.autopay_on",
        Buy,
        "Автопродление отмечено",
        "<b>Автопродление по СБП включено.</b> {terms}",
        &[AUTOPAY_TERMS],
    ),
    line(
        "buy.balance_short",
        Buy,
        "На балансе не хватает",
        "С баланса: не хватает {missing} (на балансе {balance})",
        &[MISSING, BALANCE],
    ),
    text(
        "buy.no_methods",
        Buy,
        "Нет способов оплаты",
        "Сейчас нет доступных способов оплаты.",
        &[],
    ),
    text(
        "buy.promo_removed",
        Buy,
        "Промокод не подошёл",
        "{error} Промокод убран.",
        &[ERROR],
    ),
    text(
        "buy.promo_beaten",
        Buy,
        "Промокод меньше скидки по акции",
        "Промокод не применён: скидка по акции «{promotion}» больше.",
        &[PROMOTION],
    ),
    text(
        "buy.promotion_beaten",
        Buy,
        "Промокод больше скидки по акции",
        "Применён промокод: он выгоднее акции «{promotion}».",
        &[PROMOTION],
    ),
    text(
        "buy.promo_beaten_personal",
        Buy,
        "Промокод меньше личной скидки",
        "Промокод не применён: ваша личная скидка больше.",
        &[],
    ),
    text(
        "buy.personal_beaten",
        Buy,
        "Промокод больше личной скидки",
        "Применён промокод: он выгоднее личной скидки.",
        &[],
    ),
    hideable(
        "buy.btn.change_devices",
        Buy,
        "Кнопка «Изменить доп. устройства» перед оплатой",
        "Изменить доп. устройства",
    ),
    hideable(
        "buy.btn.promo",
        Buy,
        "Кнопка ввода промокода",
        "Ввести промокод",
    ),
    button(
        "buy.btn.promo_mine",
        Buy,
        "Кнопка личного промокода из авторассылки",
        "Применить ваш промокод −{percent}%",
        &[MINE_PERCENT],
    ),
    button(
        "buy.btn.promo_mine_sum",
        Buy,
        "Кнопка личного промокода из авторассылки со скидкой суммой",
        "Применить ваш промокод −{amount}",
        &[AMOUNT],
    ),
    button(
        "buy.btn.promo_remove",
        Buy,
        "Кнопка «Убрать промокод»",
        "Убрать промокод",
        &[],
    ),
    text(
        "buy.ask_promo",
        Buy,
        "Просьба ввести промокод",
        "Введите промокод:",
        &[],
    ),
    text(
        "buy.promo_days_later",
        Buy,
        "Промокод на дни при оплате, а подписки ещё нет",
        "Этот промокод добавляет дни к подписке, а подписки пока нет. После оплаты активируйте его в разделе «Промокод».",
        &[],
    ),
    text(
        "buy.email_ask",
        Buy,
        "Просьба прислать почту для чека",
        "Для оплаты через {provider} нужна почта: на неё придут чек и письма об оплате. Пришлите почту одним сообщением.",
        &[PAY_PROVIDER],
    ),
    text(
        "buy.receipt_ask",
        Buy,
        "Вопрос, нужен ли чек: когда в ЮKassa включено «Спрашивать, нужен ли чек», а почты у клиента нет",
        "💬 Хотите получить чек об оплате?\n\nДля этого необходимо будет указать ваш адрес электронной почты.",
        &[],
    ),
    text(
        "buy.receipt_email_ask",
        Buy,
        "Просьба прислать почту после ответа «да» на вопрос о чеке",
        "Пришлите почту одним сообщением: на неё придёт чек об оплате.",
        &[],
    ),
    text(
        "buy.email_change_ask",
        Buy,
        "Просьба прислать новую почту для чеков",
        "Пришлите новую почту одним сообщением: на неё будут приходить чеки.",
        &[],
    ),
    text(
        "buy.email_invalid",
        Buy,
        "Почта для чека с опечаткой",
        "Похоже, в почте опечатка. Пришлите адрес вида name@example.com.",
        &[],
    ),
    text(
        "buy.phone_ask",
        Buy,
        "Просьба прислать номер телефона для SberPay",
        "Пришлите номер телефона, к которому подключён СберБанк Онлайн, в виде +7XXXXXXXXXX. Он нужен только для этой оплаты, мы его не сохраняем. Сообщение с номером удалим.",
        &[],
    ),
    text(
        "buy.phone_invalid",
        Buy,
        "Номер телефона с опечаткой",
        "Похоже, в номере опечатка. Пришлите номер вида +7XXXXXXXXXX.",
        &[],
    ),
    text(
        "buy.phone_left",
        Buy,
        "Сообщение с номером телефона не удалилось",
        "Не получилось удалить ваше сообщение с номером. Удалите его сами.",
        &[],
    ),
    text(
        "buy.email_line",
        Buy,
        "Куда придёт чек",
        "Чек придёт на {email}",
        &[EMAIL],
    ),
    button(
        "buy.btn.email_change",
        Buy,
        "Изменить почту для чеков",
        "Изменить почту",
        &[],
    ),
    button(
        "buy.btn.receipt_no",
        Buy,
        "Ответ на вопрос о чеке: чек не нужен",
        "❌ нет, чек не нужен",
        &[],
    ),
    button(
        "buy.btn.receipt_yes",
        Buy,
        "Ответ на вопрос о чеке: чек нужен",
        "✅ да",
        &[],
    ),
    button(
        "buy.btn.back_to_payment",
        Buy,
        "Кнопка возврата к оплате",
        "Вернуться к оплате",
        &[],
    ),
    button(
        "buy.btn.promo_other",
        Buy,
        "Кнопка другого промокода",
        "Ввести другой",
        &[],
    ),
    button(
        "buy.btn.no_promo",
        Buy,
        "Кнопка «Без промокода»",
        "Без промокода",
        &[],
    ),
    text(
        "pay.what_tariff",
        Payment,
        "Что оплачивается: тариф",
        "{tariff}, {term}.",
        &[TARIFF, TERM, PAY_TOTAL, PACKAGE_TRAFFIC, PAID_DEVICES],
    ),
    text(
        "pay.what_topup",
        Payment,
        "Что оплачивается: пополнение",
        "Пополнение на {amount}.",
        &[AMOUNT],
    ),
    text(
        "pay.what_topup_bonus",
        Payment,
        "Что оплачивается: пополнение с бонусом",
        "Пополнение на {amount}. На баланс придёт {total}: {amount} и бонус {bonus}.",
        &[AMOUNT, TOTAL_BONUS, TOPUP_BONUS],
    ),
    text(
        "pay.ready",
        Payment,
        "Счёт готов",
        "{what}\nСчёт готов: нажмите «Оплатить». После оплаты пришлём подтверждение сюда.",
        &[WHAT, PAY_TOTAL, PACKAGE_TRAFFIC, PAID_DEVICES],
    ),
    text(
        "pay.link",
        Payment,
        "Ссылка на оплату без кнопки",
        "{what}\nСсылка на оплату: {url}",
        &[WHAT, URL, PAY_TOTAL, PACKAGE_TRAFFIC, PAID_DEVICES],
    ),
    button("pay.btn.pay", Payment, "Кнопка «Оплатить»", "Оплатить", &[]),
    text(
        "pay.gram_ready",
        Payment,
        "Счёт в GRAM готов",
        "{what}\nСчёт готов — оплатите его в сообщении с кнопкой «Оплатить в Telegram».",
        &[WHAT, PAY_TOTAL, PACKAGE_TRAFFIC, PAID_DEVICES],
    ),
    text(
        "pay.gram_caption",
        Payment,
        "Подпись к оплате кошельком Telegram",
        "{what}\nК оплате {amount}. Кошелёк Telegram откроется с готовой суммой и комментарием. Если кошелька в Telegram нет, нажмите «Другой кошелёк».",
        &[WHAT, AMOUNT],
    ),
    text(
        "pay.gram_what",
        Payment,
        "Что оплачивается, если тариф неизвестен",
        "Подписка.",
        &[],
    ),
    button(
        "pay.btn.gram_other",
        Payment,
        "Кнопка «Другой кошелёк»",
        "Другой кошелёк",
        &[],
    ),
    text(
        "pay.balance_done",
        Payment,
        "Оплачено с баланса",
        "Оплачено с баланса. Подписка обновится в течение минуты.",
        &[PAY_TOTAL, PACKAGE_TRAFFIC, PAID_DEVICES],
    ),
    text(
        "pay.stars_done",
        Payment,
        "Оплата звёздами получена",
        "Оплата звёздами получена. Подписка обновится в течение минуты.",
        &[],
    ),
    text(
        "pay.stars_repeat",
        Payment,
        "Повторная оплата звёздами",
        "Оплата звёздами получена, но этот счёт уже был оплачен. Повторную оплату проверим вручную и напишем вам.",
        &[],
    ),
    text(
        "pay.stars_deferred",
        Payment,
        "Оплата звёздами отложена",
        "Оплату получили, но не смогли сразу её провести. Проверим и выдадим подписку; если она не появится в течение часа, напишите /paysupport.",
        &[],
    ),
    text(
        "pay.paysupport",
        Payment,
        "Вопросы по оплате звёздами",
        "Вопросы по оплате звёздами Telegram: напишите в поддержку, ответим в течение дня. Если подписка после оплаты не выдана, вернём звёзды.",
        &[],
    ),
    button(
        "pay.btn.write_support",
        Payment,
        "Кнопка «Написать в поддержку»",
        "Написать в поддержку",
        &[],
    ),
    button(
        "pay.btn.support_bot",
        Payment,
        "Кнопка «Поддержка в боте»",
        "Поддержка в боте",
        &[],
    ),
    line(
        "bal.screen",
        Balance,
        "Весь экран баланса своим текстом",
        "",
        &[
            BALANCE,
            Var {
                name: "referral_balance",
                hint: "сколько доступно на реферальном балансе",
            },
            Var {
                name: "spent",
                hint: "оплачено с основного баланса за всё время за вычетом возвратов",
            },
            Var {
                name: "earned",
                hint: "начислено за рефералов за всё время за вычетом отмен",
            },
        ],
    ),
    text(
        "bal.amount",
        Balance,
        "Сумма на балансе",
        "На балансе: <b>{amount}</b>",
        &[AMOUNT],
    ),
    line(
        "bal.referral",
        Balance,
        "Реферальный баланс",
        "Реферальный баланс: {amount} (его можно перевести сюда или вывести в разделе «Пригласить друга»)",
        &[AMOUNT],
    ),
    line(
        "bal.note",
        Balance,
        "Пояснение",
        "С баланса оплачивается вся сумма сразу, без доплаты картой.",
        &[],
    ),
    line(
        "bal.off_note",
        Balance,
        "Пояснение, когда пополнение выключено",
        "Пополнить баланс сейчас нельзя. Остатком можно оплатить подписку, если его хватает на всю сумму.",
        &[],
    ),
    extra(
        "bal.btn.topup",
        Balance,
        "Кнопка «Пополнить баланс» вместо сумм на экране баланса",
        "Пополнить баланс",
    ),
    extra(
        "bal.btn.referral",
        Balance,
        "Кнопка «Реферальная программа» на экране баланса",
        "Реферальная программа",
    ),
    text(
        "bal.choose_amount",
        Balance,
        "Выбор суммы на отдельном экране пополнения",
        "<b>Пополнить баланс</b>\n\nВыберите сумму или введите свою.",
        &[],
    ),
    button(
        "bal.btn.preset",
        Balance,
        "Кнопка суммы пополнения",
        "+{amount}",
        &[AMOUNT],
    ),
    button(
        "bal.btn.custom",
        Balance,
        "Кнопка «Другая сумма»",
        "Другая сумма",
        &[],
    ),
    hideable(
        "bal.btn.transfer",
        Balance,
        "Кнопка «Перевести с реферального баланса»",
        "Перевести с реферального баланса",
    ),
    text(
        "bal.bad_amount",
        Balance,
        "Сумма не подходит",
        "{error} Введите другую сумму.",
        &[ERROR],
    ),
    text(
        "bal.no_methods",
        Balance,
        "Пополнение недоступно",
        "Пополнение сейчас недоступно: не подключена ни одна платёжная система.",
        &[],
    ),
    text(
        "bal.choose_method",
        Balance,
        "Выбор способа пополнения",
        "Пополнение на {amount}. Выберите способ оплаты:",
        &[AMOUNT],
    ),
    button(
        "bal.btn.method",
        Balance,
        "Кнопка способа пополнения",
        "{method}",
        &[METHOD],
    ),
    button(
        "bal.btn.method_hint",
        Balance,
        "Кнопка способа с пояснением",
        "{method} · {hint}",
        &[METHOD, HINT],
    ),
    text(
        "bal.enter_amount",
        Balance,
        "Просьба ввести сумму",
        "Введите сумму пополнения, {example}.",
        &[EXAMPLE],
    ),
    text(
        "bal.not_understood",
        Balance,
        "Сумма не распознана",
        "Сумма не распознана. Введите число, например 10.",
        &[],
    ),
    text(
        "sup.prompt",
        Support,
        "Просьба описать вопрос",
        "Опишите вопрос одним сообщением — ответим здесь, в боте.",
        &[],
    ),
    hideable(
        "sup.btn.other",
        Support,
        "Кнопка других способов связи",
        "Другие способы связи",
    ),
    text(
        "sup.link",
        Support,
        "Поддержка по ссылке",
        "Напишите нам — кнопка ниже откроет чат поддержки.",
        &[],
    ),
    button(
        "sup.btn.write",
        Support,
        "Кнопка перехода в чат поддержки",
        "Написать в поддержку",
        &[],
    ),
    text(
        "sup.sent",
        Support,
        "Обращение отправлено",
        "Обращение №{id} отправлено. Ответим здесь, в боте.",
        &[ID],
    ),
    text(
        "sup.added",
        Support,
        "Сообщение добавлено в открытое обращение",
        "Сообщение добавлено в обращение №{id}. Ответим здесь, в боте.",
        &[ID],
    ),
    text(
        "sup.reply_prompt",
        Support,
        "Просьба написать ответ в обращение",
        "Напишите ответ одним сообщением — он попадёт в обращение №{id}.",
        &[ID],
    ),
    text(
        "sup.file_big",
        Support,
        "Файл в обращение слишком большой",
        "Файл больше {mb} МБ, такой не примем. Пришлите файл поменьше.",
        &[MEGABYTES],
    ),
    text(
        "sup.file_type",
        Support,
        "Файл в обращение не подходит",
        "Такой файл не примем. Подойдут фото JPG, PNG, WebP, GIF и файлы PDF, TXT, LOG.",
        &[],
    ),
    text(
        "sup.file_off",
        Support,
        "Файлы в обращения не принимаются",
        "Файлы в обращения сейчас не принимаются. Опишите вопрос текстом.",
        &[],
    ),
    text(
        "sup.file_failed",
        Support,
        "Файл не получилось скачать",
        "Не получилось получить файл. Пришлите его ещё раз.",
        &[],
    ),
    text(
        "promo.prompt",
        Promo,
        "Просьба ввести промокод",
        "Введите промокод. Скидку применим при оплате, а бесплатные дни сразу добавим к подписке.",
        &[],
    ),
    text(
        "promo.saved",
        Promo,
        "Промокод на скидку сохранён",
        "{code} сохранён: скидка применится при оплате.",
        &[CODE],
    ),
    text(
        "promo.saved_gift",
        Promo,
        "Сохранён промокод на подписку в подарок",
        "{code}: скидка на подписку в подарок. Нажмите «Подарить» и выберите тариф, скидка появится перед оплатой.",
        &[CODE],
    ),
    text(
        "promo.saved_all",
        Promo,
        "Сохранён промокод и на свою подписку, и на подарок",
        "{code} сохранён: скидка применится при оплате своей подписки или подарка.",
        &[CODE],
    ),
    text(
        "promo.saved_until",
        Promo,
        "До какого дня действует промокод на подарок",
        "Действует по {date}.",
        &[DATE],
    ),
    button(
        "promo.btn.gift",
        Promo,
        "Кнопка «Подарить» после ввода промокода",
        "Подарить",
        &[],
    ),
    button(
        "promo.btn.choose_tariff",
        Promo,
        "Кнопка «Выбрать тариф»",
        "Выбрать тариф",
        &[],
    ),
    text(
        "promo.which_sub",
        Promo,
        "К какой подписке добавить дни",
        "К какой подписке добавить дни?",
        &[],
    ),
    text(
        "promo.days_added",
        Promo,
        "Дни добавлены",
        "Добавили {days} к подписке.",
        &[DAYS],
    ),
    text(
        "promo.started",
        Promo,
        "Первая подписка по промокоду оформлена",
        "Подписка на {days} оформлена. Пришлём сообщение, как только она заработает.",
        &[DAYS],
    ),
    line(
        "ref.screen",
        Referral,
        "Весь экран своим текстом, если за друзей начисляют проценты",
        "",
        &REFERRAL_SCREEN,
    ),
    text(
        "ref.title",
        Referral,
        "Заголовок",
        "<b>Пригласить друга</b>",
        &[],
    ),
    text(
        "ref.percent",
        Referral,
        "Условия",
        "Ваш процент с каждой оплаты:\n{percent}% — друзья",
        &[PERCENT],
    ),
    text(
        "ref.first",
        Referral,
        "Условия, если за первые оплаты друга другой процент",
        "Ваш процент:\n{first_percent}% — {first_payments} друга",
        &[FIRST_PERCENT, FIRST_PAYMENTS],
    ),
    line(
        "ref.next",
        Referral,
        "Процент со следующих оплат друга",
        "{percent}% — следующие оплаты друга",
        &[PERCENT],
    ),
    line(
        "ref.friend",
        Referral,
        "Что получит друг",
        "Друг получит {friend_bonus}.",
        &[FRIEND_BONUS],
    ),
    line(
        "ref.friend_discount",
        Referral,
        "Скидка другу, если она задана участнику",
        "Друг получит скидку {friend_discount}.",
        &[FRIEND_DISCOUNT],
    ),
    line(
        "ref.level2",
        Referral,
        "Второй уровень",
        "{percent}% — их друзья",
        &[LEVEL2_PERCENT],
    ),
    line(
        "ref.level3",
        Referral,
        "Третий уровень",
        "{percent}% — друзья их друзей",
        &[LEVEL3_PERCENT],
    ),
    text(
        "ref.link",
        Referral,
        "Ссылка-приглашение",
        "<code>{link}</code>",
        &[LINK],
    ),
    line(
        "ref.invited",
        Referral,
        "Приглашено",
        "\nПриглашено: {count}",
        &[COUNT],
    ),
    line(
        "ref.earned",
        Referral,
        "Заработано",
        "Заработано: {amount}",
        &[AMOUNT],
    ),
    line(
        "ref.balance",
        Referral,
        "На реферальном балансе",
        "На реферальном балансе: {amount}",
        &[AMOUNT],
    ),
    line(
        "ref.transferred",
        Referral,
        "Переведено на основной баланс",
        "Переведено на основной баланс: {amount}",
        &[AMOUNT],
    ),
    text(
        "ref.withdrawal",
        Referral,
        "Заявка на вывод",
        "Заявка №{id} на {amount}: {status}",
        &[ID, AMOUNT, STATUS],
    ),
    button(
        "ref.btn.cancel_withdrawal",
        Referral,
        "Кнопка отмены заявки",
        "Отменить заявку №{id}",
        &[ID],
    ),
    button(
        "ref.btn.transfer",
        Referral,
        "Кнопка «Перевести на баланс»",
        "Перевести на баланс",
        &[],
    ),
    button(
        "ref.btn.withdraw",
        Referral,
        "Кнопка «Вывести деньги»",
        "Вывести деньги",
        &[WITHDRAW_MIN],
    ),
    hideable(
        "ref.btn.share",
        Referral,
        "Кнопка «Поделиться ссылкой»",
        "Поделиться ссылкой",
    ),
    line(
        "ref.share_text",
        Referral,
        "Текст рядом со ссылкой, когда клиент ей делится",
        "",
        &[BRAND],
    ),
    extra(
        "ref.btn.buy",
        Referral,
        "Кнопка «Купить или продлить»",
        "Купить или продлить",
    ),
    text(
        "ref.low",
        Referral,
        "Вывод, когда денег ещё не хватает",
        "На вывод пока не хватает: на реферальном балансе {balance}.\nЗаявку можно оставить от {min_withdrawal}.",
        &[BALANCE, WITHDRAW_MIN],
    ),
    text(
        "ref.how",
        Referral,
        "Выбор способа вывода",
        "Как получить деньги?",
        &[],
    ),
    text(
        "ref.amount",
        Referral,
        "Сколько вывести",
        "Сколько вывести? На реферальном балансе {amount}.{minimum}",
        &[AMOUNT, MINIMUM],
    ),
    text(
        "ref.minimum",
        Referral,
        "Минимум для вывода",
        " Минимум — {amount}.",
        &[AMOUNT],
    ),
    text(
        "ref.cancelled",
        Referral,
        "Заявка отменена",
        "Заявка №{id} отменена, {amount} вернулись на реферальный баланс.",
        &[ID, AMOUNT],
    ),
    text(
        "ref.details",
        Referral,
        "Реквизиты",
        "Укажите реквизиты. {hint}",
        &[HINT],
    ),
    text(
        "ref.bank",
        Referral,
        "Вопрос про банк (если включено «Спрашивать банк и имя получателя»)",
        "В каком банке карта? Напишите название.",
        &[],
    ),
    text(
        "ref.recipient",
        Referral,
        "Вопрос про имя получателя (если включено «Спрашивать банк и имя получателя»)",
        "На чьё имя карта? Напишите имя получателя, как в банке.",
        &[],
    ),
    text(
        "ref.payout_to",
        Referral,
        "Куда придут деньги по заявке, с банком и именем",
        "Куда: {bank}, {recipient}, карта •• {card}",
        &[BANK, RECIPIENT, CARD_TAIL],
    ),
    text(
        "ref.requested",
        Referral,
        "Заявка принята",
        "Заявка №{id} на {amount} принята. Сумма списана с реферального баланса и вернётся, если заявку отклонят.",
        &[ID, AMOUNT],
    ),
    button(
        "ref.btn.retry",
        Referral,
        "Кнопка «Попробовать снова»",
        "Попробовать снова",
        &[],
    ),
    text(
        "ref.transfer_amount",
        Referral,
        "Сколько перевести на основной баланс",
        "Сколько перевести на основной баланс? Свободно {amount}.\nС основного баланса можно оплатить подписку. Вывести переведённые деньги будет нельзя.\n\nНапишите сумму или нажмите кнопку.",
        &[AMOUNT],
    ),
    button(
        "ref.btn.transfer_all",
        Referral,
        "Кнопка «Перевести всё»",
        "Перевести всё — {amount}",
        &[AMOUNT],
    ),
    text(
        "ref.transfer_done",
        Referral,
        "Перевод сделан",
        "Готово: {amount} на основном балансе. Теперь там {balance}, этим можно оплатить подписку.",
        &[AMOUNT, BALANCE],
    ),
    text(
        "ref.gift",
        Referral,
        "Условия, если за друга даётся подарок",
        "За первую оплату друга вы получите {gift}.",
        &[FRIEND_GIFT],
    ),
    line(
        "ref.gift_promo",
        Referral,
        "Условия: подарка нет, если друг ввёл промокод",
        "Если друг оплатит с промокодом, подарка не будет.",
        &[],
    ),
    line(
        "ref.gifts",
        Referral,
        "Получено подарков",
        "Получено подарков: {count}",
        &[COUNT],
    ),
    line(
        "ref.gifts_waiting",
        Referral,
        "Подарки, которые ещё не выданы",
        "Ждут выдачи: {count}",
        &[COUNT],
    ),
    text(
        "contest.list",
        Contests,
        "Список конкурсов",
        "<b>Конкурсы</b>\nВыберите конкурс:",
        &[],
    ),
    text(
        "contest.none",
        Contests,
        "Конкурсов нет",
        "Сейчас конкурсов нет. Когда начнётся новый, бот пришлёт сообщение.",
        &[],
    ),
    text(
        "contest.title",
        Contests,
        "Заголовок конкурса",
        "<b>{title}</b>",
        &[TITLE],
    ),
    text(
        "contest.prize",
        Contests,
        "Приз",
        "Приз: {prize}. Победителей: {winners}.",
        &[PRIZE, WINNERS],
    ),
    text(
        "contest.prizes",
        Contests,
        "Заголовок призов по местам",
        "Призы:",
        &[],
    ),
    text(
        "contest.prize_line",
        Contests,
        "Приз за места",
        "{places} — {prize}",
        &[PLACES, PRIZE],
    ),
    text(
        "contest.winners",
        Contests,
        "Число победителей при призах по местам",
        "Победителей: {winners}.",
        &[WINNERS],
    ),
    text(
        "contest.until",
        Contests,
        "Когда итоги",
        "Итоги — {date}.",
        &[DATE],
    ),
    text(
        "contest.conditions",
        Contests,
        "Заголовок условий",
        "\n<b>Условия</b>",
        &[],
    ),
    text(
        "contest.condition_ok",
        Contests,
        "Выполненное условие",
        "✅ {condition}",
        &[CONDITION],
    ),
    text(
        "contest.condition",
        Contests,
        "Условие после итогов",
        "• {condition}",
        &[CONDITION],
    ),
    text(
        "contest.condition_no",
        Contests,
        "Невыполненное условие",
        "▫️ {condition}",
        &[CONDITION],
    ),
    text(
        "contest.open",
        Contests,
        "Без условий",
        "Участвовать может любой клиент.",
        &[],
    ),
    line(
        "contest.entries",
        Contests,
        "Число участников",
        "\nУчастников: {count}",
        &[COUNT],
    ),
    text(
        "contest.joined",
        Contests,
        "Клиент участвует",
        "\nВы участвуете. Итоги придут сюда, в бот.",
        &[],
    ),
    text(
        "contest.joined_now",
        Contests,
        "Клиент только что вступил",
        "Готово, вы участвуете в конкурсе «{title}». Итоги — {date}.",
        &[TITLE, DATE],
    ),
    text(
        "contest.not_eligible",
        Contests,
        "Условия не выполнены",
        "\nЧтобы участвовать, выполните условия, отмеченные ▫️, и нажмите «Участвовать» ещё раз.",
        &[],
    ),
    text(
        "contest.closed",
        Contests,
        "Приём закончился",
        "Приём участников в этом конкурсе закончился.",
        &[],
    ),
    text(
        "contest.confirm",
        Contests,
        "Проверка перед участием",
        "Чтобы участвовать в конкурсе, подтвердите, что вы не робот: нажмите кнопку ниже.",
        &[],
    ),
    text(
        "contest.denied",
        Contests,
        "Участие недоступно",
        "Участие в конкурсах для этого аккаунта недоступно. Если это ошибка, напишите в поддержку.",
        &[],
    ),
    line(
        "contest.fair",
        Contests,
        "Отпечаток жеребьёвки",
        "\nОтпечаток жеребьёвки: <code>{hash}</code>",
        &[HASH],
    ),
    text(
        "contest.drawing",
        Contests,
        "Подводим итоги",
        "\nПриём закончился, бот подводит итоги.",
        &[],
    ),
    text(
        "contest.won",
        Contests,
        "Клиент победил",
        "\nВы победили! Приз: {prize}. {result}",
        &[PRIZE, RESULT],
    ),
    text(
        "contest.won_place",
        Contests,
        "Клиент занял призовое место",
        "\nВы заняли {place} место! Приз: {prize}. {result}",
        &[PLACE, PRIZE, RESULT],
    ),
    text(
        "contest.won_code",
        Contests,
        "Промокод победителя",
        "Ваш промокод: <code>{code}</code> — введите его при оплате.",
        &[CODE],
    ),
    text(
        "contest.lost",
        Contests,
        "Клиент не победил",
        "\nИтоги подведены. В этот раз приз достался другим участникам — спасибо, что участвовали!",
        &[],
    ),
    text(
        "contest.excluded",
        Contests,
        "Клиент не прошёл проверку",
        "\nИтоги подведены. В розыгрыш вы не попали: {comment}.",
        &[COMMENT],
    ),
    button(
        "contest.btn.join",
        Contests,
        "Кнопка «Участвовать»",
        "Участвовать",
        &[],
    ),
    button(
        "contest.btn.confirm",
        Contests,
        "Кнопка «Я не робот»",
        "Я не робот",
        &[],
    ),
    button(
        "contest.btn.open",
        Contests,
        "Кнопка конкурса в списке",
        "{title}",
        &[TITLE],
    ),
    hideable(
        "contest.btn.buy",
        Contests,
        "Кнопка «Купить подписку»",
        "Купить подписку",
    ),
    hideable(
        "contest.btn.invite",
        Contests,
        "Кнопка «Пригласить друга»",
        "Пригласить друга",
    ),
    button(
        "contest.btn.all",
        Contests,
        "Кнопка «Все конкурсы»",
        "Все конкурсы",
        &[],
    ),
    text(
        "opt.no_subscription",
        Options,
        "Нет подписки",
        "Докупить устройства или трафик можно к действующей подписке.",
        &[],
    ),
    text(
        "opt.which_sub",
        Options,
        "К какой подписке докупить",
        "К какой подписке докупить?",
        &[],
    ),
    text(
        "opt.menu",
        Options,
        "Что докупить",
        "Подписка действует до {date}. Что докупить?",
        &[DATE],
    ),
    button(
        "opt.btn.devices",
        Options,
        "Кнопка устройств",
        "Устройства",
        &[],
    ),
    button("opt.btn.traffic", Options, "Кнопка трафика", "Трафик", &[]),
    text(
        "opt.max",
        Options,
        "Больше не добавить",
        "К этой подписке больше устройств не докупить.",
        &[],
    ),
    text(
        "opt.offer",
        Options,
        "Устройства",
        "Сейчас {included} в тарифе и {extra} докуплено, можно добавить ещё {can_add}.\nДо конца подписки {days}, одно устройство на этот срок стоит {price}{stars}.",
        &[INCLUDED, EXTRA, CAN_ADD, DAYS, PRICE, STARS],
    ),
    text(
        "opt.discounts",
        Options,
        "Скидка за доп. устройства",
        "Скидка за доп. устройства: {steps}. Ступень считается по числу доп. устройств у подписки после покупки.",
        &[STEPS],
    ),
    text(
        "opt.stars",
        Options,
        "Цена в звёздах",
        " или {stars}",
        &[STARS],
    ),
    button(
        "opt.btn.remove",
        Options,
        "Кнопка отказа от докупленного устройства",
        "Убрать устройство",
        &[],
    ),
    text(
        "opt.remove",
        Options,
        "Подтверждение отказа от устройства",
        "Убрать одно докупленное устройство? Лимит сразу станет {count}.\nДеньги за оставшиеся дни не возвращаются. Следующее продление посчитаем без этого устройства, а чтобы вернуть его, понадобится новая оплата.",
        &[COUNT],
    ),
    text(
        "opt.remove_held",
        Options,
        "Подтверждение отказа, когда лимит уменьшится позже",
        "Убрать одно докупленное устройство? До {date} останется {count}: этот срок уже оплачен. Потом — {later}.\nДеньги не возвращаются. Следующее продление посчитаем без этого устройства, а чтобы вернуть его, понадобится новая оплата.",
        &[DATE, COUNT, LATER],
    ),
    button(
        "opt.btn.remove_yes",
        Options,
        "Кнопка подтверждения отказа",
        "Убрать без возврата денег",
        &[],
    ),
    text(
        "opt.removed",
        Options,
        "Устройство убрано",
        "Готово, теперь лимит — {count}. Следующее продление посчитаем без этого устройства.",
        &[COUNT],
    ),
    text(
        "opt.removed_held",
        Options,
        "Устройство убрано, лимит уменьшится позже",
        "Готово. До {date} лимит — {count}, потом — {later}. Следующее продление посчитаем без этого устройства.",
        &[DATE, COUNT, LATER],
    ),
    button(
        "opt.btn.count",
        Options,
        "Кнопка числа устройств",
        "+{count}",
        &[COUNT],
    ),
    text(
        "opt.traffic",
        Options,
        "Трафик",
        "Израсходовано {used} из {limit}. Докупленный трафик расходуется после основного.\n{note}\nВыберите пакет:",
        &[USED, LIMIT, NOTE],
    ),
    text(
        "opt.traffic_quota",
        Options,
        "Трафик к квоте на серверы",
        "{quotas}\n\nДокупленные гигабайты прибавятся к этой квоте. Что не израсходуете, сгорит, когда она обновится или вы продлите подписку.\nВыберите пакет:",
        &[QUOTAS],
    ),
    text(
        "opt.traffic_quotas",
        Options,
        "Трафик к нескольким квотам на серверы",
        "{quotas}\n\nДокупленные гигабайты прибавятся к каждой из этих квот. Что не израсходуете, сгорит, когда квота обновится или вы продлите подписку.\nВыберите пакет:",
        &[QUOTAS],
    ),
    text(
        "opt.traffic_quota_kept",
        Options,
        "Трафик к квоте на серверы: остаток не сгорает",
        "{quotas}\n\nДокупленные гигабайты прибавятся к квоте. Что не израсходуете, перейдёт в следующий период и не сгорит при продлении.\nВыберите пакет:",
        &[QUOTAS],
    ),
    text(
        "opt.traffic_burn_payment",
        Options,
        "Остаток сгорает при продлении",
        "Что не израсходуете до продления, сгорит.",
        &[],
    ),
    text(
        "opt.traffic_carry_payment",
        Options,
        "Остаток переносится при продлении",
        "Неизрасходованный остаток сохранится после продления.",
        &[],
    ),
    text(
        "opt.traffic_burn_reset",
        Options,
        "Остаток сгорает при сбросе",
        "Что не израсходуете до сброса трафика, сгорит.",
        &[],
    ),
    text(
        "opt.traffic_carry_reset",
        Options,
        "Остаток переносится после сброса",
        "Неизрасходованный остаток перейдёт на следующий период после сброса трафика.",
        &[],
    ),
    button(
        "opt.btn.pack",
        Options,
        "Кнопка пакета трафика",
        "+{gb} ГБ · {price}",
        &[GB, PRICE],
    ),
    text(
        "opt.quote",
        Options,
        "Расчёт",
        "{label} — {total}{stars}.\nКак оплатить?",
        &[LABEL, TOTAL, STARS],
    ),
    text(
        "gift.intro",
        Gifts,
        "Что такое подарок",
        "<b>Подписка в подарок</b>\nВыберите тариф и срок, оплатите — и получите код. Друг активирует его в этом боте или в кабинете на сайте.",
        &[],
    ),
    button(
        "gift.btn.buy",
        Gifts,
        "Кнопка «Выбрать подарок»",
        "Выбрать подарок",
        &[],
    ),
    button(
        "gift.btn.mine",
        Gifts,
        "Кнопка «Мои подарки»",
        "Мои подарки",
        &[],
    ),
    button(
        "gift.btn.redeem",
        Gifts,
        "Кнопка «У меня есть код»",
        "У меня есть код",
        &[],
    ),
    text(
        "gift.choose_tariff",
        Gifts,
        "Выбор тарифа",
        "Какую подписку подарить?",
        &[],
    ),
    text(
        "gift.no_tariffs",
        Gifts,
        "Нечего подарить",
        "Сейчас подарить подписку нельзя: нет тарифов для подарка.",
        &[],
    ),
    text(
        "gift.choose_period",
        Gifts,
        "Выбор срока",
        "Подписка «{tariff}». На какой срок подарить?",
        &[TARIFF],
    ),
    button(
        "gift.btn.period",
        Gifts,
        "Кнопка срока",
        "{term} · {price}",
        &[TERM, PRICE],
    ),
    button(
        "gift.btn.period_promo",
        Gifts,
        "Кнопка срока по акции",
        "{term} · {price}, −{percent}%",
        &[TERM, PRICE, PROMO_PERCENT],
    ),
    text(
        "gift.quote",
        Gifts,
        "Расчёт",
        "{label} — {total}{stars}.\nКод для друга придёт сюда сразу после оплаты. Как оплатить?",
        &[LABEL, TOTAL, STARS, PACKAGE_TRAFFIC],
    ),
    text(
        "gift.quote_promo",
        Gifts,
        "Расчёт со скидкой по промокоду",
        "<b>{label}</b>\n\nБез скидки: {full}\n{discount}: {amount}\n<b>К оплате: {total}{stars}</b>\n\nКод для друга придёт сюда сразу после оплаты.",
        &[
            LABEL,
            GIFT_FULL,
            DISCOUNT_LINE,
            DISCOUNT_SUM,
            TOTAL,
            STARS,
            PACKAGE_TRAFFIC,
        ],
    ),
    text(
        "gift.others_only",
        Gifts,
        "Подарок не для себя",
        "Активировать подарок сможет только другой человек.",
        &[],
    ),
    text(
        "gift.stars",
        Gifts,
        "Цена в звёздах",
        " или {stars}",
        &[STARS],
    ),
    text(
        "gift.mine_title",
        Gifts,
        "Заголовок списка",
        "<b>Ваши подарки</b>",
        &[],
    ),
    text(
        "gift.mine_empty",
        Gifts,
        "Подарков нет",
        "Вы ещё ничего не дарили.",
        &[],
    ),
    text(
        "gift.mine_item",
        Gifts,
        "Подарок в списке",
        "<code>{code}</code> — «{tariff}» на {term}\n{status}",
        &[GIFT_CODE, TARIFF, TERM, STATUS, PACKAGE_TRAFFIC],
    ),
    text(
        "gift.mine_link",
        Gifts,
        "Ссылка для друга в списке",
        "Ссылка для друга: {link}",
        &[GIFT_LINK],
    ),
    text(
        "gift.state_active",
        Gifts,
        "Ждёт активации",
        "Ждёт активации до {date}",
        &[DATE],
    ),
    text(
        "gift.state_active_open",
        Gifts,
        "Ждёт активации, без срока",
        "Ждёт активации",
        &[],
    ),
    text(
        "gift.state_redeemed",
        Gifts,
        "Активирован",
        "Активирован {date}",
        &[DATE],
    ),
    text(
        "gift.state_expired",
        Gifts,
        "Срок кода истёк",
        "Срок кода истёк {date}",
        &[DATE],
    ),
    text(
        "gift.state_canceled",
        Gifts,
        "Отменён возвратом",
        "Отменён: деньги вернули",
        &[],
    ),
    text(
        "gift.state_withdrawn",
        Gifts,
        "Отменён без возврата",
        "Отменён",
        &[],
    ),
    text(
        "gift.btn.cancel",
        Gifts,
        "Кнопка: отменить подарок",
        "Отменить {code}",
        &[GIFT_CODE],
    ),
    text(
        "gift.cancel_confirm",
        Gifts,
        "Подтверждение отмены подарка",
        "Отменить подарок «{tariff}» на {term}?\n\nКод <code>{code}</code> перестанет работать, \
         на ваш баланс вернётся {amount}.",
        &[TARIFF, TERM, GIFT_CODE, AMOUNT],
    ),
    text(
        "gift.btn.cancel_yes",
        Gifts,
        "Кнопка: подтвердить отмену",
        "Отменить и вернуть {amount}",
        &[AMOUNT],
    ),
    text(
        "gift.btn.cancel_no",
        Gifts,
        "Кнопка: оставить подарок",
        "Оставить подарок",
        &[],
    ),
    text(
        "gift.cancel_done",
        Gifts,
        "Подарок отменён",
        "Подарок отменён. На баланс вернулось {amount}.",
        &[AMOUNT, GIFT_CODE],
    ),
    text(
        "gift.ask_code",
        Gifts,
        "Просьба прислать код",
        "Пришлите код подарка одним сообщением. Он выглядит так: ABCD-EFGH-JKLM.",
        &[],
    ),
    text(
        "gift.preview",
        Gifts,
        "Что в подарке",
        "<b>Подарок:</b> подписка «{tariff}» на {term}.",
        &[TARIFF, TERM, PACKAGE_TRAFFIC],
    ),
    text(
        "gift.plan_new",
        Gifts,
        "Будет новая подписка",
        "Подписка начнёт работать сразу после активации.",
        &[],
    ),
    text(
        "gift.plan_separate",
        Gifts,
        "Будет ещё одна подписка",
        "Это будет отдельная подписка со своей ссылкой, текущие останутся как есть.",
        &[],
    ),
    text(
        "gift.plan_renewal",
        Gifts,
        "Продлит подписку",
        "Срок добавится к вашей подписке «{current}».",
        &[CURRENT],
    ),
    text(
        "gift.plan_change",
        Gifts,
        "Заменит подписку",
        "Будет переход на тариф «{tariff}». Текущая подписка ({current}) будет заменена, оставшиеся дни не переносятся.",
        &[TARIFF, CURRENT],
    ),
    text(
        "gift.plan_trial",
        Gifts,
        "Заменит пробный период",
        "Пробный период закончится, подписка «{tariff}» начнёт работать сразу.",
        &[TARIFF],
    ),
    text(
        "gift.own",
        Gifts,
        "Свой подарок",
        "Это ваш подарок: после активации код другу уже не пригодится.",
        &[],
    ),
    text(
        "gift.choose_target",
        Gifts,
        "Куда зачесть подарок",
        "Продлить одну из подписок или оформить новую?",
        &[],
    ),
    text(
        "gift.plan_limit",
        Gifts,
        "Новую подписку этой категории оформить нельзя",
        "Новую подписку этой категории оформить нельзя: срок добавится к одной из ваших подписок.",
        &[],
    ),
    text(
        "gift.choose_existing",
        Gifts,
        "Какую подписку продлить подарком",
        "Какую подписку продлить?",
        &[],
    ),
    button(
        "gift.btn.activate",
        Gifts,
        "Кнопка «Активировать»",
        "Активировать",
        &[],
    ),
    button(
        "gift.btn.extend",
        Gifts,
        "Кнопка «Продлить подписку»",
        "Продлить «{tariff}»",
        &[TARIFF],
    ),
    button(
        "gift.btn.extend_numbered",
        Gifts,
        "Продление подарком с номером и датой",
        "Продлить {subscription}",
        &[
            Var {
                name: "subscription",
                hint: "тариф, номер подписки и дата окончания",
            },
            TARIFF,
            SUB_INDEX,
            DATE,
        ],
    ),
    button(
        "gift.btn.new",
        Gifts,
        "Кнопка «Новая подписка»",
        "Новая подписка",
        &[],
    ),
    text(
        "gift.paid_balance",
        Gifts,
        "Подарок оплачен с баланса",
        "Оплачено с баланса. Код подарка придёт сюда через минуту.",
        &[PAY_TOTAL, PACKAGE_TRAFFIC],
    ),
    text(
        "gift.redeemed",
        Gifts,
        "Подарок активирован",
        "Подарок активирован: «{tariff}» на {term}. Подписка будет готова через минуту — пришлём сообщение.",
        &[TARIFF, TERM, PACKAGE_TRAFFIC],
    ),
    text(
        "pl.done",
        PromoLinks,
        "Подписка по ссылке оформлена",
        "Подписка на {days} оформлена. Пришлём сообщение, как только она заработает.",
        &[DAYS],
    ),
    text(
        "pl.not_found",
        PromoLinks,
        "Ссылки нет",
        "Такой промо-ссылки нет. Проверьте ссылку.",
        &[],
    ),
    text(
        "pl.disabled",
        PromoLinks,
        "Ссылка выключена",
        "Эта промо-ссылка больше не работает.",
        &[],
    ),
    text(
        "pl.expired",
        PromoLinks,
        "Срок ссылки истёк",
        "Срок действия этой промо-ссылки закончился.",
        &[],
    ),
    text(
        "pl.exhausted",
        PromoLinks,
        "Активации закончились",
        "Подписки по этой ссылке закончились: её уже активировали все, кто успел.",
        &[],
    ),
    text(
        "pl.already_used",
        PromoLinks,
        "Уже активирована",
        "Вы уже получили подписку по этой ссылке. Одна ссылка срабатывает один раз.",
        &[],
    ),
    text(
        "pl.has_subscription",
        PromoLinks,
        "Уже есть подписка",
        "У вас уже есть действующая подписка, а эта ссылка выдаёт новую. Воспользоваться ею можно будет, когда подписка закончится.",
        &[],
    ),
    text(
        "pl.confirm",
        PromoLinks,
        "Проверка перед подпиской по ссылке",
        "Чтобы получить подписку по промо-ссылке, подтвердите, что вы не робот: нажмите кнопку ниже.",
        &[],
    ),
    button(
        "pl.btn.confirm",
        PromoLinks,
        "Кнопка «Я не робот»",
        "Я не робот",
        &[],
    ),
    text(
        "pl.denied",
        PromoLinks,
        "Подписка по ссылке недоступна",
        "Подписка по промо-ссылкам для этого аккаунта недоступна. Если это ошибка, напишите в поддержку.",
        &[],
    ),
    text(
        "pl.again",
        PromoLinks,
        "Откройте ссылку ещё раз",
        "Откройте промо-ссылку ещё раз, чтобы получить подписку.",
        &[],
    ),
    text(
        "pay.what_devices",
        Payment,
        "Что оплачивается: устройства",
        "доп. устройства: +{count}",
        &[COUNT, PAY_TOTAL],
    ),
    text(
        "pay.what_gift",
        Payment,
        "Что оплачивается: подарок",
        "подарок: «{tariff}» на {term}",
        &[TARIFF, TERM, PAY_TOTAL, PACKAGE_TRAFFIC],
    ),
    text(
        "pay.what_traffic",
        Payment,
        "Что оплачивается: трафик",
        "трафик: +{gb} ГБ",
        &[GB, PAY_TOTAL],
    ),
    text(
        "login.title",
        Login,
        "Заголовок",
        "<b>Вход в кабинет</b>",
        &[],
    ),
    text("login.account", Login, "Аккаунт", "Аккаунт: {who}", &[WHO]),
    line("login.ip", Login, "Откуда вход", "Откуда: {ip}", &[IP]),
    line(
        "login.browser",
        Login,
        "Браузер",
        "Браузер: {agent}",
        &[AGENT],
    ),
    text(
        "login.hint",
        Login,
        "Подсказка",
        "Если вход запросили вы — подтвердите. Если нет — нажмите «Это не я».",
        &[],
    ),
    button(
        "login.btn.confirm",
        Login,
        "Кнопка подтверждения",
        "Подтвердить вход",
        &[],
    ),
    button(
        "login.btn.reject",
        Login,
        "Кнопка «Это не я»",
        "Это не я",
        &[],
    ),
    text(
        "login.confirmed",
        Login,
        "Вход подтверждён",
        "Вход подтверждён. Вернитесь в кабинет.",
        &[],
    ),
    text(
        "login.rejected",
        Login,
        "Вход отклонён",
        "Вход отклонён. Если это были не вы, ничего делать не нужно.",
        &[],
    ),
    text(
        "login.expired",
        Login,
        "Запрос устарел",
        "Запрос на вход устарел. Начните вход в кабинете заново.",
        &[],
    ),
    text(
        "login.error",
        Login,
        "Ошибка входа",
        "Вход в кабинет: {error}",
        &[ERROR],
    ),
    text(
        "login.limit",
        Login,
        "Новый аккаунт с сайта: предел с адреса",
        "Для входа на сайт нужен аккаунт, а создать новый с вашего адреса сейчас нельзя. Отправьте /start, чтобы пользоваться ботом, или попробуйте войти на сайт позже.",
        &[],
    ),
    text(
        "login.busy",
        Login,
        "Новый аккаунт с сайта: слишком много сразу",
        "Сейчас на сайте создаётся слишком много новых аккаунтов. Попробуйте войти ещё раз через минуту или отправьте /start, чтобы пользоваться ботом.",
        &[],
    ),
    text(
        "link.title",
        Login,
        "Привязка Telegram: заголовок",
        "<b>Привязка Telegram</b>",
        &[],
    ),
    text(
        "link.account",
        Login,
        "Привязка Telegram: аккаунт на сайте",
        "Аккаунт на {site}: {account}",
        &[SITE, MASKED],
    ),
    text(
        "link.who",
        Login,
        "Привязка Telegram: ваш Telegram",
        "Ваш Telegram: {who}",
        &[WHO],
    ),
    text(
        "link.empty",
        Login,
        "Привязка Telegram: пустой аккаунт закроется",
        "У этого Telegram есть свой аккаунт в боте, но он пустой: без подписок и оплат. После привязки Telegram перейдёт к аккаунту на сайте, а пустой аккаунт бота закроется.",
        &[],
    ),
    text(
        "link.hint",
        Login,
        "Привязка Telegram: подсказка",
        "Это не вход на сайт. После привязки бот и приложение откроют этот аккаунт, и через ваш Telegram можно будет войти в него на сайте. Если привязку начинали не вы, нажмите «Отменить».",
        &[],
    ),
    button(
        "link.btn.confirm",
        Login,
        "Привязка Telegram: кнопка «Привязать»",
        "Привязать",
        &[],
    ),
    button(
        "link.btn.cancel",
        Login,
        "Привязка Telegram: кнопка «Отменить»",
        "Отменить",
        &[],
    ),
    text(
        "link.done",
        Login,
        "Привязка Telegram: готово",
        "Telegram привязан. Подписка и оплата теперь доступны и здесь, в боте.",
        &[],
    ),
    line(
        "link.bonus_done",
        Login,
        "Привязка Telegram: бонус начислен",
        "На баланс начислено {bonus} — бонус за привязку Telegram.",
        &[TELEGRAM_BONUS],
    ),
    text(
        "link.same",
        Login,
        "Привязка Telegram: уже привязан",
        "Этот Telegram уже привязан к вашему аккаунту.",
        &[],
    ),
    text(
        "link.canceled",
        Login,
        "Привязка Telegram: отмена",
        "Привязка отменена, ничего не изменилось.",
        &[],
    ),
    text(
        "link.error",
        Login,
        "Привязка Telegram: ошибка",
        "Привязка Telegram: {error}",
        &[ERROR],
    ),
    text(
        "email.title",
        Login,
        "Вход по почте: заголовок",
        "<b>Вход по почте</b>",
        &[],
    ),
    text(
        "email.none",
        Login,
        "Вход по почте: почта не привязана",
        "Почта не привязана. Привяжите её, чтобы входить в кабинет на сайте, если Telegram не работает.",
        &[],
    ),
    text(
        "email.current",
        Login,
        "Вход по почте: привязанная почта",
        "Почта: {email}",
        &[EMAIL],
    ),
    text(
        "email.unconfirmed",
        Login,
        "Вход по почте: почта не подтверждена",
        "Почта не подтверждена. Подтвердите её кодом из письма, чтобы восстанавливать по ней пароль.",
        &[],
    ),
    line(
        "email.bonus_offer",
        Login,
        "Вход по почте: бонус за привязку",
        "За привязку почты начислим {bonus} на баланс.",
        &[EMAIL_BONUS],
    ),
    line(
        "email.bonus_done",
        Login,
        "Почта привязана: бонус начислен",
        "На баланс начислено {bonus} — бонус за привязку почты.",
        &[EMAIL_BONUS],
    ),
    text(
        "email.password_yes",
        Login,
        "Вход по почте: пароль задан",
        "Пароль для сайта задан.",
        &[],
    ),
    text(
        "email.password_no",
        Login,
        "Вход по почте: пароля нет",
        "Пароль для сайта не задан.",
        &[],
    ),
    text(
        "email.how_password",
        Login,
        "Как войти по почте и паролю",
        "Если Telegram не работает, откройте {url}, выберите «Почта» и войдите с адресом {email} и паролем. Забыли пароль — нажмите «Забыли пароль?», код для нового пароля придёт на почту.",
        &[CABINET, EMAIL],
    ),
    text(
        "email.how_no_letters",
        Login,
        "Как войти по почте и паролю, пока письма не отправляются",
        "Если Telegram не работает, откройте {url}, выберите «Почта» и войдите с адресом {email} и паролем. Забыли пароль — напишите в поддержку.",
        &[CABINET, EMAIL],
    ),
    text(
        "email.how_code",
        Login,
        "Как войти по коду из письма",
        "Если Telegram не работает, откройте {url}, выберите «Почта», введите {email} и нажмите «Прислать код»: код для входа придёт в письме.",
        &[CABINET, EMAIL],
    ),
    text(
        "email.ask",
        Login,
        "Просьба прислать почту",
        "Пришлите адрес почты одним сообщением. На него придёт код подтверждения.",
        &[],
    ),
    text(
        "email.ask_no_code",
        Login,
        "Просьба прислать почту без кода",
        "Пришлите адрес почты одним сообщением. Кода подтверждения не будет, поэтому проверьте адрес.",
        &[],
    ),
    text(
        "email.invalid",
        Login,
        "Адрес почты с ошибкой",
        "В адресе ошибка. Пришлите адрес целиком, например name@example.com.",
        &[],
    ),
    text(
        "email.ask_app_code",
        Login,
        "Просьба прислать код из приложения",
        "Вход в аккаунт защищён кодом из приложения. Чтобы привязать {email}, пришлите шестизначный код из приложения-аутентификатора.",
        &[EMAIL],
    ),
    text(
        "email.ask_password",
        Login,
        "Просьба прислать пароль для смены почты",
        "Чтобы сменить почту на {email}, пришлите текущий пароль для сайта. Бот сразу удалит сообщение с паролем, но его текст может остаться в уведомлениях на телефоне.",
        &[EMAIL],
    ),
    text(
        "email.change_in_app",
        Login,
        "Смена почты в приложении",
        "Чтобы сменить почту, нужен пароль для сайта. Введите его в приложении: так пароль не останется в переписке.",
        &[],
    ),
    text(
        "email.code_sent",
        Login,
        "Код отправлен",
        "Код отправлен на {email}. Пришлите его сюда, он действует {minutes}.",
        &[EMAIL, MINUTES],
    ),
    text(
        "email.code_again",
        Login,
        "Просьба прислать код ещё раз",
        "Пришлите код из письма на {email} или запросите новый.",
        &[EMAIL],
    ),
    text(
        "email.linked",
        Login,
        "Почта привязана",
        "Почта {email} привязана.",
        &[EMAIL],
    ),
    text(
        "email.linked_no_code",
        Login,
        "Почта привязана без кода",
        "Почта {email} привязана без проверки: письма сейчас не отправляются. Войти на сайт по ней можно только с паролем.",
        &[EMAIL],
    ),
    text(
        "email.confirmed",
        Login,
        "Почта подтверждена",
        "Почта {email} подтверждена.",
        &[EMAIL],
    ),
    text(
        "email.set_password_app",
        Login,
        "Просьба задать пароль в приложении",
        "Теперь задайте пароль для сайта: кнопка ниже откроет окно в приложении.",
        &[],
    ),
    text(
        "email.set_password_chat",
        Login,
        "Просьба прислать пароль в чат",
        "Теперь задайте пароль для сайта: пришлите его следующим сообщением, не короче 10 символов. Бот сразу удалит сообщение с паролем, но его текст может остаться в уведомлениях на телефоне. Если не хотите присылать пароль в чат, задайте его в кабинете: {url}",
        &[CABINET],
    ),
    text(
        "email.password_saved",
        Login,
        "Пароль задан",
        "Пароль для сайта задан.",
        &[],
    ),
    text(
        "email.secret_left",
        Login,
        "Сообщение с паролем не удалилось",
        "Не получилось удалить ваше сообщение из чата. Удалите его сами.",
        &[],
    ),
    text(
        "email.off",
        Login,
        "Почту привязать нельзя",
        "Привязать почту сейчас нельзя: вход на сайт выключен или письма не отправляются. Если нужна помощь, напишите в поддержку.",
        &[],
    ),
    text(
        "email.error",
        Login,
        "Ошибка при привязке почты",
        "{error}",
        &[ERROR],
    ),
    button(
        "email.btn.link",
        Login,
        "Кнопка «Привязать почту»",
        "Привязать почту",
        &[],
    ),
    button(
        "email.btn.confirm",
        Login,
        "Кнопка «Подтвердить почту»",
        "Подтвердить почту",
        &[],
    ),
    button(
        "email.btn.change",
        Login,
        "Кнопка «Сменить почту»",
        "Сменить почту",
        &[],
    ),
    button(
        "email.btn.change_app",
        Login,
        "Кнопка смены почты в приложении",
        "Сменить почту в приложении",
        &[],
    ),
    button(
        "email.btn.password",
        Login,
        "Кнопка «Задать пароль»",
        "Задать пароль",
        &[],
    ),
    button(
        "email.btn.resend",
        Login,
        "Кнопка нового кода",
        "Отправить код ещё раз",
        &[],
    ),
    button(
        "email.btn.other",
        Login,
        "Кнопка другой почты",
        "Указать другую почту",
        &[],
    ),
    text(
        "docs.intro",
        Documents,
        "Перед первым входом",
        "Прежде чем начать, ознакомьтесь с документами:\n",
        &[],
    ),
    text(
        "docs.item",
        Documents,
        "Строка документа",
        "• <a href=\"{url}\">{title}</a>",
        &[TITLE, URL],
    ),
    text(
        "docs.agree",
        Documents,
        "Согласие",
        "\nНажимая «Принимаю», вы соглашаетесь с ними.",
        &[],
    ),
    button(
        "docs.btn.accept",
        Documents,
        "Кнопка согласия",
        "Принимаю",
        &[],
    ),
    text(
        "docs.list_title",
        Documents,
        "Заголовок списка документов",
        "<b>Документы</b>",
        &[],
    ),
    text(
        "channel.gate",
        Channel,
        "Просьба подписаться",
        "Чтобы пользоваться ботом, подпишитесь на наш канал «{channel}».\n\nПотом вернитесь сюда и нажмите «Проверить подписку».",
        &[CHANNEL],
    ),
    text(
        "channel.not_yet",
        Channel,
        "Подписка ещё не видна (всплывающее окно)",
        "Подписка пока не видна. Подпишитесь на канал и нажмите «Проверить подписку» ещё раз.",
        &[],
    ),
    text(
        "channel.suggest",
        Channel,
        "Напоминание о канале",
        "Подпишитесь на наш канал «{channel}»: там новости сервиса и акции.",
        &[CHANNEL],
    ),
    button(
        "channel.btn.subscribe",
        Channel,
        "Кнопка «Подписаться на канал»",
        "Подписаться на канал",
        &[],
    ),
    button(
        "channel.btn.check",
        Channel,
        "Кнопка «Проверить подписку»",
        "Проверить подписку",
        &[],
    ),
    hideable(
        "channel.btn.support",
        Channel,
        "Кнопка «Поддержка»",
        "Поддержка",
    ),
    text(
        "channel.gate_bonus",
        Channel,
        "Просьба подписаться, с бонусом",
        "Чтобы пользоваться ботом, подпишитесь на наш канал «{channel}». За подписку начислим <b>{bonus}</b> на баланс.\n\nПотом вернитесь сюда и нажмите «Проверить подписку».",
        &[CHANNEL, CHANNEL_BONUS],
    ),
    text(
        "channel.suggest_bonus",
        Channel,
        "Напоминание о канале, с бонусом",
        "Подпишитесь на наш канал «{channel}»: там новости сервиса и акции.\n\nЗа подписку начислим <b>{bonus}</b> на баланс — подпишитесь и нажмите «Получить {bonus}».",
        &[CHANNEL, CHANNEL_BONUS],
    ),
    button(
        "channel.btn.bonus",
        Channel,
        "Кнопка «Получить бонус»",
        "Получить {bonus}",
        &[CHANNEL_BONUS],
    ),
    text(
        "channel.bonus_done",
        Channel,
        "Бонус за подписку начислен",
        "Подписка на канал «{channel}» подтверждена, на баланс начислено <b>{bonus}</b>.",
        &[CHANNEL, CHANNEL_BONUS],
    ),
    text(
        "channel.bonus_not_yet",
        Channel,
        "Бонус: подписка ещё не видна (всплывающее окно)",
        "Подписка пока не видна. Подпишитесь на канал и нажмите «Получить {bonus}» ещё раз.",
        &[CHANNEL_BONUS],
    ),
    text(
        "channel.bonus_unknown",
        Channel,
        "Бонус: подписку не удалось проверить (всплывающее окно)",
        "Сейчас не получается проверить подписку. Попробуйте ещё раз через несколько минут.",
        &[],
    ),
    text(
        "channel.bonus_taken",
        Channel,
        "Бонус уже начислен (всплывающее окно)",
        "Бонус за подписку уже начислен.",
        &[],
    ),
    text(
        "channel.bonus_off",
        Channel,
        "Бонус больше не начисляется (всплывающее окно)",
        "Бонус за подписку сейчас не начисляется.",
        &[],
    ),
    text(
        "notify.payment_paid",
        Notify,
        "Оплата получена",
        "Оплата {amount} получена. Подписка обновится в течение минуты.",
        &[AMOUNT],
    ),
    text(
        "notify.payment_paid_plain",
        Notify,
        "Оплата получена, без суммы",
        "Оплата получена. Подписка обновится в течение минуты.",
        &[],
    ),
    text(
        "notify.topup_done",
        Notify,
        "Баланс пополнен",
        "Баланс пополнен на {amount}.",
        &[AMOUNT],
    ),
    text(
        "notify.topup_done_bonus",
        Notify,
        "Баланс пополнен с бонусом",
        "На баланс пришло {total}: {amount} и бонус {bonus}.",
        &[TOTAL_BONUS, AMOUNT, TOPUP_BONUS],
    ),
    text(
        "notify.topup_done_plain",
        Notify,
        "Баланс пополнен, без суммы",
        "Баланс пополнен.",
        &[],
    ),
    text(
        "notify.subscription_ready",
        Notify,
        "Подписка готова",
        "Подписка готова и действует до {date}. Ссылка — в разделе «Подписка».",
        &[DATE, URL],
    ),
    text(
        "notify.subscription_ready_plain",
        Notify,
        "Подписка готова, без даты",
        "Подписка готова. Ссылка — в разделе «Подписка».",
        &[URL],
    ),
    text(
        "notify.subscription_renewed",
        Notify,
        "Подписка продлена",
        "Подписка продлена до {date}.",
        &[DATE],
    ),
    text(
        "notify.subscription_renewed_plain",
        Notify,
        "Подписка продлена, без даты",
        "Подписка продлена.",
        &[],
    ),
    text(
        "notify.subscription_expiring",
        Notify,
        "Подписка заканчивается",
        "Подписка закончится {date}. Продлите её, чтобы VPN не отключился.",
        &[DATE],
    ),
    text(
        "notify.subscription_expiring_plain",
        Notify,
        "Подписка заканчивается, без даты",
        "Подписка скоро закончится. Продлите её, чтобы VPN не отключился.",
        &[],
    ),
    text(
        "notify.subscription_grace",
        Notify,
        "Отсрочка после окончания подписки",
        "Подписка закончилась, но VPN продолжит работать до {date}. Продлите её, чтобы VPN не отключился. Дни отсрочки войдут в новый срок.",
        &[DATE],
    ),
    text(
        "notify.subscription_grace_plain",
        Notify,
        "Отсрочка после окончания подписки, без даты",
        "Подписка закончилась, но VPN ещё поработает несколько дней. Продлите её, чтобы VPN не отключился. Дни отсрочки войдут в новый срок.",
        &[],
    ),
    text(
        "notify.subscription_grace_limited",
        Notify,
        "Отсрочка, работают только Telegram и оплата",
        "Подписка закончилась. До {date} через VPN работают только Telegram и оплата. Продлите подписку, чтобы вернуть полный доступ. Если Telegram не открывается, обновите подписку в VPN-приложении. Дни отсрочки войдут в новый срок.",
        &[DATE],
    ),
    text(
        "notify.subscription_grace_limited_plain",
        Notify,
        "Отсрочка, работают только Telegram и оплата, без даты",
        "Подписка закончилась. Несколько дней через VPN будут работать только Telegram и оплата. Продлите подписку, чтобы вернуть полный доступ. Если Telegram не открывается, обновите подписку в VPN-приложении. Дни отсрочки войдут в новый срок.",
        &[],
    ),
    text(
        "notify.subscription_grace_ending",
        Notify,
        "Отсрочка заканчивается",
        "Отсрочка закончится {date}, после этого VPN отключится. Продлите подписку, чтобы вернуть полный доступ. Дни отсрочки войдут в новый срок.",
        &[DATE],
    ),
    text(
        "notify.subscription_grace_ending_plain",
        Notify,
        "Отсрочка заканчивается, без даты",
        "Отсрочка скоро закончится, после этого VPN отключится. Продлите подписку, чтобы вернуть полный доступ. Дни отсрочки войдут в новый срок.",
        &[],
    ),
    text(
        "notify.subscription_grace_exhausted",
        Notify,
        "Трафик отсрочки закончился",
        "Трафик на время отсрочки закончился, VPN отключён. Продлите подписку, чтобы вернуть полный доступ. Прошедшие дни отсрочки войдут в новый срок.",
        &[],
    ),
    text(
        "notify.autorenew_success",
        Notify,
        "Автопродление с баланса",
        "Подписка «{tariff}» продлена до {date}. С баланса списано {amount}. Остаток на балансе: {balance}.",
        &[TARIFF, DATE, AMOUNT, BALANCE],
    ),
    text(
        "notify.autorenew_success_card",
        Notify,
        "Автопродление с сохранённой карты",
        "Подписка «{tariff}» продлена до {date}. С карты списано {amount}.",
        &[TARIFF, DATE, AMOUNT, BALANCE],
    ),
    text(
        "notify.autorenew_upcoming",
        Notify,
        "Скоро автопродление",
        "{date} попробуем списать {amount} за продление подписки.",
        &[DATE, AMOUNT, TARIFF, BALANCE],
    ),
    text(
        "notify.autorenew_upcoming_plain",
        Notify,
        "Скоро автопродление, без суммы",
        "Скоро продлим подписку. Если на балансе не хватит, пополните его заранее.",
        &[],
    ),
    text(
        "notify.autorenew_failed",
        Notify,
        "Автопродление не прошло",
        "Не получилось продлить подписку: не хватает {missing}. Пополните баланс — продлим автоматически.",
        &[MISSING, TARIFF, AMOUNT, BALANCE],
    ),
    text(
        "notify.autorenew_failed_plain",
        Notify,
        "Автопродление не прошло, без суммы",
        "Не получилось продлить подписку. Пополните баланс — продлим автоматически.",
        &[],
    ),
    text(
        "notify.autorenew_burn",
        Notify,
        "Автопродление не прошло: когда сгорит остаток трафика",
        "Пополните баланс до {date}, иначе остаток трафика {traffic} сгорит.",
        &[DATE, LEFTOVER],
    ),
    text(
        "notify.autorenew_pay",
        Notify,
        "Продлите вручную (баланс выключен)",
        "Продлить подписку автоматически не получилось. Продлите её до {date}, чтобы VPN не отключился.",
        &[DATE],
    ),
    text(
        "notify.autorenew_pay_plain",
        Notify,
        "Продлите вручную, без даты",
        "Продлить подписку автоматически не получилось. Продлите её вручную, чтобы VPN не отключился.",
        &[],
    ),
    text(
        "notify.autorenew_pay_burn",
        Notify,
        "Продлите вручную: когда сгорит остаток трафика",
        "Оплатите продление до {date}, иначе остаток трафика {traffic} сгорит.",
        &[DATE, LEFTOVER],
    ),
    text(
        "notify.autorenew_disabled",
        Notify,
        "Автопродление выключено",
        "Автопродление выключено: оплатить не удалось. Продлите подписку вручную.",
        &[],
    ),
    text(
        "notify.renewal_cancelled",
        Notify,
        "Автопродление через платёжку отключено",
        "Автопродление через {provider} отключено, больше списаний не будет. Подписка действует до {date}.",
        &[PAY_PROVIDER, DATE],
    ),
    text(
        "notify.renewal_cancelled_plain",
        Notify,
        "Автопродление через платёжку отключено, без даты",
        "Автопродление через {provider} отключено, больше списаний не будет.",
        &[PAY_PROVIDER],
    ),
    text(
        "notify.renewal_upcoming",
        Notify,
        "Завтра платёжка спишет продление",
        "{date} {provider} спишет {amount} за продление подписки. Если продлевать не нужно, отключите автопродление заранее.",
        &[DATE, PAY_PROVIDER, AMOUNT, TARIFF],
    ),
    text(
        "notify.renewal_upcoming_plain",
        Notify,
        "Завтра платёжка спишет продление, без даты",
        "Скоро {provider} спишет {amount} за продление подписки. Если продлевать не нужно, отключите автопродление заранее.",
        &[PAY_PROVIDER, AMOUNT, TARIFF],
    ),
    text(
        "notify.renewal_past_due",
        Notify,
        "Платёжка не смогла списать продление",
        "{provider} не смогла списать {amount} за продление. Подписка действует до {date}: если списание пройдёт раньше, она продлится сама, иначе автопродление отключится. Проверьте, хватает ли денег на счёте, или продлите подписку вручную.",
        &[PAY_PROVIDER, AMOUNT, DATE],
    ),
    text(
        "notify.renewal_past_due_plain",
        Notify,
        "Платёжка не смогла списать продление, без даты",
        "{provider} не смогла списать {amount} за продление. Если списание не пройдёт до конца срока, автопродление отключится. Проверьте, хватает ли денег на счёте, или продлите подписку вручную.",
        &[PAY_PROVIDER, AMOUNT],
    ),
    text(
        "notify.autorenew_after_off",
        Notify,
        "Списание ушло до выключения автопродления",
        "Списание {amount} за продление ушло до того, как автопродление выключили, поэтому подписка продлена до {date}. Если продление не нужно, напишите в поддержку — вернём деньги.",
        &[AMOUNT, DATE],
    ),
    text(
        "notify.autorenew_after_off_plain",
        Notify,
        "Списание ушло до выключения автопродления, без суммы",
        "Списание за продление ушло до того, как автопродление выключили, поэтому подписка продлена. Если продление не нужно, напишите в поддержку — вернём деньги.",
        &[],
    ),
    text(
        "notify.payment_refunded_blocked",
        Notify,
        "Оплата возвращена: аккаунт заблокирован",
        "Оплата {amount} возвращена: аккаунт заблокирован, заказ не выдан.",
        &[AMOUNT],
    ),
    text(
        "notify.payment_refunded_blocked_plain",
        Notify,
        "Оплата возвращена, без суммы",
        "Оплата возвращена: аккаунт заблокирован, заказ не выдан.",
        &[],
    ),
    text(
        "notify.stars_refunded",
        Notify,
        "Звёзды за покупку возвращены",
        "Звёзды за покупку «{label}» возвращены: {stars}.",
        &[PURCHASE, REFUNDED_STARS],
    ),
    text(
        "notify.stars_refunded_plain",
        Notify,
        "Звёзды возвращены, покупка неизвестна",
        "Звёзды возвращены: {stars}.",
        &[REFUNDED_STARS],
    ),
    text(
        "notify.support_reply",
        Notify,
        "Ответ поддержки",
        "<b>Ответ поддержки</b>\n\n{body}",
        &[BODY],
    ),
    text(
        "notify.gift_ready",
        Notify,
        "Подарок оплачен",
        "Подарок оплачен: «{tariff}» на {term}.\nКод: <code>{code}</code>",
        &[TARIFF, TERM, GIFT_CODE, PACKAGE_TRAFFIC],
    ),
    line(
        "notify.gift_ready_link",
        Notify,
        "Подарок: ссылка для бота",
        "Отправьте другу ссылку — подарок активируется в боте:\n{link}",
        &[GIFT_LINK],
    ),
    line(
        "notify.gift_ready_cabinet",
        Notify,
        "Подарок: ссылка для кабинета",
        "Или на сайте: {url}",
        &[URL],
    ),
    line(
        "notify.gift_ready_until",
        Notify,
        "Подарок: до какого числа действует код",
        "Код действует до {date}.",
        &[DATE],
    ),
    text(
        "notify.gift_redeemed",
        Notify,
        "Подарок активирован",
        "Ваш подарок <code>{code}</code> активировали: «{tariff}» на {term}.",
        &[GIFT_CODE, TARIFF, TERM, PACKAGE_TRAFFIC],
    ),
    hideable(
        "notify.btn.gifts",
        Notify,
        "Кнопка «Мои подарки»",
        "Мои подарки",
    ),
    text(
        "notify.referral_credit",
        Notify,
        "Начисление за друга",
        "Начислено {amount} за оплату приглашённого друга.",
        &REFERRAL_PAID,
    ),
    text(
        REFERRAL_JOINED,
        Notify,
        "Новый реферал",
        "Новый друг по вашей ссылке: {referral}.",
        &[REFERRAL_NAME, REFERRAL_PERCENT, REFERRAL_LEVEL],
    ),
    text(
        REFERRAL_LEVEL1,
        Notify,
        "Оплата реферала первого уровня",
        "Начислено {amount} за оплату приглашённого друга.",
        &REFERRAL_PAID,
    ),
    text(
        REFERRAL_LEVEL2,
        Notify,
        "Оплата реферала второго уровня",
        "Начислено {amount} за оплату приглашённого друга.",
        &REFERRAL_PAID,
    ),
    text(
        "notify.referral_admin_credit",
        Notify,
        "Начисление на реферальный баланс",
        "Начислено {amount} на реферальный баланс.",
        &[AMOUNT],
    ),
    line(
        "notify.link_tariff",
        Notify,
        "Новая ссылка: для какой подписки",
        "Подписка «{tariff}».",
        &[TARIFF],
    ),
    text(
        "notify.balance_admin_credit",
        Notify,
        "Баланс: начисление администратором",
        "На ваш баланс начислено {amount}.",
        &[AMOUNT],
    ),
    text(
        "notify.balance_admin_debit",
        Notify,
        "Баланс: списание администратором",
        "С вашего баланса списано {amount}. Если есть вопросы, напишите в поддержку.",
        &[AMOUNT],
    ),
    text(
        "notify.personal_discount",
        Notify,
        "Личная скидка: выдана",
        "У вас личная скидка {percent}%. Она применится сама при оплате подписки.",
        &[DISCOUNT_PERCENT],
    ),
    line(
        "notify.personal_discount_once",
        Notify,
        "Личная скидка: на одну оплату",
        "Её можно использовать один раз.",
        &[],
    ),
    line(
        "notify.personal_discount_tariffs",
        Notify,
        "Личная скидка: на какие тарифы",
        "Тарифы со скидкой: {tariffs}.",
        &[DISCOUNT_TARIFFS],
    ),
    line(
        "notify.personal_discount_until",
        Notify,
        "Личная скидка: до какого числа",
        "Действует до {date}.",
        &[DATE],
    ),
    hideable(
        "notify.btn.plans",
        Notify,
        "Кнопка «Выбрать тариф»",
        "Выбрать тариф",
    ),
    text(
        "notify.referral_reward",
        Notify,
        "Подарок за друга",
        "Приглашённый друг оплатил подписку. Ваш подарок: {gift}.",
        &[FRIEND_GIFT],
    ),
    text(
        "notify.referral_reward_waiting",
        Notify,
        "Подарок за друга ждёт подписку",
        "Приглашённый друг оплатил подписку. Ваш подарок: {gift}. Дни добавятся, как только у вас появится подписка.",
        &[FRIEND_GIFT],
    ),
    text(
        "notify.referral_welcome",
        Notify,
        "Бонус приглашённому на баланс",
        "Бонус за приглашение: {amount} на баланс.",
        &[AMOUNT],
    ),
    line(
        "notify.referral_welcome_left",
        Notify,
        "Бонус приглашённому: сколько оплат осталось",
        "С бонусом ещё {left}.",
        &[WELCOME_LEFT],
    ),
    text(
        "notify.referral_welcome_days",
        Notify,
        "Бонус приглашённому: дни",
        "Бонус за приглашение: {days} к подписке.",
        &[DAYS],
    ),
    text(
        "notify.withdrawal_paid",
        Notify,
        "Вывод выплачен",
        "Заявка на вывод {amount} выплачена.",
        &[AMOUNT],
    ),
    text(
        "notify.withdrawal_rejected",
        Notify,
        "Вывод отклонён с причиной",
        "Заявка на вывод {amount} отклонена: {comment}. Деньги вернулись на реферальный баланс.",
        &[AMOUNT, COMMENT],
    ),
    text(
        "notify.contest_won",
        Notify,
        "Победа в конкурсе",
        "Вы победили в конкурсе «{title}»!\nПриз: {prize}. {result}",
        &[TITLE, PRIZE, RESULT],
    ),
    text(
        "notify.contest_won_code",
        Notify,
        "Промокод победителя",
        "Ваш промокод: <code>{code}</code> — введите его при оплате.",
        &[CODE],
    ),
    text(
        "notify.contest_waiting",
        Notify,
        "Победа, приз ждёт подписку",
        "Вы победили в конкурсе «{title}»!\nПриз: {prize}. Дни добавятся, как только у вас появится подписка.",
        &[TITLE, PRIZE],
    ),
    text(
        "notify.contest_won_place",
        Notify,
        "Призовое место в конкурсе",
        "Вы заняли {place} место в конкурсе «{title}»!\nПриз: {prize}. {result}",
        &[PLACE, TITLE, PRIZE, RESULT],
    ),
    text(
        "notify.contest_waiting_place",
        Notify,
        "Призовое место, приз ждёт подписку",
        "Вы заняли {place} место в конкурсе «{title}»!\nПриз: {prize}. Дни добавятся, как только у вас появится подписка.",
        &[PLACE, TITLE, PRIZE],
    ),
    text(
        "notify.carryover_approved",
        Notify,
        "Перенос подписки одобрен",
        "Заявка на перенос из «{service}» одобрена: добавили {term}.",
        &[SERVICE, TERM],
    ),
    text(
        "notify.carryover_note",
        Notify,
        "Сообщение к одобренному переносу",
        "Сообщение: {comment}",
        &[OPERATOR_NOTE],
    ),
    text(
        "notify.carryover_rejected",
        Notify,
        "Перенос подписки отклонён",
        "Заявка на перенос из «{service}» отклонена: {comment}",
        &[SERVICE, COMMENT],
    ),
    text(
        "notify.withdrawal_rejected_plain",
        Notify,
        "Вывод отклонён",
        "Заявка на вывод {amount} отклонена. Деньги вернулись на реферальный баланс.",
        &[AMOUNT],
    ),
    text(
        "notify.traffic_warning",
        Notify,
        "Превышен порог трафика",
        "{when} через VPN прошло {used} — больше лимита {limit} {per}. Пожалуйста, снизьте нагрузку, иначе доступ могут временно ограничить.",
        &[WHEN, USED, LIMIT, PER, TARIFF, SUB_INDEX],
    ),
    text(
        "notify.traffic_restricted",
        Notify,
        "Доступ ограничен из-за трафика",
        "{when} через VPN прошло {used} при лимите {limit} {per}. Доступ временно ограничен до {until}, потом включится сам.",
        &[WHEN, USED, LIMIT, PER, UNTIL, TARIFF, SUB_INDEX],
    ),
    text(
        "notify.traffic_lifted",
        Notify,
        "Ограничение по трафику снято",
        "Ограничение по трафику снято, VPN снова работает.",
        &[TARIFF, SUB_INDEX],
    ),
    text(
        "notify.node_quota_early",
        Notify,
        "Квота на серверы: трафик заканчивается",
        "На серверах «{title}» осталось {left}: израсходовано {used} из {limit} {per}. Счётчик обновится {until}.",
        &[
            TITLE,
            USED,
            LIMIT,
            LEFT_TRAFFIC,
            PER,
            UNTIL,
            TARIFF,
            SUB_INDEX,
        ],
    ),
    text(
        "notify.node_quota_warning",
        Notify,
        "Квота на серверы: лимит израсходован",
        "На серверах «{title}» израсходовано {used} из {limit} {per}.",
        &[TITLE, USED, LIMIT, PER, UNTIL, TARIFF, SUB_INDEX],
    ),
    text(
        "notify.node_quota_cut",
        Notify,
        "Квота на серверы: серверы отключены",
        "Трафик на серверах «{title}» закончился: {used} из {limit} {per}. Они вернутся {until}, остальные серверы работают как обычно.",
        &[TITLE, USED, LIMIT, PER, UNTIL, TARIFF, SUB_INDEX],
    ),
    text(
        "notify.node_quota_back",
        Notify,
        "Квота на серверы: серверы вернулись",
        "Серверы «{title}» снова доступны. Если их нет в списке, обновите подписку в приложении.",
        &[TITLE, TARIFF, SUB_INDEX],
    ),
    text(
        "notify.torrent_warning",
        Notify,
        "Торренты через VPN",
        "Похоже, через ваш VPN качают торренты. Пожалуйста, закройте торрент-клиент на всех устройствах или пустите его мимо VPN, иначе доступ могут временно отключить.",
        &[TARIFF, SUB_INDEX],
    ),
    text(
        "notify.torrent_restricted",
        Notify,
        "Доступ отключён из-за торрентов",
        "Через ваш VPN качали торренты, поэтому доступ отключён до {until}. Потом он включится сам.",
        &[UNTIL, TARIFF, SUB_INDEX],
    ),
    text(
        "notify.torrent_lifted",
        Notify,
        "Доступ после торрентов снова открыт",
        "Доступ снова открыт. Пожалуйста, не качайте торренты через VPN.",
        &[TARIFF, SUB_INDEX],
    ),
    text(
        "notify.sharing_warning",
        Notify,
        "Подпиской пользуются посторонние",
        "Похоже, вашей подпиской пользуется кто-то ещё. Пожалуйста, не передавайте ссылку другим, иначе доступ могут временно отключить. Если это ошибка, напишите в поддержку.",
        &[],
    ),
    text(
        "notify.sharing_suspended",
        Notify,
        "Доступ отключён из-за посторонних",
        "Похоже, вашей подпиской пользуется кто-то ещё, поэтому доступ отключён до {until}. Потом он включится сам. Если это ошибка, напишите в поддержку.",
        &[UNTIL],
    ),
    text(
        "notify.sharing_resumed",
        Notify,
        "Доступ после отключения за посторонних снова открыт",
        "Доступ снова открыт. Пожалуйста, не передавайте ссылку на подписку другим.",
        &[],
    ),
    text(
        "notify.oauth_linked",
        Notify,
        "Привязан вход через Google, Apple или Яндекс",
        "К вашему аккаунту привязан вход через {provider}: {account}. Если это сделали не вы, сразу напишите в поддержку.",
        &[PROVIDER, ACCOUNT],
    ),
    text(
        "notify.oauth_unlinked",
        Notify,
        "Отвязан вход через Google, Apple или Яндекс",
        "Вы подтвердили почту кодом, поэтому мы отвязали вход через Google, Apple или Яндекс, привязанный до подтверждения, и завершили все сеансы на сайте. Если этот вход привязывали вы, привяжите его снова в разделе «Безопасность».",
        &[],
    ),
    text(
        "notify.password_issued",
        Notify,
        "Выдан пароль для сайта",
        "Администратор выдал вам временный пароль для входа на сайт. При первом входе с ним задайте свой пароль. Если вы не просили новый пароль, сразу напишите в поддержку.",
        &[],
    ),
    text(
        "notify.email_set",
        Notify,
        "Почта указана в админке",
        "Через поддержку в ваш аккаунт добавлена почта {email}. Если вы об этом не просили, сразу напишите в поддержку.",
        &[EMAIL],
    ),
    text(
        "notify.email_removed",
        Notify,
        "Почта отвязана в админке",
        "Через поддержку от вашего аккаунта отвязана почта {email}: входить по ней на сайт больше нельзя. Если вы об этом не просили, сразу напишите в поддержку.",
        &[EMAIL],
    ),
    text(
        "notify.email_bonus",
        Notify,
        "Бонус за привязку почты",
        "За привязку почты на баланс начислено {amount}.",
        &[AMOUNT],
    ),
    text(
        "notify.channel_bonus",
        Notify,
        "Бонус за подписку на канал",
        "За подписку на канал на баланс начислено {amount}.",
        &[AMOUNT],
    ),
    text(
        "notify.telegram_set",
        Notify,
        "Telegram привязан в админке",
        "Через поддержку к вашему аккаунту привязан этот Telegram: бот и мини-приложение теперь открывают его. Если вы об этом не просили, сразу напишите в поддержку.",
        &[],
    ),
    hideable(
        "notify.btn.subscription",
        Notify,
        "Кнопка «Подписка»",
        "Подписка",
    ),
    extra(
        "notify.btn.connect",
        Notify,
        "Кнопка «Подключить» в сообщении «Подписка готова»",
        "Подключить",
    ),
    extra(
        "notify.btn.ready_menu",
        Notify,
        "Кнопка «Главное меню» в сообщении «Подписка готова»",
        "Главное меню",
    ),
    hideable(
        "notify.btn.buy_traffic",
        Notify,
        "Кнопка «Докупить трафик»",
        "Докупить трафик",
    ),
    hideable("notify.btn.balance", Notify, "Кнопка «Баланс»", "Баланс"),
    hideable("notify.btn.extend", Notify, "Кнопка «Продлить»", "Продлить"),
    hideable(
        "notify.btn.ticket",
        Notify,
        "Кнопка «Открыть переписку»",
        "Открыть переписку",
    ),
    hideable("notify.btn.reply", Notify, "Кнопка «Ответить»", "Ответить"),
    hideable(
        "notify.btn.support",
        Notify,
        "Кнопка «Поддержка»",
        "Поддержка",
    ),
    hideable(
        "notify.btn.referral",
        Notify,
        "Кнопка «Пригласить друга»",
        "Пригласить друга",
    ),
    hideable(
        "notify.btn.contests",
        Notify,
        "Кнопка «Конкурсы»",
        "Конкурсы",
    ),
    hideable(
        "notify.btn.email",
        Notify,
        "Кнопка «Вход по почте»",
        "Вход по почте",
    ),
    button("common.btn.menu", Common, "Кнопка «В меню»", "В меню", &[]),
    button("common.btn.back", Common, "Кнопка «Назад»", "Назад", &[]),
    button(
        "common.btn.cancel",
        Common,
        "Кнопка «Отменить»",
        "Отменить",
        &[],
    ),
    button(
        "common.btn.subscription",
        Common,
        "Кнопка «Подписка» после оплаты",
        "Подписка",
        &[],
    ),
    text(
        "common.blocked",
        Common,
        "Аккаунт заблокирован",
        "Аккаунт заблокирован. Напишите в поддержку.",
        &[],
    ),
    text(
        "common.flood",
        Common,
        "Слишком много сообщений подряд",
        "Слишком много сообщений подряд. Бот ненадолго перестанет отвечать, попробуйте чуть позже.",
        &[],
    ),
    text(
        "common.busy",
        Common,
        "Слишком много новых пользователей",
        "Сейчас к боту приходит слишком много новых пользователей. Попробуйте ещё раз через минуту.",
        &[],
    ),
    text(
        "screens.stale",
        Common,
        "Своё меню обновилось или удалено",
        "Это меню обновилось. Откройте его заново из главного меню.",
        &[],
    ),
    text(
        "screens.unavailable",
        Common,
        "Число подписок не удалось узнать",
        "недоступно",
        &[],
    ),
];

const REFERRAL_SAMPLE: &str = "<b>Рефералы 1 уровня: {percent1}%</b>\nВы получаете {percent1}% с каждой оплаты тех, кто пришёл по вашей ссылке.\n{first_percent}% — {first_payments} друга.\nДруг получит {friend_bonus}.\nДруг получит скидку {friend_discount}.\n• Пришли по ссылке: {invited1}\n• Купили подписку: {buyers}\n• Доход с 1 уровня: {income1}\n\n<b>Рефералы 2 уровня: {percent2}%</b>\nИ ещё {percent2}% с оплат тех, кого пригласили ваши рефералы.\n• Пришли от рефералов: {invited2}\n• Доход со 2 уровня: {income2}\n\n<b>Рефералы 3 уровня: {percent3}%</b>\nИ {percent3}% с оплат тех, кого пригласили они.\n• Пришли на 3 уровне: {invited3}\n• Доход с 3 уровня: {income3}\n\n<b>Заработано за всё время: {earned}</b>\n• Выведено: {withdrawn}\n• Переведено на основной баланс: {transferred}\n• Доступно сейчас: {balance}\n\nСсылка на бота: <code>{bot_link}</code>\nСсылка на сайт: <code>{site_link}</code>\n\nЭтими деньгами можно оплатить подписку: переведите их на основной баланс.\nВывести можно от {min_withdrawal}.";
const REFERRAL_SAMPLE_EN: &str = "<b>Level 1 referrals: {percent1}%</b>\nYou get {percent1}% of every payment made by people who joined with your link.\n{first_percent}% — {first_payments} of a friend.\nYour friend gets {friend_bonus}.\nYour friend gets {friend_discount}.\n• Joined with your link: {invited1}\n• Bought a subscription: {buyers}\n• Level 1 income: {income1}\n\n<b>Level 2 referrals: {percent2}%</b>\nPlus {percent2}% of payments made by people your referrals invited.\n• Joined through your referrals: {invited2}\n• Level 2 income: {income2}\n\n<b>Level 3 referrals: {percent3}%</b>\nAnd {percent3}% of payments made by people they invited.\n• Joined at level 3: {invited3}\n• Level 3 income: {income3}\n\n<b>Earned so far: {earned}</b>\n• Withdrawn: {withdrawn}\n• Moved to main balance: {transferred}\n• Available now: {balance}\n\nBot link: <code>{bot_link}</code>\nWebsite link: <code>{site_link}</code>\n\nYou can pay for a subscription with this money: move it to your main balance.\nWithdrawals start from {min_withdrawal}.";

pub fn sample(key: &str, locale: Locale) -> Option<&'static str> {
    match (key, locale) {
        ("sub.list_item", _) => Some("{icon} #{sub_index} — {validity}{usage}"),
        ("bal.screen", Locale::Ru) => Some(
            "💼 <b>Мой баланс</b>\n\n💵 Доступно: <b>{balance}</b>\n👥 На реферальном балансе: {referral_balance}\n\n📊 Статистика:\n• 🛒 Потрачено с баланса: {spent}\n• 👥 Начислено от рефералов: {earned}",
        ),
        ("bal.screen", Locale::En) => Some(
            "💼 <b>My balance</b>\n\n💵 Available: <b>{balance}</b>\n👥 Referral balance: {referral_balance}\n\n📊 Statistics:\n• 🛒 Spent from balance: {spent}\n• 👥 Earned from referrals: {earned}",
        ),
        ("ref.screen", Locale::Ru) => Some(REFERRAL_SAMPLE),
        ("ref.screen", Locale::En) => Some(REFERRAL_SAMPLE_EN),
        _ => None,
    }
}

pub fn entry(key: &str) -> Option<&'static Entry> {
    CATALOG.iter().find(|e| e.key == key)
}

pub const REFERRAL_CREDIT: &str = "notify.referral_credit";
pub const REFERRAL_JOINED: &str = "notify.referral_joined";
pub const REFERRAL_LEVEL1: &str = "notify.referral_level1";
pub const REFERRAL_LEVEL2: &str = "notify.referral_level2";

pub fn follows(key: &str) -> Option<&'static str> {
    match key {
        REFERRAL_LEVEL1 | REFERRAL_LEVEL2 => Some(REFERRAL_CREDIT),
        "notify.autorenew_success" | "notify.autorenew_success_card" => {
            Some("notify.subscription_renewed")
        }
        _ => None,
    }
}

pub const TWINS_HIDDEN: &str = "Обе кнопки продления скрыть нельзя: оставьте «Продлить или сменить тариф» в главном меню или «Продлить» на экране «Подписка»";

pub fn twin(key: &str) -> Option<&'static str> {
    match key {
        "menu.btn.extend" => Some("sub.btn.extend"),
        "sub.btn.extend" => Some("menu.btn.extend"),
        _ => None,
    }
}

pub fn check_hidden(before: &ContentConfig, after: &ContentConfig) -> Result<(), EntryProblem> {
    match after.hidden_twins() {
        Some(key) if before.hidden_twins().is_none() => Err(problem(key, TWINS_HIDDEN)),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    Primary,
    Success,
    Danger,
}

impl ButtonStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            ButtonStyle::Primary => "primary",
            ButtonStyle::Success => "success",
            ButtonStyle::Danger => "danger",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl ButtonOverride {
    pub fn is_empty(&self) -> bool {
        self.text.is_none() && self.emoji_id.is_none() && self.style.is_none() && !self.hidden
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Translation {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: BTreeMap<String, String>,
}

impl Translation {
    pub fn is_empty(&self) -> bool {
        self.texts.is_empty() && self.buttons.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentConfig {
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    #[serde(default)]
    pub buttons: BTreeMap<String, ButtonOverride>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub module_labels: BTreeMap<String, crate::connect::Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_columns: Option<u8>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<String, crate::bot_layout::Rows>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<crate::bot_layout::LinkButton>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub show: BTreeMap<String, crate::bot_layout::Audience>,
    #[serde(
        default,
        skip_serializing_if = "crate::bot_layout::MenuMode::is_classic"
    )]
    pub menu_mode: crate::bot_layout::MenuMode,
    #[serde(
        default,
        skip_serializing_if = "crate::bot_connect::BotConnect::is_default"
    )]
    pub connect: crate::bot_connect::BotConnect,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub buy_ask: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trial_always_choose: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commands: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub added: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screen_links: Vec<crate::bot_layout::LinkButton>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withdraw_always: bool,
    #[serde(default, skip_serializing_if = "Translation::is_empty")]
    pub en: Translation,
}

impl ContentConfig {
    pub fn translation(&self, locale: Locale) -> Option<&Translation> {
        match locale {
            Locale::Ru => None,
            Locale::En => Some(&self.en),
        }
    }

    pub fn translation_mut(&mut self, locale: Locale) -> Option<&mut Translation> {
        match locale {
            Locale::Ru => None,
            Locale::En => Some(&mut self.en),
        }
    }

    pub fn hides(&self, key: &str) -> bool {
        match entry(key) {
            Some(entry) if entry.extra => !self.added.contains(key),
            Some(entry) if entry.optional => self.buttons.get(key).is_some_and(|b| b.hidden),
            _ => false,
        }
    }

    pub fn set_button(&mut self, key: &str, button: ButtonOverride) {
        let hidden = button.hidden;
        let button = if entry(key).is_some_and(|e| e.extra) {
            ButtonOverride {
                hidden: false,
                ..button
            }
        } else {
            button
        };
        if button.is_empty() {
            self.buttons.remove(key);
        } else {
            self.buttons.insert(key.to_string(), button);
        }
        self.set_hidden(key, hidden);
    }

    pub fn reset_button(&mut self, key: &str) {
        self.buttons.remove(key);
        self.added.remove(key);
    }

    pub fn set_hidden(&mut self, key: &str, hidden: bool) {
        if entry(key).is_some_and(|e| e.extra) {
            if hidden {
                self.added.remove(key);
            } else {
                self.added.insert(key.to_string());
            }
            return;
        }
        let own = self.buttons.entry(key.to_string()).or_default();
        own.hidden = hidden;
        if own.is_empty() {
            self.buttons.remove(key);
        }
    }

    pub fn unhidden(&self) -> ContentConfig {
        let mut next = self.clone();
        for own in next.buttons.values_mut() {
            own.hidden = false;
        }
        next.added = CATALOG
            .iter()
            .filter(|e| e.extra)
            .map(|e| e.key.to_string())
            .collect();
        next
    }

    pub fn all_links(&self) -> impl Iterator<Item = &crate::bot_layout::LinkButton> {
        self.links.iter().chain(&self.screen_links)
    }

    pub fn set_links(&mut self, links: Vec<crate::bot_layout::LinkButton>) {
        (self.screen_links, self.links) = links
            .into_iter()
            .partition(|link| link.screen.stored_apart());
    }

    fn hidden_twins(&self) -> Option<&str> {
        self.buttons
            .keys()
            .map(String::as_str)
            .find(|key| self.hides(key) && twin(key).is_some_and(|other| self.hides(other)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    Text(&'a str),
    Html(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonText {
    pub text: String,
    pub emoji_id: Option<String>,
    pub style: Option<ButtonStyle>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Content {
    config: ContentConfig,
    locale: Locale,
}

pub fn default_text(key: &str, locale: Locale) -> Option<&'static str> {
    match locale {
        Locale::Ru => entry(key).map(|e| e.default),
        Locale::En => crate::bot_content_en::default(key),
    }
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn fill(template: &str, vars: &[(&str, Value<'_>)], html: bool) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) if is_var_name(&after[..end]) => {
                let name = &after[..end];
                match vars.iter().find(|(n, _)| *n == name) {
                    Some((_, Value::Text(value))) => {
                        if html {
                            out.push_str(&escape(value));
                        } else {
                            out.push_str(value);
                        }
                    }
                    Some((_, Value::Html(value))) => out.push_str(value),
                    None => match recipient::value(name) {
                        Some(value) if html => out.push_str(&escape(&value)),
                        Some(value) => out.push_str(&value),
                        None => {}
                    },
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn fill_html(template: &str, vars: &[(&str, Value<'_>)]) -> String {
    fill(template, vars, true)
}

fn loose_tags(line: &str) -> (String, String) {
    let mut closing = String::new();
    let mut open: Vec<(&str, &str)> = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>').map(|len| start + len + 1) else {
            break;
        };
        let raw = &rest[start..end];
        let name = raw
            .trim_start_matches(['<', '/'])
            .split([' ', '>'])
            .next()
            .unwrap_or_default();
        if !raw.starts_with("</") {
            open.push((name, raw));
        } else if open.last().is_some_and(|(last, _)| *last == name) {
            open.pop();
        } else {
            closing.push_str(raw);
        }
        rest = &rest[end..];
    }
    (closing, open.into_iter().map(|(_, raw)| raw).collect())
}

pub fn fill_lines(template: &str, vars: &[(&str, Option<Value<'_>>)]) -> String {
    let known: Vec<(&str, Value<'_>)> = vars
        .iter()
        .filter_map(|(name, value)| Some((*name, value.clone()?)))
        .collect();
    let incomplete = |line: &str| {
        placeholders(line)
            .iter()
            .any(|name| vars.iter().any(|(n, value)| n == name && value.is_none()))
    };
    let mut out: Vec<String> = Vec::new();
    let mut opening = String::new();
    let mut gap = false;
    for line in template.split('\n') {
        if incomplete(line) {
            let (closing, left) = loose_tags(&(opening + line));
            opening = left;
            if let Some(last) = out.iter_mut().rev().find(|l| !l.trim().is_empty()) {
                last.push_str(&closing);
            }
            gap = true;
            continue;
        }
        let blank = line.trim().is_empty();
        if gap && blank && out.last().is_none_or(|l| l.trim().is_empty()) {
            continue;
        }
        gap &= blank;
        let start = if blank {
            String::new()
        } else {
            std::mem::take(&mut opening)
        };
        out.push(start + &fill(line, &known, true));
    }
    while out.last().is_some_and(|line| line.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn is_var_name(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub fn placeholders(template: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) if is_var_name(&after[..end]) => {
                found.push(after[..end].to_string());
                rest = &after[end + 1..];
            }
            _ => rest = after,
        }
    }
    found
}

impl Content {
    pub fn new(config: ContentConfig) -> Self {
        Content {
            config,
            locale: Locale::Ru,
        }
    }

    pub fn in_locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn module_label<'a>(&'a self, module: &str, original: &'a str) -> &'a str {
        self.config
            .module_labels
            .get(module)
            .map(|text| match self.locale {
                Locale::Ru => text.ru.as_str(),
                Locale::En => text.en.as_str(),
            })
            .filter(|label| !label.is_empty())
            .unwrap_or(original)
    }

    pub fn config(&self) -> &ContentConfig {
        &self.config
    }

    fn russian(&self, key: &str) -> Option<&str> {
        self.config
            .texts
            .get(key)
            .map(String::as_str)
            .or_else(|| entry(key).map(|e| e.default))
    }

    fn russian_label<'a>(
        &'a self,
        key: &str,
        custom: Option<&'a ButtonOverride>,
    ) -> Option<&'a str> {
        custom
            .and_then(|c| c.text.as_deref())
            .or_else(|| entry(key).map(|e| e.default))
    }

    pub fn menu_columns(&self) -> usize {
        match self.config.menu_columns {
            Some(2) => 2,
            _ => 1,
        }
    }

    pub fn layout(&self, screen: crate::bot_layout::Screen) -> crate::bot_layout::Rows {
        match self.config.layouts.get(screen.as_str()) {
            Some(rows) => rows.clone(),
            None => screen.standard(self.menu_columns()),
        }
    }

    pub fn has_own_layout(&self, screen: crate::bot_layout::Screen) -> bool {
        self.config.layouts.contains_key(screen.as_str())
    }

    pub fn links(
        &self,
        screen: crate::bot_layout::Screen,
    ) -> impl Iterator<Item = &crate::bot_layout::LinkButton> {
        self.config
            .all_links()
            .filter(move |link| link.screen == screen)
    }

    pub fn menu_mode(&self) -> crate::bot_layout::MenuMode {
        self.config.menu_mode
    }

    pub fn trial_always_choose(&self) -> bool {
        self.config.trial_always_choose
    }

    pub fn buy_ask(&self) -> bool {
        self.config.buy_ask
    }

    pub fn commands(&self) -> bool {
        self.config.commands
    }

    pub fn withdraw_always(&self) -> bool {
        self.config.withdraw_always
    }

    pub fn audience(
        &self,
        screen: crate::bot_layout::Screen,
        key: &str,
    ) -> crate::bot_layout::Audience {
        if !screen.audience_choice(key) {
            return crate::bot_layout::Audience::All;
        }
        match self.links(screen).find(|link| link.key == key) {
            Some(link) => link.show,
            None => self.config.show.get(key).copied().unwrap_or_default(),
        }
    }

    pub fn has_own_text(&self, key: &str) -> bool {
        match self.config.translation(self.locale) {
            None => self.config.texts.contains_key(key),
            Some(own) => own.texts.contains_key(key),
        }
    }

    pub fn template(&self, key: &str) -> &str {
        if let Some(common) = follows(key)
            && !self.has_own_text(key)
        {
            return self.template(common);
        }
        match self.config.translation(self.locale) {
            None => self.russian(key),
            Some(own) => own
                .texts
                .get(key)
                .map(String::as_str)
                .or_else(|| default_text(key, self.locale))
                .or_else(|| self.russian(key)),
        }
        .unwrap_or("")
    }

    pub fn text(&self, key: &str, vars: &[(&str, Value<'_>)]) -> String {
        fill(self.template(key), vars, true)
    }

    pub fn lines(&self, key: &str, vars: &[(&str, Option<Value<'_>>)]) -> String {
        fill_lines(self.template(key), vars)
    }

    pub fn button(&self, key: &str, vars: &[(&str, Value<'_>)]) -> Option<ButtonText> {
        (!self.config.hides(key)).then(|| self.caption(key, vars))
    }

    pub fn caption(&self, key: &str, vars: &[(&str, Value<'_>)]) -> ButtonText {
        let custom = self.config.buttons.get(key);
        let template = match self.config.translation(self.locale) {
            None => self.russian_label(key, custom),
            Some(own) => own
                .buttons
                .get(key)
                .map(String::as_str)
                .or_else(|| default_text(key, self.locale))
                .or_else(|| self.russian_label(key, custom)),
        }
        .unwrap_or(key);
        let text = fill(template, vars, false);
        let text = if text.trim().is_empty() {
            let standard = default_text(key, self.locale)
                .or_else(|| entry(key).map(|e| e.default))
                .unwrap_or(key);
            fill(standard, vars, false)
        } else {
            text
        };
        ButtonText {
            text,
            emoji_id: custom.and_then(|c| c.emoji_id.clone()),
            style: custom.and_then(|c| c.style),
        }
    }

    fn own_label(&self, key: &str) -> Option<&str> {
        match self.config.translation(self.locale) {
            None => self.config.buttons.get(key)?.text.as_deref(),
            Some(own) => own.buttons.get(key).map(String::as_str),
        }
    }

    pub fn connect_entry(&self) -> Option<ButtonText> {
        let usual = self.button("sub.btn.connect", &[])?;
        let own = self.button("connect.btn.open", &[])?;
        let keep = self.own_label("connect.btn.open").is_none()
            && self.own_label("sub.btn.connect").is_some();
        Some(ButtonText {
            text: if keep { usual.text } else { own.text },
            emoji_id: own.emoji_id.or(usual.emoji_id),
            style: own.style.or(usual.style),
        })
    }

    pub fn label(&self, key: &str, vars: &[(&str, Value<'_>)]) -> String {
        self.button(key, vars).map(|b| b.text).unwrap_or_default()
    }
}

const ALLOWED_TAGS: [&str; 15] = [
    "b",
    "strong",
    "i",
    "em",
    "u",
    "ins",
    "s",
    "strike",
    "del",
    "span",
    "tg-spoiler",
    "a",
    "code",
    "pre",
    "blockquote",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupProblem {
    Unclosed(String),
    Unexpected(String),
    BadLink,
    BadEmoji,
    BadSpan,
}

impl MarkupProblem {
    pub fn message(&self) -> String {
        match self {
            MarkupProblem::Unclosed(tag) => format!("тег <{tag}> не закрыт"),
            MarkupProblem::Unexpected(tag) => format!("лишний закрывающий тег </{tag}>"),
            MarkupProblem::BadLink => {
                "у ссылки должен быть адрес вида <a href=\"https://…\">текст</a>".into()
            }
            MarkupProblem::BadEmoji => {
                "премиум-эмодзи пишется так: <tg-emoji emoji-id=\"5368324170671202286\">🔥</tg-emoji>"
                    .into()
            }
            MarkupProblem::BadSpan => "у <span> допустим только class=\"tg-spoiler\"".into(),
        }
    }
}

pub(crate) fn attribute<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    let at = raw.find(&format!("{name}="))?;
    let value = &raw[at + name.len() + 1..];
    let quote = value.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let value = &value[1..];
    let end = value.find(quote)?;
    Some(&value[..end])
}

fn is_entity(raw: &str) -> bool {
    let Some(end) = raw.find(';') else {
        return false;
    };
    let name = &raw[1..end];
    matches!(name, "amp" | "lt" | "gt" | "quot")
        || (name.starts_with('#')
            && name.len() > 1
            && name.len() <= 9
            && (name[1..].bytes().all(|b| b.is_ascii_digit())
                || (name[1..].starts_with(['x', 'X'])
                    && name.len() > 2
                    && name[2..].bytes().all(|b| b.is_ascii_hexdigit()))))
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, ch) in value.char_indices() {
        match ch {
            '&' if is_entity(&value[index..]) => out.push('&'),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Markup {
    Template,
    Static,
    Lenient,
}

pub(crate) fn tag_name(body: &str) -> String {
    body.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect::<String>()
        .to_ascii_lowercase()
}

fn link_allowed(href: &str, mode: Markup) -> bool {
    href.starts_with("https://")
        || href.starts_with("http://")
        || href.starts_with("tg://")
        || (mode == Markup::Template && href.starts_with('{'))
}

fn code_class(class: &str, mode: Markup) -> bool {
    class.starts_with("language-")
        && class.len() < 40
        && (mode == Markup::Template
            || class
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_+#.".contains(&b)))
}

fn opening_tag(
    name: &str,
    attributes: &str,
    mode: Markup,
) -> Result<Option<String>, MarkupProblem> {
    let skip = |problem: MarkupProblem| {
        if mode == Markup::Lenient {
            Ok(None)
        } else {
            Err(problem)
        }
    };
    let tag = match name {
        "a" => match attribute(attributes, "href").filter(|h| link_allowed(h, mode)) {
            Some(href) => format!("<a href=\"{}\">", escape_attr(href)),
            None => return skip(MarkupProblem::BadLink),
        },
        "tg-emoji" => match attribute(attributes, "emoji-id").filter(|id| {
            !id.is_empty() && id.len() <= EMOJI_ID_MAX && id.bytes().all(|b| b.is_ascii_digit())
        }) {
            Some(id) => format!("<tg-emoji emoji-id=\"{id}\">"),
            None => return skip(MarkupProblem::BadEmoji),
        },
        "span" => {
            if attribute(attributes, "class") != Some("tg-spoiler") {
                return skip(MarkupProblem::BadSpan);
            }
            "<span class=\"tg-spoiler\">".to_string()
        }
        "blockquote" if attributes.contains("expandable") => "<blockquote expandable>".to_string(),
        "code" => match attribute(attributes, "class").filter(|c| code_class(c, mode)) {
            Some(class) => format!("<code class=\"{class}\">"),
            None => "<code>".to_string(),
        },
        other => format!("<{other}>"),
    };
    Ok(Some(tag))
}

fn nested_away(open: &[(String, bool)], name: &str) -> bool {
    let inside = |tag: &str| open.iter().any(|(n, real)| *real && n == tag);
    inside("code")
        || (inside("pre") && name != "code")
        || (name == "a" && inside("a"))
        || (name == "blockquote" && inside("blockquote"))
}

fn markup(raw: &str, mode: Markup) -> Result<String, MarkupProblem> {
    let mut out = String::with_capacity(raw.len() + 16);
    let mut open: Vec<(String, bool)> = Vec::new();
    let mut rest = raw;
    while let Some(index) = rest.find(['<', '>', '&']) {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        if let Some(after) = tail.strip_prefix('&') {
            if is_entity(tail) {
                let end = tail.find(';').unwrap_or(0);
                out.push_str(&tail[..=end]);
                rest = &tail[end + 1..];
            } else {
                out.push_str("&amp;");
                rest = after;
            }
            continue;
        }
        if let Some(after) = tail.strip_prefix('>') {
            out.push_str("&gt;");
            rest = after;
            continue;
        }
        let Some(close) = tail.find('>') else {
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        };
        let inner = &tail[1..close];
        let closing = inner.starts_with('/');
        let body = inner.trim_start_matches('/');
        let name = tag_name(body);
        let known = ALLOWED_TAGS.contains(&name.as_str()) || name == "tg-emoji";
        if name.is_empty() || !known || inner.contains('<') {
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        }
        rest = &tail[close + 1..];
        if closing {
            if mode != Markup::Lenient {
                match open.pop() {
                    Some((last, _)) if last == name => out.push_str(&format!("</{name}>")),
                    _ => return Err(MarkupProblem::Unexpected(name)),
                }
                continue;
            }
            let Some(at) = open.iter().rposition(|(n, _)| *n == name) else {
                continue;
            };
            for (shut, real) in open.drain(at..).rev() {
                if real {
                    out.push_str(&format!("</{shut}>"));
                }
            }
            continue;
        }
        let tag = opening_tag(&name, &body[name.len()..], mode)?
            .filter(|_| mode != Markup::Lenient || !nested_away(&open, &name));
        if let Some(tag) = &tag {
            out.push_str(tag);
        }
        open.push((name, tag.is_some()));
    }
    out.push_str(rest);
    if mode == Markup::Lenient {
        for (shut, real) in open.drain(..).rev() {
            if real {
                out.push_str(&format!("</{shut}>"));
            }
        }
    } else if let Some((last, _)) = open.pop() {
        return Err(MarkupProblem::Unclosed(last));
    }
    Ok(out)
}

pub fn normalize_markup(raw: &str) -> Result<String, MarkupProblem> {
    markup(raw, Markup::Template)
}

pub fn normalize_static_markup(raw: &str) -> Result<String, MarkupProblem> {
    markup(raw, Markup::Static)
}

pub fn sanitize_markup(raw: &str) -> String {
    markup(raw, Markup::Lenient).unwrap_or_else(|_| escape(raw))
}

pub fn strip_custom_emoji(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<tg-emoji") {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match tail.find('>') {
            Some(end) => rest = &tail[end + 1..],
            None => {
                out.push_str(tail);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.replace("</tg-emoji>", "")
}

pub fn visible_len(html: &str) -> usize {
    let mut count = 0usize;
    let mut chars = html.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '<' => {
                for next in chars.by_ref() {
                    if next == '>' {
                        break;
                    }
                }
            }
            '&' => {
                let mut taken = 0;
                while let Some(&next) = chars.peek() {
                    chars.next();
                    taken += 1;
                    if next == ';' || taken > 10 {
                        break;
                    }
                }
                count += 1;
            }
            other => count += other.len_utf16(),
        }
    }
    count
}

fn entity_end(raw: &str) -> Option<usize> {
    is_entity(raw).then(|| raw.find(';').unwrap_or(0) + 1)
}

pub fn clip_markup(html: &str, max: usize) -> std::borrow::Cow<'_, str> {
    if visible_len(html) <= max {
        return std::borrow::Cow::Borrowed(html);
    }
    let budget = max.saturating_sub(1);
    let mut out = String::with_capacity(html.len().min(max.saturating_mul(4)));
    let mut open: Vec<String> = Vec::new();
    let mut used = 0usize;
    let mut rest = html;
    while let Some(ch) = rest.chars().next() {
        if ch == '<' {
            let Some(end) = rest.find('>') else {
                break;
            };
            let tag = &rest[..=end];
            let inner = &tag[1..end];
            if let Some(name) = inner.strip_prefix('/') {
                let name = tag_name(name);
                if let Some(at) = open.iter().rposition(|n| *n == name) {
                    open.truncate(at);
                }
                out.push_str(tag);
                rest = &rest[end + 1..];
                continue;
            }
            let name = tag_name(inner);
            if name == "tg-emoji"
                && let Some(at) = rest.find("</tg-emoji>")
            {
                let whole = &rest[..at + "</tg-emoji>".len()];
                let size = visible_len(whole);
                if used + size > budget {
                    break;
                }
                used += size;
                out.push_str(whole);
                rest = &rest[whole.len()..];
                continue;
            }
            open.push(name);
            out.push_str(tag);
            rest = &rest[end + 1..];
            continue;
        }
        let (token, size) = match ch {
            '&' => match entity_end(rest) {
                Some(end) => (&rest[..end], 1),
                None => (&rest[..1], 1),
            },
            other => (&rest[..other.len_utf8()], other.len_utf16()),
        };
        if used + size > budget {
            break;
        }
        used += size;
        out.push_str(token);
        rest = &rest[token.len()..];
    }
    out.push('…');
    for name in open.into_iter().rev() {
        out.push_str(&format!("</{name}>"));
    }
    std::borrow::Cow::Owned(out)
}

fn decoded(entity: &str) -> Option<char> {
    let name = entity.strip_prefix('&')?.strip_suffix(';')?;
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        _ => {
            let code = name.strip_prefix('#')?;
            let value = match code.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => code.parse::<u32>().ok()?,
            };
            char::from_u32(value)
        }
    }
}

pub fn markup_plain(html: &str) -> String {
    let clean = sanitize_markup(html);
    let mut out = String::with_capacity(clean.len());
    let mut rest = clean.as_str();
    while let Some(index) = rest.find(['<', '&']) {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        if tail.starts_with('<') {
            match tail.find('>') {
                Some(end) => rest = &tail[end + 1..],
                None => {
                    out.push_str(tail);
                    rest = "";
                }
            }
            continue;
        }
        match entity_end(tail) {
            Some(end) => {
                if let Some(ch) = decoded(&tail[..end]) {
                    out.push(ch);
                }
                rest = &tail[end..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryProblem {
    pub key: String,
    pub message: String,
}

fn problem(key: &str, message: impl Into<String>) -> EntryProblem {
    EntryProblem {
        key: key.to_string(),
        message: message.into(),
    }
}

fn check_vars(entry: &Entry, template: &str) -> Result<(), EntryProblem> {
    for name in placeholders(template) {
        if !entry.all_vars().any(|v| v.name == name) {
            let allowed: Vec<String> = entry
                .all_vars()
                .map(|v| format!("{{{}}}", v.name))
                .collect();
            let message = if allowed.is_empty() {
                format!("подстановки {{{name}}} здесь нет")
            } else {
                format!(
                    "подстановки {{{name}}} здесь нет, можно: {}",
                    allowed.join(", ")
                )
            };
            return Err(problem(entry.key, message));
        }
    }
    Ok(())
}

pub fn clean_own(key: &str, raw: &str, max: usize) -> Result<Option<String>, EntryProblem> {
    let entry = entry(key)
        .filter(|e| e.kind == EntryKind::Text)
        .ok_or_else(|| problem(key, "такого текста нет"))?;
    let raw = raw.replace("\r\n", "\n");
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.chars().count() > max {
        return Err(problem(key, format!("длиннее {max} знаков")));
    }
    check_vars(entry, raw)?;
    normalize_markup(raw)
        .map(Some)
        .map_err(|p| problem(key, p.message()))
}

pub fn clean_text(key: &str, raw: &str) -> Result<String, EntryProblem> {
    let entry = entry(key)
        .filter(|e| e.kind == EntryKind::Text)
        .ok_or_else(|| problem(key, "такого текста нет"))?;
    let raw = raw.replace("\r\n", "\n");
    if raw.trim().is_empty() {
        return if entry.optional {
            Ok(String::new())
        } else {
            Err(problem(key, "текст не может быть пустым"))
        };
    }
    if raw.chars().count() > TEXT_MAX {
        return Err(problem(
            key,
            format!("слишком длинно: больше {TEXT_MAX} символов"),
        ));
    }
    check_vars(entry, &raw)?;
    normalize_markup(&raw).map_err(|p| problem(key, p.message()))
}

pub fn clean_button(key: &str, raw: &ButtonOverride) -> Result<ButtonOverride, EntryProblem> {
    let entry = entry(key)
        .filter(|e| e.kind == EntryKind::Button)
        .ok_or_else(|| problem(key, "такой кнопки нет"))?;
    let text = match raw.text.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) if text.chars().count() > BUTTON_MAX => {
            return Err(problem(
                key,
                format!("надпись на кнопке длиннее {BUTTON_MAX} символов"),
            ));
        }
        Some(text) if text.contains('\n') => {
            return Err(problem(key, "надпись на кнопке должна быть в одну строку"));
        }
        Some(text) => {
            check_vars(entry, text)?;
            Some(text.to_string())
        }
    };
    let emoji_id = match raw.emoji_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(id) if id.len() <= EMOJI_ID_MAX && id.bytes().all(|b| b.is_ascii_digit()) => {
            Some(id.to_string())
        }
        Some(_) => {
            return Err(problem(
                key,
                "код премиум-эмодзи — только цифры, его присылает бот по команде /emoji",
            ));
        }
    };
    if raw.hidden && !entry.can_hide() {
        return Err(problem(key, "эту кнопку нельзя скрыть"));
    }
    Ok(ButtonOverride {
        text: text.filter(|t| t != entry.default),
        emoji_id,
        style: raw.style,
        hidden: raw.hidden,
    })
}

pub fn clean_label(key: &str, raw: &str) -> Result<Option<String>, EntryProblem> {
    let entry = entry(key)
        .filter(|e| e.kind == EntryKind::Button)
        .ok_or_else(|| problem(key, "такой кнопки нет"))?;
    let text = raw.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > BUTTON_MAX {
        return Err(problem(
            key,
            format!("надпись на кнопке длиннее {BUTTON_MAX} символов"),
        ));
    }
    if text.contains('\n') {
        return Err(problem(key, "надпись на кнопке должна быть в одну строку"));
    }
    check_vars(entry, text)?;
    Ok(Some(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn у_каждого_текста_бота_есть_английский_с_теми_же_подстановками() {
        for entry in CATALOG {
            let english = crate::bot_content_en::default(entry.key)
                .unwrap_or_else(|| panic!("{}: нет английского текста", entry.key));
            assert_eq!(
                sorted(placeholders(english)),
                sorted(placeholders(entry.default)),
                "{}: подстановки в английском не те",
                entry.key
            );
            assert_eq!(
                english.is_empty(),
                entry.default.is_empty(),
                "{}: пустой только в одном языке",
                entry.key
            );
            match entry.kind {
                EntryKind::Text if !english.is_empty() => {
                    assert_eq!(
                        clean_text(entry.key, english).unwrap(),
                        english,
                        "{}",
                        entry.key
                    );
                }
                EntryKind::Text => {}
                EntryKind::Button => {
                    assert_eq!(
                        clean_label(entry.key, english).unwrap().as_deref(),
                        Some(english),
                        "{}",
                        entry.key
                    );
                }
            }
            assert!(
                !english
                    .chars()
                    .any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')),
                "{}: в английском тексте кириллица",
                entry.key
            );
        }
    }

    fn lines(template: &str, vars: &[(&str, Option<&str>)]) -> String {
        let vars: Vec<(&str, Option<Value<'_>>)> = vars
            .iter()
            .map(|(name, value)| (*name, value.map(Value::Text)))
            .collect();
        fill_lines(template, &vars)
    }

    #[test]
    fn строка_без_значения_пропадает_вместе_с_лишним_промежутком() {
        let template = "<b>Первый: {one}</b>\nДоход: {one_sum}\n\n<b>Второй: {two}</b>\nЕщё {two}\nДоход: {two_sum}\n\nИтого: {total}";
        let shown = |two: Option<&str>, total: Option<&str>| {
            lines(
                template,
                &[
                    ("one", Some("20")),
                    ("one_sum", Some("5 <₽>")),
                    ("two", two),
                    ("two_sum", two),
                    ("total", total),
                ],
            )
        };
        assert_eq!(
            shown(Some("10"), Some("7")),
            "<b>Первый: 20</b>\nДоход: 5 &lt;₽&gt;\n\n<b>Второй: 10</b>\nЕщё 10\nДоход: 10\n\nИтого: 7"
        );
        assert_eq!(
            shown(None, Some("7")),
            "<b>Первый: 20</b>\nДоход: 5 &lt;₽&gt;\n\nИтого: 7"
        );
        assert_eq!(shown(None, None), "<b>Первый: 20</b>\nДоход: 5 &lt;₽&gt;");
        assert_eq!(lines("{two}\n\nКонец", &[("two", None)]), "Конец");
        assert_eq!(lines("{two}\n{two}", &[("two", None)]), "");
        assert_eq!(lines("а\n\n\nб {one}", &[("one", Some("1"))]), "а\n\n\nб 1");
        assert_eq!(lines("а {чужое} {", &[]), "а {чужое} {");
    }

    #[test]
    fn тег_на_несколько_строк_остаётся_закрытым_когда_строка_пропадает() {
        let none: &[(&str, Option<&str>)] = &[("x", None)];
        assert_eq!(
            lines("<blockquote>Всего 5\nВторой {x}</blockquote>\nКонец", none),
            "<blockquote>Всего 5</blockquote>\nКонец"
        );
        assert_eq!(
            lines("Начало\n<b>Второй {x}\nТретий</b>", none),
            "Начало\n<b>Третий</b>"
        );
        assert_eq!(
            lines("<b>Заголовок\n\n{x}</b>\n\nКонец", none),
            "<b>Заголовок</b>\n\nКонец"
        );
        assert_eq!(
            lines("Начало\n<i>{x}\n{x}</i>\nКонец", none),
            "Начало\nКонец"
        );
        assert_eq!(
            lines(
                "<a href=\"https://example.com\">Сайт {x}\nдальше</a> <u>{x}</u>\nтут",
                none
            ),
            "тут"
        );
        assert_eq!(
            lines("<b><i>{x}\nтекст</i> и ещё\n{x}</b>", none),
            "<b><i>текст</i> и ещё</b>"
        );
    }

    #[test]
    fn образец_реферального_экрана_проходит_проверку_и_показывает_всё() {
        for locale in [Locale::Ru, Locale::En] {
            let sample = sample("ref.screen", locale).unwrap();
            assert_eq!(clean_text("ref.screen", sample).unwrap(), sample);
            let mut used = placeholders(sample);
            used.sort();
            used.dedup();
            let mut all: Vec<String> = entry("ref.screen")
                .unwrap()
                .vars
                .iter()
                .map(|v| v.name.to_string())
                .collect();
            all.sort();
            assert_eq!(used, all, "{locale:?}");
            assert_eq!(super::sample("ref.title", locale), None);
        }
        assert!(
            !sample("ref.screen", Locale::En)
                .unwrap()
                .chars()
                .any(|c| matches!(c, 'а'..='я' | 'А'..='Я'))
        );
    }

    #[test]
    fn дополнительная_кнопка_выключена_пока_её_не_включат() {
        let key = "ref.btn.buy";
        let mut config = ContentConfig::default();
        assert!(config.hides(key));
        assert!(Content::new(config.clone()).button(key, &[]).is_none());
        assert!(
            clean_button(
                key,
                &ButtonOverride {
                    hidden: true,
                    ..ButtonOverride::default()
                }
            )
            .is_ok()
        );
        config.set_button(
            key,
            ButtonOverride {
                text: Some("Продлить доступ".into()),
                hidden: true,
                ..ButtonOverride::default()
            },
        );
        assert!(config.hides(key));
        assert!(!config.buttons[key].hidden);
        config.set_hidden(key, false);
        assert_eq!(
            Content::new(config.clone()).label(key, &[]),
            "Продлить доступ"
        );
        let stored = serde_json::to_value(&config).unwrap();
        assert_eq!(stored["added"], serde_json::json!([key]));
        assert_eq!(
            serde_json::from_value::<ContentConfig>(stored).unwrap(),
            config
        );
        config.reset_button(key);
        assert_eq!(config, ContentConfig::default());
        let empty = serde_json::to_value(ContentConfig::default()).unwrap();
        for field in ["added", "screen_links", "withdraw_always"] {
            assert!(empty.get(field).is_none(), "{field}");
        }
        assert!(!ContentConfig::default().unhidden().hides(key));
    }

    #[test]
    fn английский_берёт_свой_текст_потом_стандартный_а_русский_не_меняется() {
        let mut config = ContentConfig::default();
        config
            .texts
            .insert("menu.no_subscription".into(), "Пока пусто.".into());
        config
            .texts
            .insert("menu.greeting".into(), "Привет, {name}!".into());
        config
            .en
            .texts
            .insert("sub.none".into(), "Nothing here, {brand}".into());
        config.buttons.insert(
            "menu.btn.buy".into(),
            ButtonOverride {
                text: Some("🚀 Купить".into()),
                emoji_id: Some("5368324170671202286".into()),
                style: Some(ButtonStyle::Success),
                hidden: false,
            },
        );
        config.buttons.insert(
            "menu.btn.balance".into(),
            ButtonOverride {
                hidden: true,
                ..ButtonOverride::default()
            },
        );
        config
            .en
            .buttons
            .insert("menu.btn.extend".into(), "Renew".into());
        let ru = Content::new(config.clone());
        let en = Content::new(config).in_locale(Locale::En);
        assert_eq!(ru.locale(), Locale::Ru);
        assert_eq!(en.locale(), Locale::En);
        assert_eq!(ru.text("menu.no_subscription", &[]), "Пока пусто.");
        assert_eq!(en.text("menu.no_subscription", &[]), "No subscription yet.");
        assert_eq!(
            en.text("menu.greeting", &[("name", Value::Text("Ann"))]),
            ""
        );
        assert_eq!(en.template("sub.none"), "Nothing here, {brand}");
        assert_eq!(ru.text("sub.none", &[]), "Подписки пока нет.");
        let buy = en.button("menu.btn.buy", &[]).unwrap();
        assert_eq!(buy.text, "Buy a subscription");
        assert_eq!(buy.emoji_id.as_deref(), Some("5368324170671202286"));
        assert_eq!(buy.style, Some(ButtonStyle::Success));
        assert_eq!(ru.label("menu.btn.buy", &[]), "🚀 Купить");
        assert!(en.button("menu.btn.balance", &[]).is_none());
        assert_eq!(en.label("menu.btn.extend", &[]), "Renew");
        assert_eq!(
            ru.label("menu.btn.extend", &[]),
            "Продлить или сменить тариф"
        );
        assert_eq!(
            en.label("dev.btn.disconnect", &[("title", Value::Text("iPhone"))]),
            "Disconnect iPhone"
        );
    }

    #[test]
    fn без_английского_перевода_ключа_остаётся_русский() {
        let mut config = ContentConfig::default();
        config
            .texts
            .insert("menu.title".into(), "<b>Свой</b>".into());
        let en = Content::new(config).in_locale(Locale::En);
        assert_eq!(en.template("menu.title"), "<b>{brand}</b>");
        assert_eq!(default_text("нет.такого", Locale::En), None, "чужой ключ");
        assert_eq!(en.template("нет.такого"), "");
        assert_eq!(en.label("нет.такого", &[]), "нет.такого");
    }

    #[test]
    fn английские_надписи_кнопок_проверяются() {
        assert_eq!(
            clean_label("menu.btn.buy", "  Buy  ").unwrap().as_deref(),
            Some("Buy")
        );
        assert_eq!(clean_label("menu.btn.buy", "  ").unwrap(), None);
        assert!(clean_label("menu.btn.buy", &"x".repeat(BUTTON_MAX + 1)).is_err());
        assert!(clean_label("menu.btn.buy", "a\nb").is_err());
        assert!(clean_label("dev.btn.disconnect", "Drop {device}").is_err());
        assert!(clean_label("menu.title", "x").is_err());
    }

    #[test]
    fn номер_и_ник_клиента_можно_писать_во_всех_текстах_но_не_на_кнопках() {
        for entry in CATALOG {
            let names: Vec<&str> = entry.all_vars().map(|v| v.name).collect();
            let unique: HashSet<&str> = names.iter().copied().collect();
            assert_eq!(unique.len(), names.len(), "{}", entry.key);
            let own: Vec<&str> = entry.vars.iter().map(|v| v.name).collect();
            assert_eq!(names[..own.len()], own[..], "{}", entry.key);
            match entry.kind {
                EntryKind::Text => {
                    for var in &COMMON {
                        assert!(unique.contains(var.name), "{}", entry.key);
                    }
                }
                EntryKind::Button => assert_eq!(names, own, "{}", entry.key),
            }
        }
        let text = "{user}, <code>{id}</code>: до {date}";
        assert_eq!(clean_text("sub.until", text).unwrap(), text);
        assert!(clean_label("menu.btn.buy", "Купить, {user}").is_err());
        let err = clean_text("sub.none", "{nick}").unwrap_err();
        assert!(err.message.contains("можно: {id}, {user}"), "{err:?}");
    }

    #[tokio::test]
    async fn номер_и_ник_берутся_у_получателя_а_свои_подстановки_важнее() {
        let content = Content::new(ContentConfig {
            texts: BTreeMap::from([
                (
                    "menu.greeting".to_string(),
                    "{user} · <code>{id}</code>".to_string(),
                ),
                ("sup.sent".to_string(), "№{id}, {user}".to_string()),
            ]),
            ..ContentConfig::default()
        });
        let shown = || {
            (
                content.text("menu.greeting", &[]),
                content.text("sup.sent", &[("id", Value::Text("7"))]),
            )
        };
        assert_eq!(
            shown(),
            (" · <code></code>".to_string(), "№7, ".to_string())
        );
        let who = recipient::Recipient::telegram("42", None, "A<b>");
        assert_eq!(
            recipient::scope(who, async { shown() }).await,
            (
                "A&lt;b&gt; · <code>42</code>".to_string(),
                "№7, A&lt;b&gt;".to_string()
            )
        );
    }

    #[test]
    fn в_каталоге_нет_повторов_и_умолчания_проходят_проверку() {
        let mut seen = HashSet::new();
        for entry in CATALOG {
            assert!(seen.insert(entry.key), "повтор ключа {}", entry.key);
            for name in placeholders(entry.default) {
                assert!(
                    entry.vars.iter().any(|v| v.name == name),
                    "{}: подстановка {name} не описана",
                    entry.key
                );
            }
            match entry.kind {
                EntryKind::Text if !entry.default.is_empty() => {
                    assert_eq!(
                        clean_text(entry.key, entry.default).unwrap(),
                        entry.default.replace("\r\n", "\n"),
                        "{}",
                        entry.key
                    );
                }
                EntryKind::Text => assert!(entry.optional, "{}", entry.key),
                EntryKind::Button => {
                    assert!(!entry.default.is_empty(), "{}", entry.key);
                    assert!(entry.default.chars().count() <= BUTTON_MAX, "{}", entry.key);
                }
            }
        }
    }

    #[test]
    fn свой_текст_вместо_общего_проверяется_как_общий() {
        let key = "notify.traffic_warning";
        assert_eq!(clean_own(key, " \r\n ", 50).unwrap(), None);
        assert_eq!(
            clean_own(key, " Прошло {used}\r\n<b>из {limit}</b> & всё ", 50).unwrap(),
            Some("Прошло {used}\n<b>из {limit}</b> &amp; всё".into())
        );
        assert!(clean_own(key, "Привет, {user}", 50).is_ok());
        assert_eq!(
            clean_own(key, "Пауза до {until}", 50).unwrap_err().message,
            "подстановки {until} здесь нет, можно: {when}, {used}, {limit}, {per}, {tariff}, {sub_index}, {id}, {user}"
        );
        assert_eq!(
            clean_own(key, &"я".repeat(51), 50).unwrap_err().message,
            "длиннее 50 знаков"
        );
        assert_eq!(
            clean_own(key, "<b>жирный", 50).unwrap_err().message,
            "тег <b> не закрыт"
        );
        assert!(clean_own("notify.btn.subscription", "Кнопка", 50).is_err());
        assert_eq!(
            fill_html(
                "<b>{used}</b> из {limit}",
                &[
                    ("used", Value::Text("<3 ГБ")),
                    ("limit", Value::Html("<i>2 ГБ</i>"))
                ]
            ),
            "<b>&lt;3 ГБ</b> из <i>2 ГБ</i>"
        );
    }

    #[test]
    fn подстановки_экранируются_а_готовая_разметка_нет() {
        let content = Content::default();
        assert_eq!(
            content.text("menu.title", &[("brand", Value::Text("A&B <VPN>"))]),
            "<b>A&amp;B &lt;VPN&gt;</b>"
        );
        assert_eq!(
            content.text(
                "sub.traffic",
                &[
                    ("used", Value::Text("1 ГБ")),
                    ("limit", Value::Text("10 ГБ")),
                    ("reset", Value::Html(", обновится <b>1 мая</b>")),
                ]
            ),
            "Трафик: 1 ГБ из 10 ГБ, обновится <b>1 мая</b>"
        );
        assert_eq!(
            content.label("dev.btn.disconnect", &[("title", Value::Text("<iPhone>"))]),
            "Отключить <iPhone>"
        );
        assert_eq!(
            content.text(
                "menu.subscription_open",
                &[
                    ("mark", Value::Text("🟢")),
                    ("n", Value::Text("1")),
                    ("tariff", Value::Text("X"))
                ]
            ),
            "🟢 1. X: "
        );
    }

    #[test]
    fn свои_тексты_и_кнопки_важнее_умолчаний() {
        let mut config = ContentConfig::default();
        config
            .texts
            .insert("menu.greeting".into(), "Привет, {name}!".into());
        config.buttons.insert(
            "menu.btn.buy".into(),
            ButtonOverride {
                text: Some("🚀 Купить".into()),
                emoji_id: Some("5368324170671202286".into()),
                style: Some(ButtonStyle::Success),
                hidden: false,
            },
        );
        config.buttons.insert(
            "menu.btn.balance".into(),
            ButtonOverride {
                hidden: true,
                ..ButtonOverride::default()
            },
        );
        config.buttons.insert(
            "common.btn.menu".into(),
            ButtonOverride {
                hidden: true,
                ..ButtonOverride::default()
            },
        );
        let content = Content::new(config);
        assert_eq!(
            content.text("menu.greeting", &[("name", Value::Text("Аня"))]),
            "Привет, Аня!"
        );
        let buy = content.button("menu.btn.buy", &[]).unwrap();
        assert_eq!(buy.text, "🚀 Купить");
        assert_eq!(buy.emoji_id.as_deref(), Some("5368324170671202286"));
        assert_eq!(buy.style, Some(ButtonStyle::Success));
        assert!(content.button("menu.btn.balance", &[]).is_none());
        assert_eq!(content.label("common.btn.menu", &[]), "В меню");
        assert_eq!(
            content.text("menu.no_subscription", &[]),
            "Подписки пока нет."
        );
    }

    #[test]
    fn разметка_чинится_и_проверяется() {
        assert_eq!(
            normalize_markup("Цена < 100 & скидка > 5").unwrap(),
            "Цена &lt; 100 &amp; скидка &gt; 5"
        );
        assert_eq!(
            normalize_markup("<B>жирно</B> &amp; <i>курсив</i>").unwrap(),
            "<b>жирно</b> &amp; <i>курсив</i>"
        );
        assert_eq!(
            normalize_markup("<tg-emoji emoji-id='5368324170671202286'>🔥</tg-emoji> Огонь")
                .unwrap(),
            "<tg-emoji emoji-id=\"5368324170671202286\">🔥</tg-emoji> Огонь"
        );
        assert_eq!(
            normalize_markup("<a href=\"https://example.com/offer\">Оферта</a>").unwrap(),
            "<a href=\"https://example.com/offer\">Оферта</a>"
        );
        assert_eq!(
            normalize_markup("<a href=\"https://example.com/?a=1&b=2&amp;c=3\">x</a>").unwrap(),
            "<a href=\"https://example.com/?a=1&amp;b=2&amp;c=3\">x</a>"
        );
        assert_eq!(
            normalize_markup("<script>alert(1)</script>").unwrap(),
            "&lt;script&gt;alert(1)&lt;/script&gt;"
        );
        assert_eq!(
            normalize_markup("<b>не закрыт"),
            Err(MarkupProblem::Unclosed("b".into()))
        );
        assert_eq!(
            normalize_markup("<i>a</b>"),
            Err(MarkupProblem::Unexpected("b".into()))
        );
        assert_eq!(
            normalize_markup("<a href=\"javascript:alert(1)\">x</a>"),
            Err(MarkupProblem::BadLink)
        );
        assert_eq!(
            normalize_markup("<tg-emoji emoji-id=\"abc\">🔥</tg-emoji>"),
            Err(MarkupProblem::BadEmoji)
        );
    }

    #[test]
    fn проверка_текстов_и_кнопок_для_админки() {
        assert_eq!(
            clean_text("menu.title", "<b>{brand}</b> 👋").unwrap(),
            "<b>{brand}</b> 👋"
        );
        let unknown = clean_text("menu.title", "{price}").unwrap_err();
        assert!(unknown.message.contains("{brand}"), "{}", unknown.message);
        assert!(clean_text("menu.title", "  ").is_err());
        assert_eq!(clean_text("menu.greeting", "").unwrap(), "");
        assert!(clean_text("menu.btn.buy", "x").is_err());
        assert!(clean_text("nope", "x").is_err());
        let long = "а".repeat(TEXT_MAX + 1);
        assert!(clean_text("menu.title", &long).is_err());

        let ok = clean_button(
            "menu.btn.buy",
            &ButtonOverride {
                text: Some(" 🛒 Купить VPN ".into()),
                emoji_id: Some(" 5368324170671202286 ".into()),
                style: Some(ButtonStyle::Primary),
                hidden: false,
            },
        )
        .unwrap();
        assert_eq!(ok.text.as_deref(), Some("🛒 Купить VPN"));
        assert_eq!(ok.emoji_id.as_deref(), Some("5368324170671202286"));
        let same = clean_button(
            "menu.btn.buy",
            &ButtonOverride {
                text: Some("Купить подписку".into()),
                ..ButtonOverride::default()
            },
        )
        .unwrap();
        assert!(same.is_empty());
        for key in ["menu.btn.buy", "menu.btn.extend", "sub.btn.extend"] {
            let hidden = clean_button(
                key,
                &ButtonOverride {
                    hidden: true,
                    ..ButtonOverride::default()
                },
            )
            .unwrap();
            assert!(hidden.hidden, "{key}");
            let mut config = ContentConfig::default();
            config.buttons.insert(key.into(), hidden);
            assert!(Content::new(config.clone()).button(key, &[]).is_none());
            assert!(
                Content::new(config)
                    .in_locale(Locale::En)
                    .button(key, &[])
                    .is_none()
            );
        }
        assert!(
            clean_button(
                "menu.btn.balance",
                &ButtonOverride {
                    hidden: true,
                    ..ButtonOverride::default()
                }
            )
            .unwrap()
            .hidden
        );
        assert!(
            clean_button(
                "menu.btn.buy",
                &ButtonOverride {
                    emoji_id: Some("🔥".into()),
                    ..ButtonOverride::default()
                }
            )
            .is_err()
        );
        assert!(
            clean_button(
                "dev.btn.disconnect",
                &ButtonOverride {
                    text: Some("Убрать {device}".into()),
                    ..ButtonOverride::default()
                }
            )
            .is_err()
        );
        assert!(
            clean_button(
                "common.btn.menu",
                &ButtonOverride {
                    hidden: true,
                    ..ButtonOverride::default()
                }
            )
            .is_err()
        );
    }

    fn hiding(keys: &[&str]) -> ContentConfig {
        let mut config = ContentConfig::default();
        for key in keys {
            config.buttons.insert(
                (*key).to_string(),
                ButtonOverride {
                    hidden: true,
                    ..ButtonOverride::default()
                },
            );
        }
        config
    }

    #[test]
    fn обе_кнопки_продления_скрыть_нельзя() {
        assert_eq!(twin("menu.btn.extend"), Some("sub.btn.extend"));
        assert_eq!(twin("sub.btn.extend"), Some("menu.btn.extend"));
        assert_eq!(twin("menu.btn.buy"), None);
        let none = ContentConfig::default();
        let menu = hiding(&["menu.btn.extend"]);
        let screen = hiding(&["sub.btn.extend"]);
        let both = hiding(&["menu.btn.extend", "sub.btn.extend"]);
        assert!(check_hidden(&none, &menu).is_ok());
        assert!(check_hidden(&none, &screen).is_ok());
        assert!(check_hidden(&menu, &none).is_ok());
        for before in [&none, &menu, &screen] {
            let err = check_hidden(before, &both).unwrap_err();
            assert_eq!(err.message, TWINS_HIDDEN);
            assert!(twin(&err.key).is_some(), "{}", err.key);
        }
        assert!(
            check_hidden(&both, &both).is_ok(),
            "сохранённое раньше не мешает"
        );
        assert!(check_hidden(&both, &menu).is_ok());
        let buy = hiding(&["menu.btn.buy", "sub.btn.extend"]);
        assert!(check_hidden(&none, &buy).is_ok());
        assert!(
            Content::new(screen.clone())
                .button("sub.btn.extend", &[])
                .is_none()
        );
        assert!(
            Content::new(screen.clone())
                .button("menu.btn.extend", &[])
                .is_some()
        );
        assert!(screen.hides("sub.btn.extend"));
        assert!(!screen.hides("menu.btn.extend"));
        let menu_button = hiding(&["common.btn.menu"]);
        assert!(
            !menu_button.hides("common.btn.menu"),
            "нескрываемую не прячет"
        );
    }

    #[test]
    fn в_текстах_главного_меню_есть_бренд_имя_и_баланс() {
        let menu = [
            "menu.title",
            "menu.greeting",
            "menu.no_subscription",
            "menu.welcome_bonus",
            "menu.friend_discount",
            "menu.single",
            "menu.single_until",
            "menu.single_ended",
            "menu.single_grace",
            "menu.single_grace_limited",
            "menu.single_traffic",
            "menu.single_traffic_unlimited",
            "menu.single_quota",
            "menu.single_quota_cut",
            "menu.single_devices",
            "menu.single_devices_limit",
            "menu.balance",
            "menu.email_reminder",
            "menu.email_reminder_bonus",
            "menu.subscription",
            "menu.subscription_open",
        ];
        for key in menu {
            assert_eq!(
                clean_text(key, "{brand}, {name}: {balance}").unwrap(),
                "{brand}, {name}: {balance}",
                "{key}"
            );
        }
        for key in ["sub.title", "menu.module_unavailable", "lang.choose"] {
            let err = clean_text(key, "{balance}").unwrap_err();
            assert!(err.message.contains("{balance}"), "{key}: {}", err.message);
        }
        let shown = Content::default().text(
            "menu.no_subscription",
            &[
                ("brand", Value::Text("VPN <1>")),
                ("balance", Value::Text("150 ₽")),
            ],
        );
        assert_eq!(shown, "Подписки пока нет.");
        let mut config = ContentConfig::default();
        config
            .texts
            .insert("menu.no_subscription".into(), "{brand}: {balance}".into());
        let shown = Content::new(config).text(
            "menu.no_subscription",
            &[
                ("brand", Value::Text("VPN <1>")),
                ("balance", Value::Text("150 ₽")),
            ],
        );
        assert_eq!(shown, "VPN &lt;1&gt;: 150 ₽");
    }

    #[test]
    fn картинки_берутся_по_режиму_раздела() {
        let mut config = ImagesConfig::default();
        let only_common = |slot: ImageSlot| slot == ImageSlot::Common;
        let all = |_: ImageSlot| true;
        let none = |_: ImageSlot| false;
        assert_eq!(
            config.resolve(Section::Menu, only_common),
            Some(ImageSlot::Common)
        );
        assert_eq!(config.resolve(Section::Menu, none), None);
        assert_eq!(config.resolve(Section::Notify, all), None);
        config.sections.insert(ImageSlot::Menu, ImageMode::Own);
        config.sections.insert(ImageSlot::Buy, ImageMode::Off);
        assert_eq!(config.resolve(Section::Menu, all), Some(ImageSlot::Menu));
        assert_eq!(
            config.resolve(Section::Menu, only_common),
            Some(ImageSlot::Common)
        );
        assert_eq!(config.resolve(Section::Payment, all), None);
        assert_eq!(
            config.resolve(Section::Devices, all),
            Some(ImageSlot::Common)
        );
    }

    #[test]
    fn очистка_разметки_не_ломает_сообщение() {
        for (raw, clean) in [
            ("Для мобильного интернета", "Для мобильного интернета"),
            ("Скорость < 100 & > 5", "Скорость &lt; 100 &amp; &gt; 5"),
            ("<3 и всё", "&lt;3 и всё"),
            ("<b>Тариф:</b> 30 дней", "<b>Тариф:</b> 30 дней"),
            (
                "<B>жирно</B> &amp; <em>курсив</em>",
                "<b>жирно</b> &amp; <em>курсив</em>",
            ),
            ("<b>не закрыт", "<b>не закрыт</b>"),
            ("лишний</i> текст", "лишний текст"),
            ("<b><i>x</b>y</i>", "<b><i>x</i></b>y"),
            ("<div>чужой</div>", "&lt;div&gt;чужой&lt;/div&gt;"),
            (
                "<script>alert(1)</script>",
                "&lt;script&gt;alert(1)&lt;/script&gt;",
            ),
            ("<a href=\"javascript:alert(1)\">x</a>", "x"),
            ("<a href=\"{link}\">x</a>", "x"),
            ("<a>без адреса</a>", "без адреса"),
            ("<span class=\"red\">x</span>", "x"),
            ("<tg-emoji emoji-id=\"abc\">🔥</tg-emoji>", "🔥"),
            ("<code><b>x</b></code>", "<code>x</code>"),
            (
                "<pre><code class=\"language-rust\">x</code></pre>",
                "<pre><code class=\"language-rust\">x</code></pre>",
            ),
            ("<pre><i>x</i></pre>", "<pre>x</pre>"),
            (
                "<a href=\"https://t.me/x\"><a href=\"https://y.z\">in</a></a>",
                "<a href=\"https://t.me/x\">in</a>",
            ),
            (
                "<blockquote>a<blockquote>b</blockquote></blockquote>",
                "<blockquote>ab</blockquote>",
            ),
            ("A &amp; B &lt;3 &#128512;", "A &amp; B &lt;3 &#128512;"),
            (
                "<s>от 419 ₽</s>\n\n<i>(можно докупить)</i>",
                "<s>от 419 ₽</s>\n\n<i>(можно докупить)</i>",
            ),
        ] {
            let got = sanitize_markup(raw);
            assert_eq!(got, clean, "{raw}");
            assert!(normalize_static_markup(&got).is_ok(), "{raw} → {got}");
        }
    }

    #[test]
    fn строгая_проверка_без_подстановок() {
        assert_eq!(
            normalize_static_markup("<B>жирно</B> &amp; <i>курсив</i> & <3").unwrap(),
            "<b>жирно</b> &amp; <i>курсив</i> &amp; &lt;3"
        );
        assert_eq!(
            normalize_static_markup("<b>не закрыт"),
            Err(MarkupProblem::Unclosed("b".into()))
        );
        assert_eq!(
            normalize_static_markup("<i>a</b>"),
            Err(MarkupProblem::Unexpected("b".into()))
        );
        assert_eq!(
            normalize_static_markup("<a href=\"javascript:alert(1)\">x</a>"),
            Err(MarkupProblem::BadLink)
        );
        assert_eq!(
            normalize_static_markup("<a href=\"{link}\">x</a>"),
            Err(MarkupProblem::BadLink)
        );
        assert_eq!(
            normalize_markup("<a href=\"{link}\">x</a>").unwrap(),
            "<a href=\"{link}\">x</a>"
        );
        assert_eq!(
            normalize_static_markup("<span class=\"red\">x</span>"),
            Err(MarkupProblem::BadSpan)
        );
    }

    #[test]
    fn длинный_текст_обрезается_без_поломки_разметки() {
        let html = format!("<b>{}</b> <i>{}</i>", "а".repeat(30), "б".repeat(30));
        assert!(matches!(
            clip_markup(&html, 61),
            std::borrow::Cow::Borrowed(_)
        ));
        let cut = clip_markup(&html, 40);
        assert_eq!(
            cut,
            format!("<b>{}</b> <i>{}…</i>", "а".repeat(30), "б".repeat(8))
        );
        assert!(visible_len(&cut) <= 40);
        assert!(normalize_markup(&cut).is_ok());
        let amp = format!("{}&amp;{}", "x".repeat(9), "y".repeat(10));
        assert_eq!(clip_markup(&amp, 11), format!("{}&amp;…", "x".repeat(9)));
        assert_eq!(clip_markup(&amp, 10), format!("{}…", "x".repeat(9)));
        assert_eq!(clip_markup("🔥🔥🔥", 4), "🔥…");
        assert_eq!(
            clip_markup("ab<tg-emoji emoji-id=\"1\">🔥</tg-emoji>cd", 4),
            "ab…"
        );
        let nested = format!(
            "<a href=\"https://x.y/?a=1&amp;b=2\"><b>{}</b></a>",
            "z".repeat(20)
        );
        assert_eq!(
            clip_markup(&nested, 10),
            format!(
                "<a href=\"https://x.y/?a=1&amp;b=2\"><b>{}…</b></a>",
                "z".repeat(9)
            )
        );
        let long = format!("<b>{}</b>", "ж".repeat(5_000));
        let cut = clip_markup(&long, TEXT_MAX);
        assert_eq!(visible_len(&cut), TEXT_MAX);
        assert!(cut.ends_with("…</b>"));
    }

    #[test]
    fn простой_текст_из_разметки() {
        assert_eq!(
            markup_plain("<b>Тариф:</b> 30 дней\n<s>от 419 ₽</s> &amp; &lt;3 &#128512; &#x41;"),
            "Тариф: 30 дней\nот 419 ₽ & <3 😀 A"
        );
        assert_eq!(markup_plain("Скорость < 100 & > 5"), "Скорость < 100 & > 5");
        assert_eq!(markup_plain("<b>не закрыт"), "не закрыт");
        assert_eq!(
            markup_plain("<a href=\"https://t.me/x\">канал</a> <div>x</div>"),
            "канал <div>x</div>"
        );
    }

    #[test]
    fn длина_подписи_считается_без_разметки() {
        assert_eq!(visible_len("<b>Привет</b> &amp; 🔥"), 11);
        assert_eq!(
            strip_custom_emoji("<tg-emoji emoji-id=\"1\">🔥</tg-emoji> ок"),
            "🔥 ок"
        );
    }

    #[test]
    fn старые_настройки_без_выбора_кому_показывать_видны_всем() {
        use crate::bot_layout::{Audience, LinkButton, Screen};
        let saved = serde_json::json!({
            "texts": {},
            "buttons": {"menu.btn.support": {"text": "Помощь"}},
            "links": [{"key": "link.site", "screen": "menu", "text": "Сайт", "url": "https://vpn.example.com"}],
            "layouts": {"menu": [["link.site", "menu.btn.support"]]}
        });
        let config: ContentConfig = serde_json::from_value(saved.clone()).unwrap();
        assert!(config.show.is_empty());
        assert_eq!(config.links[0].show, Audience::All);
        assert_eq!(serde_json::to_value(&config).unwrap(), saved);
        let content = Content::new(config);
        for key in ["menu.btn.support", "menu.btn.options", "link.site"] {
            assert_eq!(content.audience(Screen::Menu, key), Audience::All, "{key}");
        }

        let mut config = ContentConfig::default();
        config
            .show
            .insert("menu.btn.options".into(), Audience::Subscribed);
        config
            .show
            .insert("menu.btn.buy".into(), Audience::Subscribed);
        config
            .show
            .insert("sub.btn.all".into(), Audience::Unsubscribed);
        config.links.push(LinkButton {
            open_screen: None,
            key: "link.site".into(),
            screen: Screen::Menu,
            text: "Сайт".into(),
            text_en: String::new(),
            url: "https://vpn.example.com".into(),
            style: None,
            hidden: false,
            show: Audience::Unsubscribed,
        });
        let written = serde_json::to_value(&config).unwrap();
        assert_eq!(
            written["show"]["menu.btn.options"],
            serde_json::json!("subscribed")
        );
        assert_eq!(
            written["links"][0]["show"],
            serde_json::json!("unsubscribed")
        );
        let content = Content::new(config);
        assert_eq!(
            content.audience(Screen::Menu, "menu.btn.options"),
            Audience::Subscribed
        );
        assert_eq!(
            content.audience(Screen::Menu, "link.site"),
            Audience::Unsubscribed
        );
        assert_eq!(
            content.audience(Screen::Menu, "menu.btn.buy"),
            Audience::All
        );
        assert_eq!(
            content.audience(Screen::Subscription, "sub.btn.all"),
            Audience::All
        );
        assert_eq!(
            content.audience(Screen::Subscription, "link.site"),
            Audience::All
        );
    }

    #[test]
    fn кнопку_все_подписки_можно_скрыть() {
        let entry = entry("sub.btn.all").unwrap();
        assert!(entry.optional);
        let hidden = ButtonOverride {
            hidden: true,
            ..ButtonOverride::default()
        };
        assert!(clean_button("sub.btn.all", &hidden).unwrap().hidden);
        let mut config = ContentConfig::default();
        assert!(
            Content::new(config.clone())
                .button("sub.btn.all", &[])
                .is_some()
        );
        config.buttons.insert("sub.btn.all".into(), hidden);
        assert!(Content::new(config).button("sub.btn.all", &[]).is_none());
        assert!(
            clean_button(
                "common.btn.menu",
                &ButtonOverride {
                    hidden: true,
                    ..ButtonOverride::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn заголовок_категории_в_покупке_можно_скрыть() {
        assert!(entry("buy.category").unwrap().optional);
        let cleaned = clean_text("buy.category", "  ").unwrap();
        assert_eq!(cleaned, "");
        let mut config = ContentConfig::default();
        config.texts.insert("buy.category".into(), cleaned);
        let content = Content::new(config);
        assert_eq!(
            content.text("buy.category", &[("category", Value::Text("Обычный"))]),
            ""
        );
    }

    #[test]
    fn тексты_уровней_идут_за_общим_пока_нет_своего() {
        let content = |value: serde_json::Value| {
            Content::new(serde_json::from_value::<ContentConfig>(value).unwrap())
        };
        let standard = "Начислено {amount} за оплату приглашённого друга.";
        let plain = content(serde_json::json!({}));
        for key in [REFERRAL_CREDIT, REFERRAL_LEVEL1, REFERRAL_LEVEL2] {
            assert_eq!(plain.template(key), standard);
            assert!(!plain.has_own_text(key));
        }
        let own = content(serde_json::json!({
            "texts": { REFERRAL_CREDIT: "Бонус {amount}", REFERRAL_LEVEL2: "Второй {amount}" },
            "en": { "texts": { REFERRAL_CREDIT: "Bonus {amount}", REFERRAL_LEVEL1: "First {amount}" } }
        }));
        assert_eq!(own.template(REFERRAL_LEVEL1), "Бонус {amount}");
        assert_eq!(own.template(REFERRAL_LEVEL2), "Второй {amount}");
        let english = own.in_locale(Locale::En);
        assert_eq!(english.template(REFERRAL_LEVEL1), "First {amount}");
        assert_eq!(english.template(REFERRAL_LEVEL2), "Bonus {amount}");
        assert!(english.has_own_text(REFERRAL_LEVEL1));
        let half = content(serde_json::json!({ "texts": { REFERRAL_CREDIT: "Бонус {amount}" } }))
            .in_locale(Locale::En);
        assert_eq!(
            half.template(REFERRAL_LEVEL1),
            "You earned {amount} from a friend's payment."
        );
    }
}
