use crate::audit_journal::clearing::{JOURNAL_CLEARED_AUDIT, RETENTION_AUDIT};
use crate::audit_journal::labels::Area;
use crate::auth::{TOTP_LOCKED_AUDIT, token_hash};
use crate::error::{ServiceError, ServiceResult};
use crate::inbox::{BLOCKED_REFUND_AUDIT, BLOCKED_REFUND_REQUESTED_AUDIT};
use crate::node_watch::NodeNotice;
use crate::services::Services;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sn_domain::alerts::{
    APART_KEY, AlertKind, AlertRoute, AlertsConfig, SETTING_KEY, START_PREFIX, TOPIC_RIGHT,
    TopicMap, clean_topic,
};
use sn_domain::channel::username_valid;
use sn_domain::client::IdentityKind;
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::money::{Amount, Currency, Money};
use sn_domain::settings::keys;
use sn_modules::catalog::antibot::captcha;
use sn_modules::catalog::antishare;
use sn_modules::catalog::domains::{self as domain_checks, DomainNotice, NoticeKind};
use sn_modules::catalog::reach::{self, ReachNotice};
use sn_modules::catalog::server_finance::{self, FinanceNotice};
use sn_modules::catalog::servers::{self, ServerNotice};
use sn_modules::catalog::support_queue::{self, schedule};
use sn_store::Db;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod digest;
mod managers;
mod pay_watch;
pub(crate) mod payout;
mod revenue_watch;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod watch_db_tests;
#[cfg(test)]
mod watch_tests;

pub use digest::BATCH_LINES;
pub use pay_watch::PAYMENTS_PATH;
pub use revenue_watch::{REVENUE_BELOW_KEY, RevenueBelow};

pub const LINK_TTL_MINUTES: i64 = 30;
pub const PER_KIND: usize = 3;
const LINK_KEY: &str = "alerts.link";
const TEST_KEY: &str = "alerts.test";
const TOPICS_KEY: &str = "alerts.topics";
const TOPICS_PROBLEM_KEY: &str = "alerts.topics_problem";
const TOPIC_QUEUE_KEY: &str = "alerts.topics_queue";
const TOPIC_ICONS_KEY: &str = "alerts.topic_icons";
const TOPICS_KEPT_KEY: &str = "alerts.topics_kept";
const TOPIC_RENAMES_KEY: &str = "alerts.topic_renames";
const TOPIC_WAIT_MAX_SECONDS: u64 = 86_400;
const OUTBOX_KEY: &str = "alerts.outbox";
const OUTBOX_APART_KEY: &str = "alerts.outbox.apart";
const SUPPORT_CURSOR: &str = "alerts.cursor.support";
const AI_HANDOFF_CURSOR: &str = "alerts.cursor.ai_handoffs";
const AUTO_REFUND_CURSOR: &str = "alerts.cursor.auto_refunds";
const PROMO_OVERUSE_CURSOR: &str = "alerts.cursor.promo_overuse";
const PAYMENTS_CURSOR: &str = "alerts.cursor.payments";
const TRAFFIC_CURSOR: &str = "alerts.cursor.traffic";
const NODE_QUOTA_CURSOR: &str = "alerts.cursor.node_quota";
const TORRENTS_CURSOR: &str = "alerts.cursor.torrents";
const TRAFFIC_SETTLE_SECONDS: i64 = 60;
const BODY_MAX: usize = 300;
const REASON_MAX: usize = 200;
const NOTICE_MAX: usize = 600;
const SCAN_LIMIT: i64 = 500;
const NODES_PATH: &str = "/admin/infra";
const REACH_PATH: &str = "/admin/modules/reach";
const FINANCE_PATH: &str = "/admin/infra/billing";
const ADMINS_PATH: &str = "/admin/settings/admins";
const CARRYOVER_PATH: &str = "/admin/m/carryover";
const ORDERS_PATH: &str = "/admin/money#todo-orders";
const CHARGES_PATH: &str = "/admin/money#todo-charges";
const STARS_PATH: &str = "/admin/money#todo-stars";
const SUPPORT_LATE_PATH: &str = "/admin/support";
const REFUNDS_PATH: &str = "/admin/money#todo-refunds";
const CHARGES_SEEN: &str = "alerts.seen.orders.charges";
const SECURITY_DAYS: i32 = 2;
const JOURNAL_SEEN: &str = "alerts.seen.security.journal";
const JOURNAL_PATH: &str = "/admin/audit";
const BOT_WEBHOOK_CURSOR: &str = "alerts.cursor.bot_webhook";
const PROXY_CURSOR: &str = "alerts.cursor.proxy";
const BOT_PATH: &str = "/admin/settings/bot";
const CAPTCHA_SENT: &str = "alerts.captcha";
const CAPTCHA_QUIET_HOURS: i64 = 1;
const CAPTCHA_PATH: &str = "/admin/clients/antibot";

fn listed(alerts: &[&Alert]) -> ServiceResult<serde_json::Value> {
    if alerts.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    serde_json::to_value(alerts).map_err(|e| ServiceError::Internal(e.to_string()))
}

fn seen_key(kind: AlertKind) -> String {
    format!("alerts.seen.{}", kind.as_str())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    pub kind: AlertKind,
    pub html: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AlertLink {
    pub link: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KindView {
    pub kind: AlertKind,
    pub title: &'static str,
    pub default_topic: &'static str,
    pub on: bool,
    pub topic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicsProblem {
    pub rights: bool,
    pub reason: String,
    #[serde(default)]
    pub closed: Option<String>,
}

impl TopicsProblem {
    pub fn of(description: &str) -> Self {
        let reason: String = description.chars().take(REASON_MAX).collect();
        let lower = reason.to_ascii_lowercase();
        TopicsProblem {
            rights: [
                "not enough rights",
                "chat_admin_required",
                "administrator rights",
            ]
            .iter()
            .any(|sign| lower.contains(sign)),
            reason,
            closed: None,
        }
    }

    pub fn closed(name: &str, description: &str) -> Self {
        TopicsProblem {
            closed: Some(name.to_string()),
            ..TopicsProblem::of(description)
        }
    }

    pub fn advice(&self) -> String {
        if self.rights {
            "у бота нет права «Управление темами». Сделайте его администратором группы с этим правом"
                .to_string()
        } else {
            self.reason.clone()
        }
    }

    fn flood(&self) -> bool {
        self.reason
            .to_ascii_lowercase()
            .contains("too many requests")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicQueue {
    #[serde(default)]
    pub wait_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub jobs: Vec<Option<String>>,
    #[serde(default)]
    pub refused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TopicsPending {
    pub topics: usize,
    pub checks: usize,
    pub wait_secs: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptTopics {
    chat_id: i64,
    #[serde(default)]
    topics: TopicMap,
    #[serde(default)]
    icons: BTreeMap<String, String>,
    #[serde(default)]
    renames: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AlertsView {
    pub chat_id: Option<i64>,
    pub title: Option<String>,
    pub forum: bool,
    pub topics_problem: Option<TopicsProblem>,
    pub topics_pending: Option<TopicsPending>,
    pub bot_username: Option<String>,
    pub kinds: Vec<KindView>,
    pub test_pending: bool,
    pub revenue_below: RevenueBelow,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RouteInput {
    pub kind: AlertKind,
    pub on: bool,
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AlertsUpdate {
    pub routes: Vec<RouteInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingLink {
    hash: String,
    expires_at: DateTime<Utc>,
}

struct Item {
    id: i64,
    html: String,
    path: String,
}

#[derive(sqlx::FromRow)]
struct OrderRow {
    id: i64,
    client_id: i64,
    total_minor: i64,
    currency: String,
    stars_total: Option<i64>,
    review_reason: Option<String>,
}

#[derive(sqlx::FromRow)]
struct TrafficRow {
    client_id: i64,
    period: String,
    used_bytes: i64,
    limit_bytes: i64,
    restriction: String,
    restricted_at: Option<DateTime<Utc>>,
    ends_at: DateTime<Utc>,
    restrict_note: Option<String>,
    warned_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct NodeQuotaRow {
    client_id: i64,
    title: String,
    period: String,
    used_bytes: i64,
    limit_bytes: i64,
    cut_squad: Option<uuid::Uuid>,
    cut_at: Option<DateTime<Utc>>,
    window_end: DateTime<Utc>,
    note: Option<String>,
    warned_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct HandoffRow {
    ticket_id: i64,
    client_id: i64,
    reason: Option<String>,
    error: Option<String>,
    subject: Option<String>,
    body: Option<String>,
}

#[derive(sqlx::FromRow)]
struct LockRow {
    id: i64,
    admin_id: Option<i64>,
    email: Option<String>,
    details: serde_json::Value,
    ip: Option<String>,
}

#[derive(sqlx::FromRow)]
struct JournalRow {
    id: i64,
    action: String,
    admin_id: Option<i64>,
    email: Option<String>,
    details: serde_json::Value,
}

#[derive(sqlx::FromRow)]
struct SyncRow {
    id: i64,
    direction: String,
    state: String,
    outcome: Option<serde_json::Value>,
    progress: Option<serde_json::Value>,
    error: Option<String>,
}

#[derive(sqlx::FromRow)]
struct RefundRow {
    id: i64,
    amount_minor: i64,
    currency: String,
    action_error: Option<String>,
    client_id: Option<i64>,
}

pub struct AlertsOps<'a> {
    services: &'a Services,
}

pub fn bot_webhook_text(action: &str, details: &serde_json::Value) -> String {
    let text = |key: &str| {
        details
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(escape)
    };
    let number = |key: &str| details.get(key).and_then(serde_json::Value::as_i64);
    let host = text("host").unwrap_or_else(|| "адрес сервиса".to_string());
    let error = text("error")
        .map(|e| format!(": «{e}»"))
        .unwrap_or_default();
    let minutes = |n: i64| {
        format!(
            "{n}\u{a0}{}",
            format::plural_ru(n.unsigned_abs(), "минуту", "минуты", "минут")
        )
    };
    match action {
        crate::bot_flood::BLOCK_ACTION => flood_text(details, minutes),
        crate::bot_flood::SIGNUPS_ACTION => {
            let accepted = number("accepted").unwrap_or(0);
            let refused = number("refused").unwrap_or(0);
            let mut lines = vec!["<b>Наплыв новых аккаунтов в боте</b>".to_string()];
            lines.push(format!(
                "За минуту пытались зарегистрироваться {}, принято {accepted}, остальным бот предложил вернуться через минуту",
                accepted + refused
            ));
            if let Some(limit) = number("limit") {
                lines.push(format!(
                    "Предел — {limit} новых в минуту, меняется в «Настройки → Бот»"
                ));
            }
            if details.get("antibot").and_then(serde_json::Value::as_bool) == Some(true) {
                lines.push(
                    "Новых клиентов во время наплыва отмечает «Антибот»: пробный период и промо-ссылки — после проверки"
                        .to_string(),
                );
            }
            lines.join("\n")
        }
        crate::bot_webhook::BROKEN_ACTION => {
            let mut lines = vec!["<b>Вебхук бота не получает обновления</b>".to_string()];
            let spell = number("minutes")
                .map(|n| format!(" уже {}", minutes(n)))
                .unwrap_or_default();
            lines.push(format!(
                "Telegram не может доставить их на {host}{spell}{error}"
            ));
            if let Some(pending) = number("pending") {
                lines.push(format!("Ждут доставки: {pending}"));
            }
            if let Some(left) = number("fallback_in") {
                lines.push(format!(
                    "Если не наладится, через {} бот сам вернётся к опросу",
                    minutes(left)
                ));
            }
            lines.join("\n")
        }
        crate::bot_webhook::RESTORED_ACTION => {
            format!("<b>Вебхук бота снова работает</b>\nTelegram доставляет обновления на {host}")
        }
        _ if details.get("kind").and_then(serde_json::Value::as_str) == Some("rejected") => {
            format!(
                "<b>Вебхук бота не включился</b>\nTelegram не принял адрес на {host}{error}\nБот работает опросом. Исправьте адрес или сертификат и включите вебхук снова в «Настройки → Бот»"
            )
        }
        _ => {
            let spell = number("minutes")
                .map(|n| format!(" {}", minutes(n)))
                .unwrap_or_default();
            format!(
                "<b>Бот вернулся к опросу</b>\nTelegram{spell} не мог доставить обновления на {host}{error}\nБот снова получает их опросом, сообщения клиентов не потерялись. Когда почините доступ, включите вебхук в «Настройки → Бот»"
            )
        }
    }
}

fn flood_text(details: &serde_json::Value, minutes: impl Fn(i64) -> String) -> String {
    let count = details
        .get("blocked")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    let length = details
        .get("block_minutes")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(10);
    let mut lines = vec![
        "<b>Флуд в боте</b>".to_string(),
        format!(
            "За минуту бот заблокировал на {} {} {}: без ответа на сообщения, оплаты проходят",
            minutes(length),
            count,
            format::plural_ru(count.unsigned_abs(), "аккаунт", "аккаунта", "аккаунтов")
        ),
    ];
    let accounts = details
        .get("accounts")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    for account in &accounts {
        let id = account.get("user").and_then(serde_json::Value::as_i64);
        let Some(id) = id else {
            continue;
        };
        let name = account
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(|n| format!(" (@{})", escape(n)))
            .unwrap_or_default();
        let updates = account
            .get("updates")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        lines.push(format!(
            "id {id}{name}: заблокирован после {updates} {} за минуту",
            format::plural_ru(
                updates.unsigned_abs(),
                "сообщения",
                "сообщений",
                "сообщений"
            )
        ));
    }
    let rest = count - accounts.len() as i64;
    if rest > 0 {
        lines.push(format!("…и ещё {rest}"));
    }
    lines.join("\n")
}

pub(crate) fn escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn span_ru(minutes: i64) -> String {
    let minutes = minutes.max(0);
    let (days, hours, mins) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days} д"));
    }
    if hours > 0 {
        parts.push(format!("{hours} ч"));
    }
    if mins > 0 && days == 0 {
        parts.push(format!("{mins} мин"));
    }
    if parts.is_empty() {
        return "меньше минуты".to_string();
    }
    parts.join(" ")
}

fn cut(raw: &str, max: usize) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max).collect();
    out.push('…');
    out
}

fn money(minor: i64, currency: &str) -> Option<String> {
    Currency::parse(currency)
        .ok()
        .map(|currency| format::money(Money::new(minor, currency)))
}

fn amount_line(amount: &serde_json::Value) -> Option<String> {
    let minor = amount.get("minor")?.as_i64()?;
    let currency = amount.get("currency")?.as_str()?;
    if currency == "XTR" {
        return Some(format!(
            "{minor} {}",
            format::plural_ru(minor.unsigned_abs(), "звезда", "звезды", "звёзд")
        ));
    }
    money(minor, currency)
}

fn amount_text(amount: Amount) -> String {
    match amount.as_money() {
        Some(value) => format::money_exact(value),
        None => format!(
            "{} {}",
            amount.minor,
            format::plural_ru(amount.minor.unsigned_abs(), "звезда", "звезды", "звёзд")
        ),
    }
}

#[derive(sqlx::FromRow)]
struct WithdrawalRow {
    id: i64,
    client_id: i64,
    amount_minor: i64,
    currency: String,
    method: String,
    method_title: Option<String>,
    details: String,
    bank: Option<String>,
    recipient: Option<String>,
}

fn payout_method(method: &str, title: Option<&str>) -> String {
    sn_modules::catalog::referral::payout_title(method, title)
}

fn summary(kind: AlertKind, rest: usize) -> Alert {
    let n = rest as u64;
    let (text, path) = match kind {
        AlertKind::Support => (
            format!(
                "Ещё {rest} {} с новыми сообщениями",
                format::plural_ru(n, "обращение", "обращения", "обращений")
            ),
            "/admin/support",
        ),
        AlertKind::Orders => (
            format!(
                "Ещё {rest} {} ждут ручной проверки",
                format::plural_ru(n, "заказ", "заказа", "заказов")
            ),
            ORDERS_PATH,
        ),
        AlertKind::Stars => (
            format!(
                "Ещё {rest} {} звёздами на разборе",
                format::plural_ru(n, "оплата", "оплаты", "оплат")
            ),
            STARS_PATH,
        ),
        AlertKind::Refunds => (
            format!(
                "Ещё {rest} {} не завершены",
                format::plural_ru(n, "возврат", "возврата", "возвратов")
            ),
            REFUNDS_PATH,
        ),
        AlertKind::Withdrawals => (
            format!(
                "Ещё {rest} {} на вывод",
                format::plural_ru(n, "заявка", "заявки", "заявок")
            ),
            "/admin/m/referral",
        ),
        AlertKind::Payments => (
            format!(
                "Ещё {rest} {} по платежам",
                format::plural_ru(n, "событие", "события", "событий")
            ),
            "/admin/money",
        ),
        AlertKind::Traffic => (
            format!(
                "Ещё {rest} {} трафика",
                format::plural_ru(n, "превышение", "превышения", "превышений")
            ),
            "/admin/clients/limits",
        ),
        AlertKind::Nodes => (
            format!(
                "Ещё {rest} {}",
                format::plural_ru(n, "нода не отвечает", "ноды не отвечают", "нод не отвечают")
            ),
            NODES_PATH,
        ),
        AlertKind::Clients => (
            format!(
                "Ещё {rest} {}",
                format::plural_ru(n, "новый клиент", "новых клиента", "новых клиентов")
            ),
            "/admin/clients",
        ),
        AlertKind::Sales => (
            format!(
                "Ещё {rest} {}",
                format::plural_ru(n, "оплата", "оплаты", "оплат")
            ),
            "/admin/money",
        ),
        AlertKind::Trials => (
            format!(
                "Ещё {rest} {}",
                format::plural_ru(n, "пробный период", "пробных периода", "пробных периодов")
            ),
            "/admin/clients",
        ),
        AlertKind::Security => (
            format!(
                "Ещё {rest} {} входа по коду",
                format::plural_ru(n, "блокировка", "блокировки", "блокировок")
            ),
            ADMINS_PATH,
        ),
        AlertKind::Sync => (
            format!(
                "Ещё {rest} {} с Remnawave",
                format::plural_ru(n, "синхронизация", "синхронизации", "синхронизаций")
            ),
            crate::remna_transfer::SYNC_PATH,
        ),
        AlertKind::Backups => (
            format!(
                "Ещё {rest} {} с резервными копиями",
                format::plural_ru(n, "событие", "события", "событий")
            ),
            crate::backups::PAGE_PATH,
        ),
        AlertKind::Bot => (
            format!(
                "Ещё {rest} {} с вебхуком бота",
                format::plural_ru(n, "событие", "события", "событий")
            ),
            BOT_PATH,
        ),
        AlertKind::Proxy => (
            format!(
                "Ещё {rest} {} с прокси",
                format::plural_ru(n, "событие", "события", "событий")
            ),
            crate::egress::PAGE_PATH,
        ),
        AlertKind::Captcha => (
            format!(
                "Ещё {rest} {} капчи",
                format::plural_ru(n, "сбой", "сбоя", "сбоев")
            ),
            CAPTCHA_PATH,
        ),
        AlertKind::Domains => (
            format!(
                "Ещё {rest} {} с доменами и сертификатами",
                format::plural_ru(n, "событие", "события", "событий")
            ),
            domain_checks::PAGE_PATH,
        ),
        AlertKind::SupportLate => (
            format!(
                "Ещё {rest} {} без ответа дольше срока",
                format::plural_ru(n, "обращение", "обращения", "обращений")
            ),
            SUPPORT_LATE_PATH,
        ),
        AlertKind::Automations => (
            format!(
                "Ещё {rest} {} правил",
                format::plural_ru(n, "уведомление", "уведомления", "уведомлений")
            ),
            sn_modules::catalog::automations::PAGE_PATH,
        ),
        AlertKind::ServerPayments => (
            format!(
                "Ещё {rest} {} об оплате серверов и балансах",
                format::plural_ru(n, "напоминание", "напоминания", "напоминаний")
            ),
            FINANCE_PATH,
        ),
        AlertKind::Reports => (
            format!(
                "Ещё {rest} {}",
                format::plural_ru(n, "отчёт", "отчёта", "отчётов")
            ),
            "/admin/analytics",
        ),
        AlertKind::Servers => (
            format!(
                "Ещё {rest} {} о серверах",
                format::plural_ru(n, "уведомление", "уведомления", "уведомлений")
            ),
            servers::PAGE_PATH,
        ),
        AlertKind::Torrents => (
            format!(
                "Торренты ещё у {rest} {}",
                format::plural_ru(n, "клиента", "клиентов", "клиентов")
            ),
            sn_modules::catalog::torrents::PAGE_PATH,
        ),
        AlertKind::Antishare => (
            format!(
                "Ещё {rest} {} на шаринг",
                format::plural_ru(n, "подозрение", "подозрения", "подозрений")
            ),
            antishare::PAGE_PATH,
        ),
        AlertKind::Blocks => (
            format!(
                "Устройства из списка блокировок ещё у {rest} {}",
                format::plural_ru(n, "клиента", "клиентов", "клиентов")
            ),
            sn_modules::catalog::blocks::PAGE_PATH,
        ),
        AlertKind::PaymentsDown => (
            format!(
                "Не принимают оплаты ещё {rest} {}",
                format::plural_ru(n, "платёжка", "платёжки", "платёжек")
            ),
            PAYMENTS_PATH,
        ),
        AlertKind::RevenueLow => (
            format!(
                "Ещё {rest} {} о выручке",
                format::plural_ru(n, "уведомление", "уведомления", "уведомлений")
            ),
            revenue_watch::MONEY_PATH,
        ),
        AlertKind::SupportReplies => (
            format!(
                "Поддержка ответила ещё в {rest} {}",
                format::plural_ru(n, "обращении", "обращениях", "обращениях")
            ),
            "/admin/support",
        ),
        AlertKind::Prizes => (
            format!(
                "Ещё {rest} {}",
                format::plural_ru(n, "приз", "приза", "призов")
            ),
            "/admin/clients",
        ),
        AlertKind::Carryover => (
            format!(
                "Ещё {rest} {} на перенос подписки",
                format::plural_ru(n, "заявка", "заявки", "заявок")
            ),
            CARRYOVER_PATH,
        ),
    };
    Alert {
        kind,
        html: text,
        path: path.to_string(),
    }
}

fn journal_summary(rest: usize) -> Alert {
    Alert {
        kind: AlertKind::Security,
        html: format!(
            "Ещё {rest} {} с журналом действий",
            format::plural_ru(rest as u64, "изменение", "изменения", "изменений")
        ),
        path: JOURNAL_PATH.to_string(),
    }
}

fn kept_days(days: Option<u64>) -> String {
    match days {
        Some(days) => format!("{days} {}", format::plural_ru(days, "день", "дня", "дней")),
        None => "всегда".to_string(),
    }
}

fn journal_text(row: &JournalRow) -> String {
    let admin = match (row.email.as_deref(), row.admin_id) {
        (Some(email), _) => escape(email),
        (None, Some(id)) => format!("администратор №{id}"),
        (None, None) => "администратор".to_string(),
    };
    if row.action == RETENTION_AUDIT {
        let days = |side: &str| {
            row.details
                .get(side)
                .and_then(|value| value.get("retention_days"))
                .and_then(serde_json::Value::as_u64)
        };
        return [
            "<b>Изменён срок хранения журнала действий</b>".to_string(),
            format!("Кто: {admin}"),
            format!("Было: {}", kept_days(days("from"))),
            format!("Стало: {}", kept_days(days("to"))),
        ]
        .join("\n");
    }
    let number = |key: &str| row.details.get(key).and_then(serde_json::Value::as_u64);
    let mut lines = vec![
        "<b>Журнал действий очищен</b>".to_string(),
        format!("Кто: {admin}"),
    ];
    if let Some(count) = number("count") {
        lines.push(format!("Удалено записей: {}", format::group_digits(count)));
    }
    lines.push(match number("older_than_days") {
        Some(days) if days > 0 => format!(
            "Какие: старше {days} {}",
            format::plural_ru(days, "дня", "дней", "дней")
        ),
        _ => "Какие: все записи".to_string(),
    });
    let sections = match row.details.get("sections") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(serde_json::Value::as_str)
            .filter_map(Area::parse)
            .map(Area::title)
            .collect::<Vec<_>>()
            .join(", "),
        _ => "все".to_string(),
    };
    lines.push(format!("Разделы: {}", escape(&sections)));
    lines.join("\n")
}

fn charges_summary(rest: usize) -> Alert {
    Alert {
        kind: AlertKind::Orders,
        html: format!(
            "Ещё {rest} {}",
            format::plural_ru(
                rest as u64,
                "списание с карты ждёт ручной проверки",
                "списания с карты ждут ручной проверки",
                "списаний с карты ждут ручной проверки"
            )
        ),
        path: CHARGES_PATH.to_string(),
    }
}

fn captcha_due(failed: DateTime<Utc>, sent: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    let quiet = Duration::hours(CAPTCHA_QUIET_HOURS);
    now - failed < quiet && sent.is_none_or(|at| at > now || now - at >= quiet)
}

fn captcha_text(health: &captcha::Health) -> String {
    let service = escape(health.provider.title());
    let lines = match &health.foreign {
        Some(host) => vec![
            "<b>Капча пройдена на чужом домене</b>".to_string(),
            format!(
                "{service}: домена {} нет в поле «Домены» антибота, ответ не принят",
                escape(host)
            ),
            "Если это ваш домен, добавьте его: иначе клиенты с него проверку не пройдут"
                .to_string(),
        ],
        None => vec![
            "<b>Капча антибота не работает</b>".to_string(),
            format!("{service}: {}", escape(&cut(&health.problem, BODY_MAX))),
            "Пока сервис не отвечает, пробный период и регистрация по почте с капчей не выдаются: клиенты видят просьбу повторить через минуту".to_string(),
        ],
    };
    let mut lines = lines;
    lines.push("О капче пишем не чаще раза в час".to_string());
    lines.join("\n")
}

fn window_text(seconds: i64) -> String {
    if seconds == 86_400 {
        return "сутки".to_string();
    }
    if seconds % 3_600 == 0 {
        let hours = seconds / 3_600;
        return format!(
            "{hours} {}",
            format::plural_ru(hours.unsigned_abs(), "час", "часа", "часов")
        );
    }
    let minutes = (seconds / 60).max(1);
    format!(
        "{minutes} {}",
        format::plural_ru(minutes.unsigned_abs(), "минуту", "минуты", "минут")
    )
}

fn lock_text(row: &LockRow) -> String {
    let admin = match (row.email.as_deref(), row.admin_id) {
        (Some(email), _) => escape(email),
        (None, Some(id)) => format!("администратор №{id}"),
        (None, None) => "администратор".to_string(),
    };
    let mut lines = vec![
        "<b>Вход по коду из приложения закрыт</b>".to_string(),
        format!("Администратор: {admin}"),
    ];
    let failures = row
        .details
        .get("failures")
        .and_then(serde_json::Value::as_u64);
    let window = row
        .details
        .get("window_seconds")
        .and_then(serde_json::Value::as_i64);
    if let (Some(failures), Some(window)) = (failures, window) {
        lines.push(format!(
            "{failures} {} за {}, пароль при этом ввели верно",
            format::plural_ru(failures, "неверный код", "неверных кода", "неверных кодов"),
            window_text(window)
        ));
    }
    if let Some(ip) = row.ip.as_deref().map(str::trim).filter(|ip| !ip.is_empty()) {
        lines.push(format!("Адрес: {}", escape(ip)));
    }
    lines.push(
        "Вход по коду откроется сам. Если коды вводили не вы, пароль знает кто-то ещё: смените его"
            .to_string(),
    );
    lines.join("\n")
}

fn clock_text(at: DateTime<Utc>, offset: FixedOffset, now: DateTime<Utc>) -> String {
    let local = at.with_timezone(&offset);
    if local.date_naive() == now.with_timezone(&offset).date_naive() {
        local.format("%H:%M").to_string()
    } else {
        format!("{} в {}", local.format("%d.%m"), local.format("%H:%M"))
    }
}

pub fn outage_text(span: Duration) -> String {
    let minutes = ((span.num_seconds() + 30) / 60).max(1);
    let n = minutes.unsigned_abs();
    if minutes < 60 {
        return format!(
            "{minutes} {}",
            format::plural_ru(n, "минуту", "минуты", "минут")
        );
    }
    if minutes < 24 * 60 {
        let (hours, rest) = (minutes / 60, minutes % 60);
        return if rest == 0 {
            format!("{hours} ч")
        } else {
            format!("{hours} ч {rest} мин")
        };
    }
    let (days, hours) = (minutes / (24 * 60), minutes % (24 * 60) / 60);
    let day = format::plural_ru(days.unsigned_abs(), "день", "дня", "дней");
    if hours == 0 {
        format!("{days} {day}")
    } else {
        format!("{days} {day} {hours} ч")
    }
}

fn node_alert(notice: &NodeNotice, offset: FixedOffset, now: DateTime<Utc>) -> Alert {
    let lines = match notice {
        NodeNotice::Down {
            name,
            since,
            message,
        } => {
            let mut lines = vec![
                format!("<b>Нода {} не отвечает</b>", escape(name)),
                format!("С {}", clock_text(*since, offset, now)),
            ];
            if let Some(message) = message.as_deref().filter(|m| !m.trim().is_empty()) {
                lines.push(format!("Причина: {}", escape(&cut(message, BODY_MAX))));
            }
            lines
        }
        NodeNotice::Back {
            name,
            down_at,
            back_at,
        } => vec![
            format!("<b>Нода {} снова в сети</b>", escape(name)),
            format!("Лежала {}", outage_text(*back_at - *down_at)),
        ],
    };
    Alert {
        kind: AlertKind::Nodes,
        html: lines.join("\n"),
        path: NODES_PATH.to_string(),
    }
}

fn finance_day(at: DateTime<Utc>, offset: FixedOffset) -> String {
    use chrono::Datelike;
    let day = at.with_timezone(&offset).date_naive();
    format!(
        "{}{}{}",
        day.day(),
        format::NBSP,
        format::MONTHS_RU[day.month0() as usize]
    )
}

fn finance_days(days: i64) -> String {
    format!(
        "{days} {}",
        format::plural_ru(days.unsigned_abs(), "день", "дня", "дней")
    )
}

pub(crate) fn finance_alert(notice: &FinanceNotice, offset: FixedOffset) -> Alert {
    let lines: Vec<String> = match notice {
        FinanceNotice::Due {
            title,
            payee,
            node,
            amount_minor,
            currency,
            due_at,
            days_left,
        } => {
            let what = if *node {
                format!("ноды {}", escape(&cut(title, 80)))
            } else {
                format!("«{}»", escape(&cut(title, 80)))
            };
            let head = match *days_left {
                0 => format!("<b>Сегодня оплата {what}</b>"),
                d if d > 0 => format!("<b>Через {} оплата {what}</b>", finance_days(d)),
                _ => format!("<b>Просрочена оплата {what}</b>"),
            };
            let due = finance_day(*due_at, offset);
            [
                Some(head),
                payee
                    .as_deref()
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| format!("Кому: {}", escape(&cut(p, 80)))),
                amount_minor
                    .map(|a| format!("Сумма: {}", server_finance::amount_text(a, currency))),
                Some(if *days_left < 0 {
                    format!("Срок был {due} — {} назад", finance_days(-days_left))
                } else {
                    format!("Срок: {due}")
                }),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        FinanceNotice::LowBalance {
            provider,
            balance_minor,
            currency,
            threshold_minor,
            hours_left,
        } => [
            Some(format!(
                "<b>Мало денег на счёте {}</b>",
                escape(&cut(provider, 80))
            )),
            Some(format!(
                "На счёте {} — меньше порога {}",
                server_finance::amount_text(*balance_minor, currency),
                server_finance::amount_text(*threshold_minor, currency)
            )),
            hours_left.map(|hours| match hours {
                h if h < 1 => "Хватит меньше чем на час".to_string(),
                h if h < 48 => format!(
                    "Хватит примерно на {h} {}",
                    format::plural_ru(h.unsigned_abs(), "час", "часа", "часов")
                ),
                h => format!("Хватит примерно на {}", finance_days(h / 24)),
            }),
        ]
        .into_iter()
        .flatten()
        .collect(),
    };
    Alert {
        kind: AlertKind::ServerPayments,
        html: lines.join("\n"),
        path: FINANCE_PATH.to_string(),
    }
}

fn packets_text(value: f64) -> String {
    let tenths = |value: f64| {
        let text = format!("{value:.1}");
        text.strip_suffix(".0").unwrap_or(&text).replace('.', ",")
    };
    match value {
        v if v >= 999_950.0 => format!("{} млн", tenths(v / 1_000_000.0)),
        v if v >= 9_950.0 => format!("{:.0} тыс.", v / 1000.0),
        v if v >= 999.5 => format!("{} тыс.", tenths(v / 1000.0)),
        v => format!("{v:.0}"),
    }
}

fn sign_text(sign: servers::Sign) -> &'static str {
    use servers::Sign;
    match sign {
        Sign::Cookies => "сервер отбивает поддельные подключения (SYN cookies)",
        Sign::Queue => "очередь подключений переполнена",
        Sign::Drops => "сетевая карта теряет пакеты",
        Sign::Conntrack => "таблица соединений почти заполнена",
    }
}

fn sharing_measure(
    step: antishare::Step,
    until: Option<DateTime<Utc>>,
    offset: FixedOffset,
) -> String {
    match (step, until) {
        (antishare::Step::Warn, _) => "Панель предупредила клиента".to_string(),
        (antishare::Step::Drop, _) => "Панель сбросила подключения".to_string(),
        (antishare::Step::Suspend, Some(until)) => {
            let until = sn_modules::catalog::limits::until_text(until, offset);
            format!("Панель выключила подписку до {until}")
        }
        (antishare::Step::Suspend, None) => "Панель выключила подписку".to_string(),
    }
}

fn server_alert(notice: &ServerNotice, offset: FixedOffset, now: DateTime<Utc>) -> Alert {
    use servers::{Kind, Notice};
    let name = escape(&cut(&notice.name, 80));
    let share = notice.value.map(|v| format!("{v:.0}{}%", format::NBSP));
    let taken = |what: &str| share.as_ref().map(|share| format!("{what} {share}"));
    let ended = notice.ended_at.unwrap_or(now);
    let lasted = |what: &str| format!("{what} {}", outage_text(ended - notice.since));
    let since = format!("С {}", clock_text(notice.since, offset, now));
    let lines: Vec<String> = match (notice.notice, notice.kind) {
        (Notice::Opened, Kind::Lost) => vec![
            format!("<b>Сервер {name} не на связи</b>"),
            format!(
                "Последние данные пришли в {}",
                clock_text(notice.since, offset, now)
            ),
        ],
        (Notice::Opened, Kind::Attack) => {
            let mut lines = vec![format!("<b>Сервер {name} под атакой</b>")];
            if let Some(value) = notice.value {
                lines.push(match notice.usual {
                    Some(usual) => format!(
                        "{} пакетов в секунду, обычно до {}",
                        packets_text(value),
                        packets_text(usual)
                    ),
                    None => format!("{} пакетов в секунду", packets_text(value)),
                });
            }
            let signs: Vec<&str> = notice.signs.iter().map(|s| sign_text(*s)).collect();
            if !signs.is_empty() {
                lines.push(format!("Признаки: {}", signs.join(", ")));
            }
            lines.push(since);
            lines
        }
        (Notice::Opened, Kind::Cpu) => [
            Some(format!("<b>Сервер {name} перегружен</b>")),
            taken("Процессор занят на"),
            Some(since),
        ]
        .into_iter()
        .flatten()
        .collect(),
        (Notice::Opened, Kind::Steal) => [
            Some(format!("<b>Серверу {name} не хватает процессора</b>")),
            taken("Хостер забирает у него"),
            Some(since),
        ]
        .into_iter()
        .flatten()
        .collect(),
        (Notice::Opened, Kind::Memory) => [
            Some(format!("<b>На сервере {name} кончается память</b>")),
            taken("Занято"),
            Some(since),
        ]
        .into_iter()
        .flatten()
        .collect(),
        (Notice::Opened, Kind::Disk) => [
            Some(format!("<b>На сервере {name} кончается место на диске</b>")),
            taken("Занято"),
        ]
        .into_iter()
        .flatten()
        .collect(),
        (Notice::Closed, Kind::Lost) => vec![
            format!("<b>Сервер {name} снова на связи</b>"),
            lasted("Данных не было"),
        ],
        (Notice::Closed, Kind::Attack) => vec![
            format!("<b>Атака на сервер {name} закончилась</b>"),
            lasted("Длилась"),
        ],
        (Notice::Closed, Kind::Cpu) => vec![
            format!("<b>Сервер {name} больше не перегружен</b>"),
            lasted("Процессор был занят"),
        ],
        (Notice::Closed, Kind::Steal) => vec![
            format!("<b>Серверу {name} снова хватает процессора</b>"),
            lasted("Не хватало"),
        ],
        (Notice::Closed, Kind::Memory) => {
            vec![format!("<b>На сервере {name} снова хватает памяти</b>")]
        }
        (Notice::Closed, Kind::Disk) => {
            vec![format!(
                "<b>На сервере {name} снова хватает места на диске</b>"
            )]
        }
    };
    Alert {
        kind: AlertKind::Servers,
        html: lines.join("\n"),
        path: format!("{}?server={}", servers::PAGE_PATH, notice.server_id),
    }
}

fn reach_alert(notice: &ReachNotice, offset: FixedOffset, now: DateTime<Utc>) -> Alert {
    let reason = |problem: &Option<String>| {
        problem
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(|p| format!("Причина: {}", escape(&cut(p, BODY_MAX))))
    };
    let lines: Vec<String> = match notice {
        ReachNotice::Blocked {
            name,
            since,
            problem,
        } => [
            Some(format!("<b>Нода {} недоступна из РФ</b>", escape(name))),
            Some(format!("С {}", clock_text(*since, offset, now))),
            reason(problem),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ReachNotice::Opened {
            name,
            blocked_at,
            opened_at,
        } => vec![
            format!("<b>Нода {} снова доступна из РФ</b>", escape(name)),
            format!("Была недоступна {}", outage_text(*opened_at - *blocked_at)),
        ],
        ReachNotice::Stalled { since, problem } => [
            Some("<b>Проверка нод из РФ не идёт</b>".to_string()),
            Some(format!("С {}", clock_text(*since, offset, now))),
            reason(problem),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ReachNotice::Resumed { since, resumed_at } => vec![
            "<b>Проверка нод из РФ снова идёт</b>".to_string(),
            format!("Не шла {}", outage_text(*resumed_at - *since)),
        ],
    };
    Alert {
        kind: AlertKind::Nodes,
        html: lines.join("\n"),
        path: REACH_PATH.to_string(),
    }
}

fn days_text(left: Duration) -> String {
    if left < Duration::days(1) {
        return "меньше чем через сутки".to_string();
    }
    let days = left.num_days();
    format!(
        "через {days} {}",
        format::plural_ru(days.unsigned_abs(), "день", "дня", "дней")
    )
}

fn date_text(at: DateTime<Utc>, offset: FixedOffset) -> String {
    at.with_timezone(&offset).format("%d.%m.%Y").to_string()
}

fn place_text(sources: &[domain_checks::Source]) -> Option<String> {
    use sn_modules::DomainOrigin;
    let mut places: Vec<String> = Vec::new();
    for source in sources {
        let place = match (source.origin, source.detail.as_deref()) {
            (DomainOrigin::Panel, _) => "панель, сайт и кабинет".to_string(),
            (DomainOrigin::Alias, _) => "дополнительный домен сайта".to_string(),
            (DomainOrigin::Subscription, Some(detail)) => detail.to_string(),
            (DomainOrigin::Subscription, None) => "подписка".to_string(),
            (DomainOrigin::Remnawave, _) => "панель Remnawave".to_string(),
            (DomainOrigin::Host, Some(detail)) => format!("хост «{detail}»"),
            (DomainOrigin::Host, None) => "хост Remnawave".to_string(),
        };
        if !places.contains(&place) {
            places.push(place);
        }
    }
    match places.len() {
        0 => None,
        1..=3 => Some(places.join(", ")),
        n => Some(format!("{} и ещё {}", places[..3].join(", "), n - 3)),
    }
}

fn domain_alert(notice: &DomainNotice, offset: FixedOffset, now: DateTime<Utc>) -> Alert {
    use domain_checks::{Notice, State};
    let name = escape(&notice.name);
    let certificate = notice.kind == NoticeKind::Certificate;
    let until = notice.until.map(|at| date_text(at, offset));
    let title = match (certificate, notice.notice, notice.state) {
        (true, Notice::Fixed, _) => format!("<b>Сертификат {name} снова в порядке</b>"),
        (false, Notice::Fixed, _) => format!("<b>Домен {name} продлён</b>"),
        (true, _, State::Expired) => format!("<b>Сертификат {name} истёк</b>"),
        (false, _, State::Expired) => format!("<b>Регистрация домена {name} истекла</b>"),
        (true, _, State::Invalid) => format!("<b>Сертификат {name} не проходит проверку</b>"),
        (true, _, _) => format!(
            "<b>Сертификат {name} закончится {}</b>",
            notice
                .until
                .map_or_else(|| "скоро".to_string(), |at| days_text(at - now))
        ),
        (false, _, _) => format!(
            "<b>Регистрация домена {name} закончится {}</b>",
            notice
                .until
                .map_or_else(|| "скоро".to_string(), |at| days_text(at - now))
        ),
    };
    let mut lines = vec![title];
    if let Some(until) = until {
        lines.push(match (certificate, notice.state) {
            (true, State::Expired) => format!("Истёк {until}"),
            (false, State::Expired) => format!("Истекла {until}"),
            (true, _) => format!("Действует до {until}"),
            (false, _) => format!("Оплачен до {until}"),
        });
    }
    if notice.notice != Notice::Fixed
        && let Some(problem) = notice.problem.as_deref().filter(|p| !p.trim().is_empty())
    {
        lines.push(format!("Причина: {}", escape(&cut(problem, BODY_MAX))));
    }
    if let Some(by) = notice.by.as_deref().filter(|b| !b.trim().is_empty()) {
        let label = if certificate {
            "Выдан"
        } else {
            "Регистратор"
        };
        lines.push(format!("{label}: {}", escape(&cut(by, BODY_MAX))));
    }
    if let Some(target) = notice.target.as_deref() {
        lines.push(format!("Адрес: {}", escape(target)));
    }
    if let Some(place) = place_text(&notice.sources) {
        lines.push(format!(
            "Где используется: {}",
            escape(&cut(&place, BODY_MAX))
        ));
    }
    Alert {
        kind: AlertKind::Domains,
        html: lines.join("\n"),
        path: domain_checks::PAGE_PATH.to_string(),
    }
}

struct ClientFace {
    label: String,
    telegram: Option<String>,
}

fn telegram_link(id: &str, username: Option<&str>) -> Option<String> {
    match username.filter(|name| username_valid(name)) {
        Some(name) => Some(format!("https://t.me/{name}")),
        None => id
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .map(|id| format!("tg://user?id={id}")),
    }
}

async fn client_label(db: &mut impl Db, client_id: i64) -> String {
    client_face(db, client_id).await.label
}

async fn client_face(db: &mut impl Db, client_id: i64) -> ClientFace {
    let nameless = |telegram: Option<String>| ClientFace {
        label: format!("клиент №{client_id}"),
        telegram,
    };
    let Ok(identities) = db.clients().identities(ClientId(client_id)).await else {
        return nameless(None);
    };
    if let Some(telegram) = identities.iter().find(|i| i.kind == IdentityKind::Telegram) {
        let field = |key: &str| {
            telegram
                .meta
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let name = [field("first_name"), field("last_name")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let username = field("username");
        let link = telegram_link(&telegram.value, username.as_deref());
        let label = match (name.is_empty(), username) {
            (false, Some(user)) => format!("{name} (@{user})"),
            (false, None) => name,
            (true, Some(user)) => format!("@{user}"),
            (true, None) => return nameless(link),
        };
        return ClientFace {
            label,
            telegram: link,
        };
    }
    let email = match sn_domain::client::shown_email(&identities) {
        Some(email) => Some(email.to_string()),
        None => db
            .guest_purchases()
            .email(ClientId(client_id))
            .await
            .ok()
            .flatten(),
    };
    match email {
        Some(label) => ClientFace {
            label,
            telegram: None,
        },
        None => nameless(None),
    }
}

impl<'a> AlertsOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        AlertsOps { services }
    }

    pub async fn config(&self) -> ServiceResult<AlertsConfig> {
        let mut conn = self.services.store().conn().await?;
        let mut config = conn
            .settings()
            .get_as::<AlertsConfig>(SETTING_KEY)
            .await?
            .unwrap_or_default();
        config.read_apart(conn.settings().get(APART_KEY).await?);
        Ok(config)
    }

    async fn save(&self, config: &AlertsConfig, by: Option<AdminId>) -> ServiceResult<()> {
        let mut tx = self.services.store().begin().await?;
        tx.settings().set_as(SETTING_KEY, config, by).await?;
        if let Some(apart) = config.apart_value() {
            tx.settings().set(APART_KEY, &apart, by).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn state(&self, key: &str) -> ServiceResult<Option<serde_json::Value>> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn.bot_state().get(key).await?.filter(|v| !v.is_null()))
    }

    async fn put_state(&self, key: &str, value: &serde_json::Value) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        conn.bot_state().set(key, value).await?;
        Ok(())
    }

    async fn bot_username(&self) -> ServiceResult<Option<String>> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn
            .settings()
            .get_as::<String>(keys::BOT_USERNAME)
            .await?
            .map(|name| name.trim().trim_start_matches('@').to_string())
            .filter(|name| !name.is_empty()))
    }

    pub fn kinds(&self) -> Vec<AlertKind> {
        let limits = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Limits);
        let proxy = self.services.egress().plan().active();
        let captcha = self.captcha_on();
        let trials = self.services.settings().trial.enabled;
        let queue = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::SupportQueue);
        let automations = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Automations);
        let finance = self.finance_on();
        let reports = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::AlertChannels);
        let antishare = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Antishare);
        let carryover = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Carryover);
        AlertKind::ALL
            .into_iter()
            .filter(|kind| limits || *kind != AlertKind::Traffic)
            .filter(|kind| proxy || *kind != AlertKind::Proxy)
            .filter(|kind| captcha || *kind != AlertKind::Captcha)
            .filter(|kind| trials || *kind != AlertKind::Trials)
            .filter(|kind| self.domains_on() || *kind != AlertKind::Domains)
            .filter(|kind| queue || *kind != AlertKind::SupportLate)
            .filter(|kind| automations || *kind != AlertKind::Automations)
            .filter(|kind| finance || *kind != AlertKind::ServerPayments)
            .filter(|kind| reports || *kind != AlertKind::Reports)
            .filter(|kind| self.servers_on() || *kind != AlertKind::Servers)
            .filter(|kind| self.torrents_on() || *kind != AlertKind::Torrents)
            .filter(|kind| antishare || *kind != AlertKind::Antishare)
            .filter(|kind| self.blocks_on() || *kind != AlertKind::Blocks)
            .filter(|kind| carryover || *kind != AlertKind::Carryover)
            .collect()
    }

    pub async fn view(&self) -> ServiceResult<AlertsView> {
        let config = self.config().await?;
        let kinds = self
            .kinds()
            .iter()
            .map(|kind| {
                let route = config.route(*kind);
                KindView {
                    kind: *kind,
                    title: kind.title_ru(),
                    default_topic: kind.topic_ru(),
                    on: route.on,
                    topic: route.topic,
                }
            })
            .collect();
        Ok(AlertsView {
            chat_id: config.chat_id,
            title: config.title.clone(),
            forum: config.forum,
            topics_problem: match config.forum {
                true => self.topics_problem().await?,
                false => None,
            },
            topics_pending: match config.chat_id {
                Some(_) => self.topics_pending().await?,
                None => None,
            },
            bot_username: self.bot_username().await?,
            kinds,
            test_pending: self.state(TEST_KEY).await?.is_some(),
            revenue_below: self.revenue_below().await?,
        })
    }

    pub async fn update(&self, update: &AlertsUpdate, admin: AdminId) -> ServiceResult<AlertsView> {
        let before = self.config().await?;
        let mut config = before.clone();
        for input in &update.routes {
            let topic = input
                .topic
                .as_deref()
                .map(clean_topic)
                .filter(|t| !t.is_empty());
            config.set_route(
                input.kind,
                AlertRoute {
                    on: input.on,
                    topic,
                },
            );
        }
        self.save(&config, Some(admin)).await?;
        self.move_topics(&before.topic_renames(&config)).await?;
        self.view().await
    }

    pub async fn switch(&self, kind: AlertKind) -> ServiceResult<sn_modules::AlertSwitch> {
        let config = self.config().await?;
        Ok(sn_modules::AlertSwitch {
            on: config.route(kind).on,
            ready: config.chat_id.is_some(),
        })
    }

    pub async fn set_switch(&self, kind: AlertKind, on: bool, admin: AdminId) -> ServiceResult<()> {
        let mut config = self.config().await?;
        let route = config.route(kind);
        if route.on == on {
            return Ok(());
        }
        config.set_route(
            kind,
            AlertRoute {
                on,
                topic: route.topic,
            },
        );
        self.save(&config, Some(admin)).await
    }

    async fn move_topics(&self, renames: &[(String, String)]) -> ServiceResult<()> {
        if renames.is_empty() {
            return Ok(());
        }
        let mut topics = self.topics().await?;
        let mut icons = self.topic_icons().await?;
        let mut shown = self.topic_renames().await?;
        let mut moved = false;
        for (old, new) in renames {
            if topics.contains_key(new) {
                continue;
            }
            let Some(thread) = topics.remove(old) else {
                continue;
            };
            topics.insert(new.clone(), thread);
            if let Some(icon) = icons.remove(old) {
                icons.insert(new.clone(), icon);
            }
            let title = shown.remove(old).unwrap_or_else(|| old.clone());
            if title != *new {
                shown.insert(new.clone(), title);
            }
            moved = true;
        }
        if !moved {
            return Ok(());
        }
        self.put_state(TOPICS_KEY, &serde_json::json!(topics))
            .await?;
        self.put_state(TOPIC_ICONS_KEY, &serde_json::json!(icons))
            .await?;
        self.put_state(TOPIC_RENAMES_KEY, &serde_json::json!(shown))
            .await
    }

    pub async fn topic_renames(&self) -> ServiceResult<BTreeMap<String, String>> {
        Ok(self
            .state(TOPIC_RENAMES_KEY)
            .await?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default())
    }

    pub async fn renamed(&self, name: &str) -> ServiceResult<()> {
        let mut shown = self.topic_renames().await?;
        if shown.remove(name).is_some() {
            self.put_state(TOPIC_RENAMES_KEY, &serde_json::json!(shown))
                .await?;
        }
        Ok(())
    }

    pub async fn link(&self) -> ServiceResult<AlertLink> {
        let Some(username) = self.bot_username().await? else {
            return Err(ServiceError::rejected(
                "alerts.no_bot",
                "Сначала подключите бота в разделе «Настройки → Бот»",
            ));
        };
        let mut raw = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut raw);
        let code = hex::encode(raw);
        let expires_at = self.services.now() + Duration::minutes(LINK_TTL_MINUTES);
        let pending = PendingLink {
            hash: hex::encode(token_hash(&code)),
            expires_at,
        };
        self.put_state(
            LINK_KEY,
            &serde_json::to_value(&pending).map_err(|e| ServiceError::Internal(e.to_string()))?,
        )
        .await?;
        Ok(AlertLink {
            link: format!(
                "https://t.me/{username}?startgroup={START_PREFIX}{code}&admin={TOPIC_RIGHT}"
            ),
            expires_at,
        })
    }

    pub async fn unlink(&self, admin: AdminId) -> ServiceResult<AlertsView> {
        let mut config = self.config().await?;
        let from = config.chat_id.take();
        config.title = None;
        config.forum = false;
        self.save(&config, Some(admin)).await?;
        self.switch_topics(from, None).await?;
        self.put_state(LINK_KEY, &serde_json::Value::Null).await?;
        self.view().await
    }

    pub async fn bind_group(
        &self,
        code: &str,
        chat_id: i64,
        title: Option<String>,
        forum: bool,
    ) -> ServiceResult<bool> {
        let Some(raw) = self.state(LINK_KEY).await? else {
            return Ok(false);
        };
        let Ok(pending) = serde_json::from_value::<PendingLink>(raw) else {
            return Ok(false);
        };
        let given = hex::encode(token_hash(code.trim()));
        if pending.expires_at <= self.services.now() || pending.hash != given {
            return Ok(false);
        }
        let mut config = self.config().await?;
        self.switch_topics(config.chat_id, Some(chat_id)).await?;
        config.chat_id = Some(chat_id);
        config.title = title;
        config.forum = forum;
        self.save(&config, None).await?;
        self.put_state(LINK_KEY, &serde_json::Value::Null).await?;
        Ok(true)
    }

    pub async fn refresh_chat(
        &self,
        chat_id: i64,
        title: Option<String>,
        forum: bool,
    ) -> ServiceResult<()> {
        let mut config = self.config().await?;
        if config.chat_id != Some(chat_id) || (config.title == title && config.forum == forum) {
            return Ok(());
        }
        config.title = title;
        config.forum = forum;
        self.save(&config, None).await
    }

    pub async fn adopt_chat(
        &self,
        chat_id: i64,
        title: Option<String>,
        forum: bool,
    ) -> ServiceResult<()> {
        let mut config = self.config().await?;
        self.switch_topics(config.chat_id, Some(chat_id)).await?;
        config.chat_id = Some(chat_id);
        config.title = title;
        config.forum = forum;
        self.save(&config, None).await
    }

    pub async fn drop_chat(&self, chat_id: i64) -> ServiceResult<()> {
        let mut config = self.config().await?;
        if config.chat_id != Some(chat_id) {
            return Ok(());
        }
        config.chat_id = None;
        config.title = None;
        config.forum = false;
        self.save(&config, None).await?;
        self.switch_topics(Some(chat_id), None).await
    }

    async fn switch_topics(&self, from: Option<i64>, to: Option<i64>) -> ServiceResult<()> {
        if from == to {
            return self.topics_fine().await;
        }
        let kept: Option<KeptTopics> = self
            .state(TOPICS_KEPT_KEY)
            .await?
            .and_then(|v| serde_json::from_value(v).ok());
        let (back, rest) = match kept {
            Some(kept) if Some(kept.chat_id) == to => (Some(kept), None),
            other => (None, other),
        };
        let leaving = match from {
            Some(chat_id) => {
                let topics = self.topics().await?;
                match topics.is_empty() {
                    true => None,
                    false => Some(KeptTopics {
                        chat_id,
                        topics,
                        icons: self.topic_icons().await?,
                        renames: self.topic_renames().await?,
                    }),
                }
            }
            None => None,
        };
        let stash = leaving.or(rest);
        self.put_state(
            TOPICS_KEPT_KEY,
            &serde_json::to_value(&stash).map_err(|e| ServiceError::Internal(e.to_string()))?,
        )
        .await?;
        let (topics, icons, renames) = back
            .map(|b| (b.topics, b.icons, b.renames))
            .unwrap_or_default();
        self.put_state(TOPICS_KEY, &serde_json::json!(topics))
            .await?;
        self.put_state(TOPIC_ICONS_KEY, &serde_json::json!(icons))
            .await?;
        self.put_state(TOPIC_RENAMES_KEY, &serde_json::json!(renames))
            .await?;
        self.put_state(TOPIC_QUEUE_KEY, &serde_json::Value::Null)
            .await?;
        self.topics_fine().await
    }

    pub async fn topics(&self) -> ServiceResult<TopicMap> {
        Ok(self
            .state(TOPICS_KEY)
            .await?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default())
    }

    pub async fn remember_topic(&self, name: &str, thread_id: i64) -> ServiceResult<()> {
        let mut topics = self.topics().await?;
        topics.insert(name.to_string(), thread_id);
        self.put_state(TOPICS_KEY, &serde_json::json!(topics))
            .await?;
        self.topics_fine().await
    }

    pub async fn topics_problem(&self) -> ServiceResult<Option<TopicsProblem>> {
        Ok(self
            .state(TOPICS_PROBLEM_KEY)
            .await?
            .and_then(|v| serde_json::from_value::<TopicsProblem>(v).ok())
            .filter(|problem| !problem.flood()))
    }

    pub async fn topics_refused(&self, description: &str) -> ServiceResult<()> {
        self.keep_problem(TopicsProblem::of(description)).await
    }

    pub async fn topic_closed(&self, name: &str, description: &str) -> ServiceResult<()> {
        self.keep_problem(TopicsProblem::closed(name, description))
            .await
    }

    async fn keep_problem(&self, problem: TopicsProblem) -> ServiceResult<()> {
        if problem.flood() || self.topics_problem().await?.as_ref() == Some(&problem) {
            return Ok(());
        }
        self.put_state(TOPICS_PROBLEM_KEY, &serde_json::json!(problem))
            .await
    }

    pub async fn topic_open(&self, name: &str) -> ServiceResult<()> {
        let closed = self
            .topics_problem()
            .await?
            .is_some_and(|problem| problem.closed.as_deref() == Some(name));
        if closed {
            self.put_state(TOPICS_PROBLEM_KEY, &serde_json::Value::Null)
                .await?;
        }
        Ok(())
    }

    pub async fn topic_queue(&self) -> ServiceResult<TopicQueue> {
        Ok(self
            .state(TOPIC_QUEUE_KEY)
            .await?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default())
    }

    pub async fn keep_topic_jobs(
        &self,
        jobs: &[Option<String>],
        refused: bool,
    ) -> ServiceResult<()> {
        let mut queue = self.topic_queue().await?;
        queue.jobs = jobs.to_vec();
        queue.refused = refused;
        self.keep_topic_queue(queue).await
    }

    async fn keep_topic_queue(&self, mut queue: TopicQueue) -> ServiceResult<()> {
        let now = self.services.now();
        queue.wait_until = queue.wait_until.filter(|until| *until > now);
        if queue.jobs.is_empty() {
            queue.refused = false;
        }
        let value = match queue == TopicQueue::default() {
            true => serde_json::Value::Null,
            false => {
                serde_json::to_value(&queue).map_err(|e| ServiceError::Internal(e.to_string()))?
            }
        };
        self.put_state(TOPIC_QUEUE_KEY, &value).await
    }

    pub async fn queue_checks(&self, jobs: Vec<Option<String>>) -> ServiceResult<()> {
        let mut queue = self.topic_queue().await?;
        for job in jobs {
            if !queue.jobs.contains(&job) {
                queue.jobs.push(job);
            }
        }
        queue.jobs.sort_by_key(Option::is_none);
        self.keep_topic_queue(queue).await
    }

    pub async fn topics_wait(&self, retry_after: u64) -> ServiceResult<()> {
        let mut queue = self.topic_queue().await?;
        let seconds = i64::try_from(retry_after.clamp(1, TOPIC_WAIT_MAX_SECONDS)).unwrap_or(1);
        let until = self.services.now() + Duration::seconds(seconds + 1);
        if queue.wait_until.is_some_and(|current| current >= until) {
            return Ok(());
        }
        queue.wait_until = Some(until);
        self.keep_topic_queue(queue).await
    }

    pub async fn topic_wait_left(&self) -> ServiceResult<Option<Duration>> {
        let now = self.services.now();
        Ok(self
            .topic_queue()
            .await?
            .wait_until
            .filter(|until| *until > now)
            .map(|until| until - now))
    }

    async fn topics_pending(&self) -> ServiceResult<Option<TopicsPending>> {
        let queue = self.topic_queue().await?;
        let now = self.services.now();
        let wait_secs = queue
            .wait_until
            .filter(|until| *until > now)
            .map(|until| (until - now).num_seconds().max(1));
        if queue.jobs.is_empty() && wait_secs.is_none() {
            return Ok(None);
        }
        let known = self.topics().await?;
        let topics = queue
            .jobs
            .iter()
            .flatten()
            .filter(|name| !known.contains_key(*name))
            .count();
        Ok(Some(TopicsPending {
            topics,
            checks: queue.jobs.len(),
            wait_secs,
        }))
    }

    pub async fn topic_icons(&self) -> ServiceResult<BTreeMap<String, String>> {
        Ok(self
            .state(TOPIC_ICONS_KEY)
            .await?
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default())
    }

    pub async fn remember_icon(&self, name: &str, icon: &str) -> ServiceResult<()> {
        let mut icons = self.topic_icons().await?;
        if icons.get(name).map(String::as_str) == Some(icon) {
            return Ok(());
        }
        icons.insert(name.to_string(), icon.to_string());
        self.put_state(TOPIC_ICONS_KEY, &serde_json::json!(icons))
            .await
    }

    async fn topics_fine(&self) -> ServiceResult<()> {
        if self.state(TOPICS_PROBLEM_KEY).await?.is_some() {
            self.put_state(TOPICS_PROBLEM_KEY, &serde_json::Value::Null)
                .await?;
        }
        Ok(())
    }

    pub async fn forget_topic(&self, name: &str) -> ServiceResult<()> {
        let mut topics = self.topics().await?;
        if topics.remove(name).is_some() {
            self.put_state(TOPICS_KEY, &serde_json::json!(topics))
                .await?;
        }
        let mut icons = self.topic_icons().await?;
        if icons.remove(name).is_some() {
            self.put_state(TOPIC_ICONS_KEY, &serde_json::json!(icons))
                .await?;
        }
        self.renamed(name).await
    }

    pub async fn request_test(&self) -> ServiceResult<()> {
        if self.config().await?.chat_id.is_none() {
            return Err(ServiceError::rejected(
                "alerts.no_group",
                "Сначала подключите группу для уведомлений",
            ));
        }
        self.put_state(TEST_KEY, &serde_json::json!(self.services.now()))
            .await
    }

    pub async fn take_test(&self) -> ServiceResult<bool> {
        if self.state(TEST_KEY).await?.is_none() {
            return Ok(false);
        }
        self.put_state(TEST_KEY, &serde_json::Value::Null).await?;
        Ok(true)
    }

    async fn gather(&self, config: AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let mut out = self.support(&config).await?;
        out.extend(self.ai_handoffs(&config).await?);
        out.extend(self.payments(&config).await?);
        for kind in [
            AlertKind::Orders,
            AlertKind::Stars,
            AlertKind::Refunds,
            AlertKind::Withdrawals,
            AlertKind::Carryover,
            AlertKind::Security,
            AlertKind::Sync,
        ] {
            out.extend(self.watched(kind, &config).await?);
        }
        out.extend(self.journal(&config).await?);
        out.extend(self.charges(&config).await?);
        out.extend(self.auto_refunds(&config).await?);
        out.extend(self.promo_overuse(&config).await?);
        out.extend(self.traffic(&config).await?);
        out.extend(self.node_quotas(&config).await?);
        out.extend(self.nodes(&config).await?);
        out.extend(self.new_clients(&config).await?);
        out.extend(self.new_sales(&config).await?);
        out.extend(self.new_trials(&config).await?);
        out.extend(self.backups(&config).await?);
        out.extend(self.bot_webhook(&config).await?);
        out.extend(self.proxy(&config).await?);
        out.extend(self.captcha(&config).await?);
        out.extend(self.domains(&config).await?);
        out.extend(self.support_late(&config).await?);
        out.extend(self.automations(&config).await?);
        out.extend(self.server_finance(&config).await?);
        out.extend(self.servers(&config).await?);
        out.extend(self.torrents(&config).await?);
        out.extend(self.antishare(&config).await?);
        out.extend(self.blocked_devices(&config).await?);
        out.extend(self.payments_down(&config).await?);
        out.extend(self.revenue_low(&config).await?);
        match self.managers(&config).await {
            Ok(alerts) => out.extend(alerts),
            Err(err) => {
                tracing::warn!(error = %err, "ответы поддержки и призы не собраны");
            }
        }
        Ok(out)
    }

    fn torrents_on(&self) -> bool {
        self.services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Torrents)
    }

    async fn torrents(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        use sn_modules::catalog::torrents;
        if !self.torrents_on() {
            return Ok(Vec::new());
        }
        let cursor = self.state(TORRENTS_CURSOR).await?.and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest = torrents::store::newest(&mut conn).await?;
        if cursor.is_some_and(|cursor| newest <= cursor) {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        if let Some(cursor) = cursor
            && config.route(AlertKind::Torrents).on
        {
            let found =
                torrents::store::newcomers(&mut conn, cursor, newest, self.services.now()).await?;
            for row in found.iter().take(PER_KIND) {
                out.push(Alert {
                    kind: AlertKind::Torrents,
                    html: [
                        "<b>Торренты у клиента</b>".to_string(),
                        format!(
                            "Клиент: {}",
                            escape(&client_label(&mut conn, row.client_id).await)
                        ),
                        format!("Нода: {}", escape(&cut(&row.node_name, REASON_MAX))),
                        format!("Отчётов за 7 дней: {}", row.week),
                    ]
                    .join("\n"),
                    path: torrents::PAGE_PATH.to_string(),
                });
            }
            if found.len() > PER_KIND {
                out.push(summary(AlertKind::Torrents, found.len() - PER_KIND));
            }
        }
        drop(conn);
        self.put_state(TORRENTS_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    fn blocks_on(&self) -> bool {
        self.services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Blocks)
    }

    async fn blocked_devices(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        use sn_modules::catalog::blocks;
        if !self.blocks_on() {
            return Ok(Vec::new());
        }
        let now = self.services.now();
        let mut conn = self.services.store().conn().await?;
        let found =
            blocks::store::take_notices(&mut conn, now, now - Duration::hours(blocks::ALERT_HOURS))
                .await?;
        let mut out = Vec::new();
        if found.is_empty() || !config.route(AlertKind::Blocks).on {
            return Ok(out);
        }
        for notice in found.iter().take(PER_KIND) {
            let mut lines = vec![
                "<b>Устройство из списка блокировок</b>".to_string(),
                format!(
                    "Клиент: {}",
                    escape(&client_label(&mut conn, notice.client_id).await)
                ),
            ];
            if !notice.title.is_empty() {
                lines.push(format!(
                    "Устройство: {}",
                    escape(&cut(&notice.title, REASON_MAX))
                ));
            }
            lines.push(escape(&cut(&blocks::outcome_text(notice), REASON_MAX)));
            out.push(Alert {
                kind: AlertKind::Blocks,
                html: lines.join("\n"),
                path: blocks::PAGE_PATH.to_string(),
            });
        }
        if found.len() > PER_KIND {
            out.push(summary(AlertKind::Blocks, found.len() - PER_KIND));
        }
        Ok(out)
    }

    fn domains_on(&self) -> bool {
        self.services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Domains)
    }

    async fn domains(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        if !self.domains_on() {
            return Ok(Vec::new());
        }
        let send = config.route(AlertKind::Domains).on;
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let notices = domain_checks::take_notices(&mut tx, send, now).await?;
        tx.commit().await?;
        let offset = self.services.settings().remna_offset();
        let mut out: Vec<Alert> = notices
            .iter()
            .take(PER_KIND)
            .map(|notice| domain_alert(notice, offset, now))
            .collect();
        if notices.len() > PER_KIND {
            out.push(summary(AlertKind::Domains, notices.len() - PER_KIND));
        }
        Ok(out)
    }

    async fn support_late(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let modules = self.services.modules();
        if !modules.is_enabled(sn_domain::module::ModuleId::SupportQueue) {
            return Ok(Vec::new());
        }
        let settings =
            support_queue::Settings::of(&modules.config(sn_domain::module::ModuleId::SupportQueue));
        let skip_ai = modules.is_enabled(sn_domain::module::ModuleId::Ai);
        let offset = self.services.settings().remna_offset();
        let now = self.services.now();
        let route_on = config.route(AlertKind::SupportLate).on;
        let fresh_after = now - Duration::minutes(support_queue::FRESH_MINUTES);
        let mut conn = self.services.store().conn().await?;
        let rows = support_queue::store::unmarked(
            &mut conn,
            skip_ai,
            now - Duration::minutes(settings.sla_minutes),
            SCAN_LIMIT,
        )
        .await?;
        let mut late = Vec::new();
        for row in rows {
            let due = settings.due(row.waiting_since, offset);
            if !schedule::is_late(due, now) {
                continue;
            }
            let alert = route_on && due > fresh_after;
            support_queue::store::mark(&mut conn, row.ticket_id, row.waiting_key, alert).await?;
            if alert {
                late.push(row);
            }
        }
        let mut out = Vec::new();
        for row in late.iter().take(PER_KIND) {
            let mut lines = vec![
                format!(
                    "<b>Обращение №{} ждёт ответа дольше срока</b>",
                    row.ticket_id
                ),
                format!(
                    "Клиент: {}",
                    escape(&client_label(&mut conn, row.client_id).await)
                ),
            ];
            if let Some(subject) = row.subject.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Тема: {}", escape(&cut(subject, 80))));
            }
            let waited = (now - row.waiting_since).num_minutes().max(0);
            let hours = if settings.work.is_some() {
                " в рабочие часы"
            } else {
                ""
            };
            lines.push(format!(
                "Ждёт {}, срок — {}{hours}",
                span_ru(waited),
                span_ru(settings.sla_minutes)
            ));
            lines.push(match row.claimed_by.as_deref() {
                Some(email) => format!("В работе у {}", escape(email)),
                None => "Никто не взял в работу".to_string(),
            });
            if !row.body.trim().is_empty() {
                lines.push(format!("«{}»", escape(&cut(&row.body, BODY_MAX))));
            }
            out.push(Alert {
                kind: AlertKind::SupportLate,
                html: lines.join("\n"),
                path: format!("/admin/support?ticket={}", row.ticket_id),
            });
        }
        if late.len() > PER_KIND {
            out.push(summary(AlertKind::SupportLate, late.len() - PER_KIND));
        }
        Ok(out)
    }

    async fn automations(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        use sn_modules::catalog::automations;
        if !self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Automations)
        {
            return Ok(Vec::new());
        }
        let send = config.route(AlertKind::Automations).on;
        let mut tx = self.services.store().begin().await?;
        let notices = automations::take_notices(&mut tx, send, self.services.now()).await?;
        let mut out = Vec::new();
        for notice in notices.iter().take(PER_KIND) {
            let name = escape(&cut(&notice.rule_name, REASON_MAX));
            let mut lines = vec![match notice.kind.as_str() {
                "paused" => format!("<b>Правило «{name}» встало на паузу</b>"),
                "limited" => format!("<b>Правило «{name}» упёрлось в предел срабатываний</b>"),
                _ => format!("<b>Правило «{name}»</b>"),
            }];
            if let Some(client) = notice.client_id {
                lines.push(format!(
                    "Клиент: {}",
                    escape(&client_label(&mut tx, client).await)
                ));
            }
            if let Some(note) = notice.note.as_deref() {
                lines.extend(
                    note.lines()
                        .filter(|line| !line.trim().is_empty())
                        .take(8)
                        .map(|line| escape(&cut(line, BODY_MAX))),
                );
            }
            match notice.kind.as_str() {
                "paused" => lines.push(
                    "Ждущие шаги отменены. Проверьте условия и включите правило снова".to_string(),
                ),
                "limited" => {
                    lines.push("Лишние срабатывания пропущены до конца часа".to_string());
                }
                _ => {}
            }
            out.push(Alert {
                kind: AlertKind::Automations,
                html: lines.join("\n"),
                path: match notice.client_id {
                    Some(client) => format!("{}/journal?client={client}", automations::PAGE_PATH),
                    None => automations::PAGE_PATH.to_string(),
                },
            });
        }
        if notices.len() > PER_KIND {
            out.push(summary(AlertKind::Automations, notices.len() - PER_KIND));
        }
        tx.commit().await?;
        Ok(out)
    }

    async fn antishare(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let modules = self.services.modules();
        if !modules.is_enabled(sn_domain::module::ModuleId::Antishare) {
            return Ok(Vec::new());
        }
        let settings = antishare::Settings::from_config(
            &modules.config(sn_domain::module::ModuleId::Antishare),
        );
        let send = config.route(AlertKind::Antishare).on;
        let offset = self.services.settings().remna_offset();
        let mut tx = self.services.store().begin().await?;
        let notices =
            antishare::take_notices(&mut tx, send, settings.threshold, self.services.now()).await?;
        let mut out = Vec::new();
        if let Some(hourly) = antishare::take_halt(&mut tx).await?
            && send
        {
            out.push(Alert {
                kind: AlertKind::Antishare,
                html: format!(
                    "<b>Анти-шаринг: меры на паузе</b>\n\
                     За час набралось больше {hourly} новых нарушителей, и панель остановилась. \
                     Проверьте список и нажмите «Продолжить»"
                ),
                path: antishare::PAGE_PATH.to_string(),
            });
        }
        for notice in notices.iter().take(PER_KIND) {
            let mut lines = vec![
                "<b>Похоже, подпиской пользуются посторонние</b>".to_string(),
                format!(
                    "Клиент: {}",
                    escape(&client_label(&mut tx, notice.client_id).await)
                ),
            ];
            if let Some(reason) = notice.reason.as_deref() {
                lines.push(format!("Причина: {}", escape(&cut(reason, REASON_MAX))));
            }
            lines.push(format!("Балл: {} из 100", notice.score));
            if let Some(step) = notice.measure {
                lines.push(sharing_measure(step, notice.until, offset));
            }
            out.push(Alert {
                kind: AlertKind::Antishare,
                html: lines.join("\n"),
                path: format!("{}/{}", antishare::PAGE_PATH, notice.subscription_id),
            });
        }
        tx.commit().await?;
        if notices.len() > PER_KIND {
            out.push(summary(AlertKind::Antishare, notices.len() - PER_KIND));
        }
        Ok(out)
    }

    fn captcha_on(&self) -> bool {
        captcha::active(&self.services.module_context()).is_some()
    }

    fn finance_on(&self) -> bool {
        self.services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::ServerFinance)
    }

    fn servers_on(&self) -> bool {
        self.services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Servers)
    }

    async fn servers(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        if !self.servers_on() {
            return Ok(Vec::new());
        }
        let send = config.route(AlertKind::Servers).on;
        let offset = self.services.settings().remna_offset();
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let notices = servers::take_notices(&mut tx, send, now).await?;
        tx.commit().await?;
        let mut out: Vec<Alert> = notices
            .iter()
            .take(PER_KIND)
            .map(|notice| server_alert(notice, offset, now))
            .collect();
        if notices.len() > PER_KIND {
            out.push(summary(AlertKind::Servers, notices.len() - PER_KIND));
        }
        Ok(out)
    }

    async fn server_finance(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        if !self.finance_on() {
            return Ok(Vec::new());
        }
        let send = config.route(AlertKind::ServerPayments).on;
        let offset = self.services.settings().remna_offset();
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let notices = server_finance::take_notices(&mut tx, send, now).await?;
        tx.commit().await?;
        let mut out: Vec<Alert> = notices
            .iter()
            .take(PER_KIND)
            .map(|notice| finance_alert(notice, offset))
            .collect();
        if notices.len() > PER_KIND {
            out.push(summary(AlertKind::ServerPayments, notices.len() - PER_KIND));
        }
        Ok(out)
    }

    async fn captcha(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        if !config.route(AlertKind::Captcha).on || !self.captcha_on() {
            return Ok(Vec::new());
        }
        let health = {
            let mut conn = self.services.store().conn().await?;
            captcha::health(&mut conn).await?
        };
        let Some(health) = health else {
            return Ok(Vec::new());
        };
        let now = self.services.now();
        let sent = self
            .state(CAPTCHA_SENT)
            .await?
            .and_then(|v| serde_json::from_value(v).ok());
        if !captcha_due(health.at, sent, now) {
            return Ok(Vec::new());
        }
        self.put_state(CAPTCHA_SENT, &serde_json::json!(now))
            .await?;
        Ok(vec![Alert {
            kind: AlertKind::Captcha,
            html: captcha_text(&health),
            path: CAPTCHA_PATH.to_string(),
        }])
    }

    async fn proxy(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        use crate::egress::{DOWN_ACTION, PAGE_PATH, RESTORED_ACTION};
        let cursor = self.state(PROXY_CURSOR).await?.and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM audit_log")
            .fetch_one(conn.conn())
            .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(PROXY_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, details FROM audit_log \
             WHERE id > $1 AND id <= $2 AND action IN ($3, $4) ORDER BY id",
        )
        .bind(cursor)
        .bind(newest)
        .bind(DOWN_ACTION)
        .bind(RESTORED_ACTION)
        .fetch_all(conn.conn())
        .await?;
        drop(conn);
        self.put_state(PROXY_CURSOR, &serde_json::json!(newest))
            .await?;
        if !config.route(AlertKind::Proxy).on {
            return Ok(Vec::new());
        }
        let mut out: Vec<Alert> = rows
            .iter()
            .take(PER_KIND)
            .map(|(action, details)| Alert {
                kind: AlertKind::Proxy,
                html: crate::egress::alert_text(action, details),
                path: PAGE_PATH.to_string(),
            })
            .collect();
        if rows.len() > PER_KIND {
            out.push(summary(AlertKind::Proxy, rows.len() - PER_KIND));
        }
        Ok(out)
    }

    async fn bot_webhook(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        use crate::bot_webhook::{BROKEN_ACTION, FALLBACK_ACTION, RESTORED_ACTION};
        let cursor = self
            .state(BOT_WEBHOOK_CURSOR)
            .await?
            .and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM audit_log")
            .fetch_one(conn.conn())
            .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(BOT_WEBHOOK_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, details FROM audit_log \
             WHERE id > $1 AND id <= $2 AND action IN ($3, $4, $5, $6, $7) ORDER BY id",
        )
        .bind(cursor)
        .bind(newest)
        .bind(BROKEN_ACTION)
        .bind(RESTORED_ACTION)
        .bind(FALLBACK_ACTION)
        .bind(crate::bot_flood::BLOCK_ACTION)
        .bind(crate::bot_flood::SIGNUPS_ACTION)
        .fetch_all(conn.conn())
        .await?;
        drop(conn);
        self.put_state(BOT_WEBHOOK_CURSOR, &serde_json::json!(newest))
            .await?;
        if !config.route(AlertKind::Bot).on {
            return Ok(Vec::new());
        }
        let mut out: Vec<Alert> = rows
            .iter()
            .take(PER_KIND)
            .map(|(action, details)| Alert {
                kind: AlertKind::Bot,
                html: bot_webhook_text(action, details),
                path: BOT_PATH.to_string(),
            })
            .collect();
        if rows.len() > PER_KIND {
            out.push(summary(AlertKind::Bot, rows.len() - PER_KIND));
        }
        Ok(out)
    }

    async fn backups(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self
            .state(crate::backups::ALERTS_CURSOR)
            .await?
            .and_then(|v| v.as_i64());
        let Some(cursor) = cursor else {
            let mut conn = self.services.store().conn().await?;
            let newest: Option<i64> = sqlx::query_scalar("SELECT max(id) FROM backup_runs")
                .fetch_one(conn.conn())
                .await?;
            drop(conn);
            self.put_state(
                crate::backups::ALERTS_CURSOR,
                &serde_json::json!(newest.unwrap_or(0)),
            )
            .await?;
            return Ok(Vec::new());
        };
        let (items, last) = self.services.backups().alerts_since(cursor).await?;
        if last != cursor {
            self.put_state(crate::backups::ALERTS_CURSOR, &serde_json::json!(last))
                .await?;
        }
        if !config.route(AlertKind::Backups).on {
            return Ok(Vec::new());
        }
        let mut out: Vec<Alert> = items
            .iter()
            .take(PER_KIND)
            .map(|(_, html)| Alert {
                kind: AlertKind::Backups,
                html: html.clone(),
                path: crate::backups::PAGE_PATH.to_string(),
            })
            .collect();
        if items.len() > PER_KIND {
            out.push(summary(AlertKind::Backups, items.len() - PER_KIND));
        }
        Ok(out)
    }

    pub async fn pending(&self) -> ServiceResult<Vec<Alert>> {
        let mut out: Vec<Alert> = Vec::new();
        for key in [OUTBOX_KEY, OUTBOX_APART_KEY] {
            if let Some(serde_json::Value::Array(items)) = self.state(key).await? {
                out.extend(
                    items
                        .into_iter()
                        .filter_map(|item| serde_json::from_value(item).ok()),
                );
            }
        }
        Ok(out)
    }

    pub async fn keep_pending(&self, alerts: &[Alert]) -> ServiceResult<()> {
        let (apart, kept): (Vec<&Alert>, Vec<&Alert>) =
            alerts.iter().partition(|alert| alert.kind.stored_apart());
        self.put_state(OUTBOX_KEY, &listed(&kept)?).await?;
        if !apart.is_empty() || self.state(OUTBOX_APART_KEY).await?.is_some() {
            self.put_state(OUTBOX_APART_KEY, &listed(&apart)?).await?;
        }
        Ok(())
    }

    pub async fn collect_nodes(&self) -> ServiceResult<Vec<Alert>> {
        let group = self.config().await?;
        let tap = crate::alert_channels::Tap::load(self.services, &group).await?;
        let alerts = self.nodes(&tap.config(&group)).await?;
        tap.split(self.services, alerts).await
    }

    async fn nodes(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let send = config.route(AlertKind::Nodes).on;
        let notices = self.services.node_watch().notices(send).await?;
        let offset = self.services.settings().remna_offset();
        let now = self.services.now();
        let (down, back): (Vec<NodeNotice>, Vec<NodeNotice>) = notices
            .into_iter()
            .partition(|notice| matches!(notice, NodeNotice::Down { .. }));
        let mut out: Vec<Alert> = down
            .iter()
            .take(PER_KIND)
            .map(|notice| node_alert(notice, offset, now))
            .collect();
        if down.len() > PER_KIND {
            out.push(summary(AlertKind::Nodes, down.len() - PER_KIND));
        }
        out.extend(
            back.iter()
                .take(PER_KIND)
                .map(|notice| node_alert(notice, offset, now)),
        );
        if back.len() > PER_KIND {
            let rest = back.len() - PER_KIND;
            out.push(Alert {
                kind: AlertKind::Nodes,
                html: format!(
                    "Ещё {rest} {} снова в сети",
                    format::plural_ru(rest as u64, "нода", "ноды", "нод")
                ),
                path: NODES_PATH.to_string(),
            });
        }
        out.extend(self.reach(send).await?);
        Ok(out)
    }

    async fn reach(&self, send: bool) -> ServiceResult<Vec<Alert>> {
        let offset = self.services.settings().remna_offset();
        let now = self.services.now();
        let mut tx = self.services.store().begin().await?;
        let notices = reach::take_notices(&mut tx, send, now).await?;
        tx.commit().await?;
        let mut out = Vec::new();
        for (blocked, one, more) in [
            (true, "недоступна из РФ", "недоступны из РФ"),
            (false, "снова доступна из РФ", "снова доступны из РФ"),
        ] {
            let group: Vec<&ReachNotice> = notices
                .iter()
                .filter(|n| match n {
                    ReachNotice::Blocked { .. } => blocked,
                    ReachNotice::Opened { .. } => !blocked,
                    _ => false,
                })
                .collect();
            out.extend(
                group
                    .iter()
                    .take(PER_KIND)
                    .map(|notice| reach_alert(notice, offset, now)),
            );
            if group.len() > PER_KIND {
                let rest = group.len() - PER_KIND;
                out.push(Alert {
                    kind: AlertKind::Nodes,
                    html: format!(
                        "Ещё {rest} {} {}",
                        format::plural_ru(rest as u64, "нода", "ноды", "нод"),
                        format::plural_ru(rest as u64, one, more, more)
                    ),
                    path: REACH_PATH.to_string(),
                });
            }
        }
        out.extend(
            notices
                .iter()
                .filter(|n| matches!(n, ReachNotice::Stalled { .. } | ReachNotice::Resumed { .. }))
                .map(|notice| reach_alert(notice, offset, now)),
        );
        Ok(out)
    }

    async fn auto_refunds(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self
            .state(AUTO_REFUND_CURSOR)
            .await?
            .and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM audit_log")
            .fetch_one(conn.conn())
            .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(AUTO_REFUND_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, details FROM audit_log \
             WHERE id > $1 AND id <= $2 AND action IN ($3, $4) ORDER BY id",
        )
        .bind(cursor)
        .bind(newest)
        .bind(BLOCKED_REFUND_AUDIT)
        .bind(BLOCKED_REFUND_REQUESTED_AUDIT)
        .fetch_all(conn.conn())
        .await?;
        let mut out = Vec::new();
        if config.route(AlertKind::Refunds).on {
            for (action, details) in rows.iter().take(PER_KIND) {
                let done = action == BLOCKED_REFUND_AUDIT;
                let mut lines = vec![if done {
                    "<b>Оплату вернули автоматически</b>".to_string()
                } else {
                    "<b>Оплату возвращаем автоматически</b>".to_string()
                }];
                match details.get("order_id").and_then(serde_json::Value::as_i64) {
                    Some(order) => {
                        lines.push(format!("Клиент заблокирован, заказ №{order} не выдан"))
                    }
                    None => lines.push("Клиент заблокирован, заказ не выдан".to_string()),
                }
                if let Some(client) = details.get("client_id").and_then(serde_json::Value::as_i64) {
                    lines.push(format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, client).await)
                    ));
                }
                if let Some(sum) = details.get("amount").and_then(amount_line) {
                    lines.push(format!("Сумма: {sum}"));
                }
                if !done {
                    lines.push("Ждём подтверждения платёжной системы".to_string());
                }
                out.push(Alert {
                    kind: AlertKind::Refunds,
                    html: lines.join("\n"),
                    path: "/admin/money".to_string(),
                });
            }
            if rows.len() > PER_KIND {
                let rest = rows.len() - PER_KIND;
                out.push(Alert {
                    kind: AlertKind::Refunds,
                    html: format!(
                        "Ещё {rest} {}",
                        format::plural_ru(
                            rest as u64,
                            "автоматический возврат",
                            "автоматических возврата",
                            "автоматических возвратов"
                        )
                    ),
                    path: "/admin/money".to_string(),
                });
            }
        }
        drop(conn);
        self.put_state(AUTO_REFUND_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn promo_overuse(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self
            .state(PROMO_OVERUSE_CURSOR)
            .await?
            .and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM audit_log")
            .fetch_one(conn.conn())
            .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(PROMO_OVERUSE_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let again = sn_modules::client_discount::AGAIN_AUDIT;
        let rows: Vec<(String, Option<i64>, serde_json::Value)> = sqlx::query_as(
            "SELECT action, entity_id, details FROM audit_log \
             WHERE id > $1 AND id <= $2 AND action IN ($3, $4) ORDER BY id",
        )
        .bind(cursor)
        .bind(newest)
        .bind(sn_modules::catalog::promo::OVER_LIMIT_AUDIT)
        .bind(again)
        .fetch_all(conn.conn())
        .await?;
        let mut out = Vec::new();
        if config.route(AlertKind::Orders).on {
            for (action, order, details) in rows.iter().take(PER_KIND) {
                let order = order.map(|id| format!(" №{id}")).unwrap_or_default();
                let mut lines = if action == again {
                    let percent = details
                        .get("percent")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or_default();
                    let limit = details
                        .get("limit")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1);
                    let title = if limit > 1 {
                        "Личная скидка использована сверх числа оплат"
                    } else {
                        "Разовая личная скидка использована ещё раз"
                    };
                    vec![
                        format!("<b>{title}</b>"),
                        format!(
                            "Скидка {percent}%: оплатили старый счёт, заказ{order} выдан по цене счёта"
                        ),
                    ]
                } else {
                    let code = details
                        .get("code")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("?");
                    vec![
                        "<b>Промокод использован сверх лимита</b>".to_string(),
                        format!(
                            "Код {}: оплатили старый счёт, заказ{order} выдан по цене счёта",
                            escape(code)
                        ),
                    ]
                };
                if let Some(client) = details.get("client_id").and_then(serde_json::Value::as_i64) {
                    lines.push(format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, client).await)
                    ));
                }
                out.push(Alert {
                    kind: AlertKind::Orders,
                    html: lines.join("\n"),
                    path: "/admin/money".to_string(),
                });
            }
            if rows.len() > PER_KIND {
                let rest = rows.len() - PER_KIND;
                let limit = if rows.iter().skip(PER_KIND).any(|row| row.0 == again) {
                    "промокода или личной скидки"
                } else {
                    "промокода"
                };
                out.push(Alert {
                    kind: AlertKind::Orders,
                    html: format!(
                        "Ещё {rest} {} сверх лимита {limit}",
                        format::plural_ru(rest as u64, "оплата", "оплаты", "оплат")
                    ),
                    path: "/admin/money".to_string(),
                });
            }
        }
        drop(conn);
        self.put_state(PROMO_OVERUSE_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn traffic(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self.state(TRAFFIC_CURSOR).await?.and_then(|v| v.as_i64());
        let settled = self.services.now() - Duration::seconds(TRAFFIC_SETTLE_SECONDS);
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar(
            "SELECT coalesce(max(id), 0) FROM traffic_exceeds WHERE exceeded_at <= $1",
        )
        .bind(settled)
        .fetch_one(conn.conn())
        .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(TRAFFIC_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let rows: Vec<TrafficRow> = sqlx::query_as(
            "SELECT e.client_id, e.period, e.used_bytes, e.limit_bytes, e.restriction, e.restricted_at, \
                    COALESCE((SELECT max(o.lift_due_at) FROM traffic_exceeds o \
                        WHERE o.subscription_id = e.subscription_id AND o.restriction = e.restriction \
                          AND o.squad_uuid IS NOT DISTINCT FROM e.squad_uuid \
                          AND o.restricted_at IS NOT NULL AND o.lifted_at IS NULL), \
                        e.lift_due_at, e.window_end) AS ends_at, \
                    e.restrict_note, e.warned_at \
             FROM traffic_exceeds e WHERE e.alert AND e.id > $1 AND e.id <= $2 ORDER BY e.id",
        )
        .bind(cursor)
        .bind(newest)
        .fetch_all(conn.conn())
        .await?;
        let mut out = Vec::new();
        if config.route(AlertKind::Traffic).on {
            let offset = self.services.settings().remna_offset();
            for row in rows.iter().take(PER_KIND) {
                let used = format::traffic(u64::try_from(row.used_bytes).unwrap_or(0));
                let limit = format::traffic(u64::try_from(row.limit_bytes).unwrap_or(0));
                let when = if row.period == "week" {
                    "За неделю"
                } else {
                    "За сутки"
                };
                let mut lines = vec![
                    "<b>Превышение трафика</b>".to_string(),
                    format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, row.client_id).await)
                    ),
                    format!("{when}: {used} при пороге {limit}"),
                ];
                match (row.restriction.as_str(), row.restricted_at) {
                    ("none", _) => {}
                    (_, Some(_)) => lines.push(format!(
                        "Доступ ограничен до {}",
                        sn_modules::catalog::limits::until_text(row.ends_at, offset)
                    )),
                    (_, None) => lines.push(match row.restrict_note.as_deref() {
                        Some(note) if !note.trim().is_empty() => {
                            format!("Не ограничен: {}", escape(&cut(note, BODY_MAX)))
                        }
                        _ => "Ограничение ещё не применено".to_string(),
                    }),
                }
                if row.warned_at.is_some() {
                    lines.push("Клиент предупреждён".to_string());
                }
                out.push(Alert {
                    kind: AlertKind::Traffic,
                    html: lines.join("\n"),
                    path: "/admin/clients/limits".to_string(),
                });
            }
            if rows.len() > PER_KIND {
                out.push(summary(AlertKind::Traffic, rows.len() - PER_KIND));
            }
        }
        drop(conn);
        self.put_state(TRAFFIC_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn node_quotas(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self
            .state(NODE_QUOTA_CURSOR)
            .await?
            .and_then(|v| v.as_i64());
        let settled = self.services.now() - Duration::seconds(TRAFFIC_SETTLE_SECONDS);
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar(
            "SELECT coalesce(max(id), 0) FROM node_quota_events WHERE exceeded_at <= $1",
        )
        .bind(settled)
        .fetch_one(conn.conn())
        .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(NODE_QUOTA_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let rows: Vec<NodeQuotaRow> = sqlx::query_as(
            "SELECT e.client_id, r.title, e.period, e.used_bytes, e.limit_bytes, e.cut_squad, e.cut_at, \
                    e.window_end, e.note, e.warned_at \
             FROM node_quota_events e JOIN node_quota_rules r ON r.id = e.rule_id \
             WHERE e.alert AND e.id > $1 AND e.id <= $2 ORDER BY e.id",
        )
        .bind(cursor)
        .bind(newest)
        .fetch_all(conn.conn())
        .await?;
        let mut out = Vec::new();
        if config.route(AlertKind::Traffic).on {
            let offset = self.services.settings().remna_offset();
            for row in rows.iter().take(PER_KIND) {
                let used = format::traffic(u64::try_from(row.used_bytes).unwrap_or(0));
                let limit = format::traffic(u64::try_from(row.limit_bytes).unwrap_or(0));
                let when = match row.period.as_str() {
                    "day" => "За сутки",
                    "week" => "За неделю",
                    "month" => "За месяц",
                    _ => "За расчётный период",
                };
                let mut lines = vec![
                    "<b>Израсходована квота на серверы</b>".to_string(),
                    format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, row.client_id).await)
                    ),
                    format!("Серверы: {}", escape(&row.title)),
                    format!("{when}: {used} при квоте {limit}"),
                ];
                match (row.cut_squad, row.cut_at) {
                    (None, _) => {}
                    (Some(_), Some(_)) => lines.push(format!(
                        "Сквад снят до {}",
                        sn_modules::catalog::limits::until_text(row.window_end, offset)
                    )),
                    (Some(_), None) => lines.push(match row.note.as_deref() {
                        Some(note) if !note.trim().is_empty() => {
                            format!("Сквад не снят: {}", escape(&cut(note, BODY_MAX)))
                        }
                        _ => "Сквад ещё не снят".to_string(),
                    }),
                }
                if row.warned_at.is_some() {
                    lines.push("Клиент предупреждён".to_string());
                }
                out.push(Alert {
                    kind: AlertKind::Traffic,
                    html: lines.join("\n"),
                    path: "/admin/clients/limits".to_string(),
                });
            }
            if rows.len() > PER_KIND {
                out.push(summary(AlertKind::Traffic, rows.len() - PER_KIND));
            }
        }
        drop(conn);
        self.put_state(NODE_QUOTA_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn support(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self.state(SUPPORT_CURSOR).await?.and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar(
            "SELECT coalesce(max(id), 0) FROM ticket_messages WHERE author = 'client'",
        )
        .fetch_one(conn.conn())
        .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(SUPPORT_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let ai_answers = self
            .services
            .modules()
            .is_enabled(sn_domain::module::ModuleId::Ai);
        let rows: Vec<(i64, i64, String, Option<String>, i64, i64)> = sqlx::query_as(
            "SELECT m.id, m.ticket_id, coalesce(nullif(m.body, ''), (SELECT 'Файл: ' || tf.name \
                    FROM ticket_files tf WHERE tf.message_id = m.id ORDER BY tf.id LIMIT 1), ''), \
                    t.subject, t.client_id, \
                    (SELECT min(f.id) FROM ticket_messages f WHERE f.ticket_id = m.ticket_id) \
             FROM ticket_messages m JOIN tickets t ON t.id = m.ticket_id \
             WHERE m.author = 'client' AND m.id > $1 AND m.id <= $2 \
               AND NOT ($3 AND t.ai_state IS NOT DISTINCT FROM 'active') ORDER BY m.id",
        )
        .bind(cursor)
        .bind(newest)
        .bind(ai_answers)
        .fetch_all(conn.conn())
        .await?;
        let mut order: Vec<i64> = Vec::new();
        let mut grouped: BTreeMap<i64, (bool, usize, String, Option<String>, i64)> =
            BTreeMap::new();
        for (_, ticket, body, subject, client, first) in rows {
            let entry = grouped.entry(ticket).or_insert_with(|| {
                order.push(ticket);
                (first > cursor, 0, String::new(), subject.clone(), client)
            });
            entry.1 += 1;
            entry.2 = body;
        }
        let mut out = Vec::new();
        if config.route(AlertKind::Support).on {
            for ticket in order.iter().take(PER_KIND) {
                let Some((fresh, count, body, subject, client)) = grouped.get(ticket) else {
                    continue;
                };
                let head = if *fresh {
                    format!("<b>Новое обращение №{ticket}</b>")
                } else {
                    format!("<b>Новое сообщение в обращении №{ticket}</b>")
                };
                let mut lines = vec![
                    head,
                    format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, *client).await)
                    ),
                ];
                if let Some(subject) = subject.as_deref().filter(|s| !s.trim().is_empty()) {
                    lines.push(format!("Тема: {}", escape(&cut(subject, 80))));
                }
                lines.push(format!("«{}»", escape(&cut(body, BODY_MAX))));
                if *count > 1 {
                    lines.push(format!("Сообщений: {count}"));
                }
                out.push(Alert {
                    kind: AlertKind::Support,
                    html: lines.join("\n"),
                    path: format!("/admin/support?ticket={ticket}"),
                });
            }
            if order.len() > PER_KIND {
                out.push(summary(AlertKind::Support, order.len() - PER_KIND));
            }
        }
        drop(conn);
        self.put_state(SUPPORT_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn ai_handoffs(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self
            .state(AI_HANDOFF_CURSOR)
            .await?
            .and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest: i64 = sqlx::query_scalar(
            "SELECT coalesce(max(id), 0) FROM ai_support_log WHERE outcome = 'handoff'",
        )
        .fetch_one(conn.conn())
        .await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(AI_HANDOFF_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let rows: Vec<HandoffRow> = sqlx::query_as(
            "SELECT l.ticket_id, l.client_id, l.reason, l.error, t.subject, \
                    (SELECT m.body FROM ticket_messages m WHERE m.ticket_id = l.ticket_id \
                     AND m.author = 'client' ORDER BY m.id DESC LIMIT 1) AS body \
             FROM ai_support_log l JOIN tickets t ON t.id = l.ticket_id \
             WHERE l.outcome = 'handoff' AND l.id > $1 AND l.id <= $2 ORDER BY l.id",
        )
        .bind(cursor)
        .bind(newest)
        .fetch_all(conn.conn())
        .await?;
        let mut out = Vec::new();
        if config.route(AlertKind::Support).on {
            for row in rows.iter().take(PER_KIND) {
                let ticket = row.ticket_id;
                let mut lines = vec![
                    format!("<b>ИИ передал обращение №{ticket} оператору</b>"),
                    format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, row.client_id).await)
                    ),
                ];
                if let Some(reason) = row
                    .reason
                    .as_deref()
                    .and_then(|r| sn_domain::support::HandoffReason::parse(r).ok())
                {
                    lines.push(format!("Причина: {}", reason.title_ru()));
                }
                if let Some(error) = row.error.as_deref().filter(|e| !e.trim().is_empty()) {
                    lines.push(format!("Ошибка: {}", escape(&cut(error, BODY_MAX))));
                }
                if let Some(subject) = row.subject.as_deref().filter(|s| !s.trim().is_empty()) {
                    lines.push(format!("Тема: {}", escape(&cut(subject, 80))));
                }
                if let Some(body) = row.body.as_deref().filter(|b| !b.trim().is_empty()) {
                    lines.push(format!("«{}»", escape(&cut(body, BODY_MAX))));
                }
                out.push(Alert {
                    kind: AlertKind::Support,
                    html: lines.join("\n"),
                    path: format!("/admin/support?ticket={ticket}"),
                });
            }
            if rows.len() > PER_KIND {
                let rest = rows.len() - PER_KIND;
                out.push(Alert {
                    kind: AlertKind::Support,
                    html: format!(
                        "Ещё {rest} {} ИИ передал оператору",
                        format::plural_ru(rest as u64, "обращение", "обращения", "обращений")
                    ),
                    path: "/admin/support".to_string(),
                });
            }
        }
        drop(conn);
        self.put_state(AI_HANDOFF_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn payments(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let cursor = self.state(PAYMENTS_CURSOR).await?.and_then(|v| v.as_i64());
        let mut conn = self.services.store().conn().await?;
        let newest = conn.payment_notices().newest_id().await?;
        let Some(cursor) = cursor else {
            drop(conn);
            self.put_state(PAYMENTS_CURSOR, &serde_json::json!(newest))
                .await?;
            return Ok(Vec::new());
        };
        if newest <= cursor {
            return Ok(Vec::new());
        }
        let notices = conn
            .payment_notices()
            .between(cursor, newest, SCAN_LIMIT)
            .await?;
        let mut out = Vec::new();
        if config.route(AlertKind::Payments).on {
            let registry = self.services.payments();
            for notice in notices.iter().take(PER_KIND) {
                let provider = registry
                    .get(&notice.provider)
                    .map_or_else(|| notice.provider.clone(), |p| p.title().to_string());
                let mut lines = vec![
                    format!("<b>{}</b>", escape(notice.kind.title_ru())),
                    format!("Платёжная система: {}", escape(&provider)),
                ];
                if let Some(client) = notice.client_id {
                    lines.push(format!(
                        "Клиент: {}",
                        escape(&client_label(&mut conn, client.0).await)
                    ));
                }
                if let Some(amount) = notice.amount {
                    lines.push(format!("Сумма: {}", escape(&amount_text(amount))));
                }
                lines.push(escape(&cut(&notice.text, NOTICE_MAX)));
                out.push(Alert {
                    kind: AlertKind::Payments,
                    html: lines.join("\n"),
                    path: match notice.client_id {
                        Some(client) => format!("/admin/clients/{}", client.0),
                        None => "/admin/money".to_string(),
                    },
                });
            }
            if notices.len() > PER_KIND {
                out.push(summary(AlertKind::Payments, notices.len() - PER_KIND));
            }
        }
        drop(conn);
        self.put_state(PAYMENTS_CURSOR, &serde_json::json!(newest))
            .await?;
        Ok(out)
    }

    async fn items(&self, kind: AlertKind) -> ServiceResult<Vec<Item>> {
        let mut conn = self.services.store().conn().await?;
        let mut items = Vec::new();
        match kind {
            AlertKind::Orders => {
                let rows: Vec<OrderRow> = sqlx::query_as(
                    "SELECT id, client_id, total_minor, currency, stars_total, review_reason \
                     FROM orders WHERE status = 'review' ORDER BY id LIMIT $1",
                )
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                for row in rows {
                    let (id, client, total, currency, stars, reason) = (
                        row.id,
                        row.client_id,
                        row.total_minor,
                        row.currency,
                        row.stars_total,
                        row.review_reason,
                    );
                    let mut lines = vec![
                        format!("<b>Заказ №{id} ждёт ручной проверки</b>"),
                        format!("Клиент: {}", escape(&client_label(&mut conn, client).await)),
                    ];
                    match (stars.filter(|s| *s > 0), money(total, &currency)) {
                        (Some(stars), _) => lines.push(format!(
                            "Сумма: {stars} {}",
                            format::plural_ru(stars.unsigned_abs(), "звезда", "звезды", "звёзд")
                        )),
                        (None, Some(sum)) => lines.push(format!("Сумма: {sum}")),
                        (None, None) => {}
                    }
                    if let Some(reason) = reason.as_deref().filter(|r| !r.trim().is_empty()) {
                        lines.push(format!("Причина: {}", escape(&cut(reason, BODY_MAX))));
                    }
                    items.push(Item {
                        id,
                        html: lines.join("\n"),
                        path: ORDERS_PATH.to_string(),
                    });
                }
            }
            AlertKind::Stars => {
                let rows: Vec<(i64, serde_json::Value, Option<String>)> = sqlx::query_as(
                    "SELECT id, payload, last_error FROM bot_star_events \
                     WHERE status = 'review' ORDER BY id LIMIT $1",
                )
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                for (id, payload, error) in rows {
                    let mut lines = vec!["<b>Оплата звёздами на разборе</b>".to_string()];
                    if let Some(amount) = payload
                        .get("total_amount")
                        .and_then(serde_json::Value::as_i64)
                    {
                        lines.push(format!(
                            "Сумма: {amount} {}",
                            format::plural_ru(amount.unsigned_abs(), "звезда", "звезды", "звёзд")
                        ));
                    }
                    if let Some(error) = error.as_deref().filter(|e| !e.trim().is_empty()) {
                        lines.push(format!("Причина: {}", escape(&cut(error, BODY_MAX))));
                    }
                    items.push(Item {
                        id,
                        html: lines.join("\n"),
                        path: STARS_PATH.to_string(),
                    });
                }
            }
            AlertKind::Refunds => {
                let rows: Vec<RefundRow> = sqlx::query_as(
                    "SELECT r.id, r.amount_minor, r.currency, r.action_error, p.client_id \
                     FROM provider_refunds r LEFT JOIN payments p ON p.id = r.payment_id \
                     WHERE r.action_status = 'failed' ORDER BY r.id LIMIT $1",
                )
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                for row in rows {
                    let (id, amount, currency, error, client) = (
                        row.id,
                        row.amount_minor,
                        row.currency,
                        row.action_error,
                        row.client_id,
                    );
                    let mut lines = vec![format!("<b>Возврат №{id} не завершён</b>")];
                    if let Some(client) = client {
                        lines.push(format!(
                            "Клиент: {}",
                            escape(&client_label(&mut conn, client).await)
                        ));
                    }
                    if let Some(sum) = money(amount, &currency) {
                        lines.push(format!("Сумма: {sum}"));
                    }
                    if let Some(error) = error.as_deref().filter(|e| !e.trim().is_empty()) {
                        lines.push(format!("Причина: {}", escape(&cut(error, BODY_MAX))));
                    }
                    items.push(Item {
                        id,
                        html: lines.join("\n"),
                        path: REFUNDS_PATH.to_string(),
                    });
                }
            }
            AlertKind::Withdrawals => {
                let rows: Vec<WithdrawalRow> = sqlx::query_as(
                    "SELECT id, client_id, amount_minor, currency, method, method_title, details, bank, recipient \
                     FROM referral_withdrawals \
                     WHERE status IN ('holding', 'pending') ORDER BY id LIMIT $1",
                )
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                for row in rows {
                    let id = row.id;
                    let method = payout_method(&row.method, row.method_title.as_deref());
                    let mut lines = vec![
                        format!("<b>Заявка на вывод №{id}</b>"),
                        format!(
                            "Клиент: {}",
                            escape(&client_label(&mut conn, row.client_id).await)
                        ),
                    ];
                    match money(row.amount_minor, &row.currency) {
                        Some(sum) => lines.push(format!("Сумма: {sum}, {}", escape(&method))),
                        None => lines.push(format!("Способ: {}", escape(&method))),
                    }
                    lines.push(payout::line(payout::Payout {
                        method: &row.method,
                        title: &method,
                        details: &row.details,
                        bank: row.bank.as_deref(),
                        recipient: row.recipient.as_deref(),
                    }));
                    items.push(Item {
                        id,
                        html: lines.join("\n"),
                        path: "/admin/m/referral".to_string(),
                    });
                }
            }
            AlertKind::Carryover => {
                let rows: Vec<(i64, i64, String, chrono::NaiveDate)> = sqlx::query_as(
                    "SELECT id, client_id, service, ends_on FROM carryover_requests \
                     WHERE status = 'open' ORDER BY id LIMIT $1",
                )
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                for (id, client, service, ends_on) in rows {
                    let lines = [
                        format!("<b>Заявка на перенос №{id}</b>"),
                        format!("Клиент: {}", escape(&client_label(&mut conn, client).await)),
                        format!(
                            "Сервис: {}, до {}",
                            escape(&cut(&service, BODY_MAX)),
                            ends_on.format("%d.%m.%Y")
                        ),
                    ];
                    items.push(Item {
                        id,
                        html: lines.join("\n"),
                        path: CARRYOVER_PATH.to_string(),
                    });
                }
            }
            AlertKind::Security => {
                let mut rows: Vec<LockRow> = sqlx::query_as(
                    "SELECT l.id, l.entity_id AS admin_id, a.email, l.details, l.ip \
                     FROM audit_log l LEFT JOIN admins a ON a.id = l.entity_id \
                     WHERE l.entity_kind = 'admin' AND l.action = $1 \
                       AND l.created_at > now() - make_interval(days => $2) \
                     ORDER BY l.id DESC LIMIT $3",
                )
                .bind(TOTP_LOCKED_AUDIT)
                .bind(SECURITY_DAYS)
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                rows.reverse();
                for row in rows {
                    items.push(Item {
                        id: row.id,
                        html: lock_text(&row),
                        path: ADMINS_PATH.to_string(),
                    });
                }
            }
            AlertKind::Sync => {
                let rows: Vec<SyncRow> = sqlx::query_as(
                    "SELECT id, direction, state, outcome, progress, error FROM remna_transfers \
                     WHERE state IN ('done', 'failed') AND started_at IS NOT NULL \
                       AND finished_at > now() - make_interval(days => $1) \
                     ORDER BY id DESC LIMIT $2",
                )
                .bind(SECURITY_DAYS)
                .bind(SCAN_LIMIT)
                .fetch_all(conn.conn())
                .await?;
                for row in rows.into_iter().rev() {
                    let direction =
                        crate::remna_transfer::Direction::parse(&row.direction).unwrap_or_default();
                    let state = crate::remna_transfer::TransferState::parse(&row.state);
                    let numbers: Option<crate::remna_transfer::Progress> = row
                        .outcome
                        .or(row.progress)
                        .and_then(|v| serde_json::from_value(v).ok());
                    items.push(Item {
                        id: row.id,
                        html: crate::remna_transfer::alert_text(
                            direction,
                            state,
                            numbers.as_ref(),
                            row.error.as_deref(),
                        ),
                        path: crate::remna_transfer::SYNC_PATH.to_string(),
                    });
                }
            }
            AlertKind::Support
            | AlertKind::Payments
            | AlertKind::Traffic
            | AlertKind::Nodes
            | AlertKind::Clients
            | AlertKind::Sales
            | AlertKind::Trials
            | AlertKind::Backups
            | AlertKind::Bot
            | AlertKind::Proxy
            | AlertKind::Captcha
            | AlertKind::Domains
            | AlertKind::SupportLate
            | AlertKind::Automations
            | AlertKind::ServerPayments
            | AlertKind::Reports
            | AlertKind::Servers
            | AlertKind::Torrents
            | AlertKind::Antishare
            | AlertKind::Blocks
            | AlertKind::PaymentsDown
            | AlertKind::RevenueLow
            | AlertKind::SupportReplies
            | AlertKind::Prizes => {}
        }
        Ok(items)
    }

    async fn charge_items(&self) -> ServiceResult<Vec<Item>> {
        let mut conn = self.services.store().conn().await?;
        let mut charges = conn.payments().charges_review_list(SCAN_LIMIT).await?;
        charges.reverse();
        let mut items = Vec::new();
        for charge in charges {
            let payment = &charge.payment;
            let mut lines = vec![
                format!(
                    "<b>Списание с карты №{} ждёт ручной проверки</b>",
                    payment.id.0
                ),
                format!(
                    "Клиент: {}",
                    escape(&client_label(&mut conn, payment.client_id.0).await)
                ),
                format!("Сумма: {}", escape(&amount_text(payment.amount))),
            ];
            if let Some(reason) = charge.reason.as_deref().filter(|r| !r.trim().is_empty()) {
                lines.push(format!("Причина: {}", escape(&cut(reason, BODY_MAX))));
            }
            items.push(Item {
                id: payment.id.0,
                html: lines.join("\n"),
                path: CHARGES_PATH.to_string(),
            });
        }
        Ok(items)
    }

    async fn journal(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let rows: Vec<JournalRow> = {
            let mut conn = self.services.store().conn().await?;
            sqlx::query_as(
                "SELECT l.id, l.action, l.actor_id AS admin_id, a.email, l.details \
                 FROM audit_log l LEFT JOIN admins a ON a.id = l.actor_id AND l.actor_kind = 'admin' \
                 WHERE l.action = ANY($1) AND l.created_at > now() - make_interval(days => $2) \
                 ORDER BY l.id DESC LIMIT $3",
            )
            .bind([JOURNAL_CLEARED_AUDIT, RETENTION_AUDIT])
            .bind(SECURITY_DAYS)
            .bind(SCAN_LIMIT)
            .fetch_all(conn.conn())
            .await?
        };
        let items = rows
            .iter()
            .rev()
            .map(|row| Item {
                id: row.id,
                html: journal_text(row),
                path: JOURNAL_PATH.to_string(),
            })
            .collect();
        self.unseen(
            AlertKind::Security,
            JOURNAL_SEEN,
            items,
            config,
            journal_summary,
        )
        .await
    }

    async fn charges(&self, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let items = self.charge_items().await?;
        self.unseen(
            AlertKind::Orders,
            CHARGES_SEEN,
            items,
            config,
            charges_summary,
        )
        .await
    }

    async fn watched(&self, kind: AlertKind, config: &AlertsConfig) -> ServiceResult<Vec<Alert>> {
        let items = self.items(kind).await?;
        self.unseen(kind, &seen_key(kind), items, config, |rest| {
            summary(kind, rest)
        })
        .await
    }

    async fn unseen(
        &self,
        kind: AlertKind,
        key: &str,
        items: Vec<Item>,
        config: &AlertsConfig,
        more: impl Fn(usize) -> Alert,
    ) -> ServiceResult<Vec<Alert>> {
        let current: BTreeSet<i64> = items.iter().map(|i| i.id).collect();
        let seen: Option<BTreeSet<i64>> = self
            .state(key)
            .await?
            .and_then(|v| serde_json::from_value(v).ok());
        self.put_state(key, &serde_json::json!(current)).await?;
        let Some(seen) = seen else {
            return Ok(Vec::new());
        };
        if !config.route(kind).on {
            return Ok(Vec::new());
        }
        let fresh: Vec<Item> = items
            .into_iter()
            .filter(|i| !seen.contains(&i.id))
            .collect();
        let rest = fresh.len().saturating_sub(PER_KIND);
        let mut out: Vec<Alert> = fresh
            .into_iter()
            .take(PER_KIND)
            .map(|item| Alert {
                kind,
                html: item.html,
                path: item.path,
            })
            .collect();
        if rest > 0 {
            out.push(more(rest));
        }
        Ok(out)
    }

    pub async fn collect(&self) -> ServiceResult<Vec<Alert>> {
        let group = self.config().await?;
        let tap = crate::alert_channels::Tap::load(self.services, &group).await?;
        let mut alerts = self.gather(tap.config(&group)).await?;
        alerts.extend(tap.reports(self.services, &group).await);
        tap.split(self.services, alerts).await
    }
}

#[cfg(test)]
mod bot_text_tests {
    use super::*;

    #[test]
    fn уведомления_о_флуде_и_наплыве_читаются_по_русски() {
        let blocked = bot_webhook_text(
            crate::bot_flood::BLOCK_ACTION,
            &serde_json::json!({
                "blocked": 12,
                "block_minutes": 10,
                "accounts": [
                    {"user": 6000001, "name": "spam<1>", "updates": 21},
                    {"user": 6000002, "updates": 25}
                ]
            }),
        );
        assert_eq!(
            blocked,
            "<b>Флуд в боте</b>\nЗа минуту бот заблокировал на 10\u{a0}минут 12 аккаунтов: без ответа на сообщения, оплаты проходят\nid 6000001 (@spam&lt;1&gt;): заблокирован после 21 сообщения за минуту\nid 6000002: заблокирован после 25 сообщений за минуту\n…и ещё 10"
        );
        let signups = bot_webhook_text(
            crate::bot_flood::SIGNUPS_ACTION,
            &serde_json::json!({"accepted": 64, "refused": 1483, "limit": 300, "antibot": true}),
        );
        assert!(signups.starts_with("<b>Наплыв новых аккаунтов в боте</b>"));
        assert!(signups.contains("пытались зарегистрироваться 1547, принято 64"));
        assert!(signups.contains("Предел — 300 новых в минуту"));
        assert!(signups.contains("«Антибот»"));
    }
}

#[cfg(test)]
mod finance_text_tests {
    use super::*;
    use chrono::TimeZone;

    const NB: char = '\u{a0}';

    fn moscow() -> FixedOffset {
        FixedOffset::east_opt(3 * 3600).unwrap()
    }

    fn due(title: &str, node: bool, days_left: i64, amount: Option<(i64, &str)>) -> FinanceNotice {
        FinanceNotice::Due {
            title: title.into(),
            payee: node.then(|| "Aeza".to_string()),
            node,
            amount_minor: amount.map(|a| a.0),
            currency: amount.map_or("RUB", |a| a.1).into(),
            due_at: Utc.with_ymd_and_hms(2026, 12, 11, 22, 30, 0).unwrap(),
            days_left,
        }
    }

    #[test]
    fn напоминания_об_оплате_серверов_читаются_по_русски() {
        let soon = finance_alert(
            &due("NL-2 <Амстердам>", true, 3, Some((9_600, "USD"))),
            moscow(),
        );
        assert_eq!(soon.kind, AlertKind::ServerPayments);
        assert_eq!(soon.path, "/admin/infra/billing");
        assert_eq!(
            soon.html,
            format!(
                "<b>Через 3 дня оплата ноды NL-2 &lt;Амстердам&gt;</b>\nКому: Aeza\nСумма: $96\nСрок: 12{NB}декабря"
            )
        );
        let today = finance_alert(&due("Домен", false, 0, None), moscow());
        assert_eq!(
            today.html,
            format!("<b>Сегодня оплата «Домен»</b>\nСрок: 12{NB}декабря")
        );
        let late = finance_alert(&due("Домен", false, -2, Some((129_050, "RUB"))), moscow());
        assert_eq!(
            late.html,
            format!(
                "<b>Просрочена оплата «Домен»</b>\nСумма: 1{NB}290,50{NB}₽\nСрок был 12{NB}декабря — 2 дня назад"
            )
        );
    }

    #[test]
    fn низкий_баланс_говорит_сколько_осталось() {
        let low = |hours_left: Option<i64>| {
            finance_alert(
                &FinanceNotice::LowBalance {
                    provider: "Timeweb & Co".into(),
                    balance_minor: 81_200,
                    currency: "RUB".into(),
                    threshold_minor: 100_000,
                    hours_left,
                },
                moscow(),
            )
            .html
        };
        assert_eq!(
            low(Some(10)),
            format!(
                "<b>Мало денег на счёте Timeweb &amp; Co</b>\nНа счёте 812{NB}₽ — меньше порога 1{NB}000{NB}₽\nХватит примерно на 10 часов"
            )
        );
        assert!(low(Some(0)).ends_with("\nХватит меньше чем на час"));
        assert!(low(Some(73)).ends_with("\nХватит примерно на 3 дня"));
        assert!(low(None).ends_with(&format!("меньше порога 1{NB}000{NB}₽")));
    }
}
