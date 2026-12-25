use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{CheckoutRequest, CheckoutResult};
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
use sn_payments::providers::{Balance, CryptoPay, Platega};
use sn_payments::{ProviderRegistry, WebhookRequest};
use sn_remnawave::fake::FakeRemnawave;
use sn_store::SecretBox;
use sn_store::testing::test_store;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MERCHANT: &str = "29ef6fa6-0d2b-466c-9604-0363a30436cc";
const SECRET: &str = "platega-secret-key";
const SUB: &str = "9f1c2b7e-4d3a-4b5c-8e7f-1a2b3c4d5e6f";
const TELEGRAM: i64 = 5_093_118_422;

fn charge(n: u32) -> String {
    format!("7c9e6679-7425-40de-944b-{n:012}")
}

async fn platega_kit(server: &MockServer) -> Option<Kit> {
    let db = test_store().await?;
    let pay = Arc::new(TestPay::default());
    let registry = ProviderRegistry::new(vec![
        Arc::new(CryptoPay::new()),
        pay.clone(),
        Arc::new(Platega::with_api_base(server.uri())),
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
        conn.settings()
            .set(keys::PUBLIC_URL, &json!(PUBLIC_URL), None)
            .await
            .unwrap();
        conn.settings()
            .set(keys::CURRENCY, &json!("RUB"), None)
            .await
            .unwrap();
        settings::write_secret(
            &mut conn,
            services.secrets(),
            &secret_keys::provider(providers::PLATEGA, "secret"),
            Some(SECRET),
            None,
        )
        .await
        .unwrap();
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
    Some(kit)
}

async fn configure(kit: &Kit, recurring: bool) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider(providers::PLATEGA),
                &json!({
                    "enabled": true,
                    "config": {"merchant_id": MERCHANT, "recurring": recurring},
                    "methods": [{"code": "sbp"}, {"code": "subscription"}]
                }),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

fn hook(body: Value) -> InboundWebhook {
    InboundWebhook {
        provider: providers::PLATEGA.into(),
        till: Default::default(),
        request: WebhookRequest {
            headers: vec![
                ("X-MerchantId".into(), MERCHANT.into()),
                ("X-Secret".into(), SECRET.into()),
                ("User-Agent".into(), "Platega Payment".into()),
            ],
            body: Bytes::from(serde_json::to_vec(&body).unwrap()),
            remote_ip: None,
            route_suffix: None,
            query: None,
        },
    }
}

async fn deliver(kit: &Kit, body: Value) -> u16 {
    kit.services
        .inbox()
        .handle(hook(body))
        .await
        .unwrap()
        .reply
        .status()
}

fn charge_event(id: &str, status: &str, next: DateTime<Utc>) -> Value {
    json!({
        "id": id, "subscriptionId": SUB, "amount": 199, "currency": "RUB",
        "status": status, "paymentMethod": 6, "payload": "",
        "nextChargeAt": next.to_rfc3339()
    })
}

fn status_event(status: &str) -> Value {
    json!({"id": SUB, "subscriptionId": SUB, "amount": 199, "currency": "RUB", "status": status})
}

async fn mount_create(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/transaction/process"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "paymentMethod": "Subscription", "transactionId": SUB,
            "redirect": "https://pay.example.com/subscription/9f1c2b7e",
            "status": "PENDING", "merchantId": MERCHANT
        })))
        .mount(server)
        .await;
}

async fn mount_tx(server: &MockServer, id: &str, status: &str) {
    Mock::given(method("GET"))
        .and(path(format!("/transaction/{id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": id, "status": status,
            "paymentDetails": {"amount": 199, "currency": "RUB"}, "payload": ""
        })))
        .mount(server)
        .await;
}

async fn mount_state(server: &MockServer, status: &str, success: u32, last: DateTime<Utc>) {
    let next = (last + Duration::days(30)).to_rfc3339();
    Mock::given(method("GET"))
        .and(path(format!("/subscription/{SUB}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": SUB, "status": status, "amount": 199, "currencyCode": "RUB",
            "intervalUnit": "Day", "intervalCount": 30,
            "startAt": (last - Duration::minutes(10)).to_rfc3339(), "nextChargeAt": next,
            "lastChargeAt": last.to_rfc3339(), "description": "Стандарт",
            "createdAt": (last - Duration::minutes(10)).to_rfc3339(),
            "customerEmail": "payer@example.com",
            "chargeMetrics": {
                "chargesTotal": success, "chargesSuccess": success, "chargesFailed": 0,
                "totalAmount": 199 * success, "lastChargeAt": last.to_rfc3339(), "nextChargeAt": next
            },
            "trialPeriodDays": 0, "trialAmount": 0
        })))
        .mount(server)
        .await;
}

async fn mount_cancel(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path(format!("/subscription/{SUB}/cancel")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"subscriptionId": SUB, "status": "cancelled"})),
        )
        .mount(server)
        .await;
}

async fn cancel_calls(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == format!("/subscription/{SUB}/cancel"))
        .count()
}

async fn link_of(kit: &Kit) -> Link {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as::<_, Link>(&format!(
        "SELECT {LINK_COLUMNS} FROM provider_subscriptions WHERE external_id = $1"
    ))
    .bind(SUB)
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

async fn due_now(kit: &Kit) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query("UPDATE provider_subscriptions SET check_at = now() - interval '1 minute' WHERE external_id = $1")
        .bind(SUB)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn month_passed(kit: &Kit) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE provider_subscription_charges SET charged_at = charged_at - interval '30 days'",
    )
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn told(kit: &Kit) -> Vec<(String, serde_json::Value)> {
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

async fn templates(kit: &Kit) -> Vec<String> {
    told(kit).await.into_iter().map(|(name, _)| name).collect()
}

async fn payment_by_txid(kit: &Kit, txid: &str) -> Option<Payment> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments()
        .by_provider_txid(providers::PLATEGA, txid)
        .await
        .unwrap()
}

async fn start(kit: &Kit, client: ClientId, tariff: &Tariff, days: u32) -> Uuid {
    let result = kit
        .services
        .checkout()
        .start(
            client,
            &CheckoutRequest {
                cart: cart(tariff, days, None),
                provider: providers::PLATEGA.into(),
                method: Some(RECURRING_METHOD.into()),
                channel: crate::checkout::Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Redirect { order_id, .. } = result else {
        panic!("ожидалась форма Platega: {result:?}");
    };
    order_id
}

async fn fulfil(kit: &Kit, order: OrderId) -> Order {
    let outcome = kit.services.fulfillment().run(order).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    self::order(&kit.services, order).await
}

struct Subscribed {
    subscription: Subscription,
}

async fn subscribe(kit: &Kit, server: &MockServer) -> Subscribed {
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    mount_create(server).await;
    let order_id = start(kit, client, &tariff, 30).await;
    let first = charge(1);
    mount_tx(server, &first, "CONFIRMED").await;
    let next = Utc::now() + Duration::days(30);
    assert_eq!(
        deliver(kit, charge_event(&first, "CONFIRMED", next)).await,
        200
    );
    let order = order_by_public_id(&kit.services, order_id).await;
    let order = fulfil(kit, order.id).await;
    let subscription = self::subscription(&kit.services, &order).await;
    Subscribed { subscription }
}

#[tokio::test]
async fn автопродление_platega_оформляется_через_форму_и_продлевается() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    let hint = |days: u32| {
        let kit = &kit;
        let tariff = &tariff;
        async move {
            kit.services
                .checkout()
                .quote(client, &cart(tariff, days, None))
                .await
                .unwrap()
                .methods
                .into_iter()
                .find(|m| m.method.as_deref() == Some(RECURRING_METHOD))
                .map(|m| m.hint)
        }
    };
    assert_eq!(
        hint(30).await.as_deref(),
        Some("199\u{a0}₽ сейчас и раз в 30 дней, пока не отключите")
    );
    assert_eq!(
        hint(90).await.as_deref(),
        Some("499\u{a0}₽ сейчас и раз в 3 месяца, пока не отключите")
    );
    mount_create(&server).await;
    let order_id = start(&kit, client, &tariff, 30).await;
    let pending = link_of(&kit).await;
    assert_eq!(pending.status(), LinkStatus::Pending);
    assert_eq!(pending.periodicity, "day:30");
    assert_eq!(pending.every_text, "раз в 30 дней");
    assert_eq!(pending.amount_minor, 19_900);
    assert_eq!(pending.email, "");
    let order = order_by_public_id(&kit.services, order_id).await;
    let placeholder = format!("sub:{SUB}");
    let payment = payment_by_txid(&kit, &placeholder)
        .await
        .expect("платёж оформления с номером подписки");
    assert_eq!(payment.order_id, order.id);
    assert!(matches!(
        kit.services.inbox().poll_payment(payment.id).await.unwrap(),
        crate::inbox::PollResult::Unsupported
    ));
    let soon = format!(
        "SELECT count(*) FROM provider_subscriptions WHERE external_id = '{SUB}' \
         AND check_at <= now() + interval '6 minutes'"
    );
    assert_eq!(count(&kit, &soon).await, 0);
    assert_eq!(
        deliver(&kit, status_event("SUBSCRIPTION_ACTIVATED")).await,
        200
    );
    assert_eq!(
        count(&kit, &soon).await,
        1,
        "после подтверждения подписки сверка назначена скоро"
    );

    let first = charge(1);
    mount_tx(&server, &first, "CONFIRMED").await;
    let next = Utc::now() + Duration::days(30);
    assert_eq!(
        deliver(&kit, charge_event(&first, "CONFIRMED", next)).await,
        200
    );
    assert_eq!(
        deliver(&kit, charge_event(&first, "CONFIRMED", next)).await,
        200
    );
    let paid = payment_by_txid(&kit, &first)
        .await
        .expect("первое списание");
    assert_eq!(paid.id, payment.id);
    assert_eq!(paid.status, PaymentStatus::Paid);
    assert!(payment_by_txid(&kit, &placeholder).await.is_none());
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Active);
    assert_eq!(
        link.next_charge_at.map(|t| t.timestamp()),
        Some(next.timestamp())
    );
    let order = fulfil(&kit, order.id).await;
    let subscription = self::subscription(&kit.services, &order).await;
    assert_eq!(link_of(&kit).await.subscription_id, Some(subscription.id.0));
    let expire = remna_user(&kit, &subscription).await.expire_at;
    let expected = next + Duration::hours(48);
    assert!(
        (expire - expected).num_seconds().abs() < 120,
        "срок до следующего списания и двое суток запаса: {expire} против {expected}"
    );

    let second = charge(2);
    mount_tx(&server, &second, "CONFIRMED").await;
    month_passed(&kit).await;
    let later = Utc::now() + Duration::days(30);
    let inbox = kit.services.inbox();
    let (a, b) = tokio::join!(
        inbox.handle(hook(charge_event(&second, "CONFIRMED", later))),
        inbox.handle(hook(charge_event(&second, "CONFIRMED", later)))
    );
    assert!(a.is_ok() && b.is_ok());
    let renewal = payment_by_txid(&kit, &second).await.expect("продление");
    assert_eq!(renewal.amount.minor, 19_900);
    let renewed = fulfil(&kit, renewal.order_id).await;
    assert_eq!(renewed.kind, sn_domain::order::OrderKind::Renewal);
    let after = remna_user(&kit, &subscription).await.expire_at;
    assert_eq!(after, expire + Duration::days(30));
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM payments WHERE provider = 'platega' AND status = 'paid'"
        )
        .await,
        2
    );
}

#[tokio::test]
async fn потерянное_первое_списание_находит_сверка_а_колбэк_не_задваивает() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    mount_create(&server).await;
    let order_id = start(&kit, client, &tariff, 30).await;
    let charged = Utc::now() - Duration::minutes(3);
    mount_state(&server, "Active", 1, charged).await;
    due_now(&kit).await;
    let report = kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(report.charges, 1, "{report:?}");
    let found = format!("{SUB}#1");
    let payment = payment_by_txid(&kit, &found)
        .await
        .expect("первая оплата засчитана сверкой");
    assert_eq!(payment.status, PaymentStatus::Paid);
    assert_eq!(link_of(&kit).await.status(), LinkStatus::Active);
    let order = order_by_public_id(&kit.services, order_id).await;
    fulfil(&kit, order.id).await;
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM provider_subscription_charges WHERE found"
        )
        .await,
        1
    );

    let first = charge(1);
    mount_tx(&server, &first, "CONFIRMED").await;
    assert_eq!(
        deliver(
            &kit,
            charge_event(&first, "CONFIRMED", charged + Duration::days(30))
        )
        .await,
        200
    );
    let claimed = payment_by_txid(&kit, &first)
        .await
        .expect("номер списания из колбэка у того же платежа");
    assert_eq!(claimed.id, payment.id);
    assert!(payment_by_txid(&kit, &found).await.is_none());
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM provider_subscription_charges WHERE found"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM payments WHERE provider = 'platega'"
        )
        .await,
        1
    );
    assert_eq!(count(&kit, "SELECT count(*) FROM orders").await, 1);
}

#[tokio::test]
async fn потерянное_продление_находит_сверка_и_колбэк_не_задваивает() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let subscribed = subscribe(&kit, &server).await;
    let before = remna_user(&kit, &subscribed.subscription).await.expire_at;
    server.reset().await;
    month_passed(&kit).await;
    let charged = Utc::now();
    mount_state(&server, "Active", 2, charged).await;
    due_now(&kit).await;
    let report = kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(report.charges, 1, "{report:?}");
    let found = format!("{SUB}#2");
    let renewal = payment_by_txid(&kit, &found)
        .await
        .expect("продление найдено сверкой");
    fulfil(&kit, renewal.order_id).await;
    assert!(remna_user(&kit, &subscribed.subscription).await.expire_at > before);

    let second = charge(2);
    mount_tx(&server, &second, "CONFIRMED").await;
    assert_eq!(
        deliver(
            &kit,
            charge_event(&second, "CONFIRMED", charged + Duration::days(30))
        )
        .await,
        200
    );
    assert_eq!(
        payment_by_txid(&kit, &second).await.map(|p| p.id),
        Some(renewal.id)
    );
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM payments WHERE provider = 'platega'"
        )
        .await,
        2
    );

    server.reset().await;
    mount_state(&server, "Active", 4, Utc::now()).await;
    due_now(&kit).await;
    let report = kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(report.charges, 0, "{report:?}");
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM payments WHERE provider = 'platega'"
        )
        .await,
        2
    );
    assert_eq!(
        count(
            &kit,
            &format!(
                "SELECT count(*) FROM payment_notices WHERE event_key = 'renewal_missing:{SUB}:4'"
            )
        )
        .await,
        1,
        "два пропущенных списания ждут решения оператора"
    );
}

#[tokio::test]
async fn неудачное_списание_ждёт_конца_срока_и_отменяет_подписку_platega() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let subscribed = subscribe(&kit, &server).await;
    jobs(&kit.services).await;
    assert_eq!(
        deliver(&kit, status_event("SUBSCRIPTION_PAST_DUE")).await,
        200
    );
    assert_eq!(
        deliver(&kit, status_event("SUBSCRIPTION_PAST_DUE")).await,
        200
    );
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Active);
    assert!(link.past_due_at.is_some());
    let sent = told(&kit).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "renewal.past_due");
    assert_eq!(
        sent[0].1["subscription_id"],
        json!(subscribed.subscription.id)
    );
    let view = kit
        .services
        .renewals()
        .view(subscribed.subscription.id)
        .await
        .unwrap()
        .unwrap();
    assert!(view.past_due_at.is_some());

    server.reset().await;
    mount_state(&server, "PastDue", 1, Utc::now() - Duration::days(30)).await;
    mount_cancel(&server).await;
    due_now(&kit).await;
    kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(
        link_of(&kit).await.status(),
        LinkStatus::Active,
        "срок ещё не кончился"
    );
    assert_eq!(cancel_calls(&server).await, 0);

    expire_in(
        &kit,
        &subscribed.subscription,
        Utc::now() - Duration::minutes(5),
        SubscriptionStatus::Active,
    )
    .await;
    due_now(&kit).await;
    kit.services.renewals().sweep(Utc::now()).await.unwrap();
    let closed = link_of(&kit).await;
    assert_eq!(closed.status(), LinkStatus::Cancelled);
    assert_eq!(closed.cancel_source.as_deref(), Some("past_due"));
    assert_eq!(cancel_calls(&server).await, 1);
    assert!(
        templates(&kit)
            .await
            .contains(&"autorenew.disabled".to_string())
    );
}

#[tokio::test]
async fn списание_после_неудачи_продлевает_и_снимает_просрочку() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    subscribe(&kit, &server).await;
    assert_eq!(
        deliver(&kit, status_event("SUBSCRIPTION_PAST_DUE")).await,
        200
    );
    assert!(link_of(&kit).await.past_due_at.is_some());
    let second = charge(2);
    mount_tx(&server, &second, "CONFIRMED").await;
    month_passed(&kit).await;
    assert_eq!(
        deliver(
            &kit,
            charge_event(&second, "CONFIRMED", Utc::now() + Duration::days(29))
        )
        .await,
        200
    );
    let link = link_of(&kit).await;
    assert_eq!(link.past_due_at, None);
    assert_eq!(link.status(), LinkStatus::Active);
    assert!(payment_by_txid(&kit, &second).await.is_some());
}

#[tokio::test]
async fn отмена_клиентом_и_в_самой_platega() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let subscribed = subscribe(&kit, &server).await;
    mount_cancel(&server).await;
    let view = kit
        .services
        .renewals()
        .cancel_subscription(
            subscribed.subscription.id,
            CancelSource::Client,
            Actor::Client(subscribed.subscription.client_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.status, LinkStatus::Cancelled);
    assert_eq!(view.problem, None);
    assert_eq!(cancel_calls(&server).await, 1);
    assert_eq!(link_of(&kit).await.cancel_source.as_deref(), Some("client"));
    let mut conn = kit.services.store().conn().await.unwrap();
    let now = conn
        .subscriptions()
        .get(subscribed.subscription.id)
        .await
        .unwrap();
    assert!(!now.autorenew.enabled);
}

#[tokio::test]
async fn отмена_в_platega_закрывает_автопродление_и_пишет_клиенту() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    subscribe(&kit, &server).await;
    jobs(&kit.services).await;
    assert_eq!(
        deliver(&kit, status_event("SUBSCRIPTION_CANCELLED")).await,
        200
    );
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Cancelled);
    assert_eq!(link.cancel_source.as_deref(), Some("provider"));
    let notified = jobs(&kit.services)
        .await
        .into_iter()
        .find_map(|job| match job {
            JobPayload::Notify {
                template, params, ..
            } if template == CANCELLED_TEMPLATE => Some(params),
            _ => None,
        });
    assert_eq!(
        notified.and_then(|p| p["provider_title"].as_str().map(str::to_string)),
        Some("Platega".to_string())
    );
    assert_eq!(cancel_calls(&server).await, 0);
}

#[tokio::test]
async fn неподтверждённая_подписка_закрывается_без_писем() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    mount_create(&server).await;
    start(&kit, client, &tariff, 30).await;
    jobs(&kit.services).await;
    mount_state(&server, "PendingAgreement", 0, Utc::now()).await;
    due_now(&kit).await;
    kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(link_of(&kit).await.status(), LinkStatus::Pending);
    server.reset().await;
    mount_state(&server, "Failed", 0, Utc::now()).await;
    due_now(&kit).await;
    kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(link_of(&kit).await.status(), LinkStatus::Failed);
    assert!(templates(&kit).await.is_empty());
    assert_eq!(
        count(&kit, "SELECT count(*) FROM payments WHERE status = 'paid'").await,
        0
    );

    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE provider_subscriptions SET status = 'pending', check_at = NULL")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    server.reset().await;
    due_now(&kit).await;
    assert!(
        kit.services
            .renewals()
            .sweep(Utc::now())
            .await
            .unwrap()
            .failed
            > 0
    );
    assert_eq!(
        link_of(&kit).await.status(),
        LinkStatus::Pending,
        "день ещё не прошёл: подписку проверят позже"
    );
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE provider_subscriptions SET created_at = now() - interval '2 days'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    due_now(&kit).await;
    kit.services.renewals().sweep(Utc::now()).await.unwrap();
    assert_eq!(
        link_of(&kit).await.status(),
        LinkStatus::Failed,
        "Platega не знает подписку больше суток — привязка закрыта"
    );
}

#[tokio::test]
async fn чарджбэк_списания_отменяет_подписку_platega() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    subscribe(&kit, &server).await;
    server.reset().await;
    mount_tx(&server, &charge(1), "CHARGEBACKED").await;
    mount_cancel(&server).await;
    assert_eq!(
        deliver(
            &kit,
            charge_event(&charge(1), "CHARGEBACKED", Utc::now() + Duration::days(30))
        )
        .await,
        200
    );
    let payment = payment_by_txid(&kit, &charge(1)).await.unwrap();
    assert_eq!(payment.status, PaymentStatus::Refunded);
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Cancelled);
    assert_eq!(link.cancel_source.as_deref(), Some("chargeback"));
    assert_eq!(cancel_calls(&server).await, 1);
}

#[tokio::test]
async fn кнопка_platega_только_у_подходящих_сроков_по_полной_цене() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE tariff_periods SET days = 45 WHERE tariff_id = $1 AND days = 90")
            .bind(tariff.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let tariff = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.tariffs().get(tariff.id).await.unwrap()
    };
    let client = client(&kit.services, TELEGRAM).await;
    let offered = |cart: crate::checkout::CartRequest| {
        let kit = &kit;
        async move {
            kit.services
                .checkout()
                .quote(client, &cart)
                .await
                .unwrap()
                .methods
                .iter()
                .any(|m| m.method.as_deref() == Some(RECURRING_METHOD))
        }
    };
    assert!(offered(cart(&tariff, 30, None)).await);
    assert!(!offered(cart(&tariff, 45, None)).await);
    let mut devices = cart(&tariff, 30, None);
    devices.extra_devices = 1;
    assert!(!offered(devices).await);
    let terms = kit
        .services
        .renewals()
        .terms(providers::PLATEGA)
        .await
        .unwrap();
    let shown: Vec<(u32, Option<&str>)> =
        terms.iter().map(|t| (t.days, t.every.as_deref())).collect();
    assert_eq!(shown, [(30, Some("раз в 30 дней")), (45, None)]);
    configure(&kit, false).await;
    assert!(!offered(cart(&tariff, 30, None)).await);
}

#[tokio::test]
async fn отмеченная_вручную_первая_оплата_принимает_номер_из_колбэка() {
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    mount_create(&server).await;
    let order_id = start(&kit, client, &tariff, 30).await;
    let (admin, _) = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "correct horse battery staple 42")
        .await
        .unwrap();
    let payment = payment_by_txid(&kit, &format!("sub:{SUB}")).await.unwrap();
    kit.services
        .inbox()
        .mark_paid(payment.id, admin, Some("клиент прислал чек"))
        .await
        .unwrap();
    assert_eq!(link_of(&kit).await.status(), LinkStatus::Active);
    let order = order_by_public_id(&kit.services, order_id).await;
    fulfil(&kit, order.id).await;
    let first = charge(1);
    mount_tx(&server, &first, "CONFIRMED").await;
    mount_state(&server, "Active", 1, Utc::now()).await;
    assert_eq!(
        deliver(
            &kit,
            charge_event(&first, "CONFIRMED", Utc::now() + Duration::days(30))
        )
        .await,
        200
    );
    assert_eq!(
        payment_by_txid(&kit, &first).await.map(|p| p.id),
        Some(payment.id)
    );
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM payments WHERE provider = 'platega'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &kit,
            "SELECT count(*) FROM provider_subscription_charges WHERE found"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn оплата_подпиской_platega_в_отсрочке_даёт_доступ_до_следующего_списания() {
    use sn_modules::CoreApi;
    let server = MockServer::start().await;
    let Some(kit) = platega_kit(&server).await else {
        return;
    };
    crate::grace::tests::set_grace(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let client = client(&kit.services, TELEGRAM).await;
    kit.services
        .change_balance(sn_modules::BalanceChange {
            client_id: client,
            wallet: sn_domain::ledger::Wallet::Main,
            amount: Money::new(100_000, Currency::Rub),
            kind: sn_domain::ledger::LedgerKind::TopUp,
            comment: None,
            idempotency_key: format!("grace:{}", Uuid::new_v4()),
            order_id: None,
            payment_id: None,
        })
        .await
        .unwrap();
    let bought = buy_with_balance(&kit.services, client, cart(&tariff, 90, None)).await;
    let bought = fulfil(&kit, bought.id).await;
    let held = self::subscription(&kit.services, &bought).await;
    let held = expire_in(
        &kit,
        &held,
        moment(Duration::minutes(-5)),
        SubscriptionStatus::Expired,
    )
    .await;
    let ended = held.mirror.expire_at.unwrap();
    let autorenew = kit.services.autorenew();
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(
        remna_user(&kit, &held).await.expire_at,
        ended + Duration::days(3)
    );
    mount_create(&server).await;
    let result = kit
        .services
        .checkout()
        .start(
            client,
            &CheckoutRequest {
                cart: cart(&tariff, 30, Some(&held)),
                provider: providers::PLATEGA.into(),
                method: Some(RECURRING_METHOD.into()),
                channel: crate::checkout::Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Redirect { order_id, .. } = result else {
        panic!("ожидалась форма Platega: {result:?}");
    };
    let first = charge(1);
    mount_tx(&server, &first, "CONFIRMED").await;
    let next = Utc::now() + Duration::days(30);
    assert_eq!(
        deliver(&kit, charge_event(&first, "CONFIRMED", next)).await,
        200
    );
    let order = order_by_public_id(&kit.services, order_id).await;
    let order = fulfil(&kit, order.id).await;
    let expire = remna_user(&kit, &held).await.expire_at;
    let expected = next + Duration::hours(48);
    assert!(
        (expire - expected).num_seconds().abs() < 120,
        "срок до следующего списания и двое суток запаса, дни отсрочки его не укорачивают: {expire} против {expected}"
    );
    let link = link_of(&kit).await;
    assert_eq!(link.status(), LinkStatus::Active);
    assert_eq!(link.subscription_id, Some(held.id.0));
    let rows = crate::grace::tests::rows(&kit, held.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "settled");
    assert_eq!(rows[0].3, Some(order.id.0));

    expire_in(
        &kit,
        &held,
        moment(Duration::minutes(-5)),
        SubscriptionStatus::Expired,
    )
    .await;
    assert_eq!(
        autorenew.grant_grace(kit.services.now()).await.unwrap(),
        0,
        "подписку с автопродлением через Platega продлевает сама Platega"
    );
    assert_eq!(crate::grace::tests::rows(&kit, held.id).await.len(), 1);
}
