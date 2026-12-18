mod routes;
pub mod store;
#[cfg(test)]
mod tests;

use crate::catalog::ticket_files::{self, JPEG, PNG, WEBP};
use crate::catalog::{config_number, db_now, module_config};
use crate::context::{
    GrantRefusal, GrantSpec, GrantTarget, ModuleContext, Notification, RateLimit, SubscriptionGrant,
};
use crate::error::ModuleError;
use crate::module::{Module, ModuleConfig, ScheduledTask};
use async_trait::async_trait;
use axum::Router;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::ids::{AdminId, ClientId, PeriodId, SubscriptionId, TariffId};
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_domain::tariff::Tariff;
use sn_store::{ActorKind, AuditEntry, Db, LockSpace, StoreError, audit_entity};
use std::collections::HashMap;
use std::time::Duration as StdDuration;
use store::{Counts, FileInfo, Filter, Request, Status};

pub const MAX_FILES: usize = 5;
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
pub const SERVICE_MAX: usize = 100;
pub const MESSAGE_MAX: usize = 1000;
pub const ANSWER_MAX: usize = 500;
pub const AHEAD_DAYS: i64 = 730;
pub const DEFAULT_MAX_DAYS: u32 = 180;
pub const DAYS_MAX: u32 = 3650;
pub const PENDING_HOURS: i64 = 24;
pub const LIST_LIMIT: i64 = 200;
pub const PURGE_TASK: &str = "purge";
pub const TEMPLATE_APPROVED: &str = "carryover.approved";
pub const TEMPLATE_REJECTED: &str = "carryover.rejected";
pub const WHO_OPTIONS: &[&str] = &["unpaid", "all"];

pub const UPLOADS: RateLimit = RateLimit {
    scope: "carryover_upload",
    limit: 30,
    window_seconds: 86_400,
};
pub const SENDS: RateLimit = RateLimit {
    scope: "carryover_send",
    limit: 5,
    window_seconds: 86_400,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Unpaid,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Settings {
    pub who: Who,
    pub max_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            who: Who::Unpaid,
            max_days: DEFAULT_MAX_DAYS,
        }
    }
}

impl Settings {
    pub fn parse(config: &ModuleConfig) -> Result<Settings, String> {
        let mut settings = Settings::default();
        match config.text("who") {
            None => {}
            Some("unpaid") => settings.who = Who::Unpaid,
            Some("all") => settings.who = Who::All,
            Some(_) => return Err("Кто может подать заявку: выберите из списка".into()),
        }
        match config.get("max_days") {
            None | Some(serde_json::Value::Null) => {}
            Some(serde_json::Value::String(s)) if s.trim().is_empty() => {}
            Some(_) => {
                settings.max_days = config_number(config, "max_days")
                    .and_then(|days| u32::try_from(days).ok())
                    .filter(|days| *days <= DAYS_MAX)
                    .ok_or_else(|| format!("Не больше дней: от 0 до {DAYS_MAX}"))?;
            }
        }
        Ok(settings)
    }

    pub fn of(config: &ModuleConfig) -> Settings {
        Settings::parse(config).unwrap_or_default()
    }

    pub const fn day_cap(&self) -> u32 {
        if self.max_days == 0 {
            DAYS_MAX
        } else {
            self.max_days
        }
    }
}

pub async fn settings(db: &mut impl Db) -> Result<Settings, ModuleError> {
    Ok(Settings::of(&module_config(db, ModuleId::Carryover).await?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

fn refusal(code: &'static str, message: impl Into<String>) -> CarryError {
    CarryError::Refused(Refusal {
        code,
        message: message.into(),
    })
}

#[derive(Debug)]
pub enum CarryError {
    Refused(Refusal),
    Limited,
    Grant(GrantRefusal),
    Module(ModuleError),
}

impl From<ModuleError> for CarryError {
    fn from(err: ModuleError) -> Self {
        CarryError::Module(err)
    }
}

impl From<StoreError> for CarryError {
    fn from(err: StoreError) -> Self {
        CarryError::Module(err.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub max_files: usize,
    pub max_bytes: usize,
    pub service: usize,
    pub message: usize,
    pub max_ahead_days: i64,
}

pub const LIMITS: Limits = Limits {
    max_files: MAX_FILES,
    max_bytes: MAX_BYTES,
    service: SERVICE_MAX,
    message: MESSAGE_MAX,
    max_ahead_days: AHEAD_DAYS,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientState {
    pub request: Option<Request>,
    pub allowed: bool,
    pub limits: Limits,
}

async fn may_apply(db: &mut impl Db, client_id: ClientId) -> Result<bool, ModuleError> {
    if store::blocking(db, client_id).await? {
        return Ok(false);
    }
    Ok(match settings(db).await?.who {
        Who::All => true,
        Who::Unpaid => !store::paid_before(db, client_id).await?,
    })
}

pub async fn state(ctx: &ModuleContext, client_id: ClientId) -> Result<ClientState, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    Ok(ClientState {
        request: store::latest(&mut conn, client_id).await?,
        allowed: may_apply(&mut conn, client_id).await?,
        limits: LIMITS,
    })
}

async fn limited(
    ctx: &ModuleContext,
    limit: RateLimit,
    client_id: ClientId,
) -> Result<(), CarryError> {
    if ctx
        .core
        .within_rate_limit(limit, &client_id.0.to_string())
        .await?
    {
        Ok(())
    } else {
        Err(CarryError::Limited)
    }
}

fn not_allowed() -> CarryError {
    refusal(
        "carryover.not_allowed",
        "Заявку на перенос сейчас подать нельзя",
    )
}

pub async fn upload(
    ctx: &ModuleContext,
    client_id: ClientId,
    name: &str,
    bytes: &[u8],
) -> Result<FileInfo, CarryError> {
    if bytes.len() > MAX_BYTES {
        return Err(refusal(
            "carryover.file_size",
            format!("Файл больше {} МБ", MAX_BYTES / (1024 * 1024)),
        ));
    }
    let kind = ticket_files::detect(name, bytes)
        .ok()
        .filter(|kind| [JPEG, PNG, WEBP].contains(kind))
        .ok_or_else(|| refusal("carryover.file_type", "Нужна картинка JPG, PNG или WebP"))?;
    let cleaned = ticket_files::clean(kind, bytes.to_vec())
        .ok_or_else(|| refusal("carryover.file_type", "Картинку не удалось прочитать"))?;
    {
        let mut conn = ctx.store.conn().await?;
        if !may_apply(&mut conn, client_id).await? {
            return Err(not_allowed());
        }
        if store::pending_count(&mut conn, client_id).await? >= (MAX_FILES * 2) as i64 {
            return Err(refusal(
                "carryover.too_many_files",
                format!("Можно приложить не больше {MAX_FILES} скриншотов"),
            ));
        }
    }
    limited(ctx, UPLOADS, client_id).await?;
    let mut conn = ctx.store.conn().await?;
    Ok(store::insert_file(
        &mut conn,
        &store::NewFile {
            client_id,
            mime: kind.mime,
            width: cleaned.width,
            height: cleaned.height,
            data: &cleaned.bytes,
        },
    )
    .await?)
}

pub async fn drop_file(
    ctx: &ModuleContext,
    client_id: ClientId,
    id: i64,
) -> Result<(), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    if store::drop_pending(&mut conn, client_id, id).await? {
        Ok(())
    } else {
        Err(ModuleError::NotFound("скриншот"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NewRequestBody {
    pub service: String,
    pub ends_on: NaiveDate,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub files: Vec<i64>,
}

fn clean_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn check_body(
    body: &NewRequestBody,
    today: NaiveDate,
) -> Result<(String, Option<String>, Vec<i64>), CarryError> {
    let service = clean_text(&body.service);
    if service.is_empty() || service.chars().count() > SERVICE_MAX {
        return Err(refusal(
            "carryover.service",
            format!("Название сервиса — от 1 до {SERVICE_MAX} символов"),
        ));
    }
    if body.ends_on <= today || body.ends_on > today + Duration::days(AHEAD_DAYS) {
        return Err(refusal(
            "carryover.date",
            "Дата окончания должна быть в будущем, не дальше чем через 2 года",
        ));
    }
    let message = body
        .message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    if message
        .as_ref()
        .is_some_and(|m| m.chars().count() > MESSAGE_MAX)
    {
        return Err(refusal(
            "carryover.message",
            format!("Сообщение — не больше {MESSAGE_MAX} символов"),
        ));
    }
    let mut files = body.files.clone();
    files.sort_unstable();
    files.dedup();
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(refusal(
            "carryover.files",
            format!("Приложите от 1 до {MAX_FILES} скриншотов"),
        ));
    }
    Ok((service, message, files))
}

pub async fn submit(
    ctx: &ModuleContext,
    client_id: ClientId,
    body: &NewRequestBody,
) -> Result<ClientState, CarryError> {
    let today = {
        let mut conn = ctx.store.conn().await?;
        db_now(&mut conn).await?.date_naive()
    };
    let (service, message, files) = check_body(body, today)?;
    limited(ctx, SENDS, client_id).await?;
    let mut tx = ctx.store.begin().await?;
    tx.lock(LockSpace::Client, client_id.0).await?;
    if !may_apply(&mut tx, client_id).await? {
        return Err(not_allowed());
    }
    let id = store::insert(
        &mut tx,
        &store::NewRequest {
            client_id,
            service: &service,
            ends_on: body.ends_on,
            message: message.as_deref(),
        },
    )
    .await?;
    if store::attach(&mut tx, client_id, id, &files).await? != files.len() as u64 {
        return Err(refusal(
            "carryover.files_stale",
            "Скриншоты устарели, приложите их ещё раз",
        ));
    }
    tx.commit().await?;
    Ok(state(ctx, client_id).await?)
}

pub async fn cancel(
    ctx: &ModuleContext,
    client_id: ClientId,
    id: i64,
) -> Result<ClientState, CarryError> {
    let mut tx = ctx.store.begin().await?;
    if !store::cancel(&mut tx, client_id, id).await? {
        return Err(refusal(
            "carryover.decided",
            "Заявка уже рассмотрена или отозвана",
        ));
    }
    tx.commit().await?;
    Ok(state(ctx, client_id).await?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub id: ClientId,
    pub name: Option<String>,
    pub username: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Held {
    pub id: SubscriptionId,
    pub tariff: Option<String>,
    pub expire_at: Option<DateTime<Utc>>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminRequest {
    pub id: i64,
    pub client: Person,
    pub service: String,
    pub ends_on: NaiveDate,
    pub message: Option<String>,
    pub status: Status,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub decided_by: Option<String>,
    pub days: Option<i32>,
    pub tariff: Option<String>,
    pub answer: Option<String>,
    pub files: Vec<FileInfo>,
    pub paid_before: bool,
    pub subscriptions: Vec<Held>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TariffChoice {
    pub id: TariffId,
    pub name: String,
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub items: Vec<AdminRequest>,
    pub counts: Counts,
    pub tariffs: Vec<TariffChoice>,
    pub default_tariff: Option<TariffId>,
    pub max_days: u32,
}

fn first_period(tariff: &Tariff) -> Option<PeriodId> {
    tariff
        .periods
        .iter()
        .find(|p| p.active)
        .or_else(|| tariff.periods.first())
        .map(|p| p.id)
}

async fn holdings(
    db: &mut impl Db,
    client_id: ClientId,
    names: &HashMap<TariffId, String>,
    now: DateTime<Utc>,
) -> Result<Vec<Held>, ModuleError> {
    Ok(db
        .subscriptions()
        .by_client(client_id)
        .await?
        .into_iter()
        .filter(|s| s.ended_at.is_none())
        .map(|s| Held {
            id: s.id,
            tariff: s.tariff_id.and_then(|id| names.get(&id).cloned()),
            expire_at: s.mirror.expire_at,
            active: s.mirror.expire_at.is_some_and(|at| at > now),
        })
        .collect())
}

pub async fn listing(ctx: &ModuleContext, filter: Filter) -> Result<Listing, ModuleError> {
    let mut conn = ctx.store.conn().await?;
    let now = db_now(&mut conn).await?;
    let requests = store::list(&mut conn, filter, LIST_LIMIT).await?;
    let ids: Vec<i64> = requests.iter().map(|r| r.id).collect();
    let mut files: HashMap<i64, Vec<FileInfo>> = HashMap::new();
    for file in store::files_of(&mut conn, &ids).await? {
        if let Some(request) = file.request_id {
            files.entry(request).or_default().push(file);
        }
    }
    let mut clients: Vec<ClientId> = requests.iter().map(|r| r.client_id).collect();
    clients.sort_unstable_by_key(|c| c.0);
    clients.dedup();
    let people = conn.clients().people(&clients).await?;
    let all_tariffs = conn.tariffs().list(true).await?;
    let names: HashMap<TariffId, String> =
        all_tariffs.iter().map(|t| (t.id, t.name.clone())).collect();
    let mut items = Vec::with_capacity(requests.len());
    for request in requests {
        let person = people.get(&request.client_id);
        let subscriptions = if request.status == Status::Open {
            holdings(&mut conn, request.client_id, &names, now).await?
        } else {
            Vec::new()
        };
        let paid_before = request.status == Status::Open
            && store::paid_before(&mut conn, request.client_id).await?;
        items.push(AdminRequest {
            id: request.id,
            client: Person {
                id: request.client_id,
                name: person.and_then(|p| p.name.clone()),
                username: person.and_then(|p| p.telegram_username.clone()),
                email: person.and_then(|p| p.email.clone()),
            },
            files: files.remove(&request.id).unwrap_or_default(),
            service: request.service,
            ends_on: request.ends_on,
            message: request.message,
            status: request.status,
            created_at: request.created_at,
            decided_at: request.decided_at,
            decided_by: request.decider,
            days: request.days,
            tariff: request.tariff_name,
            answer: request.answer,
            paid_before,
            subscriptions,
        });
    }
    let tariffs: Vec<TariffChoice> = all_tariffs
        .iter()
        .map(|t| TariffChoice {
            id: t.id,
            name: t.name.clone(),
            ready: first_period(t).is_some(),
        })
        .collect();
    let default_tariff = all_tariffs
        .iter()
        .find(|t| t.on_sale && first_period(t).is_some())
        .map(|t| t.id);
    Ok(Listing {
        items,
        counts: store::counts(&mut conn).await?,
        tariffs,
        default_tariff,
        max_days: settings(&mut conn).await?.day_cap(),
    })
}

pub async fn admin_file(ctx: &ModuleContext, id: i64) -> Result<(String, Vec<u8>), ModuleError> {
    let mut conn = ctx.store.conn().await?;
    store::file(&mut conn, id)
        .await?
        .ok_or(ModuleError::NotFound("скриншот"))
}

fn answer_of(text: Option<&str>) -> Result<Option<String>, CarryError> {
    let answer = text
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string);
    if answer
        .as_ref()
        .is_some_and(|a| a.chars().count() > ANSWER_MAX)
    {
        return Err(refusal(
            "carryover.answer",
            format!("Сообщение клиенту — не больше {ANSWER_MAX} символов"),
        ));
    }
    Ok(answer)
}

fn audit(
    admin: AdminId,
    action: &str,
    request: &Request,
    details: serde_json::Value,
) -> AuditEntry {
    let mut details = details;
    if let Some(map) = details.as_object_mut() {
        map.insert("request_id".into(), request.id.into());
        map.insert("service".into(), request.service.clone().into());
    }
    AuditEntry {
        actor_kind: ActorKind::Admin,
        actor_id: Some(admin.0),
        action: action.to_string(),
        entity_kind: Some(audit_entity::CLIENT.into()),
        entity_id: Some(request.client_id.0),
        details,
        ip: None,
    }
}

async fn open_request(db: &mut impl Db, id: i64) -> Result<Request, CarryError> {
    let request = store::find(db, id)
        .await?
        .ok_or(CarryError::Module(ModuleError::NotFound("заявка")))?;
    if request.status != Status::Open {
        return Err(refusal(
            "carryover.decided",
            "Заявка уже рассмотрена или отозвана",
        ));
    }
    Ok(request)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApproveBody {
    pub tariff_id: TariffId,
    pub days: u32,
    #[serde(default)]
    pub subscription_id: Option<SubscriptionId>,
    #[serde(default)]
    pub new_subscription: bool,
    #[serde(default)]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decided {
    pub id: i64,
    pub status: Status,
    pub subscription_id: Option<SubscriptionId>,
}

pub async fn approve(
    ctx: &ModuleContext,
    admin: AdminId,
    id: i64,
    body: &ApproveBody,
) -> Result<Decided, CarryError> {
    let answer = answer_of(body.answer.as_deref())?;
    let mut tx = ctx.store.begin().await?;
    let cap = settings(&mut tx).await?.day_cap();
    if body.days == 0 || body.days > cap {
        return Err(refusal(
            "carryover.days",
            format!("Срок — от 1 до {cap} дней"),
        ));
    }
    let request = open_request(&mut tx, id).await?;
    tx.lock(LockSpace::Client, request.client_id.0).await?;
    let request = open_request(&mut tx, id).await?;
    let tariff = match tx.tariffs().get(body.tariff_id).await {
        Ok(tariff) => tariff,
        Err(StoreError::NotFound(_)) => {
            return Err(refusal("carryover.tariff", "Тариф не найден"));
        }
        Err(err) => return Err(err.into()),
    };
    let period_id = first_period(&tariff)
        .ok_or_else(|| refusal("carryover.tariff", "У тарифа нет ни одного срока"))?;
    let grant = SubscriptionGrant {
        client_id: request.client_id,
        module: ModuleId::Carryover,
        reference: format!("carryover:{}", request.id),
        label: format!("Перенос из «{}»", request.service),
        spec: GrantSpec::Tariff {
            tariff_id: tariff.id,
            period_id,
            days: body.days,
        },
        target: match (body.subscription_id, body.new_subscription) {
            (Some(id), _) => GrantTarget::Subscription(id),
            (None, true) => GrantTarget::New,
            (None, false) => GrantTarget::Auto,
        },
    };
    let granted = ctx
        .core
        .grant_subscription(&mut tx, &grant)
        .await?
        .map_err(CarryError::Grant)?;
    if !store::approve(
        &mut tx,
        &store::Approval {
            id,
            admin,
            days: body.days,
            tariff_name: &tariff.name,
            order_id: granted.order_id,
            answer: answer.as_deref(),
        },
    )
    .await?
    {
        return Err(refusal(
            "carryover.decided",
            "Заявка уже рассмотрена или отозвана",
        ));
    }
    tx.audit()
        .record(&audit(
            admin,
            "carryover.approved",
            &request,
            serde_json::json!({
                "days": body.days,
                "tariff": tariff.name,
                "order_id": granted.order_id,
                "subscription_id": granted.subscription_id,
            }),
        ))
        .await?;
    ctx.core
        .notify_in(
            &mut tx,
            request.client_id,
            Notification {
                template: TEMPLATE_APPROVED.into(),
                params: serde_json::json!({
                    "service": request.service,
                    "days": body.days,
                    "answer": answer,
                }),
            },
        )
        .await?;
    tx.commit().await?;
    Ok(Decided {
        id,
        status: Status::Approved,
        subscription_id: granted.subscription_id,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RejectBody {
    pub answer: String,
}

pub async fn reject(
    ctx: &ModuleContext,
    admin: AdminId,
    id: i64,
    body: &RejectBody,
) -> Result<Decided, CarryError> {
    let answer = answer_of(Some(&body.answer))?
        .ok_or_else(|| refusal("carryover.answer", "Напишите причину отказа"))?;
    let mut tx = ctx.store.begin().await?;
    let request = open_request(&mut tx, id).await?;
    if !store::reject(&mut tx, id, admin, &answer).await? {
        return Err(refusal(
            "carryover.decided",
            "Заявка уже рассмотрена или отозвана",
        ));
    }
    tx.audit()
        .record(&audit(
            admin,
            "carryover.rejected",
            &request,
            serde_json::json!({ "answer": answer }),
        ))
        .await?;
    ctx.core
        .notify_in(
            &mut tx,
            request.client_id,
            Notification {
                template: TEMPLATE_REJECTED.into(),
                params: serde_json::json!({
                    "service": request.service,
                    "answer": answer,
                }),
            },
        )
        .await?;
    tx.commit().await?;
    Ok(Decided {
        id,
        status: Status::Rejected,
        subscription_id: None,
    })
}

pub async fn remove(ctx: &ModuleContext, admin: AdminId, id: i64) -> Result<(), ModuleError> {
    let mut tx = ctx.store.begin().await?;
    let request = store::find(&mut tx, id)
        .await?
        .ok_or(ModuleError::NotFound("заявка"))?;
    store::remove(&mut tx, id).await?;
    tx.audit()
        .record(&audit(
            admin,
            "carryover.deleted",
            &request,
            serde_json::json!({}),
        ))
        .await?;
    tx.commit().await?;
    Ok(())
}

pub struct CarryoverModule;

#[async_trait]
impl Module for CarryoverModule {
    fn id(&self) -> ModuleId {
        ModuleId::Carryover
    }

    fn settings_schema(&self) -> Vec<SettingField> {
        vec![
            SettingField::select(
                "who",
                "Кто может подать заявку",
                "Клиентов, которые уже платили, обычно не нужно переманивать",
                WHO_OPTIONS,
            )
            .labels(&["Только клиенты без оплат", "Все клиенты"])
            .with_default("unpaid"),
            SettingField::number(
                "max_days",
                "Не больше дней",
                "Самый большой срок, который можно выдать по одной заявке. 0 — без предела, но не больше 3650",
            )
            .with_default("180"),
        ]
    }

    fn validate_config(&self, config: &ModuleConfig) -> Result<(), ModuleError> {
        Settings::parse(config)
            .map(|_| ())
            .map_err(ModuleError::Invalid)
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::admin(ctx))
    }

    fn client_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(routes::client(ctx))
    }

    fn cleanup_tasks(&self) -> Vec<ScheduledTask> {
        vec![ScheduledTask {
            name: PURGE_TASK,
            every: StdDuration::from_secs(3600),
        }]
    }

    async fn run_task(&self, ctx: &ModuleContext, task: &str) -> Result<(), ModuleError> {
        if task != PURGE_TASK {
            return Err(ModuleError::Invalid(format!("у модуля нет задачи {task}")));
        }
        let mut conn = ctx.store.conn().await?;
        let removed = store::purge_pending(&mut conn, PENDING_HOURS).await?;
        if removed > 0 {
            tracing::info!(removed, "неприложенные скриншоты переноса удалены");
        }
        Ok(())
    }
}
