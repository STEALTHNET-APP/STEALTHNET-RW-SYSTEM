use super::*;
use sn_domain::access::Permission;
use sn_remnawave::fake::Fault;

const LIST: &str = "/api/admin/subscriptions";
const PREVIEW: &str = "/api/admin/subscriptions/bulk-delete/preview";
const DELETE: &str = "/api/admin/subscriptions/bulk-delete";

pub(super) async fn staff(h: &Http, email: &str, permissions: &[Permission]) -> String {
    let hash = sn_services::auth::hash_password(PASSWORD).unwrap();
    {
        let mut conn = h.services().store().conn().await.unwrap();
        let admin = conn
            .admins()
            .create(&NewAdmin {
                email: email.into(),
                password_hash: hash,
                role: AdminRole::Custom,
                must_change_password: false,
            })
            .await
            .unwrap();
        conn.admins()
            .set_access(admin.id, AdminRole::Custom, permissions, None, false, None)
            .await
            .unwrap();
    }
    h.login(email).await
}

async fn granted(h: &Http, owner: &str, client: ClientId, tariff: &Tariff) -> i64 {
    let (status, granted) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/grant", client.0),
            owner,
            json!({ "tariff_id": tariff.id.0, "period_id": tariff.periods[0].id.0 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    let public: Uuid = serde_json::from_value(granted["order_id"].clone()).unwrap();
    let order = {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.orders().by_public_id(public).await.unwrap().id
    };
    h.services().fulfillment().run(order).await.unwrap();
    let (_, card) = h
        .get(&format!("/api/admin/clients/{}", client.0), owner)
        .await;
    card["subscriptions"][0]["id"].as_i64().unwrap()
}

#[tokio::test]
async fn список_подписок_права_страницы_и_удаление() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let stranger = staff(&h, "money@example.com", &[Permission::Money]).await;
    let reader = staff(
        &h,
        "reader@example.com",
        &[Permission::ClientsRead, Permission::ClientsDelete],
    )
    .await;
    let manager = staff(
        &h,
        "manager@example.com",
        &[Permission::ClientsRead, Permission::ClientsWrite],
    )
    .await;
    let cleaner = staff(
        &h,
        "cleaner@example.com",
        &[
            Permission::ClientsRead,
            Permission::ClientsWrite,
            Permission::ClientsDelete,
        ],
    )
    .await;
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    let tariff = h.tariff().await;
    let mut ids = Vec::new();
    for n in 0..3 {
        let client = h.client(5_300_000_001 + n).await;
        ids.push(granted(&h, &owner, client, &tariff).await);
    }

    assert_eq!(h.get(LIST, &stranger).await.0, StatusCode::FORBIDDEN);
    let (status, page) = h.get(&format!("{LIST}?limit=2"), &reader).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["items"][0]["id"], ids[0]);
    assert_eq!(page["items"][0]["tariff_name"], tariff.name);
    assert_eq!(page["items"][0]["kind"], "manual");
    assert_eq!(page["items"][0]["status"], "active");
    let next = page["next"].as_str().unwrap();
    let (_, rest) = h
        .get(&format!("{LIST}?limit=2&after={next}"), &reader)
        .await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert_eq!(rest["items"][0]["id"], ids[2]);
    assert!(rest["next"].is_null());
    for bad in ["status=dead", "sort=traffic", "after=7", "ends=0"] {
        let (status, body) = h.get(&format!("{LIST}?{bad}"), &reader).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }

    let body = json!({ "ids": ids });
    for url in [PREVIEW, DELETE] {
        for cookie in [&stranger, &reader, &manager] {
            let (status, _) = h.write(Method::POST, url, cookie, body.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{url}");
        }
    }
    let (status, preview) = h.write(Method::POST, PREVIEW, &cleaner, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["found"], 3);
    assert_eq!(preview["active"], 3);
    assert_eq!(preview["paid"], 0);

    h.remna.fail_on("delete_user", Fault::Unavailable);
    let (status, result) = h.write(Method::POST, DELETE, &cleaner, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["stopped"], true);
    assert_eq!(result["deleted"], json!([]));
    assert_eq!(result["failed"][0]["code"], "remnawave.unavailable");
    assert_eq!(result["failed"][1]["code"], "subscription.remna_skipped");

    let (status, result) = h.write(Method::POST, DELETE, &cleaner, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["deleted"], json!(ids));
    assert_eq!(result["stopped"], false);
    let (_, result) = h.write(Method::POST, DELETE, &cleaner, body).await;
    assert_eq!(result["already"], json!(ids));
    let (_, empty) = h.get(LIST, &reader).await;
    assert_eq!(empty["items"], json!([]));
    h.db.cleanup().await;
}
