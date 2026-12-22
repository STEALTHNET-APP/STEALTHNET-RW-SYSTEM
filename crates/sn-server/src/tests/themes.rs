use super::*;
use sn_domain::access::Permission;
use std::io::Write;
use zip::write::SimpleFileOptions;

const VIEW: &str = "/api/admin/settings/theme";
const PANEL_INDEX: &str = "<!doctype html><html lang=\"ru\"><head><title></title><link rel=\"stylesheet\" href=\"/assets/main-1a2b.css\"></head><body><div id=\"root\"></div></body></html>";
const PAGES: [&str; 6] = ["/", "/cabinet", "/app", "/open-app", "/pay/1", "/nowhere"];

fn png() -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend([0, 0, 0, 13]);
    out.extend(b"IHDR");
    out.extend(64u32.to_be_bytes());
    out.extend(64u32.to_be_bytes());
    out.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    out
}

fn theme_zip(name: &str, color: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut manifest = json!({
        "format": 1,
        "name": name,
        "colors": { "light": { "button": color }, "dark": { "button": color } },
    });
    if extra.iter().any(|(path, _)| *path == "logo.png") {
        manifest["logo"] = json!("logo.png");
    }
    let manifest = manifest.to_string();
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut out);
        for (path, bytes) in [("theme.json", manifest.as_bytes())]
            .iter()
            .chain(extra.iter())
        {
            writer
                .start_file(*path, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }
    out.into_inner()
}

fn web(h: &Http) -> AppState {
    let dir = std::env::temp_dir().join(format!("sn-web-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("index.html"), PANEL_INDEX).unwrap();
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
        .uri(format!("{VIEW}/archive?name=mint.zip"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/zip")
        .body(Body::from(bytes))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn open(state: &AppState, path: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

async fn html(state: &AppState, path: &str) -> String {
    let (_, _, body) = open(state, path).await;
    String::from_utf8(body).unwrap()
}

fn style_of(page: &str) -> Option<String> {
    let from = page.find("/api/public/theme/")?;
    let rest = &page[from..];
    let css = rest.split('"').find(|part| part.ends_with(".css"))?;
    Some(css.to_string())
}

async fn staff(h: &Http, email: &str, permissions: &[Permission]) -> String {
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let admin = conn
            .admins()
            .create(&NewAdmin {
                email: email.into(),
                password_hash: hash,
                role: AdminRole::Custom,
                must_change_password: false,
            })
            .await
            .unwrap();
        conn.admins()
            .set_access(admin.id, AdminRole::Custom, permissions, None, false, None)
            .await
            .unwrap();
    }
    h.login(email).await
}

async fn put(h: &Http, owner: &str, name: &str, color: &str, scope: &str) -> String {
    let (status, view) = upload(h, owner, theme_zip(name, color, &[])).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let id = view["draft"]["id"].as_str().unwrap().to_string();
    let (status, view) = h
        .write(
            Method::POST,
            &format!("{VIEW}/apply"),
            owner,
            json!({ "id": id, "scope": scope }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["draft"], Value::Null);
    id
}

#[tokio::test]
async fn без_темы_страницы_прежние() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let (_, view) = h.get(VIEW, &owner).await;
    assert_eq!(view["current"], Value::Null);
    assert_eq!(view["previous"], Value::Null);
    let mut before = Vec::new();
    for path in PAGES {
        let page = html(&state, path).await;
        assert!(!page.contains("theme"), "{path}: {page}");
        before.push(page);
    }
    put(&h, &owner, "Мята", "#0B7A53", "all").await;
    assert_ne!(html(&state, "/cabinet").await, before[1]);
    let (status, _, view) = h.send(Method::DELETE, VIEW, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["previous"]["name"], "Мята");
    for (path, page) in PAGES.iter().zip(before) {
        assert_eq!(html(&state, path).await, page, "{path}");
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn тема_ложится_на_весь_сервис_или_на_мини_приложение() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let state = web(&h);
    let logo = png();
    let zip = theme_zip("Мята", "#0B7A53", &[("logo.png", &logo)]);
    let (status, view) = upload(&h, &owner, zip).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let id = view["draft"]["id"].as_str().unwrap().to_string();
    let logo_url = view["draft"]["logo_url"].as_str().unwrap().to_string();
    for path in PAGES {
        assert!(!html(&state, path).await.contains("theme"), "{path}");
    }
    let frame = html(&state, &format!("/admin/theme-preview?theme={id}")).await;
    assert!(
        frame.contains(&logo_url) && style_of(&frame).is_some(),
        "{frame}"
    );
    assert!(!html(&state, "/admin/theme-preview").await.contains(&id));
    assert_eq!(
        style_of(&html(&state, &format!("/cabinet?theme={id}")).await),
        None
    );

    let body = json!({ "id": id, "scope": "mini" });
    let (status, view) = h
        .write(Method::POST, &format!("{VIEW}/apply"), &owner, body)
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["current"]["scope"], "mini");
    let mini = html(&state, "/app").await;
    let css = style_of(&mini).unwrap();
    assert!(mini.contains(&format!(
        "<meta name=\"sn-theme-logo\" content=\"{logo_url}\">"
    )));
    assert!(mini.find("main-1a2b.css").unwrap() < mini.find(&css).unwrap());
    for path in ["/", "/cabinet", "/open-app", "/pay/1"] {
        assert!(!html(&state, path).await.contains("theme"), "{path}");
    }
    let (status, headers, text) = open(&state, &css).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let text = String::from_utf8(text).unwrap();
    assert!(
        text.contains("--btn:#0b7a53") && !text.contains("cabinet"),
        "{text}"
    );

    let body = json!({ "id": id, "scope": "all" });
    let (status, _) = h
        .write(Method::POST, &format!("{VIEW}/scope"), &owner, body)
        .await;
    assert_eq!(status, StatusCode::OK);
    for path in PAGES {
        assert!(style_of(&html(&state, path).await).is_some(), "{path}");
    }
    assert_eq!(style_of(&html(&state, "/admin/clients").await), None);
    let (status, headers, bytes) = open(&state, &logo_url).await;
    assert_eq!((status, bytes), (StatusCode::OK, logo));
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    let (_, _, site) = open(&state, "/api/public/site").await;
    let site: Value = serde_json::from_slice(&site).unwrap();
    assert_eq!(site["logo_url"], Value::Null);
    let (status, _, _) = open(&state, "/api/public/theme/0123456789abcdef.json").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.db.cleanup().await;
}

#[tokio::test]
async fn плохой_архив_не_трогает_стоящую_тему() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let id = put(&h, &owner, "Лаванда", "#6B3FD4", "all").await;
    let zip = theme_zip("Плохая", "red", &[("evil.js", b"alert(1)")]);
    let (status, body) = upload(&h, &owner, zip).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "theme.invalid");
    assert_eq!(body["error"]["total"], 3);
    assert_eq!(body["error"]["problems"][0]["file"], "evil.js");
    assert_eq!(body["error"]["problems"][1]["place"], "colors.light.button");
    let (_, view) = h.get(VIEW, &owner).await;
    assert_eq!(view["current"]["id"], id);
    assert_eq!(view["draft"], Value::Null);
    h.db.cleanup().await;
}

#[tokio::test]
async fn прежняя_тема_возвращается_а_лишние_файлы_уходят() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let first = put(&h, &owner, "Первая", "#0B7A53", "all").await;
    let second = put(&h, &owner, "Вторая", "#6B3FD4", "mini").await;
    let third = put(&h, &owner, "Третья", "#A0392B", "all").await;
    let (_, view) = h.get(VIEW, &owner).await;
    assert_eq!(view["previous"]["id"], second);
    let body = json!({ "id": first });
    let (status, body) = h
        .write(Method::POST, &format!("{VIEW}/restore"), &owner, body)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "theme.changed");
    let (status, view) = h
        .write(
            Method::POST,
            &format!("{VIEW}/restore"),
            &owner,
            json!({ "id": second }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["current"]["name"], "Вторая");
    assert_eq!(view["current"]["scope"], "mini");
    assert_eq!(view["previous"]["id"], third);
    upload(&h, &owner, theme_zip("Новая", "#123456", &[])).await;
    let (_, view) = h.get(VIEW, &owner).await;
    let draft = view["draft"]["id"].as_str().unwrap();
    let path = format!("{VIEW}/draft?id={draft}");
    let (status, _, view) = h.send(Method::DELETE, &path, Some(&owner), None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["current"]["name"], "Вторая");
    let mut conn = h.services().store().conn().await.unwrap();
    let mut left: Vec<String> = sqlx::query_scalar("SELECT DISTINCT theme FROM theme_files")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    drop(conn);
    left.sort();
    let mut kept = vec![second, third];
    kept.sort();
    assert_eq!(left, kept);
    h.db.cleanup().await;
}

#[tokio::test]
async fn тему_меняет_только_тот_у_кого_есть_настройки() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let id = put(&h, &owner, "Мята", "#0B7A53", "all").await;
    let support = staff(&h, "support@example.com", &[Permission::ClientsRead]).await;
    let (status, _) = upload(&h, &support, theme_zip("Чужая", "#123456", &[])).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let archive = format!("{VIEW}/archive?id={id}");
    for (method, path) in [
        (Method::GET, VIEW.to_string()),
        (Method::DELETE, VIEW.to_string()),
        (Method::GET, archive.clone()),
        (Method::GET, format!("{VIEW}/sample")),
        (Method::DELETE, format!("{VIEW}/draft?id={id}")),
    ] {
        let (status, _, _) = h.send(method.clone(), &path, Some(&support), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
        let (status, _, _) = h.send(method.clone(), &path, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    for action in ["apply", "scope", "restore"] {
        let body = json!({ "id": id, "scope": "all" });
        let path = format!("{VIEW}/{action}");
        let (status, _) = h.write(Method::POST, &path, &support, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action}");
    }
    for path in [archive, format!("{VIEW}/sample")] {
        let request = Request::builder()
            .uri(&path)
            .header(header::AUTHORIZATION, format!("Bearer {owner}"))
            .body(Body::empty())
            .unwrap();
        let response = router(h.state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/zip");
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let (status, view) = upload(&h, &owner, bytes.to_vec()).await;
        assert_eq!(status, StatusCode::OK, "{view}");
    }
    h.db.cleanup().await;
}
