use super::*;
use std::borrow::Cow;

type AdminRow = (i64, String, Vec<String>, Option<Vec<i64>>);
type AdminWithSums = (i64, String, Vec<String>, Option<Vec<i64>>, bool);
type OldAdmin<'a> = (&'a str, &'a str, &'a [&'a str], Option<Vec<i64>>);

const SECTIONS: [(&str, &str); 7] = [
    ("broadcast", "/api/admin/m/broadcast/broadcasts"),
    ("promo", "/api/admin/m/promo/codes"),
    ("promolinks", "/api/admin/m/promolinks/links"),
    ("gifts", "/api/admin/m/gifts/gifts"),
    ("contests", "/api/admin/m/contests/contests"),
    ("roulette", "/api/admin/m/roulette/settings"),
    ("utm", "/api/admin/m/utm/links"),
];

const CORE: [&str; 6] = [
    "/api/admin/clients",
    "/api/admin/payments",
    "/api/admin/dashboard",
    "/api/admin/admins",
    "/api/admin/audit",
    "/api/admin/api-keys",
];

pub(super) async fn access_http_on(db: TestDb) -> Http {
    access_http_env(db, EnvFallbacks::default()).await
}

async fn access_http_env(db: TestDb, env: EnvFallbacks) -> Http {
    let clock = Arc::new(FixedClock::new(start()));
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::builtin()),
        modules: Arc::new(ModuleRegistry::new(sn_modules::catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: clock.clone(),
        env,
    });
    services.reload().await.unwrap();
    Http {
        db,
        state: AppState::new(ServerConfig::default(), services),
        clock,
        remna: Arc::new(FakeRemnawave::new()),
    }
}

pub(super) async fn access_http() -> Option<Http> {
    Some(access_http_on(test_store().await?).await)
}

pub(super) async fn enable(h: &Http, owner: &str, modules: &[&str]) {
    for module in modules {
        let (status, body) = h
            .write(
                Method::PATCH,
                &format!("/api/admin/modules/{module}"),
                owner,
                json!({ "enabled": true }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{module}: {body}");
    }
}

fn all_sections() -> Vec<&'static str> {
    SECTIONS.iter().map(|(module, _)| *module).collect()
}

pub(super) async fn admin_id(h: &Http, token: &str) -> i64 {
    let (status, me) = h.get("/api/admin/me", token).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    me["admin"]["admin_id"].as_i64().unwrap()
}

pub(super) async fn custom(h: &Http, owner: &str, email: &str, access: Value) -> (i64, String) {
    let token = h.admin(email, AdminRole::Custom).await;
    let id = admin_id(h, &token).await;
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            owner,
            access,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (id, token)
}

pub(super) async fn utm_link(
    h: &Http,
    owner: &str,
    title: &str,
    source: &str,
    campaign: &str,
) -> i64 {
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/m/utm/links",
            owner,
            json!({ "title": title, "source": source, "campaign": campaign }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["id"].as_i64().unwrap()
}

pub(super) fn link_ids(page: &Value) -> Vec<i64> {
    page["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["link"]["id"].as_i64().unwrap())
        .collect()
}

pub(super) async fn key(h: &Http, token: &str, permissions: Value) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        "/api/admin/api-keys",
        token,
        json!({ "name": "Интеграция", "permissions": permissions, "expires_in_days": 30, "password": PASSWORD }),
    )
    .await
}

#[tokio::test]
async fn каждое_новое_право_открывает_только_свой_раздел() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &all_sections()).await;
    for (_, path) in SECTIONS {
        let (status, body) = h.get(path, &owner).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
    for (n, (permission, own)) in SECTIONS.iter().enumerate() {
        let (_, token) = custom(
            &h,
            &owner,
            &format!("part{n}@example.com"),
            json!({ "permissions": [permission] }),
        )
        .await;
        for (_, path) in SECTIONS {
            let (status, body) = h.get(path, &token).await;
            let expected = if path == *own {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            };
            assert_eq!(status, expected, "{permission} → {path}: {body}");
        }
        for path in CORE {
            let (status, body) = h.get(path, &token).await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{permission} → {path}: {body}"
            );
        }
        let (status, me) = h.get("/api/admin/me", &token).await;
        assert_eq!(status, StatusCode::OK, "{me}");
        assert_eq!(me["permissions"], json!([permission]), "{me}");
        assert_eq!(me["admin"]["role"], "custom", "{me}");
        let menu: Vec<&str> = me["menu"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["module"].as_str().unwrap())
            .collect();
        let expected: &[&str] = if matches!(*permission, "promolinks" | "roulette") {
            &[]
        } else {
            &[permission]
        };
        assert_eq!(menu, expected, "{me}");
        let (status, badges) = h.get("/api/admin/badges", &token).await;
        assert_eq!(status, StatusCode::OK, "{badges}");
        assert_eq!(badges, json!({ "support": 0, "money": 0 }));
    }
}

#[tokio::test]
async fn маркетинг_и_прежние_роли_открывают_разделы_как_раньше() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &all_sections()).await;
    let admin = h.admin("admin@example.com", AdminRole::Admin).await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let reader = h.admin("reader@example.com", AdminRole::ReadOnly).await;
    let (status, created) = key(&h, &owner, json!(["marketing"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["key"]["permissions"], json!(["marketing"]));
    let marketing = created["token"].as_str().unwrap().to_string();
    let (status, created) = key(&h, &owner, json!(["promo"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let promo = created["token"].as_str().unwrap().to_string();
    for (_, path) in SECTIONS {
        for token in [&admin, &marketing] {
            let (status, body) = h.get(path, token).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
        }
        for token in [&support, &reader] {
            let (status, body) = h.get(path, token).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        }
        let (status, body) = h.get(path, &promo).await;
        let expected = if path == "/api/admin/m/promo/codes" {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(status, expected, "{path}: {body}");
    }
    let (_, me) = h.get("/api/admin/me", &admin).await;
    let permissions = me["permissions"].as_array().unwrap();
    for part in all_sections() {
        assert!(permissions.contains(&json!(part)), "{part}: {me}");
    }
    let (_, me) = h.get("/api/admin/me", &support).await;
    assert_eq!(
        me["permissions"],
        json!(["clients_read", "clients_write", "support"])
    );
}

#[tokio::test]
async fn выборочный_доступ_не_даёт_управлять_администраторами_и_расширять_себе_права() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let owner_id = admin_id(&h, &owner).await;
    let (id, ads) = custom(
        &h,
        &owner,
        "ads@example.com",
        json!({ "permissions": ["utm", "settings"] }),
    )
    .await;
    let attempts = [
        (
            Method::PUT,
            format!("/api/admin/admins/{id}/access"),
            json!({ "permissions": ["utm", "settings", "money"] }),
        ),
        (
            Method::PUT,
            format!("/api/admin/admins/{owner_id}/access"),
            json!({ "permissions": ["utm"] }),
        ),
        (
            Method::POST,
            format!("/api/admin/admins/{id}/role"),
            json!({ "role": "owner" }),
        ),
        (
            Method::POST,
            format!("/api/admin/admins/{owner_id}/role"),
            json!({ "role": "support" }),
        ),
        (
            Method::POST,
            "/api/admin/admins".to_string(),
            json!({ "email": "friend@example.com", "role": "admin" }),
        ),
        (
            Method::POST,
            "/api/admin/admins".to_string(),
            json!({ "email": "friend@example.com", "role": "custom", "permissions": ["money"] }),
        ),
        (
            Method::POST,
            format!("/api/admin/admins/{id}/audit-log"),
            json!({ "on": true }),
        ),
        (
            Method::POST,
            format!("/api/admin/admins/{owner_id}/disable"),
            json!({}),
        ),
        (
            Method::POST,
            format!("/api/admin/admins/{owner_id}/password"),
            json!({}),
        ),
    ];
    for (method, path, body) in attempts {
        let (status, reply) = h.write(method, &path, &ads, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
    }
    let (status, reply) = h.get("/api/admin/admins/utm-links", &ads).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{reply}");
    let (status, reply) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["utm", "admins"] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert_eq!(reply["error"]["code"], "admins.access");
    let (status, reply) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{owner_id}/access"),
            &owner,
            json!({ "permissions": ["utm"] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert_eq!(reply["error"]["code"], "admins.self");
    for wider in [
        json!(["money"]),
        json!(["marketing"]),
        json!(["utm", "promo"]),
    ] {
        let (status, reply) = key(&h, &ads, wider.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{wider}: {reply}");
        assert_eq!(reply["error"]["code"], "api_keys.permissions");
    }
    let (status, created) = key(&h, &ads, json!(["utm"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let token = created["token"].as_str().unwrap().to_string();
    let (status, _) = h.get("/api/admin/m/utm/links", &token).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = h.get("/api/admin/admins", &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(me["permissions"], json!(["settings", "utm"]), "{me}");
    {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query("UPDATE admins SET permissions = '{utm,admins}' WHERE id = $1")
            .bind(id)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let (status, _) = h.get("/api/admin/admins", &ads).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(me["permissions"], json!(["utm"]), "{me}");
}

#[tokio::test]
async fn выборочный_доступ_проверяется_пишется_в_журнал_и_снимается_сменой_роли() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let first = utm_link(&h, &owner, "Зима", "tiktok", "winter").await;
    let second = utm_link(&h, &owner, "Весна", "vk", "spring").await;
    let wrong = [
        (
            json!({ "email": "a@example.com", "role": "custom", "permissions": [] }),
            "Отметьте хотя бы один раздел",
        ),
        (
            json!({ "email": "a@example.com", "role": "custom" }),
            "Отметьте хотя бы один раздел",
        ),
        (
            json!({ "email": "a@example.com", "role": "support", "permissions": ["utm"] }),
            "Разделы отмечаются только для роли «Выборочный доступ»",
        ),
        (
            json!({ "email": "a@example.com", "role": "custom", "permissions": ["admins"] }),
            "Управлять администраторами может только владелец",
        ),
        (
            json!({ "email": "a@example.com", "role": "custom", "permissions": ["promo"], "utm_links": [first] }),
            "Ссылки выбираются вместе с правом «UTM-метки»",
        ),
        (
            json!({ "email": "a@example.com", "role": "custom", "permissions": ["utm"], "utm_links": [] }),
            "Отметьте хотя бы одну ссылку",
        ),
        (
            json!({ "email": "a@example.com", "role": "custom", "permissions": ["utm"], "utm_links": [second + 1000] }),
            "Такой ссылки нет: обновите страницу",
        ),
    ];
    for (body, message) in wrong {
        let (status, reply) = h
            .write(Method::POST, "/api/admin/admins", &owner, body.clone())
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {reply}");
        assert_eq!(reply["error"]["code"], "admins.access", "{reply}");
        assert_eq!(reply["error"]["message"], message, "{reply}");
    }
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/admins",
            &owner,
            json!({ "email": "ads@example.com", "role": "custom", "permissions": ["promo", "broadcast", "promo"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["admin"]["role"], "custom");
    assert_eq!(made["admin"]["permissions"], json!(["broadcast", "promo"]));
    assert!(made["admin"].get("utm_links").is_none(), "{made}");
    let id = made["admin"]["id"].as_i64().unwrap();
    let path = format!("/api/admin/admins/{id}/access");
    let narrow = json!({ "permissions": ["utm"], "utm_links": [second, first, second] });
    let (status, view) = h.write(Method::PUT, &path, &owner, narrow.clone()).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["permissions"], json!(["utm"]));
    assert_eq!(view["utm_links"], json!([first, second]));
    let (status, _) = h.write(Method::PUT, &path, &owner, narrow).await;
    assert_eq!(status, StatusCode::OK);
    let (status, page) = h
        .get("/api/admin/audit?action=admin.access_changed", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{page}");
    assert_eq!(items[0]["title"], "Изменён доступ администратора");
    assert_eq!(items[0]["target"]["label"], "ads@example.com");
    let changes: Vec<(String, String, String)> = items[0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["label"].as_str().unwrap().to_string(),
                c["before"].as_str().unwrap().to_string(),
                c["after"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        vec![
            (
                "Права".to_string(),
                "Рассылки, Промокоды".to_string(),
                "UTM-метки".to_string()
            ),
            (
                "Ссылки UTM-меток".to_string(),
                "—".to_string(),
                format!("№{first}, №{second}")
            ),
        ]
    );
    let (status, page) = h.get("/api/admin/audit?action=admin.created", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let created: Vec<&Value> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["target"]["label"] == "ads@example.com")
        .collect();
    assert_eq!(created.len(), 1, "{page}");
    let (status, reply) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/role"),
            &owner,
            json!({ "role": "custom" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/role"),
            &owner,
            json!({ "role": "support" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["role"], "support");
    assert!(view.get("permissions").is_none(), "{view}");
    assert!(view.get("utm_links").is_none(), "{view}");
    let stored: (String, Vec<String>, Option<Vec<i64>>) = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_as("SELECT role, permissions, utm_links FROM admins WHERE id = $1")
            .bind(id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(stored, ("support".to_string(), Vec::new(), None));
    let (status, reply) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/role"),
            &owner,
            json!({ "role": "custom" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert_eq!(reply["error"]["code"], "admins.access");
    let (status, view) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "permissions": ["marketing", "clients_read"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["role"], "custom");
    assert_eq!(
        view["permissions"],
        json!([
            "clients_read",
            "broadcast",
            "promo",
            "promolinks",
            "gifts",
            "contests",
            "roulette",
            "utm"
        ])
    );
    let (status, list) = h.get("/api/admin/admins/utm-links", &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let ids: Vec<i64> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [second, first]);
    assert_eq!(list[0]["title"], "Весна");
    assert_eq!(list[0]["archived"], false, "{list}");
    let (status, moved) = h
        .write(
            Method::POST,
            &format!("/api/admin/m/utm/links/{second}/archive"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let (status, list) = h.get("/api/admin/admins/utm-links", &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let rows: Vec<(i64, bool)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["id"].as_i64().unwrap(), l["archived"].as_bool().unwrap()))
        .collect();
    assert_eq!(rows, [(first, false), (second, true)]);
}

#[tokio::test]
async fn рекламщик_и_его_ключ_видят_только_выбранные_ссылки() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let first = utm_link(&h, &owner, "Зима", "tiktok", "winter").await;
    let second = utm_link(&h, &owner, "Весна", "vk", "spring").await;
    let (id, ads) = custom(
        &h,
        &owner,
        "ads@example.com",
        json!({ "permissions": ["utm", "settings"], "utm_links": [first] }),
    )
    .await;
    let (status, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["admin"]["utm_links"], json!([first]), "{me}");
    let (status, created) = key(&h, &ads, json!(["utm"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let token = created["token"].as_str().unwrap().to_string();
    for who in [&ads, &token] {
        let (status, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page), [first], "{page}");
        assert_eq!(page["stray"], json!([]), "{page}");
        let (status, _) = h.get("/api/admin/m/utm/report", who).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        for (method, path) in [
            (Method::POST, "/api/admin/m/utm/links".to_string()),
            (Method::PUT, format!("/api/admin/m/utm/links/{first}")),
            (
                Method::POST,
                format!("/api/admin/m/utm/links/{second}/archive"),
            ),
            (Method::DELETE, format!("/api/admin/m/utm/links/{first}")),
        ] {
            let (status, reply) = h
                .write(
                    method,
                    &path,
                    who,
                    json!({ "title": "Своя", "source": "ads", "campaign": "own" }),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
    }
    let (status, page) = h.get("/api/admin/m/utm/links", &owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link_ids(&page).len(), 2, "{page}");
    let (status, view) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["utm", "settings"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view.get("utm_links").is_none(), "{view}");
    for who in [&ads, &token] {
        let (status, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page).len(), 2, "{page}");
        let (status, _) = h.get("/api/admin/m/utm/report", who).await;
        assert_eq!(status, StatusCode::OK);
    }
    let third = utm_link(&h, &ads, "Осень", "ads", "autumn").await;
    assert!(third > second);
    let (status, view) = h
        .write(
            Method::PUT,
            &format!("/api/admin/admins/{id}/access"),
            &owner,
            json!({ "permissions": ["promo"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    for who in [&ads, &token] {
        let (status, _) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn старые_администраторы_после_обновления_без_скрытых_прав() {
    let Some(db) = sn_store::testing::empty_test_store().await else {
        return;
    };
    let before = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            sn_store::MIGRATOR
                .iter()
                .filter(|m| m.version < 1100)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    before.run(db.store.pool()).await.unwrap();
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    let admins: [(&str, &str, &[&str]); 5] = [
        ("owner@example.com", "owner", &[]),
        ("admin@example.com", "admin", &["remna_sync", "audit_log"]),
        ("support@example.com", "support", &[]),
        ("reader@example.com", "readonly", &["marketing"]),
        ("helper@example.com", "support", &["marketing", "money"]),
    ];
    let mut ids = Vec::new();
    for (email, role, permissions) in admins {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO admins (email, password_hash, role, permissions) \
             VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(email)
        .bind(&hash)
        .bind(role)
        .bind(permissions)
        .fetch_one(db.store.pool())
        .await
        .unwrap();
        ids.push(id);
    }
    let keys: [(i64, &[&str]); 5] = [
        (ids[1], &["marketing", "clients_read"]),
        (ids[4], &["marketing"]),
        (ids[2], &["support"]),
        (ids[1], &["clients_write", "money"]),
        (ids[1], &["clients_write"]),
    ];
    let mut tokens = Vec::new();
    for (n, (owner, permissions)) in keys.into_iter().enumerate() {
        let token = format!("snk_{n:048}");
        sqlx::query(
            "INSERT INTO api_keys (name, token_prefix, token_hash, permissions, created_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(format!("Ключ {n}"))
        .bind(&token[..12])
        .bind(sn_services::auth::token_hash(&token))
        .bind(permissions)
        .bind(owner)
        .execute(db.store.pool())
        .await
        .unwrap();
        tokens.push(token);
    }
    let mut keys_want: Vec<(i64, Vec<String>)> =
        sqlx::query_as("SELECT id, permissions FROM api_keys ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    db.store.migrate().await.unwrap();
    let admins_after: Vec<AdminRow> =
        sqlx::query_as("SELECT id, role, permissions, utm_links FROM admins ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    let keys_after: Vec<(i64, Vec<String>)> =
        sqlx::query_as("SELECT id, permissions FROM api_keys ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    let row = |n: usize, role: &str, permissions: &[&str]| -> AdminRow {
        let permissions = permissions.iter().map(|p| p.to_string()).collect();
        (ids[n], role.to_string(), permissions, None)
    };
    assert_eq!(
        admins_after,
        [
            row(0, "owner", &[]),
            row(1, "admin", &["remna_sync", "audit_log"]),
            row(2, "support", &[]),
            row(
                3,
                "custom",
                &[
                    "broadcast",
                    "clients_read",
                    "contests",
                    "gifts",
                    "promo",
                    "promolinks",
                    "roulette",
                    "utm",
                ],
            ),
            row(4, "support", &[]),
        ]
    );
    let changed: Vec<(i64, Value)> = sqlx::query_as(
        "SELECT entity_id, details FROM audit_log \
         WHERE action = 'admin.access_changed' AND actor_kind = 'system' ORDER BY entity_id",
    )
    .fetch_all(db.store.pool())
    .await
    .unwrap();
    assert_eq!(
        changed.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [ids[3], ids[4]]
    );
    assert_eq!(
        changed[1].1,
        json!({
            "from": { "role": "support", "permissions": ["marketing", "money"], "utm_links": null },
            "to": { "role": "support", "permissions": [], "utm_links": null },
        })
    );
    keys_want[3].1.push("clients_delete".into());
    assert_eq!(keys_after, keys_want);
    let h = access_http_on(db).await;
    let owner = h.login("owner@example.com").await;
    enable(&h, &owner, &all_sections()).await;
    let parts = [
        "broadcast",
        "promo",
        "promolinks",
        "gifts",
        "contests",
        "roulette",
        "utm",
    ];
    let with_parts = |old: &[&str]| -> Vec<String> {
        let mut all: Vec<String> = old.iter().map(|p| p.to_string()).collect();
        if old.contains(&"marketing") {
            all.extend(parts.iter().map(|p| p.to_string()));
        }
        all
    };
    let expected: [(&str, Vec<String>); 5] = [
        (
            "owner@example.com",
            with_parts(&[
                "clients_read",
                "clients_write",
                "money",
                "refunds",
                "tariffs",
                "infrastructure",
                "support",
                "marketing",
                "modules",
                "settings",
                "admins",
                "clients_login",
                "remna_sync",
                "backups",
                "audit_log",
                "bot_management",
                "clients_export",
                "clients_delete",
                "discounts",
                "balance",
                "clients_finance",
                "clients_disconnect",
                "withdrawals",
            ]),
        ),
        (
            "admin@example.com",
            with_parts(&[
                "clients_read",
                "clients_write",
                "clients_delete",
                "money",
                "refunds",
                "tariffs",
                "infrastructure",
                "support",
                "marketing",
                "modules",
                "settings",
                "clients_login",
                "remna_sync",
                "audit_log",
                "discounts",
                "balance",
                "clients_finance",
                "clients_disconnect",
                "withdrawals",
            ]),
        ),
        (
            "support@example.com",
            with_parts(&["clients_read", "clients_write", "support"]),
        ),
        (
            "reader@example.com",
            with_parts(&["clients_read", "marketing"]),
        ),
        (
            "helper@example.com",
            with_parts(&["clients_read", "clients_write", "support"]),
        ),
    ];
    let mut sessions = Vec::new();
    for (email, permissions) in &expected {
        let token = h.login(email).await;
        let (status, me) = h.get("/api/admin/me", &token).await;
        assert_eq!(status, StatusCode::OK, "{me}");
        let mut got: Vec<String> = me["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap().to_string())
            .collect();
        let mut want = permissions.clone();
        got.sort();
        want.sort();
        assert_eq!(got, want, "{email}");
        assert!(me["admin"].get("utm_links").is_none(), "{email}: {me}");
        sessions.push(token);
    }
    for (_, path) in SECTIONS {
        for (n, token) in sessions.iter().enumerate() {
            let (status, body) = h.get(path, token).await;
            let expected = if n == 2 || n == 4 {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::OK
            };
            assert_eq!(status, expected, "{} → {path}: {body}", admins[n].0);
        }
        for (n, token) in tokens.iter().enumerate() {
            let (status, body) = h.get(path, token).await;
            let expected = if n == 0 {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            };
            assert_eq!(status, expected, "ключ {n} → {path}: {body}");
        }
    }
    let (status, _) = h.get("/api/admin/clients", &tokens[0]).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = h.get("/api/admin/clients", &tokens[1]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (n, expected) in [(3, StatusCode::OK), (4, StatusCode::FORBIDDEN)] {
        let (status, body) = h
            .write(
                Method::POST,
                "/api/admin/clients/bulk-delete/preview",
                &tokens[n],
                json!({ "ids": [1] }),
            )
            .await;
        assert_eq!(status, expected, "ключ {n}: {body}");
    }
    let (status, list) = h.get("/api/admin/admins", &sessions[0]).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    for admin in list.as_array().unwrap() {
        assert_eq!(
            admin.get("permissions").is_some(),
            admin["role"] == "custom",
            "{admin}"
        );
        assert!(admin.get("utm_links").is_none(), "{admin}");
    }
}

#[tokio::test]
async fn адрес_сайта_для_utm_берётся_из_env_когда_в_базе_пусто() {
    let Some(db) = test_store().await else { return };
    let h = access_http_env(
        db,
        EnvFallbacks {
            public_url: Some("https://vpn.example.com/".into()),
            ..EnvFallbacks::default()
        },
    )
    .await;
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let (status, page) = h.get("/api/admin/m/utm/links", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["site"], "https://vpn.example.com", "{page}");
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.settings()
            .set(keys::PUBLIC_URL, &json!("https://panel.example.org/"), None)
            .await
            .unwrap();
    }
    let (_, page) = h.get("/api/admin/m/utm/links", &owner).await;
    assert_eq!(page["site"], "https://panel.example.org", "{page}");
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let (status, page) = h.get("/api/admin/m/utm/links", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page["site"].is_null(), "{page}");
}

#[tokio::test]
async fn галочка_сумм_открывает_суммы_только_по_своим_ссылкам() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/m/utm/links",
            &owner,
            json!({ "title": "Зима", "source": "tiktok", "campaign": "winter", "budget": 100_000 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let first = made["id"].as_i64().unwrap();
    let second = utm_link(&h, &owner, "Весна", "vk", "spring").await;
    let (id, ads) = custom(
        &h,
        &owner,
        "ads@example.com",
        json!({ "permissions": ["utm", "settings"], "utm_links": [first] }),
    )
    .await;
    let (_, me) = h.get("/api/admin/me", &ads).await;
    assert!(me["admin"].get("utm_sums").is_none(), "{me}");
    let (status, created) = key(&h, &ads, json!(["utm"])).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let token = created["token"].as_str().unwrap().to_string();
    for who in [&ads, &token] {
        let (status, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page), [first], "{page}");
        let row = &page["links"][0];
        assert!(row["stats"].get("revenue").is_none(), "{page}");
        assert!(row["stats"].get("revenue_all").is_none(), "{page}");
        assert!(row["link"].get("budget").is_none(), "{page}");
    }
    let path = format!("/api/admin/admins/{id}/access");
    for body in [
        json!({ "permissions": ["utm", "settings"], "utm_sums": true }),
        json!({ "permissions": ["promo"], "utm_sums": true }),
    ] {
        let (status, reply) = h.write(Method::PUT, &path, &owner, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {reply}");
        assert_eq!(reply["error"]["code"], "admins.access", "{reply}");
        assert_eq!(
            reply["error"]["message"],
            "Суммы открываются только вместе с выбранными ссылками или источниками",
            "{reply}"
        );
    }
    let sums =
        json!({ "permissions": ["utm", "settings"], "utm_links": [first], "utm_sums": true });
    let helper = h.admin("helper@example.com", AdminRole::Admin).await;
    for who in [&ads, &token, &helper] {
        let (status, reply) = h.write(Method::PUT, &path, who, sums.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{reply}");
    }
    let (status, view) = h.write(Method::PUT, &path, &owner, sums.clone()).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["utm_sums"], true, "{view}");
    assert_eq!(view["utm_links"], json!([first]), "{view}");
    let (status, _) = h.write(Method::PUT, &path, &owner, sums.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let (status, page) = h
        .get("/api/admin/audit?action=admin.access_changed", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let journal: Vec<Vec<(String, String, String)>> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            assert_eq!(item["title"], "Изменён доступ администратора");
            item["changes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    (
                        c["label"].as_str().unwrap().to_string(),
                        c["before"].as_str().unwrap().to_string(),
                        c["after"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .collect();
    assert_eq!(journal.len(), 2, "{page}");
    let sums_rows: Vec<&Vec<(String, String, String)>> = journal
        .iter()
        .filter(|changes| changes.iter().any(|c| c.0 == "Суммы по выбранным ссылкам"))
        .collect();
    assert_eq!(
        sums_rows,
        [&vec![(
            "Суммы по выбранным ссылкам".to_string(),
            "нет".to_string(),
            "да".to_string()
        )]],
        "{page}"
    );
    let (_, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(me["admin"]["utm_sums"], true, "{me}");
    assert_eq!(me["permissions"], json!(["settings", "utm"]), "{me}");
    let (status, reply) = key(&h, &ads, json!(["utm", "money"])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert_eq!(reply["error"]["code"], "api_keys.permissions");
    for who in [&ads, &token] {
        let (status, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page), [first], "{page}");
        let row = &page["links"][0];
        assert!(row["stats"]["revenue"].is_i64(), "{page}");
        assert!(row["stats"]["revenue_all"].is_i64(), "{page}");
        assert_eq!(
            row["link"]["budget"],
            json!({ "minor": 100_000, "currency": "USD" }),
            "{page}"
        );
        assert_eq!(page["stray"], json!([]), "{page}");
        for path in [
            "/api/admin/m/utm/report",
            "/api/admin/payments",
            "/api/admin/dashboard",
            "/api/admin/clients",
        ] {
            let (status, body) = h.get(path, who).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        }
        for (method, path) in [
            (Method::POST, "/api/admin/m/utm/links".to_string()),
            (Method::PUT, format!("/api/admin/m/utm/links/{first}")),
            (
                Method::POST,
                format!("/api/admin/m/utm/links/{first}/archive"),
            ),
            (Method::DELETE, format!("/api/admin/m/utm/links/{first}")),
        ] {
            let (status, reply) = h
                .write(
                    method,
                    &path,
                    who,
                    json!({ "title": "Своя", "source": "ads", "campaign": "own", "budget": 1 }),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
    }
    let (_, page) = h.get("/api/admin/m/utm/links", &owner).await;
    assert_eq!(link_ids(&page).len(), 2, "{page}");
    let budget = page["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["link"]["id"] == first)
        .map(|row| row["link"]["budget"]["minor"].clone());
    assert_eq!(budget, Some(json!(100_000)), "{page}");
    let (_, rich) = custom(
        &h,
        &owner,
        "money@example.com",
        json!({ "permissions": ["utm", "money"], "utm_links": [second] }),
    )
    .await;
    let (_, page) = h.get("/api/admin/m/utm/links", &rich).await;
    assert_eq!(link_ids(&page), [second], "{page}");
    assert!(page["links"][0]["stats"]["revenue"].is_i64(), "{page}");
    let (status, view) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "permissions": ["utm", "settings"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view.get("utm_sums").is_none(), "{view}");
    for who in [&ads, &token] {
        let (_, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(link_ids(&page).len(), 2, "{page}");
        for row in page["links"].as_array().unwrap() {
            assert!(row["stats"].get("revenue").is_none(), "{page}");
            assert!(row["link"].get("budget").is_none(), "{page}");
        }
    }
    let (status, view) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "permissions": ["utm", "settings"], "utm_links": [first] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view.get("utm_sums").is_none(), "{view}");
    let (status, view) = h.write(Method::PUT, &path, &owner, sums).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/role"),
            &owner,
            json!({ "role": "support" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view.get("utm_sums").is_none(), "{view}");
    let stored: (String, Option<Vec<i64>>, bool) = {
        let mut conn = h.services().store().conn().await.unwrap();
        sqlx::query_as("SELECT role, utm_links, utm_sums FROM admins WHERE id = $1")
            .bind(id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(stored, ("support".to_string(), None, false));
    for (body, message) in [
        (
            json!({ "email": "a@example.com", "role": "support", "utm_sums": true }),
            "Разделы отмечаются только для роли «Выборочный доступ»",
        ),
        (
            json!({ "email": "a@example.com", "role": "custom", "permissions": ["utm"], "utm_sums": true }),
            "Суммы открываются только вместе с выбранными ссылками или источниками",
        ),
    ] {
        let (status, reply) = h
            .write(Method::POST, "/api/admin/admins", &owner, body.clone())
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {reply}");
        assert_eq!(reply["error"]["message"], message, "{reply}");
    }
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/admins",
            &owner,
            json!({ "email": "b@example.com", "role": "custom", "permissions": ["utm"], "utm_links": [first], "utm_sums": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["admin"]["utm_sums"], true, "{made}");
}

#[tokio::test]
async fn база_до_галочки_сумм_обновляется_без_изменения_прав() {
    let Some(db) = sn_store::testing::empty_test_store().await else {
        return;
    };
    let before = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            sn_store::MIGRATOR
                .iter()
                .filter(|m| m.version < 1110)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    before.run(db.store.pool()).await.unwrap();
    let mut links = Vec::new();
    for (title, source, campaign, budget) in [
        ("Зима", "tiktok", "winter", Some(100_000_i64)),
        ("Весна", "vk", "spring", None),
    ] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO utm_links (title, source, campaign, budget_minor, budget_currency) \
             VALUES ($1, $2, $3, $4, CASE WHEN $4 IS NULL THEN NULL ELSE 'USD' END) RETURNING id",
        )
        .bind(title)
        .bind(source)
        .bind(campaign)
        .bind(budget)
        .fetch_one(db.store.pool())
        .await
        .unwrap();
        links.push(id);
    }
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    let admins: [OldAdmin<'_>; 4] = [
        ("owner@example.com", "owner", &[], None),
        (
            "ads@example.com",
            "custom",
            &["utm", "settings"],
            Some(vec![links[0]]),
        ),
        (
            "rich@example.com",
            "custom",
            &["utm", "money"],
            Some(vec![links[0]]),
        ),
        (
            "helper@example.com",
            "custom",
            &[
                "broadcast",
                "contests",
                "gifts",
                "money",
                "promo",
                "promolinks",
                "roulette",
                "utm",
            ],
            None,
        ),
    ];
    let mut ids = Vec::new();
    for (email, role, permissions, utm_links) in &admins {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO admins (email, password_hash, role, permissions, utm_links) \
             VALUES ($1, $2, $3, $4, $5) RETURNING id",
        )
        .bind(email)
        .bind(&hash)
        .bind(role)
        .bind(permissions)
        .bind(utm_links)
        .fetch_one(db.store.pool())
        .await
        .unwrap();
        ids.push(id);
    }
    let keys: [(i64, &[&str]); 3] = [
        (ids[1], &["utm"]),
        (ids[2], &["utm", "money"]),
        (ids[3], &["marketing"]),
    ];
    let mut tokens = Vec::new();
    for (n, (owner, permissions)) in keys.into_iter().enumerate() {
        let token = format!("snk_{n:048}");
        sqlx::query(
            "INSERT INTO api_keys (name, token_prefix, token_hash, permissions, created_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(format!("Ключ {n}"))
        .bind(&token[..12])
        .bind(sn_services::auth::token_hash(&token))
        .bind(permissions)
        .bind(owner)
        .execute(db.store.pool())
        .await
        .unwrap();
        tokens.push(token);
    }
    let admins_before: Vec<AdminRow> =
        sqlx::query_as("SELECT id, role, permissions, utm_links FROM admins ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    let keys_before: Vec<(i64, Vec<String>)> =
        sqlx::query_as("SELECT id, permissions FROM api_keys ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    db.store.migrate().await.unwrap();
    db.store.migrate().await.unwrap();
    let admins_after: Vec<AdminWithSums> =
        sqlx::query_as("SELECT id, role, permissions, utm_links, utm_sums FROM admins ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    let keys_after: Vec<(i64, Vec<String>)> =
        sqlx::query_as("SELECT id, permissions FROM api_keys ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap();
    assert_eq!(
        admins_after,
        admins_before
            .into_iter()
            .map(|(id, role, permissions, utm_links)| (id, role, permissions, utm_links, false))
            .collect::<Vec<_>>()
    );
    assert_eq!(keys_after, keys_before);
    {
        let mut tx = db.store.pool().begin().await.unwrap();
        let old_columns = "id, email, password_hash, role, permissions, totp_secret, totp_nonce, totp_last_step, \
                           telegram_ids, must_change_password, disabled_at, created_at, utm_links";
        let added = sqlx::query(&format!(
            "INSERT INTO admins (email, password_hash, role, must_change_password) \
             VALUES ($1, $2, $3, $4) RETURNING {old_columns}"
        ))
        .bind("old@example.com")
        .bind(&hash)
        .bind("custom")
        .bind(true)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let added: i64 = sqlx::Row::get(&added, "id");
        sqlx::query("UPDATE admins SET role = $2, permissions = $3, utm_links = $4 WHERE id = $1")
            .bind(added)
            .bind("custom")
            .bind(vec!["utm"])
            .bind(vec![links[1]])
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE admins SET role = $2, permissions = $3, \
             utm_links = CASE WHEN $2 = 'custom' THEN utm_links END WHERE id = $1",
        )
        .bind(ids[1])
        .bind("custom")
        .bind(vec!["utm", "settings"])
        .execute(&mut *tx)
        .await
        .unwrap();
        let rows = sqlx::query(&format!("SELECT {old_columns} FROM admins ORDER BY id"))
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(rows.len(), 5);
        let owner: Option<(i64, String)> = sqlx::query_as(
            "SELECT a.id AS admin_id, a.role FROM api_keys k JOIN admins a ON a.id = k.created_by \
             WHERE k.token_hash = $1 AND k.revoked_at IS NULL",
        )
        .bind(sn_services::auth::token_hash(&tokens[0]))
        .fetch_optional(&mut *tx)
        .await
        .unwrap();
        assert_eq!(owner, Some((ids[1], "custom".to_string())));
        let sums: Vec<bool> = sqlx::query_scalar("SELECT utm_sums FROM admins ORDER BY id")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(sums, [false; 5]);
        tx.rollback().await.unwrap();
    }
    let h = access_http_on(db).await;
    let owner = h.login("owner@example.com").await;
    enable(&h, &owner, &["utm"]).await;
    let ads = h.login("ads@example.com").await;
    let rich = h.login("rich@example.com").await;
    let helper = h.login("helper@example.com").await;
    let (status, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["admin"]["utm_links"], json!([links[0]]), "{me}");
    assert!(me["admin"].get("utm_sums").is_none(), "{me}");
    for (who, sums) in [
        (&ads, false),
        (&tokens[0], false),
        (&rich, true),
        (&tokens[1], true),
    ] {
        let (status, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page), [links[0]], "{page}");
        let row = &page["links"][0];
        assert_eq!(row["stats"].get("revenue").is_some(), sums, "{page}");
        assert_eq!(row["link"].get("budget").is_some(), sums, "{page}");
        let (status, _) = h.get("/api/admin/m/utm/report", who).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    for (who, sums) in [(&owner, true), (&helper, true), (&tokens[2], false)] {
        let (status, page) = h.get("/api/admin/m/utm/links", who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page).len(), 2, "{page}");
        assert_eq!(
            page["links"][0]["stats"].get("revenue").is_some(),
            sums,
            "{page}"
        );
        let (status, _) = h.get("/api/admin/m/utm/report", who).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, list) = h.get("/api/admin/admins", &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    for admin in list.as_array().unwrap() {
        assert!(admin.get("utm_sums").is_none(), "{admin}");
    }
}

#[tokio::test]
async fn база_до_страниц_модулей_обновляется_без_изменения_доступа() {
    let Some(db) = sn_store::testing::empty_test_store().await else {
        return;
    };
    let before = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            sn_store::MIGRATOR
                .iter()
                .filter(|m| m.version < 1718)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    before.run(db.store.pool()).await.unwrap();
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    let admins: [OldAdmin<'_>; 5] = [
        ("owner@example.com", "owner", &[], None),
        ("admin@example.com", "admin", &["audit_log"], None),
        ("support@example.com", "support", &[], None),
        ("reader@example.com", "readonly", &[], None),
        ("custom@example.com", "custom", &["modules", "promo"], None),
    ];
    for (email, role, permissions, utm_links) in &admins {
        sqlx::query(
            "INSERT INTO admins (email, password_hash, role, permissions, utm_links) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(email)
        .bind(&hash)
        .bind(role)
        .bind(permissions)
        .bind(utm_links)
        .execute(db.store.pool())
        .await
        .unwrap();
    }
    let rows = async || -> Vec<AdminRow> {
        sqlx::query_as("SELECT id, role, permissions, utm_links FROM admins ORDER BY id")
            .fetch_all(db.store.pool())
            .await
            .unwrap()
    };
    let admins_before = rows().await;
    db.store.migrate().await.unwrap();
    db.store.migrate().await.unwrap();
    assert_eq!(rows().await, admins_before);
    let pages: Vec<Value> = sqlx::query_scalar("SELECT module_pages FROM admins")
        .fetch_all(db.store.pool())
        .await
        .unwrap();
    assert_eq!(pages, vec![json!({}); 5]);
    let h = access_http_on(db).await;
    let owner = h.login("owner@example.com").await;
    for (id, permission) in [("journal", "modules"), ("bonus-game", "marketing")] {
        let manifest = json!({
            "format": 1,
            "id": id,
            "name": id,
            "version": "1.0.0",
            "author": "Студия Пример",
            "page": { "url": format!("https://{id}.example.com/admin"), "title": id, "permission": permission }
        });
        let (status, body) = h
            .write(
                Method::POST,
                "/api/admin/ext-modules",
                &owner,
                json!({ "manifest": manifest.to_string() }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let open: [&[&str]; 5] = [
        &["bonus-game", "journal"],
        &["bonus-game", "journal"],
        &[],
        &[],
        &["journal"],
    ];
    for ((email, _, _, _), expected) in admins.iter().zip(open) {
        let token = h.login(email).await;
        let (status, me) = h.get("/api/admin/me", &token).await;
        assert_eq!(status, StatusCode::OK, "{me}");
        assert!(me["admin"].get("module_pages").is_none(), "{me}");
        let menu: Vec<&str> = me["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|page| page["id"].as_str().unwrap())
            .collect();
        assert_eq!(menu, expected, "{email}");
    }
    let (status, list) = h.get("/api/admin/admins", &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    for admin in list.as_array().unwrap() {
        assert!(admin.get("module_pages").is_none(), "{admin}");
    }
    h.db.cleanup().await;
}
