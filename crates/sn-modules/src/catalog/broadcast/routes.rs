use super::auto_promo::{self, Words};
use super::lists::{self, Loaded, Numbers};
use super::page::{Form, page};
use super::sales::{self, Buyers, OnceSales, RuleSales, Source};
use super::telegram_video::{self, Asked, RequestView};
use super::{
    Audience, AutoReach, Broadcast, BroadcastError, ButtonSpec, Channel, Draft, EarlierQuery,
    EarlierReach, IMAGE_MAX_BYTES, ImageMeta, ListItem, MEDIA_PART_BYTES, MailView, MediaKind,
    MediaPart, MediaSource, Options, Reach, ReachQuery, Rule, RuleDraft, RuleItem, RulePromo,
    TemplateDraft, TemplateItem, TestReport, TestTarget, Unsubscribe, UnsubscribeView,
    VIDEO_MAX_BYTES, Wanted, auto_tariff,
};
use crate::catalog::web::{Admin, WebError};
use crate::context::{ModuleContext, RateLimit};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::client::Locale;
use sn_domain::ids::ClientId;
use sn_domain::lang;
use sn_domain::money::Currency;
use sn_domain::paging::{Page, PageRequest};
use sn_store::ClientConditions;
use uuid::Uuid;

const UPLOAD_LIMIT: usize = if IMAGE_MAX_BYTES > VIDEO_MAX_BYTES {
    IMAGE_MAX_BYTES
} else {
    VIDEO_MAX_BYTES
} + 64 * 1024;

const LIST_LIMIT: usize = lists::BYTES_MAX * 4;

pub const TEST_LETTERS: RateLimit = RateLimit {
    scope: "broadcast_test_letters",
    limit: 20,
    window_seconds: 3600,
};

impl From<BroadcastError> for WebError {
    fn from(err: BroadcastError) -> Self {
        match err {
            BroadcastError::Rejected { code, message } => WebError::rejected(code, message),
            BroadcastError::Module(err) => err.into(),
        }
    }
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/options", get(options))
        .route("/broadcasts", get(list).post(create))
        .route("/broadcasts/{id}", get(view).put(update).delete(remove))
        .route("/broadcasts/{id}/send", post(send))
        .route("/broadcasts/{id}/cancel", post(cancel))
        .route("/broadcasts/{id}/resume", post(resume))
        .route("/broadcasts/{id}/copy", post(copy))
        .route("/broadcasts/{id}/template", post(template_save))
        .route("/templates", get(template_list).post(template_create))
        .route("/templates/{id}", put(template_update))
        .route("/audience", post(audience))
        .route(
            "/lists",
            post(list_load).layer(DefaultBodyLimit::max(LIST_LIMIT)),
        )
        .route("/test", post(test))
        .route("/letter", post(letter))
        .route(
            "/images",
            post(upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route("/uploads", post(upload_begin))
        .route(
            "/uploads/{key}",
            get(upload_status)
                .put(upload_put)
                .delete(upload_cancel)
                .layer(DefaultBodyLimit::max(UPLOAD_PART_LIMIT)),
        )
        .route("/uploads/{key}/finish", post(upload_finish))
        .route("/images/{id}", get(image))
        .route("/images/{id}/poster", get(poster).post(poster_set))
        .route("/video", post(video_ask))
        .route("/video/{id}", get(video_status).delete(video_withdraw))
        .route("/auto", get(auto_list).post(auto_create))
        .route("/auto/reach", post(auto_reach))
        .route("/auto/presets/enable", post(auto_presets))
        .route(
            "/auto/{id}",
            get(auto_view).put(auto_update).delete(auto_remove),
        )
        .route("/auto/{id}/switch", post(auto_switch))
        .route("/auto/earlier", post(auto_earlier))
        .route(
            "/auto/{id}/catch-up",
            post(auto_catch_up).delete(auto_catch_up_stop),
        )
        .route("/sales", get(sales_once))
        .route("/sales/auto", get(sales_auto))
        .route("/sales/buyers", get(sales_buyers))
        .with_state(ctx.clone())
        .merge(super::notices::admin(ctx.clone()))
        .merge(super::site::admin(ctx))
}

fn money_conditions(admin: &Admin, audience: Option<&ClientConditions>) -> Result<(), WebError> {
    if audience.is_some_and(ClientConditions::uses_money) && !admin.sees_money() {
        return Err(WebError::new(
            StatusCode::FORBIDDEN,
            "auth.forbidden",
            "Условия про оплаты и баланс доступны с правом «Деньги»",
        ));
    }
    Ok(())
}

fn money_allowed(admin: &Admin, audience: &Audience) -> Result<(), WebError> {
    if audience.uses_money() && !admin.sees_money() {
        return Err(WebError::new(
            StatusCode::FORBIDDEN,
            "auth.forbidden",
            "Условия про оплаты и баланс доступны с правом «Деньги»",
        ));
    }
    Ok(())
}

fn parse<T: DeserializeOwned>(body: &Bytes) -> Result<T, WebError> {
    serde_json::from_slice(body).map_err(|err| {
        tracing::debug!(error = %err, "рассылки: тело запроса не разобрано");
        WebError::rejected(
            "validation.invalid_value",
            "Запрос не разобран: обновите страницу и попробуйте ещё раз",
        )
    })
}

async fn options(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<Options>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::options(&ctx).await?))
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<i64>,
}

async fn list(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<ListItem>>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        super::list(&ctx, PageRequest::new(query.limit, query.after)).await?,
    ))
}

async fn create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    let draft: Draft = parse(&body)?;
    money_allowed(&admin, &draft.audience)?;
    Ok(Json(
        super::create(&ctx, &draft, Some(admin.0.admin_id)).await?,
    ))
}

async fn view(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::view(&ctx, id).await?))
}

async fn update(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    let draft: Draft = parse(&body)?;
    money_allowed(&admin, &draft.audience)?;
    Ok(Json(super::update(&ctx, id, &draft).await?))
}

async fn remove(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Broadcast)?;
    super::delete(&ctx, id).await?;
    Ok(Json(serde_json::json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct SendBody {
    #[serde(default)]
    at: Option<DateTime<Utc>>,
}

async fn send(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: SendBody = if body.is_empty() {
        SendBody { at: None }
    } else {
        parse(&body)?
    };
    Ok(Json(
        super::start(&ctx, id, body.at, Some(admin.0.admin_id)).await?,
    ))
}

async fn cancel(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::cancel(&ctx, id, Some(admin.0.admin_id)).await?))
}

async fn resume(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::resume(&ctx, id, Some(admin.0.admin_id)).await?))
}

#[derive(Deserialize)]
struct ListLoad {
    #[serde(default)]
    numbers: Numbers,
}

async fn list_load(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ListLoad>,
    body: Bytes,
) -> Result<Json<Loaded>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        lists::load(&ctx, &body, query.numbers, Some(admin.0.admin_id)).await?,
    ))
}

async fn copy(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::copy(&ctx, id, Some(admin.0.admin_id)).await?))
}

#[derive(serde::Serialize)]
struct TemplateList {
    items: Vec<TemplateItem>,
}

async fn template_list(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<TemplateList>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(TemplateList {
        items: super::templates(&ctx).await?,
    }))
}

async fn template_create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: TemplateDraft = parse(&body)?;
    money_allowed(&admin, &body.draft.audience)?;
    Ok(Json(
        super::create_template(&ctx, &body, Some(admin.0.admin_id)).await?,
    ))
}

async fn template_update(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: TemplateDraft = parse(&body)?;
    money_allowed(&admin, &body.draft.audience)?;
    Ok(Json(
        super::update_template(&ctx, id, &body, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(Deserialize)]
struct NameBody {
    #[serde(default)]
    name: String,
}

async fn template_save(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Broadcast>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: NameBody = parse(&body)?;
    Ok(Json(
        super::save_template(&ctx, id, &body.name, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(serde::Serialize)]
struct RuleList {
    items: Vec<RuleItem>,
}

async fn auto_list(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<RuleList>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(RuleList {
        items: super::rules(&ctx).await?,
    }))
}

async fn auto_create(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<Rule>, WebError> {
    admin.require(Permission::Broadcast)?;
    let draft: RuleDraft = parse(&body)?;
    money_conditions(&admin, draft.audience.as_ref())?;
    Ok(Json(
        super::create_rule(&ctx, &draft, Some(admin.0.admin_id)).await?,
    ))
}

async fn auto_view(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Rule>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::rule(&ctx, id).await?))
}

async fn auto_update(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Rule>, WebError> {
    admin.require(Permission::Broadcast)?;
    let draft: RuleDraft = parse(&body)?;
    money_conditions(&admin, draft.audience.as_ref())?;
    Ok(Json(
        super::update_rule(&ctx, id, &draft, Some(admin.0.admin_id)).await?,
    ))
}

async fn auto_remove(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Broadcast)?;
    super::delete_rule(&ctx, id, Some(admin.0.admin_id)).await?;
    Ok(Json(serde_json::json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct SwitchBody {
    enabled: bool,
}

async fn auto_switch(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Rule>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: SwitchBody = parse(&body)?;
    Ok(Json(
        super::switch_rule(&ctx, id, body.enabled, Some(admin.0.admin_id)).await?,
    ))
}

async fn auto_presets(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Broadcast)?;
    let enabled = super::enable_presets(&ctx, Some(admin.0.admin_id)).await?;
    Ok(Json(serde_json::json!({ "enabled": enabled })))
}

async fn auto_reach(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<AutoReach>, WebError> {
    admin.require(Permission::Broadcast)?;
    let query: ReachQuery = parse(&body)?;
    money_conditions(&admin, query.audience.as_ref())?;
    Ok(Json(super::rule_reach(&ctx, &query).await?))
}

async fn auto_earlier(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<EarlierReach>, WebError> {
    admin.require(Permission::Broadcast)?;
    let query: EarlierQuery = parse(&body)?;
    money_conditions(&admin, query.rule.audience.as_ref())?;
    Ok(Json(super::rule_earlier(&ctx, &query).await?))
}

#[derive(Deserialize)]
struct CatchUpBody {
    expected: i64,
}

async fn auto_catch_up(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Json<Rule>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: CatchUpBody = parse(&body)?;
    Ok(Json(
        super::start_catch_up(&ctx, id, body.expected, Some(admin.0.admin_id)).await?,
    ))
}

async fn auto_catch_up_stop(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Json<Rule>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        super::stop_catch_up(&ctx, id, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(Deserialize)]
struct AudienceBody {
    audience: Audience,
}

async fn audience(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<Reach>, WebError> {
    admin.require(Permission::Broadcast)?;
    let body: AudienceBody = parse(&body)?;
    money_allowed(&admin, &body.audience)?;
    Ok(Json(super::reach(&ctx, body.audience).await?))
}

#[derive(Deserialize)]
struct TestBody {
    #[serde(default)]
    client_id: Option<ClientId>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    image_id: Option<i64>,
    #[serde(default)]
    buttons: Vec<ButtonSpec>,
    #[serde(default)]
    promo: Option<RulePromo>,
    #[serde(default)]
    tariff: bool,
    #[serde(default)]
    locale: Locale,
}

fn sample(
    ctx: &ModuleContext,
    promo: Option<RulePromo>,
    tariff: bool,
    locale: Locale,
    subject: &mut Option<String>,
    text: &mut String,
) -> Result<(), BroadcastError> {
    sample_promo(ctx, promo, locale, subject, text)?;
    if tariff {
        let title = auto_tariff::example(locale);
        *text = auto_tariff::sample(text, title);
        if let Some(subject) = subject {
            *subject = auto_tariff::plain(subject, title);
        }
    }
    Ok(())
}

fn sample_promo(
    ctx: &ModuleContext,
    promo: Option<RulePromo>,
    locale: Locale,
    subject: &mut Option<String>,
    text: &mut String,
) -> Result<(), BroadcastError> {
    let Some(promo) = promo else {
        return Ok(());
    };
    let promo = promo.checked()?;
    auto_promo::misplaced(
        &promo,
        [subject.as_deref(), Some(text.as_str())]
            .into_iter()
            .flatten(),
    )?;
    let words = Words::example(
        &promo,
        locale,
        ctx.core.core_settings().remna_offset(),
        Utc::now(),
    );
    *text = words.sample(text);
    if let Some(subject) = subject {
        *subject = words.plain(subject);
    }
    Ok(())
}

async fn test(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<TestReport>, WebError> {
    admin.require(Permission::Broadcast)?;
    let mut body: TestBody = parse(&body)?;
    sample(
        &ctx,
        body.promo,
        body.tariff,
        body.locale,
        &mut body.subject,
        &mut body.text,
    )?;
    let target = match (body.email, body.client_id) {
        (Some(email), _) => TestTarget::Address(email),
        (None, Some(client)) => TestTarget::Client(client),
        (None, None) => {
            return Err(WebError::rejected(
                "validation.invalid_value",
                "Выберите клиента или укажите адрес для проверки",
            ));
        }
    };
    if matches!(target, TestTarget::Address(_))
        && !ctx
            .core
            .within_rate_limit(TEST_LETTERS, &admin.0.admin_id.0.to_string())
            .await?
    {
        return Err(WebError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "broadcast.rate_limited",
            "Проверочных писем на адрес — не больше 20 в час. Попробуйте позже или проверьте рассылку на клиенте в боте",
        ));
    }
    let draft = Draft {
        channel: match target {
            TestTarget::Address(_) => Channel::Email,
            TestTarget::Client(_) => Channel::Bot,
        },
        subject: body.subject,
        text: body.text,
        image_id: body.image_id,
        poster_id: None,
        buttons: body.buttons,
        audience: Audience::All,
        site: None,
    };
    Ok(Json(
        super::send_test(&ctx, &draft, target, Some(admin.0.admin_id)).await?,
    ))
}

#[derive(Deserialize)]
struct LetterBody {
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    image_id: Option<i64>,
    #[serde(default)]
    buttons: Vec<ButtonSpec>,
    #[serde(default)]
    promo: Option<RulePromo>,
    #[serde(default)]
    tariff: bool,
    #[serde(default)]
    locale: Locale,
}

async fn letter(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    body: Bytes,
) -> Result<Json<MailView>, WebError> {
    admin.require(Permission::Broadcast)?;
    let mut body: LetterBody = parse(&body)?;
    sample(
        &ctx,
        body.promo,
        body.tariff,
        body.locale,
        &mut body.subject,
        &mut body.text,
    )?;
    Ok(Json(
        super::mail_preview(
            &ctx,
            body.subject.as_deref(),
            &body.text,
            body.image_id,
            &body.buttons,
        )
        .await?,
    ))
}

async fn upload(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ImageMeta>, WebError> {
    admin.require(Permission::Broadcast)?;
    let declared = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let refused = |message: &str| {
        WebError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "broadcast.image",
            message.to_string(),
        )
    };
    let uploaded = match declared.as_str() {
        "image/png" | "image/jpeg" => {
            super::upload_image(&ctx, &body, Some(admin.0.admin_id)).await?
        }
        "video/mp4" => super::upload_video(&ctx, &body, Some(admin.0.admin_id)).await?,
        "video/quicktime" => {
            return Err(refused(
                "Это ролик MOV, а видео с проигрывателем Telegram показывает из MP4. Сохраните ролик в MP4 и загрузите снова",
            ));
        }
        _ => return Err(refused("Нужна картинка JPEG или PNG или видео MP4")),
    };
    Ok(Json(uploaded))
}

fn wanted(headers: &HeaderMap) -> Option<Wanted> {
    headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(Wanted::parse)
}

async fn image(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, WebError> {
    admin.require(Permission::Broadcast)?;
    let part = super::media_part(&ctx, id, wanted(&headers)).await?;
    Ok(media_response(
        &ctx,
        part,
        "private, max-age=86400, immutable",
        false,
    ))
}

fn media_response(
    ctx: &ModuleContext,
    part: MediaPart,
    cache: &'static str,
    nosniff: bool,
) -> Response {
    let (status, content_type, range, body, length, video) = match part {
        MediaPart::Whole {
            content_type,
            kind,
            source,
            total,
        } => (
            StatusCode::OK,
            content_type,
            None,
            match source {
                MediaSource::Db(id) => Body::from_stream(super::media_chunks(
                    ctx.store.clone(),
                    id,
                    total,
                    MEDIA_PART_BYTES,
                )),
                MediaSource::Disk(path) => {
                    Body::from_stream(super::disk_chunks(path, total, MEDIA_PART_BYTES))
                }
            },
            Some(total),
            kind == MediaKind::Video,
        ),
        MediaPart::Part {
            content_type,
            start,
            end,
            total,
            bytes,
        } => (
            StatusCode::PARTIAL_CONTENT,
            content_type,
            Some(format!("bytes {start}-{end}/{total}")),
            Body::from(bytes),
            None,
            true,
        ),
        MediaPart::Outside { total } => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{total}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return response;
        }
    };
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Some(length) = length {
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    }
    if let Some(range) = range.and_then(|range| HeaderValue::from_str(&range).ok()) {
        headers.insert(header::CONTENT_RANGE, range);
    }
    if video {
        headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    if nosniff {
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
    }
    response
}

#[derive(Debug, Deserialize)]
struct PosterAt {
    #[serde(default)]
    at: Option<u32>,
}

const UPLOAD_PART_LIMIT: usize = super::disk::UPLOAD_PART as usize + 1024;

async fn upload_begin(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(ask): Json<super::disk::UploadAsk>,
) -> Result<Json<super::disk::Upload>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        super::disk::begin(&ctx, &ask, Some(admin.0.admin_id)).await?,
    ))
}

async fn upload_status(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(key): Path<Uuid>,
) -> Result<Json<super::disk::Upload>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::disk::status(&ctx, key).await?))
}

#[derive(Debug, Deserialize)]
struct UploadAt {
    at: u64,
}

async fn upload_put(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(key): Path<Uuid>,
    Query(query): Query<UploadAt>,
    body: Bytes,
) -> Result<Json<super::disk::Upload>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(super::disk::put(&ctx, key, query.at, &body).await?))
}

async fn upload_cancel(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(key): Path<Uuid>,
) -> Result<StatusCode, WebError> {
    admin.require(Permission::Broadcast)?;
    super::disk::cancel(&ctx, key).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upload_finish(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(key): Path<Uuid>,
) -> Result<Json<ImageMeta>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        super::disk::finish(&ctx, key, Some(admin.0.admin_id)).await?,
    ))
}

async fn poster_set(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
    Query(query): Query<PosterAt>,
    body: Bytes,
) -> Result<Json<super::Poster>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        super::add_poster(&ctx, id, &body, query.at, Some(admin.0.admin_id)).await?,
    ))
}

async fn poster(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<i64>,
) -> Result<Response, WebError> {
    admin.require(Permission::Broadcast)?;
    let (content_type, bytes) = telegram_video::poster(&ctx, id).await?;
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400, immutable"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(response)
}

#[derive(Debug, Deserialize)]
struct VideoAsk {
    #[serde(default)]
    bot_id: Option<i64>,
    #[serde(default)]
    image_id: Option<i64>,
}

async fn video_ask(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Json(body): Json<VideoAsk>,
) -> Result<Json<Asked>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        telegram_video::ask(&ctx, body.bot_id, body.image_id, admin.0.admin_id).await?,
    ))
}

async fn video_status(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<RequestView>, WebError> {
    admin.require(Permission::Broadcast)?;
    Ok(Json(
        telegram_video::status(&ctx, id, admin.0.admin_id).await?,
    ))
}

async fn video_withdraw(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Broadcast)?;
    telegram_video::withdraw(&ctx, id, admin.0.admin_id).await?;
    Ok(Json(serde_json::json!({ "withdrawn": id })))
}

const SALES_IDS_MAX: usize = 200;

#[derive(Debug, Deserialize)]
struct SalesQuery {
    #[serde(default)]
    ids: String,
}

#[derive(Debug, Serialize)]
struct SalesList<T> {
    currency: Currency,
    money: bool,
    items: Vec<T>,
}

async fn sales_once(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<SalesQuery>,
) -> Result<Json<SalesList<OnceSales>>, WebError> {
    admin.require(Permission::Broadcast)?;
    let ids: Vec<i64> = query
        .ids
        .split(',')
        .filter_map(|id| id.trim().parse().ok())
        .take(SALES_IDS_MAX)
        .collect();
    let (currency, mut items) = sales::of_once(&ctx, &ids).await?;
    let money = admin.sees_money();
    if !money {
        for item in &mut items {
            item.sales = item.sales.without_money();
        }
    }
    Ok(Json(SalesList {
        currency,
        money,
        items,
    }))
}

async fn sales_auto(
    State(ctx): State<ModuleContext>,
    admin: Admin,
) -> Result<Json<SalesList<RuleSales>>, WebError> {
    admin.require(Permission::Broadcast)?;
    let (currency, mut items) = sales::of_rules(&ctx).await?;
    let money = admin.sees_money();
    if !money {
        for item in &mut items {
            item.total = item.total.without_money();
            item.recent = item.recent.without_money();
        }
    }
    Ok(Json(SalesList {
        currency,
        money,
        items,
    }))
}

#[derive(Debug, Deserialize)]
struct BuyersQuery {
    #[serde(default)]
    broadcast: Option<i64>,
    #[serde(default)]
    rule: Option<i64>,
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    page: Option<i64>,
}

async fn sales_buyers(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<BuyersQuery>,
) -> Result<Json<Buyers>, WebError> {
    admin.require(Permission::Broadcast)?;
    admin.require(Permission::ClientsRead)?;
    let source = match (query.broadcast, query.rule) {
        (Some(id), None) => Source::Once(id),
        (None, Some(id)) => Source::Rule(id),
        _ => {
            return Err(WebError::rejected(
                "broadcast.invalid",
                "Укажите рассылку или правило".to_string(),
            ));
        }
    };
    let page = query.page.unwrap_or(0).clamp(0, 10_000);
    let mut conn = ctx.store.conn().await?;
    let mut found = sales::buyers(&mut conn, source, query.days, page).await?;
    if !admin.sees_money() {
        for buyer in &mut found.items {
            buyer.amount = None;
            buyer.stars = None;
        }
    }
    Ok(Json(found))
}

pub fn public(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/images/{key}", get(public_image))
        .route("/videos/{key}", get(public_video))
        .route("/posters/{key}", get(public_poster))
        .route(
            "/unsubscribe/{token}",
            get(unsubscribe_page).post(unsubscribe_now),
        )
        .route("/resubscribe/{token}", post(resubscribe_now))
        .with_state(ctx)
}

async fn public_image(
    State(ctx): State<ModuleContext>,
    Path(key): Path<Uuid>,
) -> Result<Response, WebError> {
    let Some((content_type, bytes)) = super::public_image(&ctx, key).await? else {
        return Err(WebError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Картинка не найдена",
        ));
    };
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(response)
}

const PUBLIC_CACHE: &str = "public, max-age=31536000, immutable";

async fn public_video(
    State(ctx): State<ModuleContext>,
    Path(key): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Response, WebError> {
    let Some(part) = super::public_video(&ctx, key, wanted(&headers)).await? else {
        return Err(WebError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Видео не найдено",
        ));
    };
    Ok(media_response(&ctx, part, PUBLIC_CACHE, true))
}

async fn public_poster(
    State(ctx): State<ModuleContext>,
    Path(key): Path<Uuid>,
) -> Result<Response, WebError> {
    let Some((content_type, bytes)) = super::public_poster(&ctx, key).await? else {
        return Err(WebError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Обложка не найдена",
        ));
    };
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(PUBLIC_CACHE),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

fn unsubscribe_html(view: &UnsubscribeView, token: Uuid) -> (StatusCode, String) {
    let email = view.email.as_deref().unwrap_or_default();
    let unsubscribe = format!("/api/public/m/broadcast/unsubscribe/{token}");
    let resubscribe = format!("/api/public/m/broadcast/resubscribe/{token}");
    let english = lang::current() == Locale::En;
    match view.state {
        Unsubscribe::Unknown => (
            StatusCode::NOT_FOUND,
            page(
                &view.brand,
                lang::pick("Ссылка не найдена", "Link not found"),
                lang::pick(
                    "Возможно, она устарела. Отписаться можно по ссылке из любого нового письма с рассылкой.",
                    "It may be out of date. You can unsubscribe with the link in any new newsletter email.",
                ),
                None,
            ),
        ),
        Unsubscribe::Preview => (
            StatusCode::OK,
            page(
                &view.brand,
                lang::pick("Это проверочное письмо", "This is a test email"),
                lang::pick(
                    "В настоящей рассылке по этой ссылке получатель сможет отписаться от писем.",
                    "In a real newsletter, this link lets the recipient unsubscribe.",
                ),
                None,
            ),
        ),
        Unsubscribe::Asked => (
            StatusCode::OK,
            page(
                &view.brand,
                lang::pick("Отписаться от рассылок?", "Unsubscribe from newsletters?"),
                &if english {
                    format!(
                        "News and offers won't be sent to {email} anymore. Service emails, such as sign-in codes, will keep coming."
                    )
                } else {
                    format!(
                        "Письма с новостями и предложениями на {email} больше не придут. Служебные письма, например коды входа, будут приходить как раньше."
                    )
                },
                Some(Form {
                    action: &unsubscribe,
                    button: lang::pick("Отписаться", "Unsubscribe"),
                    quiet: false,
                }),
            ),
        ),
        Unsubscribe::Done => (
            StatusCode::OK,
            page(
                &view.brand,
                lang::pick("Вы отписаны", "You're unsubscribed"),
                &if english {
                    format!("Newsletters won't be sent to {email} anymore.")
                } else {
                    format!("Рассылки на {email} больше не придут.")
                },
                Some(Form {
                    action: &resubscribe,
                    button: lang::pick("Вернуть рассылки", "Subscribe again"),
                    quiet: true,
                }),
            ),
        ),
        Unsubscribe::Restored => (
            StatusCode::OK,
            page(
                &view.brand,
                lang::pick("Рассылки вернутся", "Newsletters are back"),
                &if english {
                    format!("News emails will come to {email} again.")
                } else {
                    format!("Письма с новостями снова будут приходить на {email}.")
                },
                None,
            ),
        ),
    }
}

fn rendered(view: &UnsubscribeView, token: Uuid) -> Response {
    let (status, html) = lang::sync_scope(view.locale, || unsubscribe_html(view, token));
    let mut response = (status, Html(html)).into_response();
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
        ),
    );
    response.headers_mut().insert(
        HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

async fn unsubscribe_page(
    State(ctx): State<ModuleContext>,
    Path(token): Path<Uuid>,
) -> Result<Response, WebError> {
    let view = super::unsubscribe_view(&ctx, token).await?;
    Ok(rendered(&view, token))
}

async fn unsubscribe_now(
    State(ctx): State<ModuleContext>,
    Path(token): Path<Uuid>,
) -> Result<Response, WebError> {
    let view = super::unsubscribe(&ctx, token).await?;
    Ok(rendered(&view, token))
}

async fn resubscribe_now(
    State(ctx): State<ModuleContext>,
    Path(token): Path<Uuid>,
) -> Result<Response, WebError> {
    let view = super::resubscribe(&ctx, token).await?;
    Ok(rendered(&view, token))
}
