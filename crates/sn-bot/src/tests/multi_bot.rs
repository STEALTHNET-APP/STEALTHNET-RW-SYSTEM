use super::stars::{
    Ledger, incoming, paid_update, quick, serve_ledger, serve_updates, stars_event,
};
use super::*;
use crate::broadcast::TelegramSender;
use crate::session::{Awaiting, Session};
use sn_domain::ids::{AdminId, PaymentId};
use sn_domain::payment::{
    Payment, PaymentStatus, RefundMethod, RefundSubscriptionAction, providers,
};
use sn_modules::catalog::broadcast::{
    self, Audience, Channel as Lane, Draft, Engine, EngineConfig, Sender, Status, telegram_video,
};
use sn_modules::{BotSender, Media, MediaFile, Outgoing, Recipient};
use sn_payments::providers::{StarsPreCheckout, TelegramStars};
use sn_services::admin::RefundRequest;
use sn_services::checkout::{CartRequest, Channel, CheckoutRequest, CheckoutResult};
use sn_services::stars_review::StarsReview;
use std::time::Instant;
use tokio::sync::oneshot;
use wiremock::matchers::{body_partial_json, body_string_contains, path};

const EXTRA: &str = "777001:EXTRA-secret-token-abcdefgh";
const EXTRA_ID: i64 = 777_001;
const PRIMARY_ID: i64 = 123_456;

async fn multi_setup() -> Option<(TestDb, Services, MockServer, AdminId)> {
    let db = test_store().await?;
    let server = telegram().await;
    let services = Services::new(ServiceDeps {
        store: db.store.clone(),
        payments: Arc::new(ProviderRegistry::with_telegram_api(&server.uri())),
        modules: Arc::new(ModuleRegistry::new(catalog::all()).unwrap()),
        secrets: Some(SecretBox::from_base64(&SecretBox::generate_key_base64()).unwrap()),
        clock: Arc::new(SystemClock),
        env: EnvFallbacks {
            bot_token: Some(TOKEN.into()),
            ..EnvFallbacks::default()
        },
    });
    services.reload().await.unwrap();
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-ботов")
        .await
        .unwrap()
        .0;
    services
        .multi_bots()
        .add("Резерв", EXTRA, admin)
        .await
        .unwrap();
    Some((db, services, server, admin))
}

fn extra_of(services: &Services) -> Services {
    let bots = services.extra_bots();
    services.scoped_to(&bots[0])
}

fn extra_ctx(services: &Services, server: &MockServer) -> BotCtx {
    BotCtx {
        services: extra_of(services),
        api: Arc::new(TelegramApi::new(&server.uri(), EXTRA, None)),
        username: Some("stealth_extra_bot".into()),
    }
}

fn profile(id: i64) -> TelegramProfile {
    TelegramProfile {
        id,
        username: None,
        first_name: Some("Алексей".into()),
        last_name: None,
        language_code: Some("ru".into()),
        is_premium: false,
    }
}

async fn enter(services: &Services, telegram_id: i64) -> ClientId {
    services
        .clients()
        .ensure_telegram(&profile(telegram_id), RegistrationSource::Bot, None)
        .await
        .unwrap()
        .0
        .id
}

fn through_extra(request: &wiremock::Request) -> bool {
    request.url.path().contains("/bot777001:")
}

fn through_primary(request: &wiremock::Request) -> bool {
    request.url.path().contains("/bot123456:")
}

async fn calls(server: &MockServer, name: &str) -> Vec<wiremock::Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.path().ends_with(&format!("/{name}")))
        .collect()
}

fn chat_of(request: &wiremock::Request) -> i64 {
    serde_json::from_slice::<serde_json::Value>(&request.body).unwrap()["chat_id"]
        .as_i64()
        .unwrap()
}

fn fail(code: u16, description: &str, retry_after: Option<u64>) -> ResponseTemplate {
    let mut body =
        serde_json::json!({ "ok": false, "error_code": code, "description": description });
    if let Some(seconds) = retry_after {
        body["parameters"] = serde_json::json!({ "retry_after": seconds });
    }
    ResponseTemplate::new(code).set_body_json(body)
}

async fn stars_tariff(db: &TestDb) -> sn_domain::tariff::Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Основные".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap();
    let tariff = tx
        .tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category.id,
            name: "Стандарт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 3,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![sn_domain::ids::SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 90,
                prices: CurrencyPrices {
                    usd: Some(699),
                    rub: Some(49_900),
                },
                stars: Some(Stars(350)),
                sort: 0,
                active: true,
            }],
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    tariff
}

async fn payment_by_public(db: &TestDb, public: uuid::Uuid) -> Payment {
    let mut conn = db.store.conn().await.unwrap();
    conn.payments().by_public_id(public).await.unwrap()
}

async fn invoice_bot(db: &TestDb, payment: PaymentId) -> Option<i64> {
    let mut conn = db.store.conn().await.unwrap();
    conn.multi_bots().payment_bot(payment).await.unwrap()
}

async fn star_event_bot(db: &TestDb, charge: &str) -> Option<i64> {
    let mut conn = db.store.conn().await.unwrap();
    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM bot_star_events WHERE charge_id = $1 AND event = 'successful_payment'",
    )
    .bind(charge)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    payload["bot_id"].as_i64()
}

async fn count(db: &TestDb, sql: &str) -> i64 {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query_scalar(sql)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn оплата_звёздами_через_доп_бота_идёт_его_токеном_от_счёта_до_возврата() {
    let Some((db, services, server, admin)) = multi_setup().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path_regex(r"/createInvoiceLink$"))
        .respond_with(ok(serde_json::json!("https://t.me/$extra-invoice")))
        .mount(&server)
        .await;
    services.set_remna(Some(Arc::new(sn_remnawave::fake::FakeRemnawave::new())));
    let tariff = stars_tariff(&db).await;
    let ctx = extra_ctx(&services, &server);
    let client = enter(&ctx.services, 770).await;
    let result = ctx
        .services
        .checkout()
        .start(
            client,
            &CheckoutRequest {
                cart: CartRequest {
                    tariff_id: tariff.id,
                    period_id: tariff.periods[0].id,
                    extra_devices: 0,
                    subscription_id: None,
                    promo_code: None,
                },
                provider: providers::STARS.into(),
                method: None,
                channel: Channel::Bot,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Redirect { payment_id, .. } = result else {
        panic!("ожидался счёт: {result:?}");
    };
    let invoices = calls(&server, "createInvoiceLink").await;
    assert_eq!(invoices.len(), 1);
    assert!(through_extra(&invoices[0]), "{}", invoices[0].url);
    let payment = payment_by_public(&db, payment_id).await;
    assert_eq!(invoice_bot(&db, payment.id).await, Some(EXTRA_ID));

    let query = StarsPreCheckout {
        query_id: "pq-770".into(),
        invoice_payload: payment.public_id.to_string(),
        total_amount: payment.amount.minor,
        currency: "XTR".into(),
        telegram_user_id: 770,
    };
    let refused = services
        .inbox()
        .stars_pre_checkout(&query)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "stars.other_bot");
    ctx.services
        .inbox()
        .stars_pre_checkout(&query)
        .await
        .unwrap();

    let update = paid_update(1, 770, &payment, "chg-770");
    handle_update(&ctx, serde_json::from_value(update.clone()).unwrap()).await;
    assert_eq!(
        payment_by_public(&db, payment_id).await.status,
        PaymentStatus::Paid
    );
    assert_eq!(star_event_bot(&db, "chg-770").await, Some(EXTRA_ID));
    handle_update(&ctx, serde_json::from_value(update.clone()).unwrap()).await;
    crate::stars::record(&services, &[stars_event(update.clone())])
        .await
        .unwrap();
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM bot_star_events WHERE charge_id = 'chg-770'"
        )
        .await,
        1
    );
    assert_eq!(star_event_bot(&db, "chg-770").await, Some(EXTRA_ID));
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM jobs WHERE kind = 'fulfill_order'"
        )
        .await,
        1
    );

    let ledger = Ledger::default();
    ledger.push(incoming(
        "chg-770",
        770,
        &payment.public_id.to_string(),
        350,
    ));
    serve_ledger(&server, &ledger).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/refundStarPayment$"))
        .respond_with(ok(serde_json::json!(true)))
        .mount(&server)
        .await;
    services
        .admin()
        .refund(
            payment.id,
            &RefundRequest {
                amount_minor: None,
                method: RefundMethod::Provider,
                subscription_action: RefundSubscriptionAction::Keep,
                reason: Some("клиент передумал".into()),
                key: None,
                outside: false,
                stop_autorenew: None,
            },
            admin,
        )
        .await
        .unwrap();
    let refunds = calls(&server, "refundStarPayment").await;
    assert_eq!(refunds.len(), 1);
    assert!(through_extra(&refunds[0]), "{}", refunds[0].url);
    let reads = calls(&server, "getStarTransactions").await;
    assert!(!reads.is_empty());
    assert!(reads.iter().all(through_extra));
    db.cleanup().await;
}

#[tokio::test]
async fn звёзды_на_проверке_из_доп_бота_возвращаются_его_токеном() {
    let Some((db, services, server, admin)) = multi_setup().await else {
        return;
    };
    let ctx = extra_ctx(&services, &server);
    let payment = super::stars::stars_invoice(&db, &services, 771).await;
    let mut update = paid_update(1, 771, &payment, "chg-771");
    update["message"]["successful_payment"]["total_amount"] = serde_json::json!(349);
    handle_update(&ctx, serde_json::from_value(update.clone()).unwrap()).await;
    assert_eq!(
        crate::stars::status(&services, &stars_event(update))
            .await
            .unwrap(),
        Some(crate::stars::Status::Review)
    );
    assert_eq!(star_event_bot(&db, "chg-771").await, Some(EXTRA_ID));
    Mock::given(method("POST"))
        .and(path(format!("/bot{EXTRA}/refundStarPayment")))
        .respond_with(ok(serde_json::json!(true)))
        .expect(1)
        .mount(&server)
        .await;
    let telegram = TelegramStars::with_api_base(server.uri());
    let review = StarsReview::with_telegram(&services, &telegram);
    let id = review
        .list(sn_domain::paging::PageRequest::default())
        .await
        .unwrap()
        .items[0]
        .id;
    review.refund(id, None, admin).await.unwrap();
    assert!(
        calls(&server, "refundStarPayment")
            .await
            .iter()
            .all(through_extra)
    );
    db.cleanup().await;
}

fn engine_config() -> EngineConfig {
    EngineConfig {
        per_second: 100,
        idle: Duration::from_millis(40),
        retry_pause: Duration::from_millis(40),
        lease: Duration::from_secs(2),
        grace: Duration::from_secs(2),
        ..EngineConfig::default()
    }
}

async fn send_all(services: &Services, server: &MockServer, draft: &Draft) -> broadcast::Broadcast {
    let ctx = services.module_context();
    let created = broadcast::create(&ctx, draft, None).await.unwrap();
    broadcast::start(&ctx, created.id, None, None)
        .await
        .unwrap();
    let sender: Arc<dyn BotSender> = Arc::new(TelegramSender::new(services.clone(), &server.uri()));
    let (stop, stopped) = oneshot::channel::<()>();
    let handle = tokio::spawn(
        Engine::new(ctx.clone(), Sender::Bot(sender), || true, engine_config()).run(async move {
            let _ = stopped.await;
        }),
    );
    let started = Instant::now();
    let done = loop {
        let view = broadcast::view(&ctx, created.id).await.unwrap();
        if view.status == Status::Done {
            break view;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "рассылка не закончилась: {view:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let _ = stop.send(());
    handle.await.unwrap();
    done
}

fn draft(text: &str) -> Draft {
    Draft {
        channel: Lane::Bot,
        subject: None,
        text: text.into(),
        image_id: None,
        poster_id: None,
        buttons: Vec::new(),
        audience: Audience::All,
        site: None,
    }
}

async fn ledger_of(db: &TestDb, broadcast: i64, telegram_id: i64) -> Vec<(i64, String)> {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT d.bot_id, d.state FROM multi_bot_broadcast_delivery d \
         JOIN client_identities i ON i.client_id = d.client_id AND i.kind = 'telegram' \
         WHERE d.broadcast_id = $1 AND i.value = $2 ORDER BY d.bot_id",
    )
    .bind(broadcast)
    .bind(telegram_id.to_string())
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn client_bot(db: &TestDb, telegram_id: i64, bot: i64) -> Option<bool> {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT b.unreachable FROM client_bots b \
         JOIN client_identities i ON i.client_id = b.client_id AND i.kind = 'telegram' \
         WHERE i.value = $1 AND b.bot_id = $2",
    )
    .bind(telegram_id.to_string())
    .bind(bot)
    .fetch_optional(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn рассылка_уходит_во_все_боты_клиента_и_учитывается_по_каждому() {
    let Some((db, services, server, _admin)) = multi_setup().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path(format!("/bot{EXTRA}/sendMessage")))
        .and(body_partial_json(serde_json::json!({ "chat_id": 913 })))
        .respond_with(fail(403, "Forbidden: bot was blocked by the user", None))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{EXTRA}/sendMessage")))
        .and(body_partial_json(serde_json::json!({ "chat_id": 914 })))
        .respond_with(fail(429, "Too Many Requests: retry after 1", Some(1)))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    let extra = extra_of(&services);
    for id in [911, 912, 913, 914] {
        enter(&services, id).await;
    }
    for id in [911, 913, 914] {
        enter(&extra, id).await;
    }
    let done = send_all(&services, &server, &draft("Новые серверы уже работают")).await;
    assert_eq!(
        (
            done.progress.sent,
            done.progress.blocked,
            done.progress.failed
        ),
        (4, 0, 0)
    );
    let sent = calls(&server, "sendMessage").await;
    let mut primary: Vec<i64> = sent
        .iter()
        .filter(|r| through_primary(r))
        .map(chat_of)
        .collect();
    primary.sort_unstable();
    assert_eq!(primary, [911, 912, 913, 914]);
    let mut extra_chats: Vec<i64> = sent
        .iter()
        .filter(|r| through_extra(r))
        .map(chat_of)
        .collect();
    extra_chats.sort_unstable();
    assert_eq!(extra_chats, [911, 913, 914, 914]);

    let id = done.id;
    assert_eq!(
        ledger_of(&db, id, 911).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "sent".into())]
    );
    assert!(ledger_of(&db, id, 912).await.is_empty());
    assert_eq!(
        ledger_of(&db, id, 913).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "blocked".into())]
    );
    assert_eq!(
        ledger_of(&db, id, 914).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "sent".into())]
    );
    assert_eq!(client_bot(&db, 913, EXTRA_ID).await, Some(true));
    assert_eq!(client_bot(&db, 913, PRIMARY_ID).await, Some(false));
    let mut conn = db.store.conn().await.unwrap();
    let blocked = client_of(&services, 913).await.unwrap().id;
    assert!(!conn.clients().get(blocked).await.unwrap().bot_unreachable);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn обрыв_связи_не_теряет_клиентов_с_двумя_ботами_и_не_шлёт_дважды() {
    let Some((db, services, server, _admin)) = multi_setup().await else {
        return;
    };
    let extra = extra_of(&services);
    for id in [951, 952] {
        enter(&services, id).await;
        enter(&extra, id).await;
    }
    let down = || ResponseTemplate::new(502).set_body_string("Bad Gateway");
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .and(body_partial_json(serde_json::json!({ "chat_id": 951 })))
        .respond_with(down())
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{EXTRA}/sendMessage")))
        .and(body_partial_json(serde_json::json!({ "chat_id": 952 })))
        .respond_with(down())
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    let done = send_all(&services, &server, &draft("Новые серверы уже работают")).await;
    assert_eq!(
        (
            done.progress.sent,
            done.progress.blocked,
            done.progress.failed
        ),
        (2, 0, 0)
    );
    assert_eq!(
        ledger_of(&db, done.id, 951).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "sent".into())]
    );
    assert_eq!(
        ledger_of(&db, done.id, 952).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "unknown".into())]
    );
    let mut sent: Vec<(i64, bool)> = calls(&server, "sendMessage")
        .await
        .iter()
        .map(|r| (chat_of(r), through_extra(r)))
        .collect();
    sent.sort_unstable();
    assert_eq!(
        sent,
        [
            (951, false),
            (951, false),
            (951, true),
            (951, true),
            (952, false),
            (952, true),
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn остановка_и_перезапуск_рассылки_закрывают_учёт_по_ботам() {
    let Some((db, services, _server, _admin)) = multi_setup().await else {
        return;
    };
    let extra = extra_of(&services);
    let mut clients = Vec::new();
    for id in [921, 922] {
        let client = enter(&services, id).await;
        enter(&extra, id).await;
        clients.push(client);
    }
    let ctx = services.module_context();
    let created = broadcast::create(&ctx, &draft("Плановые работы"), None)
        .await
        .unwrap();
    broadcast::start(&ctx, created.id, None, None)
        .await
        .unwrap();
    let id = created.id;
    let pool = services.store().pool();
    sqlx::query("UPDATE broadcast_recipients SET state = 'sending' WHERE broadcast_id = $1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    let mut conn = db.store.conn().await.unwrap();
    for client in &clients {
        conn.multi_bots()
            .plan_delivery(id, *client, &[PRIMARY_ID, EXTRA_ID])
            .await
            .unwrap();
    }
    assert!(
        conn.multi_bots()
            .claim_delivery(id, clients[0], PRIMARY_ID)
            .await
            .unwrap()
    );
    sqlx::query(
        "UPDATE broadcast_recipients SET state = 'failed', done_at = now(), error = 'перезапуск' \
         WHERE broadcast_id = $1 AND client_id = $2",
    )
    .bind(id)
    .bind(clients[0].0)
    .execute(pool)
    .await
    .unwrap();
    let states: Vec<_> = conn
        .multi_bots()
        .delivery(id, clients[0])
        .await
        .unwrap()
        .into_iter()
        .map(|(bot, state)| (bot, state.as_str()))
        .collect();
    assert_eq!(states, vec![(PRIMARY_ID, "unknown"), (EXTRA_ID, "skipped")]);

    sqlx::query("UPDATE broadcast_recipients SET state = 'pending' WHERE broadcast_id = $1 AND client_id = $2")
        .bind(id)
        .bind(clients[1].0)
        .execute(pool)
        .await
        .unwrap();
    broadcast::cancel(&ctx, id, None).await.unwrap();
    assert!(
        !conn
            .multi_bots()
            .claim_delivery(id, clients[1], EXTRA_ID)
            .await
            .unwrap()
    );
    let states: Vec<_> = conn
        .multi_bots()
        .delivery(id, clients[1])
        .await
        .unwrap()
        .into_iter()
        .map(|(_, state)| state.as_str())
        .collect();
    assert_eq!(states, vec!["skipped", "skipped"]);
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn без_доп_ботов_рассылка_и_вход_не_пишут_учёт_по_ботам() {
    let Some((db, services, server, _ctx)) = setup().await else {
        return;
    };
    for id in [931, 932] {
        enter(&services, id).await;
    }
    let done = send_all(&services, &server, &draft("Обычная рассылка")).await;
    assert_eq!(done.progress.sent, 2);
    assert_eq!(
        count(&db, "SELECT count(*) FROM multi_bot_broadcast_delivery").await,
        0
    );
    assert_eq!(count(&db, "SELECT count(*) FROM client_bots").await, 0);
    assert!(
        calls(&server, "sendMessage")
            .await
            .iter()
            .all(through_primary)
    );
    db.cleanup().await;
}

#[tokio::test]
async fn у_доп_бота_свои_диалоги_и_смещение_апдейтов() {
    let Some((db, services, server, _admin)) = multi_setup().await else {
        return;
    };
    let extra = extra_of(&services);
    let mut waiting = Session::default();
    waiting.wait_for(Awaiting::SupportMessage);
    waiting.save(&extra, 940).await.unwrap();
    assert_eq!(Session::load(&extra, 940).await.unwrap(), waiting);
    assert_eq!(
        Session::load(&services, 940).await.unwrap(),
        Session::default()
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM multi_bot_dialogs WHERE chat_id = 940"
        )
        .await,
        1
    );
    Session::default().save(&extra, 940).await.unwrap();
    assert_eq!(
        count(&db, "SELECT count(*) FROM multi_bot_dialogs").await,
        0
    );

    serve_updates(
        &server,
        vec![serde_json::json!({
            "update_id": 50,
            "message": {
                "message_id": 50, "from": user(941),
                "chat": {"id": 941, "type": "private"}, "date": 1, "text": "/start"
            }
        })],
    )
    .await;
    let bots = services.extra_bots();
    let (bot, runtime) = Bot::extra(&services, &bots[0], quick(&server));
    let cancel = CancellationToken::new();
    let task = tokio::spawn(bot.run(cancel.clone()));
    let started = Instant::now();
    loop {
        let replied = calls(&server, "sendMessage")
            .await
            .iter()
            .any(|r| through_extra(r) && chat_of(r) == 941);
        let saved = {
            let mut conn = db.store.conn().await.unwrap();
            conn.bot_state()
                .get("telegram.offset.777001")
                .await
                .unwrap()
        };
        if replied && saved.is_some() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "доп. бот не ответил: {:?}",
            runtime.state()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    cancel.cancel();
    task.await.unwrap().unwrap();
    assert!(
        calls(&server, "sendMessage")
            .await
            .iter()
            .all(|r| !through_primary(r))
    );
    assert!(calls(&server, "getUpdates").await.iter().all(through_extra));
    let mut conn = db.store.conn().await.unwrap();
    assert!(conn.bot_state().get(OFFSET_KEY).await.unwrap().is_none());
    assert_eq!(
        conn.bot_state()
            .get("telegram.offset.777001")
            .await
            .unwrap()
            .unwrap()["offset"],
        51
    );
    drop(conn);
    assert_eq!(client_bot(&db, 941, EXTRA_ID).await, Some(false));
    assert_eq!(client_bot(&db, 941, PRIMARY_ID).await, None);
    db.cleanup().await;
}

fn photo_sent(file_id: &str) -> ResponseTemplate {
    ok(serde_json::json!({
        "message_id": 300, "chat": {"id": 1, "type": "private"}, "date": 0,
        "photo": [{"file_id": file_id, "file_unique_id": format!("u-{file_id}"), "width": 800, "height": 600}]
    }))
}

fn uploaded(request: &wiremock::Request) -> bool {
    request
        .headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|kind| kind.starts_with("multipart/form-data"))
}

#[tokio::test]
async fn картинка_уходит_в_каждый_бот_файлом_один_раз_а_дальше_его_кодом() {
    let Some((db, services, server, _admin)) = multi_setup().await else {
        return;
    };
    Mock::given(method("POST"))
        .and(path(format!("/bot{TOKEN}/sendPhoto")))
        .and(body_string_contains("954"))
        .respond_with(fail(
            403,
            "Forbidden: bot can't initiate conversation with a user",
            None,
        ))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{TOKEN}/sendPhoto")))
        .respond_with(photo_sent("primary-id"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{EXTRA}/sendPhoto")))
        .respond_with(photo_sent("extra-id"))
        .mount(&server)
        .await;
    let extra = extra_of(&services);
    for id in [951, 952, 953] {
        enter(&services, id).await;
        enter(&extra, id).await;
    }
    enter(&extra, 954).await;
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&800u32.to_be_bytes());
    png.extend_from_slice(&600u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let image = broadcast::upload_image(&services.module_context(), &png, None)
        .await
        .unwrap();
    let done = send_all(
        &services,
        &server,
        &Draft {
            image_id: Some(image.id),
            ..draft("Смотрите, что нового")
        },
    )
    .await;
    assert_eq!(done.progress.sent, 4);
    let photos = calls(&server, "sendPhoto").await;
    let primary: Vec<_> = photos.iter().filter(|r| through_primary(r)).collect();
    let extra_photos: Vec<_> = photos.iter().filter(|r| through_extra(r)).collect();
    assert_eq!(primary.len(), 4);
    assert_eq!(extra_photos.len(), 4);
    assert_eq!(primary.iter().filter(|r| uploaded(r)).count(), 1);
    assert_eq!(extra_photos.iter().filter(|r| uploaded(r)).count(), 1);
    for request in primary.iter().filter(|r| !uploaded(r)) {
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["photo"], "primary-id");
    }
    for request in extra_photos.iter().filter(|r| !uploaded(r)) {
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["photo"], "extra-id");
    }
    assert_eq!(
        ledger_of(&db, done.id, 954).await,
        vec![(PRIMARY_ID, "blocked".into()), (EXTRA_ID, "sent".into())]
    );
    assert_eq!(client_bot(&db, 954, PRIMARY_ID).await, Some(true));
    let only_extra = client_of(&services, 954).await.unwrap();
    assert!(!only_extra.bot_unreachable);
    assert_eq!(
        services
            .multi_bots()
            .targets(only_extra.id)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.bot_id)
            .collect::<Vec<_>>(),
        vec![Some(EXTRA_ID)]
    );
    db.cleanup().await;
}

fn video_sent(file_id: &str) -> ResponseTemplate {
    ok(serde_json::json!({
        "message_id": 310, "chat": {"id": 1, "type": "private"}, "date": 0,
        "video": {"file_id": file_id, "file_unique_id": "v", "width": 1920, "height": 1080, "duration": 84}
    }))
}

async fn telegram_clip(services: &Services, admin: AdminId, files: &[(i64, &str)]) -> i64 {
    let ctx = services.module_context();
    let mut image = None;
    for (bot, file_id) in files {
        let asked = telegram_video::ask(&ctx, Some(*bot), image, admin)
            .await
            .unwrap();
        let start = asked.link.split_once("?start=").unwrap().1;
        let opened = telegram_video::open(&ctx, *bot, 1, start)
            .await
            .unwrap()
            .unwrap();
        let clip = telegram_video::TelegramVideo {
            file_id: (*file_id).into(),
            width: 1920,
            height: 1080,
            duration: 84,
            size: None,
        };
        telegram_video::accept(&ctx, opened.id, &clip, None)
            .await
            .unwrap();
        let done = telegram_video::status(&ctx, asked.id, admin).await.unwrap();
        image = done.image.map(|image| image.id);
    }
    image.unwrap()
}

async fn name_bots(db: &TestDb, services: &Services, server: &MockServer) {
    let mut conn = db.store.conn().await.unwrap();
    conn.settings()
        .set(
            sn_domain::settings::keys::BOT_USERNAME,
            &serde_json::json!("stealth_test_bot"),
            None,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE multi_bots SET username = 'stealth_extra_bot'")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
    services.set_bot_sender(Some(Arc::new(TelegramSender::new(
        services.clone(),
        &server.uri(),
    ))));
}

async fn under_way(services: &Services, draft: &Draft) -> i64 {
    let ctx = services.module_context();
    let id = broadcast::create(&ctx, draft, None).await.unwrap().id;
    broadcast::start(&ctx, id, None, None).await.unwrap();
    sqlx::query("UPDATE broadcast_recipients SET state = 'sending' WHERE broadcast_id = $1")
        .bind(id)
        .execute(services.store().pool())
        .await
        .unwrap();
    id
}

fn video_of(request: &wiremock::Request) -> String {
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    body["video"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn видео_из_телеграма_каждый_бот_шлёт_своим_кодом() {
    let Some((db, services, server, admin)) = multi_setup().await else {
        return;
    };
    name_bots(&db, &services, &server).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/sendVideo$"))
        .respond_with(video_sent("whatever"))
        .mount(&server)
        .await;
    let extra = extra_of(&services);
    for id in [961, 962] {
        enter(&services, id).await;
        enter(&extra, id).await;
    }
    let image = telegram_clip(
        &services,
        admin,
        &[(PRIMARY_ID, "main-clip"), (EXTRA_ID, "extra-clip")],
    )
    .await;
    let done = send_all(
        &services,
        &server,
        &Draft {
            image_id: Some(image),
            ..draft("Большое видео")
        },
    )
    .await;
    assert_eq!(done.progress.sent, 2);
    let videos = calls(&server, "sendVideo").await;
    assert_eq!(videos.len(), 4);
    assert!(videos.iter().all(|request| !uploaded(request)));
    for request in &videos {
        let expected = if through_extra(request) {
            "extra-clip"
        } else {
            "main-clip"
        };
        assert_eq!(video_of(request), expected);
    }
    db.cleanup().await;
}

#[tokio::test]
async fn дополнительный_бот_без_видео_шлёт_в_авторассылке_только_текст() {
    let Some((db, services, server, admin)) = multi_setup().await else {
        return;
    };
    name_bots(&db, &services, &server).await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{TOKEN}/sendVideo")))
        .respond_with(video_sent("main-clip"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{EXTRA}/sendVideo")))
        .respond_with(fail(
            400,
            "Bad Request: wrong file identifier/HTTP URL specified",
            None,
        ))
        .mount(&server)
        .await;
    let extra = extra_of(&services);
    let client = enter(&services, 971).await;
    enter(&extra, 971).await;
    let image = telegram_clip(
        &services,
        admin,
        &[(PRIMARY_ID, "main-clip"), (EXTRA_ID, "lost-clip")],
    )
    .await;
    let first = under_way(
        &services,
        &Draft {
            image_id: Some(image),
            ..draft("Большое видео")
        },
    )
    .await;
    let second = under_way(&services, &draft("Ещё раз")).await;
    let info = sn_domain::video::VideoInfo {
        width: 1920,
        height: 1080,
        duration: 84,
        streaming: true,
    };
    let sender = TelegramSender::new(services.clone(), &server.uri());
    let send = async |broadcast: i64, optional: bool| {
        sender
            .send_to(
                Recipient {
                    broadcast_id: broadcast,
                    client_id: client.0,
                    chat_id: 971,
                },
                &Outgoing {
                    html: "Большое видео",
                    media: Some(Media::Video(MediaFile::Cached("main-clip"), info)),
                    media_id: Some(image),
                    media_optional: optional,
                    buttons: &[],
                },
            )
            .await
    };
    assert!(send(first, true).await.is_sent());
    let through = async |method: &str| {
        let requests = calls(&server, method).await;
        let extra = requests.iter().filter(|r| through_extra(r)).count();
        (requests.len() - extra, extra)
    };
    assert_eq!(through("sendVideo").await, (1, 1));
    assert_eq!(through("sendMessage").await, (0, 1));
    assert_eq!(
        ledger_of(&db, first, 971).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "sent".into())]
    );
    let view = broadcast::view(&services.module_context(), first)
        .await
        .unwrap();
    assert_eq!(view.image.map(|image| image.bots), Some(vec![PRIMARY_ID]));

    assert!(send(second, false).await.is_sent());
    assert_eq!(through("sendVideo").await, (2, 1));
    assert_eq!(through("sendMessage").await, (0, 1));
    assert_eq!(
        ledger_of(&db, second, 971).await,
        vec![(PRIMARY_ID, "sent".into()), (EXTRA_ID, "failed".into())]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn дополнительный_бот_в_веб_режиме_шлёт_те_же_кнопки_мини_приложения() {
    let Some((db, services, server, _)) = multi_setup().await else {
        return;
    };
    super::notify_web::menu_mode(&services, sn_domain::bot_layout::MenuMode::Web).await;
    let extra = extra_of(&services);
    let client = enter(&extra, 8_801).await;
    let handler = NotifyHandler::new(&BotConfig {
        api_base: server.uri(),
        ..BotConfig::default()
    });
    let cases = [
        (
            "support_reply",
            serde_json::json!({"body": "Проверили", "ticket_id": 7}),
            "/support/7",
        ),
        (
            sn_modules::catalog::carryover::TEMPLATE_APPROVED,
            serde_json::json!({"service": "Другой сервис", "days": 30}),
            "",
        ),
    ];
    for (template, params, path) in cases {
        let done = notify(&services, &handler, client, template, params).await;
        assert_eq!(done, JobResult::Done, "{template}");
        let last = calls(&server, "sendMessage").await.pop().unwrap();
        assert!(through_extra(&last), "{template}");
        let shown = super::notify_web::shown_to(&server, 8_801).await;
        assert_eq!(
            super::notify_web::targets(&shown),
            [super::notify_web::app(path)],
            "{template}"
        );
    }
    db.cleanup().await;
}
