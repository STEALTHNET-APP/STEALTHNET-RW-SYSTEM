mod hosters;
mod rates;
mod routes;
pub mod store;
#[cfg(test)]
mod tests;

pub use hosters::{Balance, Endpoints, Hoster, client, fetch_balance, parse_balance};
pub use rates::{CbrRates, fetch_cbr, parse_cbr_json, parse_cbr_xml};
pub use routes::noon;
pub use store::{FinanceNotice, take_notices};

use crate::catalog::{config_flag, config_number};
use crate::context::{BillingNode, ModuleContext};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate, Timelike, Utc};
use sn_domain::module::ModuleId;
use sn_domain::money::Currency;
use sn_domain::settings::SettingField;
use sn_store::Db;
use std::time::Duration;
use uuid::Uuid;

pub const REMIND_TASK: &str = "remind";
pub const BALANCES_TASK: &str = "balances";
pub const RATES_TASK: &str = "rates";
pub const MONTHS_MAX: i16 = 36;
pub const DAYS_MAX: i64 = 60;
pub const HOUR_DEFAULT: i64 = 10;
pub const BALANCE_HOURS_DEFAULT: i64 = 6;
pub const BALANCE_HOURS_RANGE: (i64, i64) = (1, 24);
pub const REMIND_DAYS_DEFAULT: [i64; 3] = [7, 3, 1];
pub const AMOUNT_MAX: i64 = 100_000_000_000;
pub const CURRENCIES: [&str; 3] = ["RUB", "USD", "EUR"];
const RATES: [&str; 2] = ["cbr", "manual"];
const RATES_LABELS: [&str; 2] = ["ЦБ РФ раз в сутки", "Только вручную"];
const RATES_STATE: &str = "server_finance.rates_tried_at";
const RETRY_RATES_MINUTES: i64 = 55;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub remind_days: Vec<i64>,
    pub remind_hour: u32,
    pub overdue_daily: bool,
    pub balance_hours: i64,
    pub rates_auto: bool,
}

pub fn days_list(raw: &str) -> Result<Vec<i64>, String> {
    let mut out = Vec::new();
    for part in raw
        .split([',', ';', ' ', '\n'])
        .filter(|p| !p.trim().is_empty())
    {
        let day: i64 = part
            .trim()
            .parse()
            .map_err(|_| format!("«{}» — не число дней", part.trim()))?;
        if !(0..=DAYS_MAX).contains(&day) {
            return Err(format!("дни напоминаний — от 0 до {DAYS_MAX}"));
        }
        if !out.contains(&day) {
            out.push(day);
        }
    }
    out.sort_unstable_by(|a, b| b.cmp(a));
    Ok(out)
}

impl Settings {
    pub fn from_config(config: &ModuleConfig) -> Self {
        Settings {
            remind_days: config
                .text("remind_days")
                .and_then(|raw| days_list(raw).ok())
                .unwrap_or_else(|| REMIND_DAYS_DEFAULT.to_vec()),
            remind_hour: config_number(config, "remind_hour")
                .filter(|h| (0..=23).contains(h))
                .unwrap_or(HOUR_DEFAULT) as u32,
            overdue_daily: config_flag(config, "overdue_daily").unwrap_or(true),
            balance_hours: config_number(config, "balance_hours")
                .filter(|h| (BALANCE_HOURS_RANGE.0..=BALANCE_HOURS_RANGE.1).contains(h))
                .unwrap_or(BALANCE_HOURS_DEFAULT),
            rates_auto: config.text("rates") != Some("manual"),
        }
    }

    pub fn of(ctx: &ModuleContext) -> Self {
        Settings::from_config(&ctx.core.module_config(ModuleId::ServerFinance))
    }
}

pub fn last_day(year: i32, month: u32) -> u32 {
    let first = NaiveDate::from_ymd_opt(year, month, 1);
    first
        .and_then(|d| d.checked_add_months(Months::new(1)))
        .and_then(|d| d.pred_opt())
        .map_or(28, |d| d.day())
}

pub fn anchor_for(stored: Option<i16>, due: DateTime<Utc>, offset: FixedOffset) -> u32 {
    let local = due.with_timezone(&offset);
    let day = local.day();
    match stored.and_then(|a| u32::try_from(a).ok()) {
        Some(anchor) if day == anchor.min(last_day(local.year(), local.month())) => anchor,
        _ => day,
    }
}

pub fn shift(due: DateTime<Utc>, months: u32, anchor: u32, offset: FixedOffset) -> DateTime<Utc> {
    let local = due.with_timezone(&offset);
    let Some(next) = local.checked_add_months(Months::new(months)) else {
        return due + chrono::Duration::days(30 * i64::from(months));
    };
    let day = anchor.min(last_day(next.year(), next.month())).max(1);
    next.with_day(day).unwrap_or(next).with_timezone(&Utc)
}

pub fn local_day(at: DateTime<Utc>, offset: FixedOffset) -> NaiveDate {
    at.with_timezone(&offset).date_naive()
}

pub fn currency_sign(code: &str) -> &str {
    match code {
        "RUB" => "₽",
        "USD" => "$",
        "EUR" => "€",
        other => other,
    }
}

pub fn amount_text(minor: i64, code: &str) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    let whole = sn_domain::format::group_digits(abs / 100);
    let cents = abs % 100;
    let tail = |separator: char| {
        if cents == 0 {
            String::new()
        } else {
            format!("{separator}{cents:02}")
        }
    };
    match code {
        "USD" | "EUR" => format!("{sign}{}{whole}{}", currency_sign(code), tail('.')),
        "RUB" => format!("{sign}{whole}{}\u{a0}₽", tail(',')),
        other => format!("{sign}{whole}{}\u{a0}{other}", tail('.')),
    }
}

pub fn panel_code(currency: Currency) -> &'static str {
    match currency {
        Currency::Usd => "USD",
        Currency::Rub => "RUB",
    }
}

pub fn convert(minor: i64, from: &str, to: &str, rates: &[store::Rate]) -> Option<(i64, i64)> {
    if from == to {
        return Some((minor, 1_000_000));
    }
    let rub = |code: &str| -> Option<i128> {
        if code == "RUB" {
            return Some(1_000_000);
        }
        rates
            .iter()
            .find(|r| r.currency == code)
            .map(|r| i128::from(r.rub_micro))
            .filter(|v| *v > 0)
    };
    let from_rub = rub(from)?;
    let to_rub = rub(to)?;
    let value = i128::from(minor) * from_rub;
    let converted = (value + to_rub / 2 * value.signum()) / to_rub;
    let rate = (from_rub * 1_000_000 + to_rub / 2) / to_rub;
    Some((
        i64::try_from(converted).ok()?,
        i64::try_from(rate).ok()?.max(1),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub key: String,
    pub title: String,
    pub payee: Option<String>,
    pub node: bool,
    pub amount_minor: Option<i64>,
    pub currency: String,
    pub due_at: DateTime<Utc>,
}

pub fn node_amount(node: &BillingNode, term: Option<&store::Term>) -> Option<i64> {
    let months = term.map_or(1, |t| i64::from(t.months.max(1)));
    term.and_then(|t| t.amount_minor)
        .or_else(|| node.monthly_minor.map(|m| m.saturating_mul(months)))
        .filter(|m| *m > 0)
}

pub fn should_remind(days_left: i64, settings: &Settings) -> bool {
    match days_left {
        0 => true,
        d if d < 0 => settings.overdue_daily || d == -1,
        d => settings.remind_days.contains(&d),
    }
}

pub async fn remind(ctx: &ModuleContext) -> Result<usize, ModuleError> {
    let settings = Settings::of(ctx);
    let offset = ctx.core.core_settings().remna_offset();
    let now = ctx.core.now();
    let local = now.with_timezone(&offset);
    if local.hour() < settings.remind_hour {
        return Ok(0);
    }
    let today = local.date_naive();
    let panel = panel_code(ctx.currency).to_string();
    let mut items: Vec<Due> = Vec::new();
    match ctx.core.billing_nodes().await {
        Ok(nodes) => {
            let terms = {
                let mut conn = ctx.store.conn().await?;
                store::terms(&mut conn).await?
            };
            for node in nodes {
                let term = terms.iter().find(|t| t.billing_uuid == node.uuid);
                items.push(Due {
                    key: format!("node:{}", node.uuid),
                    amount_minor: node_amount(&node, term),
                    title: node.name,
                    payee: Some(node.provider).filter(|p| !p.is_empty()),
                    node: true,
                    currency: panel.clone(),
                    due_at: node.next_billing_at,
                });
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "даты оплаты нод не получены, напоминаем только о прочих расходах");
        }
    }
    let mut conn = ctx.store.conn().await?;
    for expense in store::open_expenses(&mut conn).await? {
        let Some(due_at) = expense.due_at else {
            continue;
        };
        items.push(Due {
            key: format!("expense:{}", expense.id),
            title: expense.title,
            payee: expense.payee,
            node: false,
            amount_minor: Some(expense.amount_minor),
            currency: expense.currency,
            due_at,
        });
    }
    let mut pushed = 0;
    for item in items {
        let days_left = (local_day(item.due_at, offset) - today).num_days();
        if !should_remind(days_left, &settings) {
            continue;
        }
        let key = format!("due:{}:{today}", item.key);
        let notice = FinanceNotice::Due {
            title: item.title,
            payee: item.payee,
            node: item.node,
            amount_minor: item.amount_minor,
            currency: item.currency,
            due_at: item.due_at,
            days_left,
        };
        if store::push_notice(&mut conn, &key, &notice, now).await? {
            pushed += 1;
        }
    }
    Ok(pushed)
}

pub fn token_field(provider: Uuid) -> String {
    format!("balance.{provider}")
}

pub async fn check_account(
    ctx: &ModuleContext,
    account: &store::Account,
) -> Result<store::Account, ModuleError> {
    let offset = ctx.core.core_settings().remna_offset();
    let now = ctx.core.now();
    let today = local_day(now, offset);
    let outcome = match Hoster::parse(&account.hoster) {
        None => Err("хостер не поддерживается".to_string()),
        Some(hoster) => {
            match ctx
                .core
                .module_secret(ModuleId::ServerFinance, &token_field(account.provider_uuid))
                .await?
            {
                None => Err("ключ API не задан".to_string()),
                Some(token) => {
                    fetch_balance(
                        &ctx.core.finance_http(),
                        &ctx.core.finance_endpoints(),
                        hoster,
                        &token,
                    )
                    .await
                }
            }
        }
    };
    let mut tx = ctx.store.begin().await?;
    let saved = store::record_balance(&mut tx, account.provider_uuid, &outcome, now, today).await?;
    let Some(saved) = saved else {
        tx.commit().await?;
        return Err(ModuleError::NotFound("подключение баланса"));
    };
    if let (Some(balance), Some(threshold), Some(currency)) = (
        saved.available(),
        saved.threshold_minor,
        saved.currency.clone(),
    ) && outcome.is_ok()
        && balance < threshold
        && saved.alerted_on != Some(today)
    {
        let notice = FinanceNotice::LowBalance {
            provider: saved.provider.clone(),
            balance_minor: balance,
            currency,
            threshold_minor: threshold,
            hours_left: store::hours_left(&mut tx, &saved, today).await?,
        };
        store::push_notice(
            &mut tx,
            &format!("low:{}:{today}", saved.provider_uuid),
            &notice,
            now,
        )
        .await?;
        store::mark_alerted(&mut tx, saved.provider_uuid, today).await?;
    }
    tx.commit().await?;
    Ok(saved)
}

pub async fn balances(ctx: &ModuleContext) -> Result<usize, ModuleError> {
    let settings = Settings::of(ctx);
    let now = ctx.core.now();
    let accounts = {
        let mut conn = ctx.store.conn().await?;
        store::accounts(&mut conn).await?
    };
    let mut checked = 0;
    for account in accounts {
        let due = account.checked_at.is_none_or(|at| {
            now - at
                >= chrono::Duration::hours(settings.balance_hours) - chrono::Duration::minutes(5)
        });
        if !due {
            continue;
        }
        match check_account(ctx, &account).await {
            Ok(_) => checked += 1,
            Err(err) => {
                tracing::warn!(provider = %account.provider_uuid, error = %err, "баланс у хостера не проверен");
            }
        }
    }
    Ok(checked)
}

pub async fn refresh_rates(ctx: &ModuleContext) -> Result<Result<CbrRates, String>, ModuleError> {
    let found = fetch_cbr(&ctx.core.finance_http(), &ctx.core.finance_endpoints()).await;
    let now = ctx.core.now();
    let mut tx = ctx.store.begin().await?;
    tx.bot_state()
        .set(RATES_STATE, &serde_json::json!(now))
        .await?;
    if let Ok(rates) = &found {
        store::apply_cbr(&mut tx, rates, now).await?;
    }
    tx.commit().await?;
    Ok(found)
}

pub async fn rates_round(ctx: &ModuleContext) -> Result<bool, ModuleError> {
    if !Settings::of(ctx).rates_auto {
        return Ok(false);
    }
    let offset = ctx.core.core_settings().remna_offset();
    let now = ctx.core.now();
    let today = local_day(now, offset);
    let (fresh, tried) = {
        let mut conn = ctx.store.conn().await?;
        let fresh = store::auto_rates_day(&mut conn).await?;
        let tried: Option<DateTime<Utc>> = conn
            .bot_state()
            .get(RATES_STATE)
            .await?
            .and_then(|v| serde_json::from_value(v).ok());
        (fresh, tried)
    };
    let current = fresh.is_some_and(|at| local_day(at, offset) == today);
    let recent = tried.is_some_and(|at| now - at < chrono::Duration::minutes(RETRY_RATES_MINUTES));
    if current || recent {
        return Ok(false);
    }
    match refresh_rates(ctx).await? {
        Ok(_) => Ok(true),
        Err(problem) => {
            tracing::warn!(problem, "курс ЦБ не получен");
            Ok(false)
        }
    }
}

pub struct ServerFinanceModule;

#[async_trait]
impl Module for ServerFinanceModule {
    fn id(&self) -> ModuleId {
        ModuleId::ServerFinance
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::text(
                "remind_days",
                "За сколько дней напоминать об оплате",
                "Числа через запятую, от 0 до 60. В день оплаты напоминание приходит всегда. Сообщения идут в группу уведомлений, вид «Оплата серверов и балансы хостеров».",
            )
            .optional()
            .with_default("7, 3, 1"),
            SettingField::number(
                "remind_hour",
                "Во сколько присылать напоминания",
                "Час по времени панели, от 0 до 23.",
            )
            .with_default("10"),
            SettingField::flag(
                "overdue_daily",
                "Напоминать о просрочке каждый день",
                "Если выключить, о просроченной оплате придёт одно сообщение.",
            )
            .with_default("true"),
            SettingField::number(
                "balance_hours",
                "Как часто проверять балансы у хостеров, часов",
                "От 1 до 24. Ключ API и порог задаются в «Инфраструктура → Оплата серверов», в карточке провайдера.",
            )
            .with_default("6"),
            SettingField::select(
                "rates",
                "Курс валют",
                "Нужен для расходов и балансов не в валюте панели. Свой курс, заданный вручную, ЦБ не перезаписывает.",
                &RATES,
            )
            .labels(&RATES_LABELS)
            .with_default("cbr"),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        let mut problems = Vec::new();
        if let Some(raw) = config.text("remind_days")
            && let Err(problem) = days_list(raw)
        {
            problems.push(problem);
        }
        let number =
            |key: &str, range: (i64, i64), label: &str, problems: &mut Vec<String>| match config
                .get(key)
            {
                None | Some(serde_json::Value::Null) => {}
                Some(serde_json::Value::String(s)) if s.trim().is_empty() => {}
                Some(_) => {
                    if !config_number(config, key).is_some_and(|n| (range.0..=range.1).contains(&n))
                    {
                        problems.push(format!(
                            "«{label}» — целое число от {} до {}",
                            range.0, range.1
                        ));
                    }
                }
            };
        number(
            "remind_hour",
            (0, 23),
            "Во сколько присылать напоминания",
            &mut problems,
        );
        number(
            "balance_hours",
            BALANCE_HOURS_RANGE,
            "Как часто проверять балансы",
            &mut problems,
        );
        if let Some(rates) = config.text("rates")
            && !RATES.contains(&rates)
        {
            problems.push("выберите, откуда брать курс".into());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ModuleError::Invalid(problems.join("; ")))
        }
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn tasks(&self) -> Vec<ScheduledTask> {
        vec![
            ScheduledTask {
                name: REMIND_TASK,
                every: Duration::from_secs(600),
            },
            ScheduledTask {
                name: BALANCES_TASK,
                every: Duration::from_secs(900),
            },
            ScheduledTask {
                name: RATES_TASK,
                every: Duration::from_secs(1800),
            },
        ]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        match task {
            REMIND_TASK => remind(ctx).await.map(|_| ()),
            BALANCES_TASK => balances(ctx).await.map(|_| ()),
            RATES_TASK => rates_round(ctx).await.map(|_| ()),
            other => Err(ModuleError::Invalid(format!("у модуля нет задачи {other}"))),
        }
    }
}
