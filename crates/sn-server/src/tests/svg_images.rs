use super::*;

const GOOD: &str = r##"<?xml version="1.0" encoding="UTF-8"?><svg viewBox="0 0 1200 400"><defs><linearGradient id="g"><stop stop-color="#0a7"/></linearGradient></defs><path fill="url(#g)" d="M0 0h1200v400H0z"/></svg>"##;

async fn upload(h: &Http, token: &str, path: &str, kind: &str, svg: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, kind)
        .body(Body::from(svg.as_bytes().to_vec()))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

#[tokio::test]
async fn svg_загружается_для_лендинга_мини_приложения_и_кабинета() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    for place in ["landing", "miniapp", "cabinet"] {
        let path = format!("/api/admin/settings/{place}/images");
        let (status, image) = upload(&h, &owner, &path, "image/svg+xml", GOOD).await;
        assert_eq!(status, StatusCode::OK, "{place}: {image}");
        assert_eq!(image["kind"], "svg");
        assert_eq!(image["width"], 1200);
        assert_eq!(image["height"], 400);
        let tag = image["tag"].as_str().unwrap();
        let url = format!("/api/public/{place}/{tag}.svg");
        assert_eq!(image["url"], url.as_str());

        let request = Request::builder()
            .uri(url.as_str())
            .body(Body::empty())
            .unwrap();
        let response = router(h.state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers().clone();
        assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(policy.starts_with("default-src 'none'"), "{policy}");
        assert!(policy.ends_with("sandbox"), "{policy}");

        let css = json!({ "page": format!(".x {{ background: url(\"{url}\") }}") });
        let body = match place {
            "landing" => json!({ "blocks": [], "css": css }),
            _ => json!({ "css": css }),
        };
        let (status, saved) = h
            .write(
                Method::PUT,
                &format!("/api/admin/settings/{place}"),
                &owner,
                body,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{place}: {saved}");
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn опасный_svg_не_сохраняется_ни_под_каким_типом() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let heavy = format!(
        "<svg viewBox=\"0 0 9 9\">{}</svg>",
        " ".repeat(sn_domain::image::SVG_MAX_BYTES)
    );
    for place in ["landing", "miniapp", "cabinet"] {
        let path = format!("/api/admin/settings/{place}/images");
        for bad in [
            r#"<svg viewBox="0 0 9 9"><script>alert(1)</script></svg>"#,
            r#"<svg viewBox="0 0 9 9" onload="alert(1)"></svg>"#,
            r#"<svg viewBox="0 0 9 9"><foreignObject/></svg>"#,
            r#"<svg viewBox="0 0 9 9"><image href="https://evil.example/x.png"/></svg>"#,
            r#"<svg viewBox="0 0 9 9"><path style="fill:&#117;rl(//evil.example/x)"/></svg>"#,
            r#"<svg><path d="M0 0"/></svg>"#,
            heavy.as_str(),
        ] {
            for kind in ["image/svg+xml", "image/png"] {
                let (status, body) = upload(&h, &owner, &path, kind, bad).await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
                assert_eq!(
                    body["error"]["code"],
                    format!("{place}_image.svg").as_str(),
                    "{body}"
                );
            }
        }
        let bomb =
            r#"<!DOCTYPE svg [<!ENTITY a "aa">]><svg viewBox="0 0 9 9"><text>&a;</text></svg>"#;
        let (status, body) = upload(&h, &owner, &path, "image/svg+xml", bomb).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    for path in ["/api/admin/settings/logo", "/api/admin/settings/favicon"] {
        let (status, body) = upload(&h, &owner, path, "image/png", GOOD).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    h.db.cleanup().await;
}
