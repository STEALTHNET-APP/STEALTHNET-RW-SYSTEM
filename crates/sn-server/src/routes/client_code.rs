use crate::cookies::{self, SameSite};
use crate::error::ApiResult;
use crate::extract::{ApiJson, CLIENT_COOKIE, CurrentClient, Meta};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_services::access_code::LinkOptions;
use sn_services::email_change::EmailPending;
use sn_services::telegram_link::{TelegramLinkStart, TelegramLinkStatus};
use sn_services::two_factor::CabinetLogin;

pub const LINK_PATHS: [&str; 9] = [
    "/api/client/me",
    "/api/client/auth/logout",
    "/api/client/auth/code/link",
    "/api/client/auth/code/telegram",
    "/api/client/auth/code/telegram/status",
    "/api/client/auth/code/telegram/cancel",
    "/api/client/auth/code/email",
    "/api/client/auth/code/email/confirm",
    "/api/client/auth/code/finish",
];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/code", post(login))
        .route("/auth/code/link", get(options))
        .route("/auth/code/telegram", post(telegram))
        .route("/auth/code/telegram/status", post(telegram_status))
        .route("/auth/code/telegram/cancel", post(telegram_cancel))
        .route("/auth/code/email", post(email))
        .route("/auth/code/email/confirm", post(email_confirm))
        .route("/auth/code/finish", post(finish))
}

fn with_session(
    state: &AppState,
    login: &sn_services::auth::ClientLogin,
    body: impl serde::Serialize,
) -> Response {
    let cookie = cookies::session(
        state,
        CLIENT_COOKIE,
        &login.token,
        Some(login.expires_at),
        SameSite::Lax,
    );
    cookies::with_cookie(cookie, Json(body))
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

async fn login(
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<CodeBody>,
) -> ApiResult<Response> {
    let login = state
        .services
        .auth()
        .access_code_login(&body.code, &meta)
        .await?;
    Ok(match &login {
        CabinetLogin::Session(session) => with_session(&state, session, &login),
        CabinetLogin::TotpRequired(_) => cookies::with_cookie(None, Json(&login)),
    })
}

async fn options(
    client: CurrentClient,
    State(state): State<AppState>,
) -> ApiResult<Json<LinkOptions>> {
    Ok(Json(
        state.services.auth().access_link_options(&client.0).await?,
    ))
}

async fn telegram(
    client: CurrentClient,
    State(state): State<AppState>,
    Meta(meta): Meta,
) -> ApiResult<Json<TelegramLinkStart>> {
    Ok(Json(
        state
            .services
            .auth()
            .access_link_telegram(&client.0, &meta)
            .await?,
    ))
}

#[derive(Deserialize)]
struct PollBody {
    poll_token: String,
}

async fn telegram_status(
    client: CurrentClient,
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<PollBody>,
) -> ApiResult<Json<TelegramLinkStatus>> {
    Ok(Json(
        state
            .services
            .telegram_links()
            .status(&client.0, &body.poll_token, &meta)
            .await?,
    ))
}

async fn telegram_cancel(
    client: CurrentClient,
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PollBody>,
) -> ApiResult<StatusCode> {
    state
        .services
        .telegram_links()
        .stop(&client.0, &body.poll_token)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct EmailBody {
    email: String,
    #[serde(default)]
    password: Option<String>,
}

async fn email(
    client: CurrentClient,
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<EmailBody>,
) -> ApiResult<Json<EmailPending>> {
    Ok(Json(
        state
            .services
            .auth()
            .access_link_email(&client.0, &body.email, body.password.as_deref(), &meta)
            .await?,
    ))
}

#[derive(Deserialize)]
struct ConfirmBody {
    email: String,
    code: String,
    #[serde(default)]
    password: Option<String>,
}

async fn email_confirm(
    client: CurrentClient,
    State(state): State<AppState>,
    Meta(meta): Meta,
    ApiJson(body): ApiJson<ConfirmBody>,
) -> ApiResult<StatusCode> {
    state
        .services
        .auth()
        .access_link_email_confirm(
            &client.0,
            &body.email,
            &body.code,
            body.password.as_deref(),
            &meta,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn finish(
    client: CurrentClient,
    State(state): State<AppState>,
    Meta(meta): Meta,
) -> ApiResult<Response> {
    let login = state
        .services
        .auth()
        .access_code_finish(&client.0, &meta)
        .await?;
    Ok(with_session(&state, &login, &login))
}
