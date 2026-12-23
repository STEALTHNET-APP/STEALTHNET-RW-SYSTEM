use super::testkit::*;
use super::*;
use crate::SystemClock;
use crate::services::{EnvFallbacks, ServiceDeps, Services};
use sn_domain::payment::{PaymentStatus, providers};
use sn_domain::settings::keys;
use sn_domain::traffic::TrafficPolicy;
use sn_modules::ModuleRegistry;
use sn_payments::ProviderRegistry;
use sn_payments::providers::{Balance, Nano, NanoInvoice};
use sn_remnawave::fake::FakeRemnawave;
use sn_remnawave::{InternalSquad, SquadInfo};
use sn_store::SecretBox;
use sn_store::testing::test_store;
use std::sync::Arc;
use uuid::Uuid;
use wiremock::matchers::{body_partial_json, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WALLET: &str = "nano_15goxwrqoqyasbq5kyfiuot9ttcp8khjgn7u9am5xcexcdpzwqrpfbr3ud6c";

struct Setup {
    db: sn_store::testing::TestDb,
    services: Services,
    chain: MockServer,
    client_id: sn_domain::ids::ClientId,
    tariff: sn_domain::tariff::Tariff,
}

fn use_fake_remna(services: &Services) {
    let remna = Arc::new(FakeRemnawave::new());
    remna.set_squads(vec![InternalSquad {
        uuid: Uuid::from_u128(1),
        name: "Сквад 1".into(),
        view_position: 0,
        info: SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    services.set_remna(Some(remna));
}

async fn setup() -> Option<Setup> {
    let db = test_store().await?;
    let chain = MockServer::start().await;
    let registry = ProviderRegistry::new(vec![
        Arc::new(Nano::with_endpoints(chain.uri(), chain.uri())),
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
            .set(keys::PUBLIC_URL, &serde_json::json!(PUBLIC_URL), None)
            .await
            .unwrap();
        conn.settings()
            .set(
                &keys::provider(providers::NANO),
                &serde_json::json!({
                    "enabled": true,
                    "config": {"wallet": WALLET, "rate": "5"}
                }),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    use_fake_remna(&services);
    let client_id = client(&services, 5_093_118_422).await;
    let category_id = category(&services, "VPN").await;
    let tariff = tariff(
        &services,
        category_id,
        "Стандарт",
        TrafficPolicy::UNLIMITED,
        vec![squad(1)],
    )
    .await;
    Some(Setup {
        db,
        services,
        chain,
        client_id,
        tariff,
    })
}

fn nano_request(tariff: &sn_domain::tariff::Tariff) -> CheckoutRequest {
    CheckoutRequest {
        cart: cart(tariff, 90, None),
        provider: providers::NANO.into(),
        method: None,
        channel: Channel::Bot,
        return_url: None,
    }
}

async fn nano_payment(
    services: &Services,
    client_id: sn_domain::ids::ClientId,
    tariff: &sn_domain::tariff::Tariff,
) -> sn_domain::payment::Payment {
    let CheckoutResult::Redirect { payment_id, .. } = services
        .checkout()
        .start(client_id, &nano_request(tariff))
        .await
        .unwrap()
    else {
        panic!("ожидалась ссылка на оплату");
    };
    let mut conn = services.store().conn().await.unwrap();
    conn.payments().by_public_id(payment_id).await.unwrap()
}

async fn expire(services: &Services, payment: &sn_domain::payment::Payment, ago: &str) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(&format!(
        "UPDATE payments SET expires_at = now() - interval '{ago}' WHERE id = $1"
    ))
    .bind(payment.id.0)
    .execute(conn.conn())
    .await
    .unwrap();
    conn.payments()
        .expire_stale(services.now(), 10)
        .await
        .unwrap();
}

fn parsed(payment: &sn_domain::payment::Payment) -> NanoInvoice {
    NanoInvoice::parse(payment.provider_txid.as_deref().unwrap()).unwrap()
}

async fn shift_ids(services: &Services, last: i64) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("SELECT setval(pg_get_serial_sequence('payments', 'id'), $1)")
        .bind(last)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn transfers(chain: &MockServer, list: &[(&str, u128, i64)]) {
    chain.reset().await;
    let blocks: serde_json::Map<String, serde_json::Value> = list
        .iter()
        .map(|(hash, raw, _)| {
            (
                (*hash).to_string(),
                serde_json::json!({"amount": raw.to_string(), "source": WALLET}),
            )
        })
        .collect();
    for (action, body) in [
        ("receivable", serde_json::json!({"blocks": blocks})),
        ("account_history", serde_json::json!({"history": ""})),
    ] {
        Mock::given(method("POST"))
            .and(body_partial_json(serde_json::json!({"action": action})))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(chain)
            .await;
    }
    for (hash, raw, time) in list {
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({"action": "blocks_info", "hashes": [hash]}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "blocks": {(*hash): {
                    "amount": raw.to_string(),
                    "local_timestamp": time.to_string(),
                    "confirmed": "true",
                    "subtype": "send",
                    "contents": {"type": "state", "link_as_account": WALLET}
                }}
            })))
            .mount(chain)
            .await;
    }
}

const FIRST: &str = "A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1";
const SECOND: &str = "B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2";

async fn status(services: &Services, payment: &sn_domain::payment::Payment) -> PaymentStatus {
    let mut conn = services.store().conn().await.unwrap();
    conn.payments().get(payment.id).await.unwrap().status
}

#[tokio::test]
async fn счета_с_одинаковой_меткой_получают_разные_суммы_и_не_делят_перевод() {
    let Some(Setup {
        db,
        services,
        chain,
        client_id,
        tariff,
    }) = setup().await
    else {
        return;
    };
    shift_ids(&services, 40).await;
    let first = nano_payment(&services, client_id, &tariff).await;
    shift_ids(&services, 1_040).await;
    let second = nano_payment(&services, client_id, &tariff).await;
    assert_eq!((first.id.0, second.id.0), (41, 1_041));
    let (a, b) = (parsed(&first), parsed(&second));
    assert_eq!(a.xno(), "1.398041");
    assert_eq!(b.xno(), "1.398042");
    let now = services.now().timestamp();
    transfers(&chain, &[(FIRST, a.raw, now)]).await;
    let report = services.inbox().watch_chain(services.now()).await.unwrap();
    assert_eq!((report.checked, report.settled, report.failed), (2, 1, 0));
    assert_eq!(status(&services, &first).await, PaymentStatus::Paid);
    assert_eq!(status(&services, &second).await, PaymentStatus::Pending);
    shift_ids(&services, 2_040).await;
    let third = nano_payment(&services, client_id, &tariff).await;
    assert_eq!(parsed(&third).xno(), "1.398043");
    db.cleanup().await;
}

#[tokio::test]
async fn одновременные_счета_не_получают_одну_сумму() {
    let Some(Setup {
        db,
        services,
        client_id,
        tariff,
        ..
    }) = setup().await
    else {
        return;
    };
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("ALTER TABLE payments ALTER COLUMN id SET INCREMENT BY 1000")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let other = client(&services, 5_093_118_423).await;
    let third = client(&services, 5_093_118_424).await;
    let (a, b, c) = tokio::join!(
        nano_payment(&services, client_id, &tariff),
        nano_payment(&services, other, &tariff),
        nano_payment(&services, third, &tariff),
    );
    let sums: std::collections::HashSet<u128> =
        [&a, &b, &c].into_iter().map(|p| parsed(p).raw).collect();
    assert_eq!(sums.len(), 3);
    db.cleanup().await;
}

#[tokio::test]
async fn один_перевод_не_оплачивает_второй_счёт_даже_при_одинаковой_сумме() {
    let Some(Setup {
        db,
        services,
        chain,
        client_id,
        tariff,
    }) = setup().await
    else {
        return;
    };
    let first = nano_payment(&services, client_id, &tariff).await;
    let second = nano_payment(&services, client_id, &tariff).await;
    let invoice = parsed(&first);
    let same = NanoInvoice {
        created: invoice.created + 1,
        ..invoice.clone()
    };
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE payments SET provider_txid = $2, \
             provider_payload = jsonb_build_object('amount_key', $3::text) WHERE id = $1",
        )
        .bind(second.id.0)
        .bind(same.external_id())
        .bind(same.amount_key())
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let now = services.now().timestamp();
    transfers(&chain, &[(FIRST, invoice.raw, now)]).await;
    for _ in 0..2 {
        services.inbox().watch_chain(services.now()).await.unwrap();
    }
    let paid = [
        status(&services, &first).await,
        status(&services, &second).await,
    ];
    assert_eq!(
        paid.iter().filter(|s| **s == PaymentStatus::Paid).count(),
        1,
        "{paid:?}"
    );
    transfers(
        &chain,
        &[(FIRST, invoice.raw, now), (SECOND, invoice.raw, now)],
    )
    .await;
    services.inbox().watch_chain(services.now()).await.unwrap();
    assert_eq!(status(&services, &first).await, PaymentStatus::Paid);
    assert_eq!(status(&services, &second).await, PaymentStatus::Paid);
    let mut conn = services.store().conn().await.unwrap();
    let used: Vec<String> = sqlx::query_scalar(
        "SELECT provider_payload->>'transfer' FROM payments WHERE provider = 'nano' ORDER BY 1",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(used, [format!("nano:{FIRST}"), format!("nano:{SECOND}")]);
    for payment in [&first, &second] {
        let own: String =
            sqlx::query_scalar("SELECT provider_payload->>'transfer' FROM payments WHERE id = $1")
                .bind(payment.id.0)
                .fetch_one(conn.conn())
                .await
                .unwrap();
        for transfer in &used {
            let claimed = conn
                .payments()
                .claim_transfer("nano", payment.id, transfer)
                .await
                .unwrap();
            assert_eq!(claimed, *transfer == own);
        }
    }
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn поздний_перевод_по_старому_курсу_засчитывается_своему_счёту() {
    let Some(Setup {
        db,
        services,
        chain,
        client_id,
        tariff,
    }) = setup().await
    else {
        return;
    };
    let old = nano_payment(&services, client_id, &tariff).await;
    expire(&services, &old, "1 minute").await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider(providers::NANO),
                &serde_json::json!({"enabled": true, "config": {"wallet": WALLET, "rate": "4"}}),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    use_fake_remna(&services);
    let fresh = nano_payment(&services, client_id, &tariff).await;
    assert!(parsed(&fresh).raw > parsed(&old).raw);
    let now = services.now().timestamp();
    transfers(&chain, &[(FIRST, parsed(&old).raw, now)]).await;
    let report = services.inbox().watch_chain(services.now()).await.unwrap();
    assert_eq!((report.checked, report.settled), (2, 1));
    assert_eq!(status(&services, &old).await, PaymentStatus::Paid);
    assert_eq!(status(&services, &fresh).await, PaymentStatus::Pending);
    db.cleanup().await;
}
