use super::admin_access::{
    access_http, access_http_on, admin_id, custom, enable, key, link_ids, utm_link,
};
use super::*;
use sn_modules::catalog::stats_bot::store::{self, Visitor};
use std::borrow::Cow;

const PAGE: &str = "/api/admin/m/stats_bot/page";
const PEOPLE: &str = "/api/admin/m/stats_bot/people";
const TOKEN: &str = "/api/admin/m/stats_bot/token";
const LINKS: &str = "/api/admin/m/utm/links";
const BOT: &str = "777002:STATS-secret-token-abcdefgh";

async fn tagged(h: &Http, telegram_id: i64, source: &str, campaign: &str) -> ClientId {
    let id = h.client(telegram_id).await;
    sqlx::query(
        "INSERT INTO client_utm (client_id, source, campaign, start_param, registration_source) \
         VALUES ($1, $2, $3, 's', 'bot')",
    )
    .bind(id.0)
    .bind(source)
    .bind(campaign)
    .execute(h.db.store.pool())
    .await
    .unwrap();
    id
}

async fn counted(h: &Http) {
    sn_modules::catalog::analytics::spans::refresh(
        &h.db.store,
        h.services().settings().currency,
        Some(chrono::Duration::zero()),
    )
    .await
    .unwrap();
}

fn stray(page: &Value) -> Vec<(String, String)> {
    page["stray"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["source_key"].as_str().unwrap().to_string(),
                row["campaign"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

async fn download(h: &Http, path: &str, token: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let request = Request::builder()
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

async fn journal(h: &Http, owner: &str) -> Vec<Value> {
    let (status, page) = h.get("/api/admin/audit", owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn модуль_по_умолчанию_выключен_и_страницы_нет() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert!(
        !me["menu"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["module"] == "stats_bot"),
        "{me}"
    );
    let (status, body) = h.get(PAGE, &owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    enable(&h, &owner, &["stats_bot"]).await;
    let (_, me) = h.get("/api/admin/me", &owner).await;
    assert!(
        me["menu"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["module"] == "stats_bot" && item["label"] == "Бот статистики"),
        "{me}"
    );
    let (status, page) = h.get(PAGE, &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["bot"]["own"], false);
    assert_eq!(page["people"], json!([]));
}

#[tokio::test]
async fn список_людей_ведётся_и_пишется_в_журнал() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm", "stats_bot"]).await;
    utm_link(&h, &owner, "Блог", "north_blog", "osen").await;
    utm_link(&h, &owner, "Блог 2", "north_blog", "zima").await;
    tagged(&h, 501, "radio_mix", "").await;
    {
        let mut conn = h.db.store.conn().await.unwrap();
        for id in [6_001, 6_002] {
            store::wait(
                &mut conn,
                &Visitor {
                    telegram_id: id,
                    name: "Глеб".into(),
                    username: Some("gleb_promo".into()),
                },
            )
            .await
            .unwrap();
        }
    }
    let (status, page) = h.get(PAGE, &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        page["sources"],
        json!([{ "name": "north_blog", "links": 2 }, { "name": "radio_mix", "links": 0 }])
    );
    assert_eq!(page["waiting"].as_array().unwrap().len(), 2, "{page}");
    assert!(page["example"].as_str().unwrap().ends_with("|north_blog"));
    let person = |id: Value, name: &str, sources: Value| json!({ "telegram_id": id, "name": name, "sources": sources });
    for (body, code) in [
        (
            person(json!(0), "Глеб", json!(["north_blog"])),
            "stats_bot.telegram_id",
        ),
        (
            person(json!(-5), "Глеб", json!(["north_blog"])),
            "stats_bot.telegram_id",
        ),
        (
            person(json!(null), "Глеб", json!(["north_blog"])),
            "stats_bot.telegram_id",
        ),
        (
            person(json!(6_001), "  ", json!(["north_blog"])),
            "stats_bot.name",
        ),
        (
            person(json!(6_001), &"я".repeat(61), json!(["north_blog"])),
            "stats_bot.name",
        ),
        (person(json!(6_001), "Глеб", json!([])), "stats_bot.sources"),
        (
            person(json!(6_001), "Глеб", json!(["vk_ads"])),
            "stats_bot.source",
        ),
    ] {
        let (status, reply) = h.write(Method::POST, PEOPLE, &owner, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {reply}");
        assert_eq!(reply["error"]["code"], code, "{body}: {reply}");
    }
    let (status, page) = h
        .write(
            Method::POST,
            PEOPLE,
            &owner,
            person(
                json!(6_001),
                "  Глеб  промо ",
                json!(["NORTH_blog", "north_blog"]),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["people"][0]["name"], "Глеб промо", "{page}");
    assert_eq!(page["people"][0]["sources"], json!(["north_blog"]));
    assert_eq!(page["people"][0]["username"], "gleb_promo");
    assert_eq!(page["waiting"].as_array().unwrap().len(), 1, "{page}");
    let (status, reply) = h
        .write(
            Method::POST,
            PEOPLE,
            &owner,
            person(json!(6_001), "Глеб", json!(["north_blog"])),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert_eq!(reply["error"]["code"], "stats_bot.exists");
    let one = format!("{PEOPLE}/6001");
    let (status, page) = h
        .write(
            Method::PUT,
            &one,
            &owner,
            person(json!(null), "Глеб", json!(["north_blog", "radio_mix"])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    sqlx::query("DELETE FROM client_utm")
        .execute(h.db.store.pool())
        .await
        .unwrap();
    let (status, page) = h
        .write(
            Method::PUT,
            &one,
            &owner,
            person(json!(null), "Глеб", json!(["radio_mix"])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["people"][0]["sources"], json!(["radio_mix"]));
    for (paused, _) in [(true, 0), (true, 0), (false, 0)] {
        let (status, page) = h
            .write(
                Method::POST,
                &format!("{one}/pause"),
                &owner,
                json!({ "paused": paused }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["people"][0]["paused"], paused, "{page}");
    }
    let (status, page) = h
        .write(
            Method::DELETE,
            "/api/admin/m/stats_bot/waiting/6002",
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["waiting"], json!([]));
    let (status, page) = h.write(Method::DELETE, &one, &owner, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["people"], json!([]));
    for (method, path) in [
        (Method::PUT, one.clone()),
        (Method::DELETE, one.clone()),
        (Method::POST, format!("{one}/pause")),
    ] {
        let (status, reply) = h
            .write(
                method,
                &path,
                &owner,
                json!({ "name": "Глеб", "sources": ["north_blog"], "paused": true }),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {reply}");
    }
    let items = journal(&h, &owner).await;
    let titles: Vec<&str> = items
        .iter()
        .filter(|item| item["action"].as_str().unwrap().starts_with("stats_bot."))
        .map(|item| item["title"].as_str().unwrap())
        .rev()
        .collect();
    assert_eq!(
        titles,
        [
            "Бот статистики: открыт доступ",
            "Бот статистики: изменён доступ",
            "Бот статистики: изменён доступ",
            "Бот статистики: доступ приостановлен",
            "Бот статистики: доступ снова открыт",
            "Бот статистики: доступ закрыт",
        ]
    );
    let changed = items
        .iter()
        .find(|item| item["action"] == "stats_bot.person_changed")
        .unwrap();
    assert_eq!(changed["target"]["link"], "/admin/m/stats_bot", "{changed}");
    assert!(
        changed["changes"].as_array().unwrap().iter().any(|c| {
            c["label"] == "Источники"
                && c["before"] == "north_blog, radio_mix"
                && c["after"] == "radio_mix"
        }),
        "{changed}"
    );
}

#[tokio::test]
async fn страница_модуля_только_с_правом_на_все_ссылки() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm", "stats_bot"]).await;
    let first = utm_link(&h, &owner, "Блог", "north_blog", "osen").await;
    let body =
        json!({ "telegram_id": 6_001, "name": "Глеб", "sources": ["north_blog"], "paused": true });
    let (_, all) = custom(
        &h,
        &owner,
        "all@example.com",
        json!({ "permissions": ["utm"] }),
    )
    .await;
    let (_, some) = custom(
        &h,
        &owner,
        "some@example.com",
        json!({ "permissions": ["utm", "modules", "settings"], "utm_links": [first] }),
    )
    .await;
    let (_, own) = custom(
        &h,
        &owner,
        "own@example.com",
        json!({ "permissions": ["utm", "modules", "settings"], "utm_sources": ["north_blog"] }),
    )
    .await;
    let (_, none) = custom(
        &h,
        &owner,
        "none@example.com",
        json!({ "permissions": ["promo", "modules", "settings"] }),
    )
    .await;
    let mut closed = vec![some.clone(), own.clone(), none.clone()];
    for who in [&some, &own] {
        let (status, made) = key(&h, who, json!(["utm", "modules"])).await;
        assert_eq!(status, StatusCode::OK, "{made}");
        closed.push(made["token"].as_str().unwrap().to_string());
        let (_, me) = h.get("/api/admin/me", who).await;
        assert!(
            !me["menu"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["module"] == "stats_bot"),
            "{me}"
        );
    }
    for who in &closed {
        let (status, reply) = h.get(PAGE, who).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{reply}");
        for (method, path) in [
            (Method::POST, PEOPLE.to_string()),
            (Method::PUT, format!("{PEOPLE}/6001")),
            (Method::DELETE, format!("{PEOPLE}/6001")),
            (Method::POST, format!("{PEOPLE}/6001/pause")),
            (Method::DELETE, "/api/admin/m/stats_bot/waiting/6001".into()),
            (Method::PUT, TOKEN.to_string()),
        ] {
            let (status, reply) = h.write(method, &path, who, body.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
    }
    let (status, page) = h.get(PAGE, &all).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["bot"]["can_change"], false);
    let (status, page) = h.write(Method::POST, PEOPLE, &all, body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let (status, _) = h
        .write(Method::PUT, TOKEN, &all, json!({ "token": BOT }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(Method::PUT, TOKEN, &owner, json!({ "token": "мусор" }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, page) = h
        .write(Method::PUT, TOKEN, &owner, json!({ "token": BOT }))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["bot"]["own"], true, "{page}");
    assert!(!page.to_string().contains("secret-token"), "{page}");
    let sealed: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT ciphertext FROM secrets WHERE key = 'modules.stats_bot.token'")
            .fetch_all(h.db.store.pool())
            .await
            .unwrap();
    assert_eq!(sealed.len(), 1);
    assert!(!String::from_utf8_lossy(&sealed[0]).contains("secret-token"));
    for item in journal(&h, &owner).await {
        assert!(!item.to_string().contains("secret-token"), "{item}");
    }
    let (status, page) = h
        .write(Method::PUT, TOKEN, &owner, json!({ "token": null }))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["bot"]["own"], false);
}

#[tokio::test]
async fn администратор_с_источниками_видит_только_свои() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm", "analytics"]).await;
    let mine = utm_link(&h, &owner, "Блог", "north_blog", "osen").await;
    let other = utm_link(&h, &owner, "Город", "tg_city", "osen").await;
    let client = tagged(&h, 501, "north_blog", "osen").await;
    tagged(&h, 502, "North_Blog", "bez-ssylki").await;
    let foreign = tagged(&h, 503, "tg_city", "osen").await;
    tagged(&h, 504, "vk_ads", "chuzhaya").await;
    counted(&h).await;
    let (id, ads) = custom(
        &h,
        &owner,
        "ads@example.com",
        json!({
            "permissions": ["utm", "clients_read", "clients_export", "money", "settings"],
            "utm_sources": ["NORTH_BLOG"]
        }),
    )
    .await;
    let (_, list) = h.get("/api/admin/admins", &owner).await;
    let view = list
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(view["utm_sources"], json!(["north_blog"]), "{view}");
    let (_, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(me["admin"]["utm_sources"], json!(["north_blog"]), "{me}");
    let menu = me["menu"].to_string();
    assert!(menu.contains("\"utm\""), "{menu}");
    assert!(!menu.contains("\"analytics\""), "{menu}");
    let (status, made) = key(&h, &ads, json!(["utm", "clients_read", "money"])).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let token = made["token"].as_str().unwrap().to_string();
    for who in [&ads, &token] {
        let (status, page) = h.get(LINKS, who).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page), [mine], "{page}");
        assert_eq!(
            stray(&page),
            [("North_Blog".to_string(), "bez-ssylki".to_string())],
            "{page}"
        );
        for path in [
            "/api/admin/m/utm/report",
            "/api/admin/m/analytics/tab/sources",
            "/api/admin/m/analytics/tab/money",
            "/api/admin/m/analytics/options",
            "/api/admin/m/analytics/sources.xlsx",
            "/api/admin/m/analytics/days.xlsx",
            "/api/admin/m/analytics/list?set=registrations",
            "/api/admin/clients?utm=tg_city",
            "/api/admin/clients?utm=chuzhaya",
            "/api/admin/clients?path=%7B%22stop%22%3A%22came%22%2C%22from%22%3A%222026-12-01%22%2C%22to%22%3A%222026-12-09%22%2C%22source%22%3A%22utm%3Atg_city%22%7D",
            "/api/admin/clients/segments?utm=vk_ads",
            "/api/admin/clients/export?format=csv&utm=tg_city",
            "/api/admin/admins/utm-sources",
            "/api/admin/admins/utm-links",
        ] {
            let (status, reply) = h.get(path, who).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
        for link in [mine, other] {
            let path = format!("{LINKS}/{link}/spends");
            let (status, reply) = h.get(&path, who).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
        let (status, found) = h.get("/api/admin/clients?utm=NORTH_blog", who).await;
        assert_eq!(status, StatusCode::OK, "{found}");
        let (status, options) = h.get("/api/admin/clients/filter-options", who).await;
        assert_eq!(status, StatusCode::OK, "{options}");
        let mut tags: Vec<&str> = options["utm"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        tags.sort_unstable();
        assert_eq!(tags, ["North_Blog", "north_blog"], "{options}");
        for (who_id, seen) in [(client, true), (foreign, false)] {
            let (status, card) = h
                .get(&format!("/api/admin/m/utm/clients/{}", who_id.0), who)
                .await;
            assert_eq!(status, StatusCode::OK, "{card}");
            assert_eq!(!card.is_null(), seen, "{card}");
        }
        for (source, campaign, allowed) in [
            ("north_blog", "osen", true),
            ("North_Blog", "bez-ssylki", true),
            ("tg_city", "osen", false),
            ("vk_ads", "chuzhaya", false),
        ] {
            let (status, reply) = h
                .get(
                    &format!(
                        "/api/admin/m/utm/list?step=arrived&source={source}&campaign={campaign}"
                    ),
                    who,
                )
                .await;
            assert_eq!(
                status == StatusCode::OK,
                allowed,
                "{source}: {status} {reply}"
            );
        }
        let (status, headers, bytes) = download(&h, "/api/admin/m/utm/campaigns.xlsx", who).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .contains(".xlsx")
        );
        let sheet = unzip(&bytes);
        assert!(sheet.contains(">north_blog</t>"), "{sheet}");
        assert!(sheet.contains(">bez-ssylki</t>"), "{sheet}");
        for hidden in ["tg_city", "vk_ads", "chuzhaya"] {
            assert!(!sheet.contains(hidden), "{sheet}");
        }
        for (method, path) in [
            (Method::POST, LINKS.to_string()),
            (Method::PUT, format!("{LINKS}/{mine}")),
            (Method::POST, format!("{LINKS}/{mine}/archive")),
            (Method::DELETE, format!("{LINKS}/{mine}")),
            (Method::PUT, format!("/api/admin/admins/{id}/access")),
        ] {
            let (status, reply) = h
                .write(
                    method,
                    &path,
                    who,
                    json!({ "title": "Своя", "source": "north_blog", "permissions": ["utm"] }),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        }
    }
    let fresh = utm_link(&h, &owner, "Новая", "north_blog", "vesna").await;
    let (_, page) = h.get(LINKS, &ads).await;
    assert_eq!(link_ids(&page), [fresh, mine], "{page}");
    let (status, _, bytes) = download(&h, "/api/admin/m/utm/campaigns.xlsx", &owner).await;
    assert_eq!(status, StatusCode::OK);
    let sheet = unzip(&bytes);
    assert!(sheet.contains("tg_city") && sheet.contains("vk_ads"));
    let (_, links) = custom(
        &h,
        &owner,
        "links@example.com",
        json!({ "permissions": ["utm"], "utm_links": [other] }),
    )
    .await;
    let (status, _, bytes) = download(&h, "/api/admin/m/utm/campaigns.xlsx", &links).await;
    assert_eq!(status, StatusCode::OK);
    let sheet = unzip(&bytes);
    assert!(sheet.contains("tg_city"), "{sheet}");
    assert!(
        !sheet.contains("north_blog") && !sheet.contains("vk_ads"),
        "{sheet}"
    );
    let (_, reader) = custom(
        &h,
        &owner,
        "promo@example.com",
        json!({ "permissions": ["promo"] }),
    )
    .await;
    let (status, _, _) = download(&h, "/api/admin/m/utm/campaigns.xlsx", &reader).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

fn unzip(bytes: &[u8]) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name("xl/worksheets/sheet1.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

#[tokio::test]
async fn источники_в_доступе_проверяются_и_пишутся_в_журнал() {
    let Some(h) = access_http().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["utm"]).await;
    let first = utm_link(&h, &owner, "Блог", "north_blog", "osen").await;
    utm_link(&h, &owner, "Город", "tg_city", "osen").await;
    let (status, found) = h.get("/api/admin/admins/utm-sources", &owner).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(
        found,
        json!([{ "name": "north_blog", "links": 1 }, { "name": "tg_city", "links": 1 }])
    );
    let (id, ads) = custom(
        &h,
        &owner,
        "ads@example.com",
        json!({ "permissions": ["utm"], "utm_links": [first] }),
    )
    .await;
    let path = format!("/api/admin/admins/{id}/access");
    for (body, message) in [
        (
            json!({ "permissions": ["utm"], "utm_sources": [] }),
            "Отметьте хотя бы один источник",
        ),
        (
            json!({ "permissions": ["utm"], "utm_sources": ["net_takogo"] }),
            "Такого источника нет: обновите страницу",
        ),
        (
            json!({ "permissions": ["promo"], "utm_sources": ["tg_city"] }),
            "Источники выбираются вместе с правом «UTM-метки»",
        ),
        (
            json!({ "permissions": ["utm"], "utm_links": [first], "utm_sources": ["tg_city"] }),
            "Откройте либо ссылки, либо источники: вместе они не выбираются",
        ),
        (
            json!({ "permissions": ["utm"], "utm_links": [] }),
            "Отметьте хотя бы одну ссылку",
        ),
    ] {
        let (status, reply) = h.write(Method::PUT, &path, &owner, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {reply}");
        assert_eq!(reply["error"]["message"], message, "{body}: {reply}");
    }
    let (_, me) = h.get("/api/admin/me", &ads).await;
    assert_eq!(me["admin"]["utm_links"], json!([first]), "{me}");
    let grant = json!({ "permissions": ["utm"], "utm_sources": ["tg_city"], "utm_sums": true });
    for _ in 0..2 {
        let (status, view) = h.write(Method::PUT, &path, &owner, grant.clone()).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        assert_eq!(view["utm_sources"], json!(["tg_city"]), "{view}");
        assert_eq!(view["utm_sums"], true, "{view}");
    }
    let (_, page) = h.get(LINKS, &ads).await;
    assert_eq!(page["links"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["links"][0]["link"]["source"], "tg_city");
    assert!(page["links"][0]["stats"]["revenue"].is_i64(), "{page}");
    let items: Vec<Value> = journal(&h, &owner)
        .await
        .into_iter()
        .filter(|item| item["action"] == "admin.access_changed")
        .collect();
    assert_eq!(items.len(), 2, "{items:?}");
    let changes = items[0]["changes"].to_string();
    assert!(changes.contains("Источники UTM-меток"), "{changes}");
    assert!(changes.contains("tg_city"), "{changes}");
    let (status, view) = h
        .write(
            Method::PUT,
            &path,
            &owner,
            json!({ "permissions": ["utm"], "utm_links": [first] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view.get("utm_sources").is_none(), "{view}");
    let (status, _) = h.write(Method::PUT, &path, &owner, grant).await;
    assert_eq!(status, StatusCode::OK);
    let (status, view) = h
        .write(
            Method::POST,
            &format!("/api/admin/admins/{id}/role"),
            &owner,
            json!({ "role": "support" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view.get("utm_sources").is_none(), "{view}");
    let stored: (Option<Vec<i64>>, Option<Vec<String>>) =
        sqlx::query_as("SELECT utm_links, utm_sources FROM admins WHERE id = $1")
            .bind(id)
            .fetch_one(h.db.store.pool())
            .await
            .unwrap();
    assert_eq!(stored, (None, None));
    let (status, made) = h
        .write(
            Method::POST,
            "/api/admin/admins",
            &owner,
            json!({ "email": "new@example.com", "role": "custom", "permissions": ["utm"], "utm_sources": ["north_blog"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(
        made["admin"]["utm_sources"],
        json!(["north_blog"]),
        "{made}"
    );
    let (status, reply) = h
        .write(
            Method::POST,
            "/api/admin/admins",
            &owner,
            json!({ "email": "sup@example.com", "role": "support", "utm_sources": ["north_blog"] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
}

#[tokio::test]
async fn обновление_и_откат_не_открывают_лишнего() {
    let Some(db) = sn_store::testing::empty_test_store().await else {
        return;
    };
    let before = sqlx::migrate::Migrator {
        migrations: Cow::Owned(
            sn_store::MIGRATOR
                .iter()
                .filter(|m| m.version < 1680)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    before.run(db.store.pool()).await.unwrap();
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    let links: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO utm_links (title, source, campaign) \
         VALUES ('Блог', 'north_blog', 'osen'), ('Город', 'tg_city', 'osen') RETURNING id",
    )
    .fetch_all(db.store.pool())
    .await
    .unwrap();
    for (email, role, permissions, open) in [
        ("owner@example.com", "owner", vec![], None),
        ("all@example.com", "custom", vec!["utm"], None),
        (
            "some@example.com",
            "custom",
            vec!["utm"],
            Some(vec![links[0]]),
        ),
        ("sup@example.com", "support", vec!["utm"], None),
    ] {
        sqlx::query(
            "INSERT INTO admins (email, password_hash, role, permissions, utm_links) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(email)
        .bind(&hash)
        .bind(role)
        .bind(permissions)
        .bind(open)
        .execute(db.store.pool())
        .await
        .unwrap();
    }
    db.store.migrate().await.unwrap();
    db.store.migrate().await.unwrap();
    let untouched: i64 =
        sqlx::query_scalar("SELECT count(*) FROM admins WHERE utm_sources IS NULL")
            .fetch_one(db.store.pool())
            .await
            .unwrap();
    assert_eq!(untouched, 4);
    let h = access_http_on(db).await;
    let owner = h.login("owner@example.com").await;
    enable(&h, &owner, &["utm", "stats_bot"]).await;
    for (email, seen) in [
        ("all@example.com", 2),
        ("some@example.com", 1),
        ("sup@example.com", 2),
    ] {
        let token = h.login(email).await;
        let (status, page) = h.get(LINKS, &token).await;
        assert_eq!(status, StatusCode::OK, "{email}: {page}");
        assert_eq!(link_ids(&page).len(), seen, "{email}: {page}");
    }
    let (id, ads) = custom(
        &h,
        &owner,
        "ads@example.com",
        json!({ "permissions": ["utm"], "utm_sources": ["north_blog"] }),
    )
    .await;
    assert_eq!(admin_id(&h, &ads).await, id);
    let old: (String, Vec<String>, Option<Vec<i64>>) =
        sqlx::query_as("SELECT role, permissions, utm_links FROM admins WHERE id = $1")
            .bind(id)
            .fetch_one(h.db.store.pool())
            .await
            .unwrap();
    assert_eq!(
        old,
        ("custom".into(), vec!["utm".to_string()], Some(Vec::new())),
        "прежняя версия должна закрыть ссылки, а не открыть все"
    );
    for (edit, seen) in [
        (Some(vec![links[1]]), vec![links[1]]),
        (None, vec![links[1], links[0]]),
        (Some(Vec::new()), vec![links[0]]),
    ] {
        sqlx::query("UPDATE admins SET role = $2, permissions = $3, utm_links = $4 WHERE id = $1")
            .bind(id)
            .bind("custom")
            .bind(vec!["utm"])
            .bind(edit)
            .execute(h.db.store.pool())
            .await
            .unwrap();
        let (status, page) = h.get(LINKS, &ads).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(link_ids(&page), seen, "{page}");
    }
}
