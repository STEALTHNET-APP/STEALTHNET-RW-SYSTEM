use crate::cookies::{SameSite, scoped};
use crate::extract::{bearer, cookie};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::uri::PathAndQuery;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sn_domain::settings::AdminLink;
use sn_services::admin_link::{LIFETIME_SECONDS, accepts};
use sn_services::api_keys::is_api_token;

const PAGE: &str = "admin";
const API: &str = "/api/admin";
const HIDDEN: &str = "~";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Page,
    Api,
}

fn place(path: &str) -> Option<Place> {
    if path.trim_start_matches('/').split('/').next() == Some(PAGE) {
        return Some(Place::Page);
    }
    let rest = path.strip_prefix(API)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(Place::Api)
}

fn hidden_path(path: &str, place: Place) -> String {
    match place {
        Place::Page => {
            let trimmed = path.trim_start_matches('/');
            let lead = &path[..path.len() - trimmed.len()];
            format!("{lead}{HIDDEN}{}", &trimmed[PAGE.len()..])
        }
        Place::Api => format!("/api/{HIDDEN}{}", &path[API.len()..]),
    }
}

fn link_value<'q>(query: Option<&'q str>, name: &str) -> Option<&'q str> {
    query?
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

fn without(query: Option<&str>, name: &str) -> Option<String> {
    let rest: Vec<&str> = query?
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| pair.split_once('=').map_or(*pair, |(key, _)| key) != name)
        .collect();
    (!rest.is_empty()).then(|| rest.join("&"))
}

fn hide(request: &mut Request<Body>, place: Place) {
    let uri = request.uri();
    let path = hidden_path(uri.path(), place);
    let target = match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path,
    };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = PathAndQuery::try_from(target).ok();
    let fallback = match place {
        Place::Page => "/~",
        Place::Api => "/api/~",
    };
    *request.uri_mut() = Uri::from_parts(parts).unwrap_or_else(|_| Uri::from_static(fallback));
}

pub fn link_cookie(state: &AppState, name: &str, value: &str) -> Option<HeaderValue> {
    scoped(state, name, value, "/", LIFETIME_SECONDS, SameSite::Lax)
}

pub fn dropped_cookie(state: &AppState, name: &str) -> Option<HeaderValue> {
    scoped(state, name, "", "/", 0, SameSite::Lax)
}

fn opened(state: &AppState, link: &AdminLink, value: &str, uri: &Uri) -> Response {
    let path = format!("/{}", uri.path().trim_start_matches('/'));
    let target = match without(uri.query(), &link.name) {
        Some(query) => format!("{path}?{query}"),
        None => path,
    };
    let location =
        HeaderValue::from_str(&target).unwrap_or_else(|_| HeaderValue::from_static("/admin"));
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(header::LOCATION, location);
    if let Some(cookie) = link_cookie(state, &link.name, value) {
        headers.append(header::SET_COOKIE, cookie);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn keyed(state: &AppState, headers: &HeaderMap) -> bool {
    match bearer(headers) {
        Some(token) if is_api_token(&token) => {
            state.services.api_keys().principal(&token).await.is_ok()
        }
        _ => false,
    }
}

pub async fn gate(
    State(state): State<AppState>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    let Some(link) = state.services.settings().admin_link.clone() else {
        return next.run(request).await;
    };
    let Some(place) = place(request.uri().path()) else {
        return next.run(request).await;
    };
    let reading = matches!(*request.method(), Method::GET | Method::HEAD);
    if place == Place::Page
        && reading
        && let Some(value) = link_value(request.uri().query(), &link.name)
        && accepts(&link, value)
    {
        return opened(&state, &link, value, request.uri());
    }
    if let Some(value) = cookie(request.headers(), &link.name).filter(|v| accepts(&link, v)) {
        let mut response = next.run(request).await;
        if place == Place::Page
            && reading
            && let Some(cookie) = link_cookie(&state, &link.name, &value)
        {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
        return response;
    }
    if place == Place::Api && keyed(&state, request.headers()).await {
        return next.run(request).await;
    }
    hide(&mut request, place);
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn закрываются_страницы_и_api_админки() {
        for path in [
            "/admin",
            "/admin/",
            "/admin/clients/5",
            "//admin/settings",
            "/admin/landing-preview",
        ] {
            assert_eq!(place(path), Some(Place::Page), "{path}");
        }
        for path in [
            "/api/admin",
            "/api/admin/",
            "/api/admin/me",
            "/api/admin/m/x",
        ] {
            assert_eq!(place(path), Some(Place::Api), "{path}");
        }
        for path in [
            "/",
            "/adminka",
            "/administrator",
            "/cabinet",
            "/api/adminx",
            "/api/client/me",
            "/api/public/site",
            "/assets/admin.js",
        ] {
            assert_eq!(place(path), None, "{path}");
        }
    }

    #[test]
    fn закрытый_адрес_становится_несуществующим() {
        assert_eq!(hidden_path("/admin", Place::Page), "/~");
        assert_eq!(hidden_path("/admin/", Place::Page), "/~/");
        assert_eq!(hidden_path("/admin/clients/5", Place::Page), "/~/clients/5");
        assert_eq!(hidden_path("//admin/x", Place::Page), "//~/x");
        assert_eq!(hidden_path("/api/admin", Place::Api), "/api/~");
        assert_eq!(hidden_path("/api/admin/me", Place::Api), "/api/~/me");
    }

    #[test]
    fn из_адреса_ссылки_убирается_только_её_параметр() {
        assert_eq!(link_value(Some("a=1&key=v&b=2"), "key"), Some("v"));
        assert_eq!(link_value(Some("a=1"), "key"), None);
        assert_eq!(link_value(Some("keyx=v"), "key"), None);
        assert_eq!(link_value(None, "key"), None);
        assert_eq!(without(Some("key=v"), "key"), None);
        assert_eq!(
            without(Some("a=1&key=v&b=2"), "key"),
            Some("a=1&b=2".to_string())
        );
        assert_eq!(without(Some("key=v&&a"), "key"), Some("a".to_string()));
        assert_eq!(without(None, "key"), None);
    }
}
