use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{CartRequest, Channel, CheckoutRequest, CheckoutResult};
use crate::fulfillment::FulfillmentOutcome;
use crate::inbox::InboundWebhook;
use crate::services::{EnvFallbacks, ServiceDeps};
use crate::{SystemClock, settings};
use bytes::Bytes;
use serde_json::{Value, json};
use sn_domain::payment::{PaymentStatus, providers};
use sn_domain::settings::{keys, secret_keys};
use sn_domain::subscription::SubscriptionStatus;
use sn_modules::ModuleRegistry;
use sn_payments::providers::{Antilopay, Balance, CryptoPay, antilopay_signature};
use sn_payments::{ProviderRegistry, WebhookRequest};
use sn_remnawave::fake::FakeRemnawave;
use sn_store::SecretBox;
use sn_store::testing::test_store;
use std::sync::Mutex;
use uuid::Uuid;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MERCHANT: &str =
    include_str!("../../../sn-payments/src/providers/antilopay/testdata/merchant.pem");
const PROJECT: &str =
    include_str!("../../../sn-payments/src/providers/antilopay/testdata/project.pem");
const PROJECT_PUBLIC: &str =
    include_str!("../../../sn-payments/src/providers/antilopay/testdata/project.pub.pem");
const START: &str = "APAY26120001";
const RP: &str = "RP26120001";
const TELEGRAM: i64 = 5_093_118_423;

#[derive(Default)]
struct Bank {
    order: String,
    recurrent: Option<Value>,
    payments: Vec<Value>,
    created: Vec<Value>,
    cancels: usize,
}

#[derive(Clone, Default)]
struct Stub(Arc<Mutex<Bank>>);

impl Respond for Stub {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let asked: Value = serde_json::from_slice(&request.body).unwrap();
        let mut bank = self.0.lock().unwrap();
        let answer = match request.url.path() {
            "/payment/create" => {
                bank.order = asked["order_id"].as_str().unwrap().to_string();
                bank.created.push(asked);
                let payment = bank.payment(START, "PENDING", 0);
                bank.payments = vec![payment];
                json!({"code": 0, "payment_id": START, "payment_url": "https://pay.example.com/a"})
            }
            "/payment/check" => match bank.payments.first() {
                Some(first) if first["order_id"] == asked["order_id"] => {
                    let mut found = first.clone();
                    found["code"] = json!(0);
                    found
                }
                _ => json!({"code": 8, "error": "not found"}),
            },
            "/payment/recurrent/check" => match bank.recurrent.clone() {
                Some(mut found) => {
                    found["code"] = json!(0);
                    found["payments"] = json!(bank.payments);
                    found
                }
                None => json!({"code": 8, "error": "not found"}),
            },
            "/payment/recurrent/cancel" => {
                bank.cancels += 1;
                if let Some(recurrent) = bank.recurrent.as_mut() {
                    recurrent["status"] = json!("CANCEL");
                }
                json!({"code": 0})
            }
            other => panic!("неожиданный запрос {other}"),
        };
        ResponseTemplate::new(200).set_body_json(answer)
    }
}

impl Bank {
    fn payment(&self, id: &str, status: &str, minutes: i64) -> Value {
        let at = Utc::now() + Duration::hours(3) + Duration::minutes(minutes);
        let mut body = json!({
            "payment_id": id, "ctime": at.format("%Y-%m-%d %H:%M:%S%.6f").to_string(),
            "amount": 190.0, "original_amount": 199.0, "fee": 9.0, "status": status,
            "currency": "RUB", "description": "Стандарт"
        });
        if id == START {
            body["order_id"] = json!(self.order);
        }
        if self.recurrent.is_some() {
            body["recurrent_id"] = json!(RP);
        }
        body
    }
}

impl Stub {
    fn set(&self, status: &str, next_in: i64) {
        let next = (Utc::now() + Duration::days(next_in)).format("%Y-%m-%d");
        self.0.lock().unwrap().recurrent = Some(json!({
            "recurrent_id": RP, "status": status, "type": "MONTH",
            "start_date": Utc::now().format("%Y-%m-%d").to_string(),
            "next_payment_date": next.to_string()
        }));
    }

    fn confirm(&self) -> Value {
        self.set("ACTIVE", 30);
        let mut bank = self.0.lock().unwrap();
        let payment = bank.payment(START, "SUCCESS", 0);
        bank.payments[0] = payment.clone();
        payment
    }

    fn charge(&self, id: &str, status: &str) -> Value {
        let mut bank = self.0.lock().unwrap();
        let minutes = bank.payments.len() as i64;
        let payment = bank.payment(id, status, minutes);
        bank.payments.push(payment.clone());
        payment
    }

    fn cancels(&self) -> usize {
        self.0.lock().unwrap().cancels
    }
}

async fn kit() -> Option<(Kit, Stub, MockServer)> {
    let db = test_store().await?;
    let server = MockServer::start().await;
    let stub = Stub::default();
    Mock::given(method("POST"))
        .respond_with(stub.clone())
        .mount(&server)
        .await;
    let pay = Arc::new(TestPay::default());
    let registry = ProviderRegistry::new(vec![
        Arc::new(CryptoPay::new()),
        pay.clone(),
        Arc::new(Antilopay::with_api_base(server.uri())),
        Arc::new(Balance),
    ]);
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(registry),
        modules: Arc::new(ModuleRegistry::new(Vec::new()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(SystemClock),
        env: EnvFallbacks::default(),
    });
    {
        let mut conn = db.store.conn().await.unwrap();
        for (key, value) in [
            (keys::PUBLIC_URL, json!(PUBLIC_URL)),
            (keys::CURRENCY, json!("RUB")),
        ] {
            conn.settings().set(key, &value, None).await.unwrap();
        }
        for (key, value) in [("secret_key", MERCHANT), ("callback_key", PROJECT_PUBLIC)] {
            settings::write_secret(
                &mut conn,
                services.secrets(),
                &secret_keys::provider(providers::ANTILOPAY, key),
                Some(value),
                None,
            )
            .await
            .unwrap();
        }
    }
    let remna = Arc::new(FakeRemnawave::new());
    remna.set_squads(
        [1, 2, 3, 9]
            .into_iter()
            .map(|n| sn_remnawave::InternalSquad {
                uuid: Uuid::from_u128(n),
                name: format!("Сквад {n}"),
                view_position: 0,
                info: sn_remnawave::SquadInfo::default(),
                inbounds: Vec::new(),
            })
            .collect(),
    );
    let kit = Kit {
        db,
        services,
        remna,
        pay,
    };
    configure(&kit, true).await;
    Some((kit, stub, server))
}

async fn configure(kit: &Kit, recurring: bool) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider(providers::ANTILOPAY),
                &json!({
                    "enabled": true,
                    "config": {
                        "project_id": "P7C10F3A29D54E68", "secret_id": "sid_5f1c0a7be2d94433",
                        "recurring": recurring
                    },
                    "methods": [{"code": "sbp"}, {"code": "card"}]
                }),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn deliver(kit: &Kit, payment: &Value) -> u16 {
    let mut body = payment.clone();
    body["type"] = json!("payment");
    let body = serde_json::to_vec(&body).unwrap();
    let sign = antilopay_signature(PROJECT, &body).unwrap();
    kit.services
        .inbox()
        .handle(InboundWebhook {
            provider: providers::ANTILOPAY.into(),
            till: Default::default(),
            request: WebhookRequest {
                headers: vec![
                    ("Content-Type".into(), "application/json".into()),
                    ("X-Apay-Callback".into(), sign),
                    ("X-Apay-Callback-Version".into(), "1".into()),
                ],
                body: Bytes::from(body),
                remote_ip: None,
                route_suffix: None,
                query: None,
            },
        })
        .await
        .unwrap()
        .reply
        .status()
}

async fn begin(
    kit: &Kit,
    client: ClientId,
    cart: CartRequest,
    how: &str,
) -> ServiceResult<CheckoutResult> {
    kit.services
        .checkout()
        .start(
            client,
            &CheckoutRequest {
                cart,
                provider: providers::ANTILOPAY.into(),
                method: Some(how.into()),
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
}

async fn start(kit: &Kit, client: ClientId, tariff: &Tariff) -> Uuid {
    match begin(kit, client, cart(tariff, 30, None), RECURRING_METHOD)
        .await
        .unwrap()
    {
        CheckoutResult::Redirect { order_id, .. } => order_id,
        other => panic!("ожидалась форма Antilopay: {other:?}"),
    }
}

async fn fulfil(kit: &Kit, order: OrderId) -> Order {
    let outcome = kit.services.fulfillment().run(order).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    self::order(&kit.services, order).await
}

async fn link_of(kit: &Kit) -> Link {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as::<_, Link>(&format!(
        "SELECT {LINK_COLUMNS} FROM provider_subscriptions"
    ))
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn count(kit: &Kit, sql: &str) -> i64 {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn run(kit: &Kit, sql: &str) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query(sql).execute(conn.conn()).await.unwrap();
}

async fn sweep(kit: &Kit) -> SweepReport {
    run(
        kit,
        "UPDATE provider_subscriptions SET check_at = now() - interval '1 minute'",
    )
    .await;
    kit.services.renewals().sweep(Utc::now()).await.unwrap()
}

async fn month_passed(kit: &Kit) {
    run(
        kit,
        "UPDATE provider_subscription_charges SET charged_at = charged_at - interval '30 days'",
    )
    .await;
}

async fn told(kit: &Kit) -> Vec<(String, Value)> {
    jobs(&kit.services)
        .await
        .into_iter()
        .filter_map(|job| match job {
            JobPayload::Notify {
                template, params, ..
            } => Some((template, params)),
            _ => None,
        })
        .collect()
}

async fn paid(kit: &Kit, txid: &str) -> Option<Payment> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments()
        .by_provider_txid(providers::ANTILOPAY, txid)
        .await
        .unwrap()
        .filter(|p| p.status == PaymentStatus::Paid)
}

async fn subscribe(kit: &Kit, stub: &Stub) -> (ClientId, Tariff, Subscription) {
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    let order_id = start(kit, client, &tariff).await;
    assert_eq!(deliver(kit, &stub.confirm()).await, 200);
    assert_eq!(deliver(kit, &stub.charge("APAY-1", "SUCCESS")).await, 200);
    let order = order_by_public_id(&kit.services, order_id).await;
    let order = fulfil(kit, order.id).await;
    let subscription = self::subscription(&kit.services, &order).await;
    (client, tariff, subscription)
}

#[tokio::test]
async fn галочка_antilopay_оформляет_подписку_и_продлевает_по_каждому_списанию() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    let order_id = start(&kit, client, &tariff).await;
    assert_eq!(
        stub.0.lock().unwrap().created[0]["recurrent"]["type"],
        "MONTH"
    );
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Pending);
    assert!(link.consent_at.is_some());
    assert_eq!(link.consent_channel.as_deref(), Some("cabinet"));
    assert_eq!(
        link.consent_text.as_deref(),
        Some(
            "199\u{a0}₽ сейчас и раз в месяц, пока не отключите. Отключить можно в кабинете и в боте, \
             оплаченный срок сохранится."
        )
    );

    assert_eq!(deliver(&kit, &stub.confirm()).await, 200);
    assert_eq!(
        count(&kit, "SELECT count(*) FROM payments WHERE status = 'paid'").await,
        0,
        "оформление само по себе не оплата"
    );
    let first = stub.charge("APAY-1", "SUCCESS");
    assert_eq!(deliver(&kit, &first).await, 200);
    assert_eq!(deliver(&kit, &first).await, 200);
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Active);
    assert_eq!(link.alias.as_deref(), Some(RP));
    let order = order_by_public_id(&kit.services, order_id).await;
    let order = fulfil(&kit, order.id).await;
    let subscription = self::subscription(&kit.services, &order).await;
    let expire = remna_user(&kit, &subscription).await.expire_at;
    assert_eq!(count(&kit, "SELECT count(*) FROM orders").await, 1);

    month_passed(&kit).await;
    stub.set("ACTIVE", 60);
    let second = stub.charge("APAY-2", "SUCCESS");
    let (a, b) = tokio::join!(deliver(&kit, &second), deliver(&kit, &second));
    assert!(
        [a, b].contains(&200) && [a, b].iter().all(|s| [200, 503].contains(s)),
        "{a} {b}"
    );
    assert_eq!(deliver(&kit, &second).await, 200);
    let renewal = paid(&kit, "APAY-2").await.expect("продление");
    let renewed = fulfil(&kit, renewal.order_id).await;
    assert_eq!(renewed.kind, sn_domain::order::OrderKind::Renewal);
    assert!(remna_user(&kit, &subscription).await.expire_at > expire + Duration::days(25));
    assert_eq!(
        count(&kit, "SELECT count(*) FROM payments WHERE status = 'paid'").await,
        2
    );
    let view = kit
        .services
        .renewals()
        .view(subscription.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.email, "");
    assert_eq!(view.consent.unwrap().channel, "cabinet");
}

#[tokio::test]
async fn галочка_есть_только_у_сбп_по_полной_цене() {
    let Some((kit, _stub, _server)) = kit().await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    let offered = |cart: CartRequest| {
        let kit = &kit;
        async move {
            kit.services
                .checkout()
                .quote(client, &cart)
                .await
                .unwrap()
                .methods
                .into_iter()
                .filter(|m| m.renewal.is_some())
                .map(|m| m.method.unwrap_or_default())
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(offered(cart(&tariff, 30, None)).await, ["sbp"]);
    let mut devices = cart(&tariff, 30, None);
    devices.extra_devices = 1;
    assert!(offered(devices.clone()).await.is_empty());
    assert!(
        begin(&kit, client, devices, RECURRING_METHOD)
            .await
            .is_err()
    );

    begin(&kit, client, cart(&tariff, 30, None), "sbp")
        .await
        .unwrap();
    assert_eq!(
        count(&kit, "SELECT count(*) FROM provider_subscriptions").await,
        0,
        "без галочки оплата разовая"
    );
    configure(&kit, false).await;
    assert!(offered(cart(&tariff, 30, None)).await.is_empty());
    assert!(
        begin(&kit, client, cart(&tariff, 30, None), RECURRING_METHOD)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn потерянные_уведомления_находит_сверка_без_двойного_продления() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    let order_id = start(&kit, client, &tariff).await;
    stub.confirm();
    let first = stub.charge("APAY-1", "SUCCESS");
    assert_eq!(sweep(&kit).await.charges, 1);
    let order = order_by_public_id(&kit.services, order_id).await;
    fulfil(&kit, order.id).await;
    assert_eq!(deliver(&kit, &first).await, 200);
    month_passed(&kit).await;
    let second = stub.charge("APAY-2", "SUCCESS");
    assert_eq!(sweep(&kit).await.charges, 1);
    assert_eq!(deliver(&kit, &second).await, 200);
    assert_eq!(sweep(&kit).await.charges, 0);
    assert_eq!(
        count(&kit, "SELECT count(*) FROM payments WHERE status = 'paid'").await,
        2
    );
}

#[tokio::test]
async fn подтверждение_без_списания_уходит_на_решение_и_закрывается_списанием() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    start(&kit, client, &tariff).await;
    deliver(&kit, &stub.confirm()).await;
    let open = "SELECT count(*) FROM payment_notices WHERE event_key LIKE 'renewal_unclear:%' \
                AND resolved_at IS NULL";
    sweep(&kit).await;
    assert_eq!(count(&kit, open).await, 0, "час ещё не прошёл");
    run(
        &kit,
        "UPDATE provider_subscriptions SET activated_at = now() - interval '2 hours'",
    )
    .await;
    sweep(&kit).await;
    sweep(&kit).await;
    assert_eq!(count(&kit, open).await, 1);
    assert_eq!(deliver(&kit, &stub.charge("APAY-1", "SUCCESS")).await, 200);
    assert_eq!(count(&kit, open).await, 0);
    assert!(paid(&kit, "APAY-1").await.is_some());
}

#[tokio::test]
async fn незаконченное_оформление_через_сутки_отменяется_в_antilopay() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    start(&kit, client, &tariff).await;
    sweep(&kit).await;
    assert_eq!(stub.cancels(), 0);
    run(
        &kit,
        "UPDATE provider_subscriptions SET created_at = now() - interval '25 hours'",
    )
    .await;
    sweep(&kit).await;
    assert_eq!(stub.cancels(), 1);
    assert_eq!(link_of(&kit).await.status(), LinkStatus::Failed);
}

#[tokio::test]
async fn напоминание_за_сутки_приходит_один_раз_и_не_после_отмены() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let (client, _, subscription) = subscribe(&kit, &stub).await;
    told(&kit).await;
    let renewals = kit.services.renewals();
    assert_eq!(renewals.sweep(Utc::now()).await.unwrap().reminded, 0);
    month_passed(&kit).await;
    run(
        &kit,
        "UPDATE provider_subscriptions SET next_charge_at = now() + interval '20 hours'",
    )
    .await;
    assert_eq!(renewals.sweep(Utc::now()).await.unwrap().reminded, 1);
    assert_eq!(renewals.sweep(Utc::now()).await.unwrap().reminded, 0);
    let sent: Vec<Value> = told(&kit)
        .await
        .into_iter()
        .filter(|(name, _)| name == UPCOMING_TEMPLATE)
        .map(|(_, params)| params)
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["provider_title"], "Antilopay");
    assert_eq!(sent[0]["amount"]["minor"], 19_900);
    assert!(renewals.upcoming_current(client, &sent[0]).await.unwrap());
    let view = renewals
        .cancel_subscription(subscription.id, CancelSource::Client, Actor::Client(client))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.status, LinkStatus::Cancelled);
    assert_eq!(stub.cancels(), 1);
    assert!(!renewals.upcoming_current(client, &sent[0]).await.unwrap());
}

#[tokio::test]
async fn неудачное_списание_ждёт_конца_срока_и_отменяет_подписку_antilopay() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let (_, _, subscription) = subscribe(&kit, &stub).await;
    told(&kit).await;
    month_passed(&kit).await;
    stub.set("ACTIVE_FAILED", 1);
    let failed = stub.charge("APAY-2", "FAIL");
    assert_eq!(deliver(&kit, &failed).await, 200);
    assert_eq!(deliver(&kit, &failed).await, 200);
    assert!(link_of(&kit).await.past_due_at.is_some());
    let past_due = told(&kit)
        .await
        .into_iter()
        .filter(|(name, _)| name == PAST_DUE_TEMPLATE)
        .count();
    assert_eq!(past_due, 1);
    sweep(&kit).await;
    assert_eq!(stub.cancels(), 0, "срок ещё не кончился");
    expire_in(
        &kit,
        &subscription,
        Utc::now() - Duration::minutes(5),
        SubscriptionStatus::Active,
    )
    .await;
    sweep(&kit).await;
    assert_eq!(link_of(&kit).await.status(), LinkStatus::Cancelled);
    assert_eq!(stub.cancels(), 1);
}

#[tokio::test]
async fn новая_цена_тарифа_не_меняет_сумму_оформленной_подписки() {
    let Some((kit, stub, _server)) = kit().await else {
        return;
    };
    let (_, tariff, _) = subscribe(&kit, &stub).await;
    let changed = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE tariff_periods SET price_rub_minor = 35000 WHERE tariff_id = $1 AND days = 30",
        )
        .bind(tariff.id.0)
        .execute(conn.conn())
        .await
        .unwrap()
        .rows_affected()
    };
    assert_eq!(changed, 1);
    month_passed(&kit).await;
    assert_eq!(deliver(&kit, &stub.charge("APAY-2", "SUCCESS")).await, 200);
    let renewal = paid(&kit, "APAY-2")
        .await
        .expect("продление по прежней цене");
    assert_eq!(renewal.amount.minor, 19_900);
    fulfil(&kit, renewal.order_id).await;
}
