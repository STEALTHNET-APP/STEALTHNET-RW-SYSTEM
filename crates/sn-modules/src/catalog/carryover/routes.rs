use super::store::{FileInfo, Filter};
use super::{
    ApproveBody, CarryError, ClientState, Decided, Listing, MAX_BYTES, NewRequestBody, RejectBody,
};
use crate::catalog::web::{Admin, Customer, WebError};
use crate::context::ModuleContext;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sn_domain::access::Permission;

const FILE_POLICY: &str = "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; sandbox";

impl From<CarryError> for WebError {
    fn from(err: CarryError) -> Self {
        match err {
            CarryError::Refused(refusal) => WebError::rejected(refusal.code, refusal.message),
            CarryError::Limited => WebError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "carryover.rate_limited",
                "Слишком много попыток, попробуйте завтра",
            ),
            CarryError::Grant(refusal) => {
                WebError::new(StatusCode::CONFLICT, refusal.code, refusal.message)
            }
            CarryError::Module(err) => err.into(),
        }
    }
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/requests", get(list))
        .route("/requests/{id}", delete(remove))
        .route("/requests/{id}/approve", post(approve))
        .route("/requests/{id}/reject", post(reject))
        .route("/files/{id}", get(file))
        .with_state(ctx)
}

pub fn client(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/state", get(state))
        .route(
            "/files",
            post(upload).layer(DefaultBodyLimit::max(MAX_BYTES + 1024)),
        )
        .route("/files/{id}", delete(drop_file))
        .route("/requests", post(submit))
        .route("/requests/{id}/cancel", post(cancel))
        .with_state(ctx)
}

fn person(admin: &Admin) -> Result<(), WebError> {
    if admin.0.api_key.is_some() {
        return Err(WebError::new(
            StatusCode::FORBIDDEN,
            "carryover.admins_only",
            "Заявки на перенос видит только администратор в админке, ключам API они недоступны",
        ));
    }
    admin.require_client_module()
}

fn decides(admin: &Admin) -> Result<(), WebError> {
    person(admin)?;
    admin.require(Permission::ClientsWrite)
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    status: Option<String>,
}

async fn list(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ListQuery>,
) -> Result<Json<Listing>, WebError> {
    person(&admin)?;
    let filter = Filter::parse(query.status.as_deref()).ok_or_else(|| {
        WebError::rejected("validation.invalid_value", "фильтр: open, decided или all")
    })?;
    Ok(Json(super::listing(&ctx, filter).await?))
}

async fn file(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Response, WebError> {
    person(&admin)?;
    let (mime, bytes) = super::admin_file(&ctx, id).await?;
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&mime)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(FILE_POLICY),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=600"),
    );
    Ok(response)
}

async fn approve(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<ApproveBody>,
) -> Result<Json<Decided>, WebError> {
    decides(&admin)?;
    let admin_id = admin.0.admin_id;
    let decided = tokio::spawn(async move { super::approve(&ctx, admin_id, id, &body).await })
        .await
        .map_err(|_| {
            WebError::from(crate::error::ModuleError::Core(
                "одобрение прервалось".into(),
            ))
        })?;
    Ok(Json(decided?))
}

async fn reject(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Json(body): Json<RejectBody>,
) -> Result<Json<Decided>, WebError> {
    decides(&admin)?;
    Ok(Json(
        super::reject(&ctx, admin.0.admin_id, id, &body).await?,
    ))
}

async fn remove(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<StatusCode, WebError> {
    decides(&admin)?;
    super::remove(&ctx, admin.0.admin_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn state(
    State(ctx): State<ModuleContext>,
    customer: Customer,
) -> Result<Json<ClientState>, WebError> {
    Ok(Json(super::state(&ctx, customer.0.client_id).await?))
}

#[derive(Deserialize)]
struct UploadQuery {
    #[serde(default)]
    name: Option<String>,
}

async fn upload(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Query(query): Query<UploadQuery>,
    body: Bytes,
) -> Result<Json<FileInfo>, WebError> {
    customer.require_full()?;
    let name: String = query
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("image")
        .chars()
        .take(255)
        .collect();
    Ok(Json(
        super::upload(&ctx, customer.0.client_id, &name, &body).await?,
    ))
}

async fn drop_file(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Path(id): Path<i64>,
) -> Result<StatusCode, WebError> {
    customer.require_full()?;
    super::drop_file(&ctx, customer.0.client_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn submit(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Json(body): Json<NewRequestBody>,
) -> Result<Json<ClientState>, WebError> {
    customer.require_full()?;
    Ok(Json(
        super::submit(&ctx, customer.0.client_id, &body).await?,
    ))
}

async fn cancel(
    State(ctx): State<ModuleContext>,
    customer: Customer,
    Path(id): Path<i64>,
) -> Result<Json<ClientState>, WebError> {
    customer.require_full()?;
    Ok(Json(super::cancel(&ctx, customer.0.client_id, id).await?))
}
