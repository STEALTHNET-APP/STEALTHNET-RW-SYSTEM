use super::*;
use sn_domain::access::Permission;
use sn_domain::payment::PaymentStatus;
use sn_remnawave::fake::Fault;

const PREVIEW: &str = "/api/admin/clients/bulk-delete/preview";
const DELETE: &str = "/api/admin/clients/bulk-delete";

fn squads(h: &Http) {
    h.remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Основной".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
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
    card["subscriptions"][0]["remna"]["user_id"]
        .as_i64()
        .unwrap()
}

async fn staff(h: &Http, email: &str, permissions: &[Permission]) -> String {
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

async fn card_status(h: &Http, owner: &str, client: ClientId) -> StatusCode {
    h.get(&format!("/api/admin/clients/{}", client.0), owner)
        .await
        .0
}

#[tokio::test]
async fn удаление_отмеченных_права_предел_сводка_и_журнал() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    let support = h.admin("support@example.com", AdminRole::Support).await;
    let manager = staff(
        &h,
        "manager@example.com",
        &[
            Permission::ClientsRead,
            Permission::ClientsWrite,
            Permission::Support,
            Permission::Money,
        ],
    )
    .await;
    let reader = staff(
        &h,
        "reader@example.com",
        &[Permission::ClientsRead, Permission::ClientsDelete],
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
    squads(&h);
    let tariff = h.tariff().await;
    let empty = h.client(5_200_000_001).await;
    let subscribed = h.client(5_200_000_002).await;
    let user = granted(&h, &owner, subscribed, &tariff).await;
    let paid = h.client(5_200_000_003).await;
    let payment = h.pending_payment(paid, &tariff).await;
    {
        let mut conn = h.services().store().conn().await.unwrap();
        conn.payments()
            .transition(payment.id, PaymentStatus::Paid, Some("tx-1"), None)
            .await
            .unwrap();
    }
    let open = h.client(5_200_000_004).await;
    let invoice = h.pending_payment(open, &tariff).await;
    let (status, body) = h
        .write(
            Method::POST,
            &format!("/api/admin/clients/{}/balance", open.0),
            &owner,
            json!({ "delta": { "minor": 15_000, "currency": "USD" }, "comment": "подарок", "idempotency_key": "bulk-1" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids = json!({ "ids": [empty.0, subscribed.0, paid.0, open.0] });

    for token in [&support, &manager, &reader] {
        let (status, body) = h.write(Method::POST, PREVIEW, token, ids.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, body) = h.write(Method::POST, DELETE, token, ids.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    assert_eq!(card_status(&h, &owner, empty).await, StatusCode::OK);

    let too_many: Vec<i64> = (1..=51).collect();
    let (status, body) = h
        .write(Method::POST, DELETE, &owner, json!({ "ids": too_many }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "client.bulk_limit");
    let (status, body) = h
        .write(Method::POST, DELETE, &owner, json!({ "ids": [] }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = h
        .write(Method::POST, PREVIEW, &owner, json!({ "ids": too_many }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["requested"], 51);

    let (status, preview) = h.write(Method::POST, PREVIEW, &owner, ids.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["requested"], 4);
    assert_eq!(preview["found"], 4);
    assert_eq!(preview["missing"], json!([]));
    assert_eq!(preview["remna_users"], 1);
    assert_eq!(preview["active"], 1);
    assert_eq!(preview["active_trial"], 0);
    assert_eq!(preview["balance_clients"], 1);
    assert_eq!(preview["balance"]["minor"], 15_000);
    assert_eq!(preview["paid_clients"], 1);
    assert_eq!(preview["paid"]["minor"], payment.amount.minor);
    let (status, masked) = h.write(Method::POST, PREVIEW, &cleaner, ids.clone()).await;
    assert_eq!(status, StatusCode::OK, "{masked}");
    assert_eq!(masked["found"], 4);
    assert_eq!(masked["remna_users"], 1);
    for hidden in ["balance", "paid"] {
        assert_eq!(masked[format!("{hidden}_clients")], 0, "{masked}");
        assert_eq!(masked[hidden]["minor"], 0, "{masked}");
    }
    assert_eq!(preview["autorenew"], 0);

    let (status, result) = h.write(Method::POST, DELETE, &owner, ids.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["deleted"],
        json!([empty.0, subscribed.0, paid.0, open.0])
    );
    assert_eq!(result["failed"], json!([]));
    for id in [empty, subscribed, paid, open] {
        assert_eq!(card_status(&h, &owner, id).await, StatusCode::NOT_FOUND);
    }
    assert!(h.remna.user(sn_domain::ids::RemnaUserId(user)).is_none());
    {
        let mut conn = h.services().store().conn().await.unwrap();
        assert_eq!(
            conn.payments().get(invoice.id).await.unwrap().status,
            PaymentStatus::Canceled
        );
        assert_eq!(
            conn.payments().get(payment.id).await.unwrap().status,
            PaymentStatus::Paid
        );
    }

    let (status, page) = h
        .get("/api/admin/audit?action=client.deleted", &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 4, "{page}");
    for item in items {
        assert_eq!(item["title"], "Клиент удалён");
        assert_eq!(item["actor"]["email"], "owner@example.com");
        let bulk = item["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == "bulk")
            .unwrap_or_else(|| panic!("{item}"));
        assert_eq!(bulk["label"], "Удалён вместе с другими отмеченными");
        assert_eq!(bulk["value"], "да");
    }

    let (status, again) = h.write(Method::POST, DELETE, &owner, ids.clone()).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["deleted"], json!([]));
    assert_eq!(again["failed"][0]["code"], "not_found");
    assert_eq!(again["failed"].as_array().unwrap().len(), 4);
    let (status, preview) = h.write(Method::POST, PREVIEW, &owner, ids).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["found"], 0);
    assert_eq!(preview["missing"].as_array().unwrap().len(), 4);
    h.db.cleanup().await;
}

#[tokio::test]
async fn сбой_remnawave_отдаёт_причины_а_неудалённые_остаются_целыми() {
    let Some(h) = http().await else { return };
    let owner = h.owner().await;
    squads(&h);
    let tariff = h.tariff().await;
    let first = h.client(5_200_000_101).await;
    let first_user = granted(&h, &owner, first, &tariff).await;
    let empty = h.client(5_200_000_102).await;
    let second = h.client(5_200_000_103).await;
    let second_user = granted(&h, &owner, second, &tariff).await;

    h.remna.fail_on("delete_user", Fault::Unavailable);
    let (status, result) = h
        .write(
            Method::POST,
            DELETE,
            &owner,
            json!({ "ids": [first.0, empty.0, second.0] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["deleted"], json!([empty.0]));
    assert_eq!(result["failed"][0]["id"], first.0);
    assert_eq!(result["failed"][0]["code"], "remnawave.unavailable");
    assert!(
        result["failed"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Remnawave недоступна"),
        "{result}"
    );
    assert_eq!(result["failed"][1]["id"], second.0);
    assert_eq!(result["failed"][1]["code"], "client.remna_skipped");
    assert!(
        result["failed"][1]["message"]
            .as_str()
            .unwrap()
            .starts_with("не удаляли"),
        "{result}"
    );
    for (id, user) in [(first, first_user), (second, second_user)] {
        let (status, card) = h.get(&format!("/api/admin/clients/{}", id.0), &owner).await;
        assert_eq!(status, StatusCode::OK, "{card}");
        assert!(card["subscriptions"][0]["ended_at"].is_null(), "{card}");
        assert!(!card["identities"].as_array().unwrap().is_empty(), "{card}");
        assert!(h.remna.user(sn_domain::ids::RemnaUserId(user)).is_some());
    }

    let (status, result) = h
        .write(
            Method::POST,
            DELETE,
            &owner,
            json!({ "ids": [first.0, second.0] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["deleted"], json!([first.0, second.0]));
    assert_eq!(result["failed"], json!([]));
    h.db.cleanup().await;
}
