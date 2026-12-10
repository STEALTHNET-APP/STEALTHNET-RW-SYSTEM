use crate::error::ModuleError;
use serde::{Deserialize, Serialize};
use sn_domain::format::plural_ru;
use sn_domain::subscription::SubscriptionStatus;
use uuid::Uuid;

pub const NAME_MAX: usize = 80;
pub const NOTE_MAX: usize = 300;
pub const STEPS_MAX: usize = 5;
pub const CONDITIONS_MAX: usize = 10;
pub const LIST_MAX: usize = 50;
pub const DELAY_MAX_HOURS: u32 = 720;
pub const COOLDOWN_MAX_HOURS: u32 = 720;
pub const RUN_LIMIT_MAX: u32 = 500;
pub const EXPIRING_MAX_DAYS: u32 = 60;
pub const EXPIRED_MAX_DAYS: u32 = 90;
pub const IDLE_MAX_DAYS: u32 = 180;
pub const TORRENT_DAYS: u32 = 7;
pub const TORRENTS_MAX: u32 = 1_000;
pub const SHARING_RANGE: (u32, u32) = (20, 95);
pub const MONEY_MAX_MINOR: i64 = 10_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Trigger {
    PaymentPaid,
    PaymentRefunded,
    ClientRegistered,
    TicketOpened,
    StatusChanged { status: SubscriptionStatus },
    Expiring { days: u32 },
    Expired { days: u32 },
    Idle { days: u32 },
    Traffic { percent: u32 },
    Torrents { reports: u32 },
    Sharing { score: u32 },
}

impl Trigger {
    pub const fn is_scan(self) -> bool {
        matches!(
            self,
            Trigger::Expiring { .. }
                | Trigger::Expired { .. }
                | Trigger::Idle { .. }
                | Trigger::Traffic { .. }
                | Trigger::Torrents { .. }
                | Trigger::Sharing { .. }
        )
    }

    pub const fn has_subscription(self) -> bool {
        !matches!(self, Trigger::ClientRegistered)
    }

    pub const fn key(self) -> &'static str {
        match self {
            Trigger::PaymentPaid => "payment_paid",
            Trigger::PaymentRefunded => "payment_refunded",
            Trigger::ClientRegistered => "client_registered",
            Trigger::TicketOpened => "ticket_opened",
            Trigger::StatusChanged { .. } => "status_changed",
            Trigger::Expiring { .. } => "expiring",
            Trigger::Expired { .. } => "expired",
            Trigger::Idle { .. } => "idle",
            Trigger::Traffic { .. } => "traffic",
            Trigger::Torrents { .. } => "torrents",
            Trigger::Sharing { .. } => "sharing",
        }
    }

    pub fn describe(self) -> String {
        match self {
            Trigger::PaymentPaid => "Оплата".into(),
            Trigger::PaymentRefunded => "Возврат платежа".into(),
            Trigger::ClientRegistered => "Регистрация клиента".into(),
            Trigger::TicketOpened => "Обращение в поддержку".into(),
            Trigger::StatusChanged { status } => match status {
                SubscriptionStatus::Active => "Подписка снова работает".into(),
                SubscriptionStatus::Limited => "У подписки закончился трафик".into(),
                SubscriptionStatus::Expired => "Подписка закончилась".into(),
                SubscriptionStatus::Disabled => "Подписку выключили".into(),
            },
            Trigger::Expiring { days } => {
                format!("До конца подписки {} или меньше", days_text(days))
            }
            Trigger::Expired { days: 0 } => "Подписка закончилась, проверка по расписанию".into(),
            Trigger::Expired { days } => format!("Подписка закончилась {} назад", days_text(days)),
            Trigger::Idle { days } => format!("Нет подключений {}", days_text(days)),
            Trigger::Traffic { percent } => format!("Израсходовано {percent}\u{a0}% трафика"),
            Trigger::Torrents { reports } => format!(
                "За {TORRENT_DAYS} дней {reports}\u{a0}{} о торрентах",
                plural_ru(u64::from(reports), "отчёт", "отчёта", "отчётов")
            ),
            Trigger::Sharing { score } => {
                format!("Подозрение на шаринг: балл {score} и выше")
            }
        }
    }

    fn validate(self) -> Result<(), ModuleError> {
        let bad = |text: &str| Err(ModuleError::Invalid(text.into()));
        match self {
            Trigger::Expiring { days } if days == 0 || days > EXPIRING_MAX_DAYS => bad(&format!(
                "Срок до конца подписки — от 1 до {EXPIRING_MAX_DAYS} дней"
            )),
            Trigger::Expired { days } if days > EXPIRED_MAX_DAYS => bad(&format!(
                "Сколько дней назад закончилась подписка — от 0 до {EXPIRED_MAX_DAYS}"
            )),
            Trigger::Idle { days } if days == 0 || days > IDLE_MAX_DAYS => {
                bad(&format!("Дней без подключений — от 1 до {IDLE_MAX_DAYS}"))
            }
            Trigger::Traffic { percent } if percent == 0 || percent > 100 => {
                bad("Доля трафика — от 1 до 100 %")
            }
            Trigger::Torrents { reports } if reports == 0 || reports > TORRENTS_MAX => bad(
                &format!("Число отчётов о торрентах — от 1 до {TORRENTS_MAX}"),
            ),
            Trigger::Sharing { score } if !(SHARING_RANGE.0..=SHARING_RANGE.1).contains(&score) => {
                bad(&format!(
                    "Балл подозрения на шаринг — от {} до {}",
                    SHARING_RANGE.0, SHARING_RANGE.1
                ))
            }
            _ => Ok(()),
        }
    }
}

pub fn days_text(days: u32) -> String {
    format!(
        "{days}\u{a0}{}",
        plural_ru(u64::from(days), "день", "дня", "дней")
    )
}

pub fn hours_text(hours: u32) -> String {
    format!("{hours}\u{a0}ч")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    #[default]
    All,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    In,
    NotIn,
}

impl Op {
    pub const fn text(self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Ne => "≠",
            Op::Gt => ">",
            Op::Ge => "≥",
            Op::Lt => "<",
            Op::Le => "≤",
            Op::In => "один из",
            Op::NotIn => "не из",
        }
    }

    const fn numeric(self) -> bool {
        matches!(self, Op::Eq | Op::Ne | Op::Gt | Op::Ge | Op::Lt | Op::Le)
    }

    const fn choice(self) -> bool {
        matches!(self, Op::Eq | Op::Ne | Op::In | Op::NotIn)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Number,
    Money,
    Flag,
    Choice,
    Tariff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Tariff,
    Kind,
    Status,
    DaysLeft,
    Autorenew,
    TrafficPercent,
    IdleDays,
    Devices,
    PaidTotal,
    PaidCount,
    Balance,
    Source,
    Locale,
    HasTelegram,
    HasEmail,
    DaysRegistered,
    Amount,
    Provider,
}

impl Field {
    pub const ALL: [Field; 18] = [
        Field::Tariff,
        Field::Kind,
        Field::Status,
        Field::DaysLeft,
        Field::Autorenew,
        Field::TrafficPercent,
        Field::IdleDays,
        Field::Devices,
        Field::PaidTotal,
        Field::PaidCount,
        Field::Balance,
        Field::Source,
        Field::Locale,
        Field::HasTelegram,
        Field::HasEmail,
        Field::DaysRegistered,
        Field::Amount,
        Field::Provider,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Field::Tariff => "tariff",
            Field::Kind => "kind",
            Field::Status => "status",
            Field::DaysLeft => "days_left",
            Field::Autorenew => "autorenew",
            Field::TrafficPercent => "traffic_percent",
            Field::IdleDays => "idle_days",
            Field::Devices => "devices",
            Field::PaidTotal => "paid_total",
            Field::PaidCount => "paid_count",
            Field::Balance => "balance",
            Field::Source => "source",
            Field::Locale => "locale",
            Field::HasTelegram => "has_telegram",
            Field::HasEmail => "has_email",
            Field::DaysRegistered => "days_registered",
            Field::Amount => "amount",
            Field::Provider => "provider",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Field::Tariff => "Тариф",
            Field::Kind => "Вид подписки",
            Field::Status => "Состояние подписки",
            Field::DaysLeft => "Дней до конца подписки",
            Field::Autorenew => "Автопродление",
            Field::TrafficPercent => "Израсходовано трафика, %",
            Field::IdleDays => "Дней без подключений",
            Field::Devices => "Устройств подключено",
            Field::PaidTotal => "Сумма оплат",
            Field::PaidCount => "Число оплат",
            Field::Balance => "Баланс",
            Field::Source => "Откуда пришёл клиент",
            Field::Locale => "Язык",
            Field::HasTelegram => "Есть Telegram",
            Field::HasEmail => "Есть почта",
            Field::DaysRegistered => "Дней с регистрации",
            Field::Amount => "Сумма платежа",
            Field::Provider => "Способ оплаты",
        }
    }

    pub const fn shape(self) -> Shape {
        match self {
            Field::Tariff => Shape::Tariff,
            Field::Kind | Field::Status | Field::Source | Field::Locale | Field::Provider => {
                Shape::Choice
            }
            Field::Autorenew | Field::HasTelegram | Field::HasEmail => Shape::Flag,
            Field::PaidTotal | Field::Balance | Field::Amount => Shape::Money,
            Field::DaysLeft
            | Field::TrafficPercent
            | Field::IdleDays
            | Field::Devices
            | Field::PaidCount
            | Field::DaysRegistered => Shape::Number,
        }
    }

    pub const fn needs_subscription(self) -> bool {
        matches!(
            self,
            Field::Tariff
                | Field::Kind
                | Field::Status
                | Field::DaysLeft
                | Field::Autorenew
                | Field::TrafficPercent
                | Field::IdleDays
                | Field::Devices
        )
    }

    pub fn allowed_for(self, trigger: Trigger) -> bool {
        match self {
            Field::Amount => matches!(trigger, Trigger::PaymentPaid | Trigger::PaymentRefunded),
            Field::Provider => matches!(trigger, Trigger::PaymentPaid),
            _ if self.needs_subscription() => trigger.has_subscription(),
            _ => true,
        }
    }

    pub fn choices(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Field::Kind => &[
                ("paid", "Платная"),
                ("trial", "Пробная"),
                ("gift", "Подарок"),
                ("promo", "По промокоду"),
                ("manual", "Выдана вручную"),
                ("custom", "Своя"),
            ],
            Field::Status => &[
                ("active", "Работает"),
                ("limited", "Закончился трафик"),
                ("expired", "Закончилась"),
                ("disabled", "Выключена"),
            ],
            Field::Source => &[
                ("bot", "Бот"),
                ("miniapp", "Мини-приложение"),
                ("web", "Кабинет на сайте"),
                ("admin", "Добавлен в админке"),
                ("import", "Импорт"),
                ("migration", "Перенос"),
            ],
            Field::Locale => &[("ru", "Русский"), ("en", "Английский")],
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Condition {
    pub field: Field,
    pub op: Op,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Conditions {
    #[serde(rename = "match", default)]
    pub mode: Match,
    #[serde(default)]
    pub items: Vec<Condition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Notify {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Disable,
    Enable,
    Squad {
        squad: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        squad_name: Option<String>,
    },
    Unsquad,
}

impl Action {
    pub const fn is_measure(&self) -> bool {
        matches!(self, Action::Disable | Action::Squad { .. })
    }

    pub const fn touches_subscription(&self) -> bool {
        !matches!(self, Action::Notify { .. })
    }

    pub const fn is_lifting(&self) -> bool {
        matches!(self, Action::Enable | Action::Unsquad)
    }

    pub fn describe(&self) -> String {
        match self {
            Action::Notify { .. } => "уведомить администраторов".into(),
            Action::Disable => "выключить подписку".into(),
            Action::Enable => "включить подписку, выключенную правилом".into(),
            Action::Squad { squad_name, .. } => match squad_name {
                Some(name) => format!("перевести в сквад «{name}»"),
                None => "перевести в сквад".into(),
            },
            Action::Unsquad => "вернуть прежние сквады".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default)]
    pub delay_hours: u32,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleInput {
    pub name: String,
    pub trigger: Trigger,
    #[serde(default)]
    pub conditions: Conditions,
    pub steps: Vec<Step>,
    #[serde(default = "default_cooldown")]
    pub cooldown_hours: u32,
    #[serde(default = "default_run_limit")]
    pub run_limit: u32,
    #[serde(default = "yes")]
    pub stop_if_paid: bool,
    #[serde(default = "yes")]
    pub stop_if_support: bool,
}

const fn default_cooldown() -> u32 {
    24
}

const fn default_run_limit() -> u32 {
    20
}

const fn yes() -> bool {
    true
}

impl RuleInput {
    pub fn has_measures(&self) -> bool {
        self.steps.iter().any(|s| s.action.is_measure())
    }

    pub fn describe_steps(&self) -> (String, Option<String>) {
        let now: Vec<String> = self
            .steps
            .iter()
            .filter(|s| s.delay_hours == 0)
            .map(|s| s.action.describe())
            .collect();
        let later: Vec<String> = self
            .steps
            .iter()
            .filter(|s| s.delay_hours > 0)
            .map(|s| {
                format!(
                    "через {} — {}",
                    hours_text(s.delay_hours),
                    s.action.describe()
                )
            })
            .collect();
        let first = if now.is_empty() {
            "сначала ждёт".to_string()
        } else {
            capitalize(&now.join(", "))
        };
        let rest = (!later.is_empty()).then(|| later.join("; "));
        (first, rest)
    }

    pub fn describe_conditions(&self, tariffs: &dyn Fn(i64) -> Option<String>) -> String {
        if self.conditions.items.is_empty() {
            return "Без условий".into();
        }
        let joiner = match self.conditions.mode {
            Match::All => " · ",
            Match::Any => " или ",
        };
        self.conditions
            .items
            .iter()
            .map(|c| describe_condition(c, tariffs))
            .collect::<Vec<_>>()
            .join(joiner)
    }
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn describe_condition(c: &Condition, tariffs: &dyn Fn(i64) -> Option<String>) -> String {
    let value = |v: &serde_json::Value| -> String {
        match c.field.shape() {
            Shape::Flag => match v.as_bool() {
                Some(true) => "да".into(),
                _ => "нет".into(),
            },
            Shape::Tariff => v
                .as_i64()
                .and_then(tariffs)
                .map(|name| format!("«{name}»"))
                .unwrap_or_else(|| "удалённый тариф".into()),
            Shape::Choice => {
                let raw = v.as_str().unwrap_or_default();
                c.field
                    .choices()
                    .iter()
                    .find(|(key, _)| *key == raw)
                    .map(|(_, title)| title.to_lowercase())
                    .unwrap_or_else(|| raw.to_string())
            }
            Shape::Money => money_minor(v).map_or_else(|| v.to_string(), money_text),
            Shape::Number => match v {
                serde_json::Value::Number(n) => n.to_string(),
                other => other.to_string(),
            },
        }
    };
    let shown = match &c.value {
        serde_json::Value::Array(items) => items.iter().map(value).collect::<Vec<_>>().join(", "),
        other => value(other),
    };
    match (c.field.shape(), c.op) {
        (Shape::Flag, Op::Eq) => format!("{}: {shown}", c.field.title()),
        (Shape::Flag, _) => format!("{}: не {shown}", c.field.title()),
        _ => format!("{} {} {shown}", c.field.title(), c.op.text()),
    }
}

pub fn validate(input: &RuleInput) -> Result<RuleInput, ModuleError> {
    let invalid = |text: String| Err(ModuleError::Invalid(text));
    let name = input.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return invalid("Назовите правило".into());
    }
    if name.chars().count() > NAME_MAX {
        return invalid(format!("Название — не длиннее {NAME_MAX} символов"));
    }
    input.trigger.validate()?;
    if input.steps.is_empty() {
        return invalid("Добавьте хотя бы один шаг".into());
    }
    if input.steps.len() > STEPS_MAX {
        return invalid(format!("Шагов — не больше {STEPS_MAX}"));
    }
    let mut steps = Vec::with_capacity(input.steps.len());
    let mut last = 0;
    for (i, step) in input.steps.iter().enumerate() {
        let n = i + 1;
        if step.delay_hours > DELAY_MAX_HOURS {
            return invalid(format!("Шаг {n}: задержка — не больше {DELAY_MAX_HOURS} ч"));
        }
        if step.delay_hours < last {
            return invalid(format!(
                "Шаг {n}: задержка не может быть меньше, чем у предыдущего шага"
            ));
        }
        last = step.delay_hours;
        if step.action.touches_subscription() && !input.trigger.has_subscription() {
            return invalid(format!(
                "Шаг {n}: у нового клиента ещё нет подписки — для регистрации подходит только уведомление"
            ));
        }
        let action = match &step.action {
            Action::Notify { note } => {
                let note = note
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_string);
                if note.as_ref().is_some_and(|t| t.chars().count() > NOTE_MAX) {
                    return invalid(format!(
                        "Шаг {n}: текст для администраторов — не длиннее {NOTE_MAX} символов"
                    ));
                }
                Action::Notify { note }
            }
            Action::Squad { squad, squad_name } => {
                if squad.is_nil() {
                    return invalid(format!("Шаг {n}: выберите сквад"));
                }
                Action::Squad {
                    squad: *squad,
                    squad_name: squad_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(|t| t.chars().take(NAME_MAX).collect()),
                }
            }
            other => other.clone(),
        };
        steps.push(Step {
            delay_hours: step.delay_hours,
            action,
        });
    }
    let disables = steps.iter().any(|s| s.action == Action::Disable);
    let enables = steps.iter().any(|s| s.action == Action::Enable);
    let squads = steps
        .iter()
        .any(|s| matches!(s.action, Action::Squad { .. }));
    let unsquads = steps.iter().any(|s| s.action == Action::Unsquad);
    if (disables && enables) || (squads && unsquads) {
        return invalid(
            "Одно правило не может и наложить меру, и снять её: для снятия заведите отдельное правило, например на оплату".into(),
        );
    }
    if input.conditions.items.len() > CONDITIONS_MAX {
        return invalid(format!("Условий — не больше {CONDITIONS_MAX}"));
    }
    let mut items = Vec::with_capacity(input.conditions.items.len());
    for (i, condition) in input.conditions.items.iter().enumerate() {
        items.push(check_condition(i + 1, condition, input.trigger)?);
    }
    if input.cooldown_hours > COOLDOWN_MAX_HOURS {
        return invalid(format!(
            "Пауза на клиента — не больше {COOLDOWN_MAX_HOURS} ч"
        ));
    }
    if input.run_limit == 0 || input.run_limit > RUN_LIMIT_MAX {
        return invalid(format!("Предел срабатываний — от 1 до {RUN_LIMIT_MAX}"));
    }
    Ok(RuleInput {
        name,
        trigger: input.trigger,
        conditions: Conditions {
            mode: input.conditions.mode,
            items,
        },
        steps,
        cooldown_hours: input.cooldown_hours,
        run_limit: input.run_limit,
        stop_if_paid: input.stop_if_paid,
        stop_if_support: input.stop_if_support,
    })
}

fn check_condition(n: usize, c: &Condition, trigger: Trigger) -> Result<Condition, ModuleError> {
    let invalid = |text: String| Err(ModuleError::Invalid(format!("Условие {n}: {text}")));
    if !c.field.allowed_for(trigger) {
        return invalid(format!(
            "«{}» не подходит к событию «{}»",
            c.field.title(),
            trigger.describe()
        ));
    }
    let list = matches!(c.op, Op::In | Op::NotIn);
    let value = match c.field.shape() {
        Shape::Number => {
            if !c.op.numeric() {
                return invalid("для числа подходят только сравнения".into());
            }
            match number(&c.value) {
                Some(v) if (0..=1_000_000).contains(&v) => serde_json::json!(v),
                _ => return invalid("укажите целое число от 0".into()),
            }
        }
        Shape::Money => {
            if !c.op.numeric() {
                return invalid("для суммы подходят только сравнения".into());
            }
            match money_minor(&c.value) {
                Some(minor) if (0..=MONEY_MAX_MINOR).contains(&minor) => {
                    serde_json::json!(minor as f64 / 100.0)
                }
                _ => return invalid("укажите сумму, например 50 или 49,90".into()),
            }
        }
        Shape::Flag => {
            if !matches!(c.op, Op::Eq | Op::Ne) {
                return invalid("для «да или нет» подходит только «=»".into());
            }
            match c.value.as_bool() {
                Some(v) => serde_json::json!(v),
                None => return invalid("выберите «да» или «нет»".into()),
            }
        }
        Shape::Choice | Shape::Tariff => {
            if !c.op.choice() {
                return invalid("подходят только «=», «≠», «один из» и «не из»".into());
            }
            let raw: Vec<serde_json::Value> = match (&c.value, list) {
                (serde_json::Value::Array(items), true) => items.clone(),
                (other, false) => vec![other.clone()],
                (_, true) => return invalid("выберите значения списком".into()),
            };
            if raw.is_empty() || raw.len() > LIST_MAX {
                return invalid(format!("выберите от 1 до {LIST_MAX} значений"));
            }
            let mut out = Vec::with_capacity(raw.len());
            for item in raw {
                let item = if c.field.shape() == Shape::Tariff {
                    match number(&item) {
                        Some(id) if id > 0 => serde_json::json!(id),
                        _ => return invalid("выберите тариф".into()),
                    }
                } else {
                    let text = item.as_str().map(str::trim).unwrap_or_default();
                    let choices = c.field.choices();
                    let known = choices.is_empty() || choices.iter().any(|(key, _)| *key == text);
                    if text.is_empty() || text.len() > 64 || !known {
                        return invalid("выберите значение из списка".into());
                    }
                    serde_json::json!(text)
                };
                if !out.contains(&item) {
                    out.push(item);
                }
            }
            if list {
                serde_json::Value::Array(out)
            } else {
                out.remove(0)
            }
        }
    };
    Ok(Condition {
        field: c.field,
        op: c.op,
        value,
    })
}

pub fn number(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn money_text(minor: i64) -> String {
    let (whole, cents) = (minor / 100, minor % 100);
    if cents == 0 {
        whole.to_string()
    } else {
        format!("{whole},{cents:02}")
    }
}

pub fn money_minor(value: &serde_json::Value) -> Option<i64> {
    let text = match value {
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.trim().replace(',', ".").replace([' ', '\u{a0}'], ""),
        _ => return None,
    };
    let (whole, frac) = match text.split_once('.') {
        Some((w, f)) => (w, f),
        None => (text.as_str(), ""),
    };
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if frac.len() > 2 || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let cents: i64 = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().ok()? * 10,
        _ => frac.parse().ok()?,
    };
    whole.checked_mul(100)?.checked_add(cents)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tariff: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days_left: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autorenew: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic_percent: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic_used: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic_limit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<i64>,
    #[serde(default)]
    pub paid_total: i64,
    #[serde(default)]
    pub paid_count: i64,
    #[serde(default)]
    pub balance: i64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub locale: String,
    #[serde(default)]
    pub has_telegram: bool,
    #[serde(default)]
    pub has_email: bool,
    #[serde(default)]
    pub days_registered: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Fact {
    Number(Option<i64>),
    Flag(Option<bool>),
    Text(Option<String>),
}

impl Facts {
    fn get(&self, field: Field) -> Fact {
        match field {
            Field::Tariff => Fact::Number(self.tariff),
            Field::Kind => Fact::Text(self.kind.clone()),
            Field::Status => Fact::Text(self.status.clone()),
            Field::DaysLeft => Fact::Number(self.days_left),
            Field::Autorenew => Fact::Flag(self.autorenew),
            Field::TrafficPercent => Fact::Number(self.traffic_percent),
            Field::IdleDays => Fact::Number(self.idle_days),
            Field::Devices => Fact::Number(self.devices),
            Field::PaidTotal => Fact::Number(Some(self.paid_total)),
            Field::PaidCount => Fact::Number(Some(self.paid_count)),
            Field::Balance => Fact::Number(Some(self.balance)),
            Field::Source => Fact::Text(Some(self.source.clone())),
            Field::Locale => Fact::Text(Some(self.locale.clone())),
            Field::HasTelegram => Fact::Flag(Some(self.has_telegram)),
            Field::HasEmail => Fact::Flag(Some(self.has_email)),
            Field::DaysRegistered => Fact::Number(Some(self.days_registered)),
            Field::Amount => Fact::Number(self.amount),
            Field::Provider => Fact::Text(self.provider.clone()),
        }
    }

    pub fn check(&self, conditions: &Conditions) -> bool {
        if conditions.items.is_empty() {
            return true;
        }
        let mut results = conditions.items.iter().map(|c| self.holds(c));
        match conditions.mode {
            Match::All => results.all(|r| r),
            Match::Any => results.any(|r| r),
        }
    }

    pub fn holds(&self, c: &Condition) -> bool {
        match (self.get(c.field), c.field.shape()) {
            (Fact::Number(fact), Shape::Money) => compare(fact, money_minor(&c.value), c.op),
            (Fact::Number(fact), Shape::Tariff) => {
                let wanted: Vec<i64> = match &c.value {
                    serde_json::Value::Array(items) => items.iter().filter_map(number).collect(),
                    other => number(other).into_iter().collect(),
                };
                choose(fact.map(|id| wanted.contains(&id)), c.op)
            }
            (Fact::Number(fact), _) => compare(fact, number(&c.value), c.op),
            (Fact::Flag(fact), _) => match (fact, c.value.as_bool()) {
                (Some(fact), Some(wanted)) => match c.op {
                    Op::Ne => fact != wanted,
                    _ => fact == wanted,
                },
                _ => false,
            },
            (Fact::Text(fact), _) => {
                let wanted: Vec<&str> = match &c.value {
                    serde_json::Value::Array(items) => {
                        items.iter().filter_map(|v| v.as_str()).collect()
                    }
                    other => other.as_str().into_iter().collect(),
                };
                choose(fact.map(|v| wanted.contains(&v.as_str())), c.op)
            }
        }
    }
}

fn compare(fact: Option<i64>, wanted: Option<i64>, op: Op) -> bool {
    let (Some(fact), Some(wanted)) = (fact, wanted) else {
        return false;
    };
    match op {
        Op::Eq => fact == wanted,
        Op::Ne => fact != wanted,
        Op::Gt => fact > wanted,
        Op::Ge => fact >= wanted,
        Op::Lt => fact < wanted,
        Op::Le => fact <= wanted,
        Op::In | Op::NotIn => false,
    }
}

fn choose(found: Option<bool>, op: Op) -> bool {
    match (found, op) {
        (Some(found), Op::Eq | Op::In) => found,
        (Some(found), Op::Ne | Op::NotIn) => !found,
        (None, Op::Ne | Op::NotIn) => true,
        _ => false,
    }
}

pub struct Template {
    pub key: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub input: fn() -> RuleInput,
}

fn notify() -> Step {
    Step {
        delay_hours: 0,
        action: Action::Notify { note: None },
    }
}

fn condition(field: Field, op: Op, value: serde_json::Value) -> Condition {
    Condition { field, op, value }
}

fn rule(name: &str, trigger: Trigger, items: Vec<Condition>, steps: Vec<Step>) -> RuleInput {
    RuleInput {
        name: name.into(),
        trigger,
        conditions: Conditions {
            mode: Match::All,
            items,
        },
        steps,
        cooldown_hours: 24,
        run_limit: 20,
        stop_if_paid: true,
        stop_if_support: true,
    }
}

pub const TEMPLATES: [Template; 7] = [
    Template {
        key: "refund_disable",
        title: "Возврат платежа — выключить подписку",
        description: "После возврата подписка выключается, администраторы получают уведомление. Включит обратно правило на оплату или кнопка «Снять меру»",
        input: || {
            rule(
                "Возврат платежа — выключить подписку",
                Trigger::PaymentRefunded,
                vec![condition(Field::Amount, Op::Gt, serde_json::json!(0))],
                vec![
                    Step {
                        delay_hours: 0,
                        action: Action::Disable,
                    },
                    notify(),
                ],
            )
        },
    },
    Template {
        key: "paid_lift",
        title: "Оплата — снять меры автоматизаций",
        description: "Клиент оплатил — подписка, выключенная правилом, включается, прежние сквады возвращаются",
        input: || RuleInput {
            cooldown_hours: 0,
            stop_if_paid: false,
            stop_if_support: false,
            ..rule(
                "Оплата — снять меры автоматизаций",
                Trigger::PaymentPaid,
                Vec::new(),
                vec![
                    Step {
                        delay_hours: 0,
                        action: Action::Enable,
                    },
                    Step {
                        delay_hours: 0,
                        action: Action::Unsquad,
                    },
                ],
            )
        },
    },
    Template {
        key: "traffic_notify",
        title: "Израсходовано 90 % трафика — уведомить",
        description: "Администраторы узнают о подписках с лимитом трафика, которые подходят к концу лимита",
        input: || {
            rule(
                "Израсходовано 90 % трафика",
                Trigger::Traffic { percent: 90 },
                Vec::new(),
                vec![notify()],
            )
        },
    },
    Template {
        key: "idle_paid",
        title: "Оплатили, но не подключаются 7 дней",
        description: "Уведомление о платящих клиентах, у которых неделю нет подключений: стоит написать им самим",
        input: || {
            rule(
                "Нет подключений 7 дней после оплаты",
                Trigger::Idle { days: 7 },
                vec![
                    condition(Field::PaidCount, Op::Ge, serde_json::json!(1)),
                    condition(Field::Status, Op::Eq, serde_json::json!("active")),
                ],
                vec![notify()],
            )
        },
    },
    Template {
        key: "support_loyal",
        title: "Обращение от постоянного клиента",
        description: "Уведомление, когда в поддержку пишет клиент с тремя и больше оплатами",
        input: || RuleInput {
            stop_if_support: false,
            ..rule(
                "Обращение от постоянного клиента",
                Trigger::TicketOpened,
                vec![condition(Field::PaidCount, Op::Ge, serde_json::json!(3))],
                vec![notify()],
            )
        },
    },
    Template {
        key: "remna_disabled",
        title: "Подписку выключили — уведомить",
        description: "Подписку выключили в панели или в Remnawave. Выключение правилом сюда не попадает: о нём сообщит шаг «Уведомить» самого правила",
        input: || {
            rule(
                "Подписку выключили",
                Trigger::StatusChanged {
                    status: SubscriptionStatus::Disabled,
                },
                Vec::new(),
                vec![notify()],
            )
        },
    },
    Template {
        key: "expiring_manual",
        title: "Платная подписка заканчивается без автопродления",
        description: "За день до конца платной подписки без автопродления — уведомление администраторам",
        input: || {
            rule(
                "Заканчивается без автопродления",
                Trigger::Expiring { days: 1 },
                vec![
                    condition(Field::Kind, Op::Eq, serde_json::json!("paid")),
                    condition(Field::Autorenew, Op::Eq, serde_json::json!(false)),
                ],
                vec![notify()],
            )
        },
    },
];

pub fn template(key: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.key == key)
}
