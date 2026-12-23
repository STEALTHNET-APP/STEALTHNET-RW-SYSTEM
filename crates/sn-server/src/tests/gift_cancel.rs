use super::admin_access::{custom, enable};
use super::featured_term::with_gifts;
use super::*;
use sn_domain::ledger::{LedgerKind, Wallet};
use sn_domain::money::{Currency, Money};
use sn_modules::CoreApi;
use sn_services::checkout::{Channel, CheckoutResult, ItemCheckoutRequest, ItemRequest};

const MINE: &str = "/api/client/m/gifts/mine";
const CANCEL: &str = "/api/client/m/gifts/cancel";
const LIST: &str = "/api/admin/m/gifts/gifts";
const SETTINGS: &str = "/api/admin/m/gifts/settings";

async fn gift(h: &Http, giver: ClientId, tariff: &Tariff) {
    let services = h.services();
    services
        .change_balance(sn_modules::BalanceChange {
            client_id: giver,
            wallet: Wallet::Main,
            amount: Money::new(1_000, Currency::Usd),
            kind: LedgerKind::TopUp,
            comment: None,
            idempotency_key: Uuid::new_v4().to_string(),
            order_id: None,
            payment_id: None,
        })
        .await
        .unwrap();
    let result = services
        .checkout()
        .start_item(
            giver,
            &ItemCheckoutRequest {
                item: ItemRequest {
                    module: sn_domain::module::ModuleId::Gifts,
                    kind: sn_modules::catalog::gifts::ITEM_GIFT.into(),
                    payload: json!({ "tariff_id": tariff.id, "period_id": tariff.periods[0].id }),
                    subscription_id: None,
                    promo_code: None,
                },
                provider: "balance".into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Completed { order_id, .. } = result else {
        panic!("подарок не оплачен: {result:?}");
    };
    let order = {
        let mut conn = services.store().conn().await.unwrap();
        conn.orders().by_public_id(order_id).await.unwrap()
    };
    services.fulfillment().run(order.id).await.unwrap();
}

#[tokio::test]
async fn отмена_подарка_видна_и_доступна_только_с_настройкой_и_правом() {
    let Some(h) = with_gifts().await else { return };
    let owner = h.owner().await;
    enable(&h, &owner, &["gifts"]).await;
    let tariff = h.tariff().await;
    let giver = h.client(5_094_207_312).await;
    let token = h.client_token(giver).await;
    gift(&h, giver, &tariff).await;
    let (status, mine) = h.get(MINE, &token).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let own = mine["gifts"]
        .as_array()
        .or_else(|| mine.as_array())
        .unwrap()[0]
        .clone();
    assert!(own.get("refund").is_none(), "{own}");
    assert!(own.get("withdrawn").is_none(), "{own}");
    let code = own["code"].as_str().unwrap().to_string();
    let price = tariff.periods[0].prices.usd.unwrap();
    let body = json!({ "code": code, "amount": { "minor": price, "currency": "USD" } });
    let (status, refused) = h.write(Method::POST, CANCEL, &token, body.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        refused["error"]["code"], "gifts.not_cancelable",
        "{refused}"
    );

    let (_, plain) = custom(
        &h,
        &owner,
        "gifts@example.com",
        json!({ "permissions": ["gifts"] }),
    )
    .await;
    let (_, refunds) = custom(
        &h,
        &owner,
        "refunds@example.com",
        json!({ "permissions": ["gifts", "money", "refunds"] }),
    )
    .await;
    let (status, list) = h.get(LIST, &plain).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list["items"][0].get("cancel").is_none(), "{list}");
    let id = list["items"][0]["id"].as_i64().unwrap();
    let path = format!("{LIST}/{id}/cancel");
    let order = json!({ "method": "balance" });
    let (status, refused) = h.write(Method::POST, &path, &plain, order.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (_, list) = h.get(LIST, &refunds).await;
    assert!(list["items"][0]["cancel"]["payment_id"].is_i64(), "{list}");

    let (status, saved) = h
        .write(
            Method::PUT,
            SETTINGS,
            &owner,
            json!({ "tariffs": [], "code_days": 90, "client_cancel": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, mine) = h.get(MINE, &token).await;
    assert!(mine.to_string().contains("\"refund\""), "{mine}");
    let (status, done) = h.write(Method::POST, CANCEL, &token, body).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["amount"]["minor"], price, "{done}");
    let (status, refused) = h.write(Method::POST, &path, &refunds, order.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "gifts.canceled", "{refused}");

    gift(&h, giver, &tariff).await;
    let (_, list) = h.get(LIST, &refunds).await;
    let fresh = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["status"] == "active")
        .unwrap();
    let path = format!("{LIST}/{}/cancel", fresh["id"]);
    let (status, done) = h.write(Method::POST, &path, &refunds, order).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["pending"], false, "{done}");
    h.db.cleanup().await;
}
