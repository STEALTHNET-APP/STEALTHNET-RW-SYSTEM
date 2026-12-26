use crate::extract::{Meta, bearer};
use crate::routes::client_app_page;
use crate::state::AppState;
use axum::Router;
use axum::body::{Bytes, to_bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use sn_domain::access::ClientPrincipal;
use sn_domain::client::Locale;
use sn_domain::lang;
use sn_services::app_api::{
    AccountLogin, AppError, AppSession, CodeSent, Deletion, DeletionRequest, DeviceId,
    GuestRequest, KeyRequest, LoginRequest, PaymentRequest, Refusal, Registered, Registration,
    SignIn, moment,
};
use sn_services::auth::ClientLogin;
use sn_store::AppDeviceInfo;
use std::any::Any;
use tower_http::catch_panic::CatchPanicLayer;

const ROOT: &str = "/api/client/app";
const DEVICE_HEADER: &str = "x-device-id";
const PLATFORM: &str = "android";
const DETAIL_MAX: usize = 100;
const FOREIGN_MAX: usize = 64 * 1024;

type Answer = Result<Response, Denied>;

pub fn routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/guest/login", post(guest_login))
        .route("/key/login", post(key_login))
        .route("/key/plans", post(page_plans))
        .route("/key/payments", post(page_pay))
        .route("/key/payments/status", post(page_payment))
        .route("/key/topup", post(page_topup))
        .route("/key/topup/options", post(page_topup_options))
        .route("/key/items", post(page_items))
        .route("/key/items/checkout", post(page_item))
        .route("/key/payment-return", get(page_return))
        .route("/status", get(status))
        .route("/subscription/status", get(status))
        .route("/plans", get(plans))
        .route("/payments", post(pay))
        .route("/payments/create", post(pay))
        .route("/payments/{id}", get(payment))
        .route("/payment-return", get(payment_return))
        .route("/account/register", post(register))
        .route("/account/confirm", post(confirm))
        .route("/account/login", post(login))
        .route("/account/2fa", post(second_step))
        .route("/account/password/reset", post(reset_password))
        .route("/account/password/confirm", post(confirm_password))
        .route("/account/delete", get(deletion_terms).post(delete_account))
        .route("/account/devices", get(devices).post(add_device))
        .route("/account/devices/{hwid}", delete(remove_device))
        .route("/token/refresh", post(refresh))
        .route_layer(from_fn_with_state(state.clone(), opened))
        .layer(CatchPanicLayer::custom(crashed))
}

#[derive(Debug, Clone, Copy)]
struct Shaped;

struct Denied(Refusal);

impl From<Refusal> for Denied {
    fn from(refusal: Refusal) -> Self {
        Denied(refusal)
    }
}

impl From<AppError> for Denied {
    fn from(err: AppError) -> Self {
        Denied(err.refusal())
    }
}

impl IntoResponse for Denied {
    fn into_response(self) -> Response {
        let Refusal {
            status,
            code,
            message,
            extra,
        } = self.0;
        let mut body = extra;
        let wait = body.get("retry_after").and_then(Value::as_i64);
        body.insert("success".into(), false.into());
        body.insert("error".into(), code.into());
        body.insert("message".into(), message.into());
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, axum::Json(Value::Object(body))).into_response();
        if let Some(value) = wait.and_then(|wait| HeaderValue::from_str(&wait.to_string()).ok()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response.extensions_mut().insert(Shaped);
        response
    }
}

fn crashed(reason: Box<dyn Any + Send + 'static>) -> Response {
    let reason = reason
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| reason.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    tracing::error!(%reason, "запрос приложения оборвался");
    Denied(Refusal::server_error()).into_response()
}

fn fields(value: impl Serialize) -> Map<String, Value> {
    match serde_json::to_value(value) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

fn answer(status: StatusCode, mut body: Map<String, Value>) -> Response {
    body.insert("success".into(), true.into());
    (status, axum::Json(Value::Object(body))).into_response()
}

fn with_token(mut body: Map<String, Value>, login: &ClientLogin) -> Map<String, Value> {
    body.insert("auth_token".into(), login.token.clone().into());
    body.insert("token_type".into(), "Bearer".into());
    body.insert("token_expires_at".into(), moment(login.expires_at).into());
    body
}

fn inside(path: &str) -> bool {
    path.strip_prefix(ROOT)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub async fn envelope(request: Request, next: Next) -> Response {
    if !inside(request.uri().path()) {
        return next.run(request).await;
    }
    let locale = crate::lang::wanted(&request);
    let response = next.run(request).await;
    let failed = response.status().is_client_error() || response.status().is_server_error();
    if !failed || response.extensions().get::<Shaped>().is_some() {
        return response;
    }
    lang::scope(locale.unwrap_or_default(), reshaped(response)).await
}

async fn reshaped(response: Response) -> Response {
    let status = response.status();
    let wait = response.headers().get(header::RETRY_AFTER).cloned();
    let body = to_bytes(response.into_body(), FOREIGN_MAX)
        .await
        .unwrap_or_default();
    let known: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let text = |field: &str| known["error"][field].as_str().unwrap_or_default();
    let mut refusal = match status {
        StatusCode::NOT_FOUND => Refusal::not_found(),
        StatusCode::METHOD_NOT_ALLOWED => Refusal::method_not_allowed(),
        StatusCode::SERVICE_UNAVAILABLE => Refusal::maintenance(),
        status if status.is_server_error() => Refusal::server_error(),
        _ => Refusal::invalid_request(&[]),
    };
    if !text("message").is_empty() {
        refusal.message = text("message").to_string();
    }
    if let Some(seconds) = wait
        .as_ref()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
    {
        refusal = refusal.with("retry_after", seconds);
    }
    refusal.status = status.as_u16();
    Denied(refusal).into_response()
}

async fn opened(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if state.services.app_api().open() {
        next.run(request).await
    } else {
        Denied(Refusal::not_found()).into_response()
    }
}

struct AppClient(AppSession);

impl FromRequestParts<AppState> for AppClient {
    type Rejection = Denied;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Denied> {
        let token = bearer(&parts.headers).ok_or_else(Refusal::unauthorized)?;
        let session = state
            .services
            .auth()
            .app_session(&token)
            .await
            .map_err(AppError::from)?;
        Ok(AppClient(session))
    }
}

struct Holder(ClientPrincipal);

impl FromRequestParts<AppState> for Holder {
    type Rejection = Denied;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Denied> {
        let AppClient(session) = AppClient::from_request_parts(parts, state).await?;
        match session.key {
            None => Ok(Holder(session.principal)),
            Some(_) => Err(Refusal::full_login_required().into()),
        }
    }
}

struct AppBody<T>(T);

impl<T, S> FromRequest<S> for AppBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Denied;

    async fn from_request(request: Request, state: &S) -> Result<Self, Denied> {
        let refuse = || Refusal::invalid_request(&[]);
        let bytes = Bytes::from_request(request, state)
            .await
            .map_err(|_| refuse())?;
        match serde_json::from_slice(&bytes) {
            Ok(value) => Ok(AppBody(value)),
            Err(_) => Err(refuse().into()),
        }
    }
}

struct Current(Option<DeviceId>);

impl<S: Send + Sync> FromRequestParts<S> for Current {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Current(current_device(&parts.headers)))
    }
}

fn current_device(headers: &HeaderMap) -> Option<DeviceId> {
    headers
        .get(DEVICE_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(DeviceId::parse)
}

fn text<'de, D: Deserializer<'de>>(source: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Loose {
        Text(String),
        Number(serde_json::Number),
    }
    Ok(
        Option::<Loose>::deserialize(source)?.map(|value| match value {
            Loose::Text(text) => text,
            Loose::Number(number) => number.to_string(),
        }),
    )
}

fn detail(value: Option<String>) -> Option<String> {
    let clean: String = value?
        .chars()
        .filter(|c| !c.is_control())
        .take(DETAIL_MAX)
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

fn given(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

fn required(values: &[(&'static str, &Option<String>)]) -> Result<(), Denied> {
    let missing: Vec<&str> = values
        .iter()
        .filter(|(_, value)| value.as_deref().is_none_or(|v| v.trim().is_empty()))
        .map(|(field, _)| *field)
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Refusal::invalid_request(&missing).into())
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Device {
    #[serde(alias = "deviceId", deserialize_with = "text")]
    device_id: Option<String>,
    #[serde(deserialize_with = "text")]
    platform: Option<String>,
    #[serde(alias = "osVersion", deserialize_with = "text")]
    os_version: Option<String>,
    #[serde(alias = "deviceModel", deserialize_with = "text")]
    device_model: Option<String>,
    #[serde(alias = "appVersion", deserialize_with = "text")]
    app_version: Option<String>,
}

impl Device {
    fn info(&self) -> AppDeviceInfo {
        AppDeviceInfo {
            platform: detail(self.platform.clone()).or_else(|| Some(PLATFORM.to_string())),
            device_model: detail(self.device_model.clone()),
            os_version: detail(self.os_version.clone()),
            app_version: detail(self.app_version.clone()),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct GuestBody {
    #[serde(flatten)]
    device: Device,
    #[serde(deserialize_with = "text")]
    fingerprint: Option<String>,
    #[serde(deserialize_with = "text")]
    lang: Option<String>,
}

async fn guest_login(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<GuestBody>,
) -> Answer {
    let request = GuestRequest {
        device_id: body.device.device_id.clone().unwrap_or_default(),
        fingerprint: body.fingerprint,
        info: body.device.info(),
        locale: body
            .lang
            .and_then(|lang| Locale::parse(lang.trim().to_ascii_lowercase().as_str()).ok()),
    };
    let entered = state
        .services
        .app_api()
        .guest_login(&request, &meta)
        .await?;
    let status = if entered.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let mut reply = fields(&entered.status);
    reply.insert("is_new".into(), entered.created.into());
    Ok(answer(status, with_token(reply, &entered.login)))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct KeyBody {
    #[serde(
        alias = "token",
        alias = "url",
        alias = "subscription_key",
        alias = "subscription_url",
        deserialize_with = "text"
    )]
    key: Option<String>,
    #[serde(flatten)]
    device: Device,
}

async fn key_login(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<KeyBody>,
) -> Answer {
    required(&[("key", &body.key)])?;
    let request = KeyRequest {
        key: body.key.unwrap_or_default(),
        info: body.device.info(),
        device_id: given(body.device.device_id),
    };
    let entered = state.services.app_api().key_login(&request, &meta).await?;
    Ok(signed_in(&entered))
}

async fn status(
    State(state): State<AppState>,
    client: AppClient,
    Current(device): Current,
) -> Answer {
    let status = state
        .services
        .app_api()
        .status(client.0.viewer(), device.as_ref())
        .await?;
    Ok(answer(StatusCode::OK, fields(&status)))
}

async fn plans(State(state): State<AppState>, client: AppClient) -> Answer {
    let plans = state.services.app_api().plans(client.0.viewer()).await?;
    Ok(answer(StatusCode::OK, fields(&plans)))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PayBody {
    #[serde(alias = "tariffId", deserialize_with = "text")]
    tariff_id: Option<String>,
    #[serde(alias = "priceOptionId", deserialize_with = "text")]
    price_option_id: Option<String>,
    #[serde(alias = "paymentMethod", deserialize_with = "text")]
    method: Option<String>,
    #[serde(deserialize_with = "text")]
    email: Option<String>,
    #[serde(alias = "keepExtraDevices")]
    keep_extra_devices: Option<bool>,
}

async fn pay(
    State(state): State<AppState>,
    client: AppClient,
    Meta(meta): Meta,
    AppBody(body): AppBody<PayBody>,
) -> Answer {
    let request = PaymentRequest {
        tariff_id: body.tariff_id.unwrap_or_default(),
        price_option_id: body.price_option_id.unwrap_or_default(),
        method: body.method.unwrap_or_default(),
        email: given(body.email),
    };
    let address = meta.ip.as_deref().and_then(|ip| ip.parse().ok());
    let services = state
        .services
        .for_client_session(&client.0.principal)
        .await
        .map_err(AppError::from)?;
    let app = services.app_api();
    let created = match body.keep_extra_devices {
        Some(true) => {
            app.pay_with_devices(client.0.viewer(), &request, address)
                .await?
        }
        _ => app.pay(client.0.viewer(), &request, address).await?,
    };
    Ok(answer(StatusCode::CREATED, fields(&created)))
}

async fn payment(
    State(state): State<AppState>,
    client: AppClient,
    Path(id): Path<String>,
) -> Answer {
    let payment = state
        .services
        .app_api()
        .payment(client.0.viewer(), &id)
        .await?;
    Ok(answer(StatusCode::OK, fields(&payment)))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ReturnQuery {
    order_id: Option<String>,
}

async fn payment_return(
    State(state): State<AppState>,
    query: Result<Query<ReturnQuery>, QueryRejection>,
) -> Answer {
    let order_id = query.ok().and_then(|Query(query)| query.order_id);
    let back = state
        .services
        .app_api()
        .payment_return(order_id.as_deref())
        .await?;
    let brand = state.services.settings().brand_name.clone();
    Ok(client_app_page::response(&brand, &back))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PageBody {
    #[serde(
        alias = "token",
        alias = "url",
        alias = "subscription_key",
        alias = "subscription_url",
        deserialize_with = "text"
    )]
    key: Option<String>,
    #[serde(alias = "paymentId", deserialize_with = "text")]
    payment_id: Option<String>,
    #[serde(deserialize_with = "text")]
    amount: Option<String>,
    #[serde(alias = "itemId", deserialize_with = "text")]
    item_id: Option<String>,
    #[serde(flatten)]
    order: PayBody,
}

async fn page_plans(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[("key", &body.key)])?;
    let plans = state
        .services
        .app_api()
        .page_plans(body.key.as_deref().unwrap_or_default(), &meta)
        .await?;
    Ok(answer(StatusCode::OK, fields(&plans)))
}

async fn page_pay(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[("key", &body.key)])?;
    let request = PaymentRequest {
        tariff_id: body.order.tariff_id.unwrap_or_default(),
        price_option_id: body.order.price_option_id.unwrap_or_default(),
        method: body.order.method.unwrap_or_default(),
        email: None,
    };
    let created = state
        .services
        .app_api()
        .page_pay(body.key.as_deref().unwrap_or_default(), &request, &meta)
        .await?;
    Ok(answer(StatusCode::CREATED, fields(&created)))
}

async fn page_payment(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[("key", &body.key), ("payment_id", &body.payment_id)])?;
    let payment = state
        .services
        .app_api()
        .page_payment(
            body.key.as_deref().unwrap_or_default(),
            body.payment_id.as_deref().unwrap_or_default(),
            &meta,
        )
        .await?;
    Ok(answer(StatusCode::OK, fields(&payment)))
}

async fn page_topup_options(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[("key", &body.key)])?;
    let options = state
        .services
        .app_api()
        .page_topup_options(body.key.as_deref().unwrap_or_default(), &meta)
        .await?;
    Ok(answer(StatusCode::OK, fields(&options)))
}

async fn page_topup(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[
        ("key", &body.key),
        ("amount", &body.amount),
        ("method", &body.order.method),
    ])?;
    let invoice = state
        .services
        .app_api()
        .page_topup(
            body.key.as_deref().unwrap_or_default(),
            body.amount.as_deref().unwrap_or_default(),
            body.order.method.as_deref().unwrap_or_default(),
            &meta,
        )
        .await?;
    Ok(answer(StatusCode::CREATED, fields(&invoice)))
}

async fn page_items(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[("key", &body.key)])?;
    let items = state
        .services
        .app_api()
        .page_items(body.key.as_deref().unwrap_or_default(), &meta)
        .await?;
    Ok(answer(StatusCode::OK, fields(&items)))
}

async fn page_item(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<PageBody>,
) -> Answer {
    required(&[
        ("key", &body.key),
        ("item_id", &body.item_id),
        ("method", &body.order.method),
    ])?;
    let invoice = state
        .services
        .app_api()
        .page_item(
            body.key.as_deref().unwrap_or_default(),
            body.item_id.as_deref().unwrap_or_default(),
            body.order.method.as_deref().unwrap_or_default(),
            &meta,
        )
        .await?;
    Ok(answer(StatusCode::CREATED, fields(&invoice)))
}

async fn page_return(
    State(state): State<AppState>,
    query: Result<Query<ReturnQuery>, QueryRejection>,
) -> Answer {
    let order_id = query.ok().and_then(|Query(query)| query.order_id);
    let back = state
        .services
        .app_api()
        .page_return(order_id.as_deref())
        .await?;
    let brand = state.services.settings().brand_name.clone();
    Ok(client_app_page::from_page(&brand, &back))
}

fn code_sent(sent: &CodeSent, status: &str, message: &str) -> Response {
    answer(
        StatusCode::ACCEPTED,
        fields(json!({
            "status": status,
            "email": sent.email,
            "expires_at": moment(sent.expires_at),
            "message": message,
        })),
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AccountBody {
    #[serde(deserialize_with = "text")]
    email: Option<String>,
    #[serde(deserialize_with = "text")]
    password: Option<String>,
    #[serde(deserialize_with = "text")]
    code: Option<String>,
    #[serde(alias = "tempToken", deserialize_with = "text")]
    temp_token: Option<String>,
    #[serde(flatten)]
    device: Device,
}

impl AccountBody {
    fn login(self) -> LoginRequest {
        let info = self.device.info();
        LoginRequest {
            email: self.email.unwrap_or_default(),
            password: self.password,
            code: given(self.code),
            device_id: given(self.device.device_id),
            info,
        }
    }
}

async fn register(
    State(state): State<AppState>,
    client: Holder,
    Meta(meta): Meta,
    AppBody(body): AppBody<AccountBody>,
) -> Answer {
    required(&[("email", &body.email)])?;
    let sent = state
        .services
        .app_api()
        .register_account(
            &client.0,
            body.email.as_deref().unwrap_or_default(),
            body.password.as_deref(),
            &meta,
        )
        .await?;
    Ok(code_sent(
        &sent,
        "confirmation_sent",
        lang::pick(
            "Мы отправили письмо с кодом. Введите его, чтобы создать личный кабинет.",
            "We emailed you a code. Enter it to create your account.",
        ),
    ))
}

async fn confirm(
    State(state): State<AppState>,
    client: Holder,
    Meta(meta): Meta,
    Current(device): Current,
    AppBody(body): AppBody<AccountBody>,
) -> Answer {
    required(&[("code", &body.code)])?;
    let device = device.or_else(|| body.device.device_id.as_deref().and_then(DeviceId::parse));
    let status = state
        .services
        .app_api()
        .confirm_account(
            &client.0,
            body.code.as_deref().unwrap_or_default().trim(),
            device.as_ref(),
            &meta,
        )
        .await?;
    Ok(answer(StatusCode::OK, fields(&status)))
}

fn registration(done: &Registration) -> Value {
    let mut shown = Map::new();
    shown.insert(
        "status".into(),
        serde_json::to_value(done.status).unwrap_or_default(),
    );
    if let Some(list) = &done.list {
        shown.insert("limit".into(), list.limit.into());
        shown.insert("used".into(), list.used.into());
    }
    Value::Object(shown)
}

fn signed_in(entered: &SignIn) -> Response {
    let mut reply = fields(&entered.status);
    reply.insert(
        "device_registration".into(),
        entered.device.as_ref().map_or(Value::Null, registration),
    );
    answer(StatusCode::OK, with_token(reply, &entered.login))
}

fn login_code_sent(sent: &CodeSent) -> Response {
    code_sent(
        sent,
        "code_sent",
        lang::pick(
            "Если эта почта привязана к личному кабинету, на неё придёт письмо с кодом.",
            "If this email belongs to an account, a code will arrive in it.",
        ),
    )
}

async fn login(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<AccountBody>,
) -> Answer {
    required(&[("email", &body.email)])?;
    let entered = state
        .services
        .app_api()
        .account_login(&body.login(), &meta)
        .await?;
    Ok(match entered {
        AccountLogin::Entered(entered) => signed_in(&entered),
        AccountLogin::CodeSent(sent) => login_code_sent(&sent),
    })
}

async fn second_step(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<AccountBody>,
) -> Answer {
    required(&[("temp_token", &body.temp_token), ("code", &body.code)])?;
    let info = body.device.info();
    let entered = state
        .services
        .app_api()
        .second_step(
            body.temp_token.as_deref().unwrap_or_default().trim(),
            body.code.as_deref().unwrap_or_default().trim(),
            given(body.device.device_id).as_deref(),
            &info,
            &meta,
        )
        .await?;
    Ok(signed_in(&entered))
}

async fn reset_password(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<AccountBody>,
) -> Answer {
    required(&[("email", &body.email)])?;
    let sent = state
        .services
        .app_api()
        .reset_password(body.email.as_deref().unwrap_or_default(), &meta)
        .await?;
    Ok(login_code_sent(&sent))
}

async fn confirm_password(
    State(state): State<AppState>,
    Meta(meta): Meta,
    AppBody(body): AppBody<AccountBody>,
) -> Answer {
    required(&[("email", &body.email), ("code", &body.code)])?;
    let entered = state
        .services
        .app_api()
        .confirm_password(&body.login(), &meta)
        .await?;
    Ok(signed_in(&entered))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DeleteBody {
    confirm: Option<bool>,
    #[serde(deserialize_with = "text")]
    password: Option<String>,
    #[serde(deserialize_with = "text")]
    code: Option<String>,
}

async fn deletion_terms(State(state): State<AppState>, client: Holder) -> Answer {
    let terms = state.services.app_api().deletion_terms(&client.0).await?;
    Ok(answer(StatusCode::OK, fields(&terms)))
}

async fn delete_account(
    State(state): State<AppState>,
    client: Holder,
    Meta(meta): Meta,
    AppBody(body): AppBody<DeleteBody>,
) -> Answer {
    let request = DeletionRequest {
        confirm: body.confirm == Some(true),
        password: body.password,
        code: given(body.code),
    };
    let done = state
        .services
        .app_api()
        .delete_account(&client.0, &request, &meta)
        .await?;
    Ok(match done {
        Deletion::Deleted => answer(StatusCode::OK, fields(json!({ "status": "deleted" }))),
        Deletion::CodeSent(sent) => code_sent(
            &sent,
            "code_sent",
            lang::pick(
                "Мы отправили письмо с кодом. Введите его, чтобы удалить аккаунт.",
                "We emailed you a code. Enter it to delete your account.",
            ),
        ),
    })
}

async fn devices(
    State(state): State<AppState>,
    client: Holder,
    Current(device): Current,
) -> Answer {
    let list = state
        .services
        .app_api()
        .devices(client.0.client_id, device.as_ref())
        .await?;
    Ok(answer(StatusCode::OK, fields(&list)))
}

async fn add_device(
    State(state): State<AppState>,
    client: Holder,
    AppBody(body): AppBody<Device>,
) -> Answer {
    let device_id = body.device_id.clone().unwrap_or_default();
    let done = state
        .services
        .app_api()
        .add_device(client.0.client_id, &device_id, &body.info())
        .await?;
    let status = match done.status {
        Registered::Registered => StatusCode::CREATED,
        _ => StatusCode::OK,
    };
    Ok(answer(
        status,
        fields(json!({ "status": done.status, "device_id": device_id.trim() })),
    ))
}

async fn remove_device(
    State(state): State<AppState>,
    client: Holder,
    Path(hwid): Path<String>,
) -> Answer {
    state
        .services
        .app_api()
        .remove_device(client.0.client_id, &hwid)
        .await?;
    Ok(answer(
        StatusCode::OK,
        fields(json!({ "status": "removed" })),
    ))
}

async fn refresh(State(state): State<AppState>, client: AppClient, Meta(meta): Meta) -> Answer {
    let login = state.services.app_api().refresh(&client.0, &meta).await?;
    Ok(answer(StatusCode::OK, with_token(Map::new(), &login)))
}
