use super::*;
use std::path::PathBuf;

const PAGE_HTML: &str = "<!doctype html><html lang=\"ru\"><head><title></title></head><body><div id=\"root\"></div></body></html>";
const YEAR: &str = "Max-Age=31536000";

struct Site {
    state: AppState,
    dir: PathBuf,
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn site(h: &Http, https: bool) -> Site {
    let dir = std::env::temp_dir().join(format!("sn-gate-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("index.html"), PAGE_HTML).unwrap();
    std::fs::write(dir.join("assets/main-1a2b.js"), "console.log(1)").unwrap();
    let mut state = h.state.clone();
    state.config = Arc::new(ServerConfig {
        web_dir: Some(dir.clone()),
        public_url: https.then(|| "https://vpn.example.com".to_string()),
        ..ServerConfig::default()
    });
    Site { state, dir }
}

type Reply = (StatusCode, HeaderMap, Vec<u8>);

async fn call(
    state: &AppState,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

fn shown(reply: &Reply) -> (StatusCode, Vec<(String, String)>, String) {
    let mut headers: Vec<(String, String)> = reply
        .1
        .iter()
        .filter(|(name, _)| name.as_str() != "x-request-id")
        .map(|(name, value)| {
            (
                name.to_string(),
                value.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    headers.sort();
    (
        reply.0,
        headers,
        String::from_utf8_lossy(&reply.2).into_owned(),
    )
}

fn same(gated: &Reply, missing: &Reply, what: &str) {
    assert_eq!(shown(gated), shown(missing), "{what}");
}

fn text(reply: &Reply) -> String {
    String::from_utf8_lossy(&reply.2).into_owned()
}

fn set_cookies(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

struct Issued {
    name: String,
    value: String,
    link: String,
    cookies: Vec<String>,
}

impl Issued {
    fn cookie(&self) -> String {
        format!("{}={}", self.name, self.value)
    }
}

fn issued(reply: &Reply) -> Issued {
    assert_eq!(reply.0, StatusCode::OK, "{}", text(reply));
    let body: Value = serde_json::from_slice(&reply.2).unwrap();
    assert_eq!(body["enabled"], true);
    let link = body["link"].as_str().unwrap().to_string();
    let (name, value) = link
        .strip_prefix("/admin?")
        .and_then(|query| query.split_once('='))
        .unwrap();
    Issued {
        name: name.to_string(),
        value: value.to_string(),
        link: link.clone(),
        cookies: set_cookies(&reply.1),
    }
}

async fn switch(state: &AppState, action: &str, token: &str, cookie: Option<&str>) -> Reply {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("authorization", bearer.as_str())];
    if let Some(cookie) = cookie {
        headers.push(("cookie", cookie));
    }
    call(
        state,
        Method::POST,
        &format!("/api/admin/settings/admin-link/{action}"),
        &headers,
        Some(json!({ "password": PASSWORD })),
    )
    .await
}

async fn me(state: &AppState, token: &str, cookie: Option<&str>) -> Reply {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("authorization", bearer.as_str())];
    if let Some(cookie) = cookie {
        headers.push(("cookie", cookie));
    }
    call(state, Method::GET, "/api/admin/me", &headers, None).await
}

async fn hidden_me(state: &AppState, token: &str, cookie: Option<&str>, what: &str) {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("authorization", bearer.as_str())];
    if let Some(cookie) = cookie {
        headers.push(("cookie", cookie));
    }
    let gated = call(state, Method::GET, "/api/admin/me", &headers, None).await;
    let missing = call(state, Method::GET, "/api/nonexistent/me", &headers, None).await;
    assert_eq!(gated.0, StatusCode::NOT_FOUND, "{what}");
    same(&gated, &missing, what);
}

async fn hidden_page(state: &AppState, cookie: Option<&str>, what: &str) {
    let headers: Vec<(&str, &str)> = cookie.map(|c| ("cookie", c)).into_iter().collect();
    let gated = call(state, Method::GET, "/admin/clients", &headers, None).await;
    let missing = call(state, Method::GET, "/nonexistent/clients", &headers, None).await;
    assert!(!text(&gated).contains("sn-admin"), "{what}");
    same(&gated, &missing, what);
}

async fn audit_rows(h: &Http) -> Vec<(String, String, Value)> {
    let mut conn = h.services().store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT action, actor_kind, details FROM audit_log WHERE action LIKE 'settings.admin_link%' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn без_куки_админка_и_её_api_отвечают_как_несуществующий_адрес() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let site = site(&h, false);
    let state = &site.state;
    assert_eq!(
        call(state, Method::GET, "/api/admin/me", &[], None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let open = call(state, Method::GET, "/admin", &[], None).await;
    assert!(text(&open).contains("<meta name=\"sn-admin\" content=\"1\">"));
    issued(&switch(state, "enable", &owner, None).await);
    for (gated, missing) in [
        ("/admin", "/nonexistent"),
        ("/admin/", "/nonexistent/"),
        ("/admin/clients/5?tab=pay", "/nonexistent/clients/5?tab=pay"),
        ("/admin/landing-preview", "/nonexistent/landing-preview"),
        ("/admin/report.csv", "/nonexistent/report.csv"),
    ] {
        for method in [Method::GET, Method::HEAD, Method::POST] {
            let a = call(state, method.clone(), gated, &[], None).await;
            let b = call(state, method.clone(), missing, &[], None).await;
            same(&a, &b, &format!("{method} {gated}"));
            assert!(!text(&a).contains("sn-admin"), "{method} {gated}");
        }
    }
    let bearer = format!("Bearer {owner}");
    for (gated, missing) in [
        ("/api/admin/me", "/api/nonexistent/me"),
        ("/api/admin", "/api/nonexistent"),
        (
            "/api/admin/clients?limit=5",
            "/api/nonexistent/clients?limit=5",
        ),
        (
            "/api/admin/m/antibot/state",
            "/api/nonexistent/m/antibot/state",
        ),
    ] {
        for headers in [vec![], vec![("authorization", bearer.as_str())]] {
            let a = call(state, Method::GET, gated, &headers, None).await;
            let b = call(state, Method::GET, missing, &headers, None).await;
            assert_eq!(a.0, StatusCode::NOT_FOUND, "{gated}");
            same(&a, &b, gated);
        }
    }
    let login = json!({ "email": "owner@example.com", "password": PASSWORD });
    let a = call(
        state,
        Method::POST,
        "/api/admin/auth/login",
        &[],
        Some(login.clone()),
    )
    .await;
    let b = call(
        state,
        Method::POST,
        "/api/nonexistent/auth/login",
        &[],
        Some(login),
    )
    .await;
    assert_eq!(a.0, StatusCode::NOT_FOUND);
    same(&a, &b, "вход по паролю");
    let public = call(state, Method::GET, "/api/public/site", &[], None).await;
    assert_eq!(public.0, StatusCode::OK, "{}", text(&public));
    h.db.cleanup().await;
}

#[tokio::test]
async fn с_кукой_пускает_а_с_чужой_нет() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let site = site(&h, false);
    let state = &site.state;
    let on = issued(&switch(state, "enable", &owner, None).await);
    let good = on.cookie();
    assert_eq!(me(state, &owner, Some(&good)).await.0, StatusCode::OK);
    let page = call(
        state,
        Method::GET,
        "/admin/clients",
        &[("cookie", good.as_str())],
        None,
    )
    .await;
    assert_eq!(page.0, StatusCode::OK);
    assert!(text(&page).contains("<meta name=\"sn-admin\" content=\"1\">"));
    let kept = set_cookies(&page.1);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].starts_with(&format!("{good};")), "{kept:?}");
    assert!(kept[0].contains(YEAR));
    let mut wrong_value = on.value.clone().into_bytes();
    wrong_value[0] = if wrong_value[0] == b'A' { b'B' } else { b'A' };
    let wrong_value = format!("{}={}", on.name, String::from_utf8(wrong_value).unwrap());
    for cookie in [
        wrong_value,
        format!("zzzzzzzzzz={}", on.value),
        format!("{}=", on.name),
        format!("{}x", good),
        format!("{}={}", on.name, &on.value[..on.value.len() - 1]),
    ] {
        hidden_me(state, &owner, Some(&cookie), &cookie).await;
        hidden_page(state, Some(&cookie), &cookie).await;
    }
    hidden_me(state, &owner, None, "без куки").await;
    hidden_page(state, None, "без куки").await;
    h.db.cleanup().await;
}

#[tokio::test]
async fn ссылка_ставит_куку_и_уводит_на_тот_же_адрес_без_параметра() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let site = site(&h, true);
    let state = &site.state;
    let on = issued(&switch(state, "enable", &owner, None).await);
    let expected = format!(
        "{}; Path=/; HttpOnly; SameSite=Lax; {YEAR}; Secure",
        on.cookie()
    );
    assert!(on.cookies.contains(&expected), "{:?}", on.cookies);
    for (path, target) in [
        (on.link.clone(), "/admin".to_string()),
        (
            format!("/admin/clients/7?tab=pay&{}&q=1", on.cookie()),
            "/admin/clients/7?tab=pay&q=1".to_string(),
        ),
        (format!("//admin?{}", on.cookie()), "/admin".to_string()),
    ] {
        for method in [Method::GET, Method::HEAD] {
            let (status, headers, _) = call(state, method.clone(), &path, &[], None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{method} {path}");
            assert_eq!(headers[header::LOCATION], target.as_str());
            assert_eq!(set_cookies(&headers), vec![expected.clone()]);
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
        }
    }
    let wrong = format!("/admin?{}=AAAA{}", on.name, &on.value[4..]);
    let gated = call(state, Method::GET, &wrong, &[], None).await;
    let missing = call(
        state,
        Method::GET,
        &format!("/nonexistent?{}=AAAA{}", on.name, &on.value[4..]),
        &[],
        None,
    )
    .await;
    same(&gated, &missing, "чужая ссылка");
    let api = call(
        state,
        Method::GET,
        &format!("/api/admin/me?{}", on.cookie()),
        &[],
        None,
    )
    .await;
    assert_eq!(api.0, StatusCode::NOT_FOUND);
    assert!(set_cookies(&api.1).is_empty());
    h.db.cleanup().await;
}

#[tokio::test]
async fn смена_ссылки_отзывает_старую_куку() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let site = site(&h, false);
    let state = &site.state;
    let first = issued(&switch(state, "enable", &owner, None).await);
    let old = first.cookie();
    let next = issued(&switch(state, "rotate", &owner, Some(&old)).await);
    assert_ne!(next.name, first.name);
    assert_ne!(next.value, first.value);
    assert!(
        next.cookies
            .iter()
            .any(|c| c.starts_with(&format!("{}=;", first.name)) && c.contains("Max-Age=0")),
        "{:?}",
        next.cookies
    );
    assert!(
        next.cookies
            .iter()
            .any(|c| c.starts_with(&format!("{};", next.cookie())) && c.contains(YEAR)),
        "{:?}",
        next.cookies
    );
    hidden_me(state, &owner, Some(&old), "старая кука").await;
    hidden_page(state, Some(&old), "старая кука").await;
    let gated = call(state, Method::GET, &first.link, &[], None).await;
    let missing = call(
        state,
        Method::GET,
        &first.link.replacen("/admin", "/nonexistent", 1),
        &[],
        None,
    )
    .await;
    same(&gated, &missing, "старая ссылка");
    assert_eq!(
        me(state, &owner, Some(&next.cookie())).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(state, Method::GET, &next.link, &[], None).await.0,
        StatusCode::SEE_OTHER
    );
    let off = switch(state, "disable", &owner, Some(&next.cookie())).await;
    assert_eq!(off.0, StatusCode::OK, "{}", text(&off));
    let body: Value = serde_json::from_slice(&off.2).unwrap();
    assert_eq!(body["enabled"], false);
    assert!(
        set_cookies(&off.1)
            .iter()
            .any(|c| c.starts_with(&format!("{}=;", next.name)) && c.contains("Max-Age=0"))
    );
    assert_eq!(me(state, &owner, None).await.0, StatusCode::OK);
    let open = call(state, Method::GET, "/admin", &[], None).await;
    assert!(text(&open).contains("sn-admin"));
    let actions: Vec<String> = audit_rows(&h).await.into_iter().map(|r| r.0).collect();
    assert_eq!(
        actions,
        [
            "settings.admin_link_on",
            "settings.admin_link_rotated",
            "settings.admin_link_off"
        ]
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключ_api_работает_без_куки() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Выгрузка", "permissions": ["clients_read"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let token = created["token"].as_str().unwrap().to_string();
    let id = created["key"]["id"].as_i64().unwrap();
    let site = site(&h, false);
    let state = &site.state;
    let on = issued(&switch(state, "enable", &owner, None).await);
    let key = format!("Bearer {token}");
    let clients = call(
        state,
        Method::GET,
        "/api/admin/clients?limit=5",
        &[("authorization", key.as_str())],
        None,
    )
    .await;
    assert_eq!(clients.0, StatusCode::OK, "{}", text(&clients));
    let page = call(
        state,
        Method::GET,
        "/admin",
        &[("authorization", key.as_str())],
        None,
    )
    .await;
    assert!(!text(&page).contains("sn-admin"));
    let fake = format!("Bearer snk_{}", "0".repeat(48));
    let a = call(
        state,
        Method::GET,
        "/api/admin/clients?limit=5",
        &[("authorization", fake.as_str())],
        None,
    )
    .await;
    let b = call(
        state,
        Method::GET,
        "/api/nonexistent/clients?limit=5",
        &[("authorization", fake.as_str())],
        None,
    )
    .await;
    same(&a, &b, "выдуманный ключ");
    let refused = call(
        state,
        Method::GET,
        "/api/admin/settings/admin-link",
        &[("authorization", key.as_str())],
        None,
    )
    .await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", text(&refused));
    let own = format!("Bearer {owner}");
    let cookie = on.cookie();
    let revoked = call(
        state,
        Method::POST,
        &format!("/api/admin/api-keys/{id}/revoke"),
        &[("authorization", own.as_str()), ("cookie", cookie.as_str())],
        None,
    )
    .await;
    assert_eq!(revoked.0, StatusCode::OK, "{}", text(&revoked));
    let a = call(
        state,
        Method::GET,
        "/api/admin/clients?limit=5",
        &[("authorization", key.as_str())],
        None,
    )
    .await;
    let b = call(
        state,
        Method::GET,
        "/api/nonexistent/clients?limit=5",
        &[("authorization", key.as_str())],
        None,
    )
    .await;
    same(&a, &b, "отозванный ключ");
    h.db.cleanup().await;
}

#[tokio::test]
async fn включение_не_запирает_включившего() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let site = site(&h, false);
    let state = &site.state;
    let own = format!("Bearer {owner}");
    let view = call(
        state,
        Method::GET,
        "/api/admin/settings/admin-link",
        &[("authorization", own.as_str())],
        None,
    )
    .await;
    assert_eq!(view.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&view.2).unwrap(),
        json!({ "enabled": false, "since": null, "by": null })
    );
    let refused = switch(state, "enable", &support, None).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN, "{}", text(&refused));
    let wrong = call(
        state,
        Method::POST,
        "/api/admin/settings/admin-link/enable",
        &[("authorization", own.as_str())],
        Some(json!({ "password": "не тот пароль" })),
    )
    .await;
    assert_eq!(
        wrong.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        text(&wrong)
    );
    assert!(set_cookies(&wrong.1).is_empty());
    assert_eq!(me(state, &owner, None).await.0, StatusCode::OK);
    let not_on = switch(state, "rotate", &owner, None).await;
    assert_eq!(not_on.0, StatusCode::UNPROCESSABLE_ENTITY);
    let on = issued(&switch(state, "enable", &owner, None).await);
    let cookie = on.cookie();
    assert_eq!(me(state, &owner, Some(&cookie)).await.0, StatusCode::OK);
    let page = call(
        state,
        Method::GET,
        "/admin/settings/admins",
        &[("cookie", cookie.as_str())],
        None,
    )
    .await;
    assert!(text(&page).contains("sn-admin"));
    hidden_me(state, &support, None, "другой администратор без ссылки").await;
    assert_eq!(me(state, &support, Some(&cookie)).await.0, StatusCode::OK);
    let view = call(
        state,
        Method::GET,
        "/api/admin/settings/admin-link",
        &[("authorization", own.as_str()), ("cookie", cookie.as_str())],
        None,
    )
    .await;
    let view: Value = serde_json::from_slice(&view.2).unwrap();
    assert_eq!(view["enabled"], true);
    assert_eq!(view["by"], "owner@example.com");
    assert!(view["since"].is_string());
    assert!(view.get("link").is_none());
    assert!(!view.to_string().contains(&on.value));
    let again = switch(state, "enable", &owner, Some(&cookie)).await;
    assert_eq!(again.0, StatusCode::UNPROCESSABLE_ENTITY);
    let rows = audit_rows(&h).await;
    assert_eq!(
        rows,
        vec![(
            "settings.admin_link_on".to_string(),
            "admin".to_string(),
            json!({})
        )]
    );
    let stored: String = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_scalar("SELECT value::text FROM settings WHERE key = 'core.admin_link'")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert!(stored.contains(&on.name));
    assert!(!stored.contains(&on.value));
    h.db.cleanup().await;
}

#[tokio::test]
async fn команда_на_сервере_возвращает_доступ() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let site = site(&h, false);
    let state = &site.state;
    let lost = issued(&switch(state, "enable", &owner, None).await);
    let server = services(h.db.store.clone());
    let renewed = server.admin_link().renew_on_server().await.unwrap();
    assert_eq!(renewed.replaced.as_deref(), Some(lost.name.as_str()));
    h.services().reload().await.unwrap();
    hidden_me(state, &owner, Some(&lost.cookie()), "потерянная ссылка").await;
    let (status, headers, _) = call(state, Method::GET, &renewed.path(), &[], None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let fresh = format!("{}={}", renewed.name, renewed.value);
    assert!(set_cookies(&headers)[0].starts_with(&format!("{fresh};")));
    assert_eq!(me(state, &owner, Some(&fresh)).await.0, StatusCode::OK);
    assert!(server.admin_link().disable_on_server().await.unwrap());
    h.services().reload().await.unwrap();
    assert_eq!(me(state, &owner, None).await.0, StatusCode::OK);
    assert!(text(&call(state, Method::GET, "/admin", &[], None).await).contains("sn-admin"));
    assert!(!server.admin_link().disable_on_server().await.unwrap());
    let again = server.admin_link().renew_on_server().await.unwrap();
    assert!(again.replaced.is_none());
    h.services().reload().await.unwrap();
    hidden_me(state, &owner, None, "включено командой").await;
    let rows = audit_rows(&h).await;
    let via = json!({ "via": "команда на сервере" });
    assert_eq!(
        rows,
        vec![
            (
                "settings.admin_link_on".to_string(),
                "admin".to_string(),
                json!({})
            ),
            (
                "settings.admin_link_rotated".to_string(),
                "system".to_string(),
                via.clone()
            ),
            (
                "settings.admin_link_off".to_string(),
                "system".to_string(),
                via.clone()
            ),
            (
                "settings.admin_link_on".to_string(),
                "system".to_string(),
                via
            ),
        ]
    );
    h.db.cleanup().await;
}
