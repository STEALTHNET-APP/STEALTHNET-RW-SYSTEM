use crate::cookies::readable;
use crate::extract::{client_ip, cookie};
use crate::own_site_cards::with_cards;
use crate::routes::module_pages::SANDBOX;
use crate::state::AppState;
use crate::web::{UNSEARCHABLE, preview_bot, robots_header};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use sha2::{Digest, Sha256};
use sn_domain::module::ModuleId;
use sn_domain::own_site::{self, Found, INDEX};
use sn_domain::site_template::font_file;
use sn_modules::catalog::referral::clean_code;
use sn_modules::catalog::start_param::Utm;
use sn_modules::catalog::utm::visit::record_visit;
use sn_modules::catalog::web::ClientAddr;
use sn_services::own_site::{SiteFile, SiteFiles};
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, LazyLock};

pub const REF_COOKIE: &str = "sn_ref";
pub const UTM_COOKIE: &str = "sn_utm";
pub const SEEN_COOKIE: &str = "sn_utm_seen";
const NOT_FOUND_PAGE: &str = "404.html";
const KEEP_SECONDS: i64 = 30 * 24 * 3600;
const REVALIDATE: &str = "no-cache";
const REFERRER: &str = "strict-origin-when-cross-origin";
const ENTRY_MARK: &str = "-tg";
const TELEGRAM_ENTRY: &str = "<script>(function(){var h=location.hash;if(/[#&?]tgWebAppData=/.test(h))location.replace('/app'+location.search+h)})()</script>";
const EDIT_ENTRY: &str = include_str!("own_site_edit.js");
const EDIT_QUERY: &str = "edit=1";
const ETAG_LEN: usize = 24;
const EDIT_ETAG: &str = "-edit";
static SCRIPTS: LazyLock<String> = LazyLock::new(|| {
    let entry = TELEGRAM_ENTRY
        .trim_start_matches("<script>")
        .trim_end_matches("</script>");
    [entry, EDIT_ENTRY]
        .map(|text| {
            let digest = Sha256::digest(text.as_bytes());
            format!(
                "'sha256-{}'",
                base64::engine::general_purpose::STANDARD.encode(digest)
            )
        })
        .join(" ")
});
const FONT_CACHE: &str = "public, max-age=31536000, immutable";
const ONEST: [(&str, &[u8]); 3] = [
    (
        "onest-latin.woff2",
        include_bytes!("own_site_fonts/onest-latin.woff2"),
    ),
    (
        "onest-latin-ext.woff2",
        include_bytes!("own_site_fonts/onest-latin-ext.woff2"),
    ),
    (
        "onest-cyrillic.woff2",
        include_bytes!("own_site_fonts/onest-cyrillic.woff2"),
    ),
];
const ROBOT_WORDS: [&str; 5] = ["bot", "crawl", "spider", "preview", "headless"];
pub const PREVIEW_PREFIX: &str = "/api/public/own-site/";
const PREVIEW_GONE: &str =
    "Предпросмотр устарел: архив заменён или удалён. Обновите страницу настроек";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/public/own-site/{version}", get(preview))
        .route("/api/public/own-site/{version}/", get(preview))
        .route("/api/public/own-site/{version}/{*rest}", get(preview))
        .route("/api/public/own-site-font/{file}", get(font))
}

async fn font(
    State(state): State<AppState>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> Response {
    let found = match ONEST.iter().find(|(name, _)| *name == file) {
        Some((_, bytes)) => Bytes::from_static(bytes),
        None => {
            let Some(tag) = font_file(&file) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            match state.services.own_site().font_file(tag).await {
                Ok(Some(bytes)) => Bytes::from(bytes),
                Ok(None) => return StatusCode::NOT_FOUND.into_response(),
                Err(err) => return crate::error::ApiError::from(err).into_response(),
            }
        }
    };
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, FONT_CACHE),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'"),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
        found,
    )
        .into_response()
}

async fn preview(State(state): State<AppState>, uri: Uri, asked: HeaderMap) -> Response {
    let rest = uri.path().strip_prefix(PREVIEW_PREFIX).unwrap_or_default();
    let (version, path) = match rest.split_once('/') {
        Some((version, path)) => (version, format!("/{path}")),
        None => {
            return in_preview(slash(&format!("{PREVIEW_PREFIX}{rest}/"), uri.query()));
        }
    };
    let files = match state.services.own_site().files().await {
        Ok(Some(files)) if files.version == version => files,
        Ok(_) => return gone(),
        Err(err) => {
            tracing::warn!(error = %err, "файлы своего сайта для предпросмотра не загрузились");
            return gone();
        }
    };
    let Some(decoded) = own_site::decode_path(&path) else {
        return in_preview(StatusCode::NOT_FOUND.into_response());
    };
    let policy = policy_of(&files, &asked);
    let editing = files.template.is_some()
        && uri
            .query()
            .is_some_and(|query| query.split('&').any(|part| part == EDIT_QUERY));
    let response = match own_site::lookup(&decoded, |key| files.has(key)) {
        Some(Found::Slash(target)) => {
            slash(&format!("{PREVIEW_PREFIX}{version}{target}"), uri.query())
        }
        Some(Found::File(key)) => match files.get(&key) {
            Some(file) if editing && own_site::is_page(&file.content_type) => {
                deliver(&state, &asked, &with_editor(&file), StatusCode::OK, false)
            }
            Some(file) => {
                let file = with_cards(&state, &files, file).await;
                deliver(&state, &asked, &file, StatusCode::OK, false)
            }
            None => StatusCode::NOT_FOUND.into_response(),
        },
        None => match files.get(NOT_FOUND_PAGE) {
            Some(page) => {
                let page = with_cards(&state, &files, page).await;
                deliver(&state, &asked, &page, StatusCode::NOT_FOUND, false)
            }
            None => StatusCode::NOT_FOUND.into_response(),
        },
    };
    let mut response = in_preview(response);
    restrict(&mut response, policy);
    response
}

pub(crate) fn source_host(asked: &HeaderMap) -> Option<&str> {
    asked
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .filter(|host| {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        })
}

fn policy_of(files: &SiteFiles, asked: &HeaderMap) -> Option<HeaderValue> {
    files.template.as_ref()?;
    let own = match source_host(asked) {
        Some(host) => format!("'self' https://{host} http://{host}"),
        None => "'self'".to_string(),
    };
    let scripts = SCRIPTS.as_str();
    HeaderValue::from_str(&format!(
        "default-src 'none'; script-src {scripts}; style-src {own} 'unsafe-inline'; \
         img-src {own} data:; font-src {own} data:; media-src {own} data:; \
         manifest-src {own}; form-action {own}; base-uri 'none'; {SANDBOX}"
    ))
    .ok()
}

fn restrict(response: &mut Response, policy: Option<HeaderValue>) {
    if let Some(policy) = policy {
        response
            .headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, policy);
    }
}

fn with_editor(file: &SiteFile) -> SiteFile {
    let mut bytes = file.draft.as_ref().unwrap_or(&file.bytes).to_vec();
    bytes.extend_from_slice(b"\n<script>");
    bytes.extend_from_slice(EDIT_ENTRY.as_bytes());
    bytes.extend_from_slice(b"</script>");
    SiteFile {
        content_type: file.content_type.clone(),
        bytes: Bytes::from(bytes),
        etag: format!("{}{EDIT_ETAG}\"", file.etag.trim_end_matches('"')),
        draft: None,
        cards: false,
    }
}

pub(crate) fn etag_of(bytes: &[u8]) -> String {
    let digest = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(bytes));
    format!("\"{}\"", &digest[..ETAG_LEN])
}

fn gone() -> Response {
    in_preview(
        (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            PREVIEW_GONE,
        )
            .into_response(),
    )
}

fn in_preview(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOX),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    robots_header(headers, UNSEARCHABLE);
    response
}

pub struct Ask<'r> {
    pub uri: &'r Uri,
    pub headers: &'r HeaderMap,
    pub peer: Option<IpAddr>,
    pub page: bool,
    pub opens_app: bool,
}

pub async fn respond(state: &AppState, dir: &Path, ask: Ask<'_>) -> Option<Response> {
    let ops = state.services.own_site();
    if !ops.showing() {
        return None;
    }
    let decoded = own_site::decode_path(ask.uri.path())?;
    let files = match ops.files().await {
        Ok(Some(files)) => files,
        Ok(None) => return None,
        Err(err) => {
            tracing::warn!(error = %err, "файлы своего сайта не загрузились, главная работает как без него");
            return None;
        }
    };
    let policy = policy_of(&files, ask.headers);
    let mut response = match own_site::lookup(&decoded, |key| files.has(key)) {
        Some(Found::Slash(target)) => Some(slash(&target, ask.uri.query())),
        Some(Found::File(key)) => {
            if !ask.page && panel_has(dir, &key).await {
                return None;
            }
            let file = with_cards(state, &files, files.get(&key)?).await;
            let entry = ask.opens_app && key == INDEX;
            let mut response = deliver(state, ask.headers, &file, StatusCode::OK, entry);
            if own_site::is_page(&file.content_type) {
                remember_visit(state, &ask, response.headers_mut()).await;
            }
            Some(response)
        }
        None => missing(state, dir, &ask, &decoded, &files).await,
    }?;
    restrict(&mut response, policy);
    Some(response)
}

async fn missing(
    state: &AppState,
    dir: &Path,
    ask: &Ask<'_>,
    decoded: &str,
    files: &Arc<SiteFiles>,
) -> Option<Response> {
    if own_site::panel_owned(decoded) {
        return None;
    }
    if !ask.page
        && let Some(key) = own_site::key(decoded)
        && panel_has(dir, &key).await
    {
        return None;
    }
    let page = with_cards(state, files, files.get(NOT_FOUND_PAGE)?).await;
    Some(deliver(
        state,
        ask.headers,
        &page,
        StatusCode::NOT_FOUND,
        false,
    ))
}

async fn panel_has(dir: &Path, key: &str) -> bool {
    tokio::fs::metadata(dir.join(key))
        .await
        .is_ok_and(|meta| meta.is_file())
}

fn slash(target: &str, query: Option<&str>) -> Response {
    let location = match query.filter(|q| !q.is_empty()) {
        Some(query) => format!("{target}?{query}"),
        None => target.to_string(),
    };
    let mut response = StatusCode::MOVED_PERMANENTLY.into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(REVALIDATE));
    response
}

fn with_entry(html: &[u8]) -> Option<Vec<u8>> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].windows(5).position(|w| w == b"<head") {
        let at = from + found;
        if matches!(
            lower.get(at + 5),
            Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')
        ) {
            let close = at + lower[at..].iter().position(|b| *b == b'>')?;
            let mut out = Vec::with_capacity(html.len() + TELEGRAM_ENTRY.len());
            out.extend_from_slice(&html[..=close]);
            out.extend_from_slice(TELEGRAM_ENTRY.as_bytes());
            out.extend_from_slice(&html[close + 1..]);
            return Some(out);
        }
        from = at + 5;
    }
    None
}

fn matches_tag(list: &str, etag: &str) -> bool {
    list.split(',')
        .map(str::trim)
        .any(|tag| tag == "*" || tag.trim_start_matches("W/") == etag)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Span {
    Whole,
    Part(u64, u64),
    Outside,
}

fn span(headers: &HeaderMap, len: u64, etag: &str) -> Span {
    let Some(raw) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) else {
        return Span::Whole;
    };
    if let Some(condition) = headers.get(header::IF_RANGE)
        && condition.to_str().ok() != Some(etag)
    {
        return Span::Whole;
    }
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return Span::Whole;
    };
    if spec.contains(',') {
        return Span::Whole;
    }
    let Some((start, end)) = spec.trim().split_once('-') else {
        return Span::Whole;
    };
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() {
        let Ok(suffix) = end.parse::<u64>() else {
            return Span::Whole;
        };
        if suffix == 0 || len == 0 {
            return Span::Outside;
        }
        return Span::Part(len.saturating_sub(suffix), len - 1);
    }
    let Ok(first) = start.parse::<u64>() else {
        return Span::Whole;
    };
    let last = if end.is_empty() {
        len.saturating_sub(1)
    } else {
        match end.parse::<u64>() {
            Ok(last) => last.min(len.saturating_sub(1)),
            Err(_) => return Span::Whole,
        }
    };
    if first >= len || first > last {
        return Span::Outside;
    }
    Span::Part(first, last)
}

fn deliver(
    state: &AppState,
    asked: &HeaderMap,
    file: &SiteFile,
    status: StatusCode,
    entry: bool,
) -> Response {
    let injected = entry.then(|| with_entry(&file.bytes)).flatten();
    let etag = match injected {
        Some(_) => format!("{}{ENTRY_MARK}\"", file.etag.trim_end_matches('"')),
        None => file.etag.clone(),
    };
    let body = match injected {
        Some(bytes) => Bytes::from(bytes),
        None => file.bytes.clone(),
    };
    let len = body.len() as u64;
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&file.content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(REVALIDATE));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOX),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static(REFERRER));
    if !state.services.settings().site.indexing {
        robots_header(&mut headers, UNSEARCHABLE);
    }
    if status == StatusCode::OK
        && asked
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|list| matches_tag(list, &etag))
    {
        headers.remove(header::CONTENT_TYPE);
        return (StatusCode::NOT_MODIFIED, headers).into_response();
    }
    if status != StatusCode::OK {
        return (status, headers, body).into_response();
    }
    match span(asked, len, &etag) {
        Span::Whole => (status, headers, body).into_response(),
        Span::Part(first, last) => {
            if let Ok(value) = HeaderValue::from_str(&format!("bytes {first}-{last}/{len}")) {
                headers.insert(header::CONTENT_RANGE, value);
            }
            let part = body.slice(first as usize..=last as usize);
            (StatusCode::PARTIAL_CONTENT, headers, part).into_response()
        }
        Span::Outside => {
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{len}")) {
                headers.insert(header::CONTENT_RANGE, value);
            }
            headers.remove(header::CONTENT_TYPE);
            (StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response()
        }
    }
}

fn robot(headers: &HeaderMap) -> bool {
    let purpose = ["purpose", "sec-purpose"].iter().any(|name| {
        headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("prefetch"))
    });
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let lower = agent.to_ascii_lowercase();
    purpose
        || agent.is_empty()
        || preview_bot(agent).is_some()
        || ROBOT_WORDS.iter().any(|word| lower.contains(word))
}

fn tags(utm: &Utm) -> String {
    [
        ("utm_source", &utm.source),
        ("utm_medium", &utm.medium),
        ("utm_campaign", &utm.campaign),
        ("utm_content", &utm.content),
        ("utm_term", &utm.term),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.as_ref().map(|value| format!("{name}={value}")))
    .collect::<Vec<_>>()
    .join("&")
}

fn arrival(uri: &Uri) -> (Option<String>, Option<Utm>) {
    let Ok(Query(pairs)) = Query::<Vec<(String, String)>>::try_from_uri(uri) else {
        return (None, None);
    };
    let pick = |name: &str| {
        pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let code = pick("ref").and_then(clean_code);
    let utm = Utm::from_parts(
        pick("utm_source"),
        pick("utm_medium"),
        pick("utm_campaign"),
        pick("utm_content"),
        pick("utm_term"),
    );
    (code, utm)
}

async fn remember_visit(state: &AppState, ask: &Ask<'_>, headers: &mut HeaderMap) {
    let (code, utm) = arrival(ask.uri);
    let asked = ask.headers;
    let mut cookies = Vec::new();
    if let Some(code) = code
        && cookie(asked, REF_COOKIE).is_none()
    {
        cookies.push(readable(state, REF_COOKIE, &code, Some(KEEP_SECONDS)));
    }
    if let Some(utm) = utm {
        if cookie(asked, UTM_COOKIE).is_none() {
            cookies.push(readable(state, UTM_COOKIE, &tags(&utm), Some(KEEP_SECONDS)));
        }
        if cookie(asked, SEEN_COOKIE).is_none()
            && !robot(asked)
            && state.services.modules().is_enabled(ModuleId::Utm)
        {
            let ctx = state.services.module_context();
            let address = ClientAddr(client_ip(
                ask.peer,
                ask.headers,
                &state.config.trusted_proxies,
            ));
            if let Err(err) = record_visit(&ctx, address, &utm).await {
                tracing::warn!(error = %err.message, "переход по UTM-метке на свой сайт не записан");
            }
            cookies.push(readable(state, SEEN_COOKIE, "1", None));
        }
    }
    for value in cookies.into_iter().flatten() {
        headers.append(header::SET_COOKIE, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranged(range: &str, if_range: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, HeaderValue::from_str(range).unwrap());
        if let Some(value) = if_range {
            headers.insert(header::IF_RANGE, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn диапазон_байтов_для_видео_и_докачки() {
        let tag = "\"abc\"";
        assert_eq!(span(&HeaderMap::new(), 10, tag), Span::Whole);
        assert_eq!(span(&ranged("bytes=0-3", None), 10, tag), Span::Part(0, 3));
        assert_eq!(span(&ranged("bytes=4-", None), 10, tag), Span::Part(4, 9));
        assert_eq!(span(&ranged("bytes=-3", None), 10, tag), Span::Part(7, 9));
        assert_eq!(span(&ranged("bytes=-30", None), 10, tag), Span::Part(0, 9));
        assert_eq!(
            span(&ranged("bytes=5-100", None), 10, tag),
            Span::Part(5, 9)
        );
        assert_eq!(span(&ranged("bytes=10-", None), 10, tag), Span::Outside);
        assert_eq!(span(&ranged("bytes=5-2", None), 10, tag), Span::Outside);
        assert_eq!(span(&ranged("bytes=-0", None), 10, tag), Span::Outside);
        assert_eq!(span(&ranged("bytes=0-1,4-5", None), 10, tag), Span::Whole);
        assert_eq!(span(&ranged("items=0-1", None), 10, tag), Span::Whole);
        assert_eq!(span(&ranged("bytes=x-1", None), 10, tag), Span::Whole);
        assert_eq!(
            span(&ranged("bytes=0-3", Some(tag)), 10, tag),
            Span::Part(0, 3)
        );
        assert_eq!(
            span(&ranged("bytes=0-3", Some("\"old\"")), 10, tag),
            Span::Whole
        );
    }

    #[test]
    fn скрипт_перехода_в_приложение_встаёт_сразу_после_head() {
        let html = b"<!doctype html><html><HEAD lang=\"ru\"><title>x</title></head><body><header>h</header></body></html>";
        let out = String::from_utf8(with_entry(html).unwrap()).unwrap();
        assert!(
            out.starts_with(&format!(
                "<!doctype html><html><HEAD lang=\"ru\">{TELEGRAM_ENTRY}<title>"
            )),
            "{out}"
        );
        assert_eq!(out.matches(TELEGRAM_ENTRY).count(), 1);
        assert!(with_entry(b"<html><header>x</header></html>").is_none());
        assert!(with_entry(b"<p>no head</p>").is_none());
    }

    #[test]
    fn совпадение_etag_с_учётом_слабых_и_списков() {
        assert!(matches_tag("\"a\"", "\"a\""));
        assert!(matches_tag("W/\"a\"", "\"a\""));
        assert!(matches_tag("\"b\", \"a\"", "\"a\""));
        assert!(matches_tag("*", "\"a\""));
        assert!(!matches_tag("\"b\"", "\"a\""));
    }

    #[test]
    fn метки_в_куке_только_из_разрешённых_знаков() {
        let utm = Utm::from_parts(
            Some("vk"),
            None,
            Some("winter_sale"),
            Some("bad value"),
            None,
        )
        .unwrap();
        assert_eq!(tags(&utm), "utm_source=vk&utm_campaign=winter_sale");
    }

    #[test]
    fn роботы_и_предзагрузка_не_считаются_переходом() {
        let with = |name: &'static str, value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(name, HeaderValue::from_static(value));
            headers
        };
        assert!(robot(&HeaderMap::new()));
        assert!(robot(&with("user-agent", "TelegramBot (like TwitterBot)")));
        assert!(robot(&with(
            "user-agent",
            "Mozilla/5.0 (compatible; Googlebot/2.1)"
        )));
        assert!(robot(&with(
            "user-agent",
            "Mozilla/5.0 (compatible; YandexBot/3.0)"
        )));
        assert!(!robot(&with(
            "user-agent",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) Safari/604.1"
        )));
        let mut prefetch = with("user-agent", "Mozilla/5.0 Chrome/131");
        prefetch.insert(
            "sec-purpose",
            HeaderValue::from_static("prefetch;prerender"),
        );
        assert!(robot(&prefetch));
    }
}
