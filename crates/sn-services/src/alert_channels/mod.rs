mod format;
pub mod reports;
mod sender;
pub mod store;
mod telegram;
#[cfg(test)]
mod tests;

pub use format::{discord, email, first_line, plain, slack};
pub use reports::{Period, Preview, Report, ReportsView, Schedule};
pub use sender::{Item, Sender};
pub use store::ChannelRow;
pub use telegram::{GroupLink, GroupSearch, TelegramView};

use crate::Actor;
use crate::alerts::Alert;
use crate::error::{ServiceError, ServiceResult};
use crate::ext_modules::delivery::MAX_ATTEMPTS;
use crate::services::Services;
use crate::settings::{read_secret, write_secret};
use chrono::{DateTime, Duration, FixedOffset, TimeZone, Timelike, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sn_domain::access::AdminPrincipal;
use sn_domain::alerts::{AlertKind, AlertRoute, AlertsConfig};
use sn_domain::client::{IdentityKind, normalize_identity};
use sn_domain::module::ModuleId;
use sn_modules::ModuleError;
use sn_store::Db;
use std::collections::{BTreeMap, BTreeSet};

pub const CHANNELS_MAX: i64 = 10;
pub const NAME_MAX: usize = 80;
pub const STALE_HOURS: i64 = 24;
pub const KEEP_DAYS: i64 = 7;
pub const CRITICAL: [AlertKind; 6] = [
    AlertKind::Nodes,
    AlertKind::Proxy,
    AlertKind::Bot,
    AlertKind::Captcha,
    AlertKind::Security,
    AlertKind::PaymentsDown,
];

const OTHER_GROUP: &str = "Другое";
const GROUPS: [(&str, &[AlertKind]); 5] = [
    (
        "Деньги",
        &[
            AlertKind::Sales,
            AlertKind::Orders,
            AlertKind::Stars,
            AlertKind::Refunds,
            AlertKind::Withdrawals,
            AlertKind::Payments,
            AlertKind::PaymentsDown,
            AlertKind::RevenueLow,
        ],
    ),
    (
        "Клиенты",
        &[
            AlertKind::Support,
            AlertKind::SupportReplies,
            AlertKind::SupportLate,
            AlertKind::Clients,
            AlertKind::Trials,
            AlertKind::Traffic,
            AlertKind::Automations,
            AlertKind::Prizes,
            AlertKind::Carryover,
            AlertKind::Torrents,
            AlertKind::Antishare,
            AlertKind::Blocks,
        ],
    ),
    (
        "Инфраструктура",
        &[
            AlertKind::Nodes,
            AlertKind::Proxy,
            AlertKind::Bot,
            AlertKind::Captcha,
            AlertKind::Backups,
            AlertKind::Sync,
            AlertKind::Domains,
            AlertKind::ServerPayments,
            AlertKind::Servers,
        ],
    ),
    ("Безопасность", &[AlertKind::Security]),
    ("Отчёты", &[AlertKind::Reports]),
];

const DISCORD_HOSTS: [&str; 4] = [
    "discord.com",
    "discordapp.com",
    "ptb.discord.com",
    "canary.discord.com",
];
const SLACK_HOST: &str = "hooks.slack.com";

pub fn critical(kind: AlertKind) -> bool {
    CRITICAL.contains(&kind)
}

pub fn group_of(kind: AlertKind) -> &'static str {
    GROUPS
        .iter()
        .find(|(_, kinds)| kinds.contains(&kind))
        .map_or(OTHER_GROUP, |(title, _)| *title)
}

pub fn ordered(mut kinds: Vec<AlertKind>) -> Vec<KindChoice> {
    kinds.sort_by_key(|kind| {
        GROUPS
            .iter()
            .enumerate()
            .find_map(|(n, (_, members))| members.iter().position(|m| m == kind).map(|at| (n, at)))
            .unwrap_or((GROUPS.len(), 0))
    });
    kinds
        .into_iter()
        .map(|kind| KindChoice {
            kind,
            title: kind.title_ru(),
            topic: kind.topic_ru(),
            group: group_of(kind),
            critical: critical(kind),
        })
        .collect()
}

pub fn url_key(id: i64) -> String {
    format!("alert_channels.{id}.url")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelType {
    Telegram,
    Discord,
    Slack,
    Email,
    Webhook,
}

impl ChannelType {
    pub const ALL: [ChannelType; 5] = [
        ChannelType::Telegram,
        ChannelType::Discord,
        ChannelType::Slack,
        ChannelType::Email,
        ChannelType::Webhook,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ChannelType::Telegram => "telegram",
            ChannelType::Discord => "discord",
            ChannelType::Slack => "slack",
            ChannelType::Email => "email",
            ChannelType::Webhook => "webhook",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            ChannelType::Telegram => "Telegram",
            ChannelType::Discord => "Discord",
            ChannelType::Slack => "Slack",
            ChannelType::Email => "Почта",
            ChannelType::Webhook => "Вебхук",
        }
    }

    pub fn parse(raw: &str) -> Option<ChannelType> {
        ChannelType::ALL.into_iter().find(|t| t.as_str() == raw)
    }

    pub const fn secret_url(self) -> bool {
        matches!(self, ChannelType::Discord | ChannelType::Slack)
    }

    pub const fn batch(self) -> i64 {
        match self {
            ChannelType::Telegram => telegram::BATCH,
            ChannelType::Discord | ChannelType::Slack => 20,
            ChannelType::Email => 30,
            ChannelType::Webhook => 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quiet {
    pub from: u8,
    pub to: u8,
}

impl Quiet {
    pub fn checked(self) -> Result<Quiet, String> {
        if self.from > 23 || self.to > 23 {
            return Err("часы тишины — от 0 до 23".into());
        }
        if self.from == self.to {
            return Err("начало и конец тихих часов совпадают".into());
        }
        Ok(self)
    }

    pub fn holds(self, hour: u32) -> bool {
        let (from, to) = (u32::from(self.from), u32::from(self.to));
        if from < to {
            hour >= from && hour < to
        } else {
            hour >= from || hour < to
        }
    }

    pub fn active_at(self, now: DateTime<Utc>, offset: FixedOffset) -> bool {
        self.holds(now.with_timezone(&offset).hour())
    }

    pub fn ends_after(self, now: DateTime<Utc>, offset: FixedOffset) -> DateTime<Utc> {
        let local = now.with_timezone(&offset);
        let at = local
            .date_naive()
            .and_hms_opt(u32::from(self.to), 0, 0)
            .and_then(|naive| offset.from_local_datetime(&naive).single())
            .unwrap_or(local);
        let end = if at <= local {
            at + Duration::days(1)
        } else {
            at
        };
        end.with_timezone(&Utc)
    }

    pub fn label(self) -> String {
        format!("{:02}:00–{:02}:00", self.from, self.to)
    }

    fn of(from: Option<i16>, to: Option<i16>) -> Option<Quiet> {
        Some(Quiet {
            from: u8::try_from(from?).ok()?,
            to: u8::try_from(to?).ok()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KindChoice {
    pub kind: AlertKind,
    pub title: &'static str,
    pub topic: &'static str,
    pub group: &'static str,
    pub critical: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rules {
    pub channels_max: i64,
    pub attempts: u32,
    pub keep_days: i64,
    pub stale_hours: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupState {
    pub linked: bool,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MailState {
    pub ready: bool,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EndpointChoice {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebhooksState {
    pub enabled: bool,
    pub endpoints: Vec<EndpointChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelView {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: ChannelType,
    pub name: String,
    pub target: Option<String>,
    pub email: Option<String>,
    pub endpoint_id: Option<i64>,
    pub telegram: Option<TelegramView>,
    pub kinds: Vec<String>,
    pub quiet: Option<Quiet>,
    pub active: bool,
    pub failures: i32,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub pending: i64,
    pub held: i64,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overview {
    pub channels: Vec<ChannelView>,
    pub kinds: Vec<KindChoice>,
    pub rules: Rules,
    pub group: GroupState,
    pub mail: MailState,
    pub webhooks: WebhooksState,
    pub utc_offset: String,
    pub reports: ReportsView,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct ChannelInput {
    #[serde(rename = "type", default)]
    pub kind: Option<ChannelType>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub endpoint_id: Option<i64>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub chat_id: Option<i64>,
    #[serde(default)]
    pub by_topic: Option<bool>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub quiet: Option<Quiet>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub ok: bool,
    pub error: Option<String>,
}

fn invalid(message: impl Into<String>) -> ServiceError {
    ServiceError::rejected(
        "validation.invalid_value",
        crate::webhooks::sentence(&message.into()),
    )
}

fn wrong_url(kind: ChannelType) -> String {
    match kind {
        ChannelType::Slack => {
            "это не адрес вебхука Slack: он начинается с https://hooks.slack.com/services/".into()
        }
        _ => {
            "это не адрес вебхука Discord: он начинается с https://discord.com/api/webhooks/".into()
        }
    }
}

fn token(part: &str) -> bool {
    !part.is_empty()
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn check_url(kind: ChannelType, raw: &str, loopback: bool) -> Result<Url, String> {
    let url = Url::parse(raw.trim()).map_err(|_| wrong_url(kind))?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(wrong_url(kind));
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let local = loopback
        && url.scheme() == "http"
        && matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    if !local && (url.scheme() != "https" || url.port().is_some()) {
        return Err(wrong_url(kind));
    }
    let parts: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let fits = match kind {
        ChannelType::Discord => {
            let rest: &[&str] = match parts.as_slice() {
                ["api", version, rest @ ..]
                    if version.len() > 1
                        && version.starts_with('v')
                        && version[1..].chars().all(|c| c.is_ascii_digit()) =>
                {
                    rest
                }
                ["api", rest @ ..] => rest,
                _ => &[],
            };
            (local || DISCORD_HOSTS.contains(&host.as_str()))
                && matches!(rest, ["webhooks", id, secret]
                    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && token(secret))
        }
        ChannelType::Slack => {
            (local || host == SLACK_HOST)
                && matches!(parts.as_slice(), ["services", a, b, c] if token(a) && token(b) && token(c))
        }
        _ => false,
    };
    if fits { Ok(url) } else { Err(wrong_url(kind)) }
}

pub fn url_hint(raw: &str) -> String {
    let Ok(url) = Url::parse(raw) else {
        return "…".into();
    };
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_string(),
    };
    let parts: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let prefix = match parts.first() {
        Some(&"api") => "/api/webhooks",
        Some(&"services") => "/services",
        _ => "",
    };
    let last = parts.last().copied().unwrap_or_default();
    let chars: Vec<char> = last.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    format!("{host}{prefix}/…{tail}")
}

fn clean_name(raw: &str, kind: ChannelType) -> ServiceResult<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > NAME_MAX {
        return Err(invalid(format!("название — не длиннее {NAME_MAX} знаков")));
    }
    Ok(if name.is_empty() {
        kind.title().to_string()
    } else {
        name
    })
}

fn chosen_kinds(raw: &[String]) -> ServiceResult<Vec<String>> {
    let mut picked: BTreeSet<AlertKind> = BTreeSet::new();
    for name in raw {
        let kind = AlertKind::parse(name.trim())
            .ok_or_else(|| invalid(format!("неизвестный вид уведомления «{name}»")))?;
        picked.insert(kind);
    }
    if picked.is_empty() {
        return Err(invalid("отметьте хотя бы одно уведомление"));
    }
    Ok(AlertKind::ALL
        .into_iter()
        .filter(|k| picked.contains(k))
        .map(|k| k.as_str().to_string())
        .collect())
}

fn offset_label(offset: FixedOffset) -> String {
    let total = offset.local_minus_utc() / 60;
    let sign = if total < 0 { '-' } else { '+' };
    let total = total.abs();
    format!("{sign}{:02}:{:02}", total / 60, total % 60)
}

fn host_of(raw: &str) -> String {
    Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

pub(crate) fn kind_title(kind: &str) -> &'static str {
    AlertKind::parse(kind).map_or("Уведомление", AlertKind::topic_ru)
}

#[derive(Debug, Clone)]
struct Settled {
    name: String,
    url: Option<Url>,
    email: Option<String>,
    endpoint_id: Option<i64>,
    webhook_name: Option<String>,
    kinds: Vec<String>,
    quiet: Option<Quiet>,
}

#[derive(Clone)]
pub struct AlertChannels {
    services: Services,
}

impl AlertChannels {
    pub fn new(services: &Services) -> Self {
        AlertChannels {
            services: services.clone(),
        }
    }

    fn ensure_enabled(&self) -> ServiceResult<()> {
        if self.services.modules().is_enabled(ModuleId::AlertChannels) {
            Ok(())
        } else {
            Err(ServiceError::Module(ModuleError::Disabled(
                ModuleId::AlertChannels,
            )))
        }
    }

    fn loopback(&self) -> bool {
        self.services.env().webhooks_loopback
    }

    pub fn kinds(&self) -> Vec<KindChoice> {
        ordered(self.services.alerts().kinds())
    }

    pub fn rules() -> Rules {
        Rules {
            channels_max: CHANNELS_MAX,
            attempts: MAX_ATTEMPTS,
            keep_days: KEEP_DAYS,
            stale_hours: STALE_HOURS,
        }
    }

    async fn view(&self, db: &mut impl Db, row: ChannelRow) -> ServiceResult<ChannelView> {
        let kind = ChannelType::parse(&row.kind).unwrap_or(ChannelType::Webhook);
        let mut problem = None;
        let mut telegram = None;
        let target = match kind {
            ChannelType::Telegram => {
                problem = self.telegram_problem(db, &row).await;
                telegram = Some(TelegramView::of(&row));
                row.chat_title
                    .clone()
                    .or_else(|| row.chat_id.map(|id| id.to_string()))
            }
            ChannelType::Discord | ChannelType::Slack => {
                match read_secret(db, self.services.secrets(), &url_key(row.id)).await {
                    Ok(Some(url)) => Some(url_hint(&url)),
                    _ => {
                        problem = Some(
                            "адрес не прочитан: проверьте, что SN_SECRET_KEY не менялся, или введите адрес заново"
                                .to_string(),
                        );
                        None
                    }
                }
            }
            ChannelType::Email => {
                if let Err(reason) = self.services.mail().readiness() {
                    problem = Some(format!("письма не уйдут: {reason}"));
                }
                row.email.clone()
            }
            ChannelType::Webhook => match row.endpoint_id {
                Some(id) => match store::endpoint_name(db, id).await? {
                    Some((name, active)) => {
                        if !self.services.modules().is_enabled(ModuleId::Webhooks) {
                            problem = Some("модуль «Вебхуки» выключен".into());
                        } else if !active {
                            problem = Some(format!("адрес «{name}» выключен в модуле «Вебхуки»"));
                        }
                        Some(name)
                    }
                    None => {
                        problem = Some("адрес вебхука удалён в модуле «Вебхуки»".into());
                        None
                    }
                },
                None => {
                    problem = Some("адрес вебхука удалён в модуле «Вебхуки»".into());
                    None
                }
            },
        };
        Ok(ChannelView {
            id: row.id,
            kind,
            name: row.name,
            target,
            email: row.email,
            endpoint_id: row.endpoint_id,
            telegram,
            kinds: row.kinds,
            quiet: Quiet::of(row.quiet_from, row.quiet_to),
            active: row.active,
            failures: row.failures,
            last_ok_at: row.last_ok_at,
            last_error: row.last_error,
            last_error_at: row.last_error_at,
            pending: row.pending,
            held: row.held,
            problem,
        })
    }

    async fn row(&self, db: &mut impl Db, id: i64) -> ServiceResult<ChannelRow> {
        store::get(db, id)
            .await?
            .ok_or(ServiceError::NotFound("канал уведомлений"))
    }

    pub async fn overview(&self) -> ServiceResult<Overview> {
        self.ensure_enabled()?;
        let group = self.services.alerts().config().await?;
        let mut conn = self.services.store().conn().await?;
        let rows = store::list(&mut conn).await?;
        let mut channels = Vec::with_capacity(rows.len());
        for row in rows {
            channels.push(self.view(&mut conn, row).await?);
        }
        let webhooks_on = self.services.modules().is_enabled(ModuleId::Webhooks);
        let endpoints = if webhooks_on {
            store::endpoints(&mut conn)
                .await?
                .into_iter()
                .map(|(id, name, url, active)| EndpointChoice {
                    id,
                    name,
                    host: host_of(&url),
                    active,
                })
                .collect()
        } else {
            Vec::new()
        };
        let mail = match self.services.mail().readiness() {
            Ok(_) => MailState {
                ready: true,
                problem: None,
            },
            Err(reason) => MailState {
                ready: false,
                problem: Some(reason),
            },
        };
        let reports = self.reports_view(&mut conn, &group).await?;
        Ok(Overview {
            channels,
            kinds: self.kinds(),
            rules: Self::rules(),
            group: GroupState {
                linked: group.chat_id.is_some(),
                title: group.title,
            },
            mail,
            webhooks: WebhooksState {
                enabled: webhooks_on,
                endpoints,
            },
            utc_offset: offset_label(self.services.settings().remna_offset()),
            reports,
        })
    }

    async fn settle(
        &self,
        db: &mut impl Db,
        kind: ChannelType,
        input: &ChannelInput,
        creating: bool,
    ) -> ServiceResult<Settled> {
        let name = clean_name(&input.name, kind)?;
        let kinds = chosen_kinds(&input.kinds)?;
        let quiet = input
            .quiet
            .map(Quiet::checked)
            .transpose()
            .map_err(invalid)?;
        let mut settled = Settled {
            name,
            url: None,
            email: None,
            endpoint_id: None,
            webhook_name: None,
            kinds,
            quiet,
        };
        match kind {
            ChannelType::Telegram => {}
            ChannelType::Discord | ChannelType::Slack => {
                let raw = input.url.as_deref().map(str::trim).unwrap_or_default();
                if raw.is_empty() {
                    if creating {
                        return Err(invalid(match kind {
                            ChannelType::Slack => "вставьте адрес вебхука Slack",
                            _ => "вставьте адрес вебхука Discord",
                        }));
                    }
                } else {
                    settled.url = Some(check_url(kind, raw, self.loopback()).map_err(invalid)?);
                }
            }
            ChannelType::Email => {
                let raw = input.email.as_deref().map(str::trim).unwrap_or_default();
                let email = normalize_identity(IdentityKind::Email, raw)
                    .map_err(|_| invalid("адрес почты записан неверно"))?;
                settled.email = Some(email);
            }
            ChannelType::Webhook => {
                if !self.services.modules().is_enabled(ModuleId::Webhooks) {
                    return Err(invalid(
                        "включите модуль «Вебхуки» и добавьте в нём адрес, затем выберите его здесь",
                    ));
                }
                let id = input
                    .endpoint_id
                    .ok_or_else(|| invalid("выберите адрес из модуля «Вебхуки»"))?;
                let Some((webhook, _)) = store::endpoint_name(db, id).await? else {
                    return Err(invalid("адрес вебхука не найден"));
                };
                settled.endpoint_id = Some(id);
                settled.webhook_name = Some(webhook);
            }
        }
        Ok(settled)
    }

    fn audit_details(
        kind: ChannelType,
        settled: &Settled,
        view: &ChannelView,
    ) -> serde_json::Value {
        let mut details = serde_json::json!({
            "name": settled.name,
            "channel": kind.title(),
            "alerts": settled.kinds.iter().map(|k| kind_title(k)).collect::<Vec<_>>(),
            "quiet_hours": settled.quiet.map(Quiet::label),
        });
        match kind {
            ChannelType::Discord | ChannelType::Slack => {
                if let Some(url) = &settled.url {
                    details["host"] = serde_json::json!(url.host_str().unwrap_or_default());
                }
            }
            ChannelType::Email => details["email"] = serde_json::json!(settled.email),
            ChannelType::Webhook => details["webhook"] = serde_json::json!(settled.webhook_name),
            ChannelType::Telegram => {
                if let Some(telegram) = &view.telegram {
                    details["bot"] = serde_json::json!(format!("@{}", telegram.bot));
                    details["group"] = serde_json::json!(telegram.title);
                    details["by_topic"] = serde_json::json!(telegram.by_topic);
                }
            }
        }
        details
    }

    fn audit_short(row: &ChannelRow) -> serde_json::Value {
        serde_json::json!({
            "name": row.name,
            "channel": ChannelType::parse(&row.kind).map(ChannelType::title),
        })
    }

    pub async fn create(
        &self,
        actor: &AdminPrincipal,
        input: &ChannelInput,
    ) -> ServiceResult<ChannelView> {
        self.ensure_enabled()?;
        let kind = input.kind.ok_or_else(|| {
            invalid("выберите, куда присылать: Telegram, Discord, Slack, почта или вебхук")
        })?;
        let ready = self.prepare(kind, input, None).await?;
        let mut tx = self.services.store().begin().await?;
        if store::count(&mut tx).await? >= CHANNELS_MAX {
            return Err(invalid(format!("каналов не больше {CHANNELS_MAX}")));
        }
        let settled = self.settle(&mut tx, kind, input, true).await?;
        let id = store::insert(
            &mut tx,
            &store::Fields {
                kind: kind.as_str(),
                name: &settled.name,
                email: settled.email.as_deref(),
                endpoint_id: settled.endpoint_id,
                bot_username: ready.bot.as_ref().map(|bot| bot.username.as_str()),
                by_topic: input.by_topic.unwrap_or(true),
                kinds: &settled.kinds,
                quiet_from: settled.quiet.map(|q| i16::from(q.from)),
                quiet_to: settled.quiet.map(|q| i16::from(q.to)),
            },
            actor.admin_id,
        )
        .await?;
        if let Some(url) = &settled.url {
            write_secret(
                &mut tx,
                self.services.secrets(),
                &url_key(id),
                Some(url.as_str()),
                Some(actor.admin_id),
            )
            .await?;
        }
        self.settle_telegram(&mut tx, actor, id, &ready).await?;
        let row = self.row(&mut tx, id).await?;
        let view = self.view(&mut tx, row).await?;
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "alert_channels.created",
                "alert_channel",
                Some(id),
                Self::audit_details(kind, &settled, &view),
            ))
            .await?;
        tx.commit().await?;
        Ok(view)
    }

    pub async fn update(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        input: &ChannelInput,
    ) -> ServiceResult<ChannelView> {
        self.ensure_enabled()?;
        let mut conn = self.services.store().conn().await?;
        let row = self.row(&mut conn, id).await?;
        drop(conn);
        let kind = ChannelType::parse(&row.kind).unwrap_or(ChannelType::Webhook);
        if input.kind.is_some_and(|k| k != kind) {
            return Err(invalid(
                "тип канала не меняется: удалите канал и добавьте новый",
            ));
        }
        let ready = self.prepare(kind, input, Some(&row)).await?;
        let mut tx = self.services.store().begin().await?;
        let before = self.row(&mut tx, id).await?;
        let by_topic = input.by_topic.unwrap_or(before.by_topic);
        let settled = self.settle(&mut tx, kind, input, false).await?;
        let mut changed = Vec::new();
        if settled.name != before.name {
            changed.push("name");
        }
        if settled.url.is_some() {
            changed.push("url");
        }
        if kind == ChannelType::Email && settled.email != before.email {
            changed.push("email");
        }
        if kind == ChannelType::Webhook && settled.endpoint_id != before.endpoint_id {
            changed.push("endpoint");
        }
        if ready.bot.is_some() {
            changed.push("token");
        }
        if ready.lost_group
            || ready
                .group
                .as_ref()
                .is_some_and(|g| before.chat_id != Some(g.id))
        {
            changed.push("group");
        }
        if kind == ChannelType::Telegram && by_topic != before.by_topic {
            changed.push("by_topic");
        }
        if settled.kinds != before.kinds {
            changed.push("kinds");
        }
        if settled.quiet != Quiet::of(before.quiet_from, before.quiet_to) {
            changed.push("quiet");
        }
        if changed.is_empty() {
            let view = self.view(&mut tx, before).await?;
            tx.commit().await?;
            return Ok(view);
        }
        store::update(
            &mut tx,
            id,
            &store::Fields {
                kind: kind.as_str(),
                name: &settled.name,
                email: settled.email.as_deref().or(before.email.as_deref()),
                endpoint_id: settled.endpoint_id.or(before.endpoint_id),
                bot_username: ready.bot.as_ref().map(|bot| bot.username.as_str()),
                by_topic,
                kinds: &settled.kinds,
                quiet_from: settled.quiet.map(|q| i16::from(q.from)),
                quiet_to: settled.quiet.map(|q| i16::from(q.to)),
            },
            actor.admin_id,
        )
        .await?;
        if let Some(url) = &settled.url {
            write_secret(
                &mut tx,
                self.services.secrets(),
                &url_key(id),
                Some(url.as_str()),
                Some(actor.admin_id),
            )
            .await?;
        }
        self.settle_telegram(&mut tx, actor, id, &ready).await?;
        let row = self.row(&mut tx, id).await?;
        let view = self.view(&mut tx, row).await?;
        let mut details = Self::audit_details(kind, &settled, &view);
        details["changed"] = serde_json::json!(changed);
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "alert_channels.updated",
                "alert_channel",
                Some(id),
                details,
            ))
            .await?;
        tx.commit().await?;
        Ok(view)
    }

    pub async fn set_active(
        &self,
        actor: &AdminPrincipal,
        id: i64,
        active: bool,
    ) -> ServiceResult<ChannelView> {
        self.ensure_enabled()?;
        let mut tx = self.services.store().begin().await?;
        let before = self.row(&mut tx, id).await?;
        if store::set_active(&mut tx, id, active, actor.admin_id).await? {
            if !active {
                store::skip_pending(&mut tx, id, "канал выключен").await?;
            }
            tx.audit()
                .record(&Actor::Admin(actor.admin_id).audit(
                    if active {
                        "alert_channels.enabled"
                    } else {
                        "alert_channels.disabled"
                    },
                    "alert_channel",
                    Some(id),
                    Self::audit_short(&before),
                ))
                .await?;
        }
        let row = self.row(&mut tx, id).await?;
        let view = self.view(&mut tx, row).await?;
        tx.commit().await?;
        Ok(view)
    }

    pub async fn delete(&self, actor: &AdminPrincipal, id: i64) -> ServiceResult<()> {
        self.ensure_enabled()?;
        let mut tx = self.services.store().begin().await?;
        let before = self.row(&mut tx, id).await?;
        if !store::delete(&mut tx, id).await? {
            return Err(ServiceError::NotFound("канал уведомлений"));
        }
        for key in [url_key(id), telegram::token_key(id)] {
            write_secret(
                &mut tx,
                self.services.secrets(),
                &key,
                None,
                Some(actor.admin_id),
            )
            .await?;
        }
        tx.audit()
            .record(&Actor::Admin(actor.admin_id).audit(
                "alert_channels.deleted",
                "alert_channel",
                Some(id),
                Self::audit_short(&before),
            ))
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn test(&self, id: i64) -> ServiceResult<Checked> {
        self.ensure_enabled()?;
        let mut conn = self.services.store().conn().await?;
        let row = self.row(&mut conn, id).await?;
        drop(conn);
        if ChannelType::parse(&row.kind) == Some(ChannelType::Telegram)
            && let Some(problem) = self.refresh_group(&row).await?
        {
            return Ok(Checked {
                ok: false,
                error: Some(problem),
            });
        }
        let sender = Sender::new(self.services.clone());
        let item = Item::test(&row.name, self.services.now());
        match sender.deliver_to(&row, std::slice::from_ref(&item)).await {
            Ok(()) => Ok(Checked {
                ok: true,
                error: None,
            }),
            Err(failure) => Ok(Checked {
                ok: false,
                error: Some(failure.text),
            }),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tap {
    on: bool,
    linked: bool,
    wants: BTreeMap<AlertKind, Vec<(i64, Option<Quiet>)>>,
    widened: BTreeSet<AlertKind>,
    groups: BTreeSet<i64>,
}

impl Tap {
    pub async fn load(services: &Services, group: &AlertsConfig) -> ServiceResult<Tap> {
        if !services.modules().is_enabled(ModuleId::AlertChannels) {
            return Ok(Tap::default());
        }
        let mut conn = services.store().conn().await?;
        let routes = store::routes(&mut conn).await?;
        drop(conn);
        let mut wants: BTreeMap<AlertKind, Vec<(i64, Option<Quiet>)>> = BTreeMap::new();
        let mut groups = BTreeSet::new();
        for route in routes {
            if ChannelType::parse(&route.kind) == Some(ChannelType::Telegram) {
                groups.insert(route.id);
            }
            let quiet = Quiet::of(route.quiet_from, route.quiet_to);
            for kind in route.kinds.iter().filter_map(|k| AlertKind::parse(k)) {
                wants.entry(kind).or_default().push((route.id, quiet));
            }
        }
        let linked = group.chat_id.is_some();
        let widened = AlertKind::ALL
            .into_iter()
            .filter(|k| wants.contains_key(k) && !(linked && group.route(*k).on))
            .collect();
        Ok(Tap {
            on: true,
            linked,
            wants,
            widened,
            groups,
        })
    }

    pub fn config(&self, group: &AlertsConfig) -> AlertsConfig {
        let mut config = group.clone();
        if !self.on || self.wants.is_empty() {
            return config;
        }
        for kind in AlertKind::ALL {
            let route = group.route(kind);
            let wanted = self.wants.contains_key(&kind);
            let on = if self.linked {
                route.on || wanted
            } else {
                wanted
            };
            if on != route.on {
                config.set_route(
                    kind,
                    AlertRoute {
                        on,
                        topic: route.topic,
                    },
                );
            }
        }
        config
    }

    pub fn hears(&self, group: &AlertsConfig, kind: AlertKind) -> bool {
        self.wants.contains_key(&kind) || (group.chat_id.is_some() && group.route(kind).on)
    }

    pub async fn reports(&self, services: &Services, group: &AlertsConfig) -> Vec<Alert> {
        if !self.on {
            return Vec::new();
        }
        let wanted = self.wants.contains_key(&AlertKind::Reports) || reports::for_group(group);
        match reports::take(services, wanted).await {
            Ok(alerts) => alerts,
            Err(err) => {
                tracing::warn!(error = %err, "отчёты по расписанию не собрались");
                Vec::new()
            }
        }
    }

    pub async fn split(
        &self,
        services: &Services,
        alerts: Vec<Alert>,
    ) -> ServiceResult<Vec<Alert>> {
        if !self.on || self.wants.is_empty() {
            return Ok(alerts);
        }
        let now = services.now();
        let offset = services.settings().remna_offset();
        let public: Vec<Option<String>> = alerts
            .iter()
            .map(|alert| {
                (alert.kind == AlertKind::Withdrawals)
                    .then(|| crate::alerts::payout::without_details(&alert.html))
            })
            .collect();
        let mut rows = Vec::new();
        for (alert, public) in alerts.iter().zip(&public) {
            let Some(targets) = self.wants.get(&alert.kind) else {
                continue;
            };
            for (channel_id, quiet) in targets {
                let hold = quiet.filter(|q| !critical(alert.kind) && q.active_at(now, offset));
                rows.push(store::NewItem {
                    channel_id: *channel_id,
                    kind: alert.kind.as_str(),
                    html: public
                        .as_deref()
                        .filter(|_| !self.groups.contains(channel_id))
                        .unwrap_or(&alert.html),
                    path: &alert.path,
                    held: hold.is_some(),
                    next_at: hold.map_or(now, |q| q.ends_after(now, offset)),
                    created_at: now,
                });
            }
        }
        if !rows.is_empty() {
            let mut conn = services.store().conn().await?;
            store::enqueue(&mut conn, &rows).await?;
        }
        if !self.linked {
            return Ok(Vec::new());
        }
        Ok(alerts
            .into_iter()
            .filter(|alert| !self.widened.contains(&alert.kind))
            .collect())
    }
}
