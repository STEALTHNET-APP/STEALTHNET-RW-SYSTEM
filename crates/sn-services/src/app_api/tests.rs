use super::guest::{DENIED_ADDRESS, DENIED_DEVICE, DENIED_OFF};
use super::payments::units;
use super::*;
use crate::Actor;
use crate::auth::RequestMeta;
use crate::checkout::testkit::*;
use crate::checkout::{CartRequest, Channel, CheckoutRequest, CheckoutResult, ItemRequest};
use crate::scenario_tests::mail::{Letters, code_in, configure_with, fake_smtp, readable};
use crate::settings::ProviderUpdate;
use sn_domain::access::ClientPrincipal;
use sn_domain::client::{IdentityKind, NewIdentity, RegistrationSource};
use sn_domain::ids::AdminId;
use sn_domain::money::{Amount, PayCurrency};
use sn_domain::payment::MethodChoice;
use sn_domain::settings::{TrialSettings, keys};
use sn_domain::subscription::SubscriptionKind;
use sn_domain::tariff::{CurrencyPrices, DevicePolicy, Tariff};
use sn_domain::traffic::TrafficPolicy;
use sn_modules::catalog::app_api::AppApiModule;
use sn_modules::catalog::mail::MailModule;
use sn_modules::catalog::options::OptionsModule;
use sn_modules::{GrantSpec, GrantTarget, ModuleConfig, SubscriptionGrant};
use sn_remnawave::fake::Fault;
use sn_store::{AppDeviceInfo, Db, NewClient, NewPeriod, NewTariff};
use std::sync::Arc;
use uuid::Uuid;

mod deletion;
mod devices;
mod extras;
mod free;
mod hidden;
mod key;
mod page;
mod phone;

const DEVICE: &str = "a1b2c3d4e5f60718";
const PASSWORD: &str = "очень-надёжный-пароль";

fn meta(ip: &str) -> RequestMeta {
    RequestMeta {
        ip: Some(ip.to_string()),
        user_agent: Some("MyVPN/1.0 (Android 14)".to_string()),
    }
}

fn request(device: &str) -> GuestRequest {
    GuestRequest {
        device_id: device.to_string(),
        fingerprint: None,
        info: info(),
        locale: None,
    }
}

fn info() -> AppDeviceInfo {
    AppDeviceInfo {
        platform: Some("Android".into()),
        device_model: Some("Pixel 7".into()),
        os_version: Some("14".into()),
        app_version: Some("1.0".into()),
    }
}

async fn configure(kit: &Kit, config: serde_json::Value) {
    kit.services
        .modules()
        .set_config(
            kit.services.store(),
            ModuleId::AppApi,
            ModuleConfig::from_value(&config),
            None,
        )
        .await
        .unwrap();
}

async fn app_kit() -> Option<Kit> {
    let kit = kit_with(vec![
        Arc::new(AppApiModule),
        Arc::new(MailModule),
        Arc::new(OptionsModule),
    ])
    .await?;
    for module in [ModuleId::AppApi, ModuleId::Options] {
        kit.services
            .modules()
            .set_enabled(kit.services.store(), module, true, None)
            .await
            .unwrap();
    }
    split_methods(&kit).await;
    Some(kit)
}

async fn mailbox(kit: &Kit, extra: serde_json::Value) -> Letters {
    let admin = admin(kit).await;
    let (port, letters) = fake_smtp().await;
    configure_with(&kit.services, admin, port, extra).await;
    kit.services.set_remna(Some(kit.remna.clone()));
    letters
}

async fn split_methods(kit: &Kit) {
    let choice = |code: &str| MethodChoice {
        code: code.into(),
        title: None,
    };
    let update = ProviderUpdate {
        methods: Some(vec![choice("sbp"), choice("card"), choice("loan")]),
        ..ProviderUpdate::default()
    };
    kit.services
        .settings_ops()
        .update_provider(TEST_PAY, &update, admin(kit).await)
        .await
        .unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn admin(kit: &Kit) -> AdminId {
    kit.services
        .auth()
        .upsert_owner("owner@example.com", PASSWORD)
        .await
        .unwrap()
        .0
}

fn last_code(letters: &Letters) -> String {
    let letters = letters.lock().unwrap();
    code_in(&readable(letters.last().unwrap()))
}

async fn plan_for(kit: &Kit, name: &str, devices: u32) -> Tariff {
    let category = category(&kit.services, name).await;
    let period = |days, rub, usd| NewPeriod {
        id: None,
        traffic_limit_bytes: None,
        days,
        prices: CurrencyPrices {
            usd: Some(usd),
            rub: Some(rub),
        },
        stars: None,
        sort: 0,
        active: true,
    };
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category,
            name: name.into(),
            description: None,
            on_sale: true,
            sort: i32::try_from(devices).unwrap(),
            devices: DevicePolicy {
                included: devices,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![squad(1)],
            external_squad: None,
            periods: vec![period(30, 24_900, 2_490), period(90, 59_990, 5_999)],
        })
        .await
        .unwrap()
}

async fn enter(kit: &Kit, device: &str, ip: &str) -> Entered {
    kit.services
        .app_api()
        .guest_login(&request(device), &meta(ip))
        .await
        .unwrap()
}

fn refused<T: std::fmt::Debug>(result: AppResult<T>) -> Refusal {
    result.unwrap_err().refusal()
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> String {
    refused(result).code.to_string()
}

async fn count(kit: &Kit, table: &str) -> i64 {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn session(kit: &Kit, token: &str) -> AppSession {
    kit.services.auth().app_session(token).await.unwrap()
}

async fn principal(kit: &Kit, token: &str) -> ClientPrincipal {
    session(kit, token).await.principal
}

fn buy(tariff: &Tariff, days: u32) -> PaymentRequest {
    PaymentRequest {
        tariff_id: tariff.id.to_string(),
        price_option_id: tariff
            .periods
            .iter()
            .find(|p| p.days == days)
            .unwrap()
            .id
            .to_string(),
        method: format!("{TEST_PAY}:sbp"),
        email: None,
    }
}

async fn mark_paid(kit: &Kit, payment: Uuid) {
    use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
    let found = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.payments().by_public_id(payment).await.unwrap()
    };
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("paid:{}", found.id),
                payment: Some(PaymentRef::Payment(found.id)),
                provider_txid: found.provider_txid.clone(),
                status: ProviderStatus::Paid,
                amount: Some(found.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
}

async fn deliver(kit: &Kit, order: Uuid) {
    let order = order_by_public_id(&kit.services, order).await;
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, crate::fulfillment::FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn гость_получает_пробный_период_и_профиль_на_одно_устройство() {
    let Some(kit) = app_kit().await else { return };
    let before = Utc::now();
    let first = enter(&kit, DEVICE, "203.0.113.5").await;
    assert!(first.created);
    let status = &first.status;
    assert_eq!(status.user_type, UserType::Guest);
    assert_eq!(
        (status.email.as_deref(), status.device_bound),
        (None, Some(true))
    );
    assert_eq!(status.subscription.status, "trial");
    assert_eq!(status.subscription.trial_duration_hours, 72);
    assert_eq!(status.subscription.trial_denied_reason, None);
    assert!(!status.subscription.trial_available);
    assert_eq!(status.subscription.device_limit, Some(1));
    assert_eq!(status.subscription.tariff, None);
    let expires = status.subscription.expires_at.unwrap();
    assert_eq!(status.subscription.trial_ends_at, Some(expires));
    let left = expires - before;
    assert!(
        left >= Duration::hours(72) && left < Duration::hours(72) + Duration::minutes(1),
        "{left}"
    );
    assert_eq!(status.vpn_profile.status, "active");
    assert!(status.vpn_profile.config.is_some());
    assert_eq!(
        status.vpn_profile.config,
        status.vpn_profile.subscription_url
    );

    let users = kit.remna.users();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].hwid_device_limit, Some(1));
    let squads: Vec<Uuid> = users[0]
        .active_internal_squads
        .iter()
        .map(|s| s.uuid)
        .collect();
    assert_eq!(squads, vec![squad(9).0]);
    let devices = kit.remna.devices(users[0].id);
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].hwid, DEVICE);
    assert_eq!(devices[0].device_model.as_deref(), Some("Pixel 7"));

    let again = enter(&kit, DEVICE, "198.51.100.7").await;
    assert!(!again.created);
    assert_eq!(again.status.user_id, status.user_id);
    assert_eq!(again.status.subscription.expires_at, Some(expires));
    assert_eq!(kit.remna.users().len(), 1);
    assert_eq!(kit.remna.devices(users[0].id).len(), 1);
    assert_eq!(count(&kit, "clients").await, 1);
    assert_eq!(count(&kit, "orders").await, 1);

    let me = principal(&kit, &again.login.token).await;
    let seen = kit
        .services
        .app_api()
        .status(me.client_id, None)
        .await
        .unwrap();
    assert_eq!(seen.subscription, again.status.subscription);
    let client = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.clients().get(me.client_id).await.unwrap()
    };
    assert_eq!(
        client.note.as_deref(),
        Some("Гость приложения: Pixel 7, Android 14")
    );
    let mut conn = kit.services.store().conn().await.unwrap();
    let raw: i64 =
        sqlx::query_scalar("SELECT count(*) FROM app_devices d WHERE position($1 in d::text) > 0")
            .bind(DEVICE)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(raw, 0, "номер устройства в базе только в виде отпечатка");
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn номер_устройства_проверяется_по_правилам_remnawave() {
    let Some(kit) = app_kit().await else { return };
    for wrong in [
        "",
        "short",
        "a1b2c3d4e",
        "a1b2c3d4e5f6071!",
        "a1b2 c3d4e5f6",
        "устройство-один",
        "a1b2c3d4e5f60718_",
        &"a".repeat(65),
    ] {
        let refusal = refused(
            kit.services
                .app_api()
                .guest_login(&request(wrong), &meta("203.0.113.5"))
                .await,
        );
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (400, "invalid_device_id")
        );
    }
    assert!(DeviceId::parse(&"a".repeat(64)).is_some());
    assert!(DeviceId::parse(" A1b2C3d4=-  ").is_some());
    assert_eq!(
        format!("{:?}", DeviceId::parse(DEVICE)),
        "Some(DeviceId(…))"
    );
    let mut short = request(DEVICE);
    short.fingerprint = Some("коротко".into());
    let refusal = refused(
        kit.services
            .app_api()
            .guest_login(&short, &meta("203.0.113.5"))
            .await,
    );
    assert_eq!(refusal.code, "invalid_request");
    assert_eq!(refusal.extra["fields"], serde_json::json!(["fingerprint"]));
    assert_eq!(count(&kit, "clients").await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn одновременные_входы_дают_одного_гостя() {
    let Some(kit) = app_kit().await else { return };
    let logins = (0..8).map(|_| {
        let services = kit.services.clone();
        tokio::spawn(async move {
            services
                .app_api()
                .guest_login(&request(DEVICE), &meta("203.0.113.5"))
                .await
                .unwrap()
        })
    });
    let mut entered = Vec::new();
    for login in logins.collect::<Vec<_>>() {
        entered.push(login.await.unwrap());
    }
    assert_eq!(entered.iter().filter(|e| e.created).count(), 1);
    assert!(
        entered
            .iter()
            .all(|e| e.status.user_id == entered[0].status.user_id)
    );
    assert!(
        entered
            .iter()
            .all(|e| e.status.subscription.status == "trial")
    );
    for login in &entered {
        principal(&kit, &login.login.token).await;
    }
    assert_eq!(count(&kit, "clients").await, 1);
    assert_eq!(count(&kit, "app_devices").await, 1);
    assert_eq!(count(&kit, "orders").await, 1);
    assert_eq!(count(&kit, "subscriptions").await, 1);
    let users = kit.remna.users();
    assert_eq!(users.len(), 1);
    assert_eq!(kit.remna.devices(users[0].id).len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn повторный_пробный_период_не_выдаётся() {
    let Some(kit) = app_kit().await else { return };
    configure(&kit, serde_json::json!({ "trials_per_ip": 2 })).await;
    let app = kit.services.app_api();
    let mut first = request("aaaaaaaaaaaaaaa1");
    first.fingerprint = Some("отпечаток-телефона".into());
    let given = app.guest_login(&first, &meta("203.0.113.5")).await.unwrap();
    assert_eq!(given.status.subscription.status, "trial");
    let mut same = request("aaaaaaaaaaaaaaa2");
    same.fingerprint = Some(" отпечаток-телефона ".into());
    let denied = app.guest_login(&same, &meta("198.51.100.9")).await.unwrap();
    assert!(denied.created);
    let subscription = &denied.status.subscription;
    assert_eq!(subscription.status, "expired");
    assert_eq!(
        subscription.trial_denied_reason.as_deref(),
        Some(DENIED_DEVICE)
    );
    assert_eq!(subscription.trial_ends_at, None);
    assert_eq!(denied.status.vpn_profile.status, "none");
    assert_eq!(denied.status.vpn_profile.config, None);

    let second = enter(&kit, "aaaaaaaaaaaaaaa3", "203.0.113.5").await;
    assert_eq!(second.status.subscription.status, "trial");
    let third = enter(&kit, "aaaaaaaaaaaaaaa4", "203.0.113.5").await;
    assert_eq!(
        third.status.subscription.trial_denied_reason.as_deref(),
        Some(DENIED_ADDRESS)
    );
    let elsewhere = enter(&kit, "aaaaaaaaaaaaaaa5", "203.0.113.6").await;
    assert_eq!(elsewhere.status.subscription.status, "trial");
    let later = enter(&kit, "aaaaaaaaaaaaaaa4", "203.0.113.77").await;
    assert_eq!(later.status.subscription.status, "expired");
    assert_eq!(kit.remna.users().len(), 3);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn общий_адрес_прокси_не_закрывает_пробный_период_всем() {
    let Some(kit) = app_kit().await else { return };
    configure(&kit, serde_json::json!({ "trials_per_ip": 1 })).await;
    for (step, address) in ["104.16.0.9", "172.18.0.1"].into_iter().enumerate() {
        for guest in 0..2 {
            let device = format!("bbbbbbbbbbbbbb{step}{guest}");
            let entered = enter(&kit, &device, address).await;
            assert_eq!(entered.status.subscription.status, "trial", "{address}");
        }
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_пробного_периода_в_тарифах_гость_входит_без_доступа() {
    let Some(kit) = app_kit().await else { return };
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::TRIAL,
                &TrialSettings::single(false, 3, vec![squad(9)], TrafficPolicy::UNLIMITED, 1),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    assert_eq!(guest.status.subscription.status, "expired");
    assert_eq!(
        guest.status.subscription.trial_denied_reason.as_deref(),
        Some(DENIED_OFF)
    );
    assert!(kit.remna.users().is_empty());
    configure(&kit, serde_json::json!({ "guest": false })).await;
    let refusal = refused(
        kit.services
            .app_api()
            .guest_login(&request(DEVICE), &meta("203.0.113.5"))
            .await,
    );
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (503, "guest_disabled")
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сбой_remnawave_не_оставляет_гостя_без_пробного_периода() {
    let Some(kit) = app_kit().await else { return };
    kit.remna.fail_on("internal_squads", Fault::Unavailable);
    let app = kit.services.app_api();
    let refusal = refused(
        app.guest_login(&request(DEVICE), &meta("203.0.113.5"))
            .await,
    );
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (503, "vpn_unavailable")
    );
    assert_eq!(count(&kit, "clients").await, 0);

    kit.remna.fail_on("create_user", Fault::Unavailable);
    let refusal = refused(
        app.guest_login(&request(DEVICE), &meta("203.0.113.5"))
            .await,
    );
    assert_eq!(refusal.code, "vpn_unavailable");
    assert_eq!(count(&kit, "clients").await, 1);
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    assert!(!guest.created);
    assert_eq!(guest.status.subscription.status, "trial");
    assert_eq!(kit.remna.users().len(), 1);
    assert_eq!(count(&kit, "clients").await, 1);

    let squads = kit.remna.squads();
    kit.remna.set_squads(
        squads
            .into_iter()
            .filter(|s| s.uuid != squad(9).0)
            .collect(),
    );
    let refusal = refused(
        app.guest_login(&request("b1b2c3d4e5f60718"), &meta("203.0.113.5"))
            .await,
    );
    assert_eq!(refusal.code, "vpn_unavailable");
    assert_eq!(count(&kit, "clients").await, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сбой_привязки_устройства_не_мешает_входу_и_исправляется_сам() {
    let Some(kit) = app_kit().await else { return };
    kit.remna.fail_on("create_user_device", Fault::ServerError);
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    assert_eq!(guest.status.subscription.status, "trial");
    let user = kit.remna.users()[0].id;
    assert!(kit.remna.devices(user).is_empty());
    enter(&kit, DEVICE, "203.0.113.5").await;
    assert_eq!(kit.remna.devices(user).len(), 1);
    let bound = kit.remna.calls_of("create_user_device").len();
    enter(&kit, DEVICE, "203.0.113.5").await;
    assert_eq!(kit.remna.calls_of("create_user_device").len(), bound);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn заблокированный_и_удалённый_гость() {
    let Some(kit) = app_kit().await else { return };
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let client = guest.login.principal.client_id;
    let by = Actor::Admin(admin(&kit).await);
    kit.services
        .clients()
        .block(client, None, by)
        .await
        .unwrap();
    let app = kit.services.app_api();
    let refusal = refused(
        app.guest_login(&request(DEVICE), &meta("203.0.113.5"))
            .await,
    );
    assert_eq!((refusal.status, refusal.code.as_ref()), (403, "blocked"));
    let session = kit.services.auth().app_session(&guest.login.token).await;
    assert!(matches!(
        session,
        Err(ServiceError::Forbidden | ServiceError::Unauthorized)
    ));
    kit.services.clients().unblock(client, by).await.unwrap();
    enter(&kit, DEVICE, "203.0.113.5").await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
            .bind(client.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let fresh = enter(&kit, DEVICE, "203.0.113.5").await;
    assert!(fresh.created);
    assert_ne!(fresh.status.user_id, guest.status.user_id);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn частые_входы_с_одного_адреса_ограничены() {
    let Some(kit) = app_kit().await else { return };
    let app = kit.services.app_api();
    for _ in 0..crate::limits::rules::APP_GUEST_IP.limit {
        kit.services
            .limits()
            .hit(crate::limits::rules::APP_GUEST_IP, "203.0.113.5")
            .await
            .unwrap();
    }
    let refusal = refused(
        app.guest_login(&request(DEVICE), &meta("203.0.113.5"))
            .await,
    );
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (429, "rate_limited")
    );
    let wait = refusal.extra["retry_after"].as_i64().unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    assert_eq!(count(&kit, "clients").await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn тарифы_гостя_и_способы_оплаты() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let family = plan_for(&kit, "Три устройства", 3).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let client = guest.login.principal.client_id;
    let app = kit.services.app_api();
    let plans = app.plans(client).await.unwrap();
    assert_eq!(plans.user_type, UserType::Guest);
    assert_eq!(plans.plans.len(), 2);
    let one = &plans.plans[0];
    assert_eq!(one.id, single.id.to_string());
    assert_eq!(
        (one.device_limit, one.available, one.requires_account),
        (Some(1), true, false)
    );
    assert_eq!(one.traffic_limit_bytes, None);
    assert_eq!(one.currency, "USD");
    assert_eq!(one.options.len(), 2);
    assert_eq!(one.options[0].duration_days, 30);
    assert_eq!(
        serde_json::to_value(&one.options[0].price).unwrap(),
        serde_json::json!(24.9)
    );
    assert_eq!(one.options[0].price_per_month, None);
    assert!(
        serde_json::to_value(&one.options[0])
            .unwrap()
            .get("traffic_limit_bytes")
            .is_none()
    );
    assert_eq!(
        serde_json::to_value(&one.options[1].price).unwrap(),
        serde_json::json!(59.99)
    );
    assert!(one.options[1].price_per_month.is_some());
    let three = &plans.plans[1];
    assert_eq!(three.id, family.id.to_string());
    assert_eq!(
        (three.device_limit, three.available, three.requires_account),
        (Some(3), false, true)
    );
    let ids: Vec<&str> = plans
        .payment_methods
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["cryptopay", "testpay:sbp", "testpay:card", "testpay:loan"]
    );
    let loan = plans.payment_methods.last().unwrap();
    assert_eq!(loan.name, "Рассрочка");
    assert_eq!(
        serde_json::to_value(&loan.min_amount).unwrap(),
        serde_json::json!(59.99)
    );
    assert!(
        plans.payment_methods[..3]
            .iter()
            .all(|m| m.min_amount.is_none())
    );
    assert!(plans.payment_methods.iter().all(|m| !m.needs_email));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn гость_не_может_купить_несколько_устройств_ни_одним_путём() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let family = plan_for(&kit, "Три устройства", 3).await;
    let standard = standard(&kit.services).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let client = guest.login.principal.client_id;
    let app = kit.services.app_api();
    let refusal = refused(app.pay(client, &buy(&family, 30), None).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (403, "account_required")
    );

    let checkout = kit.services.checkout();
    let cart = |tariff: &Tariff, extra: u32| CartRequest {
        extra_devices: extra,
        ..crate::checkout::testkit::cart(tariff, 30, None)
    };
    let direct = |tariff: &Tariff, extra: u32, provider: &str| CheckoutRequest {
        cart: cart(tariff, extra),
        provider: provider.into(),
        method: None,
        channel: Channel::Cabinet,
        return_url: None,
    };
    credit(&kit.services, client, 100_000).await;
    for (tariff, extra) in [(&family, 0), (&standard, 0), (&standard, 2), (&single, 1)] {
        for provider in [TEST_PAY, sn_domain::payment::providers::BALANCE] {
            let err = checkout
                .start(client, &direct(tariff, extra, provider))
                .await
                .unwrap_err();
            assert_eq!(err.code(), ACCOUNT_REQUIRED, "{}", tariff.name);
        }
        assert_eq!(
            checkout
                .quote(client, &cart(tariff, extra))
                .await
                .unwrap_err()
                .code(),
            ACCOUNT_REQUIRED
        );
    }
    let devices = checkout
        .quote_item(
            client,
            &ItemRequest {
                module: ModuleId::Options,
                kind: sn_modules::catalog::options::ITEM_DEVICES.into(),
                payload: serde_json::json!({ "count": 1 }),
                subscription_id: None,
                promo_code: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(devices.code(), ACCOUNT_REQUIRED);

    let grant = |tariff: &Tariff| SubscriptionGrant {
        client_id: client,
        module: ModuleId::Promolinks,
        reference: "app-test".into(),
        label: "Промо-ссылка".into(),
        spec: GrantSpec::Tariff {
            tariff_id: tariff.id,
            period_id: tariff.periods[0].id,
            days: 30,
        },
        target: GrantTarget::Auto,
    };
    let mut tx = kit.services.store().begin().await.unwrap();
    let grants = kit.services.grants();
    let refused = grants
        .grant(&mut tx, &grant(&family))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, crate::grants::ACCOUNT_REQUIRED);
    assert!(
        grants
            .grant(&mut tx, &grant(&single))
            .await
            .unwrap()
            .is_ok()
    );
    tx.rollback().await.unwrap();
    assert!(matches!(
        checkout
            .start(client, &direct(&single, 0, TEST_PAY))
            .await
            .unwrap(),
        CheckoutResult::Redirect { .. }
    ));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_из_приложения_добавляется_к_концу_пробного_периода() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let client = guest.login.principal.client_id;
    let trial_ends = guest.status.subscription.expires_at.unwrap();
    let app = kit.services.app_api();
    let preview = kit
        .services
        .checkout()
        .quote(client, &crate::checkout::testkit::cart(&single, 30, None))
        .await
        .unwrap();
    assert!(
        (preview.expire_preview - (trial_ends + Duration::days(30)))
            .num_seconds()
            .abs()
            <= 1
    );
    let paying = app.pay(client, &buy(&single, 30), None).await.unwrap();
    assert_eq!((paying.status, paying.currency), ("pending", "USD"));
    assert_eq!(
        serde_json::to_value(&paying.amount).unwrap(),
        serde_json::json!(24.9)
    );
    assert_eq!((paying.duration_days, paying.device_limit), (30, Some(1)));
    let payment = paying.payment_id.unwrap();
    assert_eq!(
        paying.payment_url.as_deref(),
        Some(format!("{PUBLIC_URL}/api/pay/{payment}").as_str())
    );
    let invoice = kit.pay.invoices.lock().unwrap().last().unwrap().clone();
    assert_eq!(invoice.method.as_deref(), Some("sbp"));
    assert!(
        !invoice.save_payment_method,
        "гостю негде отключить списания с карты"
    );
    assert_eq!(
        invoice.return_url.as_deref(),
        Some(format!("{PUBLIC_URL}{RETURN_PATH}?order_id={}", paying.order_id).as_str())
    );
    let waiting = app.payment(client, &payment.to_string()).await.unwrap();
    assert_eq!((waiting.status, waiting.delivered), ("pending", false));
    assert!(waiting.subscription.is_none());
    assert_eq!(
        app.payment_return(Some(&paying.order_id.to_string()))
            .await
            .unwrap()
            .status,
        ReturnStatus::Pending
    );
    let stranger = enter(&kit, "b1b2c3d4e5f60718", "203.0.113.9").await;
    let refusal = refused(
        app.payment(stranger.login.principal.client_id, &payment.to_string())
            .await,
    );
    assert_eq!((refusal.status, refusal.code.as_ref()), (404, "not_found"));
    assert_eq!(code(app.payment(client, "не номер").await), "not_found");

    mark_paid(&kit, payment).await;
    let paid = app.payment(client, &payment.to_string()).await.unwrap();
    assert_eq!((paid.status, paid.delivered), ("paid", false));
    deliver(&kit, paying.order_id).await;
    let done = app
        .payment(client, &paying.order_id.to_string())
        .await
        .unwrap();
    assert_eq!((done.status, done.delivered), ("paid", true));
    assert_eq!(done.payment_id, Some(payment));
    assert_eq!(
        done.tariff_id.as_deref(),
        Some(single.id.to_string().as_str())
    );
    assert!(done.paid_at.is_some());
    let state = done.subscription.unwrap();
    assert_eq!(state.status, "active");
    let expires = state.expires_at.unwrap();
    let expected = trial_ends + Duration::days(30);
    assert!(
        (expires - expected).num_seconds().abs() <= 1,
        "{expires} {expected}"
    );
    assert_eq!(
        state.tariff.as_ref().map(|t| t.name.as_str()),
        Some("Одно устройство")
    );
    assert_eq!(state.device_limit, Some(1));
    assert_eq!(state.trial_ends_at, Some(trial_ends));
    assert_eq!(done.vpn_profile.unwrap().status, "active");
    assert_eq!(kit.remna.users().len(), 2);

    let more = app.pay(client, &buy(&single, 90), None).await.unwrap();
    mark_paid(&kit, more.payment_id.unwrap()).await;
    deliver(&kit, more.order_id).await;
    let renewed = app.status(client, None).await.unwrap();
    let expected = expires + Duration::days(90);
    let after = renewed.subscription.expires_at.unwrap();
    assert!(
        (after - expected).num_seconds().abs() <= 1,
        "{after} {expected}"
    );

    configure(
        &kit,
        serde_json::json!({ "return_link": "myapp://payment" }),
    )
    .await;
    let back = app
        .payment_return(Some(&paying.order_id.to_string()))
        .await
        .unwrap();
    assert_eq!(back.status, ReturnStatus::Success);
    assert_eq!(
        back.link.as_deref(),
        Some(
            format!(
                "myapp://payment?status=success&order_id={}",
                paying.order_id
            )
            .as_str()
        )
    );
    let unknown = app.payment_return(Some("<script>")).await.unwrap();
    assert_eq!(unknown.status, ReturnStatus::Pending);
    assert_eq!(
        unknown.link.as_deref(),
        Some("myapp://payment?status=pending")
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn обычный_пробный_период_при_оплате_не_прибавляется() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let client = client(&kit.services, 801).await;
    let trial = kit
        .services
        .checkout()
        .start_trial(client, None)
        .await
        .unwrap();
    kit.services.fulfillment().run(trial).await.unwrap();
    let app = kit.services.app_api();
    let paying = app.pay(client, &buy(&single, 30), None).await.unwrap();
    assert!(
        kit.pay
            .invoices
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .save_payment_method
    );
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let state = app.status(client, None).await.unwrap();
    assert_eq!(state.user_type, UserType::Account);
    let left = state.subscription.expires_at.unwrap() - Utc::now();
    assert!(left <= Duration::days(30) + Duration::seconds(1), "{left}");
    assert!(left > Duration::days(30) - Duration::minutes(1), "{left}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn тариф_другой_категории_помечен_как_замена_подписки() {
    let Some(kit) = app_kit().await else { return };
    let mine = plan_for(&kit, "Основной", 1).await;
    let other = plan_for(&kit, "Другой", 1).await;
    let client = client(&kit.services, 811).await;
    let app = kit.services.app_api();
    let flags = async || -> Vec<(String, bool)> {
        app.plans(client)
            .await
            .unwrap()
            .plans
            .into_iter()
            .map(|plan| (plan.id, plan.replaces_subscription))
            .collect()
    };
    let (mine_id, other_id) = (mine.id.to_string(), other.id.to_string());
    assert!(flags().await.iter().all(|(_, replaces)| !replaces));
    let paying = app.pay(client, &buy(&mine, 30), None).await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let seen = flags().await;
    assert!(seen.contains(&(mine_id, false)), "{seen:?}");
    assert!(seen.contains(&(other_id, true)), "{seen:?}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn ошибки_оплаты_называют_причину() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let client = guest.login.principal.client_id;
    let app = kit.services.app_api();
    let refusal = refused(app.pay(client, &PaymentRequest::default(), None).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (400, "invalid_request")
    );
    assert_eq!(
        refusal.extra["fields"],
        serde_json::json!(["tariff_id", "price_option_id", "method"])
    );
    let good = buy(&single, 30);
    let with = |change: fn(&mut PaymentRequest)| {
        let mut request = good.clone();
        change(&mut request);
        request
    };
    for (wrong, status, expected) in [
        (with(|r| r.tariff_id = "999".into()), 404, "plan_not_found"),
        (with(|r| r.tariff_id = "abc".into()), 404, "plan_not_found"),
        (
            with(|r| r.price_option_id = "999".into()),
            400,
            "plan_option_not_found",
        ),
        (
            with(|r| r.method = "balance".into()),
            400,
            "payment_method_unavailable",
        ),
        (
            with(|r| r.method = "testpay:nope".into()),
            400,
            "payment_method_unavailable",
        ),
        (
            with(|r| r.method = "testpay:loan".into()),
            400,
            "payment_method_unavailable",
        ),
        (
            with(|r| r.method = "testpay:recurring".into()),
            400,
            "payment_method_unavailable",
        ),
        (
            with(|r| r.method = "stars".into()),
            400,
            "payment_method_unavailable",
        ),
    ] {
        let refusal = refused(app.pay(client, &wrong, None).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (status, expected),
            "{wrong:?}"
        );
    }
    *kit.pay.fail_invoice.lock().unwrap() = true;
    let refusal = refused(app.pay(client, &good, None).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (502, "payment_provider_error")
    );
    assert!(!refusal.message.contains("касса"), "{}", refusal.message);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn гость_создаёт_кабинет_по_почте_в_той_же_записи() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "password" })).await;
    let family = plan_for(&kit, "Три устройства", 3).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let app = kit.services.app_api();
    let me = principal(&kit, &guest.login.token).await;
    let who = meta("203.0.113.5");
    for (email, password, expected) in [
        ("не почта", Some(PASSWORD), "email_invalid"),
        ("alex@example.com", Some("коротко"), "password_invalid"),
        ("alex@example.com", None, "password_invalid"),
    ] {
        assert_eq!(
            code(app.register_account(&me, email, password, &who).await),
            expected
        );
    }
    let sent = app
        .register_account(&me, " Alex@Example.com ", Some(PASSWORD), &who)
        .await
        .unwrap();
    assert_eq!(sent.email, "alex@example.com");
    let waiting = app.status(me.client_id, None).await.unwrap();
    assert_eq!(waiting.user_type, UserType::Guest);
    assert_eq!(waiting.pending_email.as_deref(), Some("alex@example.com"));
    let right = last_code(&letters);
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };
    assert_eq!(
        code(app.confirm_account(&me, wrong, None, &who).await),
        "code_invalid"
    );
    let device = DeviceId::parse(DEVICE).unwrap();
    let state = app
        .confirm_account(&me, &right, Some(&device), &who)
        .await
        .unwrap();
    assert_eq!(state.user_type, UserType::Account);
    assert_eq!(state.user_id, guest.status.user_id);
    assert_eq!(state.email.as_deref(), Some("alex@example.com"));
    assert_eq!(
        (state.pending_email, state.device_bound),
        (None, Some(true))
    );
    assert_eq!(
        state.subscription.expires_at,
        guest.status.subscription.expires_at
    );
    assert_eq!(state.vpn_profile, guest.status.vpn_profile);
    assert_eq!(count(&kit, "clients").await, 1);
    assert_eq!(
        code(
            app.register_account(&me, "bob@example.com", Some(PASSWORD), &who)
                .await
        ),
        "already_account"
    );
    assert_eq!(
        code(app.confirm_account(&me, &right, None, &who).await),
        "already_account"
    );

    let refusal = refused(app.guest_login(&request(DEVICE), &who).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "account_required")
    );
    assert_eq!(
        refusal.extra["email_hint"],
        serde_json::json!("a***@example.com")
    );

    let login = |email: &str, password: &str, device: Option<&str>| LoginRequest {
        email: email.into(),
        password: Some(password.into()),
        code: None,
        device_id: device.map(str::to_string),
        info: info(),
    };
    assert_eq!(
        code(
            app.account_login(&login("alex@example.com", "не-тот-пароль", None), &who)
                .await
        ),
        "invalid_credentials"
    );
    let AccountLogin::Entered(entered) = app
        .account_login(&login("ALEX@example.com", PASSWORD, Some(DEVICE)), &who)
        .await
        .unwrap()
    else {
        panic!("вход по паролю")
    };
    assert_eq!(entered.status.user_id, guest.status.user_id);
    assert_eq!(
        entered.device.as_ref().map(|d| d.status),
        Some(Registered::AlreadyRegistered)
    );
    let AccountLogin::Entered(full) = app
        .account_login(
            &login("alex@example.com", PASSWORD, Some("second-device-1")),
            &who,
        )
        .await
        .unwrap()
    else {
        panic!("вход по паролю")
    };
    let registration = full.device.unwrap();
    assert_eq!(registration.status, Registered::LimitReached);
    assert_eq!(full.status.device_bound, Some(false));
    let me = principal(&kit, &full.login.token).await;
    let refusal = refused(
        app.add_device(me.client_id, "second-device-1", &info())
            .await,
    );
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "device_limit_reached")
    );
    assert_eq!(refusal.extra["limit"], serde_json::json!(1));
    assert_eq!(refusal.extra["devices"].as_array().unwrap().len(), 1);

    let plans = app.plans(me.client_id).await.unwrap();
    assert_eq!(plans.user_type, UserType::Account);
    assert!(plans.plans.iter().all(|p| p.available));
    let paying = app
        .pay(me.client_id, &buy(&family, 30), None)
        .await
        .unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let list = app.devices(me.client_id, Some(&device)).await.unwrap();
    assert_eq!((list.manageable, list.limit, list.used), (true, Some(3), 1));
    assert!(list.devices[0].is_current);
    let added = app
        .add_device(me.client_id, "second-device-1", &info())
        .await
        .unwrap();
    assert_eq!(added.status, Registered::Registered);
    let again = app
        .add_device(me.client_id, "second-device-1", &info())
        .await
        .unwrap();
    assert_eq!(again.status, Registered::AlreadyRegistered);
    app.add_device(me.client_id, "third-device-01", &info())
        .await
        .unwrap();
    assert_eq!(
        code(
            app.add_device(me.client_id, "fourth-device-1", &info())
                .await
        ),
        "device_limit_reached"
    );
    app.remove_device(me.client_id, "second-device-1")
        .await
        .unwrap();
    assert_eq!(
        code(app.remove_device(me.client_id, "second-device-1").await),
        "not_found"
    );
    let list = app.devices(me.client_id, None).await.unwrap();
    assert_eq!(list.used, 2);
    let subscription = app.main_of(me.client_id).await.unwrap().unwrap();
    assert_eq!(subscription.mirror.devices_count, Some(2));
    assert_eq!(subscription.kind, SubscriptionKind::Paid);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn занятая_почта_и_пустой_кабинет_с_той_же_почтой() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "password" })).await;
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let busy = client(&kit.services, 901).await;
    let empty = {
        let mut conn = kit.services.store().conn().await.unwrap();
        let empty = conn
            .clients()
            .create(&NewClient {
                locale: Locale::Ru,
                registration_source: RegistrationSource::Web,
                note: None,
            })
            .await
            .unwrap()
            .id;
        for (client, email) in [(busy, "busy@example.com"), (empty, "empty@example.com")] {
            conn.clients()
                .add_identity(
                    client,
                    &NewIdentity::new(IdentityKind::Email, email, true).unwrap(),
                )
                .await
                .unwrap();
        }
        empty
    };
    provision(&kit, busy, &single, 30).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let me = principal(&kit, &guest.login.token).await;
    let app = kit.services.app_api();
    let who = meta("203.0.113.5");
    let refusal = refused(
        app.register_account(&me, "busy@example.com", Some(PASSWORD), &who)
            .await,
    );
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "email_taken")
    );
    assert_eq!(
        app.status(me.client_id, None).await.unwrap().pending_email,
        None
    );
    assert!(letters.lock().unwrap().is_empty());
    assert_eq!(
        code(app.confirm_account(&me, "123456", None, &who).await),
        "code_invalid"
    );

    app.register_account(&me, "empty@example.com", Some(PASSWORD), &who)
        .await
        .unwrap();
    let state = app
        .confirm_account(&me, &last_code(&letters), None, &who)
        .await
        .unwrap();
    assert_eq!(state.user_type, UserType::Account);
    assert_eq!(state.user_id, guest.status.user_id);
    assert_eq!(state.email.as_deref(), Some("empty@example.com"));
    assert_eq!(state.subscription, guest.status.subscription);
    let left: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM clients WHERE id = $1")
            .bind(empty.0)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(left, 0, "пустой кабинет закрывается, почта переходит гостю");
    let AccountLogin::Entered(entered) = app
        .account_login(
            &LoginRequest {
                email: "empty@example.com".into(),
                password: Some(PASSWORD.into()),
                device_id: Some(DEVICE.into()),
                info: info(),
                ..LoginRequest::default()
            },
            &who,
        )
        .await
        .unwrap()
    else {
        panic!("вход по паролю")
    };
    assert_eq!(entered.login.principal.client_id, me.client_id);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn вход_в_кабинет_кодом_из_письма() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "code" })).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let me = principal(&kit, &guest.login.token).await;
    let app = kit.services.app_api();
    let who = meta("203.0.113.5");
    app.register_account(&me, "alex@example.com", None, &who)
        .await
        .unwrap();
    app.confirm_account(&me, &last_code(&letters), None, &who)
        .await
        .unwrap();
    let sent = letters.lock().unwrap().len();
    let login = |email: &str, code: Option<&str>| LoginRequest {
        email: email.into(),
        code: code.map(str::to_string),
        device_id: Some(DEVICE.into()),
        info: info(),
        ..LoginRequest::default()
    };
    let unknown = app
        .account_login(&login("nobody@example.com", None), &who)
        .await
        .unwrap();
    assert!(matches!(unknown, AccountLogin::CodeSent(_)));
    assert_eq!(
        letters.lock().unwrap().len(),
        sent,
        "чужой почте письмо не уходит"
    );
    assert_eq!(
        code(
            app.account_login(&login("nobody@example.com", Some("123456")), &who)
                .await
        ),
        "code_invalid"
    );
    let AccountLogin::CodeSent(start) = app
        .account_login(&login("alex@example.com", None), &who)
        .await
        .unwrap()
    else {
        panic!("код из письма")
    };
    assert_eq!(start.email, "alex@example.com");
    assert_eq!(letters.lock().unwrap().len(), sent + 1);
    let AccountLogin::Entered(entered) = app
        .account_login(&login("alex@example.com", Some(&last_code(&letters))), &who)
        .await
        .unwrap()
    else {
        panic!("вход по коду")
    };
    assert_eq!(entered.status.user_id, guest.status.user_id);
    assert_eq!(count(&kit, "clients").await, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пароль_восстанавливается_кодом_и_токен_обновляется() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "password" })).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let me = principal(&kit, &guest.login.token).await;
    let app = kit.services.app_api();
    let who = meta("203.0.113.5");
    app.register_account(&me, "alex@example.com", Some(PASSWORD), &who)
        .await
        .unwrap();
    app.confirm_account(&me, &last_code(&letters), None, &who)
        .await
        .unwrap();
    app.reset_password("alex@example.com", &who).await.unwrap();
    let reset = |password: &str| LoginRequest {
        email: "alex@example.com".into(),
        password: Some(password.into()),
        code: Some(last_code(&letters)),
        device_id: Some(DEVICE.into()),
        info: info(),
    };
    assert_eq!(
        code(app.confirm_password(&reset("коротко"), &who).await),
        "password_invalid"
    );
    let fresh = app
        .confirm_password(&reset("совсем-новый-пароль"), &who)
        .await
        .unwrap();
    assert_eq!(fresh.status.user_id, guest.status.user_id);
    assert!(
        kit.services
            .auth()
            .app_session(&guest.login.token)
            .await
            .is_err(),
        "прежние входы закрыты"
    );
    let held = session(&kit, &fresh.login.token).await;
    let next = app.refresh(&held, &who).await.unwrap();
    let me = held.principal;
    assert_ne!(next.token, fresh.login.token);
    principal(&kit, &next.token).await;
    principal(&kit, &fresh.login.token).await;
    let mut conn = kit.services.store().conn().await.unwrap();
    let old: DateTime<Utc> =
        sqlx::query_scalar("SELECT expires_at FROM client_sessions WHERE id = $1")
            .bind(me.session_id)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert!(old <= Utc::now() + Duration::hours(1));
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn гость_не_управляет_устройствами() {
    let Some(kit) = app_kit().await else { return };
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    let client = guest.login.principal.client_id;
    let app = kit.services.app_api();
    let device = DeviceId::parse(DEVICE).unwrap();
    let list = app.devices(client, Some(&device)).await.unwrap();
    assert_eq!(
        (list.manageable, list.limit, list.used),
        (false, Some(1), 1)
    );
    for refusal in [
        refused(app.add_device(client, "second-device-1", &info()).await),
        refused(app.remove_device(client, DEVICE).await),
    ] {
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (403, "account_required")
        );
    }
    kit.db.cleanup().await;
}

#[test]
fn цена_целая_без_дробной_части() {
    assert_eq!(
        units(Amount::new(24_900, PayCurrency::Rub)).to_string(),
        "249"
    );
    assert_eq!(
        units(Amount::new(24_990, PayCurrency::Rub)).to_string(),
        "249.9"
    );
    assert_eq!(units(Amount::new(150, PayCurrency::Xtr)).to_string(), "150");
}

#[test]
fn ошибки_сервиса_получают_коды_приложения() {
    let code = |err: ServiceError| {
        let refusal = AppError::Service(err).refusal();
        (refusal.status, refusal.code.to_string())
    };
    for (err, status, expected) in [
        (ServiceError::Unauthorized, 401, "token_expired"),
        (ServiceError::Forbidden, 403, "blocked"),
        (ServiceError::NotFound("платёж"), 404, "not_found"),
        (
            ServiceError::Remna(sn_remnawave::RemnaError::Timeout),
            503,
            "vpn_unavailable",
        ),
        (
            ServiceError::rejected(RATE_LIMITED, "подождите"),
            429,
            "rate_limited",
        ),
        (
            ServiceError::rejected(ACCOUNT_REQUIRED, "x"),
            403,
            "account_required",
        ),
        (
            ServiceError::rejected("auth.wrong_password", "x"),
            401,
            "invalid_credentials",
        ),
        (
            ServiceError::rejected("mail.failed", "x"),
            502,
            "mail_failed",
        ),
        (
            ServiceError::rejected("subscription.disabled", "x"),
            400,
            "subscription_disabled",
        ),
        (ServiceError::Internal("секрет".into()), 500, "server_error"),
    ] {
        assert_eq!(code(err), (status, expected.to_string()));
    }
    assert!(
        !AppError::Service(ServiceError::Internal("секрет".into()))
            .refusal()
            .message
            .contains("секрет")
    );
}

#[tokio::test]
async fn вариант_гостя_помнится_когда_он_создаёт_кабинет() {
    let Some(kit) = app_kit().await else { return };
    let each = async |on: bool| {
        {
            let mut conn = kit.services.store().conn().await.unwrap();
            conn.settings()
                .set_as(
                    keys::TRIAL,
                    &TrialSettings {
                        enabled: true,
                        each_variant: on,
                        variants: vec![
                            trial_variant(1, "Обычный", true, 3, 1, &[1]),
                            trial_variant(2, "Мобильный", true, 2, 1, &[2]),
                        ],
                        ..TrialSettings::default()
                    },
                    None,
                )
                .await
                .unwrap();
        }
        kit.services.reload().await.unwrap();
        kit.services.set_remna(Some(kit.remna.clone()));
    };
    let app = kit.services.app_api();
    let finish = async |id| {
        let found = {
            let mut conn = kit.services.store().conn().await.unwrap();
            conn.subscriptions().by_client(id).await.unwrap().remove(0)
        };
        expire_in(
            &kit,
            &found,
            Utc::now() - Duration::hours(1),
            sn_domain::subscription::SubscriptionStatus::Expired,
        )
        .await;
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.clients()
            .add_identity(
                id,
                &NewIdentity::new(
                    IdentityKind::Email,
                    &format!("guest{}@example.com", id.0),
                    true,
                )
                .unwrap(),
            )
            .await
            .unwrap();
    };
    each(false).await;
    let old = enter(&kit, "c1b2c3d4e5f60718", "203.0.113.6").await;
    each(true).await;
    let guest = enter(&kit, DEVICE, "203.0.113.5").await;
    assert!(guest.status.subscription.trial_variants.is_empty());
    let id = guest.login.principal.client_id;
    finish(id).await;
    let state = app.status(id, None).await.unwrap().subscription;
    assert!(state.trial_available);
    assert_eq!(
        state
            .trial_variants
            .iter()
            .map(|v| (v.id, v.name.as_str(), v.days))
            .collect::<Vec<_>>(),
        [(2, "Мобильный", 2)]
    );
    let old_id = old.login.principal.client_id;
    finish(old_id).await;
    let state = app.status(old_id, None).await.unwrap().subscription;
    assert!(!state.trial_available && state.trial_variants.is_empty());
    each(false).await;
    let state = app.status(id, None).await.unwrap();
    assert!(!state.subscription.trial_available);
    let json = serde_json::to_value(&state).unwrap();
    assert!(json["subscription"].get("trial_variants").is_none());
    kit.db.cleanup().await;
}
