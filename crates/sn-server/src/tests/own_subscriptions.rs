use super::app_links::{mini, subscription};
use super::*;

const ACCESS: &str = "/api/admin/settings/client_access";

#[tokio::test]
async fn клиент_называет_и_удаляет_свою_подписку_через_http() {
    let Some(h) = http().await else { return };
    let client = h.client(5_093_120_301).await;
    let id = subscription(&h, client, 20_301).await;
    let token = mini(&h, client).await;
    let stranger = h.client(5_093_120_302).await;
    let foreign = mini(&h, stranger).await;
    let path = |tail: &str| format!("/api/client/subscriptions/{}/{tail}", id.0);
    let calls = [
        (Method::PUT, path("name"), json!({ "name": "Дом" })),
        (Method::PUT, path("archive"), json!({ "archived": true })),
        (
            Method::POST,
            path("delete"),
            json!({ "loss_accepted": true }),
        ),
    ];
    for (method, path, body) in &calls {
        let (status, _, _) = h.send(method.clone(), path, None, Some(body.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        let (status, answer) = h.write(method.clone(), path, &foreign, body.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    }

    let (status, body) = h
        .write(
            Method::PUT,
            &path("name"),
            &token,
            json!({ "name": " Дом " }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = h.get("/api/client/subscriptions", &token).await;
    assert_eq!(list[0]["subscription"]["client_name"], "Дом");
    let (status, body) = h
        .write(
            Method::PUT,
            &path("name"),
            &token,
            json!({ "name": "я".repeat(31) }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "subscription.name_long");

    h.services().set_remna(Some(h.remna.clone()));
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["delete"], false);
    let (status, body) = h
        .write(
            Method::POST,
            &path("delete"),
            &token,
            json!({ "loss_accepted": true }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "subscription.delete_off");

    let owner = h.owner().await;
    let access = json!({ "miniapp": true, "site_login": true, "self_devices": true, "self_reissue": true, "self_delete": true });
    let (status, saved) = h.write(Method::PUT, ACCESS, &owner, access.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let mut old = access;
    old.as_object_mut().unwrap().remove("self_delete");
    let (_, saved) = h.write(Method::PUT, ACCESS, &owner, old).await;
    assert_eq!(
        saved["self_delete"], true,
        "старая админка настройку не сбрасывает"
    );
    h.services().set_remna(Some(h.remna.clone()));
    let (_, _, site) = h.send(Method::GET, "/api/public/site", None, None).await;
    assert_eq!(site["client_access"]["delete"], true);

    let (status, body) = h
        .write(Method::POST, &path("delete"), &token, json!({}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "subscription.delete_confirm");
    let (status, body) = h
        .write(
            Method::POST,
            &path("delete"),
            &token,
            json!({ "loss_accepted": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = h.get("/api/client/subscriptions", &token).await;
    assert_eq!(list, json!([]));
    h.db.cleanup().await;
}
