use super::*;
use crate::security::CspMode;
use crate::visits::FRAME_PATH;

const PATH: &str = "/api/admin/settings/counters";
const SCRIPT_PATH: &str = "/api/public/visits.js";
const PAGES: [&str; 4] = ["/", "/cabinet", "/cabinet/pay", "/buy"];

struct Site {
    h: Http,
    dir: std::path::PathBuf,
}

async fn site() -> Option<Site> {
    let mut h = http().await?;
    let dir = std::env::temp_dir().join(format!("sn-counters-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("index.html"),
        "<!doctype html><html lang=\"ru\"><head><title>x</title></head><body><div id=\"root\"></div></body></html>",
    )
    .unwrap();
    h.state.config = Arc::new(ServerConfig {
        web_dir: Some(dir.clone()),
        csp: CspMode::All,
        ..ServerConfig::default()
    });
    Some(Site { h, dir })
}

impl Site {
    async fn done(self) {
        std::fs::remove_dir_all(&self.dir).unwrap();
        self.h.db.cleanup().await;
    }

    async fn page(&self, path: &str) -> (StatusCode, String, String) {
        let (status, headers, body) = fetch_file(&self.h, path, None).await;
        let policy = headers
            .get(header::CONTENT_SECURITY_POLICY)
            .map(|value| value.to_str().unwrap().to_string())
            .unwrap_or_default();
        (status, policy, body)
    }

    async fn save(&self, token: &str, body: Value) -> Value {
        let (status, saved) = self.h.write(Method::PUT, PATH, token, body).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        saved
    }
}

#[tokio::test]
async fn без_номеров_страницы_и_политика_прежние() {
    let Some(site) = site().await else { return };
    let owner = site.h.owner().await;
    let (status, view) = site.h.get(PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(
        view,
        json!({
            "metrika": { "id": "", "landing": true, "cabinet": true },
            "google": { "id": "", "landing": true, "cabinet": true },
            "ask_consent": false,
            "own_site": false
        })
    );
    site.save(&owner, json!({ "ask_consent": true })).await;
    for path in PAGES {
        let (status, policy, body) = site.page(path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(policy.contains("frame-src 'none';"), "{path}: {policy}");
        assert!(!body.contains("sn-visits"), "{path}: {body}");
    }
    for path in [FRAME_PATH, SCRIPT_PATH] {
        assert_eq!(site.page(path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    site.done().await;
}

#[tokio::test]
async fn включённый_счётчик_живёт_только_в_посреднике() {
    let Some(site) = site().await else { return };
    let owner = site.h.owner().await;
    let saved = site
        .save(
            &owner,
            json!({
                "metrika": { "id": " 98765432 ", "landing": true, "cabinet": true },
                "google": { "id": "g-example123", "landing": true, "cabinet": false }
            }),
        )
        .await;
    assert_eq!(saved["metrika"]["id"], "98765432");
    assert_eq!(saved["google"]["id"], "G-EXAMPLE123");
    for path in PAGES {
        let (_, policy, body) = site.page(path).await;
        assert!(
            policy.contains("frame-src 'self';") && policy.contains("script-src 'self';"),
            "{path}: {policy}"
        );
        assert!(
            !policy.contains("yandex") && !policy.contains("google"),
            "{path}: {policy}"
        );
        assert!(body.contains("name=\"sn-visits\""), "{path}: {body}");
        assert!(!body.contains("98765432"), "{path}: {body}");
    }
    for path in [
        "/admin/clients",
        "/admin/landing-preview",
        "/admin/cabinet-preview",
        "/app",
        "/verify/abc",
    ] {
        let (_, policy, body) = site.page(path).await;
        assert!(!body.contains("sn-visits"), "{path}: {body}");
        assert!(!policy.contains("yandex"), "{path}: {policy}");
    }
    let (status, headers, body) = fetch_file(&site.h, FRAME_PATH, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("<html data-metrika=\"98765432\" data-google=\"G-EXAMPLE123\">"),
        "{body}"
    );
    let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(policy.contains("https://mc.yandex.ru"), "{policy}");
    assert!(
        policy.contains("https://www.googletagmanager.com"),
        "{policy}"
    );
    assert!(policy.ends_with("frame-ancestors 'self'"), "{policy}");
    assert_eq!(headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    let (status, headers, _) = fetch_file(&site.h, SCRIPT_PATH, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );

    site.save(&owner, json!({})).await;
    assert!(!site.page("/").await.2.contains("sn-visits"));
    assert_eq!(site.page(FRAME_PATH).await.0, StatusCode::NOT_FOUND);
    site.done().await;
}

#[tokio::test]
async fn вместо_номера_код_не_сохраняется_и_право_нужно() {
    let Some(site) = site().await else { return };
    let owner = site.h.owner().await;
    for (body, text) in [
        (json!({ "metrika": { "id": "1);alert(1" } }), "только цифры"),
        (
            json!({ "metrika": { "id": "https://evil.example/tag.js" } }),
            "только цифры",
        ),
        (json!({ "google": { "id": "UA-12345-1" } }), "G-"),
        (json!({ "google": { "id": "G-ABCD\"><script>" } }), "G-"),
    ] {
        let (status, answer) = site.h.write(Method::PUT, PATH, &owner, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(answer.to_string().contains(text), "{answer}");
    }
    assert!(!site.page("/").await.2.contains("sn-visits"));
    let support = site
        .h
        .admin("support@example.com", AdminRole::Support)
        .await;
    let (status, _) = site.h.get(PATH, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = site.h.write(Method::PUT, PATH, &support, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    site.done().await;
}

#[tokio::test]
async fn изменение_счётчиков_видно_в_журнале() {
    let Some(site) = site().await else { return };
    let owner = site.h.owner().await;
    let body = json!({
        "metrika": { "id": "98765432", "landing": true, "cabinet": false },
        "ask_consent": true
    });
    site.save(&owner, body.clone()).await;
    site.save(&owner, body).await;
    let (_, journal) = site.h.get("/api/admin/audit?limit=10", &owner).await;
    let rows: Vec<&Value> = journal["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["action"] == "settings.counters")
        .collect();
    assert_eq!(rows.len(), 1, "{journal}");
    let (status, entry) = site
        .h
        .get(&format!("/api/admin/audit/{}", rows[0]["id"]), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{entry}");
    let text = entry.to_string();
    for part in [
        "Изменены счётчики посещений",
        "/admin/settings/general#counters",
        "Яндекс Метрика",
        "98765432",
        "лендинг",
        "Выключен",
        "Согласие на cookie",
    ] {
        assert!(text.contains(part), "{part} в {text}");
    }
    site.done().await;
}
