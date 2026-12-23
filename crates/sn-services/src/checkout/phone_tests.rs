use super::testkit::*;
use super::*;

const PHONE: &str = "+79991234567";
const LOAN: &str = "loan";

pub(crate) async fn offer_loan(kit: &Kit) {
    *kit.pay.phone_method.lock().unwrap() = Some(LOAN);
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider(TEST_PAY),
                &serde_json::json!({
                    "enabled": true,
                    "methods": [{"code": "card"}, {"code": LOAN}]
                }),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

pub(crate) async fn traces(kit: &Kit, national: &str) -> Vec<String> {
    let mut conn = kit.services.store().conn().await.unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables \
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert!(tables.len() > 20);
    let mut found = Vec::new();
    for table in tables {
        let rows: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM \"{table}\" t WHERE t::text LIKE $1 OR t::text LIKE $2"
        ))
        .bind(format!("%{national}%"))
        .bind(format!("%{}%", hex_of(national)))
        .fetch_one(conn.conn())
        .await
        .unwrap();
        if rows > 0 {
            found.push(table);
        }
    }
    found
}

fn hex_of(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

async fn dear_tariff(kit: &Kit) -> Tariff {
    let tariff = standard(&kit.services).await;
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query("UPDATE tariff_periods SET price_usd_minor = 5999")
        .execute(conn.conn())
        .await
        .unwrap();
    tariff
}

fn request(tariff: &Tariff, method: &str) -> CheckoutRequest {
    CheckoutRequest {
        cart: cart(tariff, 90, None),
        provider: TEST_PAY.into(),
        method: Some(method.into()),
        channel: Channel::Cabinet,
        return_url: None,
    }
}

fn phone() -> Option<PayerPhone> {
    parse_payer_phone(Some(PHONE)).unwrap()
}

fn codes(methods: &[CheckoutMethod]) -> Vec<&str> {
    methods.iter().filter_map(|m| m.method.as_deref()).collect()
}

async fn orders(kit: &Kit) -> i64 {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM orders")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[test]
fn номер_с_опечаткой_отклоняется_а_пустой_не_мешает() {
    assert_eq!(parse_payer_phone(None).unwrap(), None);
    assert_eq!(parse_payer_phone(Some("  ")).unwrap(), None);
    let err = parse_payer_phone(Some("+7999")).unwrap_err();
    assert_eq!(err.code(), PHONE_INVALID);
    assert!(!err.to_string().contains("999"));
}

#[tokio::test]
async fn способ_с_телефоном_виден_только_там_где_номер_могут_спросить() {
    let Some(kit) = kit().await else { return };
    let tariff = dear_tariff(&kit).await;
    offer_loan(&kit).await;
    let client = client(&kit.services, 9_701).await;
    let services = &kit.services;
    let hidden = services
        .checkout()
        .quote(client, &cart(&tariff, 90, None))
        .await
        .unwrap();
    assert_eq!(codes(&hidden.methods), ["card"]);
    let shown = services
        .checkout()
        .asks_phone()
        .quote(client, &cart(&tariff, 90, None))
        .await
        .unwrap();
    assert_eq!(codes(&shown.methods), ["card", LOAN]);
    let needy: Vec<bool> = shown
        .methods
        .iter()
        .filter(|m| m.provider == TEST_PAY)
        .map(|m| m.needs_phone)
        .collect();
    assert_eq!(needy, [false, true]);

    let err = services
        .checkout()
        .start(client, &request(&tariff, LOAN))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "checkout.method_unavailable");
    let err = services
        .checkout()
        .payer_phone(None)
        .start(client, &request(&tariff, LOAN))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "payment.phone_required");
    assert_eq!(orders(&kit).await, 0);
    assert!(kit.pay.invoices.lock().unwrap().is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_скрывает_способ_с_телефоном_пока_номер_не_спрашивают() {
    let Some(kit) = kit().await else { return };
    offer_loan(&kit).await;
    *kit.pay.phone_method.lock().unwrap() = Some("card");
    let client = client(&kit.services, 9_702).await;
    let services = &kit.services;
    let codes = |options: TopUpOptions| -> Vec<(Option<String>, bool)> {
        options
            .methods
            .into_iter()
            .filter(|m| m.provider == TEST_PAY)
            .map(|m| (m.method, m.needs_phone))
            .collect()
    };
    let hidden = services
        .checkout()
        .topup_options(client, Channel::Cabinet)
        .await
        .unwrap();
    assert_eq!(codes(hidden), Vec::new());
    let shown = services
        .checkout()
        .asks_phone()
        .topup_options(client, Channel::Cabinet)
        .await
        .unwrap();
    assert_eq!(codes(shown), [(Some("card".to_string()), true)]);

    let amount = Money::new(1_000, Currency::Usd);
    let err = services
        .checkout()
        .topup(client, amount, TEST_PAY, Some("card"), Channel::Cabinet)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "checkout.method_unavailable");
    services
        .checkout()
        .payer_phone(phone())
        .topup(client, amount, TEST_PAY, Some("card"), Channel::Cabinet)
        .await
        .unwrap();
    let sent = kit.pay.invoices.lock().unwrap().pop().unwrap();
    assert_eq!(sent.payer_phone, phone());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn номер_уходит_только_в_запрос_и_нигде_не_остаётся() {
    let Some(kit) = kit().await else { return };
    let tariff = dear_tariff(&kit).await;
    offer_loan(&kit).await;
    let client = client(&kit.services, 9_703).await;
    let pay = async |method: &str| {
        kit.services
            .checkout()
            .payer_phone(phone())
            .start(client, &request(&tariff, method))
            .await
    };
    pay(LOAN).await.unwrap();
    pay("card").await.unwrap();
    {
        let sent = kit.pay.invoices.lock().unwrap();
        assert_eq!(sent[0].payer_phone, phone());
        assert_eq!(sent[1].payer_phone, None);
        assert!(!format!("{:?}", sent[0]).contains("9991234567"));
        assert!(
            !serde_json::to_string(&sent[0])
                .unwrap()
                .contains("9991234567")
        );
    }
    *kit.pay.fail_invoice.lock().unwrap() = true;
    pay(LOAN).await.unwrap_err();
    assert_eq!(traces(&kit, "9991234567").await, Vec::<String>::new());
    kit.db.cleanup().await;
}
