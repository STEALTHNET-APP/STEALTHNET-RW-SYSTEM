use super::*;

async fn partial_refund(
    kit: &Kit,
    admin: AdminId,
    client_id: ClientId,
    tariff: &Tariff,
) -> Option<String> {
    let card = invoice(kit, client_id, tariff).await;
    let inbox = kit.services.inbox();
    inbox
        .apply_outcome(TEST_PAY, &outcome(&card, ProviderStatus::Paid))
        .await
        .unwrap();
    inbox
        .refund(
            card.id,
            &RefundCommand {
                amount: Some(Amount::new(200, PayCurrency::Usd)),
                method: RefundMethod::Provider,
                subscription_action: RefundSubscriptionAction::Keep,
                reason: None,
                key: None,
                outside: false,
                stop_autorenew: None,
            },
            admin,
        )
        .await
        .unwrap();
    kit.pay
        .refunds
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .email
        .clone()
}

#[tokio::test]
async fn частичный_возврат_без_почты_идёт_со_служебным_адресом_только_с_настройкой() {
    let Some(kit) = kit().await else { return };
    *kit.pay.wants_email.lock().unwrap() = true;
    let admin = admin(&kit).await;
    let tariff = standard(&kit.services).await;
    let before = client(&kit.services, 4_501).await;
    assert_eq!(
        partial_refund(&kit, admin, before, &tariff).await,
        None,
        "без настройки как раньше"
    );

    *kit.pay.receipt_optional.lock().unwrap() = true;
    let without = client(&kit.services, 4_502).await;
    let email = partial_refund(&kit, admin, without, &tariff).await.unwrap();
    assert!(sn_payments::stand_in::is_stand_in(&email), "{email}");
    let mut conn = kit.services.store().conn().await.unwrap();
    assert_eq!(conn.clients().receipt_email(without).await.unwrap(), None);
    drop(conn);

    let with_receipt = client(&kit.services, 4_503).await;
    kit.services
        .clients()
        .set_receipt_email(with_receipt, "anna@example.com", crate::Actor::System)
        .await
        .unwrap();
    assert_eq!(
        partial_refund(&kit, admin, with_receipt, &tariff)
            .await
            .as_deref(),
        Some("anna@example.com")
    );
    kit.db.cleanup().await;
}
