use super::*;

async fn robots_text(state: &AppState) -> String {
    let (status, headers, text) = fetch(state, Method::GET, "/robots.txt").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/plain; charset=utf-8");
    text
}

fn hidden_from_search(state: &AppState) {
    let mut settings = (*state.services.settings()).clone();
    settings.site.indexing = false;
    state.services.replace_settings(settings);
}

#[tokio::test]
async fn robots_txt_отдаётся_текстом_и_пускает_сборщики_превью() {
    let Some(h) = http().await else { return };
    let text = robots_text(&h.state).await;
    assert!(text.contains("User-agent: TelegramBot"), "{text}");
    assert!(text.ends_with("User-agent: *\nDisallow: /api/\n"), "{text}");
    assert!(!text.contains("Disallow: /admin"), "{text}");
    let owner = h.owner().await;
    let (status, _) = h
        .write(
            Method::PUT,
            "/api/admin/settings/site",
            &owner,
            json!({ "indexing": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(robots_text(&h.state).await, text);
    let (status, page) = h.get("/api/admin/audit?action=settings.site", &owner).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(item["title"], "Изменён показ сайта в поиске и превью");
    assert_eq!(item["target"]["link"], "/admin/settings/general#seo");
    assert!(
        item["fields"].as_array().unwrap().contains(&json!({
            "key": "indexing",
            "label": "Индексация",
            "value": "нет"
        })),
        "{page}"
    );
    h.db.cleanup().await;
}

#[tokio::test]
async fn заголовок_x_robots_tag_закрывает_всё_кроме_главной_в_поиске() {
    let (state, dir) = web_state().await;
    let robots = |headers: &HeaderMap| {
        headers
            .get("x-robots-tag")
            .map(|value| value.to_str().unwrap().to_string())
    };
    for path in ["/", "/index.html"] {
        let (status, headers, _) = fetch(&state, Method::GET, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(robots(&headers), None, "{path}");
    }
    for path in [
        "/admin",
        "/admin/clients/42",
        "/admin/landing-preview",
        "/cabinet",
        "/cabinet/support/3",
        "/app",
        "/app/plans",
        "/pay/5",
        "/verify/0123456789abcdef",
        "/open-app",
        "/no-such-page",
        "/no-such-file.txt",
    ] {
        let (status, headers, body) = fetch(&state, Method::GET, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(
            robots(&headers).as_deref(),
            Some("noindex, nofollow"),
            "{path}"
        );
        assert!(body.contains("STEALTHNET"), "{path}");
    }
    let (status, headers, _) = fetch(&state, Method::GET, "/assets/main-1a2b.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(robots(&headers), None);
    let (status, headers, _) = fetch(&state, Method::GET, "/m/nodes/c2VjcmV0").await;
    assert_eq!(status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(robots(&headers).as_deref(), Some("noindex, nofollow"));
    let open = robots_text(&state).await;

    hidden_from_search(&state);
    for path in ["/", "/index.html", "/cabinet", "/admin"] {
        let (status, headers, _) = fetch(&state, Method::GET, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(
            robots(&headers).as_deref(),
            Some("noindex, nofollow"),
            "{path}"
        );
    }
    assert_eq!(robots_text(&state).await, open);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn сборщик_превью_получает_главную_и_кабинет_с_тегами_превью() {
    let (state, dir) = web_state().await;
    hidden_from_search(&state);
    for path in ["/", "/cabinet"] {
        let request = Request::builder()
            .uri(path)
            .header(header::USER_AGENT, "TelegramBot (like TwitterBot)")
            .body(Body::empty())
            .unwrap();
        let response = router(state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(
            html.contains("<meta property=\"og:title\""),
            "{path}: {html}"
        );
        assert!(html.contains("<meta name=\"robots\" content=\"noindex, nofollow\">"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
