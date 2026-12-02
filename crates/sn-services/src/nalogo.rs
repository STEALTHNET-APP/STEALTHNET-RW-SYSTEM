//! Чеки «Мой налог» (lknpd.nalog.ru) для самозанятых.
//!
//! Очередь `nalogo_receipts` наполняет модуль `nalogo` по событию оплаты.
//! Здесь фоновая задача выбивает чеки и отправляет их клиентам.
//!
//! Статусы записи:
//! - `pending` — чек ещё не запрашивали, или запрос точно не дошёл;
//! - `unknown` — запрос ушёл, а ответа нет: чек мог создаться. Перед
//!   повтором ищем его в списке доходов по времени операции и сумме,
//!   чтобы не выбить второй;
//! - `issued` — чек есть, осталось отправить клиенту;
//! - `done` — всё сделано;
//! - `review` — налоговая отказала, нужен человек.

use crate::error::ServiceResult;
use crate::mail::{MailAttachment, RichLetter, Undelivered};
use crate::services::Services;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, SecondsFormat, Utc};
use serde::Serialize;
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_modules::catalog::nalogo::NalogoConfig;
use sn_modules::sender::{Delivery, Media, MediaFile, Outgoing};
use sn_store::Db;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

pub const API_BASE: &str = "https://lknpd.nalog.ru/api";
const BATCH: i64 = 20;
const CHECK_UNKNOWN_AFTER_MINUTES: i64 = 5;
const GIVE_UP_DAYS: i64 = 3;
const DELIVERY_ATTEMPTS: i32 = 8;
const RECEIPT_MAX_BYTES: usize = 10 * 1024 * 1024;
const ERROR_MAX: usize = 300;
const DEVICE_KEY: &str = "nalogo.device_id";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 11_2_2) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/88.0.4324.192 Safari/537.36";

fn msk() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).expect("смещение Москвы")
}

/// Сумма для чека и описания: «349 ₽», «349,50 ₽».
pub fn rub_text(minor: i64) -> String {
    let (rub, kop) = (minor / 100, minor % 100);
    if kop == 0 {
        format!("{rub} ₽")
    } else {
        format!("{rub},{kop:02} ₽")
    }
}

/// Сумма для API налоговой: «349», «349.5».
pub fn rub_number(minor: i64) -> String {
    let (rub, kop) = (minor / 100, minor % 100);
    if kop == 0 {
        rub.to_string()
    } else if kop % 10 == 0 {
        format!("{rub}.{}", kop / 10)
    } else {
        format!("{rub}.{kop:02}")
    }
}

pub fn item_name(
    template: &str,
    amount_minor: i64,
    telegram_id: Option<i64>,
    client: ClientId,
) -> String {
    let id = match telegram_id {
        Some(tg) => format!("ID {tg}"),
        None => format!("U{}", client.0),
    };
    template
        .replace("{amount}", &rub_text(amount_minor))
        .replace("{id}", &id)
        .trim()
        .to_string()
}

fn cut(text: &str) -> String {
    text.chars().take(ERROR_MAX).collect()
}

fn backoff(attempts: i32) -> Duration {
    let minutes = 1i64 << attempts.clamp(0, 6);
    Duration::minutes(minutes.min(60))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// Запрос точно не дошёл до налоговой.
    NotSent(String),
    /// Запрос ушёл, ответа нет — действие могло выполниться.
    Unknown(String),
    Unauthorized,
    /// Налоговая ответила отказом по существу.
    Rejected(u16, String),
}

impl ApiError {
    fn text(&self) -> String {
        match self {
            ApiError::NotSent(e) => format!("налоговая недоступна: {e}"),
            ApiError::Unknown(e) => format!("налоговая не ответила: {e}"),
            ApiError::Unauthorized => "налоговая не приняла вход".to_string(),
            ApiError::Rejected(code, e) => format!("налоговая отказала ({code}): {e}"),
        }
    }
}

fn plain(err: &reqwest::Error) -> String {
    // Текст ошибки reqwest может нести адреса; в журнал пишем только суть,
    // чтобы не засветить логин и пароль прокси.
    if err.is_timeout() {
        "истекло время ожидания".to_string()
    } else if err.is_connect() {
        "нет соединения (проверьте прокси)".to_string()
    } else if err.is_body() || err.is_decode() {
        "ответ оборвался".to_string()
    } else {
        "ошибка запроса".to_string()
    }
}

fn transport_error(err: &reqwest::Error) -> ApiError {
    if err.is_connect() || err.is_builder() {
        ApiError::NotSent(plain(err))
    } else {
        ApiError::Unknown(plain(err))
    }
}

#[derive(Debug, Clone)]
struct Session {
    token: String,
    refresh: Option<String>,
}

static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub struct Api {
    http: reqwest::Client,
    base: String,
    inn: String,
    password: String,
    device_id: String,
}

impl Api {
    pub fn new(base: &str, config: &NalogoConfig, device_id: &str) -> Result<Self, String> {
        let builder = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .connect_timeout(std::time::Duration::from_secs(10))
            .user_agent(USER_AGENT);
        let proxy = match &config.proxy {
            Some(raw) => Some(
                sn_egress::Proxy::parse(raw)
                    .map_err(|err| format!("прокси для nalog.ru записан неверно: {err}"))?,
            ),
            None => None,
        };
        let http = sn_egress::routed(builder, proxy.as_ref())
            .build()
            .map_err(|err| format!("не удалось подготовить соединение: {}", plain(&err)))?;
        Ok(Api {
            http,
            base: base.trim_end_matches('/').to_string(),
            inn: config.inn.clone(),
            password: config.password.clone(),
            device_id: device_id.to_string(),
        })
    }

    fn session_key(&self) -> String {
        format!("{}|{}|{}", self.base, self.inn, self.device_id)
    }

    fn device_info(&self) -> serde_json::Value {
        serde_json::json!({
            "sourceType": "WEB",
            "sourceDeviceId": self.device_id,
            "appVersion": "1.0.0",
            "metaDetails": { "userAgent": USER_AGENT },
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .header("Referrer", "https://lknpd.nalog.ru/auth/login")
            .header("Accept", "application/json, text/plain, */*")
            .header("Accept-Language", "ru-RU,ru;q=0.9,en-US;q=0.8,en;q=0.7")
    }

    async fn read(response: reqwest::Response) -> Result<serde_json::Value, ApiError> {
        let status = response.status();
        if status.as_u16() == 401 {
            return Err(ApiError::Unauthorized);
        }
        let body = response
            .text()
            .await
            .map_err(|err| ApiError::Unknown(plain(&err)))?;
        if status.is_server_error() || status.as_u16() == 429 {
            return Err(ApiError::Unknown(format!("код {}", status.as_u16())));
        }
        if !status.is_success() {
            let message = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| {
                    v.get("message")
                        .and_then(|m| m.as_str())
                        .map(str::to_string)
                })
                .unwrap_or(body);
            return Err(ApiError::Rejected(status.as_u16(), cut(&message)));
        }
        serde_json::from_str(&body).map_err(|_| ApiError::Unknown("ответ не JSON".to_string()))
    }

    fn remember(&self, body: &serde_json::Value) -> Result<Session, ApiError> {
        let token = body
            .get("token")
            .and_then(|t| t.as_str())
            .ok_or_else(|| ApiError::Unknown("в ответе нет токена".to_string()))?;
        let session = Session {
            token: token.to_string(),
            refresh: body
                .get("refreshToken")
                .and_then(|t| t.as_str())
                .map(str::to_string),
        };
        SESSIONS
            .lock()
            .expect("сессии налоговой")
            .insert(self.session_key(), session.clone());
        Ok(session)
    }

    fn forget(&self) {
        SESSIONS
            .lock()
            .expect("сессии налоговой")
            .remove(&self.session_key());
    }

    fn cached(&self) -> Option<Session> {
        SESSIONS
            .lock()
            .expect("сессии налоговой")
            .get(&self.session_key())
            .cloned()
    }

    async fn login(&self) -> Result<Session, ApiError> {
        let body = serde_json::json!({
            "username": self.inn,
            "password": self.password,
            "deviceInfo": self.device_info(),
        });
        let response = self
            .request(reqwest::Method::POST, "/v1/auth/lkfl")
            .json(&body)
            .send()
            .await
            .map_err(|err| transport_error(&err))?;
        match Self::read(response).await {
            Ok(body) => self.remember(&body),
            Err(ApiError::Unauthorized) => Err(ApiError::Rejected(
                401,
                "неверный ИНН или пароль".to_string(),
            )),
            Err(err) => Err(err),
        }
    }

    async fn refresh(&self, refresh: &str) -> Option<Session> {
        let body = serde_json::json!({
            "deviceInfo": self.device_info(),
            "refreshToken": refresh,
        });
        let response = self
            .request(reqwest::Method::POST, "/v1/auth/token")
            .json(&body)
            .send()
            .await
            .ok()?;
        let body = Self::read(response).await.ok()?;
        self.remember(&body).ok()
    }

    async fn session(&self) -> Result<Session, ApiError> {
        match self.cached() {
            Some(session) => Ok(session),
            None => self.login().await,
        }
    }

    /// После 401: сначала обновить токен, не вышло — войти заново.
    async fn renew(&self, stale: &Session) -> Result<Session, ApiError> {
        self.forget();
        if let Some(refresh) = &stale.refresh
            && let Some(session) = self.refresh(refresh).await
        {
            return Ok(session);
        }
        self.login().await
    }

    async fn authorized(
        &self,
        build: impl Fn(&str) -> reqwest::RequestBuilder,
    ) -> Result<serde_json::Value, ApiError> {
        let session = self.session().await?;
        let first = build(&session.token)
            .send()
            .await
            .map_err(|err| transport_error(&err))?;
        match Self::read(first).await {
            Err(ApiError::Unauthorized) => {
                let session = self.renew(&session).await?;
                let second = build(&session.token)
                    .send()
                    .await
                    .map_err(|err| transport_error(&err))?;
                Self::read(second).await
            }
            other => other,
        }
    }

    pub async fn create_income(
        &self,
        name: &str,
        amount_minor: i64,
        operation_time: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<String, ApiError> {
        let amount = rub_number(amount_minor);
        let body = serde_json::json!({
            "operationTime": operation_time.with_timezone(&msk()).to_rfc3339_opts(SecondsFormat::Secs, false),
            "requestTime": now.with_timezone(&msk()).to_rfc3339_opts(SecondsFormat::Secs, false),
            "services": [{ "name": name, "amount": amount, "quantity": "1" }],
            "totalAmount": amount,
            "client": {
                "contactPhone": null,
                "displayName": null,
                "incomeType": "FROM_INDIVIDUAL",
                "inn": null,
            },
            "paymentType": "CASH",
            "ignoreMaxTotalIncomeRestriction": false,
        });
        let result = self
            .authorized(|token| {
                self.request(reqwest::Method::POST, "/v1/income")
                    .bearer_auth(token)
                    .json(&body)
            })
            .await?;
        result
            .get("approvedReceiptUuid")
            .and_then(|u| u.as_str())
            .filter(|u| !u.trim().is_empty())
            .map(|u| u.trim().to_string())
            .ok_or_else(|| ApiError::Unknown("в ответе нет номера чека".to_string()))
    }

    /// Ищет уже выбитый чек с тем же временем операции и суммой.
    pub async fn find_income(
        &self,
        amount_minor: i64,
        operation_time: DateTime<Utc>,
    ) -> Result<Option<String>, ApiError> {
        let day: NaiveDate = operation_time.with_timezone(&msk()).date_naive();
        let from = day - Duration::days(1);
        let to = day + Duration::days(1);
        let path = format!(
            "/v1/incomes?from={from}&to={to}&limit=100&offset=0&sortBy=OPERATION_TIME&sortOrder=DESC"
        );
        let list = self
            .authorized(|token| self.request(reqwest::Method::GET, &path).bearer_auth(token))
            .await?;
        let items = list
            .get("content")
            .or_else(|| list.get("items"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for item in items {
            let total = item
                .get("totalAmount")
                .and_then(|v| match v {
                    serde_json::Value::Number(n) => n.as_f64(),
                    serde_json::Value::String(s) => s.trim().parse().ok(),
                    _ => None,
                })
                .unwrap_or(-1.0);
            if (total * 100.0 - amount_minor as f64).abs() > 0.5 {
                continue;
            }
            let Some(at) = item
                .get("operationTime")
                .and_then(|v| v.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            else {
                continue;
            };
            if (at.with_timezone(&Utc) - operation_time)
                .num_seconds()
                .abs()
                > 2
            {
                continue;
            }
            if item.get("cancellationInfo").is_some_and(|c| !c.is_null()) {
                continue;
            }
            if let Some(uuid) = item
                .get("approvedReceiptUuid")
                .or_else(|| item.get("receiptUuid"))
                .and_then(|v| v.as_str())
            {
                return Ok(Some(uuid.to_string()));
            }
        }
        Ok(None)
    }

    pub fn print_url(&self, uuid: &str) -> String {
        format!("{}/v1/receipt/{}/{}/print", self.base, self.inn, uuid)
    }

    /// Картинка чека: у клиентов с VPN сайт налоговой не открывается,
    /// поэтому отправляем сам файл, а не ссылку.
    pub async fn print(&self, uuid: &str) -> Result<(Vec<u8>, String), String> {
        let response = self
            .http
            .get(self.print_url(uuid))
            .send()
            .await
            .map_err(|err| plain(&err))?;
        if !response.status().is_success() {
            return Err(format!("код {}", response.status().as_u16()));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !content_type.starts_with("image/") {
            return Err(format!("вместо картинки пришло «{content_type}»"));
        }
        let bytes = response.bytes().await.map_err(|err| plain(&err))?;
        if bytes.is_empty() || bytes.len() > RECEIPT_MAX_BYTES {
            return Err("картинка чека пустая или слишком большая".to_string());
        }
        Ok((bytes.to_vec(), content_type))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NalogoReport {
    pub issued: usize,
    pub delivered: usize,
    pub retried: usize,
    pub review: usize,
}

type Row = (
    i64,
    i64,
    i64,
    DateTime<Utc>,
    Option<String>,
    String,
    Option<String>,
    i32,
    DateTime<Utc>,
);

struct Item {
    payment_id: i64,
    client_id: ClientId,
    amount_minor: i64,
    operation_time: DateTime<Utc>,
    name: Option<String>,
    status: String,
    receipt_uuid: Option<String>,
    attempts: i32,
    created_at: DateTime<Utc>,
}

impl From<Row> for Item {
    fn from(r: Row) -> Self {
        Item {
            payment_id: r.0,
            client_id: ClientId(r.1),
            amount_minor: r.2,
            operation_time: r.3,
            name: r.4,
            status: r.5,
            receipt_uuid: r.6,
            attempts: r.7,
            created_at: r.8,
        }
    }
}

pub struct NalogoOps<'a> {
    services: &'a Services,
    base: String,
}

impl<'a> NalogoOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        Self::with_base(services, API_BASE)
    }

    pub fn with_base(services: &'a Services, base: &str) -> Self {
        NalogoOps {
            services,
            base: base.to_string(),
        }
    }

    pub fn config(&self) -> Option<NalogoConfig> {
        let modules = self.services.modules();
        if !modules.is_enabled(ModuleId::Nalogo) {
            return None;
        }
        NalogoConfig::of(&modules.config(ModuleId::Nalogo))
    }

    async fn device_id(&self) -> ServiceResult<String> {
        let mut conn = self.services.store().conn().await?;
        if let Some(id) = conn
            .bot_state()
            .get(DEVICE_KEY)
            .await?
            .and_then(|v| v.as_str().map(str::to_string))
        {
            return Ok(id);
        }
        let id: String = uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(21)
            .collect();
        conn.bot_state()
            .set(DEVICE_KEY, &serde_json::Value::String(id.clone()))
            .await?;
        Ok(id)
    }

    pub async fn run(&self, now: DateTime<Utc>) -> ServiceResult<NalogoReport> {
        let mut report = NalogoReport::default();
        let Some(config) = self.config() else {
            return Ok(report);
        };
        let due: Vec<Item> = {
            let mut conn = self.services.store().conn().await?;
            sqlx::query_as::<_, Row>(
                "SELECT payment_id, client_id, amount_minor, operation_time, name, status, \
                 receipt_uuid, attempts, created_at FROM nalogo_receipts \
                 WHERE status IN ('pending','unknown','issued') AND next_try_at <= $1 \
                 ORDER BY payment_id LIMIT $2",
            )
            .bind(now)
            .bind(BATCH)
            .fetch_all(conn.conn())
            .await?
            .into_iter()
            .map(Item::from)
            .collect()
        };
        if due.is_empty() {
            return Ok(report);
        }
        let device = self.device_id().await?;
        let api = match Api::new(&self.base, &config, &device) {
            Ok(api) => api,
            Err(err) => {
                tracing::warn!(error = %err, "чеки «Мой налог»: настройки не подходят");
                return Ok(report);
            }
        };
        for item in due {
            let id = item.payment_id;
            if let Err(err) = self.process(&api, &config, item, now, &mut report).await {
                tracing::warn!(payment = id, error = %err, "чек «Мой налог» не обработан");
            }
        }
        Ok(report)
    }

    async fn process(
        &self,
        api: &Api,
        config: &NalogoConfig,
        mut item: Item,
        now: DateTime<Utc>,
        report: &mut NalogoReport,
    ) -> ServiceResult<()> {
        if item.status == "issued" {
            return self.deliver(api, config, &item, now, report).await;
        }
        if item.status == "unknown" {
            match api
                .find_income(item.amount_minor, item.operation_time)
                .await
            {
                Ok(Some(uuid)) => {
                    self.issued(&item, &uuid, api, now).await?;
                    report.issued += 1;
                    return Ok(());
                }
                Ok(None) => item.status = "pending".to_string(),
                Err(err) => {
                    report.retried += 1;
                    return self.retry(&item, "unknown", &err.text(), now).await;
                }
            }
        }
        if now - item.created_at > Duration::days(GIVE_UP_DAYS) {
            report.review += 1;
            return self
                .review(
                    &item,
                    &format!("за {GIVE_UP_DAYS} дня чек так и не выбился"),
                    now,
                )
                .await;
        }
        let name = match &item.name {
            Some(name) => name.clone(),
            None => {
                let name = self.render(config, &item).await?;
                let mut conn = self.services.store().conn().await?;
                sqlx::query("UPDATE nalogo_receipts SET name = $2, updated_at = now() WHERE payment_id = $1")
                    .bind(item.payment_id)
                    .bind(&name)
                    .execute(conn.conn())
                    .await?;
                name
            }
        };
        match api
            .create_income(&name, item.amount_minor, item.operation_time, now)
            .await
        {
            Ok(uuid) => {
                self.issued(&item, &uuid, api, now).await?;
                report.issued += 1;
                Ok(())
            }
            Err(ApiError::Rejected(code, message)) if code != 401 => {
                report.review += 1;
                self.review(&item, &ApiError::Rejected(code, message).text(), now)
                    .await
            }
            Err(err @ ApiError::Unknown(_)) => {
                report.retried += 1;
                self.retry(&item, "unknown", &err.text(), now).await
            }
            Err(err) => {
                report.retried += 1;
                if item.attempts == 0 {
                    self.notice(
                        &item,
                        false,
                        &format!("Чек пока не выбит, повторю позже: {}", err.text()),
                    )
                    .await?;
                }
                self.retry(&item, "pending", &err.text(), now).await
            }
        }
    }

    async fn render(&self, config: &NalogoConfig, item: &Item) -> ServiceResult<String> {
        let mut conn = self.services.store().conn().await?;
        let client = conn.clients().get(item.client_id).await?;
        let who = crate::checkout::client_ref(&mut conn, &client).await?;
        Ok(item_name(
            &config.item,
            item.amount_minor,
            who.telegram_id,
            item.client_id,
        ))
    }

    async fn retry(
        &self,
        item: &Item,
        status: &str,
        error: &str,
        now: DateTime<Utc>,
    ) -> ServiceResult<()> {
        let wait = if status == "unknown" {
            Duration::minutes(CHECK_UNKNOWN_AFTER_MINUTES).max(backoff(item.attempts))
        } else {
            backoff(item.attempts)
        };
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "UPDATE nalogo_receipts SET status = $2, attempts = attempts + 1, next_try_at = $3, \
             last_error = $4, updated_at = now() WHERE payment_id = $1",
        )
        .bind(item.payment_id)
        .bind(status)
        .bind(now + wait)
        .bind(cut(error))
        .execute(conn.conn())
        .await?;
        Ok(())
    }

    async fn review(&self, item: &Item, error: &str, _now: DateTime<Utc>) -> ServiceResult<()> {
        {
            let mut conn = self.services.store().conn().await?;
            sqlx::query(
                "UPDATE nalogo_receipts SET status = 'review', last_error = $2, updated_at = now() \
                 WHERE payment_id = $1",
            )
            .bind(item.payment_id)
            .bind(cut(error))
            .execute(conn.conn())
            .await?;
        }
        self.notice(
            item,
            false,
            &format!("Чек не выбит, нужна ручная проверка: {error}"),
        )
        .await
    }

    async fn issued(
        &self,
        item: &Item,
        uuid: &str,
        api: &Api,
        now: DateTime<Utc>,
    ) -> ServiceResult<()> {
        {
            let mut conn = self.services.store().conn().await?;
            sqlx::query(
                "UPDATE nalogo_receipts SET status = 'issued', receipt_uuid = $2, attempts = 0, \
                 next_try_at = $3, last_error = NULL, updated_at = now() WHERE payment_id = $1",
            )
            .bind(item.payment_id)
            .bind(uuid)
            .bind(now)
            .execute(conn.conn())
            .await?;
        }
        self.notice(item, true, &api.print_url(uuid)).await
    }

    async fn notice(&self, item: &Item, issued: bool, text: &str) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "INSERT INTO nalogo_notices (payment_id, client_id, issued, amount_minor, text) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(item.payment_id)
        .bind(item.client_id.0)
        .bind(issued)
        .bind(item.amount_minor)
        .bind(cut(text))
        .execute(conn.conn())
        .await?;
        Ok(())
    }

    async fn finish(&self, item: &Item, note: Option<&str>) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        sqlx::query(
            "UPDATE nalogo_receipts SET status = 'done', last_error = $2, updated_at = now() \
             WHERE payment_id = $1",
        )
        .bind(item.payment_id)
        .bind(note.map(cut))
        .execute(conn.conn())
        .await?;
        Ok(())
    }

    async fn deliver(
        &self,
        api: &Api,
        config: &NalogoConfig,
        item: &Item,
        now: DateTime<Utc>,
        report: &mut NalogoReport,
    ) -> ServiceResult<()> {
        let Some(uuid) = item.receipt_uuid.clone() else {
            return self.finish(item, Some("нет номера чека")).await;
        };
        if !config.send_client {
            return self.finish(item, None).await;
        }
        let (telegram, email) = {
            let mut conn = self.services.store().conn().await?;
            let client = conn.clients().get(item.client_id).await?;
            let who = crate::checkout::client_ref(&mut conn, &client).await?;
            (
                who.telegram_id.filter(|_| !client.bot_unreachable),
                who.email,
            )
        };
        if telegram.is_none() && email.is_none() {
            return self
                .finish(item, Some("клиенту некуда отправить чек"))
                .await;
        }
        let picture = match api.print(&uuid).await {
            Ok(picture) => Some(picture),
            Err(err) if item.attempts + 1 < DELIVERY_ATTEMPTS => {
                report.retried += 1;
                return self
                    .retry(
                        item,
                        "issued",
                        &format!("картинка чека не скачалась: {err}"),
                        now,
                    )
                    .await;
            }
            Err(_) => None,
        };
        let amount = rub_text(item.amount_minor);
        let link = api.print_url(&uuid);
        if let (Some(chat), Some(sender)) = (telegram, self.services.bot_sender()) {
            let html = match &picture {
                Some(_) => format!(
                    "🧾 <b>Чек об оплате на {amount}</b>\n\nЧек оформлен в «Мой налог». Сохраните его, если он нужен для отчётности."
                ),
                None => format!(
                    "🧾 <b>Чек об оплате на {amount}</b>\n\nЧек оформлен в «Мой налог»: <a href=\"{link}\">открыть чек</a>. Сайт налоговой может не открываться с включённым VPN."
                ),
            };
            let media = picture.as_ref().map(|(bytes, content_type)| {
                Media::Photo(MediaFile::Upload {
                    bytes,
                    content_type,
                })
            });
            let outgoing = Outgoing {
                html: &html,
                media,
                media_id: None,
                buttons: &[],
            };
            match sender.send(chat, &outgoing).await {
                Delivery::Sent { .. } => {
                    report.delivered += 1;
                    return self.finish(item, None).await;
                }
                Delivery::Wait(wait) => {
                    let mut conn = self.services.store().conn().await?;
                    sqlx::query(
                        "UPDATE nalogo_receipts SET next_try_at = $2, updated_at = now() WHERE payment_id = $1",
                    )
                    .bind(item.payment_id)
                    .bind(now + Duration::from_std(wait).unwrap_or(Duration::minutes(1)))
                    .execute(conn.conn())
                    .await?;
                    return Ok(());
                }
                Delivery::Failed { error, retry: true }
                    if item.attempts + 1 < DELIVERY_ATTEMPTS =>
                {
                    report.retried += 1;
                    return self.retry(item, "issued", &error, now).await;
                }
                other => {
                    if email.is_none() {
                        return self
                            .finish(item, Some(&format!("бот не доставил чек: {other:?}")))
                            .await;
                    }
                }
            }
        }
        let Some(to) = email else {
            return self.finish(item, Some("бот недоступен, почты нет")).await;
        };
        let subject = format!("Чек об оплате на {amount}");
        let (text, html, attachments) = match picture {
            Some((bytes, content_type)) => {
                let ext = if content_type.contains("png") {
                    "png"
                } else {
                    "jpg"
                };
                (
                    format!(
                        "Здравствуйте! Чек об оплате на {amount} оформлен в «Мой налог» и приложен к письму."
                    ),
                    format!(
                        "<p>Здравствуйте!</p><p>Чек об оплате на <b>{amount}</b> оформлен в «Мой налог» и приложен к письму.</p>"
                    ),
                    vec![MailAttachment {
                        name: format!("receipt-{uuid}.{ext}"),
                        content_type,
                        bytes,
                    }],
                )
            }
            None => (
                format!("Здравствуйте! Чек об оплате на {amount} оформлен в «Мой налог»: {link}"),
                format!(
                    "<p>Здравствуйте!</p><p>Чек об оплате на <b>{amount}</b> оформлен в «Мой налог»: <a href=\"{link}\">открыть чек</a>.</p>"
                ),
                Vec::new(),
            ),
        };
        let letter = RichLetter {
            to,
            subject,
            text,
            html,
            unsubscribe: None,
            attachments,
        };
        match self.services.mail().deliver(&letter).await {
            Ok(()) => {
                report.delivered += 1;
                self.finish(item, None).await
            }
            Err(Undelivered::Failed(err)) if item.attempts + 1 < DELIVERY_ATTEMPTS => {
                report.retried += 1;
                self.retry(item, "issued", &err, now).await
            }
            Err(Undelivered::Limited(_)) if item.attempts + 1 < DELIVERY_ATTEMPTS => {
                report.retried += 1;
                self.retry(item, "issued", "почта просит подождать", now)
                    .await
            }
            Err(err) => {
                self.finish(item, Some(&format!("письмо с чеком не ушло: {err:?}")))
                    .await
            }
        }
    }
}

#[cfg(test)]
mod tests;
