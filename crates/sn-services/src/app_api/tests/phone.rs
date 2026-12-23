use super::*;
use crate::checkout::phone_tests::offer_loan;

fn loan(tariff: &Tariff) -> PaymentRequest {
    PaymentRequest {
        method: format!("{TEST_PAY}:loan"),
        ..buy(tariff, 90)
    }
}

fn ids(methods: &[AppMethod]) -> Vec<&str> {
    methods.iter().map(|m| m.id.as_str()).collect()
}

#[tokio::test]
async fn способ_с_телефоном_не_отдаётся_приложению_и_по_ключу() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_801).await;
    let held = provision(&kit, owner, &single, 30).await;
    let short = held.remna.as_ref().unwrap().short_uuid.clone().unwrap();
    let key = format!("https://sub.example.com/{short}");
    configure(
        &kit,
        serde_json::json!({ "key_page": true, "key_login": true }),
    )
    .await;
    let app = kit.services.app_api();
    let before = app.plans(owner).await.unwrap();
    assert!(ids(&before.payment_methods).contains(&"testpay:loan"));

    offer_loan(&kit).await;
    let app = kit.services.app_api();
    let plans = app.plans(owner).await.unwrap();
    assert_eq!(ids(&plans.payment_methods), ["cryptopay", "testpay:card"]);
    let page = app.page_plans(&key, &meta("203.0.113.9")).await.unwrap();
    assert_eq!(ids(&page.payment_methods), ["cryptopay", "testpay:card"]);

    let entered = app
        .key_login(
            &KeyRequest {
                key: key.clone(),
                device_id: None,
                info: info(),
            },
            &meta("203.0.113.9"),
        )
        .await
        .unwrap();
    let viewer = session(&kit, &entered.login.token).await.viewer();
    let by_key = app.plans(viewer).await.unwrap();
    assert_eq!(ids(&by_key.payment_methods), ["cryptopay", "testpay:card"]);

    let invoices = kit.pay.invoices.lock().unwrap().len();
    assert_eq!(
        code(app.pay(owner, &loan(&single), None).await),
        "payment_method_unavailable"
    );
    assert_eq!(
        code(app.pay(viewer, &loan(&single), None).await),
        "payment_method_unavailable"
    );
    assert_eq!(
        code(Box::pin(app.page_pay(&key, &loan(&single), &meta("203.0.113.9"))).await),
        "payment_method_unavailable"
    );
    assert_eq!(kit.pay.invoices.lock().unwrap().len(), invoices);
    kit.db.cleanup().await;
}
