use super::*;
use crate::checkout::testkit::{Kit, buy_with_balance, cart, client, credit, kit_with, standard};
use sn_domain::ids::PaymentId;
use sn_domain::money::{Amount, PayCurrency};
use sn_domain::payment::ProviderId;
use sn_modules::ModuleConfig;
use sn_modules::catalog::nalogo::{NalogoModule, enqueue};
use std::sync::Arc;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const INN: &str = "123456789012";

struct Setup {
    kit: Kit,
    payment_id: i64,
}

async fn setup(tg: i64) -> Option<Setup> {
    let kit = kit_with(vec![Arc::new(NalogoModule)]).await?;
    let modules = kit.services.modules().clone();
    modules
        .set_enabled(kit.services.store(), ModuleId::Nalogo, true, None)
        .await
        .unwrap();
    let mut config = ModuleConfig::default();
    config.0.insert("inn".into(), INN.into());
    config.0.insert("password".into(), "secret".into());
    config.0.insert(
        "item".into(),
        "Сервис - Пополнение баланса на {amount} ({id})".into(),
    );
    modules
        .set_config(kit.services.store(), ModuleId::Nalogo, config, None)
        .await
        .unwrap();
    let client_id = client(&kit.services, tg).await;
    let tariff = standard(&kit.services).await;
    credit(&kit.services, client_id, 100_000).await;
    let order = buy_with_balance(&kit.services, client_id, cart(&tariff, 30, None)).await;
    let payment_id: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT id FROM payments WHERE order_id = $1 ORDER BY id LIMIT 1")
            .bind(order.id.0)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    let ctx = kit.services.module_context();
    let amount = Amount {
        minor: 34_900,
        currency: PayCurrency::Rub,
    };
    let kassa = ProviderId::new("yookassa");
    assert!(
        enqueue(&ctx, PaymentId(payment_id), client_id, amount, &kassa)
            .await
            .unwrap()
    );
    assert!(
        !enqueue(&ctx, PaymentId(payment_id), client_id, amount, &kassa)
            .await
            .unwrap(),
        "повтор события не ставит второй чек"
    );
    assert!(
        !enqueue(
            &ctx,
            PaymentId(payment_id),
            client_id,
            amount,
            &ProviderId::new("balance")
        )
        .await
        .unwrap()
    );
    Some(Setup { kit, payment_id })
}

async fn row(
    kit: &Kit,
    payment_id: i64,
) -> (String, Option<String>, Option<String>, DateTime<Utc>) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT status, receipt_uuid, last_error, operation_time FROM nalogo_receipts WHERE payment_id = $1",
    )
    .bind(payment_id)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn notices(kit: &Kit) -> Vec<(bool, String)> {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as("SELECT issued, text FROM nalogo_notices ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

async fn login(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v1/auth/lkfl"))
        .and(body_partial_json(serde_json::json!({
            "username": INN,
            "password": "secret",
            "deviceInfo": {"sourceType": "WEB"}
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"token": "t1", "refreshToken": "r1"})),
        )
        .expect(1)
        .mount(server)
        .await;
}

#[test]
fn суммы_и_текст_позиции() {
    assert_eq!(rub_text(34_900), "349 ₽");
    assert_eq!(rub_text(34_950), "349,50 ₽");
    assert_eq!(rub_number(34_900), "349");
    assert_eq!(rub_number(34_950), "349.5");
    assert_eq!(rub_number(34_905), "349.05");
    assert_eq!(
        item_name("X - на {amount} ({id})", 34_900, Some(77), ClientId(5)),
        "X - на 349 ₽ (ID 77)"
    );
    assert_eq!(
        item_name("X - на {amount} ({id})", 34_900, None, ClientId(5)),
        "X - на 349 ₽ (U5)"
    );
}

#[tokio::test]
async fn чек_выбивается_и_отправляется_один_раз() {
    let Some(Setup { kit, payment_id }) = setup(4242).await else {
        return;
    };
    let server = MockServer::start().await;
    login(&server).await;
    Mock::given(method("POST"))
        .and(path("/v1/income"))
        .and(header("Authorization", "Bearer t1"))
        .and(body_partial_json(serde_json::json!({
            "services": [{
                "name": "Сервис - Пополнение баланса на 349 ₽ (ID 4242)",
                "amount": "349",
                "quantity": "1"
            }],
            "totalAmount": "349",
            "paymentType": "CASH",
            "client": {"incomeType": "FROM_INDIVIDUAL"}
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"approvedReceiptUuid": "abc123"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/receipt/{INN}/abc123/print")))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vec![0xFF, 0xD8, 0xFF], "image/jpeg"))
        .expect(1)
        .mount(&server)
        .await;
    let ops = NalogoOps::with_base(&kit.services, &server.uri());
    let now = kit.services.now();
    let first = ops.run(now).await.unwrap();
    assert_eq!(first.issued, 1);
    let (status, uuid, _, _) = row(&kit, payment_id).await;
    assert_eq!(status, "issued");
    assert_eq!(uuid.as_deref(), Some("abc123"));
    ops.run(now).await.unwrap();
    let (status, _, _, _) = row(&kit, payment_id).await;
    assert_eq!(status, "done");
    let report = ops.run(now + Duration::hours(1)).await.unwrap();
    assert_eq!(
        report,
        NalogoReport::default(),
        "готовый чек больше не трогаем"
    );
    let notes = notices(&kit).await;
    assert_eq!(notes.len(), 1);
    assert!(notes[0].0);
    assert!(
        notes[0]
            .1
            .ends_with(&format!("/v1/receipt/{INN}/abc123/print"))
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn после_обрыва_чек_ищется_а_не_выбивается_второй_раз() {
    let Some(Setup { kit, payment_id }) = setup(4243).await else {
        return;
    };
    let server = MockServer::start().await;
    login(&server).await;
    Mock::given(method("POST"))
        .and(path("/v1/income"))
        .respond_with(ResponseTemplate::new(502))
        .expect(1)
        .mount(&server)
        .await;
    let ops = NalogoOps::with_base(&kit.services, &server.uri());
    let now = kit.services.now();
    let report = ops.run(now).await.unwrap();
    assert_eq!(report.retried, 1);
    let (status, _, error, operation_time) = row(&kit, payment_id).await;
    assert_eq!(status, "unknown");
    assert!(error.unwrap().contains("не ответила"));
    assert_eq!(
        ops.run(now + Duration::minutes(1)).await.unwrap(),
        NalogoReport::default(),
        "сразу не повторяем: ждём, пока налоговая покажет чек"
    );
    let shown = operation_time
        .with_timezone(&msk())
        .to_rfc3339_opts(SecondsFormat::Millis, false);
    Mock::given(method("GET"))
        .and(path("/v1/incomes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "content": [
                {"approvedReceiptUuid": "other", "totalAmount": 100, "operationTime": shown},
                {"approvedReceiptUuid": "found1", "totalAmount": 349.0, "operationTime": shown}
            ],
            "hasMore": false
        })))
        .expect(1)
        .mount(&server)
        .await;
    let report = ops.run(now + Duration::minutes(10)).await.unwrap();
    assert_eq!(report.issued, 1);
    let (status, uuid, _, _) = row(&kit, payment_id).await;
    assert_eq!(status, "issued");
    assert_eq!(uuid.as_deref(), Some("found1"));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отказ_налоговой_уходит_на_проверку() {
    let Some(Setup { kit, payment_id }) = setup(4244).await else {
        return;
    };
    let server = MockServer::start().await;
    login(&server).await;
    Mock::given(method("POST"))
        .and(path("/v1/income"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(serde_json::json!({"message": "Статус НПД не активен"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let ops = NalogoOps::with_base(&kit.services, &server.uri());
    let report = ops.run(kit.services.now()).await.unwrap();
    assert_eq!(report.review, 1);
    let (status, _, error, _) = row(&kit, payment_id).await;
    assert_eq!(status, "review");
    assert!(error.unwrap().contains("Статус НПД не активен"));
    let notes = notices(&kit).await;
    assert_eq!(notes.len(), 1);
    assert!(!notes[0].0);
    assert_eq!(
        ops.run(kit.services.now() + Duration::days(1))
            .await
            .unwrap(),
        NalogoReport::default()
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn просроченный_токен_обновляется() {
    let Some(Setup { kit, payment_id }) = setup(4245).await else {
        return;
    };
    let server = MockServer::start().await;
    login(&server).await;
    Mock::given(method("POST"))
        .and(path("/v1/income"))
        .and(header("Authorization", "Bearer t1"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/auth/token"))
        .and(body_partial_json(serde_json::json!({"refreshToken": "r1"})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"token": "t2", "refreshToken": "r2"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/income"))
        .and(header("Authorization", "Bearer t2"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"approvedReceiptUuid": "after401"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let ops = NalogoOps::with_base(&kit.services, &server.uri());
    assert_eq!(ops.run(kit.services.now()).await.unwrap().issued, 1);
    let (_, uuid, _, _) = row(&kit, payment_id).await;
    assert_eq!(uuid.as_deref(), Some("after401"));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выключенный_модуль_ничего_не_делает() {
    let Some(Setup { kit, payment_id }) = setup(4246).await else {
        return;
    };
    let modules = kit.services.modules().clone();
    modules
        .set_enabled(kit.services.store(), ModuleId::Nalogo, false, None)
        .await
        .unwrap();
    let ops = NalogoOps::with_base(&kit.services, "http://127.0.0.1:9");
    assert_eq!(
        ops.run(kit.services.now()).await.unwrap(),
        NalogoReport::default()
    );
    let (status, _, _, _) = row(&kit, payment_id).await;
    assert_eq!(status, "pending");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn уведомления_о_чеках_собираются_без_ошибок() {
    let Some(Setup { kit, payment_id }) = setup(4247).await else {
        return;
    };
    let alerts = kit.services.alerts();
    alerts.collect().await.unwrap();
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO nalogo_notices (payment_id, client_id, issued, amount_minor, text) \
             SELECT payment_id, client_id, true, amount_minor, $2 FROM nalogo_receipts WHERE payment_id = $1",
        )
        .bind(payment_id)
        .bind("https://lknpd.nalog.ru/api/v1/receipt/1/2/print")
        .execute(conn.conn())
        .await
        .unwrap();
    }
    alerts.collect().await.unwrap();
    kit.db.cleanup().await;
}
