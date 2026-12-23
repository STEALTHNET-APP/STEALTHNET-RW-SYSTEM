use super::*;
use axum::extract::ConnectInfo;
use sn_modules::catalog::utm::UtmModule;
use std::io::Write;
use std::net::SocketAddr;
use zip::write::SimpleFileOptions;

const VIEW: &str = "/api/admin/settings/own-site";
const ARCHIVE: &str = "/api/admin/settings/own-site/archive";
const PANEL_INDEX: &str = "<!doctype html><html><head><title>STEALTHNET</title></head><body><div id=\"root\"></div></body></html>";
const OWN_INDEX: &str =
    "<!doctype html><html><head><title>Свой</title></head><body>own main</body></html>";
const BROWSER: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_1) AppleWebKit/605.1.15 Safari/605.1.15";

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut out);
        let options = SimpleFileOptions::default();
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }
    out.into_inner()
}

fn site_zip(main: &str) -> Vec<u8> {
    zip_of(&[
        ("site/index.html", main.as_bytes()),
        ("site/prices.html", b"<p>prices</p>"),
        ("site/blog/index.html", b"<p>blog</p>"),
        ("site/css/site.css", b"body{color:red}"),
        ("site/media/clip.mp4", b"0123456789"),
        ("site/assets/main-1a2b.js", b"own bundle"),
        ("site/assets/own-9z.js", b"own script"),
        ("site/404.html", b"<p>own missing</p>"),
        ("site/cabinet/index.html", b"<p>fake cabinet</p>"),
        ("site/api/public/site", b"{\"fake\":true}"),
        ("site/.env", b"SECRET=1"),
        ("__MACOSX/site/._index.html", b"junk"),
    ])
}

async fn own_http() -> Option<Http> {
    let db = test_store().await?;
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(vec![Arc::new(UtmModule)]).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env: EnvFallbacks::default(),
    });
    services.reload().await.unwrap();
    Some(Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna: Arc::new(FakeRemnawave::new()),
    })
}

fn web(h: &Http) -> AppState {
    let dir = std::env::temp_dir().join(format!("sn-web-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("index.html"), PANEL_INDEX).unwrap();
    std::fs::write(dir.join("assets/main-1a2b.js"), "console.log(1)").unwrap();
    AppState {
        config: Arc::new(ServerConfig {
            web_dir: Some(dir),
            ..ServerConfig::default()
        }),
        services: h.state.services.clone(),
        shutdown: Default::default(),
        static_landing: Default::default(),
    }
}

async fn upload(h: &Http, token: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("{ARCHIVE}?name=%D1%81%D0%B0%D0%B9%D1%82.zip"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/zip")
        .body(Body::from(bytes))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn open(
    state: &AppState,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request.extensions_mut().insert(ConnectInfo(SocketAddr::new(
        "203.0.113.7".parse().unwrap(),
        50_000,
    )));
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

async fn text(state: &AppState, path: &str) -> (StatusCode, HeaderMap, String) {
    let (status, headers, body) = open(state, Method::GET, path, &[]).await;
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

async fn module(h: &Http, owner: &str, id: &str, enabled: bool) {
    let (status, body) = h
        .write(
            Method::PATCH,
            &format!("/api/admin/modules/{id}"),
            owner,
            json!({ "enabled": enabled }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn switch(h: &Http, owner: &str, enabled: bool) -> (StatusCode, Value) {
    h.write(Method::PATCH, VIEW, owner, json!({ "enabled": enabled }))
        .await
}

fn cookies(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

async fn journal(h: &Http) -> Vec<String> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT details->>'action' FROM audit_log WHERE action = 'settings.own_site' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn без_своего_сайта_главная_работает_как_раньше() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let (status, view) = h.get(VIEW, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["enabled"], false);
    assert_eq!(view["showing"], false);
    assert_eq!(view["archive"], Value::Null);
    assert_eq!(view["limits"]["files"], 1000);
    let (status, headers, body) = text(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("STEALTHNET"), "{body}");
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    module(&h, &owner, "landing", false).await;
    let (status, headers, _) = text(&state, "/?ref=ABC123").await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(headers[header::LOCATION], "/cabinet?ref=ABC123");
    let (status, view) = upload(&h, &owner, site_zip(OWN_INDEX)).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["enabled"], false);
    assert_eq!(view["showing"], false);
    let (status, headers, _) = text(&state, "/").await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(headers[header::LOCATION], "/cabinet");
    let (status, view) = switch(&h, &owner, true).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["showing"], true);
    module(&h, &owner, "landing", true).await;
    let (_, view) = h.get(VIEW, &owner).await;
    assert_eq!(view["enabled"], true);
    assert_eq!(view["showing"], false);
    assert_eq!(view["landing_enabled"], true);
    let (status, headers, body) = text(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("STEALTHNET") && !body.contains("own main"),
        "{body}"
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    let (_, _, body) = text(&state, "/prices").await;
    assert!(!body.contains("prices"), "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn свой_сайт_на_главной_не_перекрывает_панель() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let (status, view) = upload(&h, &owner, site_zip(OWN_INDEX)).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let archive = &view["archive"];
    assert_eq!(archive["name"], "сайт.zip");
    assert_eq!(archive["files"], 8);
    assert_eq!(archive["skipped_total"], 4);
    let skipped: Vec<(&str, &str)> = archive["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["path"].as_str().unwrap(),
                item["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [
            ("__MACOSX/site/._index.html", "system"),
            ("cabinet/index.html", "panel"),
            ("api/public/site", "panel"),
            (".env", "hidden"),
        ]
    );
    assert_eq!(switch(&h, &owner, true).await.0, StatusCode::OK);
    module(&h, &owner, "landing", false).await;

    let (status, headers, body) = text(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("own main"), "{body}");
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals; frame-ancestors 'self'"
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        headers[header::REFERRER_POLICY],
        "strict-origin-when-cross-origin"
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    assert!(!headers.contains_key("x-robots-tag"));
    assert!(cookies(&headers).is_empty());
    let etag = headers[header::ETAG].to_str().unwrap().to_string();
    assert!(etag.ends_with("-tg\""), "{etag}");
    assert!(body.contains("<head><script>"), "{body}");
    assert!(body.contains("tgWebAppData"), "{body}");

    let (status, headers, _) = open(&state, Method::GET, "/", &[("if-none-match", &etag)]).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(headers[header::ETAG], etag.as_str());

    for (path, expected) in [
        ("/index.html", "own main"),
        ("/prices", "<p>prices</p>"),
        ("/prices.html", "<p>prices</p>"),
        ("/blog/", "<p>blog</p>"),
        ("/css/site.css", "body{color:red}"),
        ("/assets/own-9z.js", "own script"),
    ] {
        let (status, headers, body) = text(&state, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(body.contains(expected), "{path}: {body}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache", "{path}");
        assert!(
            headers.contains_key(header::CONTENT_SECURITY_POLICY),
            "{path}"
        );
    }
    let (_, headers, body) = text(&state, "/prices").await;
    assert!(!body.contains("tgWebAppData"), "{body}");
    assert!(!headers[header::ETAG].to_str().unwrap().ends_with("-tg\""));
    let (_, headers, _) = text(&state, "/css/site.css").await;
    assert_eq!(headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
    let (status, headers, _) = text(&state, "/blog?x=1").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(headers[header::LOCATION], "/blog/?x=1");

    let (status, headers, body) = text(&state, "/assets/main-1a2b.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "console.log(1)");
    assert_eq!(
        headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    for path in [
        "/cabinet",
        "/cabinet/index.html",
        "/admin",
        "/app",
        "/Cabinet",
    ] {
        let (_, headers, body) = text(&state, path).await;
        assert!(
            !body.contains("fake cabinet") && !body.contains("own"),
            "{path}: {body}"
        );
        assert!(
            headers
                .get(header::CONTENT_SECURITY_POLICY)
                .is_none_or(|csp| !csp.to_str().unwrap().starts_with("sandbox")),
            "{path}"
        );
    }
    let (status, headers, body) = text(&state, "/api/public/site").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert!(!body.contains("fake"), "{body}");
    let (_, _, body) = text(&state, "/robots.txt").await;
    assert!(body.contains("Disallow: /api/"), "{body}");

    for path in [
        "/nope",
        "/.env",
        "/img/missing.png",
        "/assets/missing-1a2b.js",
        "/assets/missing",
        "/%2e%2e/%2e%2e/etc/passwd",
        "/blog/../.env",
    ] {
        let (status, _, body) = text(&state, path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(body, "<p>own missing</p>", "{path}");
    }
    for path in ["/css/..%2Fsite.css", "/css%2Fsite.css", "/%FF"] {
        let (_, _, body) = text(&state, path).await;
        assert!(
            !body.contains("color:red") && !body.contains("own"),
            "{path}: {body}"
        );
    }

    let (status, headers, body) = open(
        &state,
        Method::GET,
        "/media/clip.mp4",
        &[("range", "bytes=2-5")],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, b"2345");
    assert_eq!(headers[header::CONTENT_RANGE], "bytes 2-5/10");
    assert_eq!(headers[header::CONTENT_TYPE], "video/mp4");
    let (status, headers, _) = open(
        &state,
        Method::GET,
        "/media/clip.mp4",
        &[("range", "bytes=20-")],
    )
    .await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(headers[header::CONTENT_RANGE], "bytes */10");
    let (status, _, _) = open(&state, Method::POST, "/", &[]).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    let (status, view) = h
        .write(
            Method::PUT,
            "/api/admin/settings/site",
            &owner,
            json!({ "indexing": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    for path in ["/", "/css/site.css", "/nope"] {
        let (_, headers, _) = text(&state, path).await;
        assert_eq!(headers["x-robots-tag"], "noindex, nofollow", "{path}");
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn папка_assets_своего_сайта_открывается_а_без_файла_отвечает_404() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let archive = zip_of(&[
        ("index.html", OWN_INDEX.as_bytes()),
        ("assets/index.html", b"<p>own assets</p>"),
        ("assets/guide.html", b"<p>own guide</p>"),
        ("assets/docs/index.html", b"<p>own docs</p>"),
    ]);
    let (status, view) = upload(&h, &owner, archive).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(switch(&h, &owner, true).await.0, StatusCode::OK);
    module(&h, &owner, "landing", false).await;
    for (path, expected) in [
        ("/assets/", "<p>own assets</p>"),
        ("/assets/guide", "<p>own guide</p>"),
        ("/assets/guide.html", "<p>own guide</p>"),
        ("/assets/docs/", "<p>own docs</p>"),
        ("/assets/main-1a2b.js", "console.log(1)"),
    ] {
        let (status, _, body) = text(&state, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(body, expected, "{path}");
    }
    let (status, headers, _) = text(&state, "/assets/docs").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(headers[header::LOCATION], "/assets/docs/");
    for path in [
        "/assets/missing-1a2b.js",
        "/assets/missing",
        "/assets/docs/missing.png",
    ] {
        let (status, headers, body) = text(&state, path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(body, "", "{path}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{path}");
    }
    let (status, _, body) = text(&state, "/missing").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("STEALTHNET"), "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn приглашение_и_метки_с_своего_сайта_доходят_до_кабинета() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    upload(&h, &owner, site_zip(OWN_INDEX)).await;
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    module(&h, &owner, "utm", true).await;
    let arrive = "/?ref=abc123&utm_source=vk&utm_campaign=zima&utm_content=bad%20value";
    let (status, headers, _) = open(&state, Method::GET, arrive, &[("user-agent", BROWSER)]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        cookies(&headers),
        [
            "sn_ref=ABC123; Path=/; SameSite=Lax; Max-Age=2592000",
            "sn_utm=utm_source=vk&utm_campaign=zima; Path=/; SameSite=Lax; Max-Age=2592000",
            "sn_utm_seen=1; Path=/; SameSite=Lax",
        ]
    );
    let clicks = || async {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_as::<_, (String, String, i32)>(
            "SELECT source, campaign, clicks FROM utm_clicks WHERE channel = 'site'",
        )
        .fetch_all(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(clicks().await, [("vk".to_string(), "zima".to_string(), 1)]);
    let (_, headers, _) = open(
        &state,
        Method::GET,
        "/?ref=OTHER1&utm_source=vk&utm_campaign=zima",
        &[
            ("user-agent", BROWSER),
            (
                "cookie",
                "sn_ref=ABC123; sn_utm=utm_source=vk; sn_utm_seen=1",
            ),
        ],
    )
    .await;
    assert!(cookies(&headers).is_empty(), "{:?}", cookies(&headers));
    assert_eq!(clicks().await, [("vk".to_string(), "zima".to_string(), 1)]);
    let (_, headers, _) = open(
        &state,
        Method::GET,
        "/prices?utm_source=vk&utm_campaign=zima",
        &[("user-agent", "TelegramBot (like TwitterBot)")],
    )
    .await;
    assert_eq!(
        cookies(&headers),
        ["sn_utm=utm_source=vk&utm_campaign=zima; Path=/; SameSite=Lax; Max-Age=2592000"]
    );
    assert_eq!(clicks().await, [("vk".to_string(), "zima".to_string(), 1)]);
    let (_, headers, _) = open(
        &state,
        Method::GET,
        "/css/site.css?ref=ABC123&utm_source=vk",
        &[("user-agent", BROWSER)],
    )
    .await;
    assert!(cookies(&headers).is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn свой_сайт_меняют_только_админы_с_правом_настроек() {
    let Some(h) = own_http().await else { return };
    let support = h.admin("support@example.com", AdminRole::Support).await;
    assert_eq!(h.get(VIEW, &support).await.0, StatusCode::FORBIDDEN);
    assert_eq!(switch(&h, &support, true).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        upload(&h, &support, site_zip(OWN_INDEX)).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, _, _) = h.send(Method::DELETE, ARCHIVE, Some(&support), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h.send(Method::GET, VIEW, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(journal(&h).await.is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn плохой_архив_не_трогает_рабочий_сайт() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let (status, body) = switch(&h, &owner, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "own_site.no_archive");
    upload(&h, &owner, site_zip(OWN_INDEX)).await;
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    let mut symlinked = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut symlinked);
        writer
            .start_file("index.html", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"evil").unwrap();
        writer
            .add_symlink("img", "/etc", SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
    }
    for (bytes, code) in [
        (
            zip_of(&[("index.html", b"evil"), ("../escape.html", b"x")]),
            "own_site.path",
        ),
        (
            zip_of(&[("index.html", b"evil"), ("/etc/cron.d/x", b"x")]),
            "own_site.path",
        ),
        (symlinked.into_inner(), "own_site.link"),
        (zip_of(&[("home.html", b"evil")]), "own_site.no_index"),
        (b"PK\x03\x04 not really".to_vec(), "own_site.not_zip"),
        (Vec::new(), "own_site.empty_file"),
    ] {
        let (status, body) = upload(&h, &owner, bytes).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], code, "{body}");
    }
    let (status, _) = upload(&h, &owner, vec![0u8; 20 * 1024 * 1024 + 64 * 1024 + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, _, body) = text(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("own main") && !body.contains("evil"),
        "{body}"
    );
    assert_eq!(journal(&h).await, ["uploaded", "enabled"]);
    h.db.cleanup().await;
}

#[tokio::test]
async fn новый_архив_сразу_на_сайте_а_удаление_возвращает_кабинет() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    upload(&h, &owner, site_zip(OWN_INDEX)).await;
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    let (_, first, body) = text(&state, "/").await;
    assert!(body.contains("own main"));
    let (status, view) = upload(
        &h,
        &owner,
        site_zip("<!doctype html><html><head></head><body>second version</body></html>"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["enabled"], true);
    let (_, second, body) = text(&state, "/").await;
    assert!(body.contains("second version"), "{body}");
    assert_ne!(first[header::ETAG], second[header::ETAG]);
    let (status, _, view) = h.send(Method::DELETE, ARCHIVE, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["archive"], Value::Null);
    let (_, view) = h.get(VIEW, &owner).await;
    assert_eq!(view["enabled"], false);
    assert_eq!(view["archive"], Value::Null);
    let (status, headers, _) = text(&state, "/").await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(headers[header::LOCATION], "/cabinet");
    let (status, _, _) = text(&state, "/prices").await;
    assert_ne!(status, StatusCode::NOT_FOUND);
    let mut conn = h.services().store().conn().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM own_site_files")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(left, 0);
    drop(conn);
    assert_eq!(
        journal(&h).await,
        ["uploaded", "enabled", "uploaded", "removed"]
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn предпросмотр_архива_изолирован_и_не_меняет_главную() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let (status, view) = upload(&h, &owner, site_zip(OWN_INDEX)).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["showing"], false);
    let version = view["archive"]["version"].as_str().unwrap().to_string();
    let root = format!("/api/public/own-site/{version}/");

    let (status, headers, body) = text(&state, &format!("{root}?utm_source=vk&ref=ABC123")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("own main") && !body.contains("<script>"),
        "{body}"
    );
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals; frame-ancestors 'self'"
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    assert!(cookies(&headers).is_empty());

    let (status, headers, body) = text(&state, &format!("{root}css/site.css")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "body{color:red}");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    let (status, _, body) = text(&state, &format!("{root}prices")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "<p>prices</p>"));
    let (status, headers, _) = text(&state, &format!("{root}blog?x=1")).await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(headers[header::LOCATION], format!("{root}blog/?x=1"));
    let (status, headers, _) = text(&state, &format!("/api/public/own-site/{version}")).await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(headers[header::LOCATION], root.as_str());
    let (status, headers, body) = text(&state, &format!("{root}nope")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::NOT_FOUND, "<p>own missing</p>")
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
    let (status, _, body) = text(&state, &format!("{root}cabinet/")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::NOT_FOUND, "<p>own missing</p>")
    );
    let (status, _, _) = text(&state, &format!("{root}.env")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = text(&state, &format!("{root}css%2Fsite.css")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, headers, body) = text(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("STEALTHNET") && !body.contains("own main"),
        "{body}"
    );
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    let (_, view) = h.get(VIEW, &owner).await;
    assert_eq!(view["enabled"], false);
    assert_eq!(view["showing"], false);

    let (status, headers, body) = text(&state, "/api/public/own-site/0000000000000000/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("Предпросмотр устарел"), "{body}");
    assert!(!body.contains(&version));
    for path in [
        "/",
        "/api/public/site",
        "/robots.txt",
        "/prices",
        "/css/site.css",
    ] {
        let (_, headers, body) = text(&state, path).await;
        assert!(!body.contains(&version), "{path}");
        assert!(
            headers
                .values()
                .all(|v| !v.to_str().unwrap_or_default().contains(&version)),
            "{path}"
        );
    }
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .split(';')
            .next(),
        Some(
            "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals"
        )
    );
    upload(
        &h,
        &owner,
        site_zip("<!doctype html><html><head></head><body>second version</body></html>"),
    )
    .await;
    let (status, _, body) = text(&state, &root).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("Предпросмотр устарел"), "{body}");
    let (_, view) = h.get(VIEW, &owner).await;
    let next = view["archive"]["version"].as_str().unwrap();
    let (status, _, body) = text(&state, &format!("/api/public/own-site/{next}/")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("second version"), "{body}");
    h.send(Method::DELETE, ARCHIVE, Some(&owner), None).await;
    let (status, _, _) = text(&state, &format!("/api/public/own-site/{next}/")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.db.cleanup().await;
}

const FIELDS: &str = "/api/admin/settings/own-site/fields";
const IMAGE: &str = "/api/admin/settings/own-site/image";
const MARKED: &str = "<!doctype html><html><head><title>Свой</title><link rel=\"stylesheet\" href=\"css/site.css\"></head>\
<body><section data-block=\"hero\"><h1 data-edit=\"hero.title\">Было</h1>\
<a href=\"/cabinet\" data-edit=\"hero.button\" data-edit-link>Войти</a>\
<img src=\"media/a.png\" srcset=\"media/a.png 2x\" alt=\"\" data-edit-image=\"hero.image\"></section></body></html>";

fn marked_zip(main: &str) -> Vec<u8> {
    zip_of(&[
        ("index.html", main.as_bytes()),
        ("css/site.css", b"body{color:red}"),
        ("media/a.png", b"png"),
    ])
}

async fn send_bytes(h: &Http, token: &str, path: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

fn csp(headers: &HeaderMap) -> String {
    headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn поля_своего_сайта_меняются_без_нового_архива() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let (status, body) = upload(&h, &owner, marked_zip(MARKED)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archive"]["template"], true);
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    let (_, view) = h.get(FIELDS, &owner).await;
    let version = view["version"].as_str().unwrap().to_string();
    assert_eq!(view["blocks"][0]["key"], "hero");
    assert_eq!(view["blocks"][0]["fields"].as_array().unwrap().len(), 4);
    let (_, before, page) = text(&state, "/").await;
    assert!(page.contains(">Было</h1>"), "{page}");

    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 40 40\"><path d=\"M0 0h40v40H0z\"/></svg>";
    let (status, image) = send_bytes(&h, &owner, IMAGE, svg.as_bytes().to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{image}");
    let picture = image["value"].as_str().unwrap().to_string();
    let url = image["url"].as_str().unwrap().to_string();
    let save = |version: &str, values: Value, forget: bool| json!({ "version": version, "values": values, "forget_lost": forget });
    let good = json!({
        "text:hero.title": "Стало <script>alert(1)</script>\nвторая",
        "link:hero.button": "/cabinet/pay",
        "text:hero.button": "Войти",
        "image:hero.image": picture,
    });
    let (status, body) = h
        .write(Method::PUT, FIELDS, &owner, save(&version, good, false))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"].as_object().unwrap().len(), 3);
    let (_, after, page) = text(&state, "/").await;
    assert_ne!(before[header::ETAG], after[header::ETAG]);
    assert!(
        page.contains("Стало &lt;script&gt;alert(1)&lt;/script&gt;<br>вторая"),
        "{page}"
    );
    assert!(page.contains("href=\"/cabinet/pay\""), "{page}");
    assert!(page.contains(&url) && !page.contains("srcset"), "{page}");
    let (status, headers, _) = text(&state, &url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
    assert!(csp(&headers).contains("default-src 'none'"));

    for (id, value) in [
        ("link:hero.button", "javascript:alert(1)"),
        ("link:hero.button", "//evil.example.com"),
        ("link:hero.button", "http://example.com"),
        ("image:hero.image", "https://example.com/a.png"),
        ("text:hero.none", "нет поля"),
    ] {
        let mut values = serde_json::Map::new();
        values.insert(id.to_string(), json!(value));
        let (status, body) = h
            .write(
                Method::PUT,
                FIELDS,
                &owner,
                save(&version, Value::Object(values), false),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{id} {value}");
        assert_eq!(body["error"]["code"], "own_site.field", "{body}");
    }
    let (status, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            save(
                &version,
                json!({ "image:hero.image": "0123456789abcdef.png" }),
                false,
            ),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "own_site.image", "{body}");

    let next = MARKED.replace("hero.title", "hero.head");
    upload(&h, &owner, marked_zip(&next)).await;
    let (_, view) = h.get(FIELDS, &owner).await;
    assert_eq!(view["lost"].as_array().unwrap().len(), 1, "{view}");
    assert_eq!(view["lost"][0]["id"], "text:hero.title");
    assert_eq!(view["values"].as_object().unwrap().len(), 2);
    let (_, _, page) = text(&state, "/").await;
    assert!(
        page.contains(">Было</h1>") && page.contains("/cabinet/pay"),
        "{page}"
    );
    let (status, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            save(&version, json!({}), false),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "own_site.changed");
    let version = view["version"].as_str().unwrap().to_string();
    let (_, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            save(&version, json!({}), false),
        )
        .await;
    assert_eq!(body["lost"].as_array().unwrap().len(), 1, "{body}");
    let (_, body) = h
        .write(Method::PUT, FIELDS, &owner, save(&version, json!({}), true))
        .await;
    assert!(body["lost"].as_array().unwrap().is_empty(), "{body}");
    assert_eq!(
        journal(&h).await,
        [
            "uploaded",
            "enabled",
            "image_uploaded",
            "fields_saved",
            "uploaded",
            "fields_saved",
            "fields_saved"
        ]
    );
    h.send(Method::DELETE, ARCHIVE, Some(&owner), None).await;
    let (status, _, _) = text(&state, &url).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.db.cleanup().await;
}

#[tokio::test]
async fn сайт_с_полями_закрыт_от_скриптов_и_чужих_адресов() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    upload(&h, &owner, marked_zip(MARKED)).await;
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    let bad = MARKED.replace(
        "</body>",
        "\n<script src=\"https://evil.example.com/a.js\"></script>\n<iframe src=\"https://evil.example.com\"></iframe></body>",
    );
    let (status, body) = upload(&h, &owner, marked_zip(&bad)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "own_site.invalid");
    let problems = body["error"]["problems"].as_array().unwrap();
    assert!(problems.len() >= 2, "{body}");
    assert_eq!(problems[0]["file"], "index.html");
    assert!(
        problems[0]["place"].as_str().unwrap().starts_with("строка"),
        "{body}"
    );

    let (_, headers, page) = text(&state, "/").await;
    assert!(page.contains(">Было</h1>"), "{page}");
    let policy = csp(&headers);
    assert!(policy.contains("default-src 'none'"), "{policy}");
    assert!(policy.contains("sandbox allow-scripts"), "{policy}");
    assert!(!policy.contains("'unsafe-inline' 'sha256"), "{policy}");
    assert!(!page.contains("sn-site-ready"), "{page}");
    let (_, headers, _) = open(
        &state,
        Method::GET,
        "/",
        &[("host", "example.com; script-src *")],
    )
    .await;
    assert!(!csp(&headers).contains("script-src *"));

    let (_, view) = h.get(VIEW, &owner).await;
    let version = view["archive"]["version"].as_str().unwrap();
    let (_, _, page) = text(&state, &format!("/api/public/own-site/{version}/?edit=1")).await;
    assert!(page.contains("sn-site-ready"), "{page}");
    let (_, _, page) = text(&state, &format!("/api/public/own-site/{version}/")).await;
    assert!(!page.contains("sn-site-ready"), "{page}");

    upload(&h, &owner, site_zip(&bad.replace("data-edit", "data-x"))).await;
    let (_, view) = h.get(VIEW, &owner).await;
    assert!(view["archive"]["template"] != true, "{view}");
    let (_, headers, page) = text(&state, "/").await;
    assert!(page.contains("evil.example.com/a.js"), "{page}");
    assert!(!csp(&headers).contains("default-src"));
    let version = view["archive"]["version"].as_str().unwrap();
    let (_, _, page) = text(&state, &format!("/api/public/own-site/{version}/?edit=1")).await;
    assert!(!page.contains("sn-site-ready"), "{page}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn поля_и_образец_только_с_правом_настроек() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let sample = "/api/admin/settings/own-site/sample";
    for path in [FIELDS, TARIFFS, sample] {
        assert_eq!(h.get(path, &support).await.0, StatusCode::FORBIDDEN);
    }
    let body = json!({ "version": "x", "values": {} });
    assert_eq!(
        h.write(Method::PUT, FIELDS, &support, body).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_bytes(&h, &support, IMAGE, vec![1]).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_bytes(&h, &support, FONT, vec![1]).await.0,
        StatusCode::FORBIDDEN
    );
    let bearer = format!("Bearer {owner}");
    let (status, headers, bytes) = open(
        &h.state,
        Method::GET,
        sample,
        &[("authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/zip");
    let (status, view) = upload(&h, &owner, bytes).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["archive"]["template"], true);
    let (_, view) = h.get(FIELDS, &owner).await;
    let names: Vec<&str> = view["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Первый экран"), "{names:?}");
    h.db.cleanup().await;
}

const TARIFFS: &str = "/api/admin/settings/own-site/tariffs";
const FONT: &str = "/api/admin/settings/own-site/font";
const STORE: &str = "<!doctype html><html lang=\"ru\"><head><style>:root{--main:#1f6b57;--font:serif}</style></head><body>\
<header data-block=\"header\"><img src=\"media/a.png\" alt=\"\" data-logo></header>\
<section data-block=\"hero\"><h1 data-edit=\"hero.title\">Первый</h1></section>\
<section data-block=\"plans\"><div data-tariffs><p><b data-tariff=\"name\">Образец</b> <i data-tariff=\"term\">срок</i> <s data-tariff=\"old\">$9</s> <strong data-tariff=\"price\">$1</strong> <a data-tariff=\"link\" href=\"/x\">Купить</a></p><p>второй образец</p></div></section>\
<section data-block=\"faq\">Вопросы</section></body></html>";
const STORE_NAMES: &str = "{\"colors\":{\"--main\":\"Главный\"},\"font\":\"--font\"}";

fn store_zip() -> Vec<u8> {
    zip_of(&[
        ("index.html", STORE.as_bytes()),
        ("template.json", STORE_NAMES.as_bytes()),
        ("media/a.png", b"png"),
    ])
}

async fn tariff(h: &Http, name: &str, days: &[(u32, i64)]) -> i64 {
    let mut conn = h.services().store().conn().await.unwrap();
    let category = conn
        .tariffs()
        .create_category(&sn_store::NewCategory {
            name: "Тарифы".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap();
    let periods = days
        .iter()
        .zip(0..)
        .map(|(&(days, usd), sort)| sn_store::NewPeriod {
            id: None,
            traffic_limit_bytes: None,
            days,
            prices: sn_domain::tariff::CurrencyPrices {
                usd: Some(usd),
                rub: Some(usd * 80),
            },
            stars: None,
            sort,
            active: true,
        })
        .collect();
    conn.tariffs()
        .create(&sn_store::NewTariff {
            traffic_addon: None,
            category_id: category.id,
            name: name.into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: sn_domain::tariff::DevicePolicy {
                included: 5,
                extra: None,
            },
            traffic: sn_domain::traffic::TrafficPolicy::UNLIMITED,
            squads: vec![sn_domain::ids::SquadId(Uuid::from_u128(1))],
            external_squad: None,
            periods,
        })
        .await
        .unwrap()
        .id
        .0
}

#[tokio::test]
async fn тарифы_своего_сайта_берутся_из_каталога_а_без_них_блок_скрыт() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let (status, body) = upload(&h, &owner, store_zip()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    let (_, _, page) = text(&web(&h), "/").await;
    assert!(
        !page.contains("Образец") && !page.contains("plans"),
        "{page}"
    );
    assert!(page.contains("Вопросы"), "{page}");

    let first = tariff(&h, "Стандарт", &[(30, 299), (90, 699)]).await;
    let second = tariff(&h, "Семейный <5>", &[(30, 499), (365, 4_199)]).await;
    h.services().reload().await.unwrap();
    let state = web(&h);
    let (_, headers, page) = text(&state, "/").await;
    assert_eq!(page.matches("data-tariff=\"price\"").count(), 2, "{page}");
    assert!(
        !page.contains("образец") && !page.contains("Образец"),
        "{page}"
    );
    assert!(!page.contains("<s "), "{page}");
    assert!(
        page.contains(&format!("href=\"/cabinet/pay?tariff={first}&amp;period=")),
        "{page}"
    );
    let etag = headers[header::ETAG].to_str().unwrap().to_string();
    let (status, _, _) = open(
        &state,
        Method::GET,
        "/",
        &[("if-none-match", etag.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);

    let (_, view) = h.get(FIELDS, &owner).await;
    let version = view["version"].as_str().unwrap().to_string();
    let save = |look: Value| json!({ "version": version, "values": {}, "look": look });
    let (status, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            save(json!({ "tariffs": { "plans": second } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, after, page) = text(&state, "/").await;
    assert!(page.contains("Семейный &lt;5&gt;"), "{page}");
    assert_ne!(after[header::ETAG].to_str().unwrap(), etag);
    let (_, _, preview) = text(&state, &format!("/api/public/own-site/{version}/?edit=1")).await;
    assert!(preview.contains("Образец"), "{preview}");
    let (_, _, preview) = text(&state, &format!("/api/public/own-site/{version}/")).await;
    assert!(preview.contains("Семейный"), "{preview}");

    h.write(
        Method::PUT,
        FIELDS,
        &owner,
        save(json!({ "tariffs": { "plans": 999_999 } })),
    )
    .await;
    let (_, _, page) = text(&state, "/").await;
    assert!(!page.contains("plans"), "{page}");
    let (status, shelf) = h.get(TARIFFS, &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shelf["every"], false);
    assert_eq!(shelf["tariffs"].as_array().unwrap().len(), 2, "{shelf}");
    assert_eq!(shelf["usual"].as_array().unwrap().len(), 2);
    h.db.cleanup().await;
}

#[tokio::test]
async fn порядок_логотип_цвета_и_шрифт_меняются_без_нового_архива() {
    let Some(h) = own_http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    upload(&h, &owner, store_zip()).await;
    switch(&h, &owner, true).await;
    module(&h, &owner, "landing", false).await;
    let (_, view) = h.get(FIELDS, &owner).await;
    assert_eq!(
        view["appearance"]["colors"][0]["light"], "#1f6b57",
        "{view}"
    );
    let version = view["version"].as_str().unwrap().to_string();

    let mut woff = b"wOF2\0\x01\0\0\0\0\0\0".to_vec();
    woff.resize(64, 0);
    woff[8..12].copy_from_slice(&64u32.to_be_bytes());
    let (status, body) = send_bytes(&h, &owner, FONT, b"not a font".to_vec()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "own_site.font", "{body}");
    let (status, font) = send_bytes(&h, &owner, FONT, woff).await;
    assert_eq!(status, StatusCode::OK, "{font}");
    let url = font["url"].as_str().unwrap().to_string();

    let look = json!({
        "order": ["faq", "hero", "plans"],
        "hidden": ["plans"],
        "colors": { "--main": { "light": "#2C5FA8" } },
        "font": font["value"],
    });
    let (status, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            json!({ "version": version, "values": {}, "look": look }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, _, page) = text(&state, "/").await;
    assert!(
        page.find("Вопросы").unwrap() < page.find("Первый").unwrap(),
        "{page}"
    );
    assert!(!page.contains("plans"), "{page}");
    assert!(
        page.contains("--main:#2c5fa8;") && page.contains(&url),
        "{page}"
    );
    for path in [
        url.as_str(),
        "/api/public/own-site-font/onest-cyrillic.woff2",
    ] {
        let (status, headers, _) = open(&state, Method::GET, path, &[]).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers[header::CONTENT_TYPE], "font/woff2");
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    }
    let (status, _, _) = open(
        &state,
        Method::GET,
        "/api/public/own-site-font/0123456789abcdef.woff2",
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            json!({ "version": version, "values": { "text:hero.title": "Новый" } }),
        )
        .await;
    assert_eq!(body["look"]["hidden"][0], "plans", "{body}");
    for bad in [
        json!({ "order": ["header"] }),
        json!({ "hidden": ["none"] }),
        json!({ "colors": { "--main": { "light": "red}*{display:none" } } }),
        json!({ "logo": "https://example.com/a.png" }),
    ] {
        let (status, body) = h
            .write(
                Method::PUT,
                FIELDS,
                &owner,
                json!({ "version": version, "values": {}, "look": bad }),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        assert_eq!(body["error"]["code"], "own_site.look", "{body}");
    }
    let lost =
        json!({ "version": version, "values": {}, "look": { "font": "0123456789abcdef.woff2" } });
    let (status, body) = h.write(Method::PUT, FIELDS, &owner, lost).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "own_site.image", "{body}");
    let (_, body) = h
        .write(
            Method::PUT,
            FIELDS,
            &owner,
            json!({ "version": version, "values": {}, "look": {} }),
        )
        .await;
    assert_eq!(body["look"]["order"], json!([]), "{body}");
    let (_, _, page) = text(&state, "/").await;
    assert!(!page.contains(":root:root"), "{page}");
    h.db.cleanup().await;
}
