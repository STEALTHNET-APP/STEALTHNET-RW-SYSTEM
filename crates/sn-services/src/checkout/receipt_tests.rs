use super::testkit::*;
use super::*;

fn request(tariff: &Tariff) -> CheckoutRequest {
    CheckoutRequest {
        cart: cart(tariff, 90, None),
        provider: TEST_PAY.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    }
}

fn kassa(kit: &Kit, asks: bool) {
    *kit.pay.wants_email.lock().unwrap() = true;
    *kit.pay.receipt_optional.lock().unwrap() = asks;
}

fn last_email(kit: &Kit) -> Option<String> {
    kit.pay
        .invoices
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .client
        .email
        .clone()
}

async fn pay(kit: &Kit, client_id: ClientId, tariff: &Tariff, declined: bool) -> Option<String> {
    kit.services
        .checkout()
        .no_receipt(declined)
        .start(client_id, &request(tariff))
        .await
        .unwrap();
    last_email(kit)
}

async fn step(kit: &Kit, client_id: ClientId) -> ReceiptStep {
    kit.services
        .checkout()
        .receipt_step(client_id, TEST_PAY, None, Channel::Cabinet)
        .await
        .unwrap()
}

async fn offered(kit: &Kit, client_id: ClientId, tariff: &Tariff) -> (bool, bool) {
    let view = kit
        .services
        .checkout()
        .quote(client_id, &cart(tariff, 90, None))
        .await
        .unwrap();
    let method = view
        .methods
        .iter()
        .find(|m| m.provider == TEST_PAY)
        .unwrap();
    (method.needs_email, method.receipt_optional)
}

async fn kept(kit: &Kit, client_id: ClientId) -> Option<String> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.clients().receipt_email(client_id).await.unwrap()
}

fn stand_in(email: Option<String>) -> String {
    let email = email.expect("ожидался служебный адрес");
    assert!(sn_payments::stand_in::is_stand_in(&email), "{email}");
    email
}

#[tokio::test]
async fn без_настройки_почту_спрашивают_как_раньше() {
    let Some(kit) = kit().await else { return };
    kassa(&kit, false);
    let client_id = client(&kit.services, 4_401).await;
    let tariff = standard(&kit.services).await;
    assert_eq!(offered(&kit, client_id, &tariff).await, (true, false));
    assert_eq!(step(&kit, client_id).await, ReceiptStep::Email);
    assert!(
        kit.services
            .checkout()
            .email_needed(client_id, TEST_PAY, None, Channel::Cabinet)
            .await
            .unwrap()
    );
    assert_eq!(
        pay(&kit, client_id, &tariff, true).await,
        None,
        "без настройки служебный адрес не подставляется"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отказ_от_чека_даёт_новый_служебный_адрес_и_не_сохраняется() {
    let Some(kit) = kit().await else { return };
    kassa(&kit, true);
    let client_id = client(&kit.services, 4_402).await;
    let tariff = standard(&kit.services).await;
    assert_eq!(offered(&kit, client_id, &tariff).await, (true, true));
    assert_eq!(step(&kit, client_id).await, ReceiptStep::Choice);
    assert!(
        kit.services
            .checkout()
            .email_needed(client_id, TEST_PAY, None, Channel::Cabinet)
            .await
            .unwrap()
    );
    let first = stand_in(pay(&kit, client_id, &tariff, true).await);
    assert_eq!(
        kept(&kit, client_id).await,
        None,
        "адрес клиенту не сохраняется"
    );
    assert_eq!(
        step(&kit, client_id).await,
        ReceiptStep::Choice,
        "при следующей оплате вопрос снова"
    );
    let second = stand_in(pay(&kit, client_id, &tariff, true).await);
    assert_ne!(second, first, "у каждого счёта свой адрес");
    assert_eq!(
        pay(&kit, client_id, &tariff, false).await,
        None,
        "без ответа «нет» адрес не подставляется"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn с_почтой_для_чека_вопроса_нет_и_уходит_она() {
    let Some(kit) = kit().await else { return };
    kassa(&kit, true);
    let client_id = client(&kit.services, 4_403).await;
    let tariff = standard(&kit.services).await;
    kit.services
        .clients()
        .set_receipt_email(client_id, "anna@example.com", Actor::System)
        .await
        .unwrap();
    assert_eq!(step(&kit, client_id).await, ReceiptStep::Ready);
    assert_eq!(
        pay(&kit, client_id, &tariff, true).await.as_deref(),
        Some("anna@example.com")
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn вопрос_о_чеке_не_зависит_от_адреса_панели() {
    let Some(kit) = kit().await else { return };
    kassa(&kit, true);
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set(
                keys::PUBLIC_URL,
                &serde_json::json!("http://203.0.113.10:8080"),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    let client_id = client(&kit.services, 4_404).await;
    let tariff = standard(&kit.services).await;
    assert_eq!(offered(&kit, client_id, &tariff).await, (true, true));
    assert_eq!(step(&kit, client_id).await, ReceiptStep::Choice);
    stand_in(pay(&kit, client_id, &tariff, true).await);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_без_чека_тоже_со_служебным_адресом() {
    let Some(kit) = kit().await else { return };
    kassa(&kit, true);
    let client_id = client(&kit.services, 4_405).await;
    let options = kit
        .services
        .checkout()
        .topup_options(client_id, Channel::Bot)
        .await
        .unwrap();
    let method = options
        .methods
        .iter()
        .find(|m| m.provider == TEST_PAY)
        .unwrap();
    assert!(method.needs_email && method.receipt_optional);
    kit.services
        .checkout()
        .no_receipt(true)
        .topup(
            client_id,
            Money::new(1_000, Currency::Usd),
            TEST_PAY,
            None,
            Channel::Bot,
        )
        .await
        .unwrap();
    stand_in(last_email(&kit));
    assert_eq!(kept(&kit, client_id).await, None);
    kit.db.cleanup().await;
}
