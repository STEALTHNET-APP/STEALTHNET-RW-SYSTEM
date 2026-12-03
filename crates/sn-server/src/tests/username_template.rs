use super::*;

const PATH: &str = "/api/admin/settings/username_template";
const PREVIEW: &str = "/api/admin/settings/username_template/preview";

fn names(examples: &serde_json::Value) -> Vec<(String, bool)> {
    examples
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap().to_string(),
                e["fallback"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn owned(rows: &[(&str, bool)]) -> Vec<(String, bool)> {
    rows.iter().map(|(n, f)| (n.to_string(), *f)).collect()
}

#[tokio::test]
async fn шаблон_имени_проверяется_показывается_и_сохраняется() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let anna = h.admin("anna@example.com", AdminRole::Admin).await;
    let help = h.admin("help@example.com", AdminRole::Support).await;

    let (status, view) = h.get(PATH, &owner).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["template"], "");
    assert_eq!(view["max"], 160);
    assert_eq!(
        names(&view["examples"]),
        owned(&[
            ("ivan_petrov", false),
            ("tg5093118423", false),
            ("anna_k", false),
            ("id1027", false)
        ])
    );
    assert_eq!(view["examples"][0]["client"], "nick");
    assert_eq!(view["examples"][0]["second"], "ivan_petrov_2");
    assert_eq!(view["examples"][0]["telegram_id"], 5_093_118_422_i64);
    assert_eq!(view["examples"][2]["email"], "anna.k@mail.ru");
    assert_eq!(view["examples"][3]["client"], "other");

    assert_eq!(h.get(PATH, &help).await.0, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(
            Method::POST,
            PREVIEW,
            &help,
            json!({ "template": "ID_{telegram_id}" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = h
        .write(
            Method::PUT,
            PATH,
            &help,
            json!({ "template": "ID_{telegram_id}" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, preview) = h
        .write(
            Method::POST,
            PREVIEW,
            &anna,
            json!({ "template": "USER_{telegram_username}" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["error"], serde_json::Value::Null);
    assert_eq!(
        names(&preview["examples"]),
        owned(&[
            ("USER_ivan_petrov", false),
            ("tg5093118423", true),
            ("anna_k", true),
            ("id1027", true)
        ])
    );
    let (status, preview) = h
        .write(
            Method::POST,
            PREVIEW,
            &anna,
            json!({ "template": "user_{telegram_username}|user_{telegram_id}|user_email_{email}|user_{client_id}" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["error"], serde_json::Value::Null);
    assert_eq!(
        names(&preview["examples"]),
        owned(&[
            ("user_ivan_petrov", false),
            ("user_5093118423", false),
            ("user_email_anna_k", false),
            ("user_1027", false)
        ])
    );
    let (status, preview) = h
        .write(
            Method::POST,
            PREVIEW,
            &anna,
            json!({ "template": "ID {telegram_id}" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(
        preview["error"]
            .as_str()
            .unwrap()
            .starts_with("Пробелы нельзя"),
        "{preview}"
    );
    assert_eq!(preview["examples"], json!([]));

    let (status, body) = h
        .write(
            Method::PUT,
            PATH,
            &anna,
            json!({ "template": "ID_{telegram}" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "settings.username_template_invalid");
    assert_eq!(
        body["error"]["message"],
        "Подстановки {telegram} нет, можно: {telegram_id}, {telegram_username}, {email}, {client_id}"
    );
    assert_eq!(h.get(PATH, &owner).await.1["template"], "");

    let (status, saved) = h
        .write(
            Method::PUT,
            PATH,
            &anna,
            json!({ "template": " ID_{telegram_id} " }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["template"], "ID_{telegram_id}");
    assert_eq!(
        names(&saved["examples"]),
        owned(&[
            ("ID_5093118422", false),
            ("ID_5093118423", false),
            ("anna_k", true),
            ("id1027", true)
        ])
    );
    assert_eq!(
        h.services().settings().username_template.as_str(),
        "ID_{telegram_id}"
    );
    let (status, page) = h
        .get("/api/admin/audit?action=settings.username_template", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let item = &page["items"][0];
    assert_eq!(
        item["title"],
        "Изменён шаблон имени пользователя в Remnawave"
    );
    assert_eq!(item["actor"]["email"], "anna@example.com");
    assert_eq!(item["target"]["link"], "/admin/settings/remnawave");
    assert_eq!(
        item["changes"],
        json!([{ "label": "Шаблон имени", "before": "—", "after": "ID_{telegram_id}" }])
    );

    let (status, saved) = h
        .write(
            Method::PUT,
            PATH,
            &owner,
            json!({ "template": "ID_{telegram_id}" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, page) = h
        .get("/api/admin/audit?action=settings.username_template", &owner)
        .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1, "{page}");

    let (status, saved) = h
        .write(Method::PUT, PATH, &owner, json!({ "template": "" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["template"], "");
    assert!(h.services().settings().username_template.is_empty());
    let mut conn = h.services().store().conn().await.unwrap();
    let stored = conn
        .settings()
        .get_as::<String>(sn_domain::settings::keys::REMNA_USERNAME_TEMPLATE)
        .await
        .unwrap();
    assert_eq!(stored, None);
    drop(conn);
    h.db.cleanup().await;
}
