use super::*;

const YEAR: &str = "public, max-age=31536000, immutable";
const SITE_CSP: &str = "object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
const APP_CSP: &str = "object-src 'none'; base-uri 'none'";
const ADMIN_CSP: &str = "default-src 'self'; script-src 'self'; ";

async fn ask(
    state: &AppState,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn value(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name).map(|value| value.to_str().unwrap())
}

#[tokio::test]
async fn нет_файла_в_assets_ответ_404_без_страницы_и_без_кеша() {
    let (state, dir) = web_state().await;
    std::fs::create_dir_all(dir.join("assets/empty")).unwrap();
    for path in [
        "/assets/Clients-9z8y.js",
        "/assets/Clients-9z8y.js?import",
        "/assets/Clients-9z8y.css",
        "/assets/onest-9z8y.woff2",
        "/assets/Clients-9z8y",
        "/assets/",
        "/assets/index.html",
        "/assets/empty/",
        "/assets/deep/main-1a2b.js",
        "/assets/main-1a2b.js/Clients",
        "/assets/main-1a2b.js/Clients.js",
        "/assets/../index.html",
        "/assets/%2e%2e/index.html",
    ] {
        for method in [Method::GET, Method::HEAD] {
            for accepts in ["identity", "gzip, deflate, br, zstd"] {
                let asked = format!("{method} {path} {accepts}");
                let (status, headers, body) = ask(
                    &state,
                    method.clone(),
                    path,
                    &[("accept-encoding", accepts), ("sec-fetch-dest", "script")],
                )
                .await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{asked}");
                assert_eq!(body, "", "{asked}");
                assert_eq!(value(&headers, header::CONTENT_TYPE), None, "{asked}");
                assert_eq!(
                    value(&headers, header::CACHE_CONTROL),
                    Some("no-store"),
                    "{asked}"
                );
                assert_eq!(
                    value(&headers, header::X_CONTENT_TYPE_OPTIONS),
                    Some("nosniff"),
                    "{asked}"
                );
                assert_eq!(
                    value(&headers, header::X_FRAME_OPTIONS),
                    Some("DENY"),
                    "{asked}"
                );
                assert_eq!(
                    value(&headers, header::CONTENT_SECURITY_POLICY),
                    Some(SITE_CSP),
                    "{asked}"
                );
            }
        }
    }
    let (status, _, _) = fetch(&state, Method::POST, "/assets/Clients-9z8y.js").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn файл_из_assets_хранится_год_и_отдаётся_сжатым() {
    let (state, dir) = web_state().await;
    std::fs::write(dir.join("assets/main-1a2b.js.br"), "brotli").unwrap();
    std::fs::write(dir.join("assets/main-1a2b.js.gz"), "gzip copy").unwrap();
    std::fs::write(dir.join("assets/plain-1a2b.css"), "body{}").unwrap();
    for (path, accepts, encoding, kind, expected) in [
        (
            "/assets/main-1a2b.js",
            "identity",
            None,
            "text/javascript",
            "console.log(1)",
        ),
        (
            "/assets/main-1a2b.js?import",
            "gzip, deflate, br, zstd",
            Some("br"),
            "text/javascript",
            "brotli",
        ),
        (
            "/assets/main-1a2b.js",
            "gzip",
            Some("gzip"),
            "text/javascript",
            "gzip copy",
        ),
        (
            "/assets/plain-1a2b.css",
            "gzip, deflate, br, zstd",
            None,
            "text/css",
            "body{}",
        ),
    ] {
        for method in [Method::GET, Method::HEAD] {
            let asked = format!("{method} {path} {accepts}");
            let (status, headers, body) = ask(
                &state,
                method.clone(),
                path,
                &[("accept-encoding", accepts)],
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{asked}");
            let shown = if method == Method::HEAD { "" } else { expected };
            assert_eq!(body, shown, "{asked}");
            assert_eq!(
                value(&headers, header::CONTENT_LENGTH),
                Some(expected.len().to_string().as_str()),
                "{asked}"
            );
            assert_eq!(
                value(&headers, header::CONTENT_ENCODING),
                encoding,
                "{asked}"
            );
            assert_eq!(value(&headers, header::CONTENT_TYPE), Some(kind), "{asked}");
            assert_eq!(
                value(&headers, header::CACHE_CONTROL),
                Some(YEAR),
                "{asked}"
            );
            assert_eq!(
                value(&headers, header::CONTENT_SECURITY_POLICY),
                Some(SITE_CSP),
                "{asked}"
            );
            assert_eq!(value(&headers, "x-robots-tag"), None, "{asked}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn страницы_без_файла_по_прежнему_получают_index_с_защитой() {
    let (state, dir) = web_state().await;
    for (path, frame, policy) in [
        ("/admin", Some("DENY"), ADMIN_CSP),
        ("/admin/clients/42", Some("DENY"), ADMIN_CSP),
        ("/admin/clients/Clients-9z8y.js", Some("DENY"), ADMIN_CSP),
        ("/admin/landing-preview", Some("SAMEORIGIN"), ADMIN_CSP),
        ("/cabinet", Some("DENY"), SITE_CSP),
        ("/cabinet/support/3", Some("DENY"), SITE_CSP),
        ("/app", None, APP_CSP),
        ("/app/plans", None, APP_CSP),
        ("/pay/5", Some("DENY"), SITE_CSP),
        ("/no-such-page", Some("DENY"), SITE_CSP),
        ("/Clients-9z8y.js", Some("DENY"), SITE_CSP),
        ("/assets", Some("DENY"), SITE_CSP),
        ("/assetsless/Clients-9z8y.js", Some("DENY"), SITE_CSP),
    ] {
        let (status, headers, body) = fetch(&state, Method::GET, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(body.contains("STEALTHNET"), "{path}: {body}");
        assert!(
            value(&headers, header::CONTENT_TYPE).is_some_and(|kind| kind.starts_with("text/html")),
            "{path}: {headers:?}"
        );
        assert_eq!(
            value(&headers, header::CACHE_CONTROL),
            Some("no-cache"),
            "{path}"
        );
        assert_eq!(value(&headers, header::X_FRAME_OPTIONS), frame, "{path}");
        assert_eq!(
            value(&headers, header::X_CONTENT_TYPE_OPTIONS),
            Some("nosniff"),
            "{path}"
        );
        assert_eq!(
            value(&headers, "x-robots-tag"),
            Some("noindex, nofollow"),
            "{path}"
        );
        let csp = value(&headers, header::CONTENT_SECURITY_POLICY).unwrap();
        if policy == ADMIN_CSP {
            assert!(csp.starts_with(policy), "{path}: {csp}");
        } else {
            assert_eq!(csp, policy, "{path}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
