use super::*;

const ADMIN_PATH: &str = "/api/admin/settings/faq";
const CLIENT_PATH: &str = "/api/client/faq";
const LANGUAGES: &str = "/api/admin/settings/languages";

async fn site_flag(h: &Http) -> Value {
    let (status, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(status, StatusCode::OK);
    site["faq"].clone()
}

async fn save(h: &Http, owner: &str, body: Value) -> Value {
    let (status, saved) = h.write(Method::PUT, ADMIN_PATH, owner, body).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    saved
}

async fn questions(h: &Http, token: &str) -> Vec<String> {
    let (status, shown) = h.get(CLIENT_PATH, token).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    shown["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["question"].as_str().unwrap().to_string())
        .collect()
}

async fn shown_in(h: &Http, token: &str, lang: &str) -> Value {
    let request = Request::builder()
        .method(Method::GET)
        .uri(CLIENT_PATH)
        .header(crate::lang::HEADER, lang)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router(h.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await["items"].clone()
}

async fn english(h: &Http, owner: &str, on: bool) {
    let (status, body) = h
        .write(
            Method::PUT,
            LANGUAGES,
            owner,
            json!({ "english": on, "default": "ru" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn item(question: &str, answer: &str, on: bool) -> Value {
    json!({ "on": on, "question": { "ru": question }, "answer": { "ru": answer } })
}

#[tokio::test]
async fn раздел_вопросов_выключен_пока_владелец_его_не_включит() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let token = h.client_token(h.client(7301).await).await;

    let (status, view) = h.get(ADMIN_PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["on"], false);
    assert_eq!(view["items"], json!([]));
    assert_eq!(view["english"], false);
    assert_eq!(
        view["limits"],
        json!({ "items": 50, "question": 200, "answer": 2000 })
    );
    assert_eq!(site_flag(&h).await, false);
    assert!(questions(&h, &token).await.is_empty());
    let (status, _, _) = h.send(Method::GET, CLIENT_PATH, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    save(&h, &owner, json!({ "on": true, "items": [] })).await;
    assert_eq!(site_flag(&h).await, false);

    let draft = json!([
        item("Как продлить?", "Откройте тарифы", true),
        item("Черновик", "Ещё пишем", false),
        item("Где ключ?", "В профиле", true),
    ]);
    let saved = save(&h, &owner, json!({ "on": false, "items": draft })).await;
    assert_eq!(saved["items"], draft);
    assert_eq!(site_flag(&h).await, false);
    assert!(questions(&h, &token).await.is_empty());

    save(&h, &owner, json!({ "on": true, "items": draft })).await;
    assert_eq!(site_flag(&h).await, true);
    assert_eq!(questions(&h, &token).await, ["Как продлить?", "Где ключ?"]);

    let moved = json!([draft[2], draft[0], draft[1]]);
    save(&h, &owner, json!({ "on": true, "items": moved })).await;
    assert_eq!(h.get(ADMIN_PATH, &owner).await.1["items"], moved);
    assert_eq!(questions(&h, &token).await, ["Где ключ?", "Как продлить?"]);

    save(&h, &owner, json!({ "on": true, "items": [draft[1]] })).await;
    assert_eq!(site_flag(&h).await, false);
    assert!(questions(&h, &token).await.is_empty());

    save(&h, &owner, json!({ "on": false, "items": [] })).await;
    let mut conn = h.services().store().conn().await.unwrap();
    let stored = conn
        .settings()
        .get(sn_domain::settings::keys::FAQ)
        .await
        .unwrap();
    assert!(stored.is_none());
    drop(conn);
    h.db.cleanup().await;
}

#[tokio::test]
async fn вопросы_отдаются_на_языке_клиента() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let token = h.client_token(h.client(7302).await).await;
    save(
        &h,
        &owner,
        json!({ "on": true, "items": [
            {
                "question": { "ru": "Как продлить?", "en": "How do I renew?" },
                "answer": { "ru": "Откройте тарифы", "en": "Open <b>Plans</b>" }
            },
            item("Где ключ?", "В профиле", true)
        ] }),
    )
    .await;
    assert_eq!(
        shown_in(&h, &token, "en").await[0]["question"],
        "Как продлить?"
    );

    english(&h, &owner, true).await;
    assert_eq!(h.get(ADMIN_PATH, &owner).await.1["english"], true);
    let shown = shown_in(&h, &token, "en").await;
    assert_eq!(
        shown,
        json!([
            { "question": "How do I renew?", "answer": "Open <b>Plans</b>" },
            { "question": "Где ключ?", "answer": "В профиле" }
        ])
    );
    assert_eq!(
        shown_in(&h, &token, "ru").await[0]["question"],
        "Как продлить?"
    );
    assert_eq!(questions(&h, &token).await[0], "Как продлить?");
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/client/locale",
            &token,
            json!({ "locale": "en" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(questions(&h, &token).await[0], "How do I renew?");

    english(&h, &owner, false).await;
    assert_eq!(questions(&h, &token).await[0], "Как продлить?");
    h.db.cleanup().await;
}

#[tokio::test]
async fn опасная_разметка_ответа_не_доходит_до_клиента() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let token = h.client_token(h.client(7303).await).await;
    let good = "<b>Да</b>, <a href=\"https://example.com/a\">тут</a>";
    save(
        &h,
        &owner,
        json!({ "on": true, "items": [item("Есть?", good, true)] }),
    )
    .await;
    assert_eq!(
        h.get(CLIENT_PATH, &token).await.1["items"][0]["answer"],
        good
    );

    for raw in [
        "<script>alert(1)</script>",
        "<img src=x onerror=alert(1)>",
        "<iframe src=\"https://example.com\"></iframe>",
        "<b onclick=\"alert(1)\">текст</b>",
        "<a href=\"javascript:alert(1)\">ссылка</a>",
    ] {
        let (status, body) = h
            .write(
                Method::PUT,
                ADMIN_PATH,
                &owner,
                json!({ "on": true, "items": [item("Есть?", raw, true)] }),
            )
            .await;
        if status == StatusCode::OK {
            let shown = h.get(CLIENT_PATH, &token).await.1.to_string();
            for bad in [
                "<script",
                "<img",
                "<iframe",
                "<b onclick",
                "href=\\\"javascript",
            ] {
                assert!(!shown.contains(bad), "{raw} -> {shown}");
            }
        } else {
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert_eq!(body["error"]["code"], "faq.invalid");
        }
    }

    let (status, cleaned) = h
        .write(
            Method::POST,
            &format!("{ADMIN_PATH}/clean"),
            &owner,
            json!({ "html": "<p onclick=\"x()\">Текст <strong>важный</strong></p><script>alert(1)</script>" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cleaned}");
    let html = cleaned["html"].as_str().unwrap();
    assert!(html.contains("важный"), "{html}");
    assert!(
        !html.contains("script") && !html.contains("onclick"),
        "{html}"
    );

    let (status, body) = h
        .write(
            Method::PUT,
            ADMIN_PATH,
            &owner,
            json!({ "on": true, "items": [item("Есть?", " ", true)] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["message"], "Вопрос 1, ответ: напишите ответ");
    h.db.cleanup().await;
}

#[tokio::test]
async fn вопросы_правит_только_тот_кому_открыты_настройки() {
    let Some(h) = http().await else { return };
    h.owner().await;
    for (email, role) in [
        ("support@example.com", AdminRole::Support),
        ("viewer@example.com", AdminRole::ReadOnly),
    ] {
        let token = h.admin(email, role).await;
        assert_eq!(h.get(ADMIN_PATH, &token).await.0, StatusCode::FORBIDDEN);
        let (status, _) = h
            .write(Method::PUT, ADMIN_PATH, &token, json!({ "on": true }))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = h
            .write(
                Method::POST,
                &format!("{ADMIN_PATH}/clean"),
                &token,
                json!({ "html": "a" }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    assert_eq!(site_flag(&h).await, false);
    h.db.cleanup().await;
}

#[tokio::test]
async fn вопросы_лендинга_предлагаются_к_копированию_и_остаются_отдельными() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    english(&h, &owner, true).await;
    let landing = |title: &str| {
        json!({ "blocks": [{ "kind": "faq", "items": [
            {
                "title": { "ru": title, "en": "Works abroad?" },
                "text": { "ru": "Да, везде & всегда", "en": "Yes." }
            },
            { "title": "Есть возврат?", "text": "Да" }
        ] }] })
    };
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/landing",
            &owner,
            landing("Работает в поездках?"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, view) = h.get(ADMIN_PATH, &owner).await;
    assert_eq!(
        view["landing"],
        json!([
            {
                "on": true,
                "question": { "ru": "Работает в поездках?", "en": "Works abroad?" },
                "answer": { "ru": "Да, везде &amp; всегда", "en": "Yes." }
            },
            item("Есть возврат?", "Да", true)
        ])
    );
    assert_eq!(view["items"], json!([]));
    assert_eq!(site_flag(&h).await, false);

    let copied = view["landing"].clone();
    let saved = save(&h, &owner, json!({ "on": true, "items": copied })).await;
    assert_eq!(saved["items"], copied);
    let (status, body) = h
        .write(
            Method::PUT,
            "/api/admin/settings/landing",
            &owner,
            landing("Другой вопрос?"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(h.get(ADMIN_PATH, &owner).await.1["items"], copied);
    h.db.cleanup().await;
}

#[tokio::test]
async fn своя_ссылка_ведёт_в_вопросы_а_журнал_без_текстов() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let links = json!({ "profile": [{ "kind": "links", "items": [
        { "label": { "ru": "Частые вопросы" }, "to": "faq" }
    ] }] });
    let (status, saved) = h
        .write(Method::PUT, "/api/admin/settings/miniapp", &owner, links)
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let own = saved["profile"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| block["kind"] == "links")
        .unwrap();
    assert_eq!(own["items"][0]["to"], "faq");

    save(
        &h,
        &owner,
        json!({ "on": true, "items": [
            item("Секретный вопрос", "Секретный ответ", true),
            item("Черновик", "Ещё пишем", false)
        ] }),
    )
    .await;
    let (_, journal) = h.get("/api/admin/audit?limit=5", &owner).await;
    let id = journal["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["action"] == "settings.faq")
        .unwrap()["id"]
        .clone();
    let (status, entry) = h.get(&format!("/api/admin/audit/{id}"), &owner).await;
    assert_eq!(status, StatusCode::OK, "{entry}");
    let text = entry.to_string();
    for part in [
        "Изменены частые вопросы",
        "Раздел включён",
        "Скрытых вопросов",
    ] {
        assert!(text.contains(part), "{part} в {text}");
    }
    assert!(!text.contains("Секретный"), "{text}");
    h.db.cleanup().await;
}
