use crate::error::{ServiceError, ServiceResult};
use crate::limits::{RATE_LIMITED, RateRule, window_start};
use crate::services::Services;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Serialize, Serializer};
use sha2::{Digest, Sha256};
use sn_domain::client::Locale;
use sn_domain::module::ModuleId;
use sn_domain::{errors_en, lang};
use sn_modules::ModuleError;
use sn_modules::catalog::app_api::Settings;
use sn_store::StoreError;
use std::borrow::Cow;

mod account;
mod deletion;
mod devices;
mod extras;
mod free;
mod guest;
mod key;
mod page;
mod payments;
mod status;
#[cfg(test)]
mod tests;
mod turns;

pub use account::{AccountLogin, CodeSent, LoginRequest, SignIn};
pub(crate) use deletion::DeleteGate;
pub use deletion::{ConfirmBy, Deletion, DeletionRequest, DeletionTerms};
pub use devices::{AppDeviceView, DeviceId, DeviceList, Registered, Registration};
pub(crate) use extras::PageGate;
pub use extras::{
    DevicesItem, PageBonus, PageDevices, PageInvoice, PageItems, PageReason, PageTopUp,
    PageTraffic, TopUpWay, TrafficItem,
};
pub(crate) use free::FreeGate;
pub use free::{AppFreeTraffic, FREE_BATCH, FREE_BUDGET, FreeRun};
pub(crate) use guest::TrialGate;
pub use guest::{Entered, GuestRequest};
pub use key::{AppSession, KeyAccess, KeyRequest, Viewer};
pub use page::{PAGE_RETURN_PATH, PagePayment, PagePlan, PagePlans, PageSubscription};
pub use payments::{
    AppMethod, AppOption, AppPayment, AppPlan, PaidFor, PaymentCreated, PaymentRequest,
    PaymentReturn, Plans, ReturnStatus, WithExtraDevices,
};
pub use status::{AppStatus, AppSubscription, AppTariff, UserType, VpnProfile};

pub const RETURN_PATH: &str = "/api/client/app/payment-return";
pub const ACCOUNT_REQUIRED: &str = "checkout.account_required";
const RETRY_AFTER_SECONDS: i64 = 60;
const OLD_TOKEN_LIVES: Duration = Duration::hours(1);

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Refused(Refusal),
    #[error(transparent)]
    Service(ServiceError),
}

impl<E: Into<ServiceError>> From<E> for AppError {
    fn from(err: E) -> Self {
        AppError::Service(err.into())
    }
}

impl From<Refusal> for AppError {
    fn from(refusal: Refusal) -> Self {
        AppError::Refused(refusal)
    }
}

impl AppError {
    pub fn refusal(self) -> Refusal {
        match self {
            AppError::Refused(refusal) => refusal,
            AppError::Service(err) => explain(&err),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub code: Cow<'static, str>,
    pub message: String,
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl Refusal {
    pub fn new(
        status: u16,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
    ) -> Self {
        Refusal {
            status,
            code: code.into(),
            message: message.into(),
            extra: serde_json::Map::new(),
        }
    }

    fn of(status: u16, code: &'static str, ru: &str, en: &str) -> Self {
        Refusal::new(status, code, lang::pick(ru, en))
    }

    pub fn with(mut self, key: &str, value: impl Serialize) -> Self {
        let value = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
        self.extra.insert(key.to_string(), value);
        self
    }

    pub fn invalid_device_id() -> Self {
        Refusal::of(
            400,
            "invalid_device_id",
            "Идентификатор устройства не подошёл: нужно от 10 до 64 латинских букв, цифр, знаков «=» и «-».",
            "The device identifier does not fit: 10 to 64 Latin letters, digits, “=” and “-” are needed.",
        )
    }

    pub fn invalid_request(fields: &[&str]) -> Self {
        Refusal::of(
            400,
            "invalid_request",
            "В запросе не хватает данных или они указаны неверно.",
            "Some of the request data is missing or wrong.",
        )
        .with("fields", fields)
    }

    pub fn unauthorized() -> Self {
        Refusal::of(
            401,
            "unauthorized",
            "Войдите в приложение.",
            "Sign in to the app.",
        )
    }

    pub fn token_expired() -> Self {
        Refusal::of(
            401,
            "token_expired",
            "Вход устарел, войдите ещё раз.",
            "Your session has expired, sign in again.",
        )
    }

    pub fn not_found() -> Self {
        Refusal::of(404, "not_found", "Не найдено.", "Not found.")
    }

    pub fn method_not_allowed() -> Self {
        Refusal::of(
            405,
            "method_not_allowed",
            "Такой запрос не поддерживается.",
            "This request is not supported.",
        )
    }

    pub fn maintenance() -> Self {
        Refusal::of(
            503,
            "maintenance",
            "Сервис на обслуживании. Повторите попытку позже.",
            "The service is under maintenance. Try again later.",
        )
    }

    pub fn blocked() -> Self {
        Refusal::of(
            403,
            "blocked",
            "Аккаунт заблокирован. Напишите в поддержку.",
            "This account is blocked. Contact support.",
        )
    }

    pub fn rate_limited(seconds: i64) -> Self {
        Refusal::of(
            429,
            "rate_limited",
            "Слишком много запросов. Подождите и повторите.",
            "Too many requests. Wait and try again.",
        )
        .with("retry_after", seconds.max(1))
    }

    pub fn vpn_unavailable() -> Self {
        Refusal::of(
            503,
            "vpn_unavailable",
            "VPN-сервис временно недоступен. Повторите попытку через минуту.",
            "The VPN service is temporarily unavailable. Try again in a minute.",
        )
    }

    pub fn server_error() -> Self {
        Refusal::of(
            500,
            "server_error",
            "Ошибка на сервере. Повторите попытку позже.",
            "Server error. Try again later.",
        )
    }

    pub fn account_required() -> Self {
        Refusal::of(
            403,
            "account_required",
            "Тарифы на несколько устройств доступны после создания личного кабинета по почте.",
            "Plans for several devices become available after you create an account with your email.",
        )
    }

    fn devices_need_account() -> Self {
        Refusal::of(
            403,
            "account_required",
            "Управлять устройствами можно после создания личного кабинета по почте.",
            "You can manage devices after you create an account with your email.",
        )
    }

    pub fn full_login_required() -> Self {
        Refusal::of(
            403,
            "full_login_required",
            "По ключу подписки это недоступно. Войдите по почте или без регистрации.",
            "This is not available with a subscription key. Sign in with your email or as a guest.",
        )
    }

    fn key_login_disabled() -> Self {
        Refusal::of(
            403,
            "key_login_disabled",
            "Вход по ключу подписки сейчас выключен. Войдите другим способом.",
            "Signing in with a subscription key is turned off now. Use another way to sign in.",
        )
    }

    fn key_page_disabled() -> Self {
        Refusal::of(
            403,
            "key_page_disabled",
            "Оплата на странице подписки сейчас выключена. Продлите подписку в боте или личном кабинете.",
            "Payments on the subscription page are turned off now. Renew the subscription in the bot or your account.",
        )
    }

    fn subscription_closed() -> Self {
        Refusal::of(
            409,
            "subscription_closed",
            "Эта подписка закрыта. Оформите новую в боте или личном кабинете.",
            "This subscription is closed. Get a new one in the bot or your account.",
        )
    }

    fn key_unsupported() -> Self {
        Refusal::of(
            400,
            "key_unsupported",
            "Это ключ одного сервера. Нужна ссылка подписки: она начинается с https://.",
            "This is a key for a single server. A subscription link is needed: it starts with https://.",
        )
    }

    fn key_not_found() -> Self {
        Refusal::of(
            404,
            "key_not_found",
            "Ключ не найден. Скопируйте ссылку подписки в боте или личном кабинете целиком.",
            "The key was not found. Copy the whole subscription link from the bot or your account.",
        )
    }

    fn key_outdated() -> Self {
        Refusal::of(
            409,
            "key_outdated",
            "Эта подписка закрыта, у вас есть новая. Скопируйте её ссылку в боте или личном кабинете.",
            "This subscription is closed and you have a new one. Copy its link from the bot or your account.",
        )
    }

    fn guest_disabled() -> Self {
        Refusal::of(
            503,
            "guest_disabled",
            "Вход без регистрации сейчас выключен. Войдите по почте.",
            "Guest access is turned off now. Sign in with your email.",
        )
    }

    fn account_known(email: &str) -> Self {
        Refusal::of(
            409,
            "account_required",
            "К этому устройству привязан личный кабинет. Войдите по почте.",
            "This device is linked to an account. Sign in with your email.",
        )
        .with("email_hint", crate::email_change::masked_email(email))
    }

    fn email_invalid() -> Self {
        Refusal::of(
            400,
            "email_invalid",
            "Проверьте адрес почты.",
            "Check the email address.",
        )
    }

    fn email_taken() -> Self {
        Refusal::of(
            409,
            "email_taken",
            "Эта почта уже привязана к другому кабинету. Войдите по ней.",
            "This email already belongs to another account. Sign in with it.",
        )
    }

    fn already_account() -> Self {
        Refusal::of(
            409,
            "already_account",
            "Личный кабинет уже создан. Войдите по почте.",
            "You already have an account. Sign in with your email.",
        )
    }

    fn password_invalid() -> Self {
        Refusal::of(
            400,
            "password_invalid",
            "Пароль должен быть от 10 до 256 символов.",
            "The password must be 10 to 256 characters long.",
        )
    }

    fn password_change_required() -> Self {
        Refusal::of(
            403,
            "password_change_required",
            "Пароль одноразовый. Задайте новый: запросите код на почту или войдите на сайте.",
            "This password works only once. Set a new one with a code from an email or on the website.",
        )
    }

    fn code_invalid() -> Self {
        Refusal::of(
            400,
            "code_invalid",
            "Код не подошёл или устарел.",
            "The code is wrong or has expired.",
        )
    }

    fn login_disabled() -> Self {
        Refusal::of(
            403,
            "login_disabled",
            "Вход по почте сейчас выключен. Напишите в поддержку.",
            "Email sign-in is turned off now. Contact support.",
        )
    }

    fn mail_unavailable() -> Self {
        Refusal::of(
            503,
            "mail_unavailable",
            "Письма сейчас не отправляются. Повторите попытку позже.",
            "Emails are not being sent now. Try again later.",
        )
    }

    fn mail_failed() -> Self {
        Refusal::of(
            502,
            "mail_failed",
            "Письмо не отправилось. Повторите попытку через минуту.",
            "The email could not be sent. Try again in a minute.",
        )
    }

    fn two_factor(challenge: &str, expires_at: DateTime<Utc>) -> Self {
        Refusal::of(
            403,
            "two_factor_required",
            "Введите код из приложения-аутентификатора.",
            "Enter the code from your authenticator app.",
        )
        .with("temp_token", challenge)
        .with("expires_at", moment(expires_at))
    }
}

fn explain(err: &ServiceError) -> Refusal {
    match err {
        ServiceError::Unauthorized => Refusal::token_expired(),
        ServiceError::Forbidden => Refusal::blocked(),
        ServiceError::NotFound(_)
        | ServiceError::Store(StoreError::NotFound(_))
        | ServiceError::Module(ModuleError::Disabled(_)) => Refusal::not_found(),
        ServiceError::RemnaNotConfigured(_) | ServiceError::Remna(_) => {
            tracing::warn!(error = %err, "приложение не получило ответ Remnawave");
            Refusal::vpn_unavailable()
        }
        ServiceError::Rejected { code, message } => rejected(code, message),
        ServiceError::Domain(_)
        | ServiceError::Payment(_)
        | ServiceError::InsufficientFunds
        | ServiceError::Store(StoreError::Invalid(_) | StoreError::InsufficientFunds)
        | ServiceError::Module(ModuleError::Invalid(_) | ModuleError::Unavailable { .. }) => {
            rejected(err.code(), &err.to_string())
        }
        _ => {
            tracing::error!(error = %err, "ошибка запроса приложения");
            Refusal::server_error()
        }
    }
}

fn rejected(code: &'static str, message: &str) -> Refusal {
    let text = match lang::current() {
        Locale::Ru => message.to_string(),
        Locale::En => errors_en::message(code).unwrap_or_else(|| message.to_string()),
    };
    match code {
        RATE_LIMITED => {
            Refusal::new(429, "rate_limited", text).with("retry_after", RETRY_AFTER_SECONDS)
        }
        ACCOUNT_REQUIRED | crate::grants::ACCOUNT_REQUIRED => Refusal::account_required(),
        "auth.wrong_password" => Refusal::new(401, "invalid_credentials", text),
        "auth.login_expired" => Refusal::new(401, "login_expired", text),
        "auth.site_off" => Refusal::login_disabled(),
        crate::auth::PASSWORD_CHANGE_REQUIRED => Refusal::password_change_required(),
        "auth.email_unconfirmed" => Refusal::new(403, "email_unconfirmed", text),
        "auth.email_code_mode" => Refusal::new(400, "code_login_only", text),
        "auth.email_change_off" | "auth.reset_unavailable" | "mail.unavailable" => {
            Refusal::mail_unavailable()
        }
        "mail.failed" => Refusal::mail_failed(),
        "mail.address" => Refusal::new(400, "email_rejected", text),
        "auth.email_in_use" => Refusal::email_taken(),
        "auth.email_same" => Refusal::already_account(),
        "auth.code_invalid" | "auth.totp_code" | "auth.totp_invalid" => Refusal::code_invalid(),
        "auth.code_attempts" => Refusal::new(400, "code_attempts", text),
        "auth.weak_password" => Refusal::password_invalid(),
        crate::clients::RECEIPT_EMAIL_INVALID => Refusal::email_invalid(),
        crate::maintenance::CODE => Refusal::new(503, "maintenance", text),
        _ => Refusal::new(400, code.replace('.', "_"), text),
    }
}

pub fn moment(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

mod stamp {
    use super::*;

    pub fn serialize<S: Serializer>(at: &DateTime<Utc>, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&moment(*at))
    }

    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(
            at: &Option<DateTime<Utc>>,
            out: S,
        ) -> Result<S::Ok, S::Error> {
            match at {
                Some(at) => super::serialize(at, out),
                None => out.serialize_none(),
            }
        }
    }
}

fn digest(kind: &str, value: &str) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(b"\n");
    hasher.update(value.as_bytes());
    hasher.finalize().to_vec()
}

fn lock_key(hash: &[u8]) -> i64 {
    hash.iter()
        .take(6)
        .fold(0, |key, byte| (key << 8) | i64::from(*byte))
}

pub struct AppApi<'a> {
    services: &'a Services,
}

impl<'a> AppApi<'a> {
    pub fn new(services: &'a Services) -> Self {
        AppApi { services }
    }

    pub fn open(&self) -> bool {
        self.services.modules().is_enabled(ModuleId::AppApi)
    }

    pub fn settings(&self) -> Settings {
        Settings::of(&self.services.modules().config(ModuleId::AppApi))
    }

    async fn pace(&self, rule: RateRule, identity: &str) -> AppResult<()> {
        match self.services.limits().hit(rule, identity).await {
            Ok(_) => Ok(()),
            Err(ServiceError::Rejected {
                code: RATE_LIMITED, ..
            }) => {
                let now = self.services.now();
                let ends = window_start(rule, now) + Duration::seconds(rule.window_seconds);
                Err(Refusal::rate_limited((ends - now).num_seconds()).into())
            }
            Err(err) => Err(err.into()),
        }
    }
}

pub(crate) async fn guest_may(
    db: &mut impl sn_store::Db,
    client_id: sn_domain::ids::ClientId,
    allowed: bool,
) -> ServiceResult<()> {
    if !allowed && db.app_devices().is_guest(client_id).await? {
        return Err(ServiceError::rejected(
            ACCOUNT_REQUIRED,
            "Без личного кабинета доступны только тарифы на одно устройство. Создайте кабинет по почте.",
        ));
    }
    Ok(())
}
