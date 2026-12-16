use super::admin_access::{admin_id, custom, key};
use super::module_hooks::{Seen, install_game, spawn_game};
use super::module_packages::page_get;
use super::*;
use base64::Engine;

const PAGES: &str = "/api/admin/admins/module-pages";

async fn install(h: &Http, owner: &str, id: &str, title: Option<&str>, permission: &str) {
    let mut manifest = json!({
        "format": 1,
        "id": id,
        "name": format!("Модуль {id}"),
        "version": "1.0.0",
        "author": "Студия Пример",
        "webhook": "https://hooks.example.com/events"
    });
    if let Some(title) = title {
        manifest["page"] = json!({
            "url": format!("https://{id}.example.com/admin"),
            "title": title,
            "permission": permission
        });
    }
    let (status, body) = h
        .write(
            Method::POST,
            "/api/admin/ext-modules",
            owner,
            json!({ "manifest": manifest.to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn mark(h: &Http, token: &str, admin: i64, pages: Value) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        &format!("/api/admin/admins/{admin}/module-pages"),
        token,
        json!({ "module_pages": pages }),
    )
    .await
}

async fn marked(h: &Http, owner: &str, admin: i64) -> Option<Value> {
    let (status, list) = h.get("/api/admin/admins", owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    list.as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == admin)
        .unwrap()
        .get("module_pages")
        .cloned()
}

async fn menu(h: &Http, token: &str) -> Value {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["pages"].clone()
}

async fn page_token(h: &Http, token: &str, module: &str) -> (StatusCode, Value) {
    let (status, _, body) = h
        .send(
            Method::POST,
            &format!("/api/admin/ext-modules/{module}/page-token"),
            Some(token),
            None,
        )
        .await;
    (status, body)
}

#[tokio::test]
async fn страницами_модулей_сотрудников_распоряжается_только_владелец_по_сессии() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let admin = h.admin("admin@example.com", AdminRole::Admin).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let reader = h.admin("reader@example.com", AdminRole::ReadOnly).await;
    let (status, list) = h.get(PAGES, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list, json!([]));
    install(&h, &owner, "bonus-game", Some("Бонус-игра"), "marketing").await;
    install(&h, &owner, "shop", Some("Витрина"), "modules").await;
    install(&h, &owner, "quiet", None, "modules").await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/ext-modules/shop",
            &owner,
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, list) = h.get(PAGES, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        list,
        json!([
            {
                "id": "bonus-game",
                "title": "Бонус-игра",
                "name": "Модуль bonus-game",
                "enabled": true,
                "permission": "marketing",
                "permission_title": "Маркетинг"
            },
            {
                "id": "shop",
                "title": "Витрина",
                "name": "Модуль shop",
                "enabled": false,
                "permission": "modules",
                "permission_title": "Модули"
            }
        ])
    );
    let (status, made) = key(&h, &owner, json!(["clients_read", "modules"])).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let integration = made["token"].as_str().unwrap().to_string();
    let target = admin_id(&h, &support).await;
    let view = json!({ "bonus-game": "view" });
    for who in [&admin, &support, &reader, &integration] {
        let (status, body) = h.get(PAGES, who).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, body) = mark(&h, who, target, view.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, _, _) = h.send(Method::GET, PAGES, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let unprocessable = StatusCode::UNPROCESSABLE_ENTITY;
    let not_needed = "Владельцу и администратору страницы модулей и так открыты: галочки не нужны";
    for (id, pages, code, message) in [
        (
            target,
            json!({ "other": "view" }),
            "admins.access",
            "Такого модуля нет: обновите страницу",
        ),
        (
            target,
            json!({ "quiet": "view" }),
            "admins.access",
            "Такого модуля нет: обновите страницу",
        ),
        (
            admin_id(&h, &admin).await,
            view.clone(),
            "admins.access",
            not_needed,
        ),
        (
            admin_id(&h, &owner).await,
            view.clone(),
            "admins.self",
            "Свои права поменять нельзя",
        ),
    ] {
        let (status, body) = mark(&h, &owner, id, pages).await;
        assert_eq!(status, unprocessable, "{body}");
        assert_eq!(body["error"]["code"], code, "{body}");
        assert_eq!(body["error"]["message"], message, "{body}");
    }
    for wrong in [json!({ "bonus-game": "owner" }), json!([]), Value::Null] {
        let (status, body) = mark(&h, &owner, target, wrong).await;
        assert_eq!(status, unprocessable, "{body}");
        assert_eq!(body["error"]["code"], "validation.invalid_body", "{body}");
    }
    let (status, _) = mark(&h, &owner, 999_999, view.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(marked(&h, &owner, target).await, None);
    h.db.cleanup().await;
}

#[tokio::test]
async fn отмеченная_страница_видна_в_меню_сотрудника_и_в_журнале() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    install(&h, &owner, "bonus-game", Some("Бонус-игра"), "marketing").await;
    install(&h, &owner, "shop", Some("Витрина"), "modules").await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let target = admin_id(&h, &support).await;
    let (_, before) = h.get("/api/admin/me", &support).await;
    assert_eq!(before["pages"], json!([]), "{before}");
    assert!(before["admin"].get("module_pages").is_none(), "{before}");
    let (status, body) = page_token(&h, &support, "bonus-game").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, saved) = mark(&h, &owner, target, json!({ "bonus-game": "view" })).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["role"], "support", "{saved}");
    assert_eq!(saved["module_pages"], json!({ "bonus-game": "view" }));
    let (_, after) = h.get("/api/admin/me", &support).await;
    assert_eq!(
        after["pages"],
        json!([{ "id": "bonus-game", "title": "Бонус-игра" }]),
        "{after}"
    );
    assert_eq!(after["permissions"], before["permissions"]);
    assert_eq!(after["menu"], before["menu"]);
    let (status, body) = page_token(&h, &support, "bonus-game").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["title"], "Бонус-игра");
    let (status, _) = page_token(&h, &support, "shop").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for path in [
        "/api/admin/ext-modules",
        "/api/admin/ext-modules/bonus-game",
    ] {
        let (status, _) = h.get(path, &support).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (status, journal) = h.get("/api/admin/audit", &owner).await;
    assert_eq!(status, StatusCode::OK, "{journal}");
    let item = &journal["items"][0];
    assert_eq!(item["action"], "admin.access_changed", "{item}");
    assert_eq!(
        item["changes"],
        json!([{ "label": "Страницы модулей", "before": "—", "after": "Бонус-игра: просмотр" }]),
        "{item}"
    );
    let access = format!("/api/admin/admins/{target}/access");
    let (status, body) = h
        .write(
            Method::PUT,
            &access,
            &owner,
            json!({ "permissions": ["promo"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["role"], "custom", "{body}");
    assert_eq!(body["module_pages"], json!({ "bonus-game": "view" }));
    let both = json!({ "bonus-game": "full", "shop": "view" });
    let (status, body) = h
        .write(
            Method::PUT,
            &access,
            &owner,
            json!({ "permissions": [], "module_pages": both }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["permissions"], json!([]), "{body}");
    assert_eq!(body["module_pages"], both, "{body}");
    assert_eq!(
        menu(&h, &support).await,
        json!([
            { "id": "bonus-game", "title": "Бонус-игра" },
            { "id": "shop", "title": "Витрина" }
        ])
    );
    let (status, body) = h
        .write(
            Method::PUT,
            &access,
            &owner,
            json!({ "permissions": [], "module_pages": {} }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["message"], "Отметьте хотя бы один раздел");
    let (status, _, body) = h
        .send(
            Method::DELETE,
            "/api/admin/ext-modules/bonus-game",
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        marked(&h, &owner, target).await,
        Some(json!({ "shop": "view" }))
    );
    let role = format!("/api/admin/admins/{target}/role");
    let (status, body) = h
        .write(Method::POST, &role, &owner, json!({ "role": "admin" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("module_pages").is_none(), "{body}");
    let (_, journal) = h.get("/api/admin/audit", &owner).await;
    assert_eq!(
        journal["items"][0]["changes"],
        json!([
            { "label": "Роль", "before": "Выборочный доступ", "after": "Администратор" },
            { "label": "Страницы модулей", "before": "Витрина: просмотр", "after": "—" }
        ]),
        "{journal}"
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn новый_сотрудник_сразу_получает_отмеченные_страницы() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    install(&h, &owner, "bonus-game", Some("Бонус-игра"), "marketing").await;
    let full = json!({ "bonus-game": "full" });
    for (email, body) in [
        (
            "support@example.com",
            json!({ "role": "support", "module_pages": full }),
        ),
        (
            "reader@example.com",
            json!({ "role": "read_only", "module_pages": full }),
        ),
        (
            "custom@example.com",
            json!({ "role": "custom", "module_pages": full }),
        ),
    ] {
        let mut body = body;
        body["email"] = json!(email);
        let (status, made) = h
            .write(Method::POST, "/api/admin/admins", &owner, body)
            .await;
        assert_eq!(status, StatusCode::OK, "{email}: {made}");
        assert_eq!(made["admin"]["module_pages"], full, "{email}: {made}");
    }
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/admins",
            &owner,
            json!({ "email": "plain@example.com", "role": "support" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert!(made["admin"].get("module_pages").is_none(), "{made}");
    for (body, message) in [
        (
            json!({ "email": "new@example.com", "role": "admin", "module_pages": full }),
            "Владельцу и администратору страницы модулей и так открыты: галочки не нужны",
        ),
        (
            json!({ "email": "new@example.com", "role": "support", "module_pages": { "other": "view" } }),
            "Такого модуля нет: обновите страницу",
        ),
        (
            json!({ "email": "new@example.com", "role": "custom", "module_pages": {} }),
            "Отметьте хотя бы один раздел",
        ),
    ] {
        let (status, body) = h
            .write(Method::POST, "/api/admin/admins", &owner, body)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["message"], message, "{body}");
    }
    let (_, list) = h.get("/api/admin/admins", &owner).await;
    assert_eq!(list.as_array().unwrap().len(), 5, "{list}");
    h.db.cleanup().await;
}

fn identity(seen: &Seen) -> Value {
    let (_, headers, _) = seen.last();
    let token = headers.get("x-stealthnet-admin").unwrap().to_str().unwrap();
    serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(token.split('.').nth(1).unwrap())
            .unwrap(),
    )
    .unwrap()
}

async fn open(h: &Http, seen: &Seen, url: &str) -> Option<(Value, Value)> {
    let (status, _, body) = page_get(h, Method::GET, url, None).await;
    if status == StatusCode::FORBIDDEN {
        return None;
    }
    assert_eq!(status, StatusCode::OK, "{body}");
    let claims = identity(seen);
    Some((claims["role"].clone(), claims["permissions"].clone()))
}

async fn card_url(h: &Http, token: &str, client: ClientId) -> String {
    let (status, frames) = h
        .get(
            &format!("/api/admin/clients/{}/module-cards", client.0),
            token,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{frames}");
    assert_eq!(frames.as_array().unwrap().len(), 1, "{frames}");
    frames[0]["url"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn модуль_видит_роль_по_галочке_и_перемену_сразу() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let (port, seen) = spawn_game().await;
    let _installed = install_game(&h, &owner, port).await;
    let client = h.client(5_093_118_422).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let target = admin_id(&h, &support).await;
    let own = (
        json!("support"),
        json!(["clients_read", "clients_write", "support"]),
    );
    let read_only = (json!("read_only"), json!(["clients_read", "marketing"]));
    let (status, body) = page_token(&h, &support, "game").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let card = card_url(&h, &support, client).await;
    assert_eq!(open(&h, &seen, &card).await, Some(own.clone()));
    let (status, body) = mark(&h, &owner, target, json!({ "game": "view" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = page_token(&h, &support, "game").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let page = body["url"].as_str().unwrap().to_string();
    assert_eq!(open(&h, &seen, &page).await, Some(read_only.clone()));
    let card = card_url(&h, &support, client).await;
    assert_eq!(open(&h, &seen, &card).await, Some(own.clone()));
    let (status, body) = mark(&h, &owner, target, json!({ "game": "full" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (role, permissions) = open(&h, &seen, &page).await.unwrap();
    assert_eq!(role, "admin");
    let permissions: Vec<&str> = permissions
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    for needed in ["clients_read", "clients_write", "promo", "marketing"] {
        assert!(permissions.contains(&needed), "{permissions:?}");
    }
    assert!(!permissions.contains(&"admins"), "{permissions:?}");
    assert_eq!(open(&h, &seen, &card).await.unwrap().0, "admin");
    let (status, body) = mark(&h, &owner, target, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(open(&h, &seen, &page).await, None);
    assert_eq!(open(&h, &seen, &card).await, Some(own));
    let (status, body) = mark(&h, &owner, target, json!({ "game": "view" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, plain) = custom(
        &h,
        &owner,
        "plain@example.com",
        json!({ "permissions": [], "module_pages": { "game": "view" } }),
    )
    .await;
    assert_eq!(
        menu(&h, &plain).await,
        json!([{ "id": "game", "title": "Бонус-игра" }])
    );
    let (status, _) = h.get("/api/admin/clients", &plain).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, body) = h
        .send(
            Method::DELETE,
            "/api/admin/ext-modules/game",
            Some(&owner),
            Some(json!({ "password": PASSWORD, "erase_data": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(marked(&h, &owner, target).await, None);
    assert_eq!(menu(&h, &plain).await, json!([]));
    assert_eq!(open(&h, &seen, &page).await, None);
    h.db.cleanup().await;
}
