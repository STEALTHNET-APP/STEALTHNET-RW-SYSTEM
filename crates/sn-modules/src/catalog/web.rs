use crate::catalog::utm::sources::Scope;
use crate::error::ModuleError;
use axum::Json;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use sn_domain::access::{AdminPrincipal, ClientPrincipal, Permission};
use sn_store::StoreError;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl WebError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        WebError {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn rejected(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
    }

    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "auth.forbidden", "недостаточно прав")
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({
                "error": { "code": self.code, "message": self.message }
            })),
        )
            .into_response()
    }
}

impl From<ModuleError> for WebError {
    fn from(err: ModuleError) -> Self {
        match err {
            ModuleError::NotFound(what) | ModuleError::Store(StoreError::NotFound(what)) => {
                WebError::new(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    format!("не найдено: {what}"),
                )
            }
            ModuleError::Invalid(message) => {
                WebError::rejected("validation.invalid_value", message)
            }
            ModuleError::SecretsAgain(message) => {
                WebError::rejected("settings.secrets_again", message)
            }
            ModuleError::Store(StoreError::Invalid(message)) => {
                WebError::rejected("validation.invalid_value", message)
            }
            ModuleError::Store(StoreError::Conflict { message, .. }) => {
                WebError::new(StatusCode::CONFLICT, "conflict", message)
            }
            ModuleError::Store(StoreError::InsufficientFunds) => WebError::new(
                StatusCode::CONFLICT,
                "balance.insufficient",
                "на балансе не хватает средств",
            ),
            ModuleError::Disabled(module) => WebError::new(
                StatusCode::NOT_FOUND,
                "module.disabled",
                format!("Модуль «{}» выключен", module.info().title),
            ),
            ModuleError::Core(message) => {
                WebError::new(StatusCode::CONFLICT, "core.rejected", message)
            }
            ModuleError::NotImplemented(what) => WebError::new(
                StatusCode::NOT_IMPLEMENTED,
                "not_implemented",
                format!("ещё не реализовано: {what}"),
            ),
            other => {
                tracing::error!(error = %other, "внутренняя ошибка модуля");
                WebError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "внутренняя ошибка",
                )
            }
        }
    }
}

impl From<StoreError> for WebError {
    fn from(err: StoreError) -> Self {
        ModuleError::Store(err).into()
    }
}

pub struct Admin(pub AdminPrincipal);

impl Admin {
    pub fn require(&self, permission: Permission) -> Result<(), WebError> {
        if self.0.can(permission) {
            Ok(())
        } else {
            Err(WebError::forbidden())
        }
    }

    pub fn require_client_module(&self) -> Result<(), WebError> {
        self.require(Permission::ClientsRead)?;
        self.require(Permission::Modules)
    }

    pub fn sees_money(&self) -> bool {
        self.0.can(Permission::Money)
    }

    pub fn sees_utm_sums(&self) -> bool {
        self.0.sees_utm_sums()
    }

    pub fn utm_scope(&self) -> Scope<'_> {
        match (&self.0.utm_sources, &self.0.utm_links) {
            (Some(sources), _) => Scope::Sources(sources),
            (None, Some(ids)) => Scope::Links(ids),
            (None, None) => Scope::All,
        }
    }

    pub fn require_all_utm_links(&self) -> Result<(), WebError> {
        if self.utm_scope() != Scope::All {
            Err(WebError::forbidden())
        } else {
            Ok(())
        }
    }
}

pub fn json_value<T: serde::Serialize>(value: &T) -> Result<serde_json::Value, WebError> {
    serde_json::to_value(value).map_err(|err| {
        tracing::error!(error = %err, "ответ модуля не собран");
        WebError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "внутренняя ошибка",
        )
    })
}

pub fn drop_fields(value: Option<&mut serde_json::Value>, fields: &[&str]) {
    let rows: Vec<&mut serde_json::Value> = match value {
        Some(serde_json::Value::Array(items)) => items.iter_mut().collect(),
        Some(item) => vec![item],
        None => Vec::new(),
    };
    for row in rows {
        if let Some(map) = row.as_object_mut() {
            for field in fields {
                map.remove(*field);
            }
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Admin {
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AdminPrincipal>()
            .cloned()
            .map(Admin)
            .ok_or_else(|| {
                WebError::new(StatusCode::UNAUTHORIZED, "auth.required", "требуется вход")
            })
    }
}

pub struct Customer(pub ClientPrincipal);

impl Customer {
    pub fn require_full(&self) -> Result<(), WebError> {
        if self.0.full_access {
            Ok(())
        } else {
            Err(WebError::forbidden())
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Customer {
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<ClientPrincipal>()
            .cloned()
            .map(Customer)
            .ok_or_else(|| {
                WebError::new(StatusCode::UNAUTHORIZED, "auth.required", "требуется вход")
            })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ClientAddr(pub Option<IpAddr>);

pub fn address_network(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

pub fn is_internal(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
    }
}

static INTERNAL_REPORTED: AtomicBool = AtomicBool::new(false);

impl ClientAddr {
    pub fn limit_network(self) -> Option<String> {
        let ip = self.0?;
        if is_internal(ip) {
            if !INTERNAL_REPORTED.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    address = %ip,
                    "запрос клиента пришёл с внутреннего адреса {ip}: лимиты по адресу для него не действуют. \
                     Если перед сервисом стоит обратный прокси, он должен передавать X-Forwarded-For, \
                     а его адрес должен быть в SN_TRUSTED_PROXIES"
                );
            }
            return None;
        }
        Some(address_network(ip))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ClientAddr {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(parts
            .extensions
            .get::<ClientAddr>()
            .copied()
            .unwrap_or_default())
    }
}
