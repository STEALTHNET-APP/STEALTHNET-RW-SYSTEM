use crate::cookies::{self, SameSite};
use crate::error::ApiResult;
use crate::extract::{ApiJson, CLIENT_COOKIE, CurrentClient, Meta, cookie};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use sn_services::device_links::DeviceLink;
use sn_services::guest_buy::{
    Entered, GuestCart, GuestCheckout, GuestOrder, JoinOffer, JoinWay, SECRET_DAYS,
};
use sn_services::two_factor::CabinetLogin;
use sn_services::utm_tracking::site_utm;
use uuid::Uuid;

pub const GUEST_COOKIE: &str = "sn_guest";
const COOKIE_PATH: &str = "/api/public/buy";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/public/buy", post(start))
        .route("/api/public/buy/quote", post(quote))
        .route("/api/public/buy/resend", post(resend_by_email))
        .route("/api/public/buy/enter", post(enter))
        .route("/api/public/buy/orders/{order}", get(order))
        .route("/api/public/buy/orders/{order}/open", post(open))
        .route("/api/public/buy/orders/{order}/resend", post(resend))
        .route("/api/public/buy/orders/{order}/email", put(change_email))
}

pub fn client_routes() -> Router<AppState> {
    Router::new()
        .route("/guest-purchases", get(offers))
        .route("/guest-purchases/{id}/join", post(join))
}

fn secret(headers: &HeaderMap) -> Option<String> {
    cookie(headers, GUEST_COOKIE)
}

fn with_secret(state: &AppState, secret: &str, body: impl serde::Serialize) -> Response {
    let cookie = cookies::scoped(
        state,
        GUEST_COOKIE,
        secret,
        COOKIE_PATH,
        SECRET_DAYS * 86_400,
        SameSite::Lax,
    );
    cookies::with_cookie(cookie, Json(body))
}

fn done() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct QuoteBody {
    #[serde(flatten)]
    cart: GuestCart,
    #[serde(default)]
    captcha: Option<String>,
    #[serde(default)]
    referral: Option<String>,
}

async fn quote(
    State(state): State<AppState>,
    Meta(meta): Meta,
    headers: HeaderMap,
    ApiJson(body): ApiJson<QuoteBody>,
) -> ApiResult<Response> {
    let (mut view, fresh) = state
        .services
        .guest_buy()
        .quote(
            &body.cart,
            secret(&headers).as_deref(),
            body.captcha.as_deref(),
            &meta,
        )
        .await?;
    view.invitation = state
        .services
        .guest_buy()
        .invitation(&body.cart, body.referral.as_deref(), view.total)
        .await?;
    Ok(match fresh {
        Some(secret) => with_secret(&state, &secret, view),
        None => cookies::with_cookie(None, Json(view)),
    })
}

#[derive(Deserialize)]
struct StartBody {
    #[serde(flatten)]
    cart: GuestCart,
    email: String,
    provider: String,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    accepted: Vec<String>,
    #[serde(default)]
    consent: Option<String>,
    #[serde(default)]
    utm: Option<serde_json::Value>,
    #[serde(default)]
    referral: Option<String>,
    #[serde(default)]
    captcha: Option<String>,
    #[serde(default)]
    phone: Option<String>,
}

async fn start(
    State(state): State<AppState>,
    Meta(meta): Meta,
    headers: HeaderMap,
    ApiJson(body): ApiJson<StartBody>,
) -> ApiResult<Response> {
    let form = GuestCheckout {
        email: body.email,
        provider: body.provider,
        method: body.method,
        accepted: body.accepted,
        consent: body.consent,
        utm: body.utm.as_ref().and_then(site_utm),
        referral: body.referral,
        captcha: body.captcha,
        phone: body.phone,
    };
    let started = state
        .services
        .guest_buy()
        .start(&body.cart, &form, secret(&headers).as_deref(), &meta)
        .await?;
    Ok(with_secret(&state, &started.secret, &started))
}

async fn order(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order): Path<Uuid>,
) -> ApiResult<Json<GuestOrder>> {
    Ok(Json(
        state
            .services
            .guest_buy()
            .order(secret(&headers).as_deref(), order)
            .await?,
    ))
}

async fn open(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order): Path<Uuid>,
) -> ApiResult<Json<DeviceLink>> {
    Ok(Json(
        state
            .services
            .guest_buy()
            .open_link(secret(&headers).as_deref(), order)
            .await?,
    ))
}

async fn resend(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    state
        .services
        .guest_buy()
        .resend(secret(&headers).as_deref(), order)
        .await?;
    Ok(done())
}

#[derive(Deserialize)]
struct EmailBody {
    email: String,
    #[serde(default)]
    captcha: Option<String>,
}

async fn change_email(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order): Path<Uuid>,
    ApiJson(body): ApiJson<EmailBody>,
) -> ApiResult<Json<serde_json::Value>> {
    state
        .services
        .guest_buy()
        .change_email(secret(&headers).as_deref(), order, &body.email)
        .await?;
    Ok(done())
}

async fn resend_by_email(
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<EmailBody>,
) -> ApiResult<Json<serde_json::Value>> {
    state
        .services
        .guest_buy()
        .resend_by_email(&body.email, body.captcha.as_deref(), &meta)
        .await?;
    Ok(done())
}

#[derive(Deserialize)]
struct EnterBody {
    token: String,
}

async fn enter(
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<EnterBody>,
) -> ApiResult<Response> {
    let entered = state.services.guest_buy().enter(&body.token, &meta).await?;
    let Entered::Session(login) = entered else {
        return Ok(cookies::with_cookie(
            None,
            Json(serde_json::json!({ "known": true })),
        ));
    };
    let session = match login.as_ref() {
        CabinetLogin::Session(session) => cookies::session(
            &state,
            CLIENT_COOKIE,
            &session.token,
            Some(session.expires_at),
            SameSite::Lax,
        ),
        CabinetLogin::TotpRequired(_) => None,
    };
    Ok(cookies::with_cookie(
        session,
        Json(serde_json::json!({ "known": false })),
    ))
}

async fn offers(
    client: CurrentClient,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<JoinOffer>>> {
    Ok(Json(state.services.guest_buy().offers(&client.0).await?))
}

async fn join(
    client: CurrentClient,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let way: JoinWay = state.services.guest_buy().join(&client.0, id).await?;
    Ok(Json(serde_json::json!({ "way": way })))
}
