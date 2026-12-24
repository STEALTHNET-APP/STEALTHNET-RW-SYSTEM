use super::*;

const PATH: &str = "/api/admin/settings/highlights";

async fn upload(h: &Http, token: &str, place: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("{PATH}/images/{place}"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(bytes))
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_json(response).await)
}

async fn picture(h: &Http, token: &str, place: &str, fill: u8) -> Value {
    let side = if place == "cover" { 256 } else { 1080 };
    let (status, image) = upload(h, token, place, logo_png(side, side, fill)).await;
    assert_eq!(status, StatusCode::OK, "{image}");
    json!({ "tag": image["tag"], "kind": image["kind"] })
}

async fn shown(h: &Http) -> Value {
    let (status, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(status, StatusCode::OK);
    site["highlights"].clone()
}

async fn file(h: &Http, path: &str) -> (StatusCode, HeaderMap) {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    (response.status(), response.headers().clone())
}

async fn age(h: &Http) {
    let mut conn = h.state.services.store().conn().await.unwrap();
    sqlx::query("UPDATE site_assets SET updated_at = now() - interval '2 hours'")
        .execute(conn.conn())
        .await
        .unwrap();
}

fn path_of(picture: &Value) -> String {
    format!(
        "/api/public/highlights/{}.png",
        picture["tag"].as_str().unwrap()
    )
}

#[tokio::test]
async fn подборки_правит_только_право_настроек() {
    let Some(h) = http().await else { return };
    for (email, role) in [
        ("support@example.com", AdminRole::Support),
        ("viewer@example.com", AdminRole::ReadOnly),
    ] {
        let token = h.admin(email, role).await;
        let (status, _) = h.get(PATH, &token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{email}");
        let (status, _) = h
            .write(Method::PUT, PATH, &token, json!({ "items": [] }))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{email}");
        let (status, _) = upload(&h, &token, "cover", logo_png(256, 256, 1)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{email}");
    }
    h.db.cleanup().await;
}

#[tokio::test]
async fn клиент_видит_только_включённые_подборки_по_порядку() {
    let Some(h) = http().await else { return };
    let owner = h.admin("owner@example.com", AdminRole::Owner).await;
    assert_eq!(shown(&h).await, Value::Null);
    let (status, view) = h.get(PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["items"], json!([]));
    assert_eq!(view["limits"]["items"], json!(10));
    assert!(!view["sections"].as_array().unwrap().is_empty());

    let cover = picture(&h, &owner, "cover", 1).await;
    let banner = picture(&h, &owner, "banner", 2).await;
    let item = |title: &str, on: bool| {
        json!({
            "on": on,
            "title": { "ru": title, "en": "Sale" },
            "cover": cover,
            "cabinet": title != "Вторая",
            "seconds": 5,
            "banners": [{
                "image": banner,
                "button": { "label": { "ru": "Тарифы" }, "to": "plans" }
            }]
        })
    };
    let (status, saved) = h
        .write(
            Method::PUT,
            PATH,
            &owner,
            json!({ "items": [item("Вторая", true), item("Черновик", false), item("Первая", true)] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(saved["bytes"].as_i64().unwrap() > 0);
    let list = shown(&h).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["title"], json!({ "ru": "Вторая", "en": "Sale" }));
    assert_eq!(list[0]["cabinet"], json!(false));
    assert_eq!(list[0]["miniapp"], json!(true));
    assert_eq!(list[0]["seconds"], json!(5));
    assert_eq!(list[1]["title"]["ru"], json!("Первая"));
    assert_eq!(list[1]["banners"][0]["button"]["to"], json!("plans"));

    let (status, headers) = file(&h, list[1]["cover"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    for path in [
        "/api/public/highlights/0123456789abcdef.png",
        "/api/public/highlights/plain",
        &path_of(&cover).replace(".png", ".jpg"),
    ] {
        assert_eq!(file(&h, path).await.0, StatusCode::NOT_FOUND, "{path}");
    }

    let (status, _) = h
        .write(Method::PUT, PATH, &owner, json!({ "items": [] }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shown(&h).await, Value::Null);
    let mut conn = h.state.services.store().conn().await.unwrap();
    assert_eq!(conn.settings().get("core.highlights").await.unwrap(), None);
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn ненужные_картинки_удаляются_а_нужные_остаются() {
    let Some(h) = http().await else { return };
    let owner = h.admin("owner@example.com", AdminRole::Owner).await;
    let cover = picture(&h, &owner, "cover", 1).await;
    let first = picture(&h, &owner, "banner", 2).await;
    let second = picture(&h, &owner, "banner", 3).await;
    let save = async |banners: Value| {
        let (status, saved) = h
            .write(
                Method::PUT,
                PATH,
                &owner,
                json!({ "items": [{
                    "on": true,
                    "title": { "ru": "Новости" },
                    "cover": cover,
                    "banners": banners
                }] }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    };
    save(json!([{ "image": first }, { "image": second }])).await;
    age(&h).await;
    let fresh = picture(&h, &owner, "banner", 4).await;
    save(json!([{ "image": first }])).await;
    assert_eq!(file(&h, &path_of(&cover)).await.0, StatusCode::OK);
    assert_eq!(file(&h, &path_of(&first)).await.0, StatusCode::OK);
    assert_eq!(file(&h, &path_of(&second)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(file(&h, &path_of(&fresh)).await.0, StatusCode::OK);
    h.db.cleanup().await;
}

#[tokio::test]
async fn светлые_картинки_отдаются_клиенту_и_живут_пока_стоят_в_подборке() {
    let Some(h) = http().await else { return };
    let owner = h.admin("owner@example.com", AdminRole::Owner).await;
    let cover = picture(&h, &owner, "cover", 1).await;
    let banner = picture(&h, &owner, "banner", 2).await;
    let cover_light = picture(&h, &owner, "cover", 3).await;
    let banner_light = picture(&h, &owner, "banner", 4).await;
    let save = async |item: Value| {
        let (status, saved) = h
            .write(Method::PUT, PATH, &owner, json!({ "items": [item] }))
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        saved
    };
    let plain = json!({
        "on": true,
        "title": { "ru": "Новости" },
        "cover": cover,
        "banners": [{ "image": banner }]
    });
    let mut light = plain.clone();
    light["cover_light"] = json!({ "tag": cover_light["tag"] });
    light["banners"][0]["image_light"] = json!({ "tag": banner_light["tag"] });

    let before = save(plain.clone()).await["bytes"].as_i64().unwrap();
    let list = shown(&h).await;
    assert!(list[0].get("cover_light").is_none());
    assert!(list[0]["banners"][0].get("image_light").is_none());
    let saved = save(light).await;
    assert!(saved["bytes"].as_i64().unwrap() > before);
    age(&h).await;
    let list = shown(&h).await;
    assert_eq!(list[0]["cover"], json!(path_of(&cover)));
    assert_eq!(list[0]["cover_light"], json!(path_of(&cover_light)));
    assert_eq!(
        list[0]["banners"][0]["image_light"],
        json!(path_of(&banner_light))
    );

    let mut one = plain.clone();
    one["cover_light"] = cover_light.clone();
    save(one).await;
    for (picture, status) in [
        (&cover, StatusCode::OK),
        (&banner, StatusCode::OK),
        (&cover_light, StatusCode::OK),
        (&banner_light, StatusCode::NOT_FOUND),
    ] {
        assert_eq!(file(&h, &path_of(picture)).await.0, status);
    }

    let mut lost = plain;
    lost["banners"][0]["image_light"] = banner_light;
    let (status, body) = h
        .write(Method::PUT, PATH, &owner, json!({ "items": [lost] }))
        .await;
    assert!(status.is_client_error(), "{body}");
    assert_eq!(body["error"]["code"], json!("highlights.invalid"));
    h.db.cleanup().await;
}

#[tokio::test]
async fn неподходящие_картинки_и_недоделанные_подборки_не_принимаются() {
    let Some(h) = http().await else { return };
    let owner = h.admin("owner@example.com", AdminRole::Owner).await;
    let mut heavy = logo_png(1080, 1080, 1);
    heavy.resize(501 * 1024, 0);
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 9 9\"/>".to_vec();
    for (place, bytes, code) in [
        ("banner", Vec::new(), "highlights_image.empty"),
        ("banner", heavy.clone(), "highlights_image.too_heavy"),
        ("cover", heavy, "highlights_image.too_heavy"),
        ("banner", svg, "highlights_image.format"),
        (
            "banner",
            logo_png(100, 100, 1),
            "highlights_image.too_small",
        ),
        (
            "banner",
            logo_png(5000, 300, 1),
            "highlights_image.too_large",
        ),
    ] {
        let (status, body) = upload(&h, &owner, place, bytes).await;
        assert!(status.is_client_error(), "{code}: {status}");
        assert_eq!(body["error"]["code"], json!(code), "{body}");
    }
    let (status, _) = upload(&h, &owner, "other", logo_png(256, 256, 1)).await;
    assert!(status.is_client_error());

    let lost = json!({ "tag": "0123456789abcdef" });
    for item in [
        json!({ "on": true, "title": { "ru": "Пусто" } }),
        json!({ "title": { "ru": "Нет картинки" }, "cover": lost }),
    ] {
        let (status, body) = h
            .write(Method::PUT, PATH, &owner, json!({ "items": [item] }))
            .await;
        assert!(status.is_client_error(), "{body}");
        assert_eq!(body["error"]["code"], json!("highlights.invalid"), "{body}");
    }
    assert_eq!(shown(&h).await, Value::Null);
    h.db.cleanup().await;
}
