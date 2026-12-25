use super::featured_term::with_gifts;
use super::*;
use sn_domain::module::ModuleId;

const OFFERS: &str = "/api/client/m/gifts/offers";
const CHECK: &str = "/api/client/m/promo/check";
const QUOTE: &str = "/api/client/items/quote";

async fn switch(h: &Http, module: ModuleId, on: bool) {
    h.services()
        .modules()
        .set_enabled(h.services().store(), module, on, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn поле_промокода_в_подарке_видно_пока_включён_модуль() {
    let Some(h) = with_gifts().await else { return };
    let owner = h.owner().await;
    let tariff = h.tariff().await;
    let other = h.tariff().await;
    let client = h.client(5_094_207_412).await;
    let token = h.client_token(client).await;
    switch(&h, ModuleId::Gifts, true).await;
    switch(&h, ModuleId::Promo, false).await;

    let (status, offers) = h.get(OFFERS, &token).await;
    assert_eq!(status, StatusCode::OK, "{offers}");
    assert_eq!(offers.get("promo"), None, "{offers}");

    switch(&h, ModuleId::Promo, true).await;
    let (_, offers) = h.get(OFFERS, &token).await;
    assert_eq!(offers["promo"], true, "без единого кода: {offers}");

    for body in [
        json!({ "code": "MYSELF", "kind": "percent", "percent": 20 }),
        json!({ "code": "LATER", "kind": "percent", "percent": 20, "scope": "gift", "valid_from": Utc::now() + chrono::Duration::days(3) }),
        json!({ "code": "OTHER", "kind": "percent", "percent": 20, "tariff_ids": [other.id] }),
        json!({ "code": "FRIEND", "kind": "percent", "percent": 20, "scope": "gift" }),
    ] {
        let (status, made) = h
            .write(Method::POST, "/api/admin/m/promo/codes", &owner, body)
            .await;
        assert!(status.is_success(), "{made}");
        let (_, offers) = h.get(OFFERS, &token).await;
        assert_eq!(offers["promo"], true, "{offers}");
    }

    for (code, reason) in [
        ("MYSELF", "promo.not_for_gifts"),
        ("OTHER", "promo.not_for_gifts"),
        ("LATER", "promo.not_found"),
    ] {
        let (status, refused) = h
            .write(
                Method::POST,
                CHECK,
                &token,
                json!({ "code": code, "tariff_id": tariff.id, "gifts": true }),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["error"]["code"], reason, "{code}: {refused}");
    }
    let item = |code: &str| {
        json!({
            "module": "gifts",
            "kind": "gift",
            "payload": { "tariff_id": tariff.id, "period_id": tariff.periods[0].id },
            "promo_code": code,
        })
    };
    let (status, refused) = h.write(Method::POST, QUOTE, &token, item("MYSELF")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "promo.not_for_gifts", "{refused}");
    let (status, quoted) = h.write(Method::POST, QUOTE, &token, item("FRIEND")).await;
    assert_eq!(status, StatusCode::OK, "{quoted}");

    switch(&h, ModuleId::Promo, false).await;
    let (_, offers) = h.get(OFFERS, &token).await;
    assert_eq!(offers.get("promo"), None, "{offers}");
    h.db.cleanup().await;
}
