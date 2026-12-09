use super::*;

const LIST: &str = "/api/admin/outgoing-webhooks";

async fn hook(h: &Http, token: &str, url: &str, events: Value) -> (StatusCode, Value) {
    h.write(
        Method::POST,
        LIST,
        token,
        json!({ "name": "CRM", "url": url, "events": events }),
    )
    .await
}

#[tokio::test]
async fn выключенный_модуль_вебхуков_закрывает_все_адреса() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    for (method, path) in [
        (Method::GET, LIST.to_string()),
        (Method::POST, format!("{LIST}/1/test")),
        (Method::GET, format!("{LIST}/1/deliveries")),
        (Method::POST, format!("{LIST}/1/deliveries/1/retry")),
    ] {
        let (status, _, body) = h
            .send(method.clone(), &path, Some(&owner), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
        assert_eq!(body["error"]["code"], "module.disabled", "{path}");
    }
    let (status, body) = hook(
        &h,
        &owner,
        "https://crm.example.com/hook",
        json!(["payment_paid"]),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    h.db.cleanup().await;
}

#[tokio::test]
async fn ключ_подписи_вебхука_показывается_один_раз() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let (status, body) = h
        .write(
            Method::PATCH,
            "/api/admin/modules/webhooks",
            &owner,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = h.get(LIST, &support).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = hook(
        &h,
        &owner,
        "https://169.254.169.254/latest",
        json!(["payment_paid"]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("внутренней сети")
    );
    let (status, created) = hook(
        &h,
        &owner,
        "https://crm.example.com/hook",
        json!(["payment_paid", "ticket_opened"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let secret = created["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("whsec_"));
    let id = created["endpoint"]["id"].as_i64().unwrap();
    assert_eq!(created["endpoint"]["active"], true);
    let (status, list) = h.get(LIST, &owner).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(!list.to_string().contains(&secret));
    let hint = list["endpoints"][0]["key_hint"].as_str().unwrap();
    assert!(hint.starts_with("whsec_…"));
    assert!(
        secret
            .trim_end_matches('=')
            .ends_with(hint.trim_start_matches("whsec_…"))
    );
    assert_eq!(
        list["endpoints"][0]["events"],
        json!(["payment_paid", "ticket_opened"])
    );
    assert_eq!(list["rules"]["attempts"], 8);
    let money = list["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "payment_paid")
        .unwrap();
    assert_eq!(money["group"], "Деньги");
    assert_eq!(money["allowed"], true);
    let (status, body) = h
        .write(
            Method::PUT,
            &format!("{LIST}/{id}"),
            &owner,
            json!({ "name": "CRM — оплаты", "url": "https://crm.example.com/hook", "events": ["payment_paid"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "CRM — оплаты");
    assert!(!body.to_string().contains(&secret));
    let (status, created) = h
        .write(
            Method::POST,
            "/api/admin/api-keys",
            &owner,
            json!({ "name": "Интеграция", "permissions": ["settings"], "expires_in_days": 30, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let key = created["token"].as_str().unwrap().to_string();
    let (status, _) = h.get(LIST, &key).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = hook(
        &h,
        &key,
        "https://crm.example.com/b",
        json!(["payment_paid"]),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = h
        .send(
            Method::POST,
            &format!("{LIST}/{id}/secret"),
            Some(&key),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, rotated) = h
        .send(
            Method::POST,
            &format!("{LIST}/{id}/secret"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    assert_ne!(rotated["secret"], secret.as_str());
    let (status, _, body) = h
        .send(
            Method::POST,
            &format!("{LIST}/{id}/disable"),
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active"], false);
    assert_eq!(body["disabled_reason"], "manual");
    let (status, page) = h
        .get("/api/admin/audit?action=webhooks.created", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"][0]["title"], "Добавлен адрес вебхука");
    assert!(!page.to_string().contains(&secret));
    assert!(!page.to_string().contains("/hook"));
    let (status, _, body) = h
        .send(Method::DELETE, &format!("{LIST}/{id}"), Some(&owner), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = h.get(LIST, &owner).await;
    assert_eq!(list["endpoints"], json!([]));
    h.db.cleanup().await;
}
