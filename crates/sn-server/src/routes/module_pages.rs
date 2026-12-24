use crate::own_site::source_host;
use crate::state::AppState;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use sn_services::ext_modules::proxy::{self, BODY_MAX};

pub(crate) const SANDBOX: &str = "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals; frame-ancestors 'self'";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/m/{id}/{cap}", any(bare))
        .route("/m/{id}/{cap}/", any(root))
        .route("/m/{id}/{cap}/{*rest}", any(page))
}

fn panel_addresses(headers: &HeaderMap, public_url: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(host) = source_host(headers) {
        found.push(format!("https://{host}"));
        found.push(format!("http://{host}"));
    }
    let public = public_url
        .and_then(|url| url.parse::<Uri>().ok())
        .and_then(|url| {
            let (scheme, host) = (url.scheme_str()?, url.host()?);
            Some(match url.port_u16() {
                Some(port) => format!("{scheme}://{host}:{port}"),
                None => format!("{scheme}://{host}"),
            })
        });
    if let Some(public) = public.filter(|address| !found.contains(address)) {
        found.push(public);
    }
    found
}

fn reachable(policy: &str, addresses: &[String]) -> String {
    policy
        .split(',')
        .map(|part| {
            part.split(';')
                .map(|directive| widened(directive, addresses))
                .collect::<Vec<_>>()
                .join(";")
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn widened(directive: &str, addresses: &[String]) -> String {
    let mut words = directive.split_ascii_whitespace();
    let fetches = words.next().is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        name == "form-action" || name.ends_with("-src") || name.ends_with("-src-elem")
    });
    let sources: Vec<&str> = words.collect();
    if !fetches || !sources.iter().any(|s| s.eq_ignore_ascii_case("'self'")) {
        return directive.to_string();
    }
    let mut out = directive.trim_end().to_string();
    for address in addresses {
        if !sources.iter().any(|s| s.eq_ignore_ascii_case(address)) {
            out.push(' ');
            out.push_str(address);
        }
    }
    out
}

fn guarded(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, SANDBOX),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
    ] {
        headers.append(name, HeaderValue::from_static(value));
    }
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    crate::web::robots_header(headers, crate::web::UNSEARCHABLE);
    response
}

fn text(status: StatusCode, message: &str) -> Response {
    guarded(
        (
            status,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            message.to_string(),
        )
            .into_response(),
    )
}

fn denied() -> Response {
    text(
        StatusCode::FORBIDDEN,
        "Ссылка на страницу модуля устарела или у вас нет к ней доступа. Откройте страницу из админки заново",
    )
}

async fn bare(Path((id, cap)): Path<(String, String)>, uri: Uri) -> Response {
    let target = match uri.query() {
        Some(query) => format!("{}{id}/{cap}/?{query}", proxy::PREFIX),
        None => format!("{}{id}/{cap}/", proxy::PREFIX),
    };
    match HeaderValue::from_str(&target) {
        Ok(location) => guarded(
            (
                StatusCode::PERMANENT_REDIRECT,
                [(header::LOCATION, location)],
            )
                .into_response(),
        ),
        Err(_) => denied(),
    }
}

struct Incoming {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
}

async fn root(
    State(state): State<AppState>,
    Path((id, cap)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let incoming = Incoming {
        method,
        uri,
        headers,
        body,
    };
    serve(state, id, cap, incoming).await
}

async fn page(
    State(state): State<AppState>,
    Path((id, cap, _)): Path<(String, String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let incoming = Incoming {
        method,
        uri,
        headers,
        body,
    };
    serve(state, id, cap, incoming).await
}

fn raw_rest(uri: &Uri, id: &str, cap: &str) -> String {
    let prefix = format!("{}{id}/{cap}", proxy::PREFIX);
    uri.path().strip_prefix(&prefix).unwrap_or("/").to_string()
}

async fn serve(state: AppState, id: String, cap: String, incoming: Incoming) -> Response {
    let Incoming {
        method,
        uri,
        headers,
        body,
    } = incoming;
    if !matches!(
        method,
        Method::GET
            | Method::HEAD
            | Method::POST
            | Method::PUT
            | Method::PATCH
            | Method::DELETE
            | Method::OPTIONS
    ) {
        return text(
            StatusCode::METHOD_NOT_ALLOWED,
            "Такой запрос странице модуля не нужен",
        );
    }
    let modules = state.services.ext_modules();
    let entry = match modules.page_access(&id, &cap).await {
        Ok(Some(entry)) => entry,
        Ok(None) => return denied(),
        Err(err) => {
            tracing::warn!(module = id.as_str(), error = %err, "страница модуля не открылась");
            return text(
                StatusCode::SERVICE_UNAVAILABLE,
                "Страница модуля сейчас недоступна. Попробуйте через минуту",
            );
        }
    };
    let rest = raw_rest(&uri, &id, &cap);
    if !proxy::within(entry.only.as_deref(), &rest) {
        return denied();
    }
    if method == Method::OPTIONS {
        let mut response = guarded(StatusCode::NO_CONTENT.into_response());
        let out = response.headers_mut();
        out.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD, POST, PUT, PATCH, DELETE"),
        );
        out.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("authorization, content-type, accept, accept-language"),
        );
        out.insert(
            header::ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static("600"),
        );
        return response;
    }
    let body = match axum::body::to_bytes(body, BODY_MAX).await {
        Ok(body) => body,
        Err(_) => {
            return text(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Запрос к странице модуля больше 10 МБ",
            );
        }
    };
    let forwarded: Vec<(String, String)> = headers
        .iter()
        .filter(|(name, _)| proxy::request_header(name.as_str()))
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|v| (name.as_str().to_string(), v.to_string()))
        })
        .collect();
    let public_url = state.services.settings().public_url.clone();
    let addresses = panel_addresses(&headers, public_url.as_deref());
    let result = proxy::forward(
        &entry,
        proxy::Outgoing {
            method: method.as_str(),
            rest: &rest,
            query: uri.query(),
            headers: &forwarded,
            body,
        },
        state.services.now(),
        public_url.as_deref(),
    )
    .await;
    let forwarded = match result {
        Ok(forwarded) => forwarded,
        Err(err) => return text(StatusCode::BAD_GATEWAY, err.text()),
    };
    let status = StatusCode::from_u16(forwarded.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut response = Response::new(Body::from_stream(forwarded.body));
    *response.status_mut() = status;
    let out = response.headers_mut();
    for (name, value) in forwarded.headers {
        let value = if name.eq_ignore_ascii_case("content-security-policy") {
            reachable(&value, &addresses)
        } else {
            value
        };
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            out.append(name, value);
        }
    }
    guarded(response)
}

#[cfg(test)]
mod tests {
    use super::{panel_addresses, raw_rest, reachable};
    use axum::http::{HeaderMap, HeaderValue, Uri, header};

    fn addresses() -> Vec<String> {
        vec!["https://example.com".into(), "http://example.com".into()]
    }

    #[test]
    fn путь_страницы_берётся_как_есть() {
        let uri: Uri = "/m/nodes/abc.def/api/installs/7?x=1".parse().unwrap();
        assert_eq!(raw_rest(&uri, "nodes", "abc.def"), "/api/installs/7");
        let uri: Uri = "/m/nodes/abc.def/".parse().unwrap();
        assert_eq!(raw_rest(&uri, "nodes", "abc.def"), "/");
        let uri: Uri = "/m/nodes/abc.def/a%2Fb".parse().unwrap();
        assert_eq!(raw_rest(&uri, "nodes", "abc.def"), "/a%2Fb");
    }

    #[test]
    fn к_своему_адресу_в_политике_модуля_добавлен_адрес_панели() {
        let module = "default-src 'none'; script-src 'self'; img-src 'self' data:; connect-src 'self'; \
                      base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
        assert_eq!(
            reachable(module, &addresses()),
            "default-src 'none'; script-src 'self' https://example.com http://example.com; \
             img-src 'self' data: https://example.com http://example.com; \
             connect-src 'self' https://example.com http://example.com; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
        );
    }

    #[test]
    fn политика_без_своего_адреса_не_расширяется() {
        for policy in [
            "",
            "default-src 'none'; connect-src https://api.example.com",
            "frame-ancestors 'self'; base-uri 'self'",
            "sandbox allow-scripts",
        ] {
            assert_eq!(reachable(policy, &addresses()), policy);
        }
        assert_eq!(
            reachable(
                "connect-src 'self' https://example.com, default-src 'self'",
                &addresses()
            ),
            "connect-src 'self' https://example.com http://example.com, \
             default-src 'self' https://example.com http://example.com"
        );
    }

    #[test]
    fn адрес_панели_берётся_из_запроса_и_из_настроек() {
        let mut headers = HeaderMap::new();
        assert!(panel_addresses(&headers, None).is_empty());
        headers.insert(header::HOST, HeaderValue::from_static("example.com"));
        assert_eq!(
            panel_addresses(&headers, Some("https://example.com/")),
            addresses()
        );
        assert_eq!(
            panel_addresses(&headers, Some("https://panel.example.com:8443/x"))[2],
            "https://panel.example.com:8443"
        );
        headers.insert(
            header::HOST,
            HeaderValue::from_static("a.com; script-src *"),
        );
        assert!(panel_addresses(&headers, Some("не адрес")).is_empty());
    }
}
